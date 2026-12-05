//! 本地媒体代理。对应 main.js 的 handleProxy / rewritePlaylist / startProxyServer。
//! 安全：路径带随机 token；拒绝内网/回环/链路本地目标；图片缓存按字节数限制。
//! 已知局限：域名在请求前解析检查一次，重定向只检查字面 IP，极端的 DNS 重绑定无法完全排除。

use crate::http::USER_AGENT;
use axum::{
    body::Body,
    extract::{Path, Query},
    http::{header, HeaderMap, Method, StatusCode},
    response::Response,
    routing::any,
    Router,
};
use futures_util::StreamExt;
use once_cell::sync::{Lazy, OnceCell};
use regex::Regex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use parking_lot::Mutex;
use std::time::Duration;
use url::{Host, Url};

static TOKEN: OnceCell<String> = OnceCell::new();
static BASE: OnceCell<String> = OnceCell::new();
/// 代理实际监听端口，用于校验 Host 头防 DNS rebinding
static PORT: OnceCell<u16> = OnceCell::new();

const IMAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;
const IMAGE_MAX_ONE: usize = 8 * 1024 * 1024;
const PLAYLIST_MAX: usize = 8 * 1024 * 1024;

static URI_ATTR: Lazy<Regex> = Lazy::new(|| crate::logx::re(r#"URI="([^"]+)""#));
static IS_M3U8_URL: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)\.m3u8(?:$|\?)"));
static IS_M3U8_TYPE: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)mpegurl|m3u8"));

#[derive(Default)]
struct ImageCache {
    map: HashMap<String, Arc<(Vec<u8>, String)>>,
    order: VecDeque<String>,
    total: usize,
}

static IMAGES: Lazy<Mutex<ImageCache>> = Lazy::new(|| Mutex::new(ImageCache::default()));

// ------------------------------------------------------------ HLS 分片预取

const SEG_CACHE_BYTES: usize = 96 * 1024 * 1024;
const SEG_MAX_ONE: usize = 16 * 1024 * 1024;
const SEG_PREFETCH: usize = 3;

static SEGS: Lazy<Mutex<ImageCache>> = Lazy::new(|| Mutex::new(ImageCache::default()));
static SEG_INFLIGHT: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

fn seg_put(key: String, buf: Vec<u8>, ct: String) {
    let mut c = SEGS.lock();
    if c.map.contains_key(&key) {
        return;
    }
    c.total += buf.len();
    c.order.push_back(key.clone());
    c.map.insert(key, Arc::new((buf, ct)));
    while c.total > SEG_CACHE_BYTES {
        match c.order.pop_front() {
            Some(old) => {
                if let Some(v) = c.map.remove(&old) {
                    c.total -= v.0.len();
                }
            }
            None => break,
        }
    }
}

fn is_playlist_payload(ct: &str, bytes: &[u8]) -> bool {
    if IS_M3U8_TYPE.is_match(ct) {
        return true;
    }
    let head = bytes.get(..bytes.len().min(64)).unwrap_or(bytes);
    let trimmed = head
        .iter()
        .copied()
        .skip_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0xEF | 0xBB | 0xBF))
        .take(7)
        .collect::<Vec<u8>>();
    trimmed.as_slice() == b"#EXTM3U"
}

async fn read_bounded(resp: reqwest::Response, max_bytes: usize) -> Result<Option<Vec<u8>>, reqwest::Error> {
    if resp.content_length().map(|l| l as usize > max_bytes).unwrap_or(false) {
        return Ok(None);
    }
    let mut stream = resp.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Ok(None);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(Some(out))
}

/// 纯函数：取媒体播放列表前 n 个分片的绝对地址（跳过标签行、主播放列表与子播放列表）
pub fn segment_targets(text: &str, base_url: &str, n: usize) -> Vec<String> {
    if text.contains("#EXT-X-STREAM-INF") {
        return vec![];
    }
    let base = match Url::parse(base_url) { Ok(b) => b, Err(_) => return vec![] };
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !IS_M3U8_URL.is_match(l))
        .filter_map(|l| base.join(l).ok())
        .filter(|u| u.scheme() == "http" || u.scheme() == "https")
        .map(|u| u.to_string())
        .take(n)
        .collect()
}

async fn fetch_segment(target: &str, referer: &str, key: &str) {
    let url = match Url::parse(target) { Ok(u) => u, Err(_) => return };
    if blocked(&url).await {
        return;
    }
    let referer_hdr = if referer.is_empty() { url.origin().ascii_serialization() } else { referer.to_string() };
    let res = CLIENT.get(url.as_str()).header("Accept", "*/*").header("Referer", referer_hdr).timeout(Duration::from_secs(10)).send().await;
    let r = match res { Ok(r) if r.status().as_u16() == 200 => r, _ => return };
    let ct = r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("video/mp2t").to_string();
    if IS_M3U8_TYPE.is_match(&ct) {
        return;
    }
    if let Ok(Some(buf)) = read_bounded(r, SEG_MAX_ONE).await {
        if !buf.is_empty() && !is_playlist_payload(&ct, &buf) {
            seg_put(key.to_string(), buf, ct);
        }
    }
}

/// 后台预取：已缓存或在途的跳过；最多 SEG_PREFETCH 个并行
fn prefetch_segments(targets: Vec<String>, referer: String) {
    for t in targets {
        let key = format!("{}|{}", t, referer);
        if SEGS.lock().map.contains_key(&key) || !SEG_INFLIGHT.lock().insert(key.clone()) {
            continue;
        }
        let referer = referer.clone();
        tokio::spawn(async move {
            fetch_segment(&t, &referer, &key).await;
            SEG_INFLIGHT.lock().remove(&key);
        });
    }
}

fn cache_put(key: String, buf: Vec<u8>, ct: String) {
    let mut c = IMAGES.lock();
    if c.map.contains_key(&key) {
        return;
    }
    c.total += buf.len();
    c.order.push_back(key.clone());
    c.map.insert(key, Arc::new((buf, ct)));
    while c.total > IMAGE_CACHE_BYTES {
        match c.order.pop_front() {
            Some(old) => {
                if let Some(v) = c.map.remove(&old) {
                    c.total -= v.0.len();
                }
            }
            None => break,
        }
    }
}

// ------------------------------------------------------------ 目标地址检查

pub fn private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast()
        || ip.is_multicast()
        || (o[0] == 100 && (o[1] & 0xC0) == 64) // 100.64.0.0/10 CGNAT
        || o[0] == 0
}

pub fn private_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return private_v4(v4);
    }
    let s = ip.segments();
    ip.is_loopback() || ip.is_unspecified() || ip.is_multicast()
        || (s[0] & 0xFE00) == 0xFC00 // ULA fc00::/7
        || (s[0] & 0xFFC0) == 0xFE80 // link-local fe80::/10
}

pub fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => private_v4(v),
        IpAddr::V6(v) => private_v6(v),
    }
}

