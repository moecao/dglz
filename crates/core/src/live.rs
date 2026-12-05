//! 直播源：解析 #genre# 文本与 M3U，多源并发合并，中文频道/分组归一化，IPv4 优先，本地缓存。

use crate::{http, state};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// 每个子切片代表同一份上游源及其备用镜像，组间并发拉取并合并，组内按顺序容灾回退
const LIVE_SOURCE_GROUPS: [&[&str]; 5] = [
    &[
        "https://fastly.jsdelivr.net/gh/Guovin/iptv-api@gd/output/result.txt",
        "https://cdn.jsdelivr.net/gh/Guovin/iptv-api@gd/output/result.txt",
        "https://gcore.jsdelivr.net/gh/Guovin/iptv-api@gd/output/result.txt",
    ],
    &[
        "https://live.zbds.top/tv/iptv4.txt",
        "https://fastly.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
        "https://cdn.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
    ],
    &[
        "https://fastly.jsdelivr.net/gh/Kimentanm/aptv@master/m3u/iptv.m3u",
        "https://cdn.jsdelivr.net/gh/Kimentanm/aptv@master/m3u/iptv.m3u",
    ],
    &[
        "https://fastly.jsdelivr.net/gh/ssili126/tv@main/itvlist.txt",
        "https://raw.githubusercontent.com/ssili126/tv/main/itvlist.txt",
    ],
    &[
        "https://fastly.jsdelivr.net/gh/fanmingming/live@main/tv/m3u/ipv6.m3u",
        "https://m3u.ibert.me/txt/fmml_ipv6.txt",
    ],
];

static GROUP_TITLE: Lazy<Regex> = Lazy::new(|| crate::logx::re(r#"group-title="([^"]*)""#));
static TRAILING_TAG_RE: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r#"(?i)\s*[\(\[（【](?:720p|1080p|4k|hd|sd|geo-blocked|not 24/7|ipv[46]|高清|标清|备用|测试)[\)\]）】]\s*"#)
});
static CCTV_NUM_RE: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r#"(?i)^cctv[\s\-_]*(4k|8k|\d+\+?)(?:$|[^\da-zA-Z])"#)
});

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn strip_leading_symbols(s: &str) -> &str {
    s.trim_start_matches(|c: char| {
        !c.is_alphanumeric() && !('\u{4e00}'..='\u{9fff}').contains(&c)
    })
    .trim()
}

fn is_meta_or_junk(s: &str) -> bool {
    let low = s.to_lowercase();
    if low.is_empty() {
        return true;
    }
    let junk_words = [
        "更新时间", "关于本源", "使用说明", "免责声明", "公告", "广告",
        "update", "about", "notice", "readme",
    ];
    if junk_words.iter().any(|w| low.contains(w)) {
        return true;
    }
    // 形如 2026-08-27 14:06:22 或 20260812 的时间戳假频道
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
    !has_cjk(s) && digits >= 8 && (s.contains('-') || s.contains(':') || s.len() <= 18)
}

/// 将英文/拼音/带图标的分组名统一成规范中文分组
fn normalize_group(raw: &str) -> Option<String> {
    let cleaned = strip_leading_symbols(raw);
    if is_meta_or_junk(cleaned) {
        return None;
    }
    let low = cleaned.to_lowercase();
    let mapped = if low.contains("央视") || low == "cctv" {
        if low.contains("付费") {
            "央视付费频道"
        } else {
            "央视频道"
        }
    } else if low.contains("卫视") || low == "satellite" || low == "weishi" {
        "卫视频道"
    } else if low.contains("港澳") || low.contains("港台") || low == "hk" || low == "tw" || low.contains("hong kong") || low.contains("taiwan") {
        "港澳台频道"
    } else if low.contains("体育") || low.contains("sport") {
        "体育频道"
    } else if low.contains("电影") || low.contains("影院") || low.contains("movie") || low.contains("film") || low.contains("cinema") {
        "电影频道"
    } else if low.contains("剧") || low.contains("drama") {
        "剧集频道"
    } else if low.contains("少儿") || low.contains("儿童") || low.contains("动画") || low.contains("动漫") || low.contains("kid") || low.contains("cartoon") || low.contains("animation") {
        "少儿频道"
    } else if low.contains("纪录") || low.contains("纪实") || low.contains("documentary") {
        "纪录频道"
    } else if low.contains("新闻") || low.contains("资讯") || low.contains("news") {
        "新闻资讯"
    } else if low.contains("财经") || low.contains("finance") || low.contains("business") {
        "财经频道"
    } else if low.contains("音乐") || low.contains("music") {
        "音乐频道"
    } else if low.contains("科教") || low.contains("教育") || low.contains("education") {
        "科教频道"
    } else if low.contains("数字") || low.contains("付费") {
        "数字频道"
    } else if low.contains("地方") || low.contains("省") || low.contains("local") || low.contains("province") {
        "地方频道"
    } else if low == "undefined" || low == "other" || low == "others" || low == "general" || low == "misc" || low == "default" || low == "默认分组" || low == "其他" {
        "其他频道"
    } else if low.contains("entertainment") || low.contains("variety") || low.contains("综合") || low.contains("娱乐") {
        "综合娱乐"
    } else if low.contains("religious") {
        "宗教频道"
    } else if has_cjk(cleaned) {
        cleaned
    } else {
        "其他频道"
    };
    Some(mapped.to_string())
}

