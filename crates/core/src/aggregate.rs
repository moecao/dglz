//! 聚合首页与分类列表。对应 main.js 的 aggregateSections / aggregateCategorySection / aggregateCategory /
//! aggregateQuickHome / aggregateHome 及其纯函数。搜索与详情聚合尚未迁移。

use crate::{cms, config, config::Site, names};
use futures_util::stream::{FuturesUnordered, StreamExt};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Section {
    pub type_id: String,
    pub type_name: String,
    /// (siteKey, typeId)
    pub sources: Vec<(String, String)>,
}

struct Cache {
    signature: String,
    full: Option<Vec<Section>>,
    quick: Option<Arc<Mutex<Vec<Section>>>>,
    pages: HashMap<String, Vec<Value>>,
}

static CACHE: Lazy<Mutex<Cache>> = Lazy::new(|| Mutex::new(Cache { signature: String::new(), full: None, quick: None, pages: HashMap::new() }));

/// #19：翻页缓存容量上限。前端反复翻页会让 pages HashMap 无限增长；缓存内容可随时重算，
/// 超限时整体清空是安全的（比 detail.rs 的逐条 retain 更简单，且不会留下半新旧数据）。
const PAGES_CACHE_MAX: usize = 128;

fn pages_cache_put(pages: &mut HashMap<String, Vec<Value>>, key: String, value: Vec<Value>) {
    if pages.len() >= PAGES_CACHE_MAX {
        pages.clear();
    }
    pages.insert(key, value);
}

fn re(p: &str) -> Regex {
    crate::logx::re(p)
}

static R_MOVIE: Lazy<Regex> = Lazy::new(|| re(r"^(电影|電影|电影片|電影區|电影区)$"));
static R_TV: Lazy<Regex> = Lazy::new(|| re(r"^(电视剧|電視劇|连续剧|連續劇|电视连续剧|電視連續劇|剧集|劇集)$"));
static R_VARIETY: Lazy<Regex> = Lazy::new(|| re(r"^(综艺|綜藝|综艺片|綜藝片|综艺节目|綜藝節目|综艺频道|綜藝頻道)$"));
static R_ANIME: Lazy<Regex> = Lazy::new(|| re(r"^(动漫|動漫|动漫片|動漫片|动画|動畫|动画片|動畫片)$"));
static R_DOC: Lazy<Regex> = Lazy::new(|| re(r"^(纪录片|記錄片|记录片|紀錄片|记录|紀錄)$"));
static R_WS: Lazy<Regex> = Lazy::new(|| re(r"\s+"));
// 「电视剧」子类别名（数据驱动：只改名称归一，来源仍取各站点自己的分类 id）
static R_SUB_HK: Lazy<Regex> = Lazy::new(|| re(r"(?i)^(港剧|港劇|香港剧|香港劇|港产剧|港產劇|香港电视剧|香港電視劇|tvb剧|tvb|港澳剧|港澳劇|港澳电视剧|港澳電視劇|港剧区|港劇區)$"));
static R_SUB_CN: Lazy<Regex> = Lazy::new(|| re(r"^(国产剧|國產劇|国产电视剧|國產電視劇|大陆剧|大陸劇|内地剧|內地劇)$"));
static R_SUB_KR: Lazy<Regex> = Lazy::new(|| re(r"^(韩剧|韓劇|韩国剧|韓國劇|韩国电视剧|韓國電視劇)$"));
static R_SUB_JP: Lazy<Regex> = Lazy::new(|| re(r"^(日剧|日劇|日本剧|日本劇|日本电视剧|日本電視劇)$"));
static R_SUB_US: Lazy<Regex> = Lazy::new(|| re(r"^(美剧|美劇|美国剧|美國劇|美国电视剧|美國電視劇)$"));
static R_SUB_TW: Lazy<Regex> = Lazy::new(|| re(r"^(台剧|台劇|台湾剧|台灣劇|台湾电视剧|台灣電視劇)$"));

/// 「电视剧」二级分类的固定展示顺序：港剧强制第一
pub const TV_SUB_ORDER: [&str; 10] = ["港剧", "国产剧", "韩剧", "日剧", "欧美剧", "美剧", "台剧", "港台剧", "泰剧", "海外剧"];

pub fn is_tv_sub(name: &str) -> bool {
    TV_SUB_ORDER.contains(&name.trim())
}

const BASE_SECTION_NAMES: [&str; 9] = ["电影", "電影", "电影片", "电视剧", "電視劇", "连续剧", "連續劇", "剧集", "劇集"];
const PRESET_SECTION_ORDER: [&str; 19] = [
    "电影", "电视剧", "4K电影", "4K电视剧", "综艺", "动漫", "纪录片", "动作片", "喜剧片", "爱情片", "科幻片", "恐怖片",
    "剧情片", "战争片", "国产剧", "欧美剧", "日韩剧", "港台剧", "海外剧",
];
const UHD_TV_NAME: &str = "4K电视剧";

// ------------------------------------------------------------ 纯函数

pub fn class_key(name: &str) -> String {
    R_WS.replace_all(name.trim(), " ").to_lowercase()
}

pub fn canonical_section_name(name: &str) -> String {
    let t = name.trim();
    if R_MOVIE.is_match(t) { return "电影".into(); }
    if R_TV.is_match(t) { return "电视剧".into(); }
    if R_VARIETY.is_match(t) { return "综艺".into(); }
    if R_ANIME.is_match(t) { return "动漫".into(); }
    if R_DOC.is_match(t) { return "纪录片".into(); }
    if R_SUB_HK.is_match(t) { return "港剧".into(); }
    if R_SUB_CN.is_match(t) { return "国产剧".into(); }
    if R_SUB_KR.is_match(t) { return "韩剧".into(); }
    if R_SUB_JP.is_match(t) { return "日剧".into(); }
    if R_SUB_US.is_match(t) { return "美剧".into(); }
    if R_SUB_TW.is_match(t) { return "台剧".into(); }
    t.to_string()
}