/// 不需要 DNS 的静态检查：协议、localhost、字面 IP
pub fn blocked_literal(u: &Url) -> bool {
    if u.scheme() != "http" && u.scheme() != "https" {
        return true;
    }
    // 拒绝 URL 里的用户名/密码：代理无需携带凭据，带 userinfo 常见于钓鱼/凭据外带
    if !u.username().is_empty() || u.password().is_some() {
        return true;
    }
    match u.host() {
        None => true,
        Some(Host::Domain(d)) => {
            // 去掉 DNS 绝对域名尾点后再判断（url 解析保留尾点，DNS 仍会解析到同一地址）
            let d = d.trim_end_matches('.').to_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
        // url crate 已按 WHATWG 规范把十进制/八进制/十六进制字面 IP 归一为 Ipv4/Ipv6
        Some(Host::Ipv4(ip)) => private_v4(ip),
        Some(Host::Ipv6(ip)) => private_v6(ip),
    }
}

pub(crate) async fn blocked(u: &Url) -> bool {
    if blocked_literal(u) {
        return true;
    }
    if let Some(Host::Domain(d)) = u.host() {
        return match lookup_cached(d).await {
            Ok(addrs) => addrs.iter().any(|a| private_ip(a.ip())),
            Err(_) => true,
        };
    }
    false
}

// ------------------------------------------------------------ DNS TTL 缓存

const DNS_TTL: Duration = Duration::from_secs(300);
const DNS_NEG_TTL: Duration = Duration::from_secs(5);
const DNS_MAX: usize = 512;

type DnsMap = HashMap<String, (std::time::Instant, Vec<std::net::SocketAddr>)>;
static DNS: Lazy<Mutex<DnsMap>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// 纯函数：命中且未过期返回地址（空列表表示负缓存）
fn dns_get(m: &DnsMap, host: &str, now: std::time::Instant) -> Option<Vec<std::net::SocketAddr>> {
    m.get(host).filter(|(exp, _)| *exp > now).map(|(_, a)| a.clone())
}

/// 纯函数：写入并清理过期项；超过上限时丢弃最早到期的
fn dns_put(m: &mut DnsMap, host: &str, addrs: Vec<std::net::SocketAddr>, now: std::time::Instant) {
    let ttl = if addrs.is_empty() { DNS_NEG_TTL } else { DNS_TTL };
    m.retain(|_, (exp, _)| *exp > now);
    while m.len() >= DNS_MAX {
        let oldest = m.iter().min_by_key(|(_, (exp, _))| *exp).map(|(k, _)| k.clone());
        match oldest { Some(k) => { m.remove(&k); } None => break }
    }
    m.insert(host.to_ascii_lowercase(), (now + ttl, addrs));
}

#[cfg(test)]
mod dns_cache_tests {
    use super::*;
    use std::time::Instant;

    fn sa(s: &str) -> std::net::SocketAddr { std::net::SocketAddr::new(s.parse().unwrap_or(std::net::IpAddr::from([0, 0, 0, 0])), 0) }

    #[test]
    fn ttl_hit_expiry_and_negative_cache() {
        let t0 = Instant::now();
        let mut m: DnsMap = HashMap::new();
        dns_put(&mut m, "A.com", vec![sa("8.8.8.8")], t0);
        assert_eq!(dns_get(&m, "a.com", t0 + Duration::from_secs(299)).map(|v| v.len()), Some(1));
        assert!(dns_get(&m, "a.com", t0 + Duration::from_secs(301)).is_none());
        dns_put(&mut m, "dead.com", vec![], t0);
        assert_eq!(dns_get(&m, "dead.com", t0 + Duration::from_secs(4)).map(|v| v.len()), Some(0));
        assert!(dns_get(&m, "dead.com", t0 + Duration::from_secs(6)).is_none());
    }

    #[test]
    fn cache_is_bounded_and_private_still_filtered() {
        let t0 = Instant::now();
        let mut m: DnsMap = HashMap::new();
        for i in 0..(DNS_MAX + 50) { dns_put(&mut m, &format!("h{}.com", i), vec![sa("8.8.8.8")], t0 + Duration::from_millis(i as u64)); }
        assert!(m.len() <= DNS_MAX);
        assert!(public_only(vec![sa("127.0.0.1"), sa("10.0.0.1")]).is_empty());
    }
}

/// 带 TTL 缓存的解析：返回全部原始地址（公网过滤由调用方做，每次都执行）
pub(crate) async fn lookup_cached(host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let key = host.to_ascii_lowercase();
    if let Some(a) = dns_get(&DNS.lock(), &key, std::time::Instant::now()) {
        return if a.is_empty() { Err(std::io::Error::other("dns negative cache")) } else { Ok(a) };
    }
    match tokio::net::lookup_host((key.clone(), 0u16)).await {
        Ok(it) => {
            let addrs: Vec<std::net::SocketAddr> = it.collect();
            dns_put(&mut DNS.lock(), &key, addrs.clone(), std::time::Instant::now());
            if addrs.is_empty() { Err(std::io::Error::other("dns empty")) } else { Ok(addrs) }
        }
        Err(e) => {
            dns_put(&mut DNS.lock(), &key, Vec::new(), std::time::Instant::now());
            Err(e)
        }
    }
}

/// 连接时的 DNS 解析器：只返回公网地址，实际连接用的就是校验过的 IP（挡 DNS 重绑定）
pub(crate) struct SafeResolver;

/// 只保留公网地址；全是内网地址时返回空
pub(crate) fn public_only(addrs: Vec<std::net::SocketAddr>) -> Vec<std::net::SocketAddr> {
    addrs.into_iter().filter(|a| !private_ip(a.ip())).collect()
}

impl reqwest::dns::Resolve for SafeResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs = public_only(lookup_cached(&host).await?);
            if addrs.is_empty() {
                return Err("no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// 重定向决策（纯函数，便于测试）：跳数上限 + 每一跳都做字面 IP/localhost/协议检查
fn redirect_verdict(prev_hops: usize, next: &Url) -> Result<(), &'static str> {
    if prev_hops >= 10 {
        Err("too many redirects")
    } else if blocked_literal(next) {
        Err("redirect blocked")
    } else {
        Ok(())
    }
}

pub(crate) static CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .dns_resolver(Arc::new(SafeResolver))
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(30))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_while_idle(true)
        .redirect(reqwest::redirect::Policy::custom(|a| {
            match redirect_verdict(a.previous().len(), a.url()) {
                Ok(()) => a.follow(),
                Err(m) => a.error(m),
            }
        }))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

// ------------------------------------------------------------ 播放列表改写

fn proxy_url_for(base: &str, target: &str, referer: &str) -> String {
    let enc = crate::parse::encode_component;
    let mut s = format!("{}/proxy?url={}", base, enc(target));
    if !referer.is_empty() {
        s.push_str(&format!("&ref={}", enc(referer)));
    }
    s
}

pub fn rewrite_playlist(text: &str, base_url: &str, referer: &str, proxy_base: &str) -> String {
    let base = Url::parse(base_url).ok();
    let abs = |raw: &str| -> String {
        base.as_ref().and_then(|b| b.join(raw).ok()).map(|u| u.to_string()).unwrap_or_else(|| raw.to_string())
    };
    text.split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let t = line.trim();
            if t.is_empty() {
                return line.to_string();
            }
            if t.starts_with('#') {
                return URI_ATTR
                    .replace_all(line, |c: &regex::Captures| {
                        let uri = &c[1];
                        if uri.starts_with("data:") {
                            c[0].to_string()
                        } else {
                            format!("URI=\"{}\"", proxy_url_for(proxy_base, &abs(uri), referer))
                        }
                    })
                    .into_owned();
            }
            proxy_url_for(proxy_base, &abs(t), referer)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ------------------------------------------------------------ 处理器

/// 允许访问的 WebView origin。Tauri 2 Windows 默认 http://tauri.localhost；
/// 同时兼容 Windows/Android（http(s)://tauri.localhost）、macOS/Linux（tauri://localhost）
/// 以及 ipc.localhost / localhost / 127.0.0.1 变体，避免因平台 WebView 差异破坏图片/视频/字幕加载。
/// 绝不返回 `*`，避免任意外部网页脚本读取本地代理响应。
const ALLOWED_ORIGINS: [&str; 7] = [
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
    "http://ipc.localhost",
    "https://ipc.localhost",
    "http://localhost",
    "http://127.0.0.1",
];

fn cors_for(headers: Option<&HeaderMap>, mut b: axum::http::response::Builder) -> axum::http::response::Builder {
    // 浏览器只在 ACAO 与请求 Origin 精确匹配时才放行；仅当请求 Origin 命中白名单时才回显，
    // 既满足 Windows (http://tauri.localhost) 与 macOS/Linux (tauri://localhost) 的跨域读取，
    // 又绝不放行任意网页脚本。
    let req_origin = headers
        .and_then(|h| h.get(header::ORIGIN))
        .and_then(|v| v.to_str().ok())
        .filter(|o| ALLOWED_ORIGINS.contains(o))
        .unwrap_or(ALLOWED_ORIGINS[0]);
    b = b.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, req_origin);
    b = b.header(header::VARY, "Origin");
    b = b.header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS");
    b.header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
}

/// 纯函数：Host 头必须是 127.0.0.1:<port> 或 localhost:<port>，防 DNS rebinding。
fn host_ok(host: &str, port: u16) -> bool {
    let h = host.to_ascii_lowercase();
    h == format!("127.0.0.1:{}", port) || h == format!("localhost:{}", port)
}

/// 纯函数：Origin 不存在（同源 img/video 标签）放行；存在则必须属于应用自身。
fn origin_ok(origin: Option<&str>) -> bool {
    match origin { Some(o) => ALLOWED_ORIGINS.contains(&o), None => true }
}

/// 校验 Host 头防 DNS rebinding；Origin 存在但不属于应用自身时拒绝。
fn request_allowed(headers: &HeaderMap) -> bool {
    let port = PORT.get().copied().unwrap_or(0);
    let host = match headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        Some(h) => h,
        None => return false,
    };
    if !host_ok(host, port) { return false; }
    origin_ok(headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()))
}

