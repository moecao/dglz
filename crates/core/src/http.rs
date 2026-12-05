//! HTTP 封装：超时、体积上限、编码探测（UTF-8 BOM / Content-Type charset / GBK 回退）。

use once_cell::sync::Lazy;
use std::time::Duration;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";

/// 单次响应体上限，防止恶意或异常源撑爆内存
pub const MAX_BODY: usize = 64 * 1024 * 1024;

pub static CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        // #19：关闭 reqwest 自动重定向——它对 Location 的 host/IP 不做任何校验，
        // 恶意源可用 302 把请求引向 127.0.0.1 / 169.254.169.254 造成 SSRF。
        // 改由 send() 手动逐跳校验后跟随，并用 SafeResolver 挡连接期 DNS 重绑定。
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(std::sync::Arc::new(crate::proxy::SafeResolver))
        .connect_timeout(Duration::from_secs(8))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_while_idle(true)
        .build()
        .unwrap_or_else(|e| {
            // #10：构建失败会丢掉 UA/超时/重定向/keepalive 全部保护配置，必须留痕
            log::error!("[http] 构建客户端失败，回退到默认客户端: {}", e);
            // #19：即便兜底也不能启用自动重定向，否则仍可被 302 引导 SSRF
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .dns_resolver(std::sync::Arc::new(crate::proxy::SafeResolver))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
});

#[cfg(test)]
static TEST_LOCAL_CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .unwrap()
});

/// 从站点 api 地址提取去重后的源站（scheme://host:port），最多 max 个，仅 http/https
pub fn prewarm_origins(apis: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in apis {
        if let Ok(u) = url::Url::parse(a) {
            if u.scheme() != "http" && u.scheme() != "https" { continue; }
            let o = u.origin().ascii_serialization();
            if !out.contains(&o) { out.push(o); }
            if out.len() >= max { break; }
        }
    }
    out
}

/// 连接预热：后台对源站发 HEAD，完成 DNS/TCP/TLS 握手并让连接进池。不在 tokio 运行时内则跳过。
pub fn prewarm(origins: Vec<String>) {
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        for o in origins {
            h.spawn(async move {
                let _ = CLIENT.head(o.as_str()).timeout(Duration::from_secs(5)).send().await;
            });
        }
    }
}

pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..400).contains(&self.status)
    }
}

#[derive(Default, Clone)]
pub struct Opts {
    pub headers: Vec<(String, String)>,
    pub timeout_secs: u64,
    pub post_body: Option<String>,
    #[cfg(test)]
    pub allow_local_in_tests: bool,
}

impl Opts {
    pub fn new(headers: Vec<(String, String)>, timeout_secs: u64, post_body: Option<String>) -> Self {
        Self {
            headers,
            timeout_secs,
            post_body,
            #[cfg(test)]
            allow_local_in_tests: false,
        }
    }
}

/// #19：判断 IP 是否为不可作为重定向目标的地址（环回/私网/链路本地/云元数据/CGNAT/组播/保留）。
/// 字面 IPv4-mapped IPv6 先拆成 v4 再判定，避免绕过。
#[cfg(test)]
fn ip_is_unsafe(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr::{V4, V6};
    match ip {
        V4(v) => {
            let o = v.octets();
            v.is_loopback() || v.is_private() || v.is_link_local()
                || v.is_unspecified() || v.is_broadcast() || v.is_multicast()
                || (o[0] == 169 && o[1] == 254)          // 云元数据 / link-local
                || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT 100.64/10
                || o[0] == 0                             // 0.0.0.0/8
        }
        V6(v) => {
            if let Some(mapped) = v.to_ipv4() { return ip_is_unsafe(V4(mapped)); }
            let s = v.segments();
            v.is_loopback() || v.is_unspecified() || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00             // ULA fc00::/7
                || (s[0] & 0xffc0) == 0xfe80             // link-local fe80::/10
        }
    }
}

/// #19：校验首跳及重定向目标地址（纯异步，不阻塞 Tokio worker）。
/// 规则：scheme 仅 http/https、拒 userinfo、拒字面内网/保留/环回/云元数据 IP；
/// 跨 origin 或首跳时异步解析 DNS，所有解析地址必须为公网地址。
async fn redirect_target_ok(base: &url::Url, initial_origin: &str, location: &str) -> Result<url::Url, String> {
    let next = base.join(location).map_err(|_| "无效的重定向地址".to_string())?;
    match next.scheme() {
        "http" | "https" => {}
        _ => return Err("不支持的重定向协议".into()),
    }
    if !next.username().is_empty() || next.password().is_some() {
        return Err("重定向地址包含用户信息".into());
    }
    if crate::proxy::blocked_literal(&next) {
        return Err("重定向目标为内网/保留地址".into());
    }
    if next.origin().ascii_serialization() == initial_origin {
        return Ok(next);
    }
    if crate::proxy::blocked(&next).await {
        return Err("重定向目标解析到内网/保留地址或不可达".into());
    }
    Ok(next)
}