pub fn is_base_section(name: &str) -> bool {
    BASE_SECTION_NAMES.contains(&name.trim())
}

/// 兜底分支用：名称命中基础分类，或 tid 为 CMS 约定数字基础分类（1=电影、2=剧集）；
/// 名称退化为 tid（查不到真实分类名）时按 tid 判定。
fn is_base_like(name: &str, tid: &str) -> bool {
    if is_base_section(name) { return true; }
    let t = tid.trim();
    let n = name.trim();
    if t == "1" && (R_MOVIE.is_match(n) || n == t) { return true; }
    if t == "2" && (R_TV.is_match(n) || n == t) { return true; }
    false
}

/// #17：把「优先分类（父分类）」与「叶子分类」交错排列，保证前 N 个探测目标里一定含叶子分类。
/// 泛型实现便于纯函数测试，不依赖网络或 cms::Class。
fn interleave_preferred_leaves<T>(preferred: Vec<T>, leaves: Vec<T>) -> Vec<T> {
    let mut a = preferred.into_iter();
    let mut b = leaves.into_iter();
    let mut out = Vec::new();
    loop {
        let mut pushed = false;
        if let Some(x) = a.next() { out.push(x); pushed = true; }
        if let Some(x) = b.next() { out.push(x); pushed = true; }
        if !pushed { break; }
    }
    out
}

fn sv(v: &Value) -> String {
    v.as_str().map(|s| s.to_string()).unwrap_or_default()
}

pub fn valid_aggregate_video(v: &Value) -> bool {
    let pic_full = sv(&v["pic"]);
    let pic = pic_full.split("@Referer=").next().unwrap_or("").trim().to_string();
    let lower = pic.to_lowercase();
    !sv(&v["vodId"]).is_empty()
        && !sv(&v["name"]).is_empty()
        && (lower.starts_with("http://") || lower.starts_with("https://"))
        && !pic.contains("movie_default")
        && !pic.contains("/f/frodo/")
        && !config::is_adult_video(v)
        && !names::is_commentary(&sv(&v["name"]))
}

pub fn prioritize_sections(sections: &[Section]) -> Vec<Section> {
    // 预设项间隔 100，给「电视剧」子类留出紧随其后的 101.. 位置（港剧第一）
    let rank = |name: &str| -> i32 {
        if let Some(j) = TV_SUB_ORDER.iter().position(|p| *p == name.trim()) {
            return 100 + 1 + j as i32;
        }
        if let Some(i) = PRESET_SECTION_ORDER.iter().position(|p| *p == name.trim()) {
            return i as i32 * 100;
        }
        if names::is_sensitive_category(name) { 90000 } else { 10000 }
    };
    let mut v: Vec<(usize, Section)> = sections.iter().cloned().enumerate().collect();
    v.sort_by_key(|(i, s)| (rank(&s.type_name), *i)); // 稳定：同级保持原顺序
    v.into_iter().map(|(_, s)| s).collect()
}

pub fn preferred_section(sections: &[Section]) -> Option<&Section> {
    sections.iter().find(|s| s.type_name == "电影")
        .or_else(|| sections.iter().find(|s| s.type_name == "电视剧"))
        .or_else(|| sections.iter().find(|s| s.type_name.contains("电影")))
        .or_else(|| sections.iter().find(|s| s.type_name.contains("电视剧") || s.type_name.contains("剧集")))
        .or_else(|| sections.first())
}

fn is_uhd_site_key(key: &str) -> bool {
    key.starts_with("syc_uhd_")
}

fn is_tv_leaf_section_name(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() || t.contains("动漫") || t.contains("动画") || t.contains("動畫") { return false; }
    if t.starts_with("4K") || t.starts_with("4k") { return false; }
    (t.ends_with('剧') || t.ends_with('劇')) && !R_TV.is_match(t)
}

/// 由内置 4K 源的剧集叶子分类合成「4K电视剧」
pub fn augment_uhd_tv(mut list: Vec<Section>) -> Vec<Section> {
    if list.iter().any(|s| s.type_name == UHD_TV_NAME) { return list; }
    let mut sources: Vec<(String, String)> = Vec::new();
    for s in &list {
        if !is_tv_leaf_section_name(&s.type_name) { continue; }
        for src in &s.sources {
            if is_uhd_site_key(&src.0) && !sources.contains(src) {
                sources.push(src.clone());
            }
        }
    }
    if sources.is_empty() { return list; }
    list.push(Section { type_id: UHD_TV_NAME.into(), type_name: UHD_TV_NAME.into(), sources });
    list
}

fn adult_filter_enabled() -> bool {
    config::is_adult_filter_enabled()
}

fn signature(sites: &[Site]) -> String {
    let af = if adult_filter_enabled() { "1" } else { "0" };
    format!("af={}\n{}", af, sites.iter().map(|s| format!("{}|{}", s.key, s.api)).collect::<Vec<_>>().join("\n"))
}

fn sections_json(list: &[Section]) -> Value {
    Value::Array(list.iter().map(|s| {
        if is_tv_sub(&s.type_name) { json!({ "typeId": s.type_id, "typeName": s.type_name, "parent": "电视剧" }) }
        else { json!({ "typeId": s.type_id, "typeName": s.type_name }) }
    }).collect())
}

// ------------------------------------------------------------ 完整目录

fn sort_healthy_sites(sites: Vec<Site>) -> Vec<Site> {
    let mut active: Vec<Site> = sites
        .iter()
        .filter(|s| !config::is_site_in_cooldown(&s.key))
        .cloned()
        .collect();
    if active.is_empty() {
        active = sites;
    }
    active.sort_by_key(|s| config::site_latency_score(&s.key));
    active
}

fn sections_cache_path() -> std::path::PathBuf {
    crate::state::cache_root_dir().join("aggregate_sections_v1.json")
}

