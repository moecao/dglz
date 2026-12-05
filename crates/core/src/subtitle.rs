//! 字幕自动匹配与格式转换（SRT / ASS / VTT -> WebVTT）。
//! 支持：
//! 1. 从磁力种子内嵌字幕文件读取并转码为 WebVTT；
//! 2. 在线并发搜索中文字幕（迅雷字幕库 + OpenSubtitles 中文），自动转码并挂载到本地代理。

use crate::{http, proxy};
use futures_util::future::join_all;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::time::Duration;

static RE_RELEASE_TAGS: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"(?i)\b(2160p|1080p|720p|480p|4k|8k|uhd|hdr10?|dv|bluray|bdrip|brrip|web-dl|webdl|webrip|hdrip|dvdrip|hdtv|remux|x264|x265|h\.?264|h\.?265|hevc|avc|aac|ac3|dts|ddp5\.?1|atmos|truehd|10bit|8bit|yts|yify|rarbg|sparks|geckos|fgt|ettv|eztv|amzn|nf|dsnp|hmax|atvp|mp4|mkv|avi)\b")
});
static RE_BRACKET: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"[\[\(【（][^\]\)】）]*[\]\)】）]"));
static RE_YEAR: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"\b(19\d{2}|20\d{2})\b"));
static RE_SRT_TIME: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"^(\d{1,2}:\d{2}:\d{2})[,.](\d{3})\s*-->\s*(\d{1,2}:\d{2}:\d{2})[,.](\d{3})(.*)$")
});
static RE_ASS_TAG: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"\{[^}]*\}"));
static RE_HTML_TAG: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"</?[a-zA-Z][^>]*>"));

pub fn is_subtitle_file(name: &str) -> bool {
    let low = name.to_lowercase();
    [".srt", ".vtt", ".ass", ".ssa"]
        .iter()
        .any(|ext| low.ends_with(ext))
}

pub fn subtitle_lang_score(name: &str) -> u8 {
    let low = name.to_lowercase();
    if low.contains("chs")
        || low.contains("zh-cn")
        || low.contains("zh_cn")
        || low.contains("zh-hans")
        || low.contains("sc")
        || low.contains("简")
        || low.contains("中英")
        || low.contains("双语")
    {
        return 4;
    }
    if low.contains("cht")
        || low.contains("zh-tw")
        || low.contains("zh-hk")
        || low.contains("zh-hant")
        || low.contains("tc")
        || low.contains("繁")
        || low.contains("chi")
        || low.contains("zho")
        || low.contains("chinese")
        || low.contains("中")
    {
        return 3;
    }
    if low.contains("eng") || low.contains(".en.") {
        return 1;
    }
    2
}

/// 自动识别编码（UTF-8 / UTF-16LE / UTF-16BE / GB18030）并解码为 UTF-8 字符串
pub fn bytes_to_utf8(raw: &[u8]) -> String {
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&raw[3..]).into_owned();
    }
    if raw.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&raw[2..]);
        return cow.into_owned();
    }
    if raw.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(&raw[2..]);
        return cow.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(raw);
    cow.into_owned()
}

fn pad_time_2(t: &str) -> String {
    let parts: Vec<&str> = t.trim().split(':').collect();
    if parts.len() == 3 {
        let h = format!("{:0>2}", parts[0]);
        let m = format!("{:0>2}", parts[1]);
        let s = format!("{:0>2}", parts[2]);
        format!("{}:{}:{}", h, m, s)
    } else {
        t.trim().to_string()
    }
}

fn ass_time_to_vtt(t: &str) -> Option<String> {
    let t = t.trim();
    let (hms, frac) = t.split_once('.')?;
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let s: u32 = parts[2].parse().ok()?;
    let digits: String = frac.chars().take_while(|c| c.is_ascii_digit()).take(3).collect();
    if digits.is_empty() {
        return None;
    }
    let ms = format!("{:0<3}", digits);
    Some(format!("{:02}:{:02}:{:02}.{}", h, m, s, ms))
}