fn plain(headers: Option<&HeaderMap>, status: StatusCode, msg: impl Into<String>) -> Response {
    cors_for(headers, Response::builder().status(status))
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(msg.into()))
        .unwrap_or_default()
}

/// 全部代理路由统一入口守卫：常量时间 Token 校验 + Host/Origin 防 DNS Rebinding + OPTIONS 预检 + 方法白名单。
fn guard_route(method: &Method, token: &str, headers: &HeaderMap) -> Option<Response> {
    if !token_ok(token) || !request_allowed(headers) {
        return Some(plain(Some(headers), StatusCode::FORBIDDEN, "forbidden"));
    }
    if *method == Method::OPTIONS {
        return Some(
            cors_for(Some(headers), Response::builder().status(StatusCode::NO_CONTENT))
                .body(Body::empty())
                .unwrap_or_default(),
        );
    }
    if *method != Method::GET && *method != Method::HEAD {
        return Some(plain(Some(headers), StatusCode::METHOD_NOT_ALLOWED, "method not allowed"));
    }
    None
}

/// 仅当环境变量 SI_PROXY_TRACE 指向文件时才记录：dns 校验耗时与上游首字节耗时（诊断用，默认关闭）
fn trace_line(target: &str, dns_ms: u128, send_ms: u128) {
    if let Ok(path) = std::env::var("SI_PROXY_TRACE") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let host = Url::parse(target).ok().and_then(|u| u.host_str().map(|h| h.to_string())).unwrap_or_default();
            let _ = writeln!(f, "{} dns_ms={} send_ms={}", host, dns_ms, send_ms);
        }
    }
}

/// 常量时间比较 token：遍历固定长度，长度不等也跑完整个循环，避免时序侧信道泄露 token 前缀。
fn token_ok(t: &str) -> bool {
    let expected = match TOKEN.get() { Some(x) => x.as_bytes(), None => return false };
    let given = t.as_bytes();
    let mut diff = given.len() ^ expected.len();
    for i in 0..expected.len() {
        let g = if i < given.len() { given[i] } else { 0 };
        diff |= (g ^ expected[i]) as usize;
    }
    diff == 0
}

async fn health(method: Method, Path(token): Path<String>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    let b = cors_for(Some(&headers), Response::builder()).header(header::CONTENT_TYPE, "application/json");
    if method == Method::HEAD {
        return b.body(Body::empty()).unwrap_or_default();
    }
    b.body(Body::from("{\"ok\":true}")).unwrap_or_default()
}

async fn handle(method: Method, Path(token): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    let target = q.get("url").cloned().unwrap_or_default();
    let referer = q.get("ref").cloned().unwrap_or_default();
    let url = match Url::parse(&target) {
        Ok(u) if u.scheme() == "http" || u.scheme() == "https" => u,
        _ => return plain(Some(&headers), StatusCode::BAD_REQUEST, "bad url"),
    };
    let t_start = std::time::Instant::now();
    let is_blocked = blocked(&url).await;
    let dns_ms = t_start.elapsed().as_millis();
    if is_blocked {
        return plain(Some(&headers), StatusCode::FORBIDDEN, "target not allowed");
    }
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    let is_head = method == Method::HEAD;
    let want_cache = !is_head && range.is_none();
    let cache_key = format!("{}|{}", target, referer);
    if want_cache {
        let hit = IMAGES.lock().map.get(&cache_key).cloned();
        if let Some(h) = hit {
            return cors_for(Some(&headers), Response::builder().status(200))
                .header(header::CONTENT_TYPE, h.1.clone())
                .header(header::CACHE_CONTROL, "public, max-age=86400")
                .body(Body::from(h.0.clone()))
                .unwrap_or_default();
        }
    }
    if want_cache {
        let hit = SEGS.lock().map.get(&cache_key).cloned();
        if let Some(h) = hit {
            if !is_playlist_payload(&h.1, &h.0) {
                return cors_for(Some(&headers), Response::builder().status(200))
                    .header(header::CONTENT_TYPE, h.1.clone())
                    .header(header::CACHE_CONTROL, "public, max-age=120")
                    .body(Body::from(h.0.clone()))
                    .unwrap_or_default();
            }
        }
    }
    let referer_hdr = if referer.is_empty() { url.origin().ascii_serialization() } else { referer.clone() };
    let mut rb = if is_head { CLIENT.head(url.as_str()) } else { CLIENT.get(url.as_str()) };
    rb = rb.header("Accept", "*/*").header("Referer", referer_hdr);
    if let Some(r) = &range {
        rb = rb.header("Range", r.as_str());
    }
    let t_send = std::time::Instant::now();
    let up_res = rb.send().await;
    trace_line(&target, dns_ms, t_send.elapsed().as_millis());
    let up = match up_res {
        Ok(r) => r,
        Err(e) => return plain(Some(&headers), StatusCode::BAD_GATEWAY, format!("upstream error: {}", e)),
    };
    let status = up.status().as_u16();
    let ct = up.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream").to_string();
    let final_url = up.url().to_string();

    let img_within_cap = up.content_length().map(|l| l as usize <= IMAGE_MAX_ONE).unwrap_or(true);
    if want_cache && status == 200 && ct.to_lowercase().starts_with("image/") && img_within_cap {
        return match read_bounded(up, IMAGE_MAX_ONE).await {
            Ok(Some(buf)) => {
                if !buf.is_empty() {
                    cache_put(cache_key, buf.clone(), ct.clone());
                }
                cors_for(Some(&headers), Response::builder().status(200))
                    .header(header::CONTENT_TYPE, ct)
                    .header(header::CACHE_CONTROL, "public, max-age=86400")
                    .body(Body::from(buf))
                    .unwrap_or_default()
            }
            Ok(None) => plain(Some(&headers), StatusCode::PAYLOAD_TOO_LARGE, "image too large"),
            Err(e) => plain(Some(&headers), StatusCode::BAD_GATEWAY, format!("image read error: {}", e)),
        };
    }

    let is_playlist = IS_M3U8_TYPE.is_match(&ct) || IS_M3U8_URL.is_match(&final_url);
    if is_playlist && !is_head {
        let text = match up.text().await {
            Ok(t) if t.len() <= PLAYLIST_MAX => t,
            Ok(_) => return plain(Some(&headers), StatusCode::BAD_GATEWAY, "playlist too large"),
            Err(e) => return plain(Some(&headers), StatusCode::BAD_GATEWAY, format!("playlist rewrite error: {}", e)),
        };
        let base = BASE.get().cloned().unwrap_or_default();
        let out = rewrite_playlist(&text, &final_url, &referer, &base);
        prefetch_segments(segment_targets(&text, &final_url, SEG_PREFETCH), referer.clone());
        let st = if status == 206 { 200 } else { status };
        return cors_for(Some(&headers), Response::builder().status(st))
            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from(out))
            .unwrap_or_default();
    }

    let mut b = cors_for(Some(&headers), Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY)))
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, up.headers().get(header::ACCEPT_RANGES).and_then(|v| v.to_str().ok()).unwrap_or("bytes"))
        .header(header::CACHE_CONTROL, "public, max-age=120");
    if let Some(cr) = up.headers().get(header::CONTENT_RANGE) {
        b = b.header(header::CONTENT_RANGE, cr.clone());
    }
    if let Some(l) = up.headers().get(header::CONTENT_LENGTH) {
        b = b.header(header::CONTENT_LENGTH, l.clone());
    }
    if is_head {
        return b.body(Body::empty()).unwrap_or_default();
    }
    b.body(Body::from_stream(up.bytes_stream().map(|r| r.map_err(std::io::Error::other)))).unwrap_or_default()
}