fn read_sections_disk_cache(sig: &str) -> Option<Vec<Section>> {
    let raw = std::fs::read_to_string(sections_cache_path()).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    if v["signature"].as_str() != Some(sig) { return None; }
    let ts = v["savedAt"].as_u64().unwrap_or(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if now.saturating_sub(ts) > 1800 { return None; }
    let arr = v["sections"].as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let type_id = item["type_id"].as_str()?.to_string();
        let type_name = item["type_name"].as_str()?.to_string();
        let sources = item["sources"]
            .as_array()?
            .iter()
            .filter_map(|p| {
                let a = p.as_array()?;
                Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string()))
            })
            .collect();
        out.push(Section { type_id, type_name, sources });
    }
    if out.is_empty() { None } else { Some(out) }
}

fn write_sections_disk_cache(sig: &str, secs: &[Section]) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let arr: Vec<Value> = secs.iter().map(|s| json!({
        "type_id": s.type_id,
        "type_name": s.type_name,
        "sources": s.sources,
    })).collect();
    let payload = json!({ "signature": sig, "savedAt": now, "sections": arr });
    let _ = std::fs::write(sections_cache_path(), payload.to_string());
}

async fn discover(sites: &[Site]) -> Vec<Section> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Section> = HashMap::new();
    let mut ordered = sort_healthy_sites(sites.to_vec());
    if ordered.len() > 48 {
        ordered.truncate(48);
    }
    // 滑动窗口并发探测前 48 个最快健康站点 + 3.5s 总上限，避免百源模式下慢站点拖慢首次聚合
    let deadline = tokio::time::Instant::now() + Duration::from_millis(3500);
    let mut pending = FuturesUnordered::new();
    let mut it = ordered.into_iter();
    async fn probe_one(site: Site) -> (Site, Result<cms::Parsed, String>) {
        let t0 = Instant::now();
        let r = cms::home(&site, 3).await;
        let ms = t0.elapsed().as_millis() as u64;
        config::record_site_health(&site.key, r.is_ok(), ms);
        (site, r)
    }
    for site in it.by_ref().take(24) {
        pending.push(probe_one(site));
    }
    loop {
        let next_res = match tokio::time::timeout_at(deadline, pending.next()).await {
            Ok(Some(res)) => res,
            _ => break,
        };
        if let Some(site) = it.next() {
            pending.push(probe_one(site));
        }
        let (site, r) = next_res;
        let home = match r { Ok(h) => h, Err(_) => continue };
        for c in &home.classes {
            let name = canonical_section_name(&c.type_name);
            let tid = c.type_id.trim().to_string();
            let key = class_key(&name);
            if key.is_empty() || tid.is_empty() { continue; }
            if adult_filter_enabled() && names::is_sensitive_category(&name) { continue; }
            let sec = map.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                Section { type_id: name.clone(), type_name: name.clone(), sources: vec![] }
            });
            let pair = (site.key.clone(), tid);
            if !sec.sources.contains(&pair) { sec.sources.push(pair); }
        }
    }
    augment_uhd_tv(order.into_iter().filter_map(|k| map.remove(&k)).collect())
}

/// 站点集合变化时清空缓存；返回完整目录（并发重复调用可能重复扫描，结果一致）
pub async fn sections() -> Result<Vec<Section>, String> {
    let sites = config::current_sites();
    if sites.is_empty() { return Err("没有可用站点".into()); }
    let sig = signature(&sites);
    {
        let mut c = CACHE.lock();
        if c.signature != sig {
            c.signature = sig.clone();
            c.full = None;
            c.quick = None;
            c.pages.clear();
        } else if let Some(f) = &c.full {
            return Ok(f.clone());
        }
    }
    if let Some(disk_secs) = read_sections_disk_cache(&sig) {
        let mut c = CACHE.lock();
        if c.signature == sig && c.full.is_none() {
            c.full = Some(disk_secs.clone());
        }
        return Ok(disk_secs);
    }
    let result = discover(&sites).await;
    if result.is_empty() { return Err("聚合配置源没有返回可用分类".into()); }
    write_sections_disk_cache(&sig, &result);
    {
        let mut c = CACHE.lock();
        if c.signature == sig && c.full.is_none() {
            c.full = Some(result.clone());
        }
    }
    Ok(result)
}

// ------------------------------------------------------------ 分类列表