/// 将 SRT / ASS / SSA / VTT 转为标准 WebVTT
pub fn to_vtt(raw: &[u8]) -> Option<String> {
    let text = bytes_to_utf8(raw).replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("WEBVTT") {
        return Some(format!("{}\n", trimmed));
    }

    // ASS / SSA 解析
    if trimmed.contains("[Events]") && trimmed.contains("Dialogue:") {
        let mut format_cols: Vec<String> = Vec::new();
        let mut cues: Vec<String> = Vec::new();
        let mut in_events = false;
        for line in trimmed.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_events = l.eq_ignore_ascii_case("[Events]");
                continue;
            }
            if !in_events {
                continue;
            }
            if let Some(rest) = l.strip_prefix("Format:") {
                format_cols = rest.split(',').map(|c| c.trim().to_lowercase()).collect();
                continue;
            }
            if let Some(rest) = l.strip_prefix("Dialogue:") {
                let start_idx = format_cols.iter().position(|c| c == "start").unwrap_or(1);
                let end_idx = format_cols.iter().position(|c| c == "end").unwrap_or(2);
                let text_idx = format_cols.iter().position(|c| c == "text").unwrap_or(9);
                let n_split = text_idx + 1;
                let fields: Vec<&str> = rest.splitn(n_split, ',').collect();
                if fields.len() <= text_idx {
                    continue;
                }
                let Some(st) = ass_time_to_vtt(fields[start_idx]) else { continue };
                let Some(ed) = ass_time_to_vtt(fields[end_idx]) else { continue };
                let body = RE_ASS_TAG.replace_all(fields[text_idx], "");
                let body = body.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
                let body = body.trim();
                if !body.is_empty() {
                    cues.push(format!("{} --> {}\n{}", st, ed, body));
                }
            }
        }
        if !cues.is_empty() {
            return Some(format!("WEBVTT\n\n{}\n", cues.join("\n\n")));
        }
        return None;
    }

    // SRT 解析
    let mut out = String::from("WEBVTT\n\n");
    let mut has_cue = false;
    for block in trimmed.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(|l| l.trim_end()).filter(|l| !l.is_empty()).collect();
        if lines.is_empty() {
            continue;
        }
        let mut time_idx = None;
        for (i, l) in lines.iter().enumerate().take(2) {
            if RE_SRT_TIME.is_match(l.trim()) {
                time_idx = Some(i);
                break;
            }
        }
        let Some(ti) = time_idx else { continue };
        if let Some(cap) = RE_SRT_TIME.captures(lines[ti].trim()) {
            let st = format!("{}.{}", pad_time_2(&cap[1]), &cap[2]);
            let ed = format!("{}.{}", pad_time_2(&cap[3]), &cap[4]);
            let extra = cap.get(5).map(|m| m.as_str()).unwrap_or("");
            let body_lines: Vec<String> = lines[ti + 1..]
                .iter()
                .map(|l| {
                    let s = RE_ASS_TAG.replace_all(l, "");
                    RE_HTML_TAG.replace_all(&s, "").trim().to_string()
                })
                .filter(|s| !s.is_empty())
                .collect();
            if !body_lines.is_empty() {
                has_cue = true;
                out.push_str(&format!("{} --> {}{}\n{}\n\n", st, ed, extra, body_lines.join("\n")));
            }
        }
    }
    if has_cue {
        Some(out)
    } else {
        None
    }
}

/// 从片名或种子文件名提取干净的字幕搜索词与年份
pub fn extract_clean_title(title: &str, file_name: &str) -> (String, Option<String>) {
    let raw = if !file_name.trim().is_empty() { file_name } else { title };
    let stem = raw
        .rsplit_once('.')
        .map(|(a, _)| a)
        .unwrap_or(raw)
        .replace(['.', '_', '-'], " ");
    let year = RE_YEAR.find(&stem).map(|m| m.as_str().to_string());
    let cleaned = RE_BRACKET.replace_all(&stem, " ");
    let cleaned = RE_RELEASE_TAGS.replace_all(&cleaned, " ");
    let cleaned = if let Some(ref y) = year {
        cleaned.replacen(y, " ", 1)
    } else {
        cleaned.into_owned()
    };
    let words: Vec<&str> = cleaned.split_whitespace().take(6).collect();
    let q = words.join(" ").trim().to_string();
    if q.is_empty() {
        (title.trim().to_string(), year)
    } else {
        (q, year)
    }
}

