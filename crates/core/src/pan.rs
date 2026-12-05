//! 网盘资源聚合导航与 Cookie 携带解析。
//! - 从已启用的 TVBox 多源配置中自动识别网盘站点（夸克 / 阿里云盘 / UC / 百度 / 115 / 迅雷 / 天翼 / PikPak / 移动）
//! - 并发检索 CMS 站点中的网盘资源并按网盘类型分类筛选，支持设置页自定义各大网盘 Cookie。

use crate::{cms, config, douban, http, proxy, state};
use futures_util::future::join_all;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

static PAN_CACHE: Lazy<Mutex<HashMap<String, (Instant, Vec<Value>)>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static COVER_CACHE: Lazy<Mutex<HashMap<String, String>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static COVER_DISK_LOADED: Lazy<Mutex<bool>> = Lazy::new(|| Mutex::new(false));
static RE_CLEAN_TITLE: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"(?i)(\[[^\]]*\]|【[^】]*】|\([^)]*\)|（[^）]*）|第[一二三四五六七八九十\d]+[季部集话期]|全\d+集|4K|2160p|1080p|720p|HDR|DV|杜比视界|蓝光|原盘|Remux|WEB-?DL|BD|HD|国语|粤语|中字|特效字幕|合集|更新至.*)")
});
static RE_WOGG_CARD: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r#"href="(/voddetail/\d+\.html)"[^>]*title="([^"]+)"[^>]*>.*?data-(?:src|original)="([^"]+)""#)
});
static RE_WOGG_CARD_ALT: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r#"data-(?:src|original)="([^"]+)"[^>]*alt="([^"]+)"[^>]*>.*?href="(/voddetail/\d+\.html)""#)
});

fn map_pansou_type(t: &str) -> (&'static str, &'static str) {
    match t.to_lowercase().as_str() {
        "quark" => ("quark", "夸克网盘"),
        "aliyun" | "alipan" => ("aliyun", "阿里云盘"),
        "uc" => ("uc", "UC网盘"),
        "baidu" => ("baidu", "百度网盘"),
        "115" | "pan115" => ("pan115", "115网盘"),
        "xunlei" | "thunder" => ("thunder", "迅雷云盘"),
        "tianyi" | "189" => ("tianyi", "天翼云盘"),
        "pikpak" => ("pikpak", "PikPak"),
        "mobile" | "139" | "pan139" => ("pan139", "移动云盘"),
        _ => ("other", "网盘资源"),
    }
}

fn evict_pan_cache(c: &mut HashMap<String, (Instant, Vec<Value>)>, max: usize) {
    if c.len() < max {
        return;
    }
    c.retain(|_, (ts, _)| ts.elapsed() < Duration::from_secs(600));
    if c.len() >= max {
        let mut entries: Vec<(String, Instant)> = c.iter().map(|(k, (ts, _))| (k.clone(), *ts)).collect();
        entries.sort_by_key(|(_, ts)| *ts);
        let drop_n = c.len() - max / 2;
        for (k, _) in entries.into_iter().take(drop_n) {
            c.remove(&k);
        }
    }
}

fn pan_quality_score(title: &str) -> u8 {
    let low = title.to_lowercase();
    if low.contains("4k") || low.contains("2160p") || low.contains("杜比") || low.contains("remux") || low.contains("原盘") {
        3
    } else if low.contains("1080p") || low.contains("蓝光") || low.contains("hdr") || low.contains("高码") {
        2
    } else if low.contains("720p") || low.contains("hd") || low.contains("高清") {
        1
    } else {
        0
    }
}

fn rank_pan_items(items: &mut [Value], kw: &str, configured_set: &HashSet<String>) {
    let kw_low = kw.trim().to_lowercase();
    items.sort_by_key(|it| {
        let pk = it["panProvider"].as_str().unwrap_or("other");
        let name = it["name"].as_str().unwrap_or("");
        let name_low = name.to_lowercase();
        let has_cookie: u8 = if configured_set.contains(pk) { 0 } else { 1 };
        let exact_match: u8 = if !kw_low.is_empty() && name_low.contains(&kw_low) { 0 } else { 1 };
        let has_direct_link: u8 = if !it["panUrl"].as_str().unwrap_or("").is_empty() { 0 } else { 1 };
        let has_cover: u8 = if !is_bad_cover(it["pic"].as_str().unwrap_or("")) { 0 } else { 1 };
        let q = pan_quality_score(name);
        (has_cookie, exact_match, has_direct_link, std::cmp::Reverse(q), has_cover)
    });
}

async fn query_pansou(kw: &str) -> Vec<Value> {
    let q = kw.trim();
    if q.is_empty() {
        return vec![];
    }
    let cache_k = q.to_lowercase();
    {
        let mut c = PAN_CACHE.lock();
        if let Some((ts, list)) = c.get(&cache_k) {
            if ts.elapsed() < Duration::from_secs(600) {
                return list.clone();
            }
        }
        evict_pan_cache(&mut c, 96);
    }
    let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
    let url = format!("https://so.252035.xyz/api/search?kw={}", enc);
    let opts = http::Opts { timeout_secs: 4, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else {
        return vec![];
    };
    let mut out = Vec::new();
    if let Some(by_type) = v["data"]["merged_by_type"].as_object() {
        for (ptype, arr_val) in by_type {
            let (pk, pl) = map_pansou_type(ptype);
            let Some(arr) = arr_val.as_array() else { continue; };
            for it in arr.iter().take(25) {
                let share_url = it["url"].as_str().unwrap_or("").trim().to_string();
                if share_url.is_empty() { continue; }
                let note = it["note"].as_str().unwrap_or("").trim().trim_start_matches('🗄').trim().to_string();
                let pwd = it["password"].as_str().unwrap_or("").trim().to_string();
                let dt = it["datetime"].as_str().unwrap_or("").split('T').next().unwrap_or("").to_string();
                let title = if note.is_empty() { format!("{} 资源", pl) } else { note };
                if config::adult_text_hit(&title) { continue; }
                out.push(json!({
                    "vodId": share_url,
                    "name": title,
                    "pic": "",
                    "remarks": if pwd.is_empty() { dt.clone() } else { format!("提取码: {} {}", pwd, dt).trim().to_string() },
                    "siteKey": format!("pansou_{}", pk),
                    "siteName": "全网盘搜",
                    "panProvider": pk,
                    "panLabel": pl,
                    "panUrl": share_url,
                    "panPwd": pwd,
                    "isPanLink": true,
                }));
            }
        }
    }
    if !out.is_empty() {
        PAN_CACHE.lock().insert(cache_k, (Instant::now(), out.clone()));
    }
    out
}

static RE_PAN_URL: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r#"https?://(?:pan\.quark\.cn|www\.alipan\.com|www\.aliyundrive\.com|drive\.uc\.cn|pan\.baidu\.com|115\.com|pan\.xunlei\.com|cloud\.189\.cn|mypikpak\.com|yun\.139\.com)/[^\s"'<>|]+"#)
});

pub fn detect_pan_provider(text: &str) -> (&'static str, &'static str) {
    let t = text.to_lowercase();
    if t.contains("pan.quark.cn") || t.contains("夸克") || t.contains("quark") {
        ("quark", "夸克网盘")
    } else if t.contains("alipan") || t.contains("aliyundrive") || t.contains("阿里云") || t.contains("阿里") {
        ("aliyun", "阿里云盘")
    } else if t.contains("drive.uc.cn") || t.contains("uc网盘") || t.contains("uc盘") {
        ("uc", "UC网盘")
    } else if t.contains("pan.baidu.com") || t.contains("百度") {
        ("baidu", "百度网盘")
    } else if t.contains("115.com") || t.contains("115网盘") {
        ("pan115", "115网盘")
    } else if t.contains("pan.xunlei.com") || t.contains("迅雷") {
        ("thunder", "迅雷云盘")
    } else if t.contains("cloud.189.cn") || t.contains("天翼") {
        ("tianyi", "天翼云盘")
    } else if t.contains("mypikpak.com") || t.contains("pikpak") {
        ("pikpak", "PikPak")
    } else if t.contains("yun.139.com") || t.contains("移动") {
        ("pan139", "移动云盘")
    } else {
        ("other", "网盘资源")
    }
}

fn is_pan_site_name(name: &str, key: &str) -> bool {
    let s = format!("{} {}", name, key).to_lowercase();
    [
        "夸克", "阿里", "uc", "百度", "115", "迅雷", "天翼", "pikpak", "移动",
        "网盘", "云盘", "玩偶", "至臻", "蜡笔", "木偶", "欧哥", "二小", "虎斑",
        "聚盘", "盘搜", "cloud", "drive", "pan",
    ]
    .iter()
    .any(|w| s.contains(w))
}

fn pan_disk_cache_path(provider: &str) -> std::path::PathBuf {
    state::cache_root_dir().join(format!("pan_cache_v2_{}.json", provider))
}

fn read_pan_disk_cache(provider: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(pan_disk_cache_path(provider)).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    if v["items"].as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        Some(v)
    } else {
        None
    }
}

fn write_pan_disk_cache(provider: &str, val: &Value) {
    if val["items"].as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        let _ = std::fs::write(pan_disk_cache_path(provider), val.to_string());
    }
}

fn clean_title_for_cover(raw: &str) -> String {
    let cleaned = RE_CLEAN_TITLE.replace_all(raw, " ");
    let first = cleaned
        .split(|c| c == '/' || c == '|' || c == '+' || c == '｜')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    first.trim().chars().take(24).collect()
}

fn ensure_cover_disk_loaded() {
    let mut loaded = COVER_DISK_LOADED.lock();
    if *loaded {
        return;
    }
    *loaded = true;
    let p = state::cache_root_dir().join("cover_match_cache.json");
    if let Ok(raw) = std::fs::read_to_string(p) {
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
            let mut c = COVER_CACHE.lock();
            for (k, v) in map {
                if !v.is_empty() {
                    c.insert(k, v);
                }
            }
        }
    }
}

