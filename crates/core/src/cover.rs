//! cover:// 异步协议：封面图走 内存 → 磁盘 → 网络 三级，同 URL 并发请求合并（singleflight），上游并发有上限。
//! 安全：只处理 http/https，拒绝内网目标（复用 proxy::blocked），响应内容必须通过图片魔数校验。
//! 韧性：失败带抖动重试；死链/瞬时失败分级负缓存（防雪崩）；ETag/304；彻底失败返回本地 SVG 海报（0 破图）。

use crate::proxy::{blocked, CLIENT};
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use parking_lot::Mutex;
use std::time::{Duration, Instant};
use tauri::http::{Request, Response, StatusCode};
use tokio::sync::{OnceCell as AsyncOnce, Semaphore};
use url::Url;

const MEM_BYTES: usize = 48 * 1024 * 1024;
const ONE_MAX: usize = 8 * 1024 * 1024;
const DISK_BYTES: u64 = 128 * 1024 * 1024;
const UPSTREAM_CONCURRENCY: usize = 48;
const MAX_PREWARM_PER_CALL: usize = 160;
const ATTEMPTS: u32 = 2;
const NEG_DEAD_TTL: Duration = Duration::from_secs(600); // 404/403/非图片：10 分钟内不再打上游
const NEG_TRANSIENT_TTL: Duration = Duration::from_secs(30); // 超时/5xx：短负缓存防雪崩
const NEG_MAX: usize = 4096;

type Img = Arc<(Arc<Vec<u8>>, &'static str)>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fail {
    Dead,
    Transient,
}

static DIR: Lazy<Mutex<PathBuf>> = Lazy::new(|| Mutex::new(PathBuf::new()));
static GATE: Lazy<Semaphore> = Lazy::new(|| Semaphore::new(UPSTREAM_CONCURRENCY));
type FlightMap = HashMap<String, Arc<AsyncOnce<Option<Img>>>>;
static FLIGHT: Lazy<Mutex<FlightMap>> = Lazy::new(|| Mutex::new(HashMap::new()));
static NEG: Lazy<Mutex<HashMap<String, Instant>>> = Lazy::new(|| Mutex::new(HashMap::new()));

#[derive(Default)]
struct Mem {
    map: HashMap<String, Img>,
    order: VecDeque<String>,
    total: usize,
}
static MEM: Lazy<Mutex<Mem>> = Lazy::new(|| Mutex::new(Mem::default()));

fn neg_hit(k: &str) -> bool {
    let mut n = NEG.lock();
    match n.get(k) {
        Some(t) if *t > Instant::now() => true,
        Some(_) => {
            n.remove(k);
            false
        }
        None => false,
    }
}

fn neg_put(k: &str, f: Fail) {
    let ttl = if f == Fail::Dead { NEG_DEAD_TTL } else { NEG_TRANSIENT_TTL };
    let mut n = NEG.lock();
    if n.len() >= NEG_MAX {
        let now = Instant::now();
        n.retain(|_, t| *t > now);
        if n.len() >= NEG_MAX {
            n.clear();
        }
    }
    n.insert(k.to_string(), Instant::now() + ttl);
}

/// 0..max 的抖动毫秒（取系统时钟纳秒，无需额外依赖）
fn jitter_ms(max: u64) -> u64 {
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    ns % max.max(1)
}

/// 按魔数判断图片类型；不是图片返回 None
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF {
        Some("image/jpeg")
    } else if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.len() >= 12 && &b[4..8] == b"ftyp" && (&b[8..12] == b"avif" || &b[8..12] == b"avis") {
        Some("image/avif")
    } else {
        None
    }
}

pub fn init(cache_root: PathBuf) {
    let dir = cache_root.join("covercache");
    let _ = std::fs::create_dir_all(&dir);
    *DIR.lock() = dir.clone();
    std::thread::spawn(move || prune(&dir));
}

pub fn set_cache_root(cache_root: PathBuf) {
    let dir = cache_root.join("covercache");
    let _ = std::fs::create_dir_all(&dir);
    *DIR.lock() = dir;
}

fn current_cover_dir() -> PathBuf {
    let d = DIR.lock().clone();
    if d.as_os_str().is_empty() {
        crate::state::cache_root_dir().join("covercache")
    } else {
        d
    }
}

