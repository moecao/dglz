//! 网盘资源聚合导航与 Cookie 携带解析。
//! - 从已启用的 TVBox 多源配置中自动识别网盘站点（夸克 / 阿里云盘 / UC / 百度 / 115 / 迅雷 / 天翼 / PikPak / 移动）
//! - 并发检索 CMS 站点中的网盘资源并按网盘类型分类筛选，支持设置页自定义各大网盘 Cookie。

use crate::{cms, config, douban, http, state};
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
        if c.len() >= 64 {
            c.clear();
        }
    }
    let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
    let url = format!("https://so.252035.xyz/api/search?kw={}", enc);
    let opts = http::Opts { timeout_secs: 2, ..Default::default() };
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

async fn query_wogg_pan(kw_opt: Option<&str>, provider_filter: &str) -> Vec<Value> {
    let opts = http::Opts {
        headers: vec![("User-Agent".into(), "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36".into())],
        timeout_secs: 3,
        ..Default::default()
    };
    let page_urls: Vec<String> = match kw_opt {
        Some(kw) if !kw.trim().is_empty() => {
            let enc: String = url::form_urlencoded::byte_serialize(kw.trim().as_bytes()).collect();
            vec![format!("https://www.wogg.net/vodsearch/-------------.html?wd={}", enc)]
        }
        _ => vec![
            "https://www.wogg.net/vodtype/1.html".into(),
            "https://www.wogg.net/vodtype/2.html".into(),
            "https://www.wogg.net/vodtype/1-2.html".into(),
            "https://www.wogg.net/vodtype/2-2.html".into(),
        ],
    };
    let pages = join_all(page_urls.iter().map(|u| http::fetch_text(u, &opts))).await;
    let mut cards: Vec<(String, String, String)> = Vec::new();
    let mut seen_href = HashSet::new();
    for res in pages {
        let Ok(html) = res else { continue; };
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
        async move {
            let detail_url = format!("https://www.wogg.net{}", href);
            let Ok(html) = http::fetch_text(&detail_url, &opts_c).await else { return vec![]; };
            let mut out = Vec::new();
            let mut seen_u = HashSet::new();
            for m in RE_PAN_URL.find_iter(&html) {
                let u = m.as_str().trim_end_matches(|c: char| matches!(c, '\\' | '"' | '\'' | '<' | '>')).to_string();
                if !seen_u.insert(u.clone()) { continue; }
                let (pk, pl) = detect_pan_provider(&u);
                out.push(json!({
                    "vodId": u,
                    "name": title,
                    "pic": pic,
                    "remarks": format!("玩偶直链 · {}", pl),
                    "siteKey": format!("wogg_{}", pk),
                    "siteName": "玩偶网盘",
                    "panProvider": pk,
                    "panLabel": pl,
                    "panUrl": u,
                    "panPwd": "",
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
        if let Some(cached) = read_pan_disk_cache(&provider) {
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
        tokio::time::timeout(Duration::from_millis(2600), query_wogg_pan(Some(kw), &provider)),
        tokio::time::timeout(Duration::from_millis(2600), query_pansou(kw)),
        tokio::time::timeout(Duration::from_millis(2600), cms_fut)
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
    let bg_items = items.clone();
    tokio::spawn(async move {
        enrich_covers_bg(bg_items).await;
    });
    // 每次聚合动作都生成缓存：下次同关键词或详情页切网盘秒回
    let cache_k = format!("search|{}|{}", provider, kw.to_lowercase());
    {
        let mut c = PAN_CACHE.lock();
        if c.len() >= 64 {
            c.clear();
        }
        c.insert(cache_k, (Instant::now(), items.clone()));
    }
    json!({ "ok": true, "items": items })
}

/// 携带用户配置的对应网盘 Cookie 探测/访问网盘分享地址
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
        Ok(body) => json!({
            "ok": true,
            "provider": pk,
            "providerLabel": pl,
            "usedCookie": !cookie.is_empty(),
            "bodyLen": body.len(),
        }),
        Err(e) => json!({
            "ok": false,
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
fn extract_window_cookies(win: &tauri::WebviewWindow, url_str: &str) -> (String, bool) {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return (String::new(), false);
    };
    let Ok(cookies) = win.cookies_for_url(parsed) else {
        return (String::new(), false);
    };
    let mut pairs: Vec<String> = Vec::new();
    for c in &cookies {
        let n = c.name().trim();
        let v = c.value().trim();
        if !n.is_empty() && !v.is_empty() {
            pairs.push(format!("{}={}", n, v));
        }
    }
    let joined = pairs.join("; ");
    (joined, !cookies.is_empty())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn has_auth_cookie(provider: &str, cookie_str: &str) -> bool {
    let Some((_, _, _, keys)) = provider_login_info(provider) else { return false; };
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
                    let cur_url = w.url().map(|u| u.to_string()).unwrap_or_else(|_| url_c.clone());
                    let (mut cookie_str, _) = extract_window_cookies(&w, &cur_url);
                    if cookie_str.is_empty() && cur_url != url_c {
                        cookie_str = extract_window_cookies(&w, &url_c).0;
                    }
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
    let cur_url = w.url().map(|u| u.to_string()).unwrap_or_else(|_| login_url.to_string());
    let (mut cookie_str, _) = extract_window_cookies(&w, &cur_url);
    if cookie_str.is_empty() && cur_url != login_url {
        let (c2, _) = extract_window_cookies(&w, login_url);
        cookie_str = c2;
    }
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