pub async fn category_section(section: &Section, page: i64, timeout_ms: u64) -> Vec<Value> {
    let page_num = page.max(1);
    let sites = config::current_sites();
    let source_key = section.sources.iter().map(|(k, t)| format!("{}:{}", k, t)).collect::<Vec<_>>().join(",");
    let cache_key = format!("{}|{}|{}|{}", signature(&sites), section.type_id, page_num, source_key);
    if let Some(hit) = CACHE.lock().pages.get(&cache_key) { return hit.clone(); }
    let site_map: HashMap<String, Site> = sites.into_iter().map(|s| (s.key.clone(), s)).collect();
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let hk_section = names::is_hk_text(&section.type_name);
    let (mut list, mut loose): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
    let mut active_srcs: Vec<(String, String)> = section.sources.iter().filter(|src| !config::is_site_in_cooldown(&src.0)).cloned().collect();
    if active_srcs.is_empty() {
        active_srcs = section.sources.clone();
    }
    active_srcs.sort_by_key(|src| config::site_latency_score(&src.0));
    let limited: Vec<(String, String)> = active_srcs.into_iter().take(24).collect();
    let mut seen_idx: HashMap<String, usize> = HashMap::new();
    let mut loose_idx: HashMap<String, usize> = HashMap::new();
    let mut pending = FuturesUnordered::new();
    let mut it = limited.into_iter();
    let spawn_cat = |src: (String, String)| {
        let site = site_map.get(&src.0).cloned();
        let tid = src.1;
        let name = section.type_name.clone();
        async move {
            let site = match site { Some(s) => s, None => return (vec![], vec![]) };
            let t0 = Instant::now();
            let res = cms::list(&site, &tid, page_num, 3).await;
            config::record_site_health(&site.key, res.is_ok(), t0.elapsed().as_millis() as u64);
            match res {
                Ok(r) => {
                    let valid: Vec<Value> = r.list.into_iter().filter(valid_aggregate_video).collect();
                    let strict = valid.iter().filter(|v| names::matches_aggregate_category(v, &name)).cloned().collect::<Vec<_>>();
                    (strict, valid)
                }
                Err(_) => (vec![], vec![]),
            }
        }
    };
    for src in it.by_ref().take(16) {
        pending.push(spawn_cat(src));
    }
    let deadline_tok = tokio::time::Instant::from_std(deadline);
    loop {
        let (strict, all) = match tokio::time::timeout_at(deadline_tok, pending.next()).await {
            Ok(Some(res)) => res,
            _ => break,
        };
        if let Some(src) = it.next() {
            pending.push(spawn_cat(src));
        }
        let insert_dedup = |target: &mut Vec<Value>, seen_map: &mut HashMap<String, usize>, v: Value| {
            if hk_section && names::is_mandarin_only(&v) {
                return;
            }
            let key = names::aggregate_video_key(&v);
            if let Some(&idx) = seen_map.get(&key) {
                if hk_section && !names::has_cantonese(&target[idx]) && names::has_cantonese(&v) {
                    target[idx] = v;
                }
            } else {
                seen_map.insert(key, target.len());
                target.push(v);
            }
        };
        for v in strict {
            insert_dedup(&mut list, &mut seen_idx, v);
        }
        for v in all {
            insert_dedup(&mut loose, &mut loose_idx, v);
        }
        if list.len() >= 18 { break; }
    }
    // 电影分类不用剧集兜底；其余基础分类不足 6 条时用同类目宽松结果补到 30
    let movie_section = R_MOVIE.is_match(&section.type_name);
    if !movie_section && is_base_section(&section.type_name) && list.len() < 6 {
        let mut merged: HashSet<String> = list.iter().map(names::aggregate_video_key).collect();
        for v in loose {
            if hk_section && names::is_mandarin_only(&v) { continue; }
            let key = names::aggregate_video_key(&v);
            if key.is_empty() || !merged.insert(key) { continue; }
            list.push(v);
            if list.len() >= 30 { break; }
        }
    }
    if hk_section {
        list.sort_by_key(|v| if names::has_cantonese(v) { 0u8 } else { 1u8 });
    }
    // 首屏快路径：只命中内存/磁盘封面缓存，不打网络；缺失封面交给后台补齐
    crate::pan::enrich_covers_fast(&mut list);
    // 空结果可能只是源暂时超时，不缓存；#19：用容量受限的写入防止翻页缓存无界增长
    if !list.is_empty() {
        let cached = list.clone();
        pages_cache_put(&mut CACHE.lock().pages, cache_key, list.clone());
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(async move { crate::pan::enrich_covers_bg(cached).await; });
        }
    }
    log::info!("[aggCatSection] {} sources={} list={}", section.type_name, section.sources.len(), list.len());
    list
}

pub async fn category(tid: &str, page: i64) -> Result<Vec<Value>, String> {
    let quick = CACHE.lock().quick.clone();
    let cached_full = CACHE.lock().full.clone();
    let secs: Vec<Section> = match (cached_full, &quick) {
        (Some(f), _) => f,
        (None, Some(q)) => q.lock().clone(),
        (None, None) => sections().await?,
    };
    let section = secs.iter().find(|s| s.type_id == tid).cloned();
    let mut list = match &section { Some(s) => category_section(s, page, 3500).await, None => vec![] };
    if list.len() < 6 {
        let full = sections().await?;
        if let Some(fs) = full.iter().find(|s| s.type_id == tid) {
            if section.as_ref().map(|s| fs.sources.len() > s.sources.len()).unwrap_or(true) {
                let retried = category_section(fs, page, 3500).await;
                if retried.len() > list.len() { list = retried; }
            }
        }
    }
    if list.len() < 6 {
        if let Some(q) = &quick {
            let qs = q.lock().clone();
            if let Some(qsec) = qs.iter().find(|s| s.type_id == tid) {
                if !qsec.sources.is_empty() {
                    let full = sections().await?;
                    let type_name = full.iter().find(|s| s.type_id == tid).map(|s| s.type_name.clone()).unwrap_or_else(|| tid.to_string());
                    let mut merged = section.as_ref().map(|s| s.sources.clone()).unwrap_or_default();
                    for src in &qsec.sources { if !merged.contains(src) { merged.push(src.clone()); } }
                    let retried = category_section(&Section { type_id: tid.into(), type_name, sources: merged }, page, 3500).await;
                    if retried.len() > list.len() { list = retried; }
                }
            }
        }
    }
    // 父分类（电影/电视剧）在不少站点是空的：用同类型子分类的来源补数据
    let kind = names::aggregate_base_kind(tid, "");
    let base_name = section.as_ref().map(|s| s.type_name.as_str()).unwrap_or(tid);
    if list.len() < 6 && kind != 0 && is_base_like(base_name, tid) {
        let full = sections().await?;
        let mut srcs: Vec<(String, String)> = Vec::new();
        for sec in full.iter() {
            let n = &sec.type_name;
            if sec.type_id == tid || names::aggregate_base_kind(n, "") != kind { continue; }
            if n.starts_with("4K") || names::is_sensitive_category(n) || ["预告", "伦理", "解说", "三级"].iter().any(|w| n.contains(w)) { continue; }
            for src in &sec.sources { if !srcs.contains(src) && srcs.len() < 24 { srcs.push(src.clone()); } }
        }
        if !srcs.is_empty() {
            let retried = category_section(&Section { type_id: tid.into(), type_name: tid.into(), sources: srcs }, page, 4000).await;
            if retried.len() > list.len() { list = retried; }
        }
    }
    Ok(list)
}

// ------------------------------------------------------------ 首屏

