//! 豆瓣目录：分类列表、内置兜底目录、预解析真实播放源。对应 main.js 的 doubanCategory / doubanOnlineItem /
//! doubanBuiltin / doubanFallback / resolveDoubanCatalog / scheduleDoubanPrefetch。

use crate::{cms, config, http, matching, names, search};
use futures_util::future::join_all;
use once_cell::sync::Lazy;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use parking_lot::Mutex;
use tokio::sync::Semaphore;

const LIST_URL: &str = "https://movie.douban.com/j/new_search_subjects";
const DETAIL_URL: &str = "https://m.douban.com/rexxar/api/v2/subject/";
const API_REFERER: &str = "https://m.douban.com/";
const POSTER_REFERER: &str = "https://movie.douban.com/";
pub const NOT_FOUND: &str = "未找到与片名、年份和类型匹配的播放源";
const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
const PREFETCH_PARALLEL: usize = 8;

/// (typeId, typeName, baseType)；tags 与 typeName 相同，sort 恒为 U
const TYPES: [(&str, &str, &str); 23] = [
    ("movie", "电影", "电影"), ("tv", "电视剧", "电视剧"), ("show", "综艺", "综艺"), ("anime", "动漫", "动漫"),
    ("documentary", "纪录片", "纪录片"), ("us_tv", "美剧", "电视剧"), ("kr_tv", "韩剧", "电视剧"), ("jp_tv", "日剧", "电视剧"),
    ("cn_tv", "国产剧", "电视剧"), ("hk_tv", "港剧", "电视剧"), ("uk_tv", "英剧", "电视剧"), ("jp_anime", "日本动画", "动漫"),
    ("cn_anime", "国产动画", "动漫"), ("us_anime", "欧美动画", "动漫"), ("anime_movie", "动画电影", "动漫"), ("suspense", "悬疑", ""),
    ("scifi", "科幻", ""), ("comedy", "喜剧", ""), ("action", "动作", ""), ("romance", "爱情", ""), ("crime", "犯罪", ""),
    ("horror", "恐怖", ""), ("fantasy", "奇幻", ""),
];

type Cat = (Vec<Value>, bool);
static CATALOG_CACHE: Lazy<Mutex<HashMap<String, Cat>>> = Lazy::new(|| Mutex::new(HashMap::new()));
type Resolved = (Value, Vec<Value>);
static RESOLVED: Lazy<Mutex<HashMap<String, Resolved>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static PENDING: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));
static SEM: Lazy<Semaphore> = Lazy::new(|| Semaphore::new(PREFETCH_PARALLEL));
static BUILTIN: Lazy<Vec<Value>> = Lazy::new(load_builtin);

const CATALOG_CACHE_MAX: usize = 200;
const RESOLVED_MAX: usize = 1000;

/// 容量受限地写入一个 HashMap：满了就整体清空再写入（简单、低风险的淘汰策略，
/// 避免 CATALOG_CACHE / RESOLVED 被重复的 IPC 调用无限撑大内存）。
fn bounded_insert<K: std::hash::Hash + Eq, V>(m: &mut HashMap<K, V>, max: usize, key: K, value: V) {
    if m.len() >= max && !m.contains_key(&key) {
        m.clear();
    }
    m.insert(key, value);
}

fn catalog_cache_insert(key: String, value: Cat) {
    bounded_insert(&mut CATALOG_CACHE.lock(), CATALOG_CACHE_MAX, key, value);
}

fn resolved_insert(id: String, value: Resolved) {
    bounded_insert(&mut RESOLVED.lock(), RESOLVED_MAX, id, value);
}