#[cfg(test)]
static LOCAL_MOCK_ALLOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) struct LocalMockGuard;

#[cfg(test)]
impl Drop for LocalMockGuard {
    fn drop(&mut self) {
        LOCAL_MOCK_ALLOW.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
pub(crate) fn allow_local_mock_in_tests() -> LocalMockGuard {
    LOCAL_MOCK_ALLOW.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    LocalMockGuard
}

#[cfg(test)]
fn local_allowed(opts: &Opts) -> bool {
    opts.allow_local_in_tests || LOCAL_MOCK_ALLOW.load(std::sync::atomic::Ordering::SeqCst) > 0
}

async fn validate_first_hop(u: &url::Url, _opts: &Opts) -> Result<(), String> {
    match u.scheme() {
        "http" | "https" => {}
        _ => return Err("不支持的协议".into()),
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("URL 包含用户信息".into());
    }
    #[cfg(test)]
    if _opts.allow_local_in_tests {
        return Ok(());
    }
    if crate::proxy::blocked(u).await {
        return Err("目标地址为内网/保留地址或域名不可达".into());
    }
    Ok(())
}

/// 最大手动重定向跳数，与原先 reqwest::Policy::limited(10) 保持一致
const MAX_REDIRECTS: usize = 10;

pub async fn request(url: &str, opts: &Opts) -> Result<Response, String> {
    let mut res = send(url, opts).await?;
    let status = res.status().as_u16();
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| format!("读取失败: {}", e))? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err("响应体过大".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Response { status, content_type, body })
}

/// 发起请求并手动逐跳跟随重定向（每跳 SSRF 校验），返回最终非重定向响应；响应体由调用方自行流式读取
/// （大文件下载用它边读边写盘，避免受 `MAX_BODY` 内存上限约束）。
pub async fn send(url: &str, opts: &Opts) -> Result<reqwest::Response, String> {
    let secs = if opts.timeout_secs == 0 { 12 } else { opts.timeout_secs };
    let initial_origin = url::Url::parse(url)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default();
    let mut current = url.to_string();
    let mut post_body = opts.post_body.clone();

    for hop in 0..=MAX_REDIRECTS {
        let parsed = url::Url::parse(&current).map_err(|_| "无效的 URL".to_string())?;
        if hop == 0 {
            #[cfg(test)]
            let skip_ssrf = local_allowed(opts);
            #[cfg(not(test))]
            let skip_ssrf = false;
            if !skip_ssrf {
                validate_first_hop(&parsed, opts).await?;
            }
        }
        #[cfg(test)]
        let client: &reqwest::Client = if local_allowed(opts) { &TEST_LOCAL_CLIENT } else { &CLIENT };
        #[cfg(not(test))]
        let client: &reqwest::Client = &CLIENT;
        let mut rb = if post_body.is_some() { client.post(current.as_str()) } else { client.get(current.as_str()) };
        for (k, v) in &opts.headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        if let Some(b) = &post_body {
            rb = rb.body(b.clone());
        }
        let res = rb
            .timeout(Duration::from_secs(secs))
            .send()
            .await
            .map_err(|e| format!("请求失败: {}", e))?;
        let status = res.status().as_u16();

        // 手动跟随 3xx：逐跳校验 Location，避免自动重定向把请求引向内网/元数据（SSRF）
        if (300..400).contains(&status) {
            if let Some(loc) = res.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) {
                if hop < MAX_REDIRECTS {
                    #[cfg(test)]
                    let next = if local_allowed(opts) {
                        parsed.join(loc).map_err(|_| "无效的重定向地址".to_string())?
                    } else {
                        redirect_target_ok(&parsed, &initial_origin, loc).await?
                    };
                    #[cfg(not(test))]
                    let next = redirect_target_ok(&parsed, &initial_origin, loc).await?;
                    log::debug!("[http] 跟随重定向 {} -> {}", current, next);
                    current = next.to_string();
                    post_body = None; // 重定向后转 GET，避免原始 POST 内容泄露到新目标
                    continue;
                }
                return Err("重定向次数过多".into());
            }
        }
        return Ok(res);
    }
    Err("重定向次数过多".into())
}