type Pools = Arc<Mutex<Vec<Section>>>; // [电影, 电视剧]
type Probe = Option<(&'static str, Vec<Value>)>;

/// 持有本轮 quick_home() 所有探测任务的取消把手；无论函数从哪个分支返回（命中结果、
/// 用完所有波次、还是出错），Drop 时都会 abort 所有还没完成的任务——避免外层放弃一个
/// 探测任务后，它仍在后台跑到自己的 20s 兜底上限才自然结束（见 ISSUES #12）。
/// probe() 内部的 pools/series_fallback 两把 parking_lot 锁都只在同步代码块里临时持有，
/// 从不跨 await 点，所以 abort 不会留下被锁死的锁或撕裂的中间状态。
struct ProbeGuard(Vec<tokio::task::AbortHandle>);

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        for h in &self.0 {
            h.abort();
        }
    }
}

async fn probe(site: Site, pools: Pools, series_fallback: Arc<Mutex<Option<Vec<Value>>>>) -> Probe {
    let t0 = Instant::now();
    let home = match cms::home(&site, 3).await {
        Ok(h) => {
            config::record_site_health(&site.key, true, t0.elapsed().as_millis() as u64);
            h
        }
        Err(_) => {
            config::record_site_health(&site.key, false, t0.elapsed().as_millis() as u64);
            return None;
        }
    };
    for (idx, kind) in ["电影", "电视剧"].into_iter().enumerate() {
        let kind_num = if idx == 0 { 1 } else { 2 };
        let cands: Vec<&cms::Class> = home.classes.iter()
            .filter(|c| names::aggregate_base_kind(&c.type_name, &c.type_id) == kind_num && !c.type_id.trim().is_empty())
            .collect();
        if cands.is_empty() { continue; }
        let num_tid = if idx == 0 { "1" } else { "2" };
        // #17 回退叶子分类：把「父分类(canonical/tid)」与「叶子分类(动作片/喜剧片等)」分成两组后
        // 交错排列，确保下面 take(4) 的探测窗口里一定有叶子分类——否则某源电影父分类多于 4 个
        // 且都返回空时，有数据的叶子分类永远轮不到，首屏必失败（#17 的核心场景）。
        // 保留原有优先级：canonical 同名 > 数字 tid > 其余。
        let mut preferred: Vec<&cms::Class> = Vec::new();
        let mut leaves: Vec<&cms::Class> = Vec::new();
        for c in cands.iter() {
            if canonical_section_name(&c.type_name) == kind && !preferred.iter().any(|o| o.type_id == c.type_id) { preferred.push(*c); }
        }
        for c in cands.iter() {
            if c.type_id.trim() == num_tid && !preferred.iter().any(|o| o.type_id == c.type_id) { preferred.push(*c); }
        }
        for c in cands.iter() {
            if !preferred.iter().any(|o| o.type_id == c.type_id) && !leaves.iter().any(|o| o.type_id == c.type_id) { leaves.push(*c); }
        }
        let ordered: Vec<&cms::Class> = interleave_preferred_leaves(preferred, leaves);
        let mut hit: Option<(String, Vec<Value>)> = None;
        for cls in ordered.into_iter().take(4) {
            let t = cls.type_id.trim().to_string();
            let t_list = Instant::now();
            let r = match cms::list(&site, &t, 1, 3).await {
                Ok(r) => {
                    config::record_site_health(&site.key, true, t_list.elapsed().as_millis() as u64);
                    r
                }
                Err(_) => {
                    config::record_site_health(&site.key, false, t_list.elapsed().as_millis() as u64);
                    continue;
                }
            };
            let mut seen = HashSet::new();
            let l: Vec<Value> = r.list.into_iter()
                .filter(|v| valid_aggregate_video(v) && names::matches_aggregate_category(v, kind))
                .filter(|v| seen.insert(names::aggregate_video_key(v)))
                .collect();
            log::info!("[probe] {} {} #{} matched={}", site.key, kind, t, l.len());
            if l.len() >= 6 { hit = Some((t, l)); break; }
            if !l.is_empty() && hit.as_ref().map(|h| l.len() > h.1.len()).unwrap_or(true) { hit = Some((t, l)); }
        }
        let (tid, list) = match hit { Some(h) => h, None => continue };
        {
            let mut p = pools.lock();
            let pair = (site.key.clone(), tid.clone());
            if !p[idx].sources.contains(&pair) { p[idx].sources.push(pair); }
        }
        if idx == 0 { return Some(("电影", list)); }
        let mut fb = series_fallback.lock();
        if fb.is_none() { *fb = Some(list); }
    }
    None
}