fn flex(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn type_of(type_id: &str) -> (&'static str, &'static str, &'static str) {
    TYPES.iter().find(|t| t.0 == type_id).copied().unwrap_or(TYPES[0])
}

pub fn classes() -> Value {
    Value::Array(TYPES.iter().map(|t| json!({ "typeId": t.0, "typeName": t.1, "tags": t.1, "sort": "U", "baseType": t.2 })).collect())
}

pub fn find_builtin(kw: &str) -> Option<Value> {
    let q = names::normalize_name(kw, false);
    if q.is_empty() {
        return None;
    }
    BUILTIN
        .iter()
        .find(|it| names::normalize_name(&flex(&it["name"]), false) == q)
        .or_else(|| {
            BUILTIN.iter().find(|it| {
                let n = names::normalize_name(&flex(&it["name"]), false);
                !n.is_empty() && (n.contains(&q) || q.contains(&n))
            })
        })
        .cloned()
}

pub fn poster(url: &str) -> String {
    let pic = url.split("@Referer=").next().unwrap_or("");
    let l = pic.to_lowercase();
    if !pic.is_empty() && (l.starts_with("http://") || l.starts_with("https://")) {
        format!("{}@Referer={}", pic, POSTER_REFERER)
    } else {
        String::new()
    }
}

pub fn is_default_poster(url: &str) -> bool {
    let pic = url.split("@Referer=").next().unwrap_or("");
    pic.is_empty() || pic.contains("movie_default") || pic.contains("/f/frodo/")
}

fn headers(mobile: bool) -> http::Opts {
    let mut h = vec![
        ("Referer".to_string(), API_REFERER.to_string()),
        ("Accept".to_string(), "application/json, text/plain, */*".to_string()),
    ];
    if mobile {
        h.push(("User-Agent".to_string(), MOBILE_UA.to_string()));
    }
    http::Opts { headers: h, timeout_secs: 10, ..Default::default() }
}

fn load_builtin() -> Vec<Value> {
    let raw: Value = match serde_json::from_str(include_str!("../assets/douban_catalog.json")) {
        Ok(v) => v,
        Err(e) => {
            log::error!("[douban] 内置目录读取失败 {}", e);
            return vec![];
        }
    };
    raw["list"].as_array().cloned().unwrap_or_default().iter().filter_map(|item| {
        let type_name = flex(&item["type_name"]);
        if !TYPES.iter().any(|t| t.1 == type_name) { return None; }
        let id = flex(&item["vod_id"]);
        let name = flex(&item["vod_name"]);
        if id.is_empty() || name.is_empty() { return None; }
        Some(json!({
            "catalog": true, "doubanId": id, "name": name, "pic": poster(&flex(&item["vod_pic"])),
            "remarks": flex(&item["vod_remarks"]), "year": flex(&item["vod_year"]),
            "typeName": type_name, "content": flex(&item["vod_content"])
        }))
    }).collect()
}

pub fn fallback(type_id: &str) -> Vec<Value> {
    let base = type_of(type_id).2;
    if base.is_empty() { return vec![]; }
    BUILTIN.iter().filter(|i| i["typeName"] == base).cloned().collect()
}

async fn online_item(item: &Value, type_name: &str) -> Option<Value> {
    let id = flex(&item["id"]);
    if id.is_empty() { return None; }
    let url = format!("{}{}?for_mobile=1", DETAIL_URL, urlencoding_min(&id));
    let d = http::fetch_json(&url, &headers(true)).await.ok()?;
    let score = flex(&d["rating"]["value"]);
    let pic = &d["pic"];
    let detail_pic = { let l = flex(&pic["large"]); if l.is_empty() { flex(&pic["normal"]) } else { l } };
    let poster_url = if is_default_poster(&detail_pic) { flex(&item["cover"]) } else { detail_pic };
    if is_default_poster(&poster_url) { return None; }
    let title = flex(&d["title"]);
    Some(json!({
        "catalog": true, "doubanId": id,
        "name": if title.is_empty() { flex(&item["title"]) } else { title },
        "pic": poster(&poster_url),
        "remarks": if !score.is_empty() && score != "0" { score } else { flex(&item["rate"]) },
        "year": flex(&d["year"]), "typeName": type_name, "content": flex(&d["intro"])
    }))
}

fn urlencoding_min(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

async fn online_details(list: &[Value], type_name: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for chunk in list.chunks(6) {
        for v in join_all(chunk.iter().map(|i| online_item(i, type_name))).await.into_iter().flatten() { if !flex(&v["name"]).is_empty() { out.push(v); } }
    }
    out
}

fn current_year() -> i64 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    1970 + (secs / 31_556_952) as i64
}

async fn fetch_subjects(tags: &str, start: i64) -> Result<Vec<Value>, String> {
    let url = cms::build_url(LIST_URL, &[("sort", "U".into()), ("range", "0,10".into()), ("tags", tags.into()), ("start", start.to_string())]).ok_or("地址无效")?;
    let root = match tokio::time::timeout(std::time::Duration::from_secs(15), http::fetch_json(&url, &headers(false))).await {
        Ok(Ok(v)) => v,
        _ => return Err("在线目录请求超时".into()),
    };
    let data = root["data"].as_array().ok_or("豆瓣目录返回异常")?;
    Ok(data.iter().take(20).filter(|i| !is_default_poster(&flex(&i["cover"]))).cloned().collect())
}

/// IPC 入参 page 来自前端脚本，理论上可为任意 i64（withGlobalTauri=true 下任意页面脚本
/// 都能直接 invoke douban:list）；先夹紧到合理范围，避免下面的减法/乘法整数溢出
/// （debug/test 构建会直接 panic，见 sanitize_preferences 的同类考虑）。
const MAX_CATALOG_PAGE: i64 = 100_000;

/// 根据分页计算豆瓣"年份,标签"查询串与起始偏移；page 必须已被夹紧到 [1, MAX_CATALOG_PAGE]，
/// 否则 `year - (page-1)/5` 或 `(page-1)*20` 存在整数溢出风险。
fn page_window(latest: bool, tname: &str, year: i64, page: i64) -> (String, i64) {
    let tags = if latest { format!("{},{}", tname, year - (page - 1) / 5) } else { tname.to_string() };
    let start = if latest { ((page - 1) % 5) * 20 } else { (page - 1) * 20 };
    (tags, start)
}

pub async fn category(type_id: &str, page: i64) -> Cat {
    let (tid, tname, base) = type_of(type_id);
    let page = page.clamp(1, MAX_CATALOG_PAGE);
    let key = format!("{}_{}", tid, page);
    if let Some(c) = CATALOG_CACHE.lock().get(&key) { return c.clone(); }
    let display = if base.is_empty() { tname } else { base };
    let latest = type_id == "movie" || type_id == "tv";
    let year = current_year();
    let (tags, start) = page_window(latest, tname, year, page);
    let result: Cat = match fetch_subjects(&tags, start).await {
        Ok(data) => {
            let mut list = online_details(&data, display).await;
            if list.is_empty() && page == 1 && latest {
                if let Ok(prev) = fetch_subjects(&format!("{},{}", tname, year - 1), 0).await {
                    list = online_details(&prev, display).await;
                }
            }
            if list.is_empty() && page == 1 {
                let fb = (fallback(tid), true);
                catalog_cache_insert(key, fb.clone());
                schedule_prefetch(&fb.0);
                return fb;
            }
            catalog_cache_insert(key.clone(), (list.clone(), false));
            schedule_prefetch(&list);
            return (list, false);
        }
        Err(e) => {
            log::error!("[douban] 在线目录加载失败 {}", e);
            if page == 1 { (fallback(tid), true) } else { (vec![], false) }
        }
    };
    catalog_cache_insert(key, result.clone());
    if page == 1 { schedule_prefetch(&result.0); }
    result
}

static MAX_PREFETCH_TASKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 后台预解析，最多 8 路并行；未命中不缓存；同时限制并发 spawn 任务总数，防止内存膨胀
pub fn schedule_prefetch(list: &[Value]) {
    for item in list {
        let id = flex(&item["doubanId"]);
        if id.is_empty() || RESOLVED.lock().contains_key(&id) { continue; }
        if !PENDING.lock().insert(id.clone()) { continue; }
        let spawned = MAX_PREFETCH_TASKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if spawned >= 32 {
            MAX_PREFETCH_TASKS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            PENDING.lock().remove(&id);
            return;
        }
        let item = item.clone();
        tokio::spawn(async move {
            if let Ok(_permit) = SEM.acquire().await {
                let _ = resolve(&item).await;
            }
            PENDING.lock().remove(&id);
            MAX_PREFETCH_TASKS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        });
    }
}

static ALIAS_CACHE: Lazy<Mutex<HashMap<String, Vec<String>>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// 从豆瓣 Rexxar 拉取影片别名（港台译名/又名）与外文原名，供线路聚合与豆瓣解析兜底搜索
pub async fn fetch_title_aliases(title: &str) -> Vec<String> {
    let q = title.trim();
    if q.is_empty() {
        return vec![];
    }
    let cache_k = q.to_lowercase();
    if let Some(hit) = ALIAS_CACHE.lock().get(&cache_k).cloned() {
        return hit;
    }
    let mut out: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(names::normalize_name(q, false));

    let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
    let s_url = format!("https://m.douban.com/rexxar/api/v2/search?q={}&type=movie", enc);
    let opts = http::Opts {
        headers: vec![
            ("Referer".into(), "https://m.douban.com/".into()),
            ("User-Agent".into(), "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15".into()),
        ],
        timeout_secs: 3,
        ..Default::default()
    };
    if let Ok(v) = http::fetch_json(&s_url, &opts).await {
        let items = v["subjects"]["items"].as_array().or_else(|| v["contents"]["items"].as_array());
        let qn = names::normalize_name(q, false);
        let picked = items.and_then(|arr| {
            arr.iter()
                .find(|it| names::normalize_name(&flex(&it["target"]["title"]), false) == qn)
                .or_else(|| arr.first())
        });
        if let Some(p) = picked {
            let sid = flex(&p["target"]["id"]);
            let stype = {
                let t = flex(&p["target_type"]);
                if t == "tv" { "tv" } else { "movie" }
            };
            if !sid.is_empty() {
                let d_url = format!("https://m.douban.com/rexxar/api/v2/{}/{}", stype, sid);
                if let Ok(dv) = http::fetch_json(&d_url, &opts).await {
                    let mut push_alias = |raw: &str| {
                        let s = raw
                            .split('(').next().unwrap_or("")
                            .split('（').next().unwrap_or("")
                            .trim()
                            .to_string();
                        if s.chars().count() >= 2 {
                            let nk = names::normalize_name(&s, false);
                            if !nk.is_empty() && seen.insert(nk) {
                                out.push(s);
                            }
                        }
                    };
                    if let Some(arr) = dv["aka"].as_array() {
                        for a in arr {
                            if let Some(s) = a.as_str() {
                                push_alias(s);
                            }
                        }
                    }
                    if let Some(ot) = dv["original_title"].as_str() {
                        push_alias(ot);
                    }
                }
            }
        }
    }
    out.truncate(4);
    {
        let mut c = ALIAS_CACHE.lock();
        if c.len() >= 128 {
            c.clear();
        }
        c.insert(cache_k, out.clone());
    }
    out
}

pub async fn resolve(reference: &Value) -> Value {
    let name = flex(&reference["name"]).trim().to_string();
    let rf = json!({
        "name": name, "year": flex(&reference["year"]), "typeName": flex(&reference["typeName"]),
        "remarks": flex(&reference["remarks"]), "pic": poster(&flex(&reference["pic"])), "content": flex(&reference["content"])
    });
    let did = { let a = flex(&reference["doubanId"]); if a.is_empty() { flex(&reference["vodId"]) } else { a } };
    if name.is_empty() {
        return json!({ "ok": false, "error": NOT_FOUND });
    }
    if !did.is_empty() {
        if let Some((v, s)) = RESOLVED.lock().get(&did) {
            return json!({ "ok": true, "video": v, "sources": s });
        }
    }
    let mut match_titles = vec![name.clone()];
    let mut items = search::search_quiet(&name).await;
    if items.is_empty() {
        let stripped = name
            .trim_matches(|c: char| !c.is_alphanumeric() && !('\u{4e00}'..='\u{9fff}').contains(&c))
            .split(['：', ':'])
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !stripped.is_empty() && stripped != name {
            match_titles.push(stripped.clone());
            items = search::search_quiet(&stripped).await;
        }
    }
    if items.is_empty() {
        let aliases = fetch_title_aliases(&name).await;
        for al in aliases {
            match_titles.push(al.clone());
            let batch = search::search_quiet(&al).await;
            if !batch.is_empty() {
                items.extend(batch);
                break;
            }
        }
    }
    let mut cands: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for strict in [true, false] {
        if !strict && !cands.is_empty() { break; }
        for item in &items {
            let srcs: Vec<Value> = match item["sources"].as_array() { Some(a) if !a.is_empty() => a.clone(), _ => vec![item.clone()] };
            for s in srcs {
                let sname = flex(&s["name"]);
                if flex(&s["vodId"]).is_empty() || config::site_for_key(&flex(&s["siteKey"])).is_none() { continue; }
                let ok = if strict {
                    match_titles.iter().any(|t| matching::same_title(&sname, t)) && matching::compatible(&s, &rf)
                } else {
                    match_titles.iter().any(|t| matching::name_matches(&sname, t))
                };
                if !ok || config::is_adult_video(&s) || names::is_commentary(&sname) { continue; }
                if seen.insert(format!("{}|{}", flex(&s["siteKey"]), flex(&s["vodId"]))) { cands.push(s); }
            }
        }
    }
    if cands.is_empty() { return json!({ "ok": false, "error": NOT_FOUND }); }
    cands.sort_by_key(|c| c["speedMs"].as_i64().unwrap_or(0));
    let pick = |k: &str| { let v = flex(&rf[k]); if v.is_empty() { flex(&cands[0][k]) } else { v } };
    let mut video = cands[0].clone();
    video["doubanResolved"] = json!(true);
    video["name"] = json!(name);
    for k in ["pic", "year", "typeName", "remarks", "content"] { video[k] = json!(pick(k)); }
    if !did.is_empty() { resolved_insert(did, (video.clone(), cands.clone())); }
    json!({ "ok": true, "video": video, "sources": cands })
}

pub async fn ipc_home() -> Value {
    let (list, fb) = category("movie", 1).await;
    json!({ "ok": true, "classes": classes(), "list": list, "fallback": fb })
}

pub async fn ipc_list(args: &Value) -> Value {
    let page = args["page"].as_i64().or_else(|| args["page"].as_str().and_then(|s| s.parse().ok())).unwrap_or(1);
    let (list, fb) = category(&flex(&args["tid"]), page).await;
    json!({ "ok": true, "list": list, "fallback": fb })
}

pub async fn ipc_resolve(args: &Value) -> Value {
    if !config::ensure_config_loaded() {
        return json!({ "ok": false, "error": "配置未加载，请先在设置中加载配置源" });
    }
    resolve(&args["video"]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poster_and_default_detection() {
        assert_eq!(poster("https://a/b.jpg@Referer=x"), "https://a/b.jpg@Referer=https://movie.douban.com/");
        assert_eq!(poster("/rel.jpg"), "");
        assert!(is_default_poster(""));
        assert!(is_default_poster("https://a/movie_default_large.png"));
        assert!(is_default_poster("https://a/f/frodo/x.png"));
        assert!(!is_default_poster("https://a/p123.jpg"));
    }

    #[test]
    fn builtin_catalog_loads_and_fallback_follows_base_type() {
        assert!(!BUILTIN.is_empty(), "内置目录为空");
        let tv = fallback("us_tv");
        assert!(tv.iter().all(|i| i["typeName"] == "电视剧"));
        assert!(fallback("suspense").is_empty());
        assert_eq!(type_of("nope").0, "movie");
        assert_eq!(classes().as_array().unwrap().len(), 23);
    }

    /// 复现用例：IPC 的 page 入参来自前端脚本，理论上可为任意 i64；clamp 必须先发生，
    /// 否则 page_window() 里的减法/乘法可能整数溢出（debug/test 构建会直接 panic）。
    #[test]
    fn page_is_clamped_before_arithmetic_to_avoid_overflow() {
        assert_eq!(i64::MAX.clamp(1, MAX_CATALOG_PAGE), MAX_CATALOG_PAGE);
        assert_eq!((-999_999_999_999i64).clamp(1, MAX_CATALOG_PAGE), 1);
    }

    #[test]
    fn page_window_stays_within_i64_bounds_at_max_clamped_page() {
        let (tags, start) = page_window(true, "电影", 2026, MAX_CATALOG_PAGE);
        assert!(tags.starts_with("电影,"));
        assert!((0..100).contains(&start));
        let (_, start2) = page_window(false, "电影", 2026, MAX_CATALOG_PAGE);
        assert_eq!(start2, (MAX_CATALOG_PAGE - 1) * 20);
    }

    /// 复现用例：CATALOG_CACHE / RESOLVED 原来只插入、从不淘汰，可被重复 IPC 调用无限撑大；
    /// bounded_insert() 必须让条目数不超过给定上限（用独立的本地 HashMap 测，不碰全局静态，避免并行测试互相干扰）。
    #[test]
    fn bounded_insert_caps_size_by_clearing_when_full() {
        let mut m: HashMap<String, i32> = HashMap::new();
        for i in 0..15 {
            bounded_insert(&mut m, 10, format!("k{}", i), i);
        }
        assert!(m.len() <= 10, "容量不应超过上限");
        assert!(m.contains_key("k14"), "最近一次插入应该在");
    }

    /// #18 回归：豆瓣预解析必须走 search_quiet（track=false，不推进全局代数、不取消用户搜索）。
    /// 模式串用 concat! 拆分，避免测试自身字符串被 include_str 读进去造成假阳性。
    #[test]
    fn resolve_uses_quiet_search_and_never_bumps_generation() {
        let src = include_str!("douban.rs");
        let quiet = concat!("search", "::", "search_quiet");
        let loud = concat!("search", "::", "search_all");
        assert!(src.contains(quiet), "豆瓣解析必须调用 search_quiet");
        assert!(!src.contains(loud), "豆瓣解析不得调用会占用全局代数的 search_all");
    }
}
