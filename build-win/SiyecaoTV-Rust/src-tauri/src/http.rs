//! HTTP 封装：超时、体积上限、编码探测（UTF-8 BOM / Content-Type charset / GBK 回退）。

use once_cell::sync::Lazy;
use std::time::Duration;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";

/// 单次响应体上限，防止恶意或异常源撑爆内存
pub const MAX_BODY: usize = 64 * 1024 * 1024;

pub static CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::limited(10))
        .connect_timeout(Duration::from_secs(8))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_while_idle(true)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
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
}

pub async fn request(url: &str, opts: &Opts) -> Result<Response, String> {
    let secs = if opts.timeout_secs == 0 { 12 } else { opts.timeout_secs };
    let mut rb = if opts.post_body.is_some() { CLIENT.post(url) } else { CLIENT.get(url) };
    for (k, v) in &opts.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    if let Some(b) = &opts.post_body {
        rb = rb.body(b.clone());
    }
    let mut res = rb
        .timeout(Duration::from_secs(secs))
        .send()
        .await
        .map_err(|e| format!("请求失败: {}", e))?;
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

/// 按 BOM → Content-Type charset → UTF-8 → GBK 的顺序解码
pub fn decode_body(body: &[u8], content_type: &str) -> String {
    if body.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&body[3..]).into_owned();
    }
    let lower = content_type.to_lowercase();
    if let Some(pos) = lower.find("charset=") {
        let label = lower[pos + 8..].split(';').next().unwrap_or("").trim().trim_matches('"');
        if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
            if enc != encoding_rs::UTF_8 {
                return enc.decode(body).0.into_owned();
            }
        }
    }
    match std::str::from_utf8(body) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GBK.decode(body).0.into_owned(),
    }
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
            .unwrap_or_else(|_| Err("数据解析失败".to_string()));
    }
    parse_json_lenient(&text)
}

pub fn parse_json_lenient(text: &str) -> Result<serde_json::Value, String> {
    let cleaned = text.replace('\u{FEFF}', "");
    let start = cleaned.find(['{', '[']).unwrap_or(0);
    serde_json::from_str(&cleaned[start..]).map_err(|_| "数据解析失败".to_string())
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
}