async fn fetch_xunlei_subtitles(query: &str) -> Vec<(String, String, String)> {
    let enc: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let url = format!("https://api-shoulei-ssl.xunlei.com/oracle/subtitle?name={}", enc);
    let opts = http::Opts { timeout_secs: 5, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(arr) = v["data"].as_array() else { return vec![]; };
    let mut out = Vec::new();
    for it in arr.iter().take(12) {
        let sub_url = it["url"].as_str().unwrap_or("").trim().to_string();
        if sub_url.is_empty() || !sub_url.starts_with("http") {
            continue;
        }
        let name = it["name"].as_str().unwrap_or("中文字幕").to_string();
        let langs = it["languages"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let combined = format!("{} {}", name, langs).to_lowercase();
        if combined.contains("chi")
            || combined.contains("chs")
            || combined.contains("cht")
            || combined.contains("zh")
            || combined.contains("中")
            || combined.contains("简")
            || combined.contains("繁")
            || langs.is_empty()
        {
            out.push((name, sub_url, "迅雷字幕".to_string()));
        }
    }
    out
}

const MAX_SUBTITLE_BYTES: usize = 4 * 1024 * 1024;

fn read_limited<R: std::io::Read>(mut r: R, limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = r.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        if out.len().saturating_add(n) > limit {
            return None;
        }
        out.extend_from_slice(&chunk[..n]);
    }
    if out.is_empty() { None } else { Some(out) }
}

fn is_subtitle_ext(name: &str) -> bool {
    let low = name.to_lowercase();
    low.ends_with(".srt") || low.ends_with(".ass") || low.ends_with(".ssa") || low.ends_with(".vtt")
}

fn subtitle_name_rank(name: &str) -> u8 {
    let low = name.to_lowercase();
    if low.contains("chs") || low.contains("简") || low.contains("zh-cn") || low.contains("sc") {
        0
    } else if low.contains("cht") || low.contains("繁") || low.contains("zh") || low.contains("chi") || low.contains("中") {
        1
    } else {
        2
    }
}

/// 内存解压 `.gz` / `.zip` 字幕流（带 4MB 解压上限防炸弹）；明文字幕原样返回
pub(crate) fn extract_subtitle_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < 2 {
        return None;
    }
    // GZIP 魔数 1F 8B
    if raw[0] == 0x1f && raw[1] == 0x8b {
        let dec = flate2::read::GzDecoder::new(raw);
        return read_limited(dec, MAX_SUBTITLE_BYTES);
    }
    // ZIP Local File Header 魔数 50 4B 03 04
    if raw.len() >= 30 && &raw[..4] == b"PK\x03\x04" {
        let mut pos = 0usize;
        let mut best: Option<(u8, Vec<u8>)> = None;
        while pos + 30 <= raw.len() && &raw[pos..pos + 4] == b"PK\x03\x04" {
            let flags = u16::from_le_bytes([raw[pos + 6], raw[pos + 7]]);
            let method = u16::from_le_bytes([raw[pos + 8], raw[pos + 9]]);
            let comp_size = u32::from_le_bytes([raw[pos + 18], raw[pos + 19], raw[pos + 20], raw[pos + 21]]) as usize;
            let name_len = u16::from_le_bytes([raw[pos + 26], raw[pos + 27]]) as usize;
            let extra_len = u16::from_le_bytes([raw[pos + 28], raw[pos + 29]]) as usize;
            let name_start = pos + 30;
            let data_start = name_start.saturating_add(name_len).saturating_add(extra_len);
            if data_start > raw.len() {
                break;
            }
            let name = String::from_utf8_lossy(&raw[name_start..name_start + name_len]).into_owned();
            // data descriptor (bit 3) 且 comp_size == 0 时无法靠 local header 切边界，直接尝试对剩余流做 deflate
            let data_end = if (flags & 0x08) != 0 && comp_size == 0 {
                raw.len()
            } else {
                data_start.saturating_add(comp_size).min(raw.len())
            };
            let payload = &raw[data_start..data_end];
            if is_subtitle_ext(&name) {
                let decoded = match method {
                    0 => (payload.len() <= MAX_SUBTITLE_BYTES && !payload.is_empty()).then(|| payload.to_vec()),
                    8 => read_limited(flate2::read::DeflateDecoder::new(payload), MAX_SUBTITLE_BYTES),
                    _ => None,
                };
                if let Some(buf) = decoded {
                    let rank = subtitle_name_rank(&name);
                    if best.as_ref().map(|(r, _)| rank < *r).unwrap_or(true) {
                        best = Some((rank, buf));
                    }
                }
            }
            if data_end <= pos || ((flags & 0x08) != 0 && comp_size == 0) {
                break;
            }
            pos = data_end;
        }
        return best.map(|(_, b)| b);
    }
    (raw.len() <= MAX_SUBTITLE_BYTES).then(|| raw.to_vec())
}