fn persist_cover_disk_cache() {
    let p = state::cache_root_dir().join("cover_match_cache.json");
    let snap: HashMap<String, String> = {
        let c = COVER_CACHE.lock();
        c.iter().take(600).map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let _ = std::fs::write(p, json!(snap).to_string());
}

pub fn is_bad_cover(pic: &str) -> bool {
    let p = pic.trim().to_lowercase();
    p.is_empty()
        || (!p.starts_with("http://") && !p.starts_with("https://") && !p.starts_with("cover://"))
        || p.contains("movie_default")
        || p.contains("/f/frodo/")
        || p.contains("nopic")
        || p.contains("no_pic")
        || p.contains("placeholder")
}

pub async fn match_cover_for_title(raw_title: &str) -> String {
    let clean = clean_title_for_cover(raw_title);
    if clean.chars().count() < 2 {
        return String::new();
    }
    ensure_cover_disk_loaded();
    if let Some(hit) = COVER_CACHE.lock().get(&clean).cloned() {
        return hit;
    }
    let enc: String = url::form_urlencoded::byte_serialize(clean.as_bytes()).collect();
    let s_url = format!("https://m.douban.com/rexxar/api/v2/search?q={}&type=movie", enc);
    let opts = http::Opts {
        headers: vec![
            ("Referer".into(), "https://m.douban.com/".into()),
            ("User-Agent".into(), "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15".into()),
        ],
        timeout_secs: 3,
        ..Default::default()
    };
    let mut cover = String::new();
    if let Ok(v) = http::fetch_json(&s_url, &opts).await {
        let items = v["subjects"]["items"].as_array().or_else(|| v["contents"]["items"].as_array());
        if let Some(arr) = items {
            if let Some(first) = arr.first() {
                let raw = first["target"]["cover_url"]
                    .as_str()
                    .or_else(|| first["target"]["pic"]["normal"].as_str())
                    .unwrap_or("")
                    .trim();
                if !raw.is_empty() {
                    cover = douban::poster(raw);
                }
            }
        }
    }
    if !cover.is_empty() {
        evict_cover_cache(800);
        COVER_CACHE.lock().insert(clean, cover.clone());
    }
    cover
}

/// LRU 淘汰：阈值后删除最旧的条目，避免清空整表（封面秒开回退抖动）
fn evict_cover_cache(max: usize) {
    let mut c = COVER_CACHE.lock();
    if c.len() >= max {
        let keys_to_drop = c.len() - max / 2;
        let drop: Vec<String> = c.keys().take(keys_to_drop).cloned().collect();
        for k in drop {
            c.remove(&k);
        }
    }
}

pub async fn enrich_covers(items: &mut [Value]) {
    ensure_cover_disk_loaded();
    let mut need_titles: Vec<String> = Vec::new();
    let mut seen_t = HashSet::new();
    for it in items.iter() {
        let pic = it["pic"].as_str().unwrap_or("");
        if is_bad_cover(pic) {
            let clean = clean_title_for_cover(it["name"].as_str().unwrap_or(""));
            if clean.chars().count() >= 2 && COVER_CACHE.lock().get(&clean).is_none() && seen_t.insert(clean.clone()) {
                need_titles.push(clean);
                if need_titles.len() >= 36 {
                    break;
                }
            }
        }
    }
    if !need_titles.is_empty() {
        let futs = need_titles.into_iter().map(|t| async move {
            let _ = match_cover_for_title(&t).await;
        });
        join_all(futs).await;
        persist_cover_disk_cache();
    }
    let cache_snap = COVER_CACHE.lock().clone();
    for it in items.iter_mut() {
        let pic = it["pic"].as_str().unwrap_or("");
        if is_bad_cover(pic) {
            let clean = clean_title_for_cover(it["name"].as_str().unwrap_or(""));
            if let Some(hit) = cache_snap.get(&clean) {
                it["pic"] = json!(hit);
            }
        }
    }
}

/// 首屏快路径：只做内存/磁盘命中改写，不打任何网络。
/// 缺失的封面保持原样（前端 placeholder_svg 会兜底），由后台任务补齐。
pub fn enrich_covers_fast(items: &mut [Value]) {
    ensure_cover_disk_loaded();
    let cache_snap = COVER_CACHE.lock().clone();
    for it in items.iter_mut() {
        let pic = it["pic"].as_str().unwrap_or("");
        if is_bad_cover(pic) {
            let clean = clean_title_for_cover(it["name"].as_str().unwrap_or(""));
            if let Some(hit) = cache_snap.get(&clean) {
                it["pic"] = json!(hit);
            }
        }
    }
}

/// 后台补齐缺失封面（供 IPC 命中缓存后 spawn，不阻塞首屏）
pub async fn enrich_covers_bg(items: Vec<Value>) {
    let mut items = items;
    enrich_covers(&mut items).await;
}

pub async fn ipc_match_cover(args: &Value) -> Value {
    let title = args["title"].as_str().unwrap_or("").trim();
    if title.is_empty() {
        return json!({ "ok": false, "pic": "" });
    }
    let pic = match_cover_for_title(title).await;
    if !pic.is_empty() {
        persist_cover_disk_cache();
    }
    json!({ "ok": !pic.is_empty(), "pic": pic })
}

static RE_SHARE_PWD: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"(?:提取码|密码|访问码|pwd|code)\s*[:：=]?\s*([A-Za-z0-9]{4})\b")
});

fn extract_pwd_from_context(ctx: &str) -> String {
    RE_SHARE_PWD
        .captures(ctx)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

async fn query_wogg_pan(kw_opt: Option<&str>, provider_filter: &str) -> Vec<Value> {
    let opts = http::Opts {
        headers: vec![("User-Agent".into(), "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36".into())],
        timeout_secs: 3,
        ..Default::default()
    };
    let bases = ["https://www.wogg.net", "https://wogg.xxooo.cf"];
    let mut chosen_base = bases[0];
    let mut pages_html: Vec<String> = Vec::new();
    for base in bases {
        let page_urls: Vec<String> = match kw_opt {
            Some(kw) if !kw.trim().is_empty() => {
                let enc: String = url::form_urlencoded::byte_serialize(kw.trim().as_bytes()).collect();
                vec![format!("{}/vodsearch/-------------.html?wd={}", base, enc)]
            }
            _ => vec![
                format!("{}/vodtype/1.html", base),
                format!("{}/vodtype/2.html", base),
                format!("{}/vodtype/1-2.html", base),
                format!("{}/vodtype/2-2.html", base),
            ],
        };
        let fetched: Vec<String> = join_all(page_urls.iter().map(|u| http::fetch_text(u, &opts)))
            .await
            .into_iter()
            .filter_map(|r| r.ok())
            .filter(|h| !h.is_empty())
            .collect();
        if !fetched.is_empty() {
            chosen_base = base;
            pages_html = fetched;
            break;
        }
    }
    let mut cards: Vec<(String, String, String)> = Vec::new();
    let mut seen_href = HashSet::new();
    for html in pages_html {
        let compact = html.replace('\n', " ").replace('\r', " ");
        for cap in RE_WOGG_CARD.captures_iter(&compact) {
            let href = cap[1].to_string();
            let title = cap[2].trim().to_string();
            let pic = cap[3].replace("&amp;", "&").trim().to_string();
            if !title.is_empty() && !config::adult_text_hit(&title) && seen_href.insert(href.clone()) {
                cards.push((href, title, pic));
                if cards.len() >= 36 { break; }
            }
        }
        if cards.len() < 36 {
            for cap in RE_WOGG_CARD_ALT.captures_iter(&compact) {
                let pic = cap[1].replace("&amp;", "&").trim().to_string();
                let title = cap[2].trim().to_string();
                let href = cap[3].to_string();
                if !title.is_empty() && !config::adult_text_hit(&title) && seen_href.insert(href.clone()) {
                    cards.push((href, title, pic));
                    if cards.len() >= 36 { break; }
                }
            }
        }
    }
    let detail_futs = cards.into_iter().map(|(href, title, pic)| {
        let opts_c = opts.clone();
        let base_c = chosen_base;
        async move {
            let detail_url = format!("{}{}", base_c, href);
            let Ok(html) = http::fetch_text(&detail_url, &opts_c).await else { return vec![]; };
            let mut out = Vec::new();
            let mut seen_u = HashSet::new();
            for m in RE_PAN_URL.find_iter(&html) {
                let u = m.as_str().trim_end_matches(|c: char| matches!(c, '\\' | '"' | '\'' | '<' | '>')).to_string();
                if !seen_u.insert(u.clone()) { continue; }
                let mut ctx_end = (m.end() + 120).min(html.len());
                while ctx_end < html.len() && !html.is_char_boundary(ctx_end) {
                    ctx_end += 1;
                }
                let pwd = extract_pwd_from_context(&html[m.end()..ctx_end]);
                let (pk, pl) = detect_pan_provider(&u);
                out.push(json!({
                    "vodId": u,
                    "name": title,
                    "pic": pic,
                    "remarks": if pwd.is_empty() { format!("玩偶直链 · {}", pl) } else { format!("玩偶直链 · {} · 码:{}", pl, pwd) },
                    "siteKey": format!("wogg_{}", pk),
                    "siteName": "玩偶网盘",
                    "panProvider": pk,
                    "panLabel": pl,
                    "panUrl": u,
                    "panPwd": pwd,
                    "isPanLink": true,
                }));
            }
            out
        }
    });
    let mut items = Vec::new();
    for batch in join_all(detail_futs).await {
        for it in batch {
            let pk = it["panProvider"].as_str().unwrap_or("other");
            if provider_filter != "all" && pk != provider_filter {
                continue;
            }
            items.push(it);
        }
    }
    items
}

/// 列出当前已启用 TVBox 源中识别到的网盘站点清单 + 最新网盘聚合条目（支持磁盘秒开缓存 + 后台刷新）
pub async fn ipc_list(args: &Value) -> Value {
    let provider = args["provider"].as_str().unwrap_or("all").trim().to_lowercase();
    let force = args["force"].as_bool().unwrap_or(false);
    if !force {
        if let Some(mut cached) = read_pan_disk_cache(&provider) {
            // 立即应用已落盘的豆瓣封面缓存，不阻塞首屏
            if let Some(arr) = cached["items"].as_array_mut() {
                enrich_covers_fast(arr);
            }
            let p_clone = provider.clone();
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(async move {
                    let fresh = ipc_list_live(&p_clone).await;
                    write_pan_disk_cache(&p_clone, &fresh);
                });
            }
            // 命中磁盘缓存秒开：缺失封面后台补齐，不阻塞首屏
            if let Some(items) = cached["items"].as_array().cloned() {
                if let Ok(h) = tokio::runtime::Handle::try_current() {
                    h.spawn(async move { enrich_covers_bg(items).await; });
                }
            }
            return cached;
        }
    }
    let fresh = ipc_list_live(&provider).await;
    write_pan_disk_cache(&provider, &fresh);
    fresh
}

