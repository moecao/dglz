//! B站弹幕。对应 main.js 的 fetchDanmaku / ugcDanmakuCid / pickCidByPage / bangumiDanmakuCid。

use crate::{http, matching, names};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

static TAG: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"<[^>]+>"));
static NOISE: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)预告|pv|花絮|解说|剪辑|混剪|片段|彩蛋|测评|吐槽|reaction|录播|搬运|主题曲|片头|片尾|抢先看|幕后|直播"));
static EP_MARK: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"第([0-9]+|[一二三四五六七八九十]+)[集话期季]"));
static EP_TAIL: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"[0-9]{1,3}$"));
static DM: Lazy<Regex> = Lazy::new(|| crate::logx::re(r#"(?s)<d[^>]*p="([^"]*)"[^>]*>(.*?)</d>"#));
static DIGITS: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"[0-9]+"));

pub fn strip_html(s: &str) -> String {
    TAG.replace_all(s, "").replace("&amp;", "&")
}

fn cn_digit(ch: char) -> Option<i64> {
    match ch {
        '零' | '〇' => Some(0),
        '一' | '壹' => Some(1),
        '二' | '两' | '贰' => Some(2),
        '三' | '叁' => Some(3),
        '四' | '肆' => Some(4),
        '五' | '伍' => Some(5),
        '六' | '陆' => Some(6),
        '七' | '柒' => Some(7),
        '八' | '捌' => Some(8),
        '九' | '玖' => Some(9),
        _ => None,
    }
}

fn cn_unit(ch: char) -> Option<i64> {
    match ch {
        '十' | '拾' => Some(10),
        '百' | '佰' => Some(100),
        '千' | '仟' => Some(1000),
        _ => None,
    }
}

fn parse_cn_number(text: &str) -> i64 {
    let mut started = false;
    let mut total: i64 = 0;
    let mut current: i64 = 0;
    let mut has_current = false;
    for ch in text.chars() {
        if let Some(d) = cn_digit(ch) {
            started = true;
            if has_current {
                current = current.saturating_mul(10).saturating_add(d);
            } else {
                current = d;
                has_current = true;
            }
        } else if let Some(u) = cn_unit(ch) {
            started = true;
            let mult = if has_current { current } else { 1 };
            total = total.saturating_add(mult.saturating_mul(u));
            current = 0;
            has_current = false;
        } else if started {
            break;
        }
    }
    if started {
        total.saturating_add(if has_current { current } else { 0 })
    } else {
        0
    }
}

pub fn parse_episode_number(text: &str) -> i64 {
    if let Some(m) = DIGITS.find(text) {
        return m.as_str().parse().unwrap_or(0);
    }
    parse_cn_number(text)
}

pub fn extract_episode_number(norm: &str) -> i64 {
    if let Some(c) = EP_MARK.captures(norm) {
        return parse_episode_number(c.get(1).map(|m| m.as_str()).unwrap_or(""));
    }
    if let Some(m) = EP_TAIL.find(norm) {
        return parse_episode_number(m.as_str());
    }
    0
}