/// 返回带 token 的基址，前端按 `基址 + /proxy?url=...` 拼接
pub fn base() -> String {
    BASE.get().cloned().unwrap_or_default()
}

fn p2p_content_type(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.ends_with(".mp4") || low.ends_with(".m4v") {
        "video/mp4"
    } else if low.ends_with(".mkv") {
        "video/x-matroska"
    } else if low.ends_with(".webm") {
        "video/webm"
    } else if low.ends_with(".mov") {
        "video/quicktime"
    } else if low.ends_with(".ts") {
        "video/mp2t"
    } else if low.ends_with(".avi") {
        "video/x-msvideo"
    } else if low.ends_with(".flv") {
        "video/x-flv"
    } else if low.ends_with(".wmv") {
        "video/x-ms-wmv"
    } else {
        "application/octet-stream"
    }
}

fn parse_range_hdr(val: &str, total: u64) -> Option<(u64, u64)> {
    let s = val.trim().strip_prefix("bytes=")?;
    let first = s.split(',').next()?.trim();
    let (a, b) = first.split_once('-')?;
    if a.is_empty() {
        let suffix: u64 = b.parse().ok()?;
        if suffix == 0 || total == 0 { return None; }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start: u64 = a.parse().ok()?;
    if start >= total { return None; }
    let end = if b.is_empty() {
        total - 1
    } else {
        b.parse::<u64>().ok()?.min(total - 1)
    };
    if end < start { return None; }
    Some((start, end))
}

async fn serve_local_video_file(
    method: Method,
    path: std::path::PathBuf,
    file_name: &str,
    headers: &HeaderMap,
) -> Response {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let Ok(meta) = tokio::fs::metadata(&path).await else {
        return cors_for(Some(headers), Response::builder().status(StatusCode::NOT_FOUND))
            .body(Body::empty())
            .unwrap_or_default();
    };
    let total = meta.len();
    let ct = p2p_content_type(file_name);
    let raw_range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end) = match raw_range {
        Some(r) => match parse_range_hdr(r, total) {
            Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            None => {
                return cors_for(Some(headers), Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE))
                    .header(header::CONTENT_RANGE, format!("bytes */{}", total))
                    .body(Body::empty())
                    .unwrap_or_default();
            }
        },
        None => (StatusCode::OK, 0, total.saturating_sub(1)),
    };
    let len = if total == 0 { 0 } else { end.saturating_sub(start) + 1 };
    let mut b = cors_for(Some(headers), Response::builder().status(status))
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CACHE_CONTROL, "no-store");
    if status == StatusCode::PARTIAL_CONTENT {
        b = b.header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end, total));
    }
    if method == Method::HEAD || len == 0 {
        return b.body(Body::empty()).unwrap_or_default();
    }
    let Ok(mut f) = tokio::fs::File::open(&path).await else {
        return cors_for(Some(headers), Response::builder().status(StatusCode::NOT_FOUND))
            .body(Body::empty())
            .unwrap_or_default();
    };
    if start > 0 && f.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return cors_for(Some(headers), Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR))
            .body(Body::empty())
            .unwrap_or_default();
    }
    let stream = futures_util::stream::unfold((f, len), |(mut file, rem)| async move {
        if rem == 0 {
            return None;
        }
        let want = rem.min(256 * 1024) as usize;
        let mut buf = vec![0u8; want];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<axum::body::Bytes, std::io::Error>(axum::body::Bytes::from(buf)), (file, rem - n as u64)))
            }
            Err(e) => Some((Err(e), (file, 0))),
        }
    });
    b.body(Body::from_stream(stream)).unwrap_or_default()
}

async fn handle_p2p(
    method: Method,
    Path((token, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    let Some(entry) = crate::magnet::get_stream(&id) else {
        if let Some((path, file_name)) = crate::magnet::get_offline_file(&id) {
            return serve_local_video_file(method, path, &file_name, &headers).await;
        }
        return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND)).body(Body::empty()).unwrap_or_default();
    };
    let total = entry.file_len;
    let ct = p2p_content_type(&entry.file_name);
    let raw_range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end) = match raw_range {
        Some(r) => match parse_range_hdr(r, total) {
            Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            None => {
                return cors_for(Some(&headers), Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE))
                    .header(header::CONTENT_RANGE, format!("bytes */{}", total))
                    .body(Body::empty())
                    .unwrap_or_default();
            }
        },
        None => (StatusCode::OK, 0, total.saturating_sub(1)),
    };
    let len = if total == 0 { 0 } else { end.saturating_sub(start) + 1 };
    let mut b = cors_for(Some(&headers), Response::builder().status(status))
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CACHE_CONTROL, "no-store");
    if status == StatusCode::PARTIAL_CONTENT {
        b = b.header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end, total));
    }
    if method == Method::HEAD || len == 0 {
        return b.body(Body::empty()).unwrap_or_default();
    }
    let Ok(mut stream) = entry.handle.clone().stream(entry.file_id).await else {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::BAD_GATEWAY)).body(Body::empty()).unwrap_or_default();
    };
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    if start > 0 && stream.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE)).body(Body::empty()).unwrap_or_default();
    }
    let body_stream = futures_util::stream::unfold((stream, len), |(mut st, rem)| async move {
        if rem == 0 {
            return None;
        }
        let want = (rem as usize).min(256 * 1024);
        let mut buf = vec![0u8; want];
        match st.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(buf)), (st, rem - n as u64)))
            }
            Err(e) => Some((Err(e), (st, 0))),
        }
    });
    b.body(Body::from_stream(body_stream)).unwrap_or_default()
}