pub async fn quick_home() -> Result<Value, String> {
    let sites = sort_healthy_sites(config::current_sites());
    if sites.is_empty() { return Err("没有可用站点".into()); }
    let pools: Pools = Arc::new(Mutex::new(vec![
        Section { type_id: "电影".into(), type_name: "电影".into(), sources: vec![] },
        Section { type_id: "电视剧".into(), type_name: "电视剧".into(), sources: vec![] },
    ]));
    let fallback: Arc<Mutex<Option<Vec<Value>>>> = Arc::new(Mutex::new(None));
    // 分波探测：按站点健康度/延迟排序，第 1 波前 8 个健康站点，每波限时 3 秒、单任务上限 8 秒。
    let mut movie_win: Option<Vec<Value>> = None;
    let mut rest = sites.into_iter();
    let mut guard = ProbeGuard(Vec::new());
    for (wave, size) in [8usize, 12, 12].into_iter().enumerate() {
        if wave >= 2 { break; }
        let batch: Vec<Site> = rest.by_ref().take(size).collect();
        if batch.is_empty() { break; }
        if wave > 0 && fallback.lock().is_some() { break; }
        let mut tasks: FuturesUnordered<tokio::task::JoinHandle<Probe>> = FuturesUnordered::new();
        for s in batch {
            let (p, f) = (pools.clone(), fallback.clone());
            let handle = tokio::spawn(async move { tokio::time::timeout(Duration::from_secs(8), probe(s, p, f)).await.unwrap_or(None) });
            guard.0.push(handle.abort_handle());
            tasks.push(handle);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            match tokio::time::timeout_at(deadline, tasks.next()).await {
                Ok(Some(Ok(Some(("电影", list))))) => {
                    let cur = movie_win.get_or_insert_with(Vec::new);
                    for item in list {
                        let k = names::aggregate_video_key(&item);
                        if !cur.iter().any(|x| names::aggregate_video_key(x) == k) {
                            cur.push(item);
                        }
                    }
                    if cur.len() >= 12 { break; }
                }
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => break,
            }
        }
        if movie_win.as_ref().map(|v| v.len() >= 12).unwrap_or(false) { break; }
    }
    // 不管上面是命中电影、用完所有波次、还是中途出错，都在这里统一 abort 掉所有还没完成的
    // 探测任务——它们不会再发起新的 HTTP 请求，而不是继续在后台跑到自己的 20s 上限。
    drop(guard);
    let (kind, mut list) = match (movie_win, fallback.lock().clone()) {
        (Some(l), _) => ("电影", l),
        (None, Some(l)) => ("电视剧", l),
        _ => return Err("首批配置源没有可用的电影/电视剧封面".into()),
    };
    crate::pan::enrich_covers_fast(&mut list);
    CACHE.lock().quick = Some(pools);
    Ok(json!({
        "classes": [{ "typeId": "电影", "typeName": "电影" }, { "typeId": "电视剧", "typeName": "电视剧" }],
        "tid": kind, "list": list, "emptyIds": []
    }))
}

pub async fn home() -> Result<Value, String> {
    let secs = sections().await?;
    let preferred = preferred_section(&secs).map(|s| s.type_id.clone()).unwrap_or_default();
    Ok(json!({ "classes": sections_json(&prioritize_sections(&secs)), "tid": preferred, "list": [], "emptyIds": [] }))
}

// ------------------------------------------------------------ IPC

fn with_ok(r: Result<Value, String>) -> Value {
    match r {
        Ok(mut v) => { v["ok"] = json!(true); v }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

fn home_disk_cache_path(kind: &str) -> std::path::PathBuf {
    crate::state::cache_root_dir().join(format!("home_{}_cache.json", kind))
}

fn read_home_disk_cache(kind: &str, sig: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(home_disk_cache_path(kind)).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    if !sig.is_empty() && v["_sig"].as_str().unwrap_or("") != sig {
        return None;
    }
    let has_data = v["list"].as_array().map(|a| !a.is_empty()).unwrap_or(false)
        || v["classes"].as_array().map(|a| !a.is_empty()).unwrap_or(false);
    if has_data {
        let mut out = v;
        if let Some(obj) = out.as_object_mut() {
            obj.remove("_sig");
        }
        Some(out)
    } else {
        None
    }
}

fn write_home_disk_cache(kind: &str, sig: &str, val: &Value) {
    if !val["ok"].as_bool().unwrap_or(false) {
        return;
    }
    let mut stored = val.clone();
    stored["_sig"] = json!(sig);
    let _ = std::fs::write(home_disk_cache_path(kind), stored.to_string());
}

pub async fn ipc_home() -> Value {
    if !config::ensure_config_loaded() { return json!({ "ok": false, "error": "配置未加载" }); }
    let sig = signature(&config::current_sites());
    if let Some(cached) = read_home_disk_cache("full", &sig) {
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            let sig_c = sig.clone();
            h.spawn(async move {
                let fresh = with_ok(home().await);
                write_home_disk_cache("full", &sig_c, &fresh);
            });
        }
        return cached;
    }
    let fresh = with_ok(home().await);
    write_home_disk_cache("full", &sig, &fresh);
    fresh
}

pub async fn ipc_quick_home() -> Value {
    if !config::ensure_config_loaded() { return json!({ "ok": false, "error": "配置未加载" }); }
    let sig = signature(&config::current_sites());
    if let Some(cached) = read_home_disk_cache("quick", &sig) {
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            let sig_c = sig.clone();
            h.spawn(async move {
                let fresh = with_ok(quick_home().await);
                write_home_disk_cache("quick", &sig_c, &fresh);
            });
        }
        // 命中磁盘缓存秒开：缺失封面后台补齐，不阻塞首屏
        if let Some(list) = cached["list"].as_array().cloned() {
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(async move { crate::pan::enrich_covers_bg(list).await; });
            }
        }
        return cached;
    }
    let fresh = with_ok(quick_home().await);
    write_home_disk_cache("quick", &sig, &fresh);
    fresh
}

