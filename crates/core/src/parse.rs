//! 播放地址解析。对应 main.js 的 playable / enabledParses / tryParseEntry / resolveParse / sniffMediaFromPage。

use crate::{config, http};
use futures_util::future::join_all;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};

static SNIFF_ANY: Lazy<Regex> = Lazy::new(|| crate::logx::re(r#"(?i)https?://[^\s"'<>]+\.(?:m3u8|mp4|mov|m4v|ts)(?:[^\s"'<>]*)"#));
static PAGE_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    vec![
        crate::logx::re(r#"(?i)(?:const|let|var)\s+url\s*=\s*["']([^"']*\.m3u8[^"']*)["']"#),
        crate::logx::re(r#"(?i)["']((?:https?:)?//[^"']+?\.m3u8[^"']*)["']"#),
        crate::logx::re(r#"(?i)["'](/[^"']+?\.m3u8[^"']*)["']"#),
        crate::logx::re(r#"(?i)["']((?:https?:)?//[^"']+?\.(?:mp4|m4v|mov)[^"']*)["']"#),
        crate::logx::re(r#"(?i)["'](/[^"']+?\.(?:mp4|m4v|mov)[^"']*)["']"#),
    ]
});

fn flex(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn playable(url: &str) -> bool {
    let lower = url.to_lowercase();
    let path = lower.split('?').next().unwrap_or("");
    [".m3u8", ".mp4", ".mov", ".m4v", ".mpd", ".ts"].iter().any(|e| path.contains(e)) || lower.contains("m3u8")
}

fn enabled_parses() -> Vec<Value> {
    config::parses()
        .into_iter()
        .filter(|p| {
            let ty = match &p["type"] {
                Value::Null => 1,
                Value::Number(n) => n.as_i64().unwrap_or(-1),
                Value::String(s) => s.trim().parse::<i64>().unwrap_or(-1),
                _ => -1,
            };
            ty == 1 && !flex(&p["url"]).trim().is_empty()
        })
        .collect()
}

pub fn encode_component(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>().replace('+', "%20")
}

fn is_http_or_https(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// 从解析接口返回文本中取出播放地址
pub fn extract_from_response(text: &str) -> Option<String> {
    let text = text.trim();
    if is_http_or_https(text) && playable(text) {
        return Some(text.to_string());
    }
    if let Some(m) = SNIFF_ANY.find(text) {
        return Some(m.as_str().to_string());
    }
    let obj: Value = serde_json::from_str(text).ok()?;
    let keys = ["url", "play_url", "video", "m3u8"];
    let ok = |c: &str| is_http_or_https(c) && playable(c);
    if obj.is_object() {
        let mut cands: Vec<String> = keys.iter().map(|k| flex(&obj[*k])).collect();
        match &obj["data"] {
            d if d.is_object() => cands.extend(keys.iter().map(|k| flex(&d[*k]))),
            Value::String(s) => cands.push(s.clone()),
            _ => {}
        }
        if let Some(c) = cands.into_iter().find(|c| ok(c)) {
            return Some(c);
        }
    }
    if let Some(arr) = obj.as_array() {
        for item in arr {
            let c = flex(&item["url"]);
            if ok(&c) {
                return Some(c);
            }
        }
    }
    None
}

async fn try_entry(p: &Value, encoded: &str) -> Option<Value> {
    let api = flex(&p["url"]);
    let target = if api.contains("{url}") { api.replacen("{url}", encoded, 1) } else { format!("{}{}", api, encoded) };
    let text = http::fetch_text(&target, &http::Opts { timeout_secs: 9, ..Default::default() }).await.ok()?;
    let url = extract_from_response(&text)?;
    let name = { let n = flex(&p["name"]); if n.is_empty() { "解析".to_string() } else { n } };
    Some(json!({ "url": url, "name": name }))
}

pub fn extract_from_page(text: &str, page_url: &str) -> Option<String> {
    let base = url::Url::parse(page_url).ok()?;
    for re in PAGE_PATTERNS.iter() {
        if let Some(m) = re.captures(text).and_then(|c| c.get(1)) {
            let cleaned = m.as_str().replace("\\/", "/");
            if let Ok(u) = base.join(&cleaned) {
                return Some(u.to_string());
            }
        }
    }
    None
}

async fn sniff_page(raw: &str) -> Option<Value> {
    let origin = url::Url::parse(raw).ok()?.origin().ascii_serialization();
    let opts = http::Opts { headers: vec![("Referer".into(), origin)], timeout_secs: 12, ..Default::default() };
    let text = http::fetch_text(raw, &opts).await.ok()?;
    extract_from_page(&text, raw).map(|u| json!({ "url": u, "name": "页面解析" }))
}

pub async fn resolve(raw: &str) -> Option<Value> {
    if raw.is_empty() {
        return None;
    }
    if raw.to_lowercase().contains("/share/") {
        if let Some(hit) = sniff_page(raw).await {
            return Some(hit);
        }
    }
    let parses = enabled_parses();
    if !parses.is_empty() {
        let encoded = encode_component(raw);
        for chunk in parses.chunks(4) {
            let results = join_all(chunk.iter().map(|p| try_entry(p, &encoded))).await;
            if let Some(hit) = results.into_iter().flatten().next() {
                return Some(hit);
            }
        }
    }
    sniff_page(raw).await
}

pub async fn ipc_resolve(args: &Value) -> Value {
    match resolve(&flex(&args["url"])).await {
        Some(r) => json!({ "ok": true, "url": r["url"], "name": r["name"] }),
        None => json!({ "ok": false, "error": "自动解析失败" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playable_rules() {
        assert!(playable("http://a/b.m3u8?x=1"));
        assert!(playable("http://a/b.MP4"));
        assert!(playable("http://a/api?u=x.m3u8"));
        assert!(!playable("http://a/page.html"));
    }

    #[test]
    fn response_extraction_variants() {
        assert_eq!(extract_from_response(" http://a/1.m3u8 ").unwrap(), "http://a/1.m3u8");
        assert_eq!(extract_from_response(r#"{"code":1,"url":"http://a/2.mp4"}"#).unwrap(), "http://a/2.mp4");
        assert_eq!(extract_from_response(r#"{"data":{"play_url":"http://a/3.m3u8"}}"#).unwrap(), "http://a/3.m3u8");
        assert_eq!(extract_from_response(r#"{"data":"http://a/4.m3u8"}"#).unwrap(), "http://a/4.m3u8");
        assert_eq!(extract_from_response(r#"[{"url":"http://a/5.m3u8"}]"#).unwrap(), "http://a/5.m3u8");
        assert_eq!(extract_from_response(r#"{"url":"http://cdn.example.com/live/stream?m3u8=1"}"#).unwrap(), "http://cdn.example.com/live/stream?m3u8=1");
        assert_eq!(extract_from_response("https://cdn.example.com/play.mp4").unwrap(), "https://cdn.example.com/play.mp4");
        assert!(extract_from_response(r#"{"msg":"fail"}"#).is_none());
    }

    #[test]
    fn page_sniffing_resolves_relative_urls() {
        let page = "https://x.com/share/abc";
        assert_eq!(extract_from_page(r#"var url = "/v/1.m3u8";"#, page).unwrap(), "https://x.com/v/1.m3u8");
        assert_eq!(extract_from_page(r#"src='//cdn.y.com/a.m3u8?t=1'"#, page).unwrap(), "https://cdn.y.com/a.m3u8?t=1");
        assert_eq!(extract_from_page(r#"x = "https://z.com/a.mp4""#, page).unwrap(), "https://z.com/a.mp4");
        // 原版正则要求字面量 //，转义写法 https:\/\/ 不会命中（与原版一致）
        assert!(extract_from_page(r#""https:\/\/z.com\/a.mp4""#, page).is_none());
        assert!(extract_from_page("nothing", page).is_none());
    }
}