/// 从 Content-Type 头里提取 charset 标签
fn charset_from_content_type(content_type: &str) -> Option<String> {
    let lower = content_type.to_ascii_lowercase();
    let pos = lower.find("charset=")?;
    let label = lower[pos + 8..].split(';').next().unwrap_or("").trim().trim_matches('"').trim_matches('\'');
    if label.is_empty() { return None; }
    Some(label.to_string())
}

/// 从 HTML 头部的 <meta> 标签里提取 charset（只扫前 4KB，避免遍历整份响应体）
fn charset_from_html_meta(head: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(&head[..head.len().min(4096)]).to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = text[from..].find("<meta") {
        let start = from + rel;
        let end = text[start..].find('>').map(|e| start + e).unwrap_or(text.len());
        let tag = &text[start..end];
        if let Some(cp) = tag.find("charset") {
            let after = &tag[cp + 7..];
            if let Some(eq) = after.find('=') {
                let val = after[eq + 1..].trim().trim_start_matches(['"', '\'']).trim();
                let label: String = val.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
                if !label.is_empty() { return Some(label); }
            }
        }
        if end <= from { break; }
        from = end;
    }
    None
}

/// 按 BOM → Content-Type charset → HTML meta charset → UTF-8 严格 → GBK → lossy 的顺序解码（#7）
pub fn decode_body(body: &[u8], content_type: &str) -> String {
    // 1. UTF-8 BOM（明确编码，去掉 BOM 后按 UTF-8 解码）
    if body.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return encoding_rs::UTF_8.decode(&body[3..]).0.into_owned();
    }
    // 2. Content-Type charset
    let mut declared = charset_from_content_type(content_type);
    // 3. HTML meta charset（头部未声明时才探测）
    if declared.is_none() {
        declared = charset_from_html_meta(body);
    }
    if let Some(label) = declared {
        if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
            // 声明 UTF-8 时不能直接用 enc.decode（它对非法字节静默替换），
            // 要走下面的严格 UTF-8 → GBK 回退，以兼容"声明与实际不符"的站点。
            if enc != encoding_rs::UTF_8 { return enc.decode(body).0.into_owned(); }
        }
    }
    // 4. UTF-8 严格解码
    if let Ok(s) = std::str::from_utf8(body) { return s.to_string() }
    // 5. GBK 解码（GBK 是 GB2312/GB18030 常用子集，encoding_rs 的 GBK 可覆盖）
    let (s, _, had_errors) = encoding_rs::GBK.decode(body);
    if !had_errors { return s.into_owned(); }
    // 6. 最后才用 lossy
    String::from_utf8_lossy(body).into_owned()
}

pub async fn fetch_text(url: &str, opts: &Opts) -> Result<String, String> {
    let r = request(url, opts).await?;
    if !r.ok() {
        return Err(format!("网络错误 {}", r.status));
    }
    if r.body.is_empty() {
        return Err("没有数据".into());
    }
    Ok(decode_body(&r.body, &r.content_type))
}

/// 容忍 BOM 与前置杂质：从第一个 { 或 [ 开始解析
pub async fn fetch_json(url: &str, opts: &Opts) -> Result<serde_json::Value, String> {
    let text = fetch_text(url, opts).await?;
    // 大响应（>256KB）的 replace + 解析可能占用数十毫秒，放到阻塞线程池，不占 Tokio worker
    if text.len() > 256 * 1024 {
        return tokio::task::spawn_blocking(move || parse_json_lenient(&text))
            .await
            // #10：JoinError（解析任务 panic）此前被压成泛化错误，现场全丢
            .unwrap_or_else(|e| {
                log::error!("[http] JSON 解析任务异常: {}", e);
                Err("数据解析失败".to_string())
            });
    }
    parse_json_lenient(&text)
}

pub fn parse_json_lenient(text: &str) -> Result<serde_json::Value, String> {
    let cleaned = text.replace('\u{FEFF}', "");
    let start = cleaned.find(['{', '[']).unwrap_or(0);
    // #10：保留对外错误文案不变（兼容调用方），但把 serde 的行列号/原因写进日志
    serde_json::from_str(&cleaned[start..]).map_err(|e| {
        log::warn!("[http] JSON 解析失败: {}", e);
        "数据解析失败".to_string()
    })
}

#[cfg(test)]
mod prewarm_tests {
    use super::*;