pub async fn ipc_list(args: &Value) -> Value {
    if !config::ensure_config_loaded() { return json!({ "ok": false, "error": "配置未加载" }); }
    let tid = match &args["tid"] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() };
    let page = args["page"].as_i64().or_else(|| args["page"].as_str().and_then(|s| s.parse().ok())).unwrap_or(1);
    match category(&tid, page).await {
        Ok(list) => json!({ "ok": true, "list": list }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sec(name: &str, srcs: &[(&str, &str)]) -> Section {
        Section { type_id: name.into(), type_name: name.into(), sources: srcs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }
    }

    #[test]
    fn canonical_names_merge_variants() {
        assert_eq!(canonical_section_name(" 电影片 "), "电影");
        assert_eq!(canonical_section_name("連續劇"), "电视剧");
        assert_eq!(canonical_section_name("动画片"), "动漫");
        assert_eq!(canonical_section_name("动作片"), "动作片");
        assert_eq!(class_key("  A   B "), "a b");
        for a in ["香港剧", "港產劇", "TVB", "香港电视剧", "港剧", "港澳剧", "港澳劇", " 港澳剧 "] { assert_eq!(canonical_section_name(a), "港剧", "{}", a); }
        assert_eq!(canonical_section_name("韓劇"), "韩剧");
        assert_eq!(canonical_section_name("国产电视剧"), "国产剧");
        // 港剧排在电视剧之后、4K电影之前，且在其它子类之前
        let secs = vec![sec("4K电影", &[]), sec("韩剧", &[]), sec("综艺", &[]), sec("港剧", &[]), sec("电视剧", &[]), sec("电影", &[]), sec("国产剧", &[])];
        let names: Vec<String> = prioritize_sections(&secs).into_iter().map(|s| s.type_name).collect();
        assert_eq!(names, ["电影", "电视剧", "港剧", "国产剧", "韩剧", "4K电影", "综艺"]);
        let j = sections_json(&[sec("港剧", &[]), sec("综艺", &[])]);
        assert_eq!(j[0]["parent"], "电视剧");
        assert!(j[1].get("parent").is_none());
    }

    /// #17 回归：父分类与叶子分类交错后，前 4 个（probe 的 take(4) 窗口）必须含叶子分类，
    /// 否则电影父分类多于 4 个且都返回空时首屏必失败。
    #[test]
    fn preferred_and_leaf_sections_are_interleaved() {
        let out = interleave_preferred_leaves(vec!["p1", "p2", "p3", "p4", "p5"], vec!["l1", "l2", "l3"]);
        assert_eq!(out, vec!["p1", "l1", "p2", "l2", "p3", "l3", "p4", "p5"]);
        // 前 4 个里必须有叶子分类
        assert!(out[..4].iter().any(|x| x.starts_with('l')));
        // 一方为空时退化为另一方
        assert_eq!(interleave_preferred_leaves(vec![1, 2], vec![]), vec![1, 2]);
        assert_eq!(interleave_preferred_leaves(vec![], vec![3, 4]), vec![3, 4]);
    }

    #[test]
    fn prioritize_is_stable_and_pushes_sensitive_last() {
        let secs = vec![sec("福利视频", &[]), sec("某自定义", &[]), sec("综艺", &[]), sec("电影", &[]), sec("另一自定义", &[])];
        let names: Vec<_> = prioritize_sections(&secs).into_iter().map(|s| s.type_name).collect();
        assert_eq!(names, vec!["电影", "综艺", "某自定义", "另一自定义", "福利视频"]);
    }

    #[test]
    fn preferred_section_order() {
        let secs = vec![sec("综艺", &[]), sec("国产电视剧", &[]), sec("4K电影", &[])];
        assert_eq!(preferred_section(&secs).unwrap().type_name, "4K电影");
        assert_eq!(preferred_section(&[sec("综艺", &[])]).unwrap().type_name, "综艺");
        assert!(preferred_section(&[]).is_none());
    }

    #[test]
    fn uhd_tv_section_is_synthesized_from_uhd_leaf_sections() {
        let secs = vec![
            sec("国产剧", &[("syc_uhd_a", "13"), ("other", "13")]),
            sec("欧美剧", &[("syc_uhd_a", "14")]),
            sec("电视剧", &[("syc_uhd_b", "2")]),
            sec("动漫剧", &[("syc_uhd_c", "9")]),
        ];
        let out = augment_uhd_tv(secs.clone());
        let uhd = out.iter().find(|s| s.type_name == "4K电视剧").unwrap();
        assert_eq!(uhd.sources.len(), 2);
        assert!(uhd.sources.iter().all(|(k, _)| k == "syc_uhd_a"));
        assert_eq!(augment_uhd_tv(out.clone()).len(), out.len());
        assert_eq!(augment_uhd_tv(vec![sec("国产剧", &[("x", "1")])]).len(), 1);
    }

    #[test]
    fn aggregate_video_validity() {
        let ok = json!({"vodId":"1","name":"流浪地球","pic":"https://a/b.jpg@Referer=x"});
        assert!(valid_aggregate_video(&ok));
        assert!(!valid_aggregate_video(&json!({"vodId":"1","name":"x","pic":""})));
        assert!(!valid_aggregate_video(&json!({"vodId":"1","name":"x","pic":"https://a/movie_default.png"})));
        assert!(!valid_aggregate_video(&json!({"vodId":"1","name":"某电影解说","pic":"https://a/b.jpg"})));
    }

    #[test]
    fn base_section_names() {
        assert!(is_base_section(" 电视剧 "));
        assert!(!is_base_section("动作片"));
    }

    /// #19 回归：反复翻页写入缓存不得无界增长，超限后整体清空并保留最新一条。
    #[test]
    fn pages_cache_is_bounded() {
        let mut pages: HashMap<String, Vec<Value>> = HashMap::new();
        // 写满上限
        for i in 0..PAGES_CACHE_MAX {
            pages_cache_put(&mut pages, format!("key{}", i), vec![json!({"i": i})]);
        }
        assert_eq!(pages.len(), PAGES_CACHE_MAX);
        // 再写一条触发清空：只剩最新一条
        pages_cache_put(&mut pages, "latest".into(), vec![json!({"i": "latest"})]);
        assert_eq!(pages.len(), 1);
        assert!(pages.contains_key("latest"), "应保留最新写入的条目");
    }

    #[tokio::test]
    #[ignore]
    async fn live_quick_home_and_category() {
        let r = crate::config::load_config(true, None).await;
        println!("config: {}", r);
        let q = quick_home().await;
        println!("quick_home: {:?}", q.as_ref().map(|v| (v["tid"].clone(), v["list"].as_array().map(|a| a.len()))));
        let c = category("电影", 1).await;
        println!("category: {:?}", c.as_ref().map(|l| l.len()));
        assert!(q.is_ok() || c.is_ok(), "全部失败");
    }

    #[tokio::test]
    #[ignore]
    async fn diag_first_sites() {
        let _ = crate::config::load_config(true, None).await;
        for site in crate::config::current_sites().into_iter().take(6) {
            match cms::home(&site, 8).await {
                Err(e) => println!("DIAG {} home ERR {}", site.key, e),
                Ok(h) => {
                    let cls: Vec<String> = h.classes.iter().take(6).map(|c| format!("{}#{}", c.type_name, c.type_id)).collect();
                    println!("DIAG {} home ok list={} classes={} {:?}", site.key, h.list.len(), h.classes.len(), cls);
                    for c in h.classes.iter().filter(|c| names::aggregate_base_kind(&c.type_name, &c.type_id) == 1).take(2) {
                        match cms::list(&site, &c.type_id, 1, 8).await {
                            Err(e) => println!("DIAG   list {}#{} ERR {}", c.type_name, c.type_id, e),
                            Ok(r) => {
                                let valid = r.list.iter().filter(|v| valid_aggregate_video(v)).count();
                                let pic = r.list.first().map(|v| v["pic"].as_str().unwrap_or("").to_string()).unwrap_or_default();
                                println!("DIAG   list {}#{} raw={} valid={} pic0={}", c.type_name, c.type_id, r.list.len(), valid, pic);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// ISSUES #12 的取消能力集成测试：起一个真实的本地 mock CMS 服务器，验证
/// quick_home() 放弃一个探测任务后，该任务确实停止向服务器发请求，而不是在
/// 后台悄悄跑到自己的 20s 兜底上限。
#[cfg(test)]
mod cancel_tests {
    use super::*;
    use axum::{extract::{Query, State}, routing::get, Json, Router};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc as StdArc;
    use std::time::Duration as StdDuration;

    #[derive(Default)]
    struct MockCounters {
        /// list 请求（带 ac 参数）命中服务器的次数——用于确认请求真的发出去了。
        hits: AtomicUsize,
        /// 服务器端那次慢响应真正跑完（睡眠结束并返回数据）的次数。
        completed: AtomicUsize,
    }

    async fn mock_handler(State(state): State<StdArc<MockCounters>>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
        if !q.contains_key("ac") {
            // cms::home()：立即返回一个「电影」分类，让 probe() 走到 list 这一步。
            return Json(json!({ "class": [{ "type_id": "1", "type_name": "电影" }], "list": [] }));
        }
        // cms::list()：模拟一个还在处理中的慢请求。
        state.hits.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(StdDuration::from_millis(1500)).await;
        state.completed.fetch_add(1, Ordering::SeqCst);
        Json(json!({ "list": [{ "vod_id": "1", "vod_name": "示例", "vod_pic": "https://x/p.jpg" }] }))
    }

    /// 绑定 127.0.0.1:0（随机空闲端口），返回 mock 服务器的 api 地址与共享计数器。
    async fn spawn_mock_server() -> (String, StdArc<MockCounters>) {
        let counters = StdArc::new(MockCounters::default());
        let app = Router::new().route("/api.php", get(mock_handler)).with_state(counters.clone());
        let std_l = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口失败");
        std_l.set_nonblocking(true).expect("设置非阻塞失败");
        let port = std_l.local_addr().expect("读取端口失败").port();
        let listener = tokio::net::TcpListener::from_std(std_l).expect("转换 tokio listener 失败");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://127.0.0.1:{}/api.php", port), counters)
    }

    fn mock_site(api: &str) -> Site {
        Site { key: "mock".into(), name: "mock".into(), title: "mock".into(), api: api.to_string(), searchable: 1 }
    }

    fn fresh_pools() -> Pools {
        Arc::new(Mutex::new(vec![
            Section { type_id: "电影".into(), type_name: "电影".into(), sources: vec![] },
            Section { type_id: "电视剧".into(), type_name: "电视剧".into(), sources: vec![] },
        ]))
    }

    /// 复现用例：quick_home() 放弃一个探测任务（这里直接复现 ProbeGuard 的 abort 路径）后，
    /// 该任务必须真正停止发请求——探测刚把 list 请求发到服务器（hits==1）就立刻 abort，
    /// 等够服务器那次慢响应原本需要的时长后，completed 必须仍为 0：证明请求被真正中断，
    /// 而不是在后台悄悄跑完。
    #[tokio::test]
    async fn aborting_probe_task_stops_in_flight_request_before_server_completes_it() {
        let _allow = crate::http::allow_local_mock_in_tests();
        let (api, counters) = spawn_mock_server().await;
        let site = mock_site(&api);
        let fallback: Arc<Mutex<Option<Vec<Value>>>> = Arc::new(Mutex::new(None));
        let handle = tokio::spawn(probe(site, fresh_pools(), fallback));
        let abort_handle = handle.abort_handle();

        // 等到请求确实已经发到服务器再 abort，否则测不出“请求被中断”，只测出“任务还没来得及发请求”。
        for _ in 0..50 {
            if counters.hits.load(Ordering::SeqCst) >= 1 { break; }
            tokio::time::sleep(StdDuration::from_millis(20)).await;
        }
        assert_eq!(counters.hits.load(Ordering::SeqCst), 1, "list 请求应已发到 mock 服务器");

        abort_handle.abort();
        let result = handle.await;
        assert!(result.is_err() && result.unwrap_err().is_cancelled(), "任务应被标记为已取消");

        tokio::time::sleep(StdDuration::from_millis(1800)).await;
        assert_eq!(counters.completed.load(Ordering::SeqCst), 0, "被 abort 的请求不应该跑到自然完成");
    }

    /// 对照组：同样的慢请求如果不 abort，1.5s 后会正常完成——证明上一个测试里 completed
    /// 始终为 0 是因为 abort 真的掐断了请求，而不是 mock 服务器本来就从不响应。
    #[tokio::test]
    async fn without_aborting_the_same_slow_request_completes_normally() {
        let _allow = crate::http::allow_local_mock_in_tests();
        let (api, counters) = spawn_mock_server().await;
        let site = mock_site(&api);
        let fallback: Arc<Mutex<Option<Vec<Value>>>> = Arc::new(Mutex::new(None));
        let _ = probe(site, fresh_pools(), fallback).await;
        assert_eq!(counters.completed.load(Ordering::SeqCst), 1, "未被取消的请求应该正常跑完");
    }
}