const CCTV_TITLES: [(&str, &str); 19] = [
    ("1", "CCTV-1 综合"),
    ("2", "CCTV-2 财经"),
    ("3", "CCTV-3 综艺"),
    ("4", "CCTV-4 中文国际"),
    ("5", "CCTV-5 体育"),
    ("5+", "CCTV-5+ 体育赛事"),
    ("6", "CCTV-6 电影"),
    ("7", "CCTV-7 国防军事"),
    ("8", "CCTV-8 电视剧"),
    ("9", "CCTV-9 纪录"),
    ("10", "CCTV-10 科教"),
    ("11", "CCTV-11 戏曲"),
    ("12", "CCTV-12 社会与法"),
    ("13", "CCTV-13 新闻"),
    ("14", "CCTV-14 少儿"),
    ("15", "CCTV-15 音乐"),
    ("16", "CCTV-16 奥林匹克"),
    ("17", "CCTV-17 农业农村"),
    ("4k", "CCTV-4K 超高清"),
];

const EN_TO_ZH_CHANNELS: [(&str, &str); 46] = [
    ("anhui", "安徽卫视"),
    ("beijing", "北京卫视"),
    ("btv-1", "北京卫视"),
    ("btv1", "北京卫视"),
    ("chongqing", "重庆卫视"),
    ("dragon", "东方卫视"),
    ("dongfang", "东方卫视"),
    ("shanghai", "东方卫视"),
    ("southeast", "东南卫视"),
    ("fujian", "东南卫视"),
    ("gansu", "甘肃卫视"),
    ("guangdong", "广东卫视"),
    ("guangxi", "广西卫视"),
    ("guizhou", "贵州卫视"),
    ("hainan", "海南卫视"),
    ("hebei", "河北卫视"),
    ("heilongjiang", "黑龙江卫视"),
    ("henan", "河南卫视"),
    ("hubei", "湖北卫视"),
    ("hunan", "湖南卫视"),
    ("inner mongolia", "内蒙古卫视"),
    ("neimenggu", "内蒙古卫视"),
    ("jiangsu", "江苏卫视"),
    ("jiangxi", "江西卫视"),
    ("jilin", "吉林卫视"),
    ("liaoning", "辽宁卫视"),
    ("ningxia", "宁夏卫视"),
    ("qinghai", "青海卫视"),
    ("shaanxi", "陕西卫视"),
    ("shandong", "山东卫视"),
    ("shanxi", "山西卫视"),
    ("shenzhen", "深圳卫视"),
    ("sichuan", "四川卫视"),
    ("tianjin", "天津卫视"),
    ("tibet", "西藏卫视"),
    ("xizang", "西藏卫视"),
    ("xinjiang", "新疆卫视"),
    ("yunnan", "云南卫视"),
    ("zhejiang", "浙江卫视"),
    ("phoenix chinese", "凤凰卫视中文台"),
    ("phoenix infonews", "凤凰卫视资讯台"),
    ("phoenix hong kong", "凤凰卫视香港台"),
    ("tvb jade", "翡翠台"),
    ("tvb pearl", "明珠台"),
    ("cetv-1", "中国教育1台"),
    ("cetv1", "中国教育1台"),
];