    #[test]
    fn origins_are_deduped_limited_and_http_only() {
        let apis: Vec<String> = ["https://a.com/api.php/provide/vod", "https://a.com/other", "http://b.com:8080/x", "csp_Local", "ftp://c.com/x", "https://d.com/"]
            .iter().map(|s| s.to_string()).collect();
        assert_eq!(prewarm_origins(&apis, 8), vec!["https://a.com", "http://b.com:8080", "https://d.com"]);
        assert_eq!(prewarm_origins(&apis, 2).len(), 2);
    }

    /// #7：GBK 中文字节串必须按 GBK 解码（而不是 latin1）
    #[test]
    fn decodes_gbk_chinese_bytes() {
        // "中文" 的 GBK 编码：D6 D0 CE C4
        let gbk = [0xD6, 0xD0, 0xCE, 0xC4];
        assert_eq!(decode_body(&gbk, "text/html; charset=gbk"), "中文");
    }

    /// #7：UTF-8 BOM 要剥掉且不出现 U+FEFF
    #[test]
    fn decodes_utf8_bom_without_leading_marker() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("中文测试".as_bytes());
        assert_eq!(decode_body(&bytes, ""), "中文测试");
    }

    /// #7：声明 charset 与实际不符时按实际字节走（声明 utf-8 但内容是 GBK）
    #[test]
    fn charset_mismatch_falls_back_to_actual_bytes() {
        let gbk = [0xD6, 0xD0, 0xCE, 0xC4];
        assert_eq!(decode_body(&gbk, "text/html; charset=utf-8"), "中文");
    }

    /// #7：Content-Type 未声明 charset 时，用 HTML meta charset
    #[test]
    fn decodes_via_html_meta_charset() {
        let mut html = b"<html><head><meta charset=\"gbk\"></head><body>".to_vec();
        html.extend_from_slice(&[0xD6, 0xD0]); // "中"
        html.extend_from_slice(b"</body></html>");
        let out = decode_body(&html, "text/html");
        assert!(out.contains("中"), "应按 meta charset=gbk 解码，实际: {}", out);
    }

    /// #19 回归：首跳与重定向目标校验必须拒绝内网/元数据/userinfo/非 http(s)，
    /// 放行同 origin 与跨 origin 的公网字面 IP。用字面 IP 避免测试依赖 DNS。
    #[tokio::test]
    async fn redirect_target_validation_blocks_ssrf() {
        let base = url::Url::parse("http://example.com/api").unwrap();
        let origin = "http://example.com";
        // 同 origin 放行
        assert!(redirect_target_ok(&base, origin, "/other").await.is_ok());
        // 跨 origin 公网字面 IP 放行
        assert!(redirect_target_ok(&base, origin, "http://8.8.8.8/x").await.is_ok());
        // 内网 / 云元数据 / 环回 / CGNAT 拒绝（含首跳）
        for loc in ["http://127.0.0.1:9222/json", "http://169.254.169.254/latest/meta-data/",
                    "http://10.0.0.1/x", "http://192.168.1.1/x", "http://100.64.0.1/x", "http://0.0.0.0/x",
                    "http://localhost/x", "http://[::1]/x"] {
            assert!(redirect_target_ok(&base, origin, loc).await.is_err(), "应拒绝内网重定向目标: {}", loc);
            assert!(request(loc, &Opts::default()).await.is_err(), "首跳应拒绝内网目标: {}", loc);
        }
        // userinfo 与非 http(s) 协议拒绝
        assert!(redirect_target_ok(&base, origin, "http://user@8.8.8.8/x").await.is_err());
        assert!(redirect_target_ok(&base, origin, "ftp://8.8.8.8/x").await.is_err());
        assert!(redirect_target_ok(&base, origin, "file:///etc/passwd").await.is_err());
    }

    /// #19：IP 分类覆盖 IPv4-mapped IPv6、CGNAT、ULA、组播等绕过向量
    #[test]
    fn unsafe_ip_classification() {
        use std::net::IpAddr;
        assert!(ip_is_unsafe("127.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("169.254.169.254".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("100.64.0.1".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("224.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("::1".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("fc00::1".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("fe80::1".parse::<IpAddr>().unwrap()));
        assert!(ip_is_unsafe("::ffff:127.0.0.1".parse::<IpAddr>().unwrap()), "IPv4-mapped 环回必须拒绝");
        assert!(!ip_is_unsafe("8.8.8.8".parse::<IpAddr>().unwrap()));
        assert!(!ip_is_unsafe("2606:4700:4700::1111".parse::<IpAddr>().unwrap()));
    }
}