pub fn decode_xml_entities(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// 解析弹幕 XML，按时间排序
pub fn parse_xml(xml: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut idx = 0;
    for c in DM.captures_iter(xml) {
        let p = c.get(1).map(|m| m.as_str()).unwrap_or("");
        let parts: Vec<&str> = p.split(',').collect();
        let time: f64 = match parts.first().and_then(|t| t.parse::<f64>().ok()) {
            // Rust 的 f64::parse 会接受 "nan"/"inf"/"-inf" 等字符串；若不过滤，
            // json!() 对 NaN/Infinity 会静默序列化为 null（serde_json 无法表示非有限浮点数），
            // 前端会收到一条 time:null 的异常弹幕。直接丢弃该条，而不是让它污染输出。
            Some(t) if t.is_finite() => t,
            _ => continue,
        };
        let text = decode_xml_entities(c.get(2).map(|m| m.as_str()).unwrap_or("")).trim().to_string();
        if text.is_empty() {
            continue;
        }
        let color = parts.get(3).and_then(|x| x.parse::<u32>().ok()).filter(|v| *v != 0).unwrap_or(0xFFFFFF);
        out.push(json!({ "id": format!("{}{}", p, text), "time": time, "text": text, "color": format!("#{:06x}", color), "lane": idx % 14 }));
        idx += 1;
    }
    out.sort_by(|a, b| a["time"].as_f64().partial_cmp(&b["time"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn headers() -> http::Opts {
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let rnd = uuid::Uuid::new_v4().simple().to_string();
    http::Opts {
        headers: vec![
            ("User-Agent".into(), UA.into()),
            ("Referer".into(), "https://search.bilibili.com/".into()),
            ("Cookie".into(), format!("buvid3={}infoc; b_nut={}", &rnd[..11], ts)),
        ],
        timeout_secs: 10,
        ..Default::default()
    }
}

fn results(v: &Value) -> Vec<Value> {
    if v["code"] == 0 {
        v["data"]["result"].as_array().cloned().unwrap_or_default()
    } else {
        vec![]
    }
}

async fn pick_cid_by_page(bvid: &str, target_ep: i64, title_match: bool) -> Option<i64> {
    let url = format!("https://api.bilibili.com/x/player/pagelist?bvid={}", crate::parse::encode_component(bvid));
    let obj = http::fetch_json(&url, &headers()).await.ok()?;
    let pages = obj["data"].as_array()?.clone();
    if pages.is_empty() {
        return None;
    }
    if pages.len() == 1 {
        if target_ep > 1 && !title_match {
            return None;
        }
        return pages[0]["cid"].as_i64();
    }
    if target_ep > 0 {
        if let Some(p) = pages.iter().find(|p| parse_episode_number(p["part"].as_str().unwrap_or("")) == target_ep) {
            return p["cid"].as_i64();
        }
        if (target_ep as usize) <= pages.len() {
            return pages[target_ep as usize - 1]["cid"].as_i64();
        }
    }
    pages[0]["cid"].as_i64()
}

async fn ugc_cid(title: &str, target_ep: i64) -> Option<i64> {
    let keyword = if target_ep > 0 { format!("{} 第{}集", title, target_ep) } else { title.to_string() };
    let url = format!("https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword={}", crate::parse::encode_component(&keyword));
    let list = results(&http::fetch_json(&url, &headers()).await.ok()?);
    let target = names::normalize_name(title, false);
    // (bvid, score, ep)
    let mut cands: Vec<(String, i64, i64)> = Vec::new();
    for item in &list {
        let bvid = match item["bvid"].as_str() {
            Some(b) if !b.is_empty() => b.to_string(),
            _ => continue,
        };
        let raw = strip_html(item["title"].as_str().unwrap_or(""));
        let norm = names::normalize_name(&raw, false);
        if norm.is_empty() || NOISE.is_match(&norm) {
            continue;
        }
        let mut score = if norm == target {
            60
        } else if norm.contains(&target) || target.contains(&norm) {
            35
        } else if matching::name_matches(&raw, title) {
            20
        } else {
            continue;
        };
        let ep = extract_episode_number(&raw);
        if target_ep > 0 && ep > 0 && ep != target_ep {
            continue;
        }
        if target_ep > 0 && ep == target_ep {
            score += 15;
        }
        if target_ep > 1 && ep == 0 {
            score -= 10;
        }
        cands.push((bvid, score, ep));
    }
    cands.sort_by_key(|c| std::cmp::Reverse(c.1)); // 稳定排序
    for (bvid, _, ep) in cands.into_iter().take(3) {
        if let Some(cid) = pick_cid_by_page(&bvid, target_ep, ep == target_ep).await {
            return Some(cid);
        }
    }
    None
}

async fn bangumi_cid(title: &str, target_ep: i64) -> Option<i64> {
    let url = format!("https://api.bilibili.com/x/web-interface/search/type?search_type=media_bangumi&keyword={}", crate::parse::encode_component(title));
    let list = results(&http::fetch_json(&url, &headers()).await.ok()?);
    let target = names::normalize_name(title, false);
    let season = list.iter().find_map(|i| {
        let n = names::normalize_name(&strip_html(i["title"].as_str().unwrap_or("")), false);
        if n.is_empty() || !(n == target || matching::name_matches(&n, title)) {
            return None;
        }
        i["season_id"].as_i64().map(|s| s.to_string())
    })?;
    let obj = http::fetch_json(&format!("https://api.bilibili.com/pgc/view/web/season?season_id={}", crate::parse::encode_component(&season)), &headers()).await.ok()?;
    let eps = obj["result"]["episodes"].as_array()?.clone();
    if eps.is_empty() {
        return None;
    }
    if target_ep > 0 {
        let key = |e: &Value| format!("{}{}", e["title"].as_str().unwrap_or(""), e["long_title"].as_str().unwrap_or(""));
        if let Some(e) = eps.iter().find(|e| parse_episode_number(&key(e)) == target_ep) {
            return e["cid"].as_i64();
        }
        if (target_ep as usize) <= eps.len() {
            return eps[target_ep as usize - 1]["cid"].as_i64();
        }
    }
    eps[0]["cid"].as_i64()
}

pub async fn fetch(title: &str, episode: &str) -> Vec<Value> {
    if title.is_empty() {
        return vec![];
    }
    let target_ep = parse_episode_number(episode);
    let cid = match ugc_cid(title, target_ep).await {
        Some(c) => Some(c),
        None => bangumi_cid(title, target_ep).await,
    };
    let cid = match cid {
        Some(c) => c,
        None => return vec![],
    };
    let mut o = headers();
    o.timeout_secs = 12;
    match http::fetch_text(&format!("https://api.bilibili.com/x/v1/dm/list.so?oid={}", crate::parse::encode_component(&cid.to_string())), &o).await {
        Ok(xml) => parse_xml(&xml),
        Err(_) => vec![],
    }
}

pub async fn ipc_fetch(args: &Value) -> Value {
    let title = args["title"].as_str().unwrap_or("");
    let ep = match &args["episode"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    json!({ "ok": true, "comments": fetch(title, &ep).await })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_numbers() {
        assert_eq!(parse_episode_number("第12集"), 12);
        assert_eq!(parse_episode_number("第三集"), 3);
        assert_eq!(parse_episode_number("第十集"), 10);
        assert_eq!(parse_episode_number("第十二集"), 12);
        assert_eq!(parse_episode_number("第二十集"), 20);
        assert_eq!(parse_episode_number("第二十一集"), 21);
        assert_eq!(parse_episode_number("第三十五集"), 35);
        assert_eq!(parse_episode_number("第一百零五集"), 105);
        assert_eq!(parse_episode_number("两百零八"), 208);
        assert_eq!(parse_episode_number(""), 0);
        assert_eq!(extract_episode_number("某剧第5集"), 5);
        assert_eq!(extract_episode_number("某剧第十二集"), 12);
        assert_eq!(extract_episode_number("某剧 07"), 7);
        assert_eq!(extract_episode_number("某剧"), 0);
    }

    #[test]
    fn html_and_entities() {
        assert_eq!(strip_html("<em class=\"k\">某剧</em> &amp; 其他"), "某剧 & 其他");
        assert_eq!(decode_xml_entities("&lt;a&gt; &quot;x&quot; &amp;"), "<a> \"x\" &");
    }

    #[test]
    fn parses_dm_xml_sorted_with_colors() {
        let xml = "<i><d p=\"5.5,1,25,16711680,0,0,0,0\">后面&amp;的</d><d p=\"1.2,1,25,0,0,0,0,0\"> 前面 </d><d p=\"x,1\">坏</d><d p=\"2,1,25,255\"> </d></i>";
        let c = parse_xml(xml);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0]["text"], "前面");
        assert_eq!(c[0]["color"], "#ffffff");
        assert_eq!(c[1]["color"], "#ff0000");
        assert_eq!(c[1]["text"], "后面&的");
    }

    /// 复现用例：恶意/异常弹幕源可能给出 p="nan,..." 或 p="inf,..."，Rust 的 f64::parse 会将其解析成
    /// NaN/Infinity，若不过滤，json!() 序列化时会静默变成 time:null（见 CHANGELOG）。
    #[test]
    fn non_finite_timestamps_are_dropped_not_serialized_as_null() {
        let xml = "<i><d p=\"nan,1,25,0\">坏1</d><d p=\"inf,1,25,0\">坏2</d><d p=\"-inf,1,25,0\">坏3</d><d p=\"3,1,25,0\">好</d></i>";
        let c = parse_xml(xml);
        assert_eq!(c.len(), 1, "非有限 time 的弹幕应被丢弃");
        assert_eq!(c[0]["text"], "好");
        assert!(c[0]["time"].as_f64().unwrap().is_finite());
    }
}