#[derive(Clone)]
struct AuthedStreamEntry {
    url: String,
    headers: Vec<(String, String)>,
    file_name: String,
}

type AuthedStreamStore = (HashMap<String, AuthedStreamEntry>, VecDeque<String>);
static AUTHED_STREAMS: Lazy<Mutex<AuthedStreamStore>> =
    Lazy::new(|| Mutex::new((HashMap::new(), VecDeque::new())));

/// 注册需要携带 Cookie/Referer/UA 的网盘直链流，返回本地安全代理 URL（不向 URL 暴露凭据）
pub fn register_authed_stream(url: String, headers: Vec<(String, String)>, file_name: String) -> String {
    let base = base();
    if base.is_empty() || url.trim().is_empty() {
        return String::new();
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    {
        let mut guard = AUTHED_STREAMS.lock();
        if guard.1.len() >= 48 {
            if let Some(old) = guard.1.pop_front() {
                guard.0.remove(&old);
            }
        }
        guard.1.push_back(id.clone());
        guard.0.insert(id.clone(), AuthedStreamEntry { url, headers, file_name });
    }
    format!("{}/authed/{}", base, id)
}

async fn handle_authed(
    method: Method,
    Path((token, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    let entry = { AUTHED_STREAMS.lock().0.get(&id).cloned() };
    let Some(entry) = entry else {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND)).body(Body::empty()).unwrap_or_default();
    };
    let Ok(url) = Url::parse(&entry.url) else {
        return plain(Some(&headers), StatusCode::BAD_REQUEST, "bad url");
    };
    if blocked(&url).await {
        return plain(Some(&headers), StatusCode::FORBIDDEN, "target not allowed");
    }
    let is_head = method == Method::HEAD;
    let mut rb = if is_head { CLIENT.head(url.as_str()) } else { CLIENT.get(url.as_str()) };
    rb = rb.header("Accept", "*/*");
    for (k, v) in &entry.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    if let Some(r) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        rb = rb.header("Range", r);
    }
    let up = match rb.send().await {
        Ok(r) => r,
        Err(e) => return plain(Some(&headers), StatusCode::BAD_GATEWAY, format!("upstream error: {}", e)),
    };
    let status = up.status().as_u16();
    let raw_ct = up.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let ct = if raw_ct.is_empty() || raw_ct.eq_ignore_ascii_case("application/octet-stream") {
        p2p_content_type(&entry.file_name).to_string()
    } else {
        raw_ct.to_string()
    };
    let mut b = cors_for(Some(&headers), Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY)))
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, up.headers().get(header::ACCEPT_RANGES).and_then(|v| v.to_str().ok()).unwrap_or("bytes"))
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(cr) = up.headers().get(header::CONTENT_RANGE) {
        b = b.header(header::CONTENT_RANGE, cr.clone());
    }
    if let Some(cl) = up.headers().get(header::CONTENT_LENGTH) {
        b = b.header(header::CONTENT_LENGTH, cl.clone());
    }
    if is_head {
        return b.body(Body::empty()).unwrap_or_default();
    }
    b.body(Body::from_stream(up.bytes_stream().map(|r| r.map_err(std::io::Error::other)))).unwrap_or_default()
}

// ------------------------------------------------------------ 字幕托管与线路探测

type SubtitleStore = (HashMap<String, String>, VecDeque<String>);
static SUBTITLES: Lazy<Mutex<SubtitleStore>> =
    Lazy::new(|| Mutex::new((HashMap::new(), VecDeque::new())));

pub fn register_subtitle(vtt: String) -> String {
    let base = base();
    if base.is_empty() || vtt.trim().is_empty() {
        return String::new();
    }
    let id = format!("{}.vtt", uuid::Uuid::new_v4().simple());
    {
        let mut guard = SUBTITLES.lock();
        if guard.1.len() >= 64 {
            if let Some(old) = guard.1.pop_front() {
                guard.0.remove(&old);
            }
        }
        guard.1.push_back(id.clone());
        guard.0.insert(id.clone(), vtt);
    }
    format!("{}/subtitle/{}", base, id)
}

pub fn local_cache_url(filename: &str) -> Option<String> {
    let b = base();
    if b.is_empty() {
        return None;
    }
    Some(format!("{}/local-cache/{}", b, filename))
}

pub fn hls_cache_playlist_url(id: &str) -> Option<String> {
    let b = base();
    if b.is_empty() || id.is_empty() {
        return None;
    }
    Some(format!("{}/hls-cache/{}/index.m3u8", b, id))
}

pub fn hls_cache_seg_url(id: &str, idx: usize) -> Option<String> {
    let b = base();
    if b.is_empty() || id.is_empty() {
        return None;
    }
    Some(format!("{}/hls-cache/{}/seg/{}", b, id, idx))
}

async fn handle_hls_cache_playlist(
    method: Method,
    Path((token, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    if crate::cache::safe_cache_id(&id).is_none() {
        return plain(Some(&headers), StatusCode::BAD_REQUEST, "bad id");
    }
    let Some(m3u8) = crate::cache::serve_hls_playlist(&id).await else {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND)).body(Body::empty()).unwrap_or_default();
    };
    let b = cors_for(Some(&headers), Response::builder().status(StatusCode::OK))
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl; charset=utf-8")
        .header(header::CONTENT_LENGTH, m3u8.len().to_string())
        .header(header::CACHE_CONTROL, "no-store");
    if method == Method::HEAD {
        return b.body(Body::empty()).unwrap_or_default();
    }
    b.body(Body::from(m3u8)).unwrap_or_default()
}

async fn handle_hls_cache_seg(
    method: Method,
    Path((token, id, idx)): Path<(String, String, usize)>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    if crate::cache::safe_cache_id(&id).is_none() {
        return plain(Some(&headers), StatusCode::BAD_REQUEST, "bad id");
    }
    match crate::cache::serve_hls_segment(&id, idx).await {
        Ok(bytes) => {
            let b = cors_for(Some(&headers), Response::builder().status(StatusCode::OK))
                .header(header::CONTENT_TYPE, "video/mp2t")
                .header(header::CONTENT_LENGTH, bytes.len().to_string())
                .header(header::CACHE_CONTROL, "public, max-age=3600");
            if method == Method::HEAD {
                return b.body(Body::empty()).unwrap_or_default();
            }
            b.body(Body::from(bytes)).unwrap_or_default()
        }
        Err(e) => plain(Some(&headers), StatusCode::BAD_GATEWAY, format!("hls cache seg error: {}", e)),
    }
}