async fn ipc_list_live(provider_in: &str) -> Value {
    let _ = config::ensure_config_loaded();
    let provider = provider_in.trim().to_lowercase();
    let raw_sites = config::raw_sites_snapshot();
    let mut pan_sites: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for s in &raw_sites {
        let name = s["name"].as_str().unwrap_or("");
        let key = s["key"].as_str().unwrap_or("");
        let api = s["api"].as_str().unwrap_or("");
        if !is_pan_site_name(name, key) {
            continue;
        }
        if !seen.insert(format!("{}|{}", key, api)) {
            continue;
        }
        let (p_key, p_label) = detect_pan_provider(&format!("{} {} {}", name, key, api));
        if provider != "all" && p_key != provider && p_key != "other" {
            continue;
        }
        pan_sites.push(json!({
            "key": key,
            "name": name,
            "api": api,
            "provider": p_key,
            "providerLabel": p_label,
            "playableInApp": api.starts_with("http") && s["type"].as_i64().unwrap_or(1) <= 1,
        }));
    }

    // 2. 并发拉取：玩偶直链(含UC/夸克/百度/阿里+真实海报) + PanSou(1次快探2s超时) + 健康网盘CMS(3s超时)
    let cms_sites = config::current_sites();
    let mut target_sites: Vec<config::Site> = cms_sites
        .iter()
        .filter(|s| is_pan_site_name(&s.name, &s.key) && !config::is_site_in_cooldown(&s.key))
        .cloned()
        .collect();
    target_sites.sort_by_key(|s| config::site_latency_score(&s.key));
    target_sites.truncate(14);

    let cms_fut = join_all(target_sites.into_iter().map(|site| async move {
        let t0 = Instant::now();
        let res = cms::list(&site, "", 1, 3).await;
        config::record_site_health(&site.key, res.is_ok(), t0.elapsed().as_millis() as u64);
        match res {
            Ok(res) => res
                .list
                .into_iter()
                .take(20)
                .map(|mut v| {
                    let play_hint = format!(
                        "{} {} {} {}",
                        site.name,
                        v["remarks"].as_str().unwrap_or(""),
                        v["playFrom"].as_str().unwrap_or(""),
                        v["playUrl"].as_str().unwrap_or("")
                    );
                    let (pk, pl) = detect_pan_provider(&play_hint);
                    let pan_url = RE_PAN_URL
                        .find(v["playUrl"].as_str().unwrap_or(""))
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_default();
                    v["siteKey"] = json!(site.key);
                    v["siteName"] = json!(site.name);
                    v["panProvider"] = json!(pk);
                    v["panLabel"] = json!(pl);
                    v["panUrl"] = json!(pan_url);
                    v
                })
                .collect::<Vec<_>>(),
            Err(_) => vec![],
        }
    }));

    let seed_kw = if provider == "uc" { "电影" } else { "4K" };
    let (wogg_items, ps_items, cms_batches) = tokio::join!(
        query_wogg_pan(None, &provider),
        query_pansou(seed_kw),
        cms_fut
    );

    let mut items: Vec<Value> = Vec::new();
    let mut seen_urls = HashSet::new();
    for v in wogg_items {
        let u = v["panUrl"].as_str().unwrap_or("").to_string();
        if !u.is_empty() && seen_urls.insert(u) {
            items.push(v);
        }
    }
    for v in ps_items {
        let pk = v["panProvider"].as_str().unwrap_or("other");
        if provider != "all" && pk != provider {
            continue;
        }
        let u = v["panUrl"].as_str().unwrap_or("").to_string();
        if !u.is_empty() && seen_urls.insert(u) {
            items.push(v);
        }
    }
    for batch in cms_batches {
        for v in batch {
            if config::is_adult_video(&v) { continue; }
            let pk = v["panProvider"].as_str().unwrap_or("other");
            if provider != "all" && pk != provider {
                continue;
            }
            let title = v["name"].as_str().unwrap_or("").trim().to_string();
            if title.is_empty() || !seen_urls.insert(format!("cms:{}#{}", title, v["siteKey"].as_str().unwrap_or(""))) {
                continue;
            }
            items.push(v);
        }
    }
    enrich_covers(&mut items).await;

    let cookies = state::pan_cookies();
    let configured_cookies: Vec<String> = cookies
        .iter()
        .filter(|(_, val)| !val.as_str().unwrap_or("").trim().is_empty())
        .map(|(k, _)| k.clone())
        .collect();
    let configured_set: HashSet<String> = configured_cookies.iter().cloned().collect();
    rank_pan_items(&mut items, "", &configured_set);

    json!({
        "ok": true,
        "sites": pan_sites,
        "items": items,
        "configuredCookies": configured_cookies,
    })
}

/// 网盘聚合并发搜索（PanSou 全网盘接口 + 玩偶直连 + TVBox 网盘站点，带内存+磁盘秒开缓存）
pub async fn ipc_search(args: &Value) -> Value {
    let kw = args["keyword"].as_str().unwrap_or("").trim();
    if kw.is_empty() {
        return ipc_list(args).await;
    }
    let provider = args["provider"].as_str().unwrap_or("all").trim().to_lowercase();
    let force = args["force"].as_bool().unwrap_or(false);
    let cache_k = format!("search|{}|{}", provider, kw.to_lowercase());
    if !force {
        if let Some((ts, mut cached_items)) = PAN_CACHE.lock().get(&cache_k).cloned() {
            if ts.elapsed() < Duration::from_secs(600) && !cached_items.is_empty() {
                enrich_covers_fast(&mut cached_items);
                return json!({ "ok": true, "items": cached_items, "cached": true });
            }
        }
        // 兼容按 all 缓存的切片过滤，详情页预聚合后切指定网盘可直接毫秒命中
        let all_k = format!("search|all|{}", kw.to_lowercase());
        if provider != "all" {
            if let Some((ts, cached_all)) = PAN_CACHE.lock().get(&all_k).cloned() {
                if ts.elapsed() < Duration::from_secs(600) && !cached_all.is_empty() {
                    let mut filtered: Vec<Value> = cached_all
                        .into_iter()
                        .filter(|v| v["panProvider"].as_str().unwrap_or("other") == provider)
                        .collect();
                    if !filtered.is_empty() {
                        enrich_covers_fast(&mut filtered);
                        return json!({ "ok": true, "items": filtered, "cached": true });
                    }
                }
            }
        }
    }
    let _ = config::ensure_config_loaded();
    let cms_sites = config::current_sites();
    let mut pan_cms: Vec<config::Site> = cms_sites
        .iter()
        .filter(|s| is_pan_site_name(&s.name, &s.key) && !config::is_site_in_cooldown(&s.key))
        .cloned()
        .collect();
    pan_cms.sort_by_key(|s| config::site_latency_score(&s.key));
    pan_cms.truncate(6);

    let cms_fut = join_all(pan_cms.into_iter().map(|site| async move {
        let t0 = Instant::now();
        let res = cms::search(&site, kw, 1, 3).await;
        config::record_site_health(&site.key, res.is_ok(), t0.elapsed().as_millis() as u64);
        match res {
            Ok(list) => list
                .into_iter()
                .map(|mut v| {
                    let hint = format!(
                        "{} {} {}",
                        site.name,
                        v["remarks"].as_str().unwrap_or(""),
                        v["playUrl"].as_str().unwrap_or("")
                    );
                    let (pk, pl) = detect_pan_provider(&hint);
                    let pan_url = RE_PAN_URL
                        .find(v["playUrl"].as_str().unwrap_or(""))
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_default();
                    v["siteKey"] = json!(site.key);
                    v["siteName"] = json!(site.name);
                    v["panProvider"] = json!(pk);
                    v["panLabel"] = json!(pl);
                    v["panUrl"] = json!(pan_url);
                    v
                })
                .collect::<Vec<_>>(),
            Err(_) => vec![],
        }
    }));
    let (wogg_res, ps_res, cms_res) = tokio::join!(
        tokio::time::timeout(Duration::from_millis(4500), query_wogg_pan(Some(kw), &provider)),
        tokio::time::timeout(Duration::from_millis(4500), query_pansou(kw)),
        tokio::time::timeout(Duration::from_millis(4500), cms_fut)
    );
    let wogg_list = wogg_res.unwrap_or_default();
    let ps_list = ps_res.unwrap_or_default();
    let cms_batches = cms_res.unwrap_or_default();

    let mut items: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for v in wogg_list {
        let u = v["panUrl"].as_str().unwrap_or("").to_string();
        if !u.is_empty() && seen.insert(u) {
            items.push(v);
        }
    }
    for v in ps_list {
        let pk = v["panProvider"].as_str().unwrap_or("other");
        if provider != "all" && pk != provider {
            continue;
        }
        let u = v["panUrl"].as_str().unwrap_or("").to_string();
        if !u.is_empty() && seen.insert(u) {
            items.push(v);
        }
    }
    for batch in cms_batches {
        for v in batch {
            if config::is_adult_video(&v) { continue; }
            let pk = v["panProvider"].as_str().unwrap_or("other");
            if provider != "all" && pk != provider {
                continue;
            }
            let dedup = format!("{}|{}", v["siteKey"].as_str().unwrap_or(""), v["vodId"].as_str().unwrap_or(""));
            if seen.insert(dedup) {
                items.push(v);
            }
        }
    }
    // 同步只应用已有封面缓存（毫秒级返回），豆瓣封面匹配放后台继续补
    enrich_covers_fast(&mut items);
    let cookies = state::pan_cookies();
    let configured_cookies: Vec<String> = cookies
        .iter()
        .filter(|(_, val)| !val.as_str().unwrap_or("").trim().is_empty())
        .map(|(k, _)| k.clone())
        .collect();
    let configured_set: HashSet<String> = configured_cookies.iter().cloned().collect();
    rank_pan_items(&mut items, kw, &configured_set);

    let bg_items = items.clone();
    tokio::spawn(async move {
        enrich_covers_bg(bg_items).await;
    });
    // 仅缓存非空结果，避免瞬时网络抖动搜空污染缓存 10 分钟
    if !items.is_empty() {
        let cache_k = format!("search|{}|{}", provider, kw.to_lowercase());
        let mut c = PAN_CACHE.lock();
        evict_pan_cache(&mut c, 96);
        c.insert(cache_k, (Instant::now(), items.clone()));
    }
    json!({ "ok": true, "items": items, "configuredCookies": configured_cookies })
}

static RE_HTML_TITLE: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"(?is)<title[^>]*>(.*?)</title>")
});

/// 携带用户配置的对应网盘 Cookie 探测/访问网盘分享地址（含失效检测）
pub async fn ipc_probe_with_cookie(args: &Value) -> Value {
    let url = args["url"].as_str().unwrap_or("").trim();
    if url.is_empty() {
        return json!({ "ok": false, "error": "缺少网盘链接" });
    }
    let (pk, pl) = detect_pan_provider(url);
    let cookie = state::pan_cookie(pk);
    let mut headers = Vec::new();
    if !cookie.is_empty() {
        headers.push(("Cookie".to_string(), cookie.clone()));
    }
    match http::fetch_text(url, &http::Opts { headers, timeout_secs: 8, ..Default::default() }).await {
        Ok(body) => {
            let page_title = RE_HTML_TITLE
                .captures(&body)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default();
            let low = body.to_lowercase();
            let dead_hints = [
                "分享已取消", "分享不存在", "分享已过期", "链接不存在", "链接已失效",
                "文件已删除", "来晚了", "页面不存在", "此链接分享内容可能因为涉及侵权",
                "share not found", "file does not exist",
            ];
            let dead = dead_hints.iter().any(|h| low.contains(h));
            json!({
                "ok": true,
                "alive": !dead,
                "pageTitle": page_title,
                "provider": pk,
                "providerLabel": pl,
                "usedCookie": !cookie.is_empty(),
                "bodyLen": body.len(),
            })
        }
        Err(e) => json!({
            "ok": false,
            "alive": false,
            "provider": pk,
            "providerLabel": pl,
            "usedCookie": !cookie.is_empty(),
            "error": e,
        }),
    }
}