/// 启动时按修改时间淘汰最旧文件，直到总量低于上限
fn prune(dir: &PathBuf) {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().ok()?, m.len(), e.path()))
            })
            .collect(),
        Err(_) => return,
    };
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= DISK_BYTES {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

fn key_of(target: &str, referer: &str) -> String {
    let mut h = Sha256::new();
    h.update(target.as_bytes());
    h.update(b"|");
    h.update(referer.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn mem_get(k: &str) -> Option<Img> {
    MEM.lock().map.get(k).cloned()
}

fn mem_put(k: &str, v: Img) {
    let mut c = MEM.lock();
    if c.map.contains_key(k) {
        return;
    }
    c.total += v.0.len();
    c.order.push_back(k.to_string());
    c.map.insert(k.to_string(), v);
    while c.total > MEM_BYTES {
        match c.order.pop_front() {
            Some(old) => {
                if let Some(x) = c.map.remove(&old) {
                    c.total -= x.0.len();
                }
            }
            None => break,
        }
    }
}

async fn disk_get(k: &str) -> Option<Img> {
    let dir = current_cover_dir();
    if dir.as_os_str().is_empty() {
        return None;
    }
    let p = dir.join(k);
    let b = tokio::fs::read(&p).await.ok()?;
    match sniff(&b) {
        Some(ct) => Some(Arc::new((Arc::new(b), ct))),
        None => {
            let _ = tokio::fs::remove_file(&p).await; // 损坏的缓存文件
            None
        }
    }
}

async fn disk_put(k: &str, b: &[u8]) {
    let d = current_cover_dir();
    if !d.as_os_str().is_empty() {
        let _ = std::fs::create_dir_all(&d);
        let tmp = d.join(format!("{}.tmp", k));
        if tokio::fs::write(&tmp, b).await.is_ok() {
            let _ = tokio::fs::rename(&tmp, d.join(k)).await;
        }
    }
}

async fn fetch_once(url: &Url, referer: &str) -> Result<Img, Fail> {
    let _permit = GATE.acquire().await.map_err(|_| Fail::Transient)?;
    let referer_hdr = if referer.is_empty() { url.origin().ascii_serialization() } else { referer.to_string() };
    let r = CLIENT
        .get(url.as_str())
        .timeout(Duration::from_secs(3))
        .header("Accept", "image/*,*/*;q=0.8")
        .header("Referer", referer_hdr)
        .send()
        .await
        .map_err(|_| Fail::Transient)?;
    let st = r.status().as_u16();
    if st != 200 {
        return Err(if st == 429 || st == 408 || st >= 500 { Fail::Transient } else { Fail::Dead });
    }
    if r.content_length().map(|l| l as usize > ONE_MAX).unwrap_or(false) {
        return Err(Fail::Dead);
    }
    // 边读边计数，超过上限立即中止，不会把超大响应读进内存
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = r.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let c = chunk.map_err(|_| Fail::Transient)?;
        if buf.len() + c.len() > ONE_MAX {
            return Err(Fail::Dead);
        }
        buf.extend_from_slice(&c);
    }
    if buf.is_empty() {
        return Err(Fail::Transient);
    }
    let ct = sniff(&buf).ok_or(Fail::Dead)?;
    Ok(Arc::new((Arc::new(buf), ct)))
}

/// 在 URL 查询串追加 `w={w}`（保留原签名/防盗链等查询参数；已有 `w` 参数时不重复追加）
fn with_width(url: &Url, w: u32) -> Url {
    if url.query_pairs().any(|(k, _)| k == "w") {
        return url.clone();
    }
    let mut u = url.clone();
    u.query_pairs_mut().append_pair("w", &w.to_string());
    u
}

/// 缩略图 URL：带 `w=` 的小图地址（上游不支持时上层会自动回退原图）
fn small_of(url: &Url, w: u32) -> Option<Url> {
    let width = if w >= 120 { w.min(960) } else { 480 };
    let small = with_width(url, width);
    if small.as_str() == url.as_str() {
        None
    } else {
        Some(small)
    }
}

/// 内网/非法目标、4xx、非图片 = Dead（不重试）；超时/连接失败/429/5xx = Transient（抖动退避重试）
async fn fetch(target: &str, referer: &str) -> Result<Img, Fail> {
    let url = Url::parse(target).map_err(|_| Fail::Dead)?;
    if blocked(&url).await {
        return Err(Fail::Dead);
    }
    let mut last = Fail::Transient;
    for i in 0..ATTEMPTS {
        // 仅豆瓣 CDN 支持 ?w=480 缩略图协商，其它 CMS/CDN 直接请求原图避免无效双倍请求
        if target.contains("doubanio.com") {
            let small = with_width(&url, 480);
            if let Ok(v) = fetch_once(&small, referer).await {
                return Ok(v);
            }
        }
        match fetch_once(&url, referer).await {
            Ok(v) => return Ok(v),
            Err(f) => last = f,
        }
        if i + 1 < ATTEMPTS {
            let base = 100u64 << i;
            tokio::time::sleep(Duration::from_millis(base + jitter_ms(base))).await;
        }
    }
    Err(last)
}

async fn load(target: String, referer: String) -> Option<Img> {
    let k = key_of(&target, &referer);
    if let Some(v) = mem_get(&k) {
        return Some(v);
    }
    if let Some(v) = disk_get(&k).await {
        mem_put(&k, v.clone());
        return Some(v);
    }
    if neg_hit(&k) {
        return None;
    }
    let cell = FLIGHT.lock().entry(k.clone()).or_insert_with(|| Arc::new(AsyncOnce::new())).clone();
    let res = cell
        .get_or_init(|| async {
            match fetch(&target, &referer).await {
                Ok(v) => {
                    disk_put(&k, &v.0).await;
                    mem_put(&k, v.clone());
                    Some(v)
                }
                Err(f) => {
                    neg_put(&k, f);
                    None
                }
            }
        })
        .await
        .clone();
    FLIGHT.lock().remove(&k);
    res
}

fn reply(status: StatusCode, ct: &str, body: Vec<u8>, cache: &str, etag: Option<&str>) -> Response<Vec<u8>> {
    let mut b = Response::builder()
        .status(status)
        .header("Content-Type", ct)
        .header("Access-Control-Allow-Origin", "*")
        .header("Access-Control-Expose-Headers", "ETag")
        .header("Cache-Control", cache);
    if let Some(e) = etag {
        b = b.header("ETag", e);
    }
    b.body(body).unwrap_or_else(|_| Response::new(Vec::new()))
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c if c.is_control() => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// 由片名确定性生成色相（同一片名永远同色）
fn hue_of(title: &str) -> u32 {
    let h = Sha256::digest(title.as_bytes());
    ((u32::from(h[0]) << 8) | u32::from(h[1])) % 360
}

/// 本地兜底海报：片名 + 确定性主题色的 SVG，保证前端 0 破图
pub fn placeholder_svg(title: &str) -> Vec<u8> {
    let title = title.trim();
    let title = if title.is_empty() { "四叶草TV" } else { title };
    let hue = hue_of(title);
    // 按显示宽度折行（中文宽 2），最多 4 行，超出加省略号
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut w = 0usize;
    let mut truncated = false;
    for c in title.chars() {
        let cw = if c.is_ascii() { 1 } else { 2 };
        if w + cw > 14 {
            lines.push(std::mem::take(&mut cur));
            w = 0;
            if lines.len() == 4 {
                truncated = true;
                break;
            }
        }
        cur.push(c);
        w += cw;
    }
    if !truncated && !cur.is_empty() {
        lines.push(cur);
    }
    if truncated {
        if let Some(l) = lines.last_mut() {
            l.push('…');
        }
    }
    let y0 = 225 - (lines.len() as i32 - 1) * 20;
    let texts: String = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            format!(
                "<text x=\"150\" y=\"{}\" text-anchor=\"middle\" fill=\"#fff\" font-size=\"26\" font-family=\"sans-serif\" font-weight=\"600\">{}</text>",
                y0 + i as i32 * 40,
                esc(l)
            )
        })
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 300 450\" width=\"300\" height=\"450\"><defs><linearGradient id=\"g\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"hsl({h},55%,38%)\"/><stop offset=\"1\" stop-color=\"hsl({h2},60%,18%)\"/></linearGradient></defs><rect width=\"300\" height=\"450\" fill=\"url(#g)\"/>{t}</svg>",
        h = hue,
        h2 = (hue + 40) % 360,
        t = texts
    )
    .into_bytes()
}