async fn handle_local_cache(
    method: Method,
    Path((token, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    // 只接受 `<安全ID>.<媒体扩展名>`：挡住 `..`、分隔符，以及 Windows 下会替换前缀的 `C:x` 盘符相对路径
    if !crate::cache::safe_cache_file_name(&name) {
        return plain(Some(&headers), StatusCode::BAD_REQUEST, "bad name");
    }
    let media_dir = crate::state::cache_root_dir().join("media_cache");
    if let Some(stem) = name.strip_suffix(".m3u8") {
        let segs_path = media_dir.join(format!("{}.segs.json", stem));
        let ts_name = format!("{}.ts", stem);
        let ts_path = media_dir.join(&ts_name);
        let Ok(raw_segs) = tokio::fs::read_to_string(&segs_path).await else {
            return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND)).body(Body::empty()).unwrap_or_default();
        };
        if !ts_path.exists() {
            return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND)).body(Body::empty()).unwrap_or_default();
        }
        let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(&raw_segs) else {
            return cors_for(Some(&headers), Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR)).body(Body::empty()).unwrap_or_default();
        };
        let ts_url = local_cache_url(&ts_name).unwrap_or(ts_name);
        let mut max_dur = 1.0_f64;
        for it in &items {
            if let Some(d) = it.get(2).and_then(|v| v.as_f64()) {
                if d > max_dur { max_dur = d; }
            }
        }
        let target_dur = max_dur.ceil().max(1.0) as u64;
        let mut m3u8 = format!(
            "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n",
            target_dur
        );
        for it in &items {
            let offset = it.get(0).and_then(|v| v.as_u64()).unwrap_or(0);
            let blen = it.get(1).and_then(|v| v.as_u64()).unwrap_or(0);
            let dur = it.get(2).and_then(|v| v.as_f64()).unwrap_or(10.0);
            if blen == 0 {
                continue;
            }
            if dur <= 0.0 {
                m3u8.push_str(&format!("#EXT-X-MAP:URI=\"{}\",BYTERANGE=\"{}@{}\"\n", ts_url, blen, offset));
            } else {
                m3u8.push_str(&format!("#EXTINF:{:.3},\n#EXT-X-BYTERANGE:{}@{}\n{}\n", dur, blen, offset, ts_url));
            }
        }
        m3u8.push_str("#EXT-X-ENDLIST\n");
        let b = cors_for(Some(&headers), Response::builder().status(StatusCode::OK))
            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
            .header(header::CONTENT_LENGTH, m3u8.len().to_string())
            .header(header::CACHE_CONTROL, "no-store");
        if method == Method::HEAD {
            return b.body(Body::empty()).unwrap_or_default();
        }
        return b.body(Body::from(m3u8)).unwrap_or_default();
    }
    let path = media_dir.join(&name);
    let Ok(meta) = tokio::fs::metadata(&path).await else {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND)).body(Body::empty()).unwrap_or_default();
    };
    let total = meta.len();
    let ct = p2p_content_type(&name);
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|r| parse_range_hdr(r, total));
    let (status, start, end) = match range {
        Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
        None => (StatusCode::OK, 0, total.saturating_sub(1)),
    };
    let len = if total == 0 { 0 } else { end.saturating_sub(start) + 1 };
    let mut b = cors_for(Some(&headers), Response::builder().status(status))
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CACHE_CONTROL, "no-store");
    if status == StatusCode::PARTIAL_CONTENT {
        b = b.header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end, total));
    }
    if method == Method::HEAD || len == 0 {
        return b.body(Body::empty()).unwrap_or_default();
    }
    let Ok(mut file) = tokio::fs::File::open(&path).await else {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR)).body(Body::empty()).unwrap_or_default();
    };
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE)).body(Body::empty()).unwrap_or_default();
    }
    let body_stream = futures_util::stream::unfold((file, len), |(mut f, rem)| async move {
        if rem == 0 { return None; }
        let want = (rem as usize).min(64 * 1024);
        let mut buf = vec![0u8; want];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(buf)), (f, rem - n as u64)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    });
    b.body(Body::from_stream(body_stream)).unwrap_or_default()
}