pub fn provider_login_info(provider: &str) -> Option<(&'static str, &'static str, &'static str, &'static [&'static str])> {
    match provider {
        "quark" => Some(("夸克网盘", "https://pan.quark.cn/", "支持 夸克App扫码 / 手机号短信验证码 / 淘宝微信登录", &["__puus"])),
        "aliyun" => Some(("阿里云盘", "https://www.alipan.com/sign/in", "支持 阿里云盘App扫码 / 手机号短信验证码 / 支付宝微信登录", &["token", "refresh_token", "auth_token"])),
        "uc" => Some(("UC 网盘", "https://drive.uc.cn/", "支持 UC App扫码 / 手机号短信验证码登录", &["__puus", "kps"])),
        "baidu" => Some(("百度网盘", "https://pan.baidu.com/", "支持 百度App扫码 / 短信验证码 / 微信 / QQ 登录", &["BDUSS"])),
        "pan115" => Some(("115 网盘", "https://115.com/?mode=login", "支持 115 App扫码 / 手机号短信验证码登录", &["UID", "CID", "SEID"])),
        "thunder" => Some(("迅雷云盘", "https://pan.xunlei.com/", "支持 迅雷App扫码 / 短信验证码 / 微信 / QQ 登录", &["sessionid", "userid"])),
        "tianyi" => Some(("天翼云盘", "https://cloud.189.cn/", "支持 天翼App扫码 / 手机号短信验证码 / 微信 / QQ 登录", &["COOKIE_LOGIN_USER", "SSON"])),
        "pikpak" => Some(("PikPak", "https://mypikpak.com/drive/login", "支持 邮箱 / 手机号 / Google / Telegram 登录", &["pp_access_token", "access_token"])),
        "pan139" => Some(("移动云盘", "https://yun.139.com/", "支持 移动云盘扫码 / 手机号短信验证码登录", &["authorization", "ORCHES-C-TOKEN"])),
        _ => None,
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn extract_merged_window_cookies(win: &tauri::WebviewWindow, urls: &[&str]) -> String {
    let mut map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for u in urls {
        let Ok(parsed) = url::Url::parse(u) else { continue; };
        let Ok(cookies) = win.cookies_for_url(parsed) else { continue; };
        for c in &cookies {
            let n = c.name().trim();
            let v = c.value().trim();
            if !n.is_empty() && !v.is_empty() {
                map.insert(n.to_string(), v.to_string());
            }
        }
    }
    map.into_iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; ")
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn extract_window_cookies(win: &tauri::WebviewWindow, url_str: &str) -> (String, bool) {
    let joined = extract_merged_window_cookies(win, &[url_str]);
    let has = !joined.is_empty();
    (joined, has)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn has_auth_cookie(provider: &str, cookie_str: &str) -> bool {
    let Some((_, _, _, keys)) = provider_login_info(provider) else { return false; };
    if provider == "aliyun" && extract_alipan_refresh_token(cookie_str).is_some() {
        return true;
    }
    if provider == "pan115" {
        return keys.iter().all(|k| cookie_str.contains(&format!("{}=", k)));
    }
    keys.iter().any(|k| cookie_str.contains(&format!("{}=", k)))
}

fn save_captured_cookie(app: &AppHandle, provider: &str, cookie: &str, auto: bool) {
    let mut cookies = state::pan_cookies();
    cookies.insert(provider.to_string(), json!(cookie));
    state::save_now(&json!({ "preferences": { "panCookies": cookies } }));
    let _ = app.emit("pan:cookie-captured", json!({
        "provider": provider,
        "cookie": cookie,
        "auto": auto,
    }));
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub async fn ipc_open_login(app: &AppHandle, args: &Value) -> Value {
    let provider = args["provider"].as_str().unwrap_or("").trim().to_lowercase();
    let Some((label_cn, login_url, hint, _)) = provider_login_info(&provider) else {
        return json!({ "ok": false, "error": "不支持的网盘类型" });
    };
    let win_label = format!("pan-login-{}", provider);
    if let Some(existing) = app.get_webview_window(&win_label) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return json!({ "ok": true, "provider": provider, "url": login_url, "hint": hint, "reused": true });
    }
    let Ok(parsed) = url::Url::parse(login_url) else {
        return json!({ "ok": false, "error": "无效的登录地址" });
    };
    let builder = tauri::WebviewWindowBuilder::new(
        app,
        &win_label,
        tauri::WebviewUrl::External(parsed),
    )
    .title(format!("{} 登录（完成后将自动获取 Cookie）", label_cn))
    .inner_size(980.0, 720.0)
    .center();
    match builder.build() {
        Ok(win) => {
            let (initial_cookie, _) = extract_window_cookies(&win, login_url);
            let app_c = app.clone();
            let prov_c = provider.clone();
            let lbl_c = win_label.clone();
            let url_c = login_url.to_string();
            tauri::async_runtime::spawn(async move {
                // 先等待页面初始脚本加载完成，再记录初始匿名 Cookie，避免未登录就误触发
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let base_cookie = app_c
                    .get_webview_window(&lbl_c)
                    .map(|w| extract_window_cookies(&w, &url_c).0)
                    .unwrap_or(initial_cookie);
                for _ in 0..150 {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    let Some(w) = app_c.get_webview_window(&lbl_c) else { break; };
                    // 阿里云盘登录态存放在 localStorage.token 中，主动桥接到同域 Cookie 供采集
                    if prov_c == "aliyun" {
                        let _ = w.eval(
                            "try{var t=JSON.parse(localStorage.getItem('token')||'{}');if(t&&t.refresh_token){document.cookie='refresh_token='+encodeURIComponent(t.refresh_token)+'; path=/; SameSite=Lax';}}catch(e){}"
                        );
                    }
                    let cur_url = w.url().map(|u| u.to_string()).unwrap_or_else(|_| url_c.clone());
                    let cookie_str = extract_merged_window_cookies(&w, &[&url_c, &cur_url]);
                    // 必须真正发生了登录变化（新增了鉴权 Cookie），才自动填入并关闭窗口
                    if !cookie_str.is_empty() && cookie_str != base_cookie && has_auth_cookie(&prov_c, &cookie_str) {
                        save_captured_cookie(&app_c, &prov_c, &cookie_str, true);
                        let _ = w.close();
                        break;
                    }
                }
            });
            json!({ "ok": true, "provider": provider, "url": login_url, "hint": hint })
        }
        Err(e) => json!({ "ok": false, "error": format!("打开登录窗口失败: {}", e) }),
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub async fn ipc_open_login(_app: &AppHandle, args: &Value) -> Value {
    let provider = args["provider"].as_str().unwrap_or("").trim().to_lowercase();
    let Some((_, login_url, hint, _)) = provider_login_info(&provider) else {
        return json!({ "ok": false, "error": "不支持的网盘类型" });
    };
    let _ = tauri_plugin_opener::open_url(login_url, None::<&str>);
    json!({ "ok": true, "provider": provider, "url": login_url, "hint": hint })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub async fn ipc_capture_cookies(app: &AppHandle, args: &Value) -> Value {
    let provider = args["provider"].as_str().unwrap_or("").trim().to_lowercase();
    let Some((label_cn, login_url, _, _)) = provider_login_info(&provider) else {
        return json!({ "ok": false, "error": "不支持的网盘类型" });
    };
    let win_label = format!("pan-login-{}", provider);
    let Some(w) = app.get_webview_window(&win_label) else {
        return json!({ "ok": false, "error": format!("请先点击打开「{}」登录窗口", label_cn) });
    };
    if provider == "aliyun" {
        let _ = w.eval(
            "try{var t=JSON.parse(localStorage.getItem('token')||'{}');if(t&&t.refresh_token){document.cookie='refresh_token='+encodeURIComponent(t.refresh_token)+'; path=/; SameSite=Lax';}}catch(e){}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    let cur_url = w.url().map(|u| u.to_string()).unwrap_or_else(|_| login_url.to_string());
    let cookie_str = extract_merged_window_cookies(&w, &[login_url, &cur_url]);
    if cookie_str.is_empty() {
        return json!({ "ok": false, "error": "暂未读取到登录 Cookie，请确认已在弹窗中完成登录" });
    }
    save_captured_cookie(app, &provider, &cookie_str, false);
    let _ = w.close();
    json!({ "ok": true, "provider": provider, "cookie": cookie_str })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub async fn ipc_capture_cookies(_app: &AppHandle, _args: &Value) -> Value {
    json!({ "ok": false, "error": "移动端请手动粘贴 Cookie" })
}

// ------------------------------------------------------------ 夸克 / UC 原生分享目录解析与应用内云播

static RE_QUARK_UC_SHARE: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"(?i)https?://(pan\.quark\.cn|drive\.uc\.cn)/s/([A-Za-z0-9_-]+)")
});

fn extract_share_pwd_id(share_url: &str) -> Option<(bool, String)> {
    let cap = RE_QUARK_UC_SHARE.captures(share_url.trim())?;
    let host = cap.get(1)?.as_str().to_lowercase();
    let pwd_id = cap.get(2)?.as_str().to_string();
    Some((host.contains("drive.uc.cn"), pwd_id))
}

fn quark_uc_api_profile(is_uc: bool) -> (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str) {
    if is_uc {
        (
            "uc",
            "UC网盘",
            "https://pc-api.uc.cn",
            "https://drive.uc.cn/",
            "UCBrowser",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) uc-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch",
        )
    } else {
        (
            "quark",
            "夸克网盘",
            "https://drive-pc.quark.cn",
            "https://pan.quark.cn/",
            "ucpro",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.20 Chrome/100.0.4896.160 Electron/18.3.5.4-b478491100 Safari/537.36 Channel/pckk_other_ch",
        )
    }
}

fn is_pan_video_name(name: &str) -> bool {
    let low = name.to_lowercase();
    [".mp4", ".mkv", ".avi", ".mov", ".m4v", ".ts", ".webm", ".flv", ".wmv"]
        .iter()
        .any(|ext| low.ends_with(ext))
}

fn format_pan_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let b = bytes as f64;
    if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    }
}

fn pan_quality_label(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.contains("2160p") || low.contains("4k") || low.contains("uhd") {
        "4K"
    } else if low.contains("1080p") {
        "1080P"
    } else if low.contains("720p") {
        "720P"
    } else if low.contains("remux") || low.contains("蓝光") || low.contains("bluray") {
        "蓝光"
    } else {
        ""
    }
}

async fn pan_json_post(url: &str, body: &Value, cookie: &str, referer: &str, ua: &str) -> Result<Value, String> {
    let parsed = url::Url::parse(url).map_err(|_| "无效的 URL".to_string())?;
    if proxy::blocked(&parsed).await {
        return Err("目标地址被安全策略拦截".into());
    }
    let mut rb = http::CLIENT
        .post(parsed.as_str())
        .timeout(Duration::from_secs(10))
        .header("Referer", referer)
        .header("User-Agent", ua)
        .header("Accept", "application/json, text/plain, */*")
        .header("Content-Type", "application/json");
    if !cookie.is_empty() {
        rb = rb.header("Cookie", cookie);
    }
    let resp = rb.json(body).send().await.map_err(|e| e.to_string())?;
    resp.json::<Value>().await.map_err(|e| e.to_string())
}

async fn pan_json_get(url: &str, cookie: &str, referer: &str, ua: &str) -> Result<Value, String> {
    let parsed = url::Url::parse(url).map_err(|_| "无效的 URL".to_string())?;
    if proxy::blocked(&parsed).await {
        return Err("目标地址被安全策略拦截".into());
    }
    let mut rb = http::CLIENT
        .get(parsed.as_str())
        .timeout(Duration::from_secs(10))
        .header("Referer", referer)
        .header("User-Agent", ua)
        .header("Accept", "application/json, text/plain, */*");
    if !cookie.is_empty() {
        rb = rb.header("Cookie", cookie);
    }
    let resp = rb.send().await.map_err(|e| e.to_string())?;
    resp.json::<Value>().await.map_err(|e| e.to_string())
}

/// 提取阿里云盘 refresh_token（兼容 Cookie 串 `refresh_token=...`、localStorage JSON 或裸 token）
pub(crate) fn extract_alipan_refresh_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if let Some(rt) = v["refresh_token"].as_str().map(|s| s.trim()).filter(|s| s.len() >= 16) {
                return Some(rt.to_string());
            }
        }
    }
    for part in trimmed.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case("refresh_token") {
                let val = v.trim();
                if val.len() >= 16 {
                    return Some(val.to_string());
                }
            }
        }
    }
    if !trimmed.contains('=') && !trimmed.contains(' ') && trimmed.len() >= 24 {
        return Some(trimmed.to_string());
    }
    None
}