/// 清洗并中文化频道名称；纯外文且非主流台标的杂项频道返回 None 过滤掉
fn normalize_channel_name(raw: &str) -> Option<String> {
    let cleaned = TRAILING_TAG_RE
        .replace_all(strip_leading_symbols(raw), "")
        .replace('_', " ")
        .trim()
        .to_string();
    if is_meta_or_junk(&cleaned) {
        return None;
    }

    // 统一 CCTV-1 / CCTV1 / CCTV-1综合 等命名，让各源同名台自动聚合备用线路
    if let Some(cap) = CCTV_NUM_RE.captures(&cleaned) {
        let num = cap.get(1).map(|m| m.as_str()).unwrap_or("").to_lowercase();
        let rest = cleaned[cap.get(0).map(|m| m.end()).unwrap_or(0)..].trim();
        // 保留 欧洲/美洲 等特殊后缀
        if rest.contains("欧洲") || rest.contains("美洲") {
            return Some(format!("CCTV-{} {}", num.to_uppercase(), rest));
        }
        if let Some((_, zh)) = CCTV_TITLES.iter().find(|(k, _)| *k == num) {
            return Some((*zh).to_string());
        }
        return Some(format!("CCTV-{}", num.to_uppercase()));
    }

    let low = cleaned.to_lowercase();
    if !has_cjk(&cleaned) {
        for (en, zh) in EN_TO_ZH_CHANNELS {
            if low.contains(en) {
                return Some(zh.to_string());
            }
        }
        // 仅保留知名国际/电影台标，过滤掉纯英文或拼音的杂项失效台
        let keep_en = ["cgtn", "chc", "hbo", "tvb", "axn", "now"];
        if keep_en.iter().any(|k| low.starts_with(k)) {
            return Some(cleaned);
        }
        return None;
    }

    // 去掉多余空格和"高清"后缀以便聚合
    let compact = cleaned
        .replace("高清", "")
        .replace("超清", "")
        .replace("标清", "")
        .trim()
        .to_string();
    if compact.is_empty() {
        Some(cleaned)
    } else {
        Some(compact)
    }
}

fn is_ipv6_url(url: &str) -> bool {
    url.contains("://[")
}

#[derive(Default)]
struct Builder {
    order: Vec<String>,
    seen: HashSet<String>,
    map: HashMap<String, Vec<(String, Vec<String>)>>,
}

impl Builder {
    fn touch(&mut self, group: &str) {
        if self.seen.insert(group.to_string()) {
            self.order.push(group.to_string());
        }
    }

    fn append(&mut self, name: &str, url: &str, group: &str) {
        let Some(norm_group) = normalize_group(group) else { return };
        let Some(norm_name) = normalize_channel_name(name) else { return };
        self.touch(&norm_group);
        let list = self.map.entry(norm_group).or_default();
        if let Some(c) = list.iter_mut().find(|c| c.0 == norm_name) {
            if !c.1.contains(&url.to_string()) {
                c.1.push(url.to_string());
            }
        } else {
            list.push((norm_name, vec![url.to_string()]));
        }
    }

    fn groups(self) -> Vec<Value> {
        let mut map = self.map;
        self.order
            .into_iter()
            .filter_map(|g| {
                let mut ch = map.remove(&g).unwrap_or_default();
                if ch.is_empty() {
                    return None;
                }
                let items: Vec<Value> = ch
                    .drain(..)
                    .map(|(n, mut l)| {
                        // IPv4 线路排在 IPv6 之前，HTTPS 优先，避免双栈缺失时首条直接超时
                        l.sort_by_key(|u| (is_ipv6_url(u), !u.starts_with("https://")));
                        json!({ "name": n, "title": n, "links": l })
                    })
                    .collect();
                Some(json!({ "id": g, "title": g, "items": items }))
            })
            .collect()
    }
}

