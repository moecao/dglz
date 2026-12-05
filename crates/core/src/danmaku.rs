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

const WBI_MIXIN_TAB: [usize; 32] = [
    46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35,
    27, 43, 5, 49, 33, 9, 42, 19, 29, 28, 14, 39, 12, 38, 41, 13,
];

static WBI_KEY_CACHE: Lazy<parking_lot::Mutex<Option<(std::time::Instant, String)>>> =
    Lazy::new(|| parking_lot::Mutex::new(None));

/// 标准 RFC 1321 MD5（纯 Rust，零外部依赖，用于 B 站 WBI `w_rid` 签名）
fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];
    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0): (u32, u32, u32, u32) =
        (0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476);
    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, w) in m.iter_mut().enumerate() {
            *w = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let x = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(x.rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = String::with_capacity(32);
    for w in [a0, b0, c0, d0] {
        for byte in w.to_le_bytes() {
            out.push_str(&format!("{:02x}", byte));
        }
    }
    out
}

fn wbi_stem(url: &str) -> &str {
    let fname = url.rsplit('/').next().unwrap_or("");
    fname.split('.').next().unwrap_or("")
}

pub(crate) fn wbi_mixin_key(img_url: &str, sub_url: &str) -> String {
    let raw: Vec<char> = format!("{}{}", wbi_stem(img_url), wbi_stem(sub_url)).chars().collect();
    WBI_MIXIN_TAB
        .iter()
        .filter_map(|&idx| raw.get(idx).copied())
        .collect()
}

pub(crate) fn sign_wbi_query(params: &[(&str, &str)], mixin_key: &str, wts: u64) -> String {
    let mut pairs: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| {
            let filtered: String = v.chars().filter(|c| !matches!(c, '!' | '\'' | '(' | ')' | '*')).collect();
            ((*k).to_string(), filtered)
        })
        .collect();
    pairs.push(("wts".to_string(), wts.to_string()));
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    let query = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", crate::parse::encode_component(k), crate::parse::encode_component(v)))
        .collect::<Vec<_>>()
        .join("&");
    let w_rid = md5_hex(format!("{}{}", query, mixin_key).as_bytes());
    format!("{}&w_rid={}", query, w_rid)
}

async fn get_wbi_mixin_key() -> Option<String> {
    if let Some((at, key)) = WBI_KEY_CACHE.lock().as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(7200) && !key.is_empty() {
            return Some(key.clone());
        }
    }
    let nav = http::fetch_json("https://api.bilibili.com/x/web-interface/nav", &headers()).await.ok()?;
    let img = nav["data"]["wbi_img"]["img_url"].as_str()?;
    let sub = nav["data"]["wbi_img"]["sub_url"].as_str()?;
    let key = wbi_mixin_key(img, sub);
    if key.len() < 16 {
        return None;
    }
    *WBI_KEY_CACHE.lock() = Some((std::time::Instant::now(), key.clone()));
    Some(key)
}

async fn bili_search_type(search_type: &str, keyword: &str) -> Vec<Value> {
    let opts = headers();
    if let Some(mixin) = get_wbi_mixin_key().await {
        let wts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let qs = sign_wbi_query(&[("search_type", search_type), ("keyword", keyword)], &mixin, wts);
        let wbi_url = format!("https://api.bilibili.com/x/web-interface/wbi/search/type?{}", qs);
        if let Ok(v) = http::fetch_json(&wbi_url, &opts).await {
            let list = results(&v);
            if !list.is_empty() {
                return list;
            }
        }
    }
    let fallback_url = format!(
        "https://api.bilibili.com/x/web-interface/search/type?search_type={}&keyword={}",
        search_type,
        crate::parse::encode_component(keyword)
    );
    http::fetch_json(&fallback_url, &opts)
        .await
        .map(|v| results(&v))
        .unwrap_or_default()
}

async fn ugc_cid(title: &str, target_ep: i64) -> Option<i64> {
    let keyword = if target_ep > 0 { format!("{} 第{}集", title, target_ep) } else { title.to_string() };
    let list = bili_search_type("video", &keyword).await;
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
    let list = bili_search_type("media_bangumi", title).await;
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

    #[test]
    fn md5_and_wbi_signing_match_spec() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(b"message digest"), "f96b697d7cb7938d525a2f31aaf161d0");

        let mixin = wbi_mixin_key(
            "https://i0.hdslb.com/bfs/wbi/7cd084941338484aae1ad9425b84077c.png",
            "https://i0.hdslb.com/bfs/wbi/4932caff0ff746eab6f01bf08b70ac45.png",
        );
        assert_eq!(mixin, "ea1db124af3c7062474693fa704f4ff8");
        let signed = sign_wbi_query(&[("foo", "114"), ("bar", "514"), ("baz", "1919810")], &mixin, 1702204169);
        assert!(signed.contains("bar=514&baz=1919810&foo=114&wts=1702204169&w_rid="));
        assert_eq!(signed.split("w_rid=").nth(1).unwrap().len(), 32);
    }
}