async fn fetch_quark_uc_dir(
    api: &str,
    pr: &str,
    pwd_id: &str,
    stoken: &str,
    pdir_fid: &str,
    cookie: &str,
    referer: &str,
    ua: &str,
) -> Result<Vec<Value>, String> {
    let enc_stoken: String = url::form_urlencoded::byte_serialize(stoken.as_bytes()).collect();
    let mut all = Vec::new();
    const PAGE_SIZE: usize = 100;
    for page in 1..=5 {
        let url = format!(
            "{}/1/clouddrive/share/sharepage/detail?pr={}&fr=pc&pwd_id={}&stoken={}&pdir_fid={}&force=0&_page={}&_size={}&_fetch_banner=0&_fetch_share=1&_fetch_total=1&_sort=file_type:asc,file_name:asc",
            api, pr, pwd_id, enc_stoken, pdir_fid, page, PAGE_SIZE
        );
        let v = pan_json_get(&url, cookie, referer, ua).await?;
        let list = v["data"]["list"].as_array().cloned().unwrap_or_default();
        let count = list.len();
        all.extend(list);
        if count < PAGE_SIZE {
            break;
        }
    }
    Ok(all)
}

fn extract_provider_share_id(provider: &str, url: &str) -> Option<String> {
    static RE_ALIPAN: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)(?:alipan|aliyundrive)\.com/s/([A-Za-z0-9_-]+)"));
    static RE_TIANYI: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)cloud\.189\.cn/(?:t/|web/share\?code=)([A-Za-z0-9_-]+)"));
    static RE_115: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)(?:115|115cdn)\.com/s/([A-Za-z0-9_-]+)"));
    static RE_BAIDU: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)pan\.baidu\.com/s/([A-Za-z0-9_-]+)"));
    static RE_THUNDER: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)pan\.xunlei\.com/s/([A-Za-z0-9_-]+)"));
    static RE_PIKPAK: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)mypikpak\.com/s/([A-Za-z0-9_-]+)"));
    static RE_139: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)yun\.139\.com/.*?(?:/i/|linkID=)([A-Za-z0-9_-]+)"));
    let re = match provider {
        "aliyun" => &*RE_ALIPAN,
        "tianyi" => &*RE_TIANYI,
        "pan115" => &*RE_115,
        "baidu" => &*RE_BAIDU,
        "thunder" => &*RE_THUNDER,
        "pikpak" => &*RE_PIKPAK,
        "pan139" => &*RE_139,
        _ => return None,
    };
    re.captures(url)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .filter(|s| !s.is_empty())
}

async fn pan_http_json(
    url: &str,
    post_body: Option<&Value>,
    extra_headers: Vec<(String, String)>,
) -> Result<Value, String> {
    let opts = http::Opts {
        headers: extra_headers,
        timeout_secs: 10,
        post_body: post_body.map(|b| b.to_string()),
        ..Default::default()
    };
    http::fetch_json(url, &opts).await
}

fn pan_video_item(fid: String, name: String, size: u64, extra_token: &str) -> Value {
    json!({
        "fid": fid,
        "pdirFid": "0",
        "shareFidToken": extra_token,
        "name": name,
        "sizeBytes": size,
        "size": format_pan_size(size),
        "quality": pan_quality_label(&name),
    })
}

async fn list_alipan_share_at(api_base: &str, share_id: &str, pwd: &str) -> Result<(String, String, Vec<Value>), String> {
    let hdrs = vec![
        ("Content-Type".into(), "application/json".into()),
        ("Referer".into(), "https://www.alipan.com/".into()),
    ];
    let info = pan_http_json(
        &format!("{}/adrive/v3/share_link/get_share_by_anonymous", api_base),
        Some(&json!({ "share_id": share_id })),
        hdrs.clone(),
    )
    .await?;
    let title = info["share_name"].as_str().unwrap_or("").to_string();
    let tok_res = pan_http_json(
        &format!("{}/v2/share_link/get_share_token", api_base),
        Some(&json!({ "share_id": share_id, "share_pwd": pwd })),
        hdrs.clone(),
    )
    .await?;
    let stoken = tok_res["share_token"].as_str().unwrap_or("").to_string();
    if stoken.is_empty() {
        return Err(tok_res["message"].as_str().unwrap_or("阿里云盘分享已失效或提取码错误").into());
    }
    let mut list_hdrs = hdrs;
    list_hdrs.push(("x-share-token".into(), stoken.clone()));
    let list_res = pan_http_json(
        &format!("{}/adrive/v2/file/list_by_share", api_base),
        Some(&json!({ "share_id": share_id, "parent_file_id": "root", "limit": 100 })),
        list_hdrs,
    )
    .await?;
    let mut videos = Vec::new();
    for it in list_res["items"].as_array().into_iter().flatten() {
        if it["type"].as_str() == Some("folder") {
            continue;
        }
        let name = it["name"].as_str().unwrap_or("").to_string();
        let fid = it["file_id"].as_str().unwrap_or("").to_string();
        if !fid.is_empty() && (is_pan_video_name(&name) || it["category"].as_str() == Some("video")) {
            videos.push(pan_video_item(fid, name, it["size"].as_u64().unwrap_or(0), ""));
        }
    }
    Ok((title, stoken, videos))
}

async fn play_alipan_share_at(
    api_base: &str,
    share_id: &str,
    stoken: &str,
    file_id: &str,
    cookie_or_rt: &str,
) -> Result<(String, Vec<(String, String)>), String> {
    let rt = extract_alipan_refresh_token(cookie_or_rt)
        .ok_or_else(|| "请先登录阿里云盘获取 refresh_token".to_string())?;
    let tok = pan_http_json(
        &format!("{}/v2/account/token", api_base),
        Some(&json!({ "grant_type": "refresh_token", "refresh_token": rt })),
        vec![("Content-Type".into(), "application/json".into())],
    )
    .await?;
    let access_token = tok["access_token"].as_str().unwrap_or("").to_string();
    if access_token.is_empty() {
        return Err("阿里云盘 refresh_token 已过期，请重新登录".into());
    }
    let play_res = pan_http_json(
        &format!("{}/v2/file/get_share_link_video_preview_play_info", api_base),
        Some(&json!({
            "share_id": share_id,
            "file_id": file_id,
            "category": "live_transcoding",
            "get_subtitle_info": false
        })),
        vec![
            ("Content-Type".into(), "application/json".into()),
            ("Authorization".into(), format!("Bearer {}", access_token)),
            ("x-share-token".into(), stoken.to_string()),
        ],
    )
    .await?;
    let raw_url = play_res["video_preview_play_info"]["live_transcoding_task_list"]
        .as_array()
        .and_then(|arr| arr.iter().rev().find_map(|x| x["url"].as_str().filter(|u| !u.is_empty())))
        .or_else(|| play_res["download_url"].as_str().filter(|u| !u.is_empty()))
        .unwrap_or("")
        .to_string();
    if raw_url.is_empty() {
        return Err("未能获取阿里云盘视频播放直链".into());
    }
    Ok((
        raw_url,
        vec![
            ("Referer".into(), "https://www.alipan.com/".into()),
            ("Authorization".into(), format!("Bearer {}", access_token)),
        ],
    ))
}