pub async fn serve(req: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let (mut target, mut referer, mut title, mut w, mut strict) = (String::new(), String::new(), String::new(), 0u32, false);
    for (k, v) in url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()) {
        match k.as_ref() {
            "url" => target = v.into_owned(),
            "ref" => referer = v.into_owned(),
            "t" => title = v.into_owned(),
            "w" => w = v.parse::<u32>().unwrap_or(0),
            "strict" => strict = v == "1" || v.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }
    // 前端缩略图协商：?w=480 表示只要小图。命中缩略图缓存（key 含 w）时直接返回；
    // 未命中则按缩略图尺寸请求上游，失败再退回原图尺寸，保证任何上游都可用。
    let (target_eff, referer_eff) = if w > 0 {
        let u = Url::parse(&target).ok();
        if let Some(u) = u {
            if let Some(small) = small_of(&u, w) {
                (small.to_string(), referer.clone())
            } else {
                (target.clone(), referer.clone())
            }
        } else {
            (target.clone(), referer.clone())
        }
    } else {
        (target.clone(), referer.clone())
    };
    let target_eff_s = target_eff.clone();
    let referer_eff_s = referer_eff.clone();
    let k = key_of(&target_eff_s, &referer_eff_s);
    let inm = req.headers().get("If-None-Match").and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    match load(target_eff_s, referer_eff_s).await {
        Some(img) => {
            let etag = format!("\"{}-{}\"", &k[..16], img.0.len());
            let hit = inm.as_deref().map(|v| v.split(',').any(|t| t.trim() == etag || t.trim() == "*")).unwrap_or(false);
            if hit {
                return reply(StatusCode::NOT_MODIFIED, img.1, Vec::new(), "public, max-age=86400", Some(&etag));
            }
            reply(StatusCode::OK, img.1, img.0.as_ref().clone(), "public, max-age=86400", Some(&etag))
        }
        // 缩略图请求失败时退回原图重试一次（上游可能不接受 ?w 参数）
        None if w > 0 && !target.is_empty() && target != target_eff => {
            match load(target.clone(), referer.clone()).await {
                Some(img) => {
                    let etag = format!("\"{}-{}\"", &key_of(&target, &referer)[..16], img.0.len());
                    reply(StatusCode::OK, img.1, img.0.as_ref().clone(), "public, max-age=86400", Some(&etag))
                }
                // strict=1 时返回 404 以便前端触发豆瓣封面自愈；默认返回 200 本地 SVG
                None => {
                    if strict {
                        reply(StatusCode::NOT_FOUND, "text/plain", Vec::new(), "no-store", None)
                    } else {
                        reply(StatusCode::OK, "image/svg+xml", placeholder_svg(&title), "public, max-age=60", None)
                    }
                }
            }
        }
        // strict=1 时返回 404 以便前端触发豆瓣封面自愈；默认返回 200 本地 SVG
        None => {
            if strict {
                reply(StatusCode::NOT_FOUND, "text/plain", Vec::new(), "no-store", None)
            } else {
                reply(StatusCode::OK, "image/svg+xml", placeholder_svg(&title), "public, max-age=60", None)
            }
        }
    }
}