async fn fetch_opensubtitles_chinese(query: &str) -> Vec<(String, String, String)> {
    let enc: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let url = format!(
        "https://rest.opensubtitles.org/search/query-{}/sublanguageid-chi,zho,chs,cht",
        enc
    );
    let opts = http::Opts {
        headers: vec![
            ("User-Agent".into(), "SiyecaoTV v6.4.0".into()),
            ("X-User-Agent".into(), "SiyecaoTV v6.4.0".into()),
        ],
        timeout_secs: 6,
        ..Default::default()
    };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(arr) = v.as_array() else { return vec![]; };
    let mut out = Vec::new();
    for it in arr.iter().take(10) {
        let fmt = it["SubFormat"].as_str().unwrap_or("").to_lowercase();
        if !matches!(fmt.as_str(), "srt" | "ass" | "ssa" | "vtt") {
            continue;
        }
        let name = it["SubFileName"].as_str().unwrap_or("OpenSubtitles 中文字幕").to_string();
        let dl = it["SubDownloadLink"]
            .as_str()
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .or_else(|| {
                let file_id = it["IDSubtitleFile"].as_str().unwrap_or("").trim();
                if file_id.is_empty() {
                    None
                } else {
                    Some(format!("https://dl.opensubtitles.org/en/download/subencoding-utf8/file/{}", file_id))
                }
            });
        if let Some(dl_url) = dl {
            out.push((name, dl_url, "OpenSubtitles".to_string()));
        }
    }
    out
}