async fn list_other_pan_share_at(
    provider: &str,
    api_base: &str,
    share_id: &str,
    pwd: &str,
    cookie: &str,
) -> Result<(String, String, Vec<Value>), String> {
    let mut hdrs = vec![("Accept".into(), "application/json".into())];
    if !cookie.is_empty() {
        hdrs.push(("Cookie".into(), cookie.to_string()));
    }
    match provider {
        "tianyi" => {
            let info = pan_http_json(
                &format!("{}/api/open/share/getShareInfoByCodeV2.action?shareCode={}", api_base, share_id),
                None,
                hdrs.clone(),
            )
            .await?;
            let sid = info["shareId"].as_str().map(|s| s.to_string()).or_else(|| info["shareId"].as_i64().map(|n| n.to_string())).unwrap_or_default();
            let fid = info["fileId"].as_str().map(|s| s.to_string()).or_else(|| info["fileId"].as_i64().map(|n| n.to_string())).unwrap_or_else(|| "-11".into());
            let title = info["fileName"].as_str().unwrap_or("").to_string();
            let dir = pan_http_json(
                &format!("{}/api/open/share/listShareDir.action?shareId={}&fileId={}&pageNum=1&pageSize=100", api_base, sid, fid),
                None,
                hdrs,
            )
            .await?;
            let mut videos = Vec::new();
            for it in dir["fileListAO"]["fileList"].as_array().into_iter().flatten() {
                let name = it["name"].as_str().unwrap_or("").to_string();
                let id = it["id"].as_str().map(|s| s.to_string()).or_else(|| it["id"].as_i64().map(|n| n.to_string())).unwrap_or_default();
                if !id.is_empty() && is_pan_video_name(&name) {
                    videos.push(pan_video_item(id, name, it["size"].as_u64().unwrap_or(0), &sid));
                }
            }
            Ok((title, sid, videos))
        }
        "pan115" => {
            let snap = pan_http_json(
                &format!("{}/webapi/share/snap?share_code={}&receive_code={}&limit=100&offset=0", api_base, share_id, pwd),
                None,
                hdrs,
            )
            .await?;
            let title = snap["data"]["shareinfo"]["share_title"].as_str().unwrap_or("").to_string();
            let mut videos = Vec::new();
            for it in snap["data"]["list"].as_array().into_iter().flatten() {
                let name = it["n"].as_str().unwrap_or("").to_string();
                let fid = it["fid"].as_str().unwrap_or("").to_string();
                if !fid.is_empty() && is_pan_video_name(&name) {
                    videos.push(pan_video_item(fid, name, it["s"].as_u64().unwrap_or(0), pwd));
                }
            }
            Ok((title, pwd.to_string(), videos))
        }
        "baidu" => {
            let res = pan_http_json(
                &format!("{}/share/list?shorturl={}&root=1&page=1&num=100", api_base, share_id),
                None,
                hdrs,
            )
            .await?;
            let mut videos = Vec::new();
            for it in res["list"].as_array().into_iter().flatten() {
                let name = it["server_filename"].as_str().unwrap_or("").to_string();
                let fsid = it["fs_id"].as_u64().map(|n| n.to_string()).or_else(|| it["fs_id"].as_str().map(|s| s.to_string())).unwrap_or_default();
                if !fsid.is_empty() && is_pan_video_name(&name) {
                    videos.push(pan_video_item(fsid, name, it["size"].as_u64().unwrap_or(0), ""));
                }
            }
            Ok((String::new(), share_id.to_string(), videos))
        }
        "thunder" => {
            hdrs.push(("Content-Type".into(), "application/json".into()));
            let res = pan_http_json(
                &format!("{}/drive/v1/share", api_base),
                Some(&json!({ "share_id": share_id, "pass_code": pwd, "limit": 100 })),
                hdrs,
            )
            .await?;
            let title = res["title"].as_str().unwrap_or("").to_string();
            let mut videos = Vec::new();
            for it in res["files"].as_array().into_iter().flatten() {
                let name = it["name"].as_str().unwrap_or("").to_string();
                let id = it["id"].as_str().unwrap_or("").to_string();
                if !id.is_empty() && is_pan_video_name(&name) {
                    let sz = it["size"].as_u64().or_else(|| it["size"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
                    videos.push(pan_video_item(id, name, sz, ""));
                }
            }
            Ok((title, share_id.to_string(), videos))
        }
        "pikpak" => {
            let res = pan_http_json(
                &format!("{}/drive/v1/share/detail?share_id={}&pass_code={}&limit=100", api_base, share_id, pwd),
                None,
                hdrs,
            )
            .await?;
            let title = res["title"].as_str().unwrap_or("").to_string();
            let mut videos = Vec::new();
            for it in res["files"].as_array().into_iter().flatten() {
                let name = it["name"].as_str().unwrap_or("").to_string();
                let id = it["id"].as_str().unwrap_or("").to_string();
                if !id.is_empty() && is_pan_video_name(&name) {
                    let sz = it["size"].as_u64().or_else(|| it["size"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
                    videos.push(pan_video_item(id, name, sz, ""));
                }
            }
            Ok((title, share_id.to_string(), videos))
        }
        "pan139" => {
            hdrs.push(("Content-Type".into(), "application/json".into()));
            let res = pan_http_json(
                &format!("{}/orchestration/personalCloud-rebuild/outlink/v1.0/getOutLinkInfoV6", api_base),
                Some(&json!({ "getOutLinkInfoReq": { "linkID": share_id, "passwd": pwd, "pageSize": 100 } })),
                hdrs,
            )
            .await?;
            let mut videos = Vec::new();
            for it in res["data"]["coLst"].as_array().into_iter().flatten() {
                let name = it["coName"].as_str().unwrap_or("").to_string();
                let id = it["coID"].as_str().unwrap_or("").to_string();
                if !id.is_empty() && is_pan_video_name(&name) {
                    videos.push(pan_video_item(id, name, it["coSize"].as_u64().unwrap_or(0), ""));
                }
            }
            Ok((String::new(), share_id.to_string(), videos))
        }
        _ => Err("不支持的网盘类型".into()),
    }
}

async fn play_other_pan_share_at(
    provider: &str,
    api_base: &str,
    share_id: &str,
    stoken: &str,
    fid: &str,
    cookie: &str,
) -> Result<(String, Vec<(String, String)>), String> {
    let mut hdrs = vec![("Accept".into(), "application/json".into())];
    if !cookie.is_empty() {
        hdrs.push(("Cookie".into(), cookie.to_string()));
    }
    match provider {
        "tianyi" => {
            let res = pan_http_json(
                &format!("{}/api/portal/getFileDownloadUrl.action?fileId={}&dt=1&shareId={}", api_base, fid, stoken),
                None,
                hdrs,
            )
            .await?;
            let url = res["fileDownloadUrl"].as_str().unwrap_or("").to_string();
            if url.is_empty() { return Err("未能获取天翼云盘直链".into()); }
            Ok((url, vec![("Cookie".into(), cookie.to_string()), ("Referer".into(), "https://cloud.189.cn/".into())]))
        }
        "pan115" => {
            let res = pan_http_json(
                &format!("{}/webapi/share/downurl?share_code={}&receive_code={}&file_id={}", api_base, share_id, stoken, fid),
                None,
                hdrs,
            )
            .await?;
            let url = res["data"]["url"]["url"].as_str().or_else(|| res["data"]["download_url"].as_str()).unwrap_or("").to_string();
            if url.is_empty() { return Err("未能获取 115 网盘直链".into()); }
            Ok((url, vec![("Cookie".into(), cookie.to_string()), ("Referer".into(), "https://115.com/".into())]))
        }
        "baidu" => {
            let res = pan_http_json(
                &format!("{}/rest/2.0/xpan/multimedia?method=filemetas&fsids=[{}]&dlink=1", api_base, fid),
                None,
                hdrs,
            )
            .await?;
            let url = res["list"].as_array().and_then(|a| a.first()).and_then(|x| x["dlink"].as_str()).unwrap_or("").to_string();
            if url.is_empty() { return Err("未能获取百度网盘直链".into()); }
            Ok((url, vec![("Cookie".into(), cookie.to_string()), ("User-Agent".into(), "pan.baidu.com".into())]))
        }
        "thunder" => {
            let res = pan_http_json(
                &format!("{}/drive/v1/share/detail?share_id={}&file_id={}", api_base, share_id, fid),
                None,
                hdrs,
            )
            .await?;
            let url = res["web_content_link"].as_str().unwrap_or("").to_string();
            if url.is_empty() { return Err("未能获取迅雷云盘直链".into()); }
            Ok((url, vec![("Cookie".into(), cookie.to_string()), ("Referer".into(), "https://pan.xunlei.com/".into())]))
        }
        "pikpak" => {
            let res = pan_http_json(
                &format!("{}/drive/v1/files/{}", api_base, fid),
                None,
                hdrs,
            )
            .await?;
            let url = res["web_content_link"].as_str().unwrap_or("").to_string();
            if url.is_empty() { return Err("未能获取 PikPak 直链".into()); }
            Ok((url, vec![("Cookie".into(), cookie.to_string()), ("Referer".into(), "https://mypikpak.com/".into())]))
        }
        "pan139" => {
            hdrs.push(("Content-Type".into(), "application/json".into()));
            let res = pan_http_json(
                &format!("{}/orchestration/personalCloud-rebuild/outlink/v1.0/getDownloadUrl", api_base),
                Some(&json!({ "linkID": share_id, "contentID": fid })),
                hdrs,
            )
            .await?;
            let url = res["data"]["downloadUrl"].as_str().unwrap_or("").to_string();
            if url.is_empty() { return Err("未能获取移动云盘直链".into()); }
            Ok((url, vec![("Cookie".into(), cookie.to_string()), ("Referer".into(), "https://yun.139.com/".into())]))
        }
        _ => Err("不支持的网盘类型".into()),
    }
}

fn default_other_pan_api(provider: &str) -> Option<&'static str> {
    match provider {
        "aliyun" => Some("https://api.alipan.com"),
        "tianyi" => Some("https://cloud.189.cn"),
        "pan115" => Some("https://webapi.115.com"),
        "baidu" => Some("https://pan.baidu.com"),
        "thunder" => Some("https://api-pan.xunlei.com"),
        "pikpak" => Some("https://api-drive.mypikpak.com"),
        "pan139" => Some("https://share-kd-njs.yun.139.com"),
        _ => None,
    }
}

/// 解析网盘分享内容：全 9 家网盘（夸克/UC/阿里/天翼/115/百度/迅雷/PikPak/移动）分享文件清单解析
pub async fn ipc_list_share(args: &Value) -> Value {
    let share_url = args["url"].as_str().unwrap_or("").trim();
    let pwd = args["pwd"].as_str().unwrap_or("").trim();
    if share_url.is_empty() {
        return json!({ "ok": false, "error": "缺少网盘分享链接" });
    }
    let (pk, pl) = detect_pan_provider(share_url);
    let cookie = state::pan_cookie(pk);
    let has_cookie = !cookie.trim().is_empty();

    let Some((is_uc, pwd_id)) = extract_share_pwd_id(share_url) else {
        if let (Some(share_id), Some(api_base)) = (extract_provider_share_id(pk, share_url), default_other_pan_api(pk)) {
            let res = if pk == "aliyun" {
                list_alipan_share_at(api_base, &share_id, pwd).await
            } else {
                list_other_pan_share_at(pk, api_base, &share_id, pwd, &cookie).await
            };
            if let Ok((title, stoken, files)) = res {
                if !files.is_empty() {
                    return json!({
                        "ok": true,
                        "alive": true,
                        "provider": pk,
                        "providerLabel": pl,
                        "hasCookie": has_cookie,
                        "canCloudPlay": true,
                        "pwdId": share_id,
                        "stoken": stoken,
                        "title": title,
                        "files": files,
                    });
                }
            }
        }
        let probe = ipc_probe_with_cookie(&json!({ "url": share_url })).await;
        return json!({
            "ok": true,
            "provider": pk,
            "providerLabel": pl,
            "hasCookie": has_cookie,
            "canCloudPlay": default_other_pan_api(pk).is_some(),
            "alive": probe["alive"].as_bool().unwrap_or(true),
            "pageTitle": probe["pageTitle"].as_str().unwrap_or(""),
            "files": [],
        });
    };

    let (prov_key, prov_label, api, referer, pr, ua) = quark_uc_api_profile(is_uc);
    let tok_url = format!("{}/1/clouddrive/share/sharepage/token?pr={}&fr=pc", api, pr);
    let tok_res = match pan_json_post(
        &tok_url,
        &json!({ "pwd_id": pwd_id, "passcode": pwd }),
        &cookie,
        referer,
        ua,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            return json!({
                "ok": false,
                "provider": prov_key,
                "providerLabel": prov_label,
                "hasCookie": has_cookie,
                "canCloudPlay": true,
                "error": format!("连接{}失败: {}", prov_label, e),
            });
        }
    };
    let code = tok_res["code"].as_i64().unwrap_or(-1);
    let stoken = tok_res["data"]["stoken"].as_str().unwrap_or("").to_string();
    if code != 0 || stoken.is_empty() {
        let msg = tok_res["message"].as_str().unwrap_or("分享链接已失效或提取码错误");
        return json!({
            "ok": false,
            "alive": false,
            "provider": prov_key,
            "providerLabel": prov_label,
            "hasCookie": has_cookie,
            "canCloudPlay": true,
            "error": msg,
        });
    }
    let share_title = tok_res["data"]["title"].as_str().unwrap_or("").to_string();

    // BFS 多层子目录递归（最多 4 层、最多 24 个子目录、最多 200 个视频），记录真实 pdirFid 供转存使用
    let mut videos: Vec<Value> = Vec::new();
    let mut queue: std::collections::VecDeque<(String, u8)> = std::collections::VecDeque::new();
    let mut visited_dirs: HashSet<String> = HashSet::new();
    queue.push_back(("0".to_string(), 0));
    visited_dirs.insert("0".to_string());
    let mut scanned_dirs = 0usize;

    while let Some((cur_pdir, depth)) = queue.pop_front() {
        if scanned_dirs >= 24 || videos.len() >= 200 {
            break;
        }
        scanned_dirs += 1;
        let items = fetch_quark_uc_dir(api, pr, &pwd_id, &stoken, &cur_pdir, &cookie, referer, ua)
            .await
            .unwrap_or_default();
        for item in items {
            let is_dir = item["dir"].as_bool().unwrap_or(false) || item["file_type"].as_i64().unwrap_or(1) == 0;
            let fid = item["fid"].as_str().unwrap_or("").to_string();
            if is_dir && !fid.is_empty() {
                if depth < 4 && visited_dirs.insert(fid.clone()) {
                    queue.push_back((fid, depth + 1));
                }
                continue;
            }
            let name = item["file_name"].as_str().unwrap_or("").to_string();
            let is_vid = is_pan_video_name(&name) || item["category"].as_i64() == Some(1);
            if is_vid && !fid.is_empty() {
                let size = item["size"].as_u64().unwrap_or(0);
                videos.push(json!({
                    "fid": fid,
                    "pdirFid": cur_pdir,
                    "shareFidToken": item["share_fid_token"].as_str().unwrap_or(""),
                    "name": name,
                    "sizeBytes": size,
                    "size": format_pan_size(size),
                    "quality": pan_quality_label(&name),
                }));
                if videos.len() >= 200 {
                    break;
                }
            }
        }
    }

    json!({
        "ok": true,
        "alive": true,
        "provider": prov_key,
        "providerLabel": prov_label,
        "hasCookie": has_cookie,
        "canCloudPlay": true,
        "pwdId": pwd_id,
        "stoken": stoken,
        "title": share_title,
        "files": videos,
    })
}

async fn ensure_quark_uc_temp_dir(api: &str, pr: &str, cookie: &str, referer: &str, ua: &str) -> Result<String, String> {
    let list_url = format!("{}/1/clouddrive/file/sort?pr={}&fr=pc&pdir_fid=0&_page=1&_size=100&_fetch_total=0&_sort=file_type:asc,updated_at:desc", api, pr);
    if let Ok(v) = pan_json_get(&list_url, cookie, referer, ua).await {
        if let Some(arr) = v["data"]["list"].as_array() {
            for it in arr {
                if it["file_name"].as_str() == Some("四叶草TV云播") {
                    if let Some(fid) = it["fid"].as_str() {
                        return Ok(fid.to_string());
                    }
                }
            }
        }
    }
    let mk_url = format!("{}/1/clouddrive/file?pr={}&fr=pc", api, pr);
    let created = pan_json_post(
        &mk_url,
        &json!({ "pdir_fid": "0", "file_name": "四叶草TV云播", "dir_path": "", "dir_init_lock": false }),
        cookie,
        referer,
        ua,
    )
    .await?;
    created["data"]["fid"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| created["message"].as_str().unwrap_or("创建云播临时目录失败（Cookie可能已过期）").to_string())
}

/// 选择云播临时目录中超出保留数量上限的旧文件 fid（列表已按 updated_at 降序）
fn select_temp_cleanup_fids(items: &[Value], keep_recent: usize) -> Vec<String> {
    items
        .iter()
        .skip(keep_recent)
        .filter_map(|it| it["fid"].as_str().map(|s| s.to_string()))
        .filter(|fid| !fid.is_empty())
        .collect()
}

async fn cleanup_quark_uc_temp_dir(
    api: String,
    pr: String,
    folder_fid: String,
    cookie: String,
    referer: String,
    ua: String,
) {
    const KEEP_RECENT: usize = 12;
    let list_url = format!(
        "{}/1/clouddrive/file/sort?pr={}&fr=pc&pdir_fid={}&_page=1&_size=100&_fetch_total=0&_sort=updated_at:desc",
        api, pr, folder_fid
    );
    let Ok(v) = pan_json_get(&list_url, &cookie, &referer, &ua).await else { return; };
    let Some(arr) = v["data"]["list"].as_array() else { return; };
    let stale = select_temp_cleanup_fids(arr, KEEP_RECENT);
    if stale.is_empty() {
        return;
    }
    let del_url = format!("{}/1/clouddrive/file/delete?pr={}&fr=pc", api, pr);
    let _ = pan_json_post(
        &del_url,
        &json!({ "action_type": 2, "filelist": stale, "exclude_fids": [] }),
        &cookie,
        &referer,
        &ua,
    )
    .await;
}

fn normalize_pdir_fid(raw: Option<&str>) -> &str {
    raw.map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("0")
}

/// 全网盘分享视频应用内直链云播：支持夸克/UC 与阿里/天翼/115/百度/迅雷/PikPak/移动直链挂载本地认证代理
pub async fn ipc_play_share(args: &Value) -> Value {
    let provider = args["provider"].as_str().unwrap_or("quark").trim().to_lowercase();
    let is_uc = provider == "uc";
    if provider != "quark" && !is_uc {
        let Some(api_base) = default_other_pan_api(&provider) else {
            return json!({ "ok": false, "error": "不支持的网盘类型" });
        };
        let pwd_id = args["pwdId"].as_str().unwrap_or("").trim();
        let stoken = args["stoken"].as_str().unwrap_or("").trim();
        let fid = args["fid"].as_str().unwrap_or("").trim();
        let file_name = args["fileName"].as_str().unwrap_or("video.mp4").trim();
        if fid.is_empty() {
            return json!({ "ok": false, "error": "缺少网盘文件参数" });
        }
        let cookie = state::pan_cookie(&provider);
        let prov_label = provider_login_info(&provider).map(|x| x.0).unwrap_or("网盘");
        if cookie.trim().is_empty() {
            return json!({
                "ok": false,
                "needLogin": true,
                "provider": provider,
                "providerLabel": prov_label,
                "error": format!("请先登录「{}」获取凭据，即可在应用内原画云播", prov_label),
            });
        }
        let resolved = if provider == "aliyun" {
            play_alipan_share_at(api_base, pwd_id, stoken, fid, &cookie).await
        } else {
            play_other_pan_share_at(&provider, api_base, pwd_id, stoken, fid, &cookie).await
        };
        return match resolved {
            Ok((raw_url, auth_hdrs)) => {
                let stream_url = proxy::register_authed_stream(raw_url, auth_hdrs, file_name.to_string());
                if stream_url.is_empty() {
                    return json!({ "ok": false, "error": "本地代理未就绪" });
                }
                json!({
                    "ok": true,
                    "streamUrl": stream_url,
                    "fileName": file_name,
                    "provider": provider,
                    "providerLabel": prov_label,
                })
            }
            Err(e) => json!({ "ok": false, "error": e }),
        };
    }
    let pwd_id = args["pwdId"].as_str().unwrap_or("").trim();
    let stoken = args["stoken"].as_str().unwrap_or("").trim();
    let fid = args["fid"].as_str().unwrap_or("").trim();
    let pdir_fid = normalize_pdir_fid(args["pdirFid"].as_str());
    let share_fid_token = args["shareFidToken"].as_str().unwrap_or("").trim();
    let file_name = args["fileName"].as_str().unwrap_or("video.mp4").trim();
    if pwd_id.is_empty() || stoken.is_empty() || fid.is_empty() {
        return json!({ "ok": false, "error": "缺少网盘文件参数" });
    }
    let (prov_key, prov_label, api, referer, pr, ua) = quark_uc_api_profile(is_uc);
    let cookie = state::pan_cookie(prov_key);
    if cookie.trim().is_empty() {
        return json!({
            "ok": false,
            "needLogin": true,
            "provider": prov_key,
            "providerLabel": prov_label,
            "error": format!("请先登录「{}」获取 Cookie，即可在应用内直接原画云播", prov_label),
        });
    }

    let folder_fid = match ensure_quark_uc_temp_dir(api, pr, &cookie, referer, ua).await {
        Ok(f) => f,
        Err(e) => {
            return json!({
                "ok": false,
                "needLogin": true,
                "provider": prov_key,
                "providerLabel": prov_label,
                "error": format!("{}鉴权失败: {}", prov_label, e),
            });
        }
    };

    let save_url = format!("{}/1/clouddrive/share/sharepage/save?pr={}&fr=pc", api, pr);
    let save_res = match pan_json_post(
        &save_url,
        &json!({
            "fid_list": [fid],
            "fid_token_list": [share_fid_token],
            "to_pdir_fid": folder_fid,
            "pwd_id": pwd_id,
            "stoken": stoken,
            "pdir_fid": pdir_fid,
            "scene": "link"
        }),
        &cookie,
        referer,
        ua,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return json!({ "ok": false, "error": format!("转存请求失败: {}", e) }),
    };

    let mut saved_fid = save_res["data"]["save_as"]["save_as_top_fids"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    if saved_fid.is_empty() {
        let task_id = save_res["data"]["task_id"].as_str().unwrap_or("");
        if task_id.is_empty() {
            let msg = save_res["message"].as_str().unwrap_or("转存失败，请检查网盘容量或重新登录");
            return json!({ "ok": false, "error": msg });
        }
        for idx in 0..10 {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let t_url = format!("{}/1/clouddrive/task?pr={}&fr=pc&task_id={}&retry_index={}", api, pr, task_id, idx);
            if let Ok(tv) = pan_json_get(&t_url, &cookie, referer, ua).await {
                if let Some(f) = tv["data"]["save_as"]["save_as_top_fids"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|x| x.as_str())
                {
                    if !f.is_empty() {
                        saved_fid = f.to_string();
                        break;
                    }
                }
                let st = tv["data"]["status"].as_i64().unwrap_or(0);
                if st == 2 {
                    break;
                }
            }
        }
    }

    if saved_fid.is_empty() {
        return json!({ "ok": false, "error": "网盘转存超时，请稍后重试或使用外部打开" });
    }

    let dl_url = format!("{}/1/clouddrive/file/download?pr={}&fr=pc", api, pr);
    let dl_res = match pan_json_post(&dl_url, &json!({ "fids": [saved_fid] }), &cookie, referer, ua).await {
        Ok(v) => v,
        Err(e) => return json!({ "ok": false, "error": format!("获取直链失败: {}", e) }),
    };
    let raw_url = dl_res["data"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|x| x["download_url"].as_str())
        .unwrap_or("")
        .to_string();
    if raw_url.is_empty() {
        let msg = dl_res["message"].as_str().unwrap_or("未能获取到视频直链（可能需要会员或重新登录）");
        return json!({ "ok": false, "error": msg });
    }

    let stream_url = proxy::register_authed_stream(
        raw_url,
        vec![
            ("Cookie".into(), cookie.clone()),
            ("Referer".into(), referer.into()),
            ("User-Agent".into(), ua.into()),
        ],
        file_name.to_string(),
    );
    if stream_url.is_empty() {
        return json!({ "ok": false, "error": "本地代理未就绪" });
    }

    // 后台清理「四叶草TV云播」临时目录中超出上限的历史转存文件，防止占满网盘空间
    tauri::async_runtime::spawn(cleanup_quark_uc_temp_dir(
        api.to_string(),
        pr.to_string(),
        folder_fid,
        cookie,
        referer.to_string(),
        ua.to_string(),
    ));

    json!({
        "ok": true,
        "streamUrl": stream_url,
        "fileName": file_name,
        "provider": prov_key,
        "providerLabel": prov_label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_quark_and_uc_share_ids() {
        assert_eq!(
            extract_share_pwd_id("https://pan.quark.cn/s/abc123XYZ?entry=share"),
            Some((false, "abc123XYZ".to_string()))
        );
        assert_eq!(
            extract_share_pwd_id("https://drive.uc.cn/s/9876543210ab"),
            Some((true, "9876543210ab".to_string()))
        );
        assert_eq!(extract_share_pwd_id("https://pan.baidu.com/s/1abc"), None);
    }

    #[test]
    fn extract_passcode_and_rank_logged_pan_first() {
        assert_eq!(extract_pwd_from_context("点击保存 提取码：8a9B 永久有效"), "8a9B");
        let mut items = vec![
            json!({ "name": "沙丘2 1080P", "panProvider": "baidu", "panUrl": "https://pan.baidu.com/s/1", "pic": "" }),
            json!({ "name": "沙丘2 4K 杜比视界", "panProvider": "quark", "panUrl": "https://pan.quark.cn/s/2", "pic": "" }),
        ];
        let mut configured = HashSet::new();
        configured.insert("quark".to_string());
        rank_pan_items(&mut items, "沙丘2", &configured);
        assert_eq!(items[0]["panProvider"], "quark");
    }

    #[test]
    fn alipan_token_and_temp_cleanup_and_pdir_fid() {
        assert_eq!(
            extract_alipan_refresh_token(r#"{"refresh_token":"rt_1234567890abcdef123456","access_token":"x"}"#).as_deref(),
            Some("rt_1234567890abcdef123456")
        );
        assert_eq!(
            extract_alipan_refresh_token("foo=1; refresh_token=rt_abcdef0123456789; bar=2").as_deref(),
            Some("rt_abcdef0123456789")
        );
        assert_eq!(
            extract_alipan_refresh_token("0123456789abcdef0123456789abcdef").as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert!(extract_alipan_refresh_token("short").is_none());

        let files: Vec<Value> = (0..15).map(|i| json!({ "fid": format!("f{}", i) })).collect();
        let stale = select_temp_cleanup_fids(&files, 12);
        assert_eq!(stale, vec!["f12", "f13", "f14"]);

        assert_eq!(normalize_pdir_fid(None), "0");
        assert_eq!(normalize_pdir_fid(Some("  ")), "0");
        assert_eq!(normalize_pdir_fid(Some("sub_fid_42")), "sub_fid_42");
    }

    #[tokio::test]
    async fn mock_integration_tests_for_all_7_pan_providers() {
        use axum::{routing::{get, post}, Json, Router};
        let _allow = crate::http::allow_local_mock_in_tests();

        let app = Router::new()
            // 1. Aliyun Drive
            .route("/adrive/v3/share_link/get_share_by_anonymous", post(|| async { Json(json!({ "share_name": "阿里测试合集" })) }))
            .route("/v2/share_link/get_share_token", post(|| async { Json(json!({ "share_token": "st_ali_1" })) }))
            .route("/adrive/v2/file/list_by_share", post(|| async {
                Json(json!({ "items": [{ "type": "file", "category": "video", "file_id": "ali_f1", "name": "Dune.2160p.mkv", "size": 1024 }] }))
            }))
            .route("/v2/account/token", post(|| async { Json(json!({ "access_token": "at_ali_1" })) }))
            .route("/v2/file/get_share_link_video_preview_play_info", post(|| async {
                Json(json!({ "video_preview_play_info": { "live_transcoding_task_list": [{ "url": "https://cdn.alipan.test/play.m3u8" }] } }))
            }))
            // 2. Tianyi
            .route("/api/open/share/getShareInfoByCodeV2.action", get(|| async { Json(json!({ "shareId": "ty_s1", "fileId": "ty_root", "fileName": "天翼测试" })) }))
            .route("/api/open/share/listShareDir.action", get(|| async { Json(json!({ "fileListAO": { "fileList": [{ "id": "ty_f1", "name": "Movie.1080p.mp4", "size": 2048 }] } })) }))
            .route("/api/portal/getFileDownloadUrl.action", get(|| async { Json(json!({ "fileDownloadUrl": "https://cdn.189.test/v.mp4" })) }))
            // 3. 115
            .route("/webapi/share/snap", get(|| async { Json(json!({ "data": { "shareinfo": { "share_title": "115测试" }, "list": [{ "fid": "f115", "n": "Ep01.mkv", "s": 3000 }] } })) }))
            .route("/webapi/share/downurl", get(|| async { Json(json!({ "data": { "url": { "url": "https://cdn.115.test/ep1.mkv" } } })) }))
            // 4. Baidu
            .route("/share/list", get(|| async { Json(json!({ "list": [{ "fs_id": 9988, "server_filename": "Baidu.mp4", "size": 4096 }] })) }))
            .route("/rest/2.0/xpan/multimedia", get(|| async { Json(json!({ "list": [{ "dlink": "https://d.pcs.baidu.test/v.mp4" }] })) }))
            // 5. Thunder
            .route("/drive/v1/share", post(|| async { Json(json!({ "title": "迅雷测试", "files": [{ "id": "xl_f1", "name": "Thunder.4K.mp4", "size": "5000" }] })) }))
            .route("/drive/v1/share/detail", get(|| async {
                // 同时兼容 PikPak list (files) 与 Thunder play (web_content_link)
                Json(json!({
                    "title": "PikPak测试",
                    "files": [{ "id": "pp_f1", "name": "PikPak.1080p.mkv", "size": "6000" }],
                    "web_content_link": "https://cdn.xunlei.test/v.mp4"
                }))
            }))
            // 6. PikPak play
            .route("/drive/v1/files/:id", get(|| async { Json(json!({ "web_content_link": "https://cdn.pikpak.test/v.mkv" })) }))
            // 7. Pan139
            .route("/orchestration/personalCloud-rebuild/outlink/v1.0/getOutLinkInfoV6", post(|| async {
                Json(json!({ "data": { "coLst": [{ "coID": "m139_f1", "coName": "Mobile.mp4", "coSize": 7000 }] } }))
            }))
            .route("/orchestration/personalCloud-rebuild/outlink/v1.0/getDownloadUrl", post(|| async {
                Json(json!({ "data": { "downloadUrl": "https://cdn.139.test/v.mp4" } }))
            }));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let srv = tokio::spawn(async move { let _ = axum::serve(listener, app).await; });

        // 1. Aliyun
        assert_eq!(extract_provider_share_id("aliyun", "https://www.alipan.com/s/abcXYZ").as_deref(), Some("abcXYZ"));
        let (t, st, files) = list_alipan_share_at(&base, "abcXYZ", "1234").await.unwrap();
        assert_eq!(t, "阿里测试合集");
        assert_eq!(files.len(), 1);
        let (u, _) = play_alipan_share_at(&base, "abcXYZ", &st, "ali_f1", "refresh_token=rt_0123456789abcdef").await.unwrap();
        assert_eq!(u, "https://cdn.alipan.test/play.m3u8");

        // 2..7. Tianyi, 115, Baidu, Thunder, PikPak, Pan139
        let cases = [
            ("tianyi", "https://cloud.189.cn/t/tycode1", "ty_f1", "https://cdn.189.test/v.mp4"),
            ("pan115", "https://115.com/s/sw115abc", "f115", "https://cdn.115.test/ep1.mkv"),
            ("baidu", "https://pan.baidu.com/s/1bdXYZ", "9988", "https://d.pcs.baidu.test/v.mp4"),
            ("thunder", "https://pan.xunlei.com/s/xlXYZ", "xl_f1", "https://cdn.xunlei.test/v.mp4"),
            ("pikpak", "https://mypikpak.com/s/ppXYZ", "pp_f1", "https://cdn.pikpak.test/v.mkv"),
            ("pan139", "https://yun.139.com/shareweb/#/w/i/m139XYZ", "m139_f1", "https://cdn.139.test/v.mp4"),
        ];
        for (prov, share_url, expected_fid, expected_play) in cases {
            let sid = extract_provider_share_id(prov, share_url).expect(prov);
            let (_, st, files) = list_other_pan_share_at(prov, &base, &sid, "1234", "ck=1").await.expect(prov);
            assert_eq!(files.len(), 1, "provider {} list", prov);
            assert_eq!(files[0]["fid"], json!(expected_fid), "provider {} fid", prov);
            let (play_url, _) = play_other_pan_share_at(prov, &base, &sid, &st, expected_fid, "ck=1").await.expect(prov);
            assert_eq!(play_url, expected_play, "provider {} play", prov);
        }

        srv.abort();
    }
}