static PREWARM_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 后台分批限流预热封面到本地磁盘缓存（上限 160 张/次，防卡顿并自动修剪 128MB 磁盘上限）
pub async fn prewarm_urls(urls: Vec<String>) {
    if PREWARM_RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let cleaned: Vec<(String, String)> = urls
        .into_iter()
        .take(MAX_PREWARM_PER_CALL)
        .filter_map(|raw| {
            let raw_t = raw.trim().to_string();
            if raw_t.is_empty() { return None; }
            let mut parts = raw_t.splitn(2, "@Referer=");
            let target = parts.next().unwrap_or("").trim().to_string();
            let referer = parts.next().unwrap_or("").trim().to_string();
            if !target.starts_with("http://") && !target.starts_with("https://") {
                return None;
            }
            let referer_eff = if referer.is_empty() && target.contains("douban") {
                "https://movie.douban.com/".to_string()
            } else {
                referer
            };
            Some((target, referer_eff))
        })
        .collect();

    for chunk in cleaned.chunks(16) {
        let futs = chunk.iter().cloned().map(|(target, referer_eff)| {
            tokio::spawn(async move {
                let _ = load(target, referer_eff).await;
            })
        });
        let _ = futures_util::future::join_all(futs).await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let dir = current_cover_dir();
    let _ = tokio::task::spawn_blocking(move || prune(&dir)).await;
    PREWARM_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
}

pub fn ipc_prewarm(args: &serde_json::Value) -> serde_json::Value {
    let urls: Vec<String> = args["urls"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let count = urls.len();
    if !urls.is_empty() {
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(async move {
                prewarm_urls(urls).await;
            });
        }
    }
    serde_json::json!({ "ok": true, "queued": count })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_accepts_images_rejects_html() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0]), Some("image/jpeg"));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"<html><body>blocked</body></html>"), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn key_depends_on_referer() {
        assert_ne!(key_of("https://a/x.jpg", ""), key_of("https://a/x.jpg", "https://r"));
        assert_eq!(key_of("https://a/x.jpg", "r"), key_of("https://a/x.jpg", "r"));
    }

    #[test]
    fn svg_is_deterministic_and_escaped() {
        let a = placeholder_svg("<b>&\"x");
        assert_eq!(a, placeholder_svg("<b>&\"x"));
        let t = String::from_utf8(a).unwrap();
        assert!(t.contains("&lt;b&gt;&amp;&quot;x") && !t.contains("<b>"));
        assert_ne!(hue_of("流浪地球"), hue_of("三体"));
        assert!(String::from_utf8(placeholder_svg("")).unwrap().contains("四叶草TV"));
        assert!(String::from_utf8(placeholder_svg(&"长".repeat(100))).unwrap().contains('…'));
    }

    #[test]
    fn negative_cache_by_kind() {
        neg_put("dead-k", Fail::Dead);
        neg_put("tr-k", Fail::Transient);
        assert!(neg_hit("dead-k") && neg_hit("tr-k") && !neg_hit("none"));
    }

    #[tokio::test]
    async fn etag_roundtrip_returns_304() {
        let target = "https://img.test.invalid/etag-case.png";
        let k = key_of(target, "");
        let png: Vec<u8> = b"\x89PNG\r\n\x1a\nxxxxxxxx".to_vec();
        mem_put(&k, Arc::new((Arc::new(png.clone()), "image/png")));
        let enc: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
        let uri = format!("cover://localhost/?url={}", enc);
        let r1 = serve(Request::builder().uri(&uri).body(Vec::new()).unwrap()).await;
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(r1.body(), &png);
        let etag = r1.headers().get("ETag").unwrap().to_str().unwrap().to_string();
        assert!(r1.headers().get("Access-Control-Expose-Headers").is_some());
        let r2 = serve(Request::builder().uri(&uri).header("If-None-Match", etag.as_str()).body(Vec::new()).unwrap()).await;
        assert_eq!(r2.status(), StatusCode::NOT_MODIFIED);
        assert!(r2.body().is_empty());
        let r3 = serve(Request::builder().uri(&uri).header("If-None-Match", "\"other\"").body(Vec::new()).unwrap()).await;
        assert_eq!(r3.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn failed_cover_serves_svg_200_with_title() {
        let uri = "cover://localhost/?url=http%3A%2F%2F127.0.0.1%2Fx.jpg&t=%E4%B8%89%E4%BD%93";
        let r = serve(Request::builder().uri(uri).body(Vec::new()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers().get("Content-Type").unwrap(), "image/svg+xml");
        assert!(String::from_utf8_lossy(r.body()).contains("三体"));
    }

    #[tokio::test]
    async fn failed_cover_with_strict_returns_404_for_douban_heal() {
        let uri = "cover://localhost/?url=http%3A%2F%2F127.0.0.1%2Fx.jpg&t=%E4%B8%89%E4%BD%93&strict=1";
        let r = serve(Request::builder().uri(uri).body(Vec::new()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    /// P1-1 回归：with_width 必须保留原有签名查询串，且绝不生成 `??w=` 或 `?&w=`
    #[test]
    fn with_width_preserves_existing_query_and_avoids_malformed_separators() {
        let plain = Url::parse("https://img3.doubanio.com/view/photo/p123.jpg").unwrap();
        let w1 = with_width(&plain, 480);
        assert_eq!(w1.as_str(), "https://img3.doubanio.com/view/photo/p123.jpg?w=480");
        assert!(!w1.as_str().contains("??"));

        let signed = Url::parse("https://img3.doubanio.com/p123.jpg?sign=abc123&expire=999").unwrap();
        let w2 = with_width(&signed, 480);
        assert_eq!(w2.as_str(), "https://img3.doubanio.com/p123.jpg?sign=abc123&expire=999&w=480");
        assert!(!w2.as_str().contains("?&"));

        let has_w = Url::parse("https://img3.doubanio.com/p123.jpg?w=600").unwrap();
        assert!(small_of(&has_w, 480).is_none());
        assert_eq!(small_of(&signed, 360).unwrap().as_str(), "https://img3.doubanio.com/p123.jpg?sign=abc123&expire=999&w=360");
    }
}