fn parse_into_builder(text: &str, b: &mut Builder) {
    if text.contains("#EXTM3U") {
        let mut name = String::new();
        let mut group = "其他频道".to_string();
        for raw in text.lines() {
            let line = raw.trim();
            if line.starts_with("#EXTINF") {
                let n = line.rsplit(',').next().unwrap_or("").trim();
                name = if n.is_empty() { "频道".to_string() } else { n.to_string() };
                if let Some(c) = GROUP_TITLE.captures(line) {
                    let g = c.get(1).map(|m| m.as_str()).unwrap_or("");
                    group = if g.is_empty() { "其他频道".to_string() } else { g.to_string() };
                }
            } else if line.starts_with("http") {
                let n = if name.is_empty() { "频道".to_string() } else { name.clone() };
                let g = group.clone();
                b.append(&n, line, &g);
                name.clear();
            }
        }
    } else {
        let mut current = "其他频道".to_string();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if line.contains("#genre#") {
                let g = line.split(',').next().unwrap_or("").trim();
                current = if g.is_empty() { "其他频道".to_string() } else { g.to_string() };
                continue;
            }
            let idx = match line.find(',') { Some(i) => i, None => continue };
            let name = line[..idx].trim();
            let url = line[idx + 1..].trim();
            if name.is_empty() || !url.starts_with("http") {
                continue;
            }
            let g = current.clone();
            b.append(name, url, &g);
        }
    }
}

pub fn parse_live(text: &str) -> Vec<Value> {
    let mut b = Builder::default();
    parse_into_builder(text, &mut b);
    b.groups()
}

fn cache_file() -> std::path::PathBuf {
    state::data_dir().join("live_v3.txt")
}

async fn fetch_source_group(urls: &[&str]) -> Result<String, String> {
    let mut last_err = String::new();
    for url in urls {
        let opts = http::Opts { timeout_secs: 6, ..Default::default() };
        match http::fetch_text(url, &opts).await {
            Ok(text) if !parse_live(&text).is_empty() => return Ok(text),
            Ok(_) => last_err = "直播源内容为空".to_string(),
            Err(e) => last_err = e,
        }
    }
    Err(if last_err.is_empty() { "直播源拉取失败".to_string() } else { last_err })
}

pub async fn load_live(force: bool) -> Value {
    if !force {
        if let Ok(cached) = std::fs::read_to_string(cache_file()) {
            let groups = parse_live(&cached);
            if !groups.is_empty() {
                return json!({ "ok": true, "groups": groups, "cached": true });
            }
        }
    }
    // 并发拉取内置中国直播源 + 已启用 TVBox 源里的 lives 直播列表，合并同名频道备用线路
    let mut tvbox_groups: Vec<Vec<String>> = crate::config::live_urls()
        .into_iter()
        .filter(|u| !u.contains("epg.pw/test_channels"))
        .map(|u| vec![u])
        .collect();
    let mut all_groups: Vec<Vec<String>> = LIVE_SOURCE_GROUPS
        .iter()
        .map(|g| g.iter().map(|s| (*s).to_string()).collect())
        .collect();
    all_groups.append(&mut tvbox_groups);
    let futs = all_groups.into_iter().map(|group| async move {
        let refs: Vec<&str> = group.iter().map(|s| s.as_str()).collect();
        fetch_source_group(&refs).await
    });
    let results = futures_util::future::join_all(futs).await;
    let mut b = Builder::default();
    let mut combined_text = String::new();
    let mut last_error = String::new();
    for res in results {
        match res {
            Ok(text) => {
                parse_into_builder(&text, &mut b);
                // 按格式保留分块标记，避免 M3U 与 #genre# 混在一起导致二次解析失效
                if text.contains("#EXTM3U") {
                    for line in text.lines() {
                        combined_text.push_str(line);
                        combined_text.push('\n');
                    }
                } else {
                    combined_text.push_str(&text);
                    combined_text.push('\n');
                }
            }
            Err(e) => {
                if last_error.is_empty() {
                    last_error = e;
                }
            }
        }
    }
    let groups = b.groups();
    if !groups.is_empty() {
        // 将归一化后的统一 #genre# 文本写入缓存，二次读取既快又能保持 M3U + TXT 混合合并结果
        let mut cache_out = String::new();
        for g in &groups {
            if let (Some(title), Some(items)) = (g["title"].as_str(), g["items"].as_array()) {
                cache_out.push_str(title);
                cache_out.push_str(",#genre#\n");
                for it in items {
                    if let (Some(name), Some(links)) = (it["title"].as_str(), it["links"].as_array()) {
                        for l in links {
                            if let Some(u) = l.as_str() {
                                cache_out.push_str(name);
                                cache_out.push(',');
                                cache_out.push_str(u);
                                cache_out.push('\n');
                            }
                        }
                    }
                }
            }
        }
        if let Err(e) = std::fs::write(cache_file(), &cache_out) {
            log::warn!("[live] 写缓存失败: {}", e);
        }
        return json!({ "ok": true, "groups": groups });
    }
    json!({ "ok": false, "error": if last_error.is_empty() { "直播源加载失败".to_string() } else { last_error } })
}