async fn download_and_register_vtt(name: &str, url: &str, source: &str) -> Option<Value> {
    let parsed = url::Url::parse(url).ok()?;
    if proxy::blocked(&parsed).await {
        return None;
    }
    let resp = proxy::CLIENT
        .get(url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() > MAX_SUBTITLE_BYTES {
        return None;
    }
    let plain = extract_subtitle_bytes(&bytes)?;
    let vtt = to_vtt(&plain)?;
    let vtt_url = proxy::register_subtitle(vtt);
    if vtt_url.is_empty() {
        return None;
    }
    Some(json!({
        "label": format!("中文字幕 · {}", name.chars().take(28).collect::<String>()),
        "lang": "zh",
        "url": vtt_url,
        "source": source
    }))
}

/// 在线自动匹配中文字幕：并发查询迅雷字幕与 OpenSubtitles，下载并转为本地 WebVTT URL
pub async fn auto_match_chinese(title: &str, file_name: &str) -> Vec<Value> {
    let (clean_fn, year) = extract_clean_title(title, file_name);
    let mut queries = vec![clean_fn.clone()];
    if !title.trim().is_empty() && title.trim() != clean_fn {
        queries.push(title.trim().to_string());
    }
    if let Some(y) = year {
        let with_year = format!("{} {}", clean_fn, y);
        if !queries.contains(&with_year) {
            queries.push(with_year);
        }
    }

    let mut search_futs = Vec::new();
    for q in queries.iter().take(2) {
        let q1 = q.clone();
        let q2 = q.clone();
        search_futs.push(tokio::spawn(async move {
            let (a, b) = tokio::join!(fetch_xunlei_subtitles(&q1), fetch_opensubtitles_chinese(&q2));
            let mut merged = a;
            merged.extend(b);
            merged
        }));
    }

    let mut candidates: Vec<(String, String, String)> = Vec::new();
    for res in join_all(search_futs).await {
        if let Ok(list) = res {
            candidates.extend(list);
        }
    }
    candidates.sort_by_key(|(name, _, _)| std::cmp::Reverse(subtitle_lang_score(name)));
    candidates.truncate(6);

    let dl_futs: Vec<_> = candidates
        .into_iter()
        .map(|(n, u, s)| async move { download_and_register_vtt(&n, &u, &s).await })
        .collect();
    join_all(dl_futs).await.into_iter().flatten().collect()
}

pub async fn ipc_search(args: &Value) -> Value {
    let title = args["title"].as_str().unwrap_or("").trim();
    let file_name = args["fileName"].as_str().unwrap_or("").trim();
    if title.is_empty() && file_name.is_empty() {
        return json!({ "ok": false, "error": "缺少片名" });
    }
    let items = auto_match_chinese(title, file_name).await;
    json!({ "ok": true, "items": items })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P0-6 回归：含中文 / emoji / 非 ASCII 的异常 ASS 时间戳绝不能按字节切片触发 UTF-8 panic
    #[test]
    fn ass_time_handles_utf8_and_emoji_without_panic() {
        assert_eq!(ass_time_to_vtt("0:01:02.34").as_deref(), Some("00:01:02.340"));
        assert_eq!(ass_time_to_vtt("1:23:45.6789").as_deref(), Some("01:23:45.678"));
        assert_eq!(ass_time_to_vtt("0:00:05.12中").as_deref(), Some("00:00:05.120"));
        assert_eq!(ass_time_to_vtt("0:00:05.中文"), None);
        assert_eq!(ass_time_to_vtt("0:00:05.🎬12"), None);
        assert_eq!(ass_time_to_vtt("0:00:05.1🎬"), Some("00:00:05.100".to_string()));
    }

    #[test]
    fn to_vtt_parses_chinese_ass_and_rejects_corrupt_timestamps() {
        let ass = "[Script Info]\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.2中,0:00:03.50,Default,,0,0,0,,你好世界🎬\nDialogue: 0,0:00:04.中文,0:00:05.00,Default,,0,0,0,,坏行\n";
        let vtt = to_vtt(ass.as_bytes()).expect("有效行应成功转为 VTT");
        assert!(vtt.contains("00:00:01.200 --> 00:00:03.500"));
        assert!(vtt.contains("你好世界🎬"));
        assert!(!vtt.contains("坏行"));
    }

    #[test]
    fn extract_subtitle_bytes_handles_gzip_and_zip() {
        use std::io::Write;
        let srt = "1\n00:00:01,000 --> 00:00:03,000\n中文字幕测试\n";
        // GZIP 压缩往返
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(srt.as_bytes()).unwrap();
        let gz_bytes = gz.finish().unwrap();
        let dec_gz = extract_subtitle_bytes(&gz_bytes).expect("gzip 解压成功");
        assert!(to_vtt(&dec_gz).unwrap().contains("中文字幕测试"));

        // ZIP (Deflate) 压缩往返
        let mut def = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        def.write_all(srt.as_bytes()).unwrap();
        let comp = def.finish().unwrap();
        let fname = b"movie.chs.srt";
        let mut zip = Vec::new();
        zip.extend_from_slice(b"PK\x03\x04");
        zip.extend_from_slice(&20u16.to_le_bytes()); // version
        zip.extend_from_slice(&0u16.to_le_bytes());  // flags
        zip.extend_from_slice(&8u16.to_le_bytes());  // deflate
        zip.extend_from_slice(&0u16.to_le_bytes());  // time
        zip.extend_from_slice(&0u16.to_le_bytes());  // date
        zip.extend_from_slice(&0u32.to_le_bytes());  // crc
        zip.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(srt.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(fname.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());  // extra len
        zip.extend_from_slice(fname);
        zip.extend_from_slice(&comp);
        let dec_zip = extract_subtitle_bytes(&zip).expect("zip 解压成功");
        assert!(to_vtt(&dec_zip).unwrap().contains("中文字幕测试"));
    }
}