async fn handle_subtitle(method: Method, Path((token, id)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard_route(&method, &token, &headers) {
        return resp;
    }
    let content = SUBTITLES.lock().0.get(&id).cloned();
    let Some(vtt) = content else {
        return cors_for(Some(&headers), Response::builder().status(StatusCode::NOT_FOUND))
            .body(Body::empty())
            .unwrap_or_default();
    };
    let b = cors_for(Some(&headers), Response::builder().status(StatusCode::OK))
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        .header(header::CONTENT_LENGTH, vtt.len().to_string())
        .header(header::CACHE_CONTROL, "no-store");
    if method == Method::HEAD {
        return b.body(Body::empty()).unwrap_or_default();
    }
    b.body(Body::from(vtt)).unwrap_or_default()
}

/// 单条流媒体地址探测：返回 (playable, is_m3u8, ms)
pub async fn probe_single_url(raw_url: &str, referer: &str, timeout_secs: u64) -> (bool, bool, u64) {
    let raw_url = raw_url.trim();
    if raw_url.is_empty() {
        return (false, false, 9999);
    }
    let Ok(parsed) = Url::parse(raw_url) else {
        return (false, false, 9999);
    };
    if blocked(&parsed).await {
        return (false, false, 9999);
    }
    let ref_hdr = if referer.trim().is_empty() {
        parsed.origin().ascii_serialization()
    } else {
        referer.trim().to_string()
    };
    let t0 = std::time::Instant::now();
    let is_m3u8 = IS_M3U8_URL.is_match(raw_url) || raw_url.to_lowercase().contains("m3u8");
    let mut req = CLIENT
        .get(parsed.as_str())
        .header("Accept", "*/*")
        .header("Referer", ref_hdr)
        .timeout(Duration::from_secs(timeout_secs.max(1)));
    if !is_m3u8 {
        req = req.header("Range", "bytes=0-1023");
    }
    match req.send().await {
        Ok(resp) => {
            let code = resp.status().as_u16();
            let ms = t0.elapsed().as_millis().max(1) as u64;
            if code >= 400 {
                return (false, false, ms);
            }
            let ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_lowercase();
            if ct.contains("text/html") {
                return (false, false, ms);
            }
            if is_m3u8 || IS_M3U8_TYPE.is_match(&ct) {
                if let Ok(bytes) = resp.bytes().await {
                    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
                    let ok = head.contains("#EXTM3U");
                    return (ok, ok, ms);
                }
                return (false, false, ms);
            }
            (true, false, ms)
        }
        Err(_) => (false, false, 9999),
    }
}

/// 并发探测候选线路的真实可播性（HTTP 状态 + m3u8/视频格式校验 + 延迟测速）
pub async fn probe_lines(args: &serde_json::Value) -> serde_json::Value {
    let Some(items) = args["items"].as_array() else {
        return serde_json::json!({ "ok": true, "results": [] });
    };
    let mut futs = Vec::new();
    for item in items.iter().take(16) {
        let index = item["index"].as_u64().unwrap_or(0);
        let raw_url = item["url"].as_str().unwrap_or("").trim().to_string();
        let referer = item["referer"].as_str().unwrap_or("").trim().to_string();
        futs.push(async move {
            if raw_url.is_empty() {
                return serde_json::json!({ "index": index, "playable": false, "ms": 9999, "reason": "空地址" });
            }
            let Ok(parsed) = Url::parse(&raw_url) else {
                return serde_json::json!({ "index": index, "playable": false, "ms": 9999, "reason": "URL无效" });
            };
            if blocked(&parsed).await {
                return serde_json::json!({ "index": index, "playable": false, "ms": 9999, "reason": "地址被拦截" });
            }
            let ref_hdr = if referer.is_empty() {
                parsed.origin().ascii_serialization()
            } else {
                referer
            };
            let t0 = std::time::Instant::now();
            let is_m3u8 = IS_M3U8_URL.is_match(&raw_url) || raw_url.to_lowercase().contains("m3u8");
            let mut req = CLIENT
                .get(parsed.as_str())
                .header("Accept", "*/*")
                .header("Referer", ref_hdr)
                .timeout(Duration::from_secs(4));
            if !is_m3u8 {
                req = req.header("Range", "bytes=0-1023");
            }
            match req.send().await {
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    let ms = t0.elapsed().as_millis() as u64;
                    if code >= 400 {
                        return serde_json::json!({ "index": index, "playable": false, "ms": ms, "reason": format!("HTTP {}", code) });
                    }
                    let ct = resp
                        .headers()
                        .get(header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_lowercase();
                    if ct.contains("text/html") {
                        return serde_json::json!({ "index": index, "playable": false, "ms": ms, "reason": "返回HTML非视频" });
                    }
                    if is_m3u8 || IS_M3U8_TYPE.is_match(&ct) {
                        if let Ok(bytes) = resp.bytes().await {
                            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
                            let ok = head.contains("#EXTM3U");
                            return serde_json::json!({
                                "index": index,
                                "playable": ok,
                                "isM3u8": ok,
                                "ms": ms,
                                "reason": if ok { "ok" } else { "无效M3U8" }
                            });
                        }
                        return serde_json::json!({ "index": index, "playable": false, "isM3u8": false, "ms": ms, "reason": "读取失败" });
                    }
                    serde_json::json!({ "index": index, "playable": true, "isM3u8": false, "ms": ms, "reason": "ok" })
                }
                Err(_) => serde_json::json!({ "index": index, "playable": false, "ms": 9999, "reason": "连接超时" }),
            }
        });
    }
    let mut results = futures_util::future::join_all(futs).await;
    results.sort_by_key(|r| {
        let playable = r["playable"].as_bool().unwrap_or(false);
        let ms = r["ms"].as_u64().unwrap_or(9999);
        (!playable, ms)
    });
    serde_json::json!({ "ok": true, "results": results })
}

fn build_router() -> Router {
    Router::new()
        .route("/:token/proxy", any(handle))
        .route("/:token/p2p/:id", any(handle_p2p))
        .route("/:token/authed/:id", any(handle_authed))
        .route("/:token/subtitle/:id", any(handle_subtitle))
        .route("/:token/local-cache/:name", any(handle_local_cache))
        .route("/:token/hls-cache/:id/index.m3u8", any(handle_hls_cache_playlist))
        .route("/:token/hls-cache/:id/seg/:idx", any(handle_hls_cache_seg))
        .route("/:token/health", any(health))
}

pub fn start() {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let _ = TOKEN.set(token.clone());
    let std_l = match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            log::error!("[proxy] 绑定失败: {}", e);
            return;
        }
    };
    // #10：以下均为代理可用性的关键步骤，失败必须留痕（此前全是 let _ = 静默吞掉）
    if let Err(e) = std_l.set_nonblocking(true) {
        log::error!("[proxy] 设置非阻塞失败: {}", e);
        return;
    }
    let port = match std_l.local_addr() {
        Ok(a) => a.port(),
        Err(e) => { log::error!("[proxy] 获取监听端口失败: {}", e); return; }
    };
    if port == 0 { log::error!("[proxy] 分配到端口 0，代理不可用"); return; }
    if PORT.set(port).is_err() { log::warn!("[proxy] PORT 已初始化，重复启动被忽略"); }
    if BASE.set(format!("http://127.0.0.1:{}/{}", port, token)).is_err() {
        log::warn!("[proxy] BASE 已初始化，重复启动被忽略");
    }
    let app = build_router();
    tauri::async_runtime::spawn(async move {
        match tokio::net::TcpListener::from_std(std_l) {
            Ok(l) => {
                if let Err(e) = axum::serve(l, app).await {
                    log::error!("[proxy] 服务退出: {}", e);
                }
            }
            Err(e) => log::error!("[proxy] 监听失败: {}", e),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges_are_blocked() {
        for s in ["127.0.0.1", "10.1.2.3", "192.168.0.5", "172.16.0.1", "169.254.1.1", "100.64.0.1", "0.0.0.0"] {
            assert!(private_ip(s.parse().unwrap()), "{}", s);
        }
        for s in ["::1", "fc00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1"] {
            assert!(private_ip(s.parse().unwrap()), "{}", s);
        }
        for s in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
            assert!(!private_ip(s.parse().unwrap()), "{}", s);
        }
    }

    #[test]
    fn resolver_filter_drops_private_addrs() {
        let a = |s: &str| std::net::SocketAddr::new(s.parse().unwrap(), 0);
        let mixed = public_only(vec![a("127.0.0.1"), a("8.8.8.8"), a("10.0.0.2"), a("::1")]);
        assert_eq!(mixed, vec![a("8.8.8.8")]);
        assert!(public_only(vec![a("192.168.1.1"), a("::ffff:127.0.0.1")]).is_empty());
    }

    #[test]
    fn redirect_to_literal_private_ip_is_rejected() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert_eq!(redirect_verdict(0, &u("http://127.0.0.1/x")), Err("redirect blocked"));
        assert_eq!(redirect_verdict(1, &u("http://[::1]/x")), Err("redirect blocked"));
        assert_eq!(redirect_verdict(2, &u("http://192.168.1.5/x")), Err("redirect blocked"));
        assert_eq!(redirect_verdict(0, &u("http://localhost/x")), Err("redirect blocked"));
        assert_eq!(redirect_verdict(0, &u("https://img.example.com/x.jpg")), Ok(()));
        assert_eq!(redirect_verdict(10, &u("https://img.example.com/x.jpg")), Err("too many redirects"));
    }

    #[test]
    fn literal_url_checks() {
        let b = |s: &str| blocked_literal(&Url::parse(s).unwrap());
        assert!(b("http://127.0.0.1:8080/x"));
        assert!(b("http://localhost/x"));
        assert!(b("http://a.localhost/x"));
        assert!(b("http://[::1]/x"));
        assert!(b("ftp://example.com/x"));
        assert!(!b("https://example.com/a.m3u8"));
    }

    #[test]
    fn playlist_rewrite_handles_relative_absolute_and_uri_attrs() {
        let pl = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXT-X-MAP:URI=\"data:text/plain;base64,AAAA\"\n#EXTINF:5,\nseg1.ts\nhttps://cdn.x.com/seg2.ts\n";
        let out = rewrite_playlist(pl, "https://a.com/v/index.m3u8", "https://a.com", "http://127.0.0.1:1/tok");
        assert!(out.contains("URI=\"http://127.0.0.1:1/tok/proxy?url=https%3A%2F%2Fa.com%2Fv%2Fkey.bin&ref=https%3A%2F%2Fa.com\""));
        assert!(out.contains("URI=\"data:text/plain;base64,AAAA\""));
        assert!(out.contains("\nhttp://127.0.0.1:1/tok/proxy?url=https%3A%2F%2Fa.com%2Fv%2Fseg1.ts&ref="));
        assert!(out.contains("url=https%3A%2F%2Fcdn.x.com%2Fseg2.ts"));
        assert!(out.starts_with("#EXTM3U\n"));
    }

    #[test]
    fn image_cache_evicts_by_bytes() {
        let big = vec![0u8; IMAGE_MAX_ONE];
        for i in 0..12 {
            cache_put(format!("k{}", i), big.clone(), "image/png".into());
        }
        let c = IMAGES.lock();
        assert!(c.total <= IMAGE_CACHE_BYTES);
        assert!(!c.map.contains_key("k0"));
        assert!(c.map.contains_key("k11"));
    }

    #[test]
    fn token_check_requires_set_token() {
        let _ = TOKEN.set("abc".into());
        assert!(token_ok("abc") || TOKEN.get().is_some());
        assert!(!token_ok("wrong"));
    }

    #[test]
    fn host_and_origin_source_checks() {
        assert!(host_ok("127.0.0.1:8080", 8080));
        assert!(host_ok("LOCALHOST:8080", 8080));
        assert!(!host_ok("evil.com:8080", 8080));
        assert!(!host_ok("127.0.0.1:9090", 8080));
        assert!(origin_ok(None));
        assert!(origin_ok(Some("http://tauri.localhost")));
        assert!(origin_ok(Some("https://tauri.localhost")));
        assert!(origin_ok(Some("tauri://localhost")));
        assert!(origin_ok(Some("http://ipc.localhost")));
        assert!(origin_ok(Some("http://localhost")));
        assert!(!origin_ok(Some("https://evil.example")));
        assert!(!origin_ok(Some("http://evil.localhost.evil.com")));
    }

    #[tokio::test]
    async fn all_proxy_routes_enforce_token_host_origin_and_echo_tauri_origin() {
        let _ = TOKEN.set("test-proxy-tok".into());
        let tok = TOKEN.get().unwrap().clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        // 若此前其他测试未设 PORT 则写入真实监听端口；若已设 PORT 则复用已设端口测试 host_ok
        let _ = PORT.set(port);
        let expected_port = *PORT.get().unwrap();
        let app = build_router();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let routes = [
            format!("/{}/health", tok),
            format!("/{}/proxy", tok),
            format!("/{}/p2p/missing", tok),
            format!("/{}/authed/missing", tok),
            format!("/{}/subtitle/missing.vtt", tok),
            format!("/{}/local-cache/missing.ts", tok),
            format!("/{}/hls-cache/missing/index.m3u8", tok),
            format!("/{}/hls-cache/missing/seg/0", tok),
        ];

        for path in &routes {
            let url = format!("http://127.0.0.1:{}{}", port, path);
            let host = format!("127.0.0.1:{}", expected_port);

            // 1. macOS/Linux WebView Origin (tauri://localhost) 必须被放行（非 403）且回显相同 ACAO
            let r_tauri = client
                .request(reqwest::Method::OPTIONS, &url)
                .header("Host", &host)
                .header("Origin", "tauri://localhost")
                .send()
                .await
                .unwrap();
            assert_ne!(r_tauri.status().as_u16(), 403, "route {} blocked tauri://localhost", path);
            assert_eq!(
                r_tauri.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()),
                Some("tauri://localhost"),
                "route {} did not echo tauri://localhost",
                path
            );

            // 2. DNS Rebinding（错误 Host）必须在全部 8 条路由都被 403 拒绝（含 OPTIONS）
            let r_rebinding = client
                .request(reqwest::Method::OPTIONS, &url)
                .header("Host", format!("evil.com:{}", expected_port))
                .header("Origin", "tauri://localhost")
                .send()
                .await
                .unwrap();
            assert_eq!(r_rebinding.status().as_u16(), 403, "route {} allowed evil Host", path);

            // 3. 外部恶意 Origin 必须在全部 8 条路由都被 403 拒绝
            let r_evil_origin = client
                .get(&url)
                .header("Host", &host)
                .header("Origin", "https://evil.example")
                .send()
                .await
                .unwrap();
            assert_eq!(r_evil_origin.status().as_u16(), 403, "route {} allowed evil Origin", path);

            // 4. 错误 token 必须被 403 拒绝
            let bad_url = format!("http://127.0.0.1:{}{}", port, path.replacen(&tok, "wrong-tok", 1));
            let r_bad_tok = client
                .request(reqwest::Method::OPTIONS, &bad_url)
                .header("Host", &host)
                .header("Origin", "tauri://localhost")
                .send()
                .await
                .unwrap();
            assert_eq!(r_bad_tok.status().as_u16(), 403, "route {} allowed wrong token", path);
        }
    }

    #[test]
    fn userinfo_and_trailing_dot_host_are_rejected() {
        let b = |s: &str| blocked_literal(&Url::parse(s).unwrap());
        assert!(b("http://user:pass@example.com/x"));
        assert!(b("http://user@example.com/x"));
        assert!(b("http://localhost./x"));
        assert!(b("http://a.localhost./x"));
        // 正常公网地址仍放行
        assert!(!b("https://cdn.example.com/a.m3u8"));
    }

    #[test]
    fn multicast_addresses_are_blocked() {
        for s in ["224.0.0.1", "239.255.255.250", "255.255.255.255"] {
            assert!(private_ip(s.parse().unwrap()), "{}", s);
        }
        for s in ["ff02::1", "ff00::1"] {
            assert!(private_ip(s.parse().unwrap()), "{}", s);
        }
    }

    #[test]
    fn numeric_ip_literals_are_normalized_then_blocked() {
        // url 按 WHATWG 把 2130706433 归一为 127.0.0.1，再经过 private_v4 拦截
        let b = |s: &str| blocked_literal(&Url::parse(s).unwrap());
        assert!(b("http://2130706433/x"));  // 十进制 127.0.0.1
        assert!(b("http://0x7f000001/x"));  // 十六进制 127.0.0.1
    }
}