pub async fn ipc_load(args: &Value) -> Value {
    load_live(args["force"].as_bool().unwrap_or(false)).await
}

/// 并发自动检测一批直播频道的可用性：每个频道依次/并发测试前几条线路，发现可用即标绿并记录最低延迟
pub async fn ipc_probe_channels(app: &tauri::AppHandle, args: &Value) -> Value {
    use tauri::Emitter;
    let Some(channels) = args["channels"].as_array() else {
        return json!({ "ok": true, "results": [] });
    };
    let probe_id = args["probeId"].as_u64().unwrap_or(0);
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(24));
    let mut futs = Vec::new();
    for ch in channels.iter().take(120) {
        let title = ch["title"].as_str().unwrap_or("").to_string();
        let links: Vec<String> = ch["links"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        if title.is_empty() || links.is_empty() {
            continue;
        }
        let sem = sem.clone();
        let app = app.clone();
        futs.push(async move {
            let _permit = sem.acquire().await.ok()?;
            let mut best: Option<(usize, bool, u64)> = None;
            // 最多测前 3 条线路，取延迟最低的可用线路
            for (idx, u) in links.iter().take(3).enumerate() {
                let (ok, is_m3u8, ms) = crate::proxy::probe_single_url(u, "", 3).await;
                if ok {
                    if best.map(|b| ms < b.2).unwrap_or(true) {
                        best = Some((idx, is_m3u8, ms));
                    }
                    if ms <= 600 {
                        break; // 足够快，无需再测备用线
                    }
                }
            }
            let res = match best {
                Some((idx, is_m3u8, ms)) => json!({
                    "probeId": probe_id,
                    "title": title,
                    "playable": true,
                    "bestIndex": idx,
                    "isM3u8": is_m3u8,
                    "ms": ms
                }),
                None => json!({
                    "probeId": probe_id,
                    "title": title,
                    "playable": false,
                    "bestIndex": 0,
                    "isM3u8": false,
                    "ms": 9999
                }),
            };
            let _ = app.emit("live:probe-progress", &res);
            Some(res)
        });
    }
    let results: Vec<Value> = futures_util::future::join_all(futs).await.into_iter().flatten().collect();
    json!({ "ok": true, "probeId": probe_id, "results": results })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_genre_and_merges_duplicates() {
        let t = "📺央视频道,#genre#\nCCTV1,http://a/1.m3u8\nCCTV-1 综合,http://b/1.m3u8\nCCTV1,http://a/1.m3u8\n// c\nbad,ftp://x\n卫视,#genre#\nHunan TV (1080p),http://c/h.m3u8\n更新时间,#genre#\n2026-08-27,http://d/x.m3u8\n";
        let g = parse_live(t);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0]["title"], "央视频道");
        assert_eq!(g[0]["items"][0]["title"], "CCTV-1 综合");
        assert_eq!(g[0]["items"][0]["links"].as_array().unwrap().len(), 2);
        assert_eq!(g[1]["title"], "卫视频道");
        assert_eq!(g[1]["items"][0]["name"], "湖南卫视");
    }

    #[test]
    fn parses_m3u_group_titles_and_ipv4_first() {
        let t = "#EXTM3U\n#EXTINF:-1 group-title=\"News\",CCTV-13\nhttp://[2409:1::1]/1.m3u8\n#EXTINF:-1 group-title=\"新闻\",CCTV13新闻\nhttp://1.2.3.4/1.m3u8\n";
        let g = parse_live(t);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0]["title"], "新闻资讯");
        let links = g[0]["items"][0]["links"].as_array().unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0], "http://1.2.3.4/1.m3u8");
        assert_eq!(normalize_channel_name("CCTV4K超高清").as_deref(), Some("CCTV-4K 超高清"));
        assert_eq!(normalize_channel_name("CCTV5+体育").as_deref(), Some("CCTV-5+ 体育赛事"));
    }

    #[test]
    fn garbage_yields_no_groups() {
        assert!(parse_live("").is_empty());
        assert!(parse_live("随便一段文字").is_empty());
    }
}