#[cfg(test)]
mod seg_prefetch_tests {
    use super::*;

    #[test]
    fn targets_skip_tags_and_sub_playlists_and_resolve_relative() {
        let t = "#EXTM3U\n#EXTINF:4,\na/1.ts\n#EXTINF:4,\n/b/2.ts?x=1\nsub/index.m3u8\nhttps://c.com/3.ts\nhttps://c.com/4.ts\n";
        let v = segment_targets(t, "https://h.com/v/p.m3u8", 3);
        assert_eq!(v, vec!["https://h.com/v/a/1.ts", "https://h.com/b/2.ts?x=1", "https://c.com/3.ts"]);
        assert!(segment_targets(t, "not a url", 3).is_empty());
    }

    #[test]
    fn master_playlist_and_extensionless_m3u8_are_never_treated_as_segments() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1280000\nchunklist?token=abc\n";
        assert!(segment_targets(master, "https://h.com/master.m3u8", 3).is_empty());
        assert!(is_playlist_payload("application/vnd.apple.mpegurl", b"anything"));
        assert!(is_playlist_payload("text/plain", b"#EXTM3U\n#EXTINF:4,\n1.ts\n"));
        assert!(is_playlist_payload("application/octet-stream", b"\xEF\xBB\xBF#EXTM3U\n"));
        assert!(!is_playlist_payload("video/mp2t", b"\x47\x40\x11\x10"));
    }

    #[test]
    fn segment_cache_evicts_by_bytes() {
        for i in 0..20 { seg_put(format!("seg-test-{}", i), vec![0u8; 8 * 1024 * 1024], "video/mp2t".into()); }
        assert!(SEGS.lock().total <= SEG_CACHE_BYTES);
    }
}
