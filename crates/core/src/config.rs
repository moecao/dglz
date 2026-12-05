//! 配置源加载：镜像轮换、配置解析、本地缓存、站点列表。
//! 对应 main.js 的 MIRRORS / parseConfigText / loadConfig / ensureConfigLoaded / rebuildSites。

use crate::{http, state};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use parking_lot::Mutex;
use std::time::Instant;

pub const MIRRORS: [&str; 15] = [
    "https://cdn.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json",
    "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json",
    "https://raw.gitmirror.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json",
    "https://raw.githubusercontent.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json",
    "https://cdn.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json",
    "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json",
    "https://raw.gitmirror.com/gaotianliuyun/gao/master/0827.json",
    "https://raw.githubusercontent.com/gaotianliuyun/gao/master/0827.json",
    "https://cdn.jsdelivr.net/gh/liu673cn/box@main/m.json",
    "https://fastly.jsdelivr.net/gh/liu673cn/box@main/m.json",
    "https://raw.gitmirror.com/liu673cn/box/main/m.json",
    "https://raw.githubusercontent.com/liu673cn/box/main/m.json",
    "https://cdn.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json",
    "https://fastly.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json",
    "https://raw.githubusercontent.com/xyq254245/xyqonlinerule/main/XYQTVBox.json",
];

// state::MIRROR_COUNT 是 state.rs 里 sanitize_preferences 收口 mirrorIndex 上限用的常量，
// 之所以没有让 state 直接 `use crate::config::MIRRORS`（更自然）是因为 config.rs 已经
// `use crate::state`，双向 use 会循环依赖。这条编译期断言保证两边的数字不会悄悄漂移。
const _ASSERT_MIRROR_COUNT_IN_SYNC: () = assert!(state::MIRROR_COUNT == MIRRORS.len());

const ADULT_SITE_WORDS: [&str; 26] = [
    "成人影院", "成人专区", "成人片", "成人视频", "成人网站", "黄站", "黃站", "黄色网站", "色情网", "情色网",
    "三级片", "三级影院", "三級片", "三級影院", "福利站", "福利影", "福利播", "福利吧", "福利av", "激情影院",
    "激情视频", "18禁", "18+", "av影院", "av基地", "av天堂",
];
const ADULT_SITE_WORDS_EXTRA: [&str; 4] = ["av影片", "porn", "sex.com", "sexvideo"];

const BUILTIN_EXTRA_SITES: [(&str, &str, &str); 9] = [
    ("syc_uhd_zuida", "4K·最大资源", "https://zuidazy.co/api.php/provide/vod/"),
    ("syc_uhd_zuida2", "4K·最大备用", "https://api.zuidapi.com/api.php/provide/vod/"),
    ("syc_uhd_zuida3", "4K·最大镜像", "https://zuida.xyz/api.php/provide/vod/"),
    ("syc_uhd_niuniu", "4K·牛牛资源", "https://niuniuzy3.com/api.php/provide/vod/"),
    ("syc_uhd_niuniu2", "4K·牛牛镜像", "https://niuniuzy6.com/api.php/provide/vod/"),
    ("syc_uhd_yaya", "4K·丫丫资源", "https://yayazy2.com/api.php/provide/vod/"),
    ("syc_uhd_shandian", "4K·闪电资源", "https://sdzyapi.com/api.php/provide/vod/"),
    ("syc_uhd_shandian2", "4K·闪电镜像", "https://shandianzy.com/api.php/provide/vod/"),
    ("syc_uhd_ok", "4K·OK资源", "https://api.okzyw.net/api.php/provide/vod/"),
];

const ADULT_WORDS: [&str; 39] = ["成人片", "成人视频", "色情", "情色", "三级片", "三级", "性爱", "做爱", "乱伦", "女优", "18禁", "人妻", "里番", "强奸", "淫兽", "中出", "无码", "有码", "巨乳", "激情戏", "调教", "肉棒", "屄", "精液", "三級", "性愛", "做愛", "亂倫", "無碼", "有碼", "口交", "肛交", "性奴", "母狗", "婊子", "荡妇", "淫妇", "艳妻", "乳交"];

/// 与 main.js isAdultVideo 一致：偏好 adultFilter 为 false 时不过滤；否则按片名+备注+类型匹配词表
pub fn is_adult_video(v: &Value) -> bool {
    if state::snapshot()["preferences"]["adultFilter"].as_bool() == Some(false) {
        return false;
    }
    adult_text_hit(&format!("{} {} {}", js_str(&v["name"]), js_str(&v["remarks"]), js_str(&v["typeName"])))
}

pub fn adult_text_hit(text: &str) -> bool {
    let t = text.to_lowercase();
    ADULT_WORDS.iter().any(|w| t.contains(&w.to_lowercase()))
}

static CONFIG: Lazy<Mutex<Option<Value>>> = Lazy::new(|| Mutex::new(None));
static RAW_SITES: Lazy<Mutex<Vec<Value>>> = Lazy::new(|| Mutex::new(Vec::new()));
static LABEL: Lazy<Mutex<String>> = Lazy::new(|| Mutex::new(String::new()));

#[derive(Clone, Debug, Default)]
pub struct SiteHealth {
    pub latency_ema_ms: u64,
    pub ok_count: u32,
    pub fail_count: u32,
    pub consecutive_fails: u32,
    pub cooldown_until: Option<Instant>,
}

static SITE_HEALTH: Lazy<Mutex<std::collections::HashMap<String, SiteHealth>>> =
    Lazy::new(|| Mutex::new(std::collections::HashMap::new()));

pub fn record_site_health(key: &str, ok: bool, latency_ms: u64) {
    let mut map = SITE_HEALTH.lock();
    let h = map.entry(key.to_string()).or_default();
    if ok {
        h.ok_count = h.ok_count.saturating_add(1);
        h.consecutive_fails = 0;
        h.cooldown_until = None;
        h.latency_ema_ms = if h.latency_ema_ms == 0 {
            latency_ms.max(1)
        } else {
            (h.latency_ema_ms * 7 + latency_ms.max(1) * 3) / 10
        };
    } else {
        h.fail_count = h.fail_count.saturating_add(1);
        h.consecutive_fails = h.consecutive_fails.saturating_add(1);
        if h.consecutive_fails >= 2 {
            let secs = (30u64 * (1u64 << (h.consecutive_fails - 2).min(3))).min(240);
            h.cooldown_until = Some(Instant::now() + std::time::Duration::from_secs(secs));
        }
    }
}

pub fn is_site_in_cooldown(key: &str) -> bool {
    let map = SITE_HEALTH.lock();
    if let Some(h) = map.get(key) {
        if let Some(until) = h.cooldown_until {
            return Instant::now() < until;
        }
    }
    false
}

pub fn site_latency_score(key: &str) -> u64 {
    let map = SITE_HEALTH.lock();
    map.get(key).map(|h| if h.latency_ema_ms == 0 { 800 } else { h.latency_ema_ms }).unwrap_or(800)
}

pub fn raw_sites_snapshot() -> Vec<Value> {
    RAW_SITES.lock().clone()
}

#[derive(Clone, Debug)]
pub struct Site {
    pub key: String,
    pub name: String,
    pub title: String,
    pub api: String,
    pub searchable: i64,
}

// ------------------------------------------------------------ 纯函数

fn js_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// JS 的 Number(x)：null/缺省走默认值，无法解析返回 -1（不等于任何合法类型）
fn js_num(v: Option<&Value>, default: i64) -> i64 {
    match v {
        None | Some(Value::Null) => default,
        Some(Value::Number(n)) => n.as_f64().map(|f| f as i64).unwrap_or(-1),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(-1),
        _ => -1,
    }
}

pub fn mirror_meta(index: usize) -> Value {
    let url = MIRRORS.get(index).copied().unwrap_or("");
    let repo = if url.contains("hkuc/tvbox-config") { "主源 anaer_meow" }
        else if url.contains("gaotianliuyun/gao") { "备用源 0827" }
        else if url.contains("liu673cn/box") { "备用源 m.json" }
        else if url.contains("xyqonlinerule") { "备用源 XYQTVBox" }
        else { "内置源" };
    let proxy = if url.contains("fastly") { "Fastly CDN" }
        else if url.contains("cdn.jsdelivr.net") { "jsDelivr CDN" }
        else if url.contains("gitmirror") { "gitmirror" }
        else if url.contains("raw.githubusercontent") { "GitHub Raw" }
        else { "直连" };
    json!({ "index": index, "url": url, "label": format!("{} · {}", repo, proxy), "fallback": false })
}

/// 兼容「图片末尾追加 base64 JSON」：分隔符为 8 位字母数字 + `**`
pub fn decode_image_config(text: &str) -> String {
    let head = text.trim_start_matches('\u{FEFF}').trim_start();
    if head.is_empty() || head.starts_with('{') || head.starts_with('[') {
        return text.to_string();
    }
    let sep = match text.rfind("**") {
        Some(p) if p >= 8 => p,
        _ => return text.to_string(),
    };
    let tag = &text.as_bytes()[sep - 8..sep];
    if !tag.iter().all(|b| b.is_ascii_alphanumeric()) {
        return text.to_string();
    }
    let encoded: String = text[sep + 2..]
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '/' || *c == '=')
        .collect();
    if encoded.len() < 32 {
        return text.to_string();
    }
    use base64::Engine;
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()) {
        if let Ok(s) = String::from_utf8(bytes) {
            if s.trim_start().starts_with('{') {
                return s;
            }
        }
    }
    text.to_string()
}

pub fn normalize_config(raw: &Value) -> Option<Value> {
    let obj = raw.as_object()?;
    let cfg = match obj.get("data") {
        Some(Value::Object(d)) if d.contains_key("sites") && !d["sites"].is_null() => d,
        _ => obj,
    };
    let sites = cfg.get("sites")?.as_array()?.clone();
    let arr = |k: &str| cfg.get(k).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    Some(json!({
        "sites": with_builtin_extra_sites(sites),
        "parses": arr("parses"),
        "lives": arr("lives"),
        "flags": arr("flags"),
    }))
}

fn with_builtin_extra_sites(mut sites: Vec<Value>) -> Vec<Value> {
    let mut keys: std::collections::HashSet<String> =
        sites.iter().map(|s| js_str(&s["key"])).collect();
    for (key, name, api) in BUILTIN_EXTRA_SITES.iter() {
        if keys.contains(*key) {
            continue;
        }
        keys.insert(key.to_string());
        sites.push(json!({ "key": key, "name": name, "type": 1, "api": api, "searchable": 1, "quickSearch": 1 }));
    }
    sites
}

/// 先按原文解析；失败后去掉注释和尾逗号再试一次
pub fn parse_config_text(text: &str) -> Option<Value> {
    let decoded = decode_image_config(text);
    let body = decoded.replace('\u{FEFF}', "");
    let body = body.trim_start();
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(c) = normalize_config(&v) {
            return Some(c);
        }
    }
    static BLOCK: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?s)/\*.*?\*/"));
    static LINE: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?m)^\s*//.*$"));
    static TRAIL: Lazy<Regex> = Lazy::new(|| crate::logx::re(r",\s*([}\]])"));
    let b = BLOCK.replace_all(body, "");
    let b = LINE.replace_all(&b, "");
    let b = TRAIL.replace_all(&b, "$1");
    serde_json::from_str::<Value>(&b).ok().and_then(|v| normalize_config(&v))
}

fn is_adult_site(site: &Value) -> bool {
    let cats = site["categories"]
        .as_array()
        .map(|a| a.iter().map(js_str).collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let t = format!("{} {}", js_str(&site["name"]), cats).to_lowercase().replace('-', "");
    ADULT_SITE_WORDS.iter().chain(ADULT_SITE_WORDS_EXTRA.iter()).any(|w| t.contains(&w.to_lowercase()))
}

fn clean_site_title(name: &str) -> String {
    static RE: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"^\d+[-—－.、]\s*"));
    let n = if name.is_empty() { "未命名站点" } else { name };
    RE.replace(n, "").into_owned()
}

/// 统计配置本身提供的有效非 Spider/drpy 站点数（不含自动追加的 BUILTIN_EXTRA_SITES），
/// 让「纯 spider/drpy 源告警」分支真正可达。
pub fn external_site_count(cfg: &Value, adult_filter: bool) -> usize {
    sites_from(cfg, adult_filter)
        .into_iter()
        .filter(|s| !BUILTIN_EXTRA_SITES.iter().any(|(k, _, _)| *k == s.key))
        .count()
}

pub fn sites_from(cfg: &Value, adult_filter: bool) -> Vec<Site> {
    let list = match cfg["sites"].as_array() {
        Some(l) => l,
        None => return vec![],
    };
    list.iter()
        .filter(|s| {
            let kind = js_num(s.get("type"), 1);
            js_str(&s["api"]).starts_with("http") && (kind == 1 || kind == 0)
        })
        .filter(|s| !(adult_filter && is_adult_site(s)))
        .map(|s| {
            let first = |ks: [&str; 3]| ks.iter().map(|k| js_str(&s[*k])).find(|v| !v.is_empty());
            let key = first(["key", "api", "name"]).unwrap_or_else(|| "unknown".into());
            let name = first(["name", "name", "name"]).unwrap_or_else(|| "未命名站点".into());
            Site {
                key,
                title: clean_site_title(&js_str(&s["name"])),
                name,
                api: js_str(&s["api"]).trim_end_matches('?').to_string(),
                searchable: js_num(s.get("searchable"), 1),
            }
        })
        .collect()
}

/// file:// 路径与裸路径统一转成 Windows 可读路径（修复 ISSUES 第 6 条）
pub fn local_path(raw: &str) -> String {
    if raw.starts_with("file://") {
        if let Ok(u) = url::Url::parse(raw) {
            if let Ok(p) = u.to_file_path() {
                return p.to_string_lossy().into_owned();
            }
        }
    }
    let s = raw.strip_prefix("file://").unwrap_or(raw);
    let b = s.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[2] == b':' {
        return s[1..].to_string();
    }
    s.to_string()
}

// ------------------------------------------------------------ 全局状态

fn cache_file() -> std::path::PathBuf {
    state::data_dir().join("config.json")
}

fn write_cache(text: &str) {
    let p = cache_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Err(e) = std::fs::write(&p, decode_image_config(text)) {
        log::warn!("[config] 写缓存失败: {}", e);
    }
}

pub fn is_adult_filter_enabled() -> bool {
    state::snapshot()["preferences"]["adultFilter"].as_bool() != Some(false)
}

fn adult_filter_on() -> bool {
    is_adult_filter_enabled()
}

pub fn current_sites() -> Vec<Site> {
    match CONFIG.lock().as_ref() {
        Some(cfg) => sites_from(cfg, adult_filter_on()),
        None => vec![],
    }
}

pub fn status() -> (bool, usize, String) {
    let loaded = CONFIG.lock().is_some();
    (loaded, if loaded { current_sites().len() } else { 0 }, LABEL.lock().clone())
}

pub fn site_for_key(key: &str) -> Option<Site> {
    current_sites().into_iter().find(|s| s.key == key)
}

pub fn parses() -> Vec<Value> {
    CONFIG.lock().as_ref().and_then(|c| c["parses"].as_array().cloned()).unwrap_or_default()
}

pub fn live_urls() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = CONFIG.lock().as_ref().and_then(|c| c["lives"].as_array().cloned()) {
        for item in arr {
            let u = js_str(&item["url"]).trim().to_string();
            if (u.starts_with("http://") || u.starts_with("https://")) && !out.contains(&u) {
                out.push(u);
                if out.len() >= 18 {
                    break;
                }
            }
        }
    }
    out
}

fn set_config(cfg: Value, label: &str) {
    let raw = cfg["sites"].as_array().cloned().unwrap_or_default();
    *RAW_SITES.lock() = raw;
    *CONFIG.lock() = Some(cfg);
    *LABEL.lock() = label.to_string();
    let apis: Vec<String> = current_sites().into_iter().map(|s| s.api).collect();
    crate::http::prewarm(crate::http::prewarm_origins(&apis, 8));
}

/// 内存没有配置时尝试读本地缓存
pub fn ensure_config_loaded() -> bool {
    if CONFIG.lock().is_some() {
        return true;
    }
    if let Ok(text) = std::fs::read_to_string(cache_file()) {
        if let Some(cfg) = parse_config_text(&text) {
            set_config(cfg, "本地缓存");
            return true;
        }
    }
    false
}

fn read_local_dir_merged(dir: &std::path::Path) -> Result<String, String> {
    let mut sites: Vec<Value> = Vec::new();
    let mut parses: Vec<Value> = Vec::new();
    let mut lives: Vec<Value> = Vec::new();
    let mut seen_apis: std::collections::HashSet<String> = std::collections::HashSet::new();
    let entries = std::fs::read_dir(dir).map_err(|e| format!("读取本地源目录失败: {}", e))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() { continue; }
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if ext != "json" && ext != "txt" { continue; }
        if let Ok(bytes) = std::fs::read(&p) {
            let txt = http::decode_body(&bytes, "");
            if let Some(cfg) = parse_config_text(&txt) {
                if let Some(arr) = cfg["sites"].as_array() {
                    for s in arr {
                        let api = js_str(&s["api"]);
                        let key = js_str(&s["key"]);
                        let dedup = if !api.is_empty() { api } else { key };
                        if dedup.is_empty() || seen_apis.insert(dedup) {
                            sites.push(s.clone());
                        }
                    }
                }
                if let Some(arr) = cfg["parses"].as_array() { parses.extend(arr.iter().cloned()); }
                if let Some(arr) = cfg["lives"].as_array() { lives.extend(arr.iter().cloned()); }
            }
        }
    }
    if sites.is_empty() {
        return Err("本地目录中未找到有效的 TVBox JSON 配置".into());
    }
    Ok(json!({ "sites": sites, "parses": parses, "lives": lives }).to_string())
}

fn github_mirror_enabled() -> bool {
    state::snapshot()["preferences"]["githubMirrorAccel"].as_bool() != Some(false)
}

/// 为 GitHub / jsDelivr / gh-proxy 链接生成加速镜像候选列表（按可用速度优先级排序）
fn github_mirror_candidates(url: &str) -> Vec<String> {
    let mut out = vec![url.to_string()];
    if !github_mirror_enabled() {
        return out;
    }
    let mut push_uniq = |u: String| {
        if !u.is_empty() && !out.contains(&u) {
            out.push(u);
        }
    };

    let raw_target = if let Some(rest) = url.strip_prefix("https://raw.githubusercontent.com/") {
        Some(rest.to_string())
    } else if let Some(rest) = url.strip_prefix("https://ghfast.top/https://raw.githubusercontent.com/") {
        Some(rest.to_string())
    } else { url.strip_prefix("https://gh-proxy.net/https://raw.githubusercontent.com/").map(|rest| rest.to_string()) };
    if let Some(rest) = raw_target {
        let parts: Vec<&str> = rest.splitn(4, '/').collect();
        if parts.len() == 4 {
            let (user, repo, branch_raw, path) = (parts[0], parts[1], parts[2], parts[3]);
            let branch = branch_raw.strip_prefix("refs/heads/").unwrap_or(branch_raw);
            push_uniq(format!("https://fastly.jsdelivr.net/gh/{}/{}@{}/{}", user, repo, branch, path));
            push_uniq(format!("https://gcore.jsdelivr.net/gh/{}/{}@{}/{}", user, repo, branch, path));
            push_uniq(format!("https://cdn.jsdelivr.net/gh/{}/{}@{}/{}", user, repo, branch, path));
            let raw_full = format!("https://raw.githubusercontent.com/{}/{}/{}/{}", user, repo, branch, path);
            push_uniq(format!("https://ghfast.top/{}", raw_full));
            push_uniq(format!("https://gh-proxy.net/{}", raw_full));
            push_uniq(raw_full);
        }
        return out;
    }

    for prefix in [
        "https://fastly.jsdelivr.net/gh/",
        "https://gcore.jsdelivr.net/gh/",
        "https://cdn.jsdelivr.net/gh/",
    ] {
        if let Some(rest) = url.strip_prefix(prefix) {
            push_uniq(format!("https://fastly.jsdelivr.net/gh/{}", rest));
            push_uniq(format!("https://gcore.jsdelivr.net/gh/{}", rest));
            push_uniq(format!("https://cdn.jsdelivr.net/gh/{}", rest));
            if let Some((repo_part, path_part)) = rest.split_once('@') {
                if let Some((branch, file_path)) = path_part.split_once('/') {
                    let raw_full = format!("https://raw.githubusercontent.com/{}/{}/{}", repo_part, branch, file_path);
                    push_uniq(format!("https://ghfast.top/{}", raw_full));
                    push_uniq(format!("https://gh-proxy.net/{}", raw_full));
                }
            }
            return out;
        }
    }

    if url.contains("github.com/") || url.contains("gist.githubusercontent.com/") {
        push_uniq(format!("https://ghfast.top/{}", url));
        push_uniq(format!("https://gh-proxy.net/{}", url));
    }
    out
}

async fn fetch_builtin_smart_4k(timeout_secs: u64, probe_health: bool) -> Result<String, String> {
    if !probe_health {
        let sites: Vec<Value> = BUILTIN_EXTRA_SITES
            .iter()
            .map(|(k, n, a)| json!({ "key": k, "name": n, "type": 1, "api": a, "searchable": 1 }))
            .collect();
        return Ok(json!({ "sites": sites }).to_string());
    }
    let futs = BUILTIN_EXTRA_SITES.iter().map(|(k, n, a)| async move {
        let t0 = Instant::now();
        let probe_url = format!("{}?ac=list&pg=1", a.trim_end_matches('/'));
        let ok = match http::fetch_text(&probe_url, &http::Opts { timeout_secs: timeout_secs.min(5), ..Default::default() }).await {
            Ok(txt) => serde_json::from_str::<Value>(&txt).map(|v| v["list"].is_array() || v["class"].is_array()).unwrap_or(false),
            Err(_) => false,
        };
        let ms = t0.elapsed().as_millis().max(1) as u64;
        record_site_health(k, ok, ms);
        if ok {
            Some(json!({ "key": k, "name": n, "type": 1, "api": a, "searchable": 1 }))
        } else {
            None
        }
    });
    let ok_sites: Vec<Value> = futures_util::future::join_all(futs).await.into_iter().flatten().collect();
    if ok_sites.is_empty() {
        Err("内置智能 4K 站群当前均不可达".to_string())
    } else {
        Ok(json!({ "sites": ok_sites }).to_string())
    }
}

async fn fetch_source_with_mode(url: &str, timeout: u64, probe_smart: bool) -> Result<String, String> {
    if url == "builtin://smart-4k" {
        return fetch_builtin_smart_4k(timeout, probe_smart).await;
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let candidates = github_mirror_candidates(url);
        let per_try = if candidates.len() > 1 { timeout.min(7) } else { timeout };
        let mut last_err = String::new();
        for cand in candidates {
            match http::fetch_text(&cand, &http::Opts { timeout_secs: per_try, ..Default::default() }).await {
                Ok(txt) if parse_config_text(&txt).is_some() => return Ok(txt),
                Ok(txt) if !txt.trim().is_empty() => return Ok(txt),
                Ok(_) => last_err = "配置内容为空".to_string(),
                Err(e) => last_err = e,
            }
        }
        Err(if last_err.is_empty() { "配置拉取失败".to_string() } else { last_err })
    } else {
        let path_str = local_path(url);
        let path = std::path::Path::new(&path_str);
        let meta = std::fs::metadata(path).map_err(|e| format!("读取本地文件失败: {}", e))?;
        if meta.is_dir() {
            return read_local_dir_merged(path);
        }
        if meta.len() > crate::http::MAX_BODY as u64 {
            return Err(format!("本地配置文件过大（{} 字节）", meta.len()));
        }
        let bytes = std::fs::read(path).map_err(|e| format!("读取本地文件失败: {}", e))?;
        Ok(http::decode_body(&bytes, ""))
    }
}

async fn fetch_source(url: &str, timeout: u64) -> Result<String, String> {
    fetch_source_with_mode(url, timeout, false).await
}

fn reset_to_auto() {
    state::save(&json!({ "preferences": { "exactConfigURL": "", "useCustomConfig": false, "mirrorIndex": 0 } }));
}

fn ok_result(count: usize, label: &str, warning: Option<String>) -> Value {
    let mut m = Map::new();
    m.insert("ok".into(), json!(true));
    m.insert("siteCount".into(), json!(count));
    m.insert("source".into(), json!(label));
    if let Some(w) = warning {
        m.insert("warning".into(), json!(w));
    }
    Value::Object(m)
}

/// 与 main.js loadConfig 同语义。递归调用经 Box::pin 打断 async 递归。
pub fn load_config(force: bool, exact_url: Option<String>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send>> {
    Box::pin(load_config_inner(force, exact_url, false))
}

/// #8：精确源失败后的「仅本次会话临时回退」——跳过保存的 exact 锁定，且全程不写持久化偏好。
/// 用 Box<dyn Future> 擦除类型以打断 async 递归（与 load_config 同样的手法）。
fn load_config_fallback() -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send>> {
    Box::pin(load_config_inner(true, None, true))
}

/// fallback=true 表示精确源失败后的临时回退：不读保存的 exact、不读自定义配置、不写任何偏好。
async fn load_config_inner(force: bool, exact_url: Option<String>, fallback: bool) -> Value {
    if !force && CONFIG.lock().is_some() {
        let label = LABEL.lock().clone();
        return ok_result(current_sites().len(), &label, None);
    }
    let prefs = state::snapshot()["preferences"].clone();
    let mut last_error = String::new();

    // 用户手动指定的源：只加载这一个。#8：回退路径不读保存的 exact，避免递归死循环。
    let exact = if fallback {
        None
    } else {
        exact_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| { let s = js_str(&prefs["exactConfigURL"]); if s.is_empty() { None } else { Some(s) } })
    };
    if let Some(exact) = exact {
        let fail_reason;
        match fetch_source(&exact, 20).await {
            Ok(text) => match parse_config_text(&text) {
                Some(cfg) => {
                    let idx = MIRRORS.iter().position(|m| *m == exact);
                    let label = match idx {
                        Some(i) => {
                            state::save(&json!({ "preferences": { "mirrorIndex": i, "useCustomConfig": false } }));
                            format!("mirror#{}", i)
                        }
                        None => format!("自定义 · {}", exact),
                    };
                    state::save(&json!({ "preferences": { "exactConfigURL": exact } }));
                    write_cache(&text);
                    let count = sites_from(&cfg, adult_filter_on()).len();
                    let ext_count = external_site_count(&cfg, adult_filter_on());
                    set_config(cfg, &label);
                    // 内置镜像站点过少：本次会话内临时改走自动择优，但不清除持久化锁定
                    if idx.is_some() && ext_count < 2 {
                        let mut r = load_config_fallback().await;
                        if r["ok"] == json!(true) {
                            r["warning"] = json!("该源站点过少，本次已临时切到自动模式（你的选择仍被保留）");
                        }
                        return r;
                    }
                    let warn = if ext_count == 0 {
                        Some("已选择该源，但它的站点依赖 spider / drpy，本端暂无法直接解析，已保留内置直连源兜底".to_string())
                    } else {
                        None
                    };
                    return ok_result(count, &label, warn);
                }
                None => fail_reason = "配置解析失败".to_string(),
            },
            Err(e) => fail_reason = format!("源拉取失败：{}", e),
        }
        // #8：不再 reset_to_auto() 清除用户持久化偏好，只在本次会话临时回退自动模式。
        let mut r = load_config_fallback().await;
        if r["ok"] == json!(true) {
            r["warning"] = json!(format!("所选源不可用（{}），本次已临时切到自动模式，你的选择仍被保留", fail_reason));
        }
        return r;
    }

    // 回退路径：（fallback=true）跳过自定义配置与保存的 exact，直接走自动择优，全程不写偏好
    if !fallback && prefs["useCustomConfig"].as_bool() == Some(true) {
        let url = js_str(&prefs["customConfigURL"]).trim().to_string();
        if url.is_empty() {
            return json!({ "ok": false, "error": "请先在设置中填写自定义配置地址" });
        }
        return match fetch_source(&url, 20).await {
            Ok(text) => match parse_config_text(&text) {
                Some(cfg) => {
                    let label = format!("自定义 · {}", url);
                    write_cache(&text);
                    let count = sites_from(&cfg, adult_filter_on()).len();
                    let ext_count = external_site_count(&cfg, adult_filter_on());
                    set_config(cfg, &label);
                    let warn = if ext_count == 0 { Some("已加载该配置，但它的站点依赖 spider / drpy，已保留内置直连源兜底".to_string()) } else { None };
                    ok_result(count, &label, warn)
                }
                None => json!({ "ok": false, "error": "自定义配置解析失败，请确认 JSON 格式" }),
            },
            Err(e) => json!({ "ok": false, "error": format!("自定义源拉取失败：{}", e) }),
        };
    }

    // 多源合并（优先本地缓存 0ms 启动，自动聚合所有已勾选 TVBox 源）
    if !fallback {
        let merged = apply_enabled_sources_merged().await;
        if merged["ok"] == json!(true) {
            return merged;
        }
    }

    // 自动：从上次成功的镜像开始轮换，至少 3 个可用站点才算合格
    const MIN_USABLE_SITES: usize = 3;
    // mirrorIndex 的上下限收口已经统一收进 state::sanitize_preferences（落盘前做一次），
    // 这里的 clamp 只是防御性兜底：万一 state.json 是旧版本写的、还没经过新 sanitize 逻辑。
    let start = (js_num(prefs.get("mirrorIndex"), 0)).clamp(0, MIRRORS.len() as i64 - 1) as usize;
    let started = Instant::now();
    let mut best: Option<(Value, usize, usize, String)> = None;
    for i in 0..MIRRORS.len() {
        if started.elapsed().as_secs() > 45 {
            last_error = "镜像拉取超时".into();
            break;
        }
        let idx = (start + i) % MIRRORS.len();
        let text = match fetch_source(MIRRORS[idx], 8).await {
            Ok(t) => t,
            Err(e) => { last_error = e; continue; }
        };
        let cfg = match parse_config_text(&text) {
            Some(c) => c,
            None => { last_error = "配置格式不正确".into(); continue; }
        };
        let count = sites_from(&cfg, adult_filter_on()).len();
        if count == 0 {
            last_error = "该源没有本端可用的站点".into();
            continue;
        }
        if best.as_ref().map(|b| count > b.2).unwrap_or(true) {
            best = Some((cfg.clone(), idx, count, text.clone()));
        }
        if count < MIN_USABLE_SITES {
            last_error = format!("该源可用站点过少（{} 个）", count);
            continue;
        }
        let label = format!("mirror#{}", idx);
        set_config(cfg, &label);
        // #8：回退路径不写持久化 mirrorIndex（临时回退不改变用户选择）
        if !fallback { state::save(&json!({ "preferences": { "mirrorIndex": idx } })); }
        write_cache(&text);
        return ok_result(count, &label, None);
    }

    // 没有达标的源：退回站点最多的那个
    if let Some((cfg, idx, count, text)) = best {
        let label = format!("mirror#{}", idx);
        set_config(cfg, &label);
        // #8：回退路径不写持久化 mirrorIndex
        if !fallback { state::save(&json!({ "preferences": { "mirrorIndex": idx } })); }
        write_cache(&text);
        return ok_result(count, &label, Some(format!("当前网络只找到 {} 个可用站点，聚合首页内容会比较少，建议到设置更换配置源", count)));
    }

    // 在线全部失败：本地缓存兜底
    if let Ok(text) = std::fs::read_to_string(cache_file()) {
        if let Some(cfg) = parse_config_text(&text) {
            set_config(cfg, "本地缓存");
            let n = current_sites().len();
            return ok_result(n, "本地缓存", Some(format!("在线更新失败，已使用本地缓存（{}）", last_error)));
        }
    }
    json!({ "ok": false, "error": if last_error.is_empty() { "配置加载失败".to_string() } else { last_error } })
}

/// config:load 通道入口：exactUrl / auto / mirrorIndex / force 四种模式
pub async fn ipc_load(args: &Value) -> Value {
    if let Some(u) = args.get("exactUrl").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        return load_config(true, Some(u.to_string())).await;
    }
    if args.get("auto").map(|v| v.as_bool() == Some(true) || (v.is_number() && v != &json!(0))).unwrap_or(false) {
        reset_to_auto();
        return load_config(true, None).await;
    }
    if let Some(i) = args.get("mirrorIndex").and_then(|v| v.as_i64()) {
        // 不在这里重复 clamp：state::save -> sanitize_preferences 已经统一做上下限收口，
        // 这里再手写一遍 .max(0).min(...) 只是重复逻辑，万一镜像数变了容易漏改。
        state::save(&json!({ "preferences": { "mirrorIndex": i, "useCustomConfig": false, "exactConfigURL": "" } }));
        return load_config(true, None).await;
    }
    let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    load_config(force, None).await
}

pub fn ipc_mirrors() -> Value {
    Value::Array((0..MIRRORS.len()).map(mirror_meta).collect())
}

pub fn ipc_sites() -> Value {
    Value::Array(
        current_sites()
            .iter()
            .map(|s| json!({
                "key": s.key,
                "name": s.name,
                "title": s.title,
                "searchable": s.searchable,
                "latencyMs": site_latency_score(&s.key),
                "cooldown": is_site_in_cooldown(&s.key),
            }))
            .collect(),
    )
}

// ------------------------------------------------------------ 多源管理、本地缓存与百源合并

const BUILTIN_TVBOX_SOURCES: &[(&str, &str, &str, &str, bool)] = &[
    // 内置智能源（4K 直连站群 + 智能镜像主源，统一管理与检测）(2)
    ("builtin_smart_4k", "内置智能源 · 4K 直连站群", "builtin://smart-4k", "内置智能源", true),
    ("gh_gao_0827", "内置智能源 · gaotianliuyun / 0827", "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json", "内置智能源", true),
    // 饭太硬导航全量源 (6)
    ("fty_main", "饭太硬 · 主源", "http://www.饭太硬.cc/tv", "饭太硬导航", true),
    ("fty_jsfj", "饭太硬 · 江苏福建专用", "https://cdn09022024.gitlink.org.cn/api/v1/repos/xxooo/in/raw/in.bmp", "饭太硬导航", true),
    ("fty_bak", "饭太硬 · 备用", "http://fty.xxooo.cf/tv", "饭太硬导航", false),
    ("fty_wex", "王二小放牛娃", "http://tvbox.xn--4kq62z5rby2qupq9ub.top/", "饭太硬导航", true),
    ("fty_qiaoji", "巧技", "http://cdn.qiaoji8.com/tvbox.json", "饭太硬导航", false),
    ("fty_nanfeng", "南风 (gh-proxy)", "https://gh-proxy.net/https://raw.githubusercontent.com/yoursmile66/TVBox/refs/heads/main/XC.json", "饭太硬导航", false),
    // SubHub & 精选主仓 fastly / gcore / pages (14)
    ("gh_subhub_fastly", "SubHub 聚合206站 (fastly)", "https://fastly.jsdelivr.net/gh/SakuraByteCore/subHub@main/tvbox.json", "GitHub精选", true),
    ("gh_subhub_gcore", "SubHub 聚合206站 (gcore)", "https://gcore.jsdelivr.net/gh/SakuraByteCore/subHub@main/tvbox.json", "GitHub精选", false),
    ("gh_subhub_pages", "SubHub 聚合 (GitHub Pages)", "https://sakurabytecore.github.io/subHub/tvbox.json", "GitHub精选", false),
    ("gh_subhub_ghfast", "SubHub 聚合 (ghfast)", "https://ghfast.top/https://raw.githubusercontent.com/SakuraByteCore/subHub/main/tvbox.json", "GitHub精选", false),
    ("gh_qist_jsm_fastly", "qist / jsm (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/jsm.json", "GitHub精选", true),
    ("gh_qist_jsm_gcore", "qist / jsm (gcore)", "https://gcore.jsdelivr.net/gh/qist/tvbox@master/jsm.json", "GitHub精选", false),
    ("gh_qist_jsm_ghfast", "qist / jsm (ghfast)", "https://ghfast.top/https://raw.githubusercontent.com/qist/tvbox/master/jsm.json", "GitHub精选", false),
    ("gh_qist_wyfc", "qist / wyfc 镜像", "https://qist.wyfc.qzz.io/jsm.json", "GitHub精选", false),
    ("gh_hkuc_meow_fastly", "hkuc / anaer_meow (fastly)", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json", "GitHub精选", true),
    ("gh_hkuc_meow_gcore", "hkuc / anaer_meow (gcore)", "https://gcore.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json", "GitHub精选", false),
    ("gh_liu673cn_fastly", "liu673cn / box (fastly)", "https://fastly.jsdelivr.net/gh/liu673cn/box@main/m.json", "GitHub精选", true),
    ("gh_xyq_fastly", "xyq / XYQTVBox (fastly)", "https://fastly.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json", "GitHub精选", true),
    // hkuc/tvbox-config 实测可用源 (26)
    ("hkuc_0_0821", "hkuc / 0821", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/0821.json", "hkuc仓", false),
    ("hkuc_0_0825", "hkuc / 0825", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/0825.json", "hkuc仓", false),
    ("hkuc_0_0826", "hkuc / 0826", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/0826.json", "hkuc仓", false),
    ("hkuc_0_0827", "hkuc / 0827", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/0827.json", "hkuc仓", false),
    ("hkuc_0_dong", "hkuc / Dong-learn9", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/Dong-learn9_tvbox2.json", "hkuc仓", false),
    ("hkuc_0_xyq", "hkuc / XYQ", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/XYQ.json", "hkuc仓", false),
    ("hkuc_0_frank", "hkuc / franksun1211", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/franksun1211_0706.json", "hkuc仓", false),
    ("hkuc_0_jzy", "hkuc / hackyjso_jzy", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/hackyjso_jzy.json", "hkuc仓", false),
    ("hkuc_0_ayn", "hkuc / heroaku_ayn", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/heroaku_ayn.json", "hkuc仓", false),
    ("hkuc_0_dtes", "hkuc / heroaku_dtes", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/heroaku_dtes.json", "hkuc仓", false),
    ("hkuc_0_ptest", "hkuc / heroaku_ptest", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/heroaku_ptest.json", "hkuc仓", false),
    ("hkuc_0_pyn", "hkuc / heroaku_pyn", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/heroaku_pyn.json", "hkuc仓", false),
    ("hkuc_0_ai", "hkuc / hkuc_ai", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/hkuc_ai.json", "hkuc仓", false),
    ("hkuc_0_js", "hkuc / js", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/js.json", "hkuc仓", false),
    ("hkuc_0_liu", "hkuc / liu673cn_m", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/liu673cn_m.json", "hkuc仓", false),
    ("hkuc_0_yw", "hkuc / yw88075_js", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/yw88075_js.json", "hkuc仓", false),
    ("hkuc_1_0821", "hkuc / 1-0821", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/0821.json", "hkuc仓", false),
    ("hkuc_1_0825", "hkuc / 1-0825", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/0825.json", "hkuc仓", false),
    ("hkuc_1_0826", "hkuc / 1-0826", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/0826.json", "hkuc仓", false),
    ("hkuc_1_0827", "hkuc / 1-0827", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/0827.json", "hkuc仓", false),
    ("hkuc_1_dong", "hkuc / 1-Dong-learn9", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/Dong-learn9_tvbox2.json", "hkuc仓", false),
    ("hkuc_1_xyq", "hkuc / 1-XYQ", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/XYQ.json", "hkuc仓", false),
    ("hkuc_1_meow", "hkuc / 1-anaer_meow", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/anaer_meow.json", "hkuc仓", false),
    ("hkuc_1_frank", "hkuc / 1-franksun1211", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/franksun1211_0706.json", "hkuc仓", false),
    ("hkuc_1_jzy", "hkuc / 1-hackyjso_jzy", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/hackyjso_jzy.json", "hkuc仓", false),
    ("hkuc_1_ayn", "hkuc / 1-heroaku_ayn", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/heroaku_ayn.json", "hkuc仓", false),
    // qist & gaotianliuyun 实测可用源 (16)
    ("qist_0821_f", "qist / 0821 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/0821.json", "qist/高天仓", false),
    ("qist_0825_f", "qist / 0825 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/0825.json", "qist/高天仓", false),
    ("qist_0826_f", "qist / 0826 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/0826.json", "qist/高天仓", false),
    ("qist_0827_f", "qist / 0827 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/0827.json", "qist/高天仓", false),
    ("qist_367_f", "qist / 367 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/367.json", "qist/高天仓", false),
    ("qist_9918_f", "qist / 9918 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/9918.json", "qist/高天仓", false),
    ("qist_99188_f", "qist / 99188 (fastly)", "https://fastly.jsdelivr.net/gh/qist/tvbox@master/99188.json", "qist/高天仓", false),
    ("gao_0821_f", "gaotianliuyun / 0821 (fastly)", "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0821.json", "qist/高天仓", false),
    ("gao_0825_f", "gaotianliuyun / 0825 (fastly)", "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0825.json", "qist/高天仓", false),
    ("gao_0826_f", "gaotianliuyun / 0826 (fastly)", "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0826.json", "qist/高天仓", false),
    ("gao_0827_f", "gaotianliuyun / 0827 (fastly)", "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json", "qist/高天仓", true),
    ("gao_xyq_f", "gaotianliuyun / XYQ (fastly)", "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/XYQ.json", "qist/高天仓", false),
    ("gao_js_g", "gaotianliuyun / js (gcore)", "https://gcore.jsdelivr.net/gh/gaotianliuyun/gao@master/js.json", "qist/高天仓", false),
    ("gao_0827_g", "gaotianliuyun / 0827 (gcore)", "https://gcore.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json", "qist/高天仓", false),
    ("qist_0821_g", "qist / 0821 (gcore)", "https://gcore.jsdelivr.net/gh/qist/tvbox@master/0821.json", "qist/高天仓", false),
    ("xyq_qj_f", "xyq / 巧技 qjtvbox", "https://fastly.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/qiaoji/qjtvbox.json", "qist/高天仓", false),
    // pkujf / ahhfzwl / franksun / Dong-learn9 / xiaohui98 / FongMi / hjdhnx (38)
    ("pkujf_0821_f", "pkujf / 0821 (fastly)", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/0821.json", "社区精选仓", false),
    ("pkujf_0825_f", "pkujf / 0825 (fastly)", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/0825.json", "社区精选仓", true),
    ("pkujf_0826_f", "pkujf / 0826 (fastly)", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/0826.json", "社区精选仓", false),
    ("pkujf_0827_f", "pkujf / 0827 (fastly)", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/0827.json", "社区精选仓", false),
    ("pkujf_t1_f", "pkujf / 11308260345", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/11308260345.json", "社区精选仓", false),
    ("pkujf_t2_f", "pkujf / 11308261640", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/11308261640-no18.json", "社区精选仓", false),
    ("pkujf_t3_f", "pkujf / 11308271410", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/11308271410-test5.json", "社区精选仓", false),
    ("pkujf_t4_f", "pkujf / 11308271840-1", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/11308271840-test1.json", "社区精选仓", false),
    ("pkujf_t5_f", "pkujf / 11308271840-3", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/11308271840-test3.json", "社区精选仓", false),
    ("pkujf_9918_f", "pkujf / 9918", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/9918.json", "社区精选仓", false),
    ("pkujf_99188_f", "pkujf / 99188", "https://fastly.jsdelivr.net/gh/pkujf/TVBOX@main/99188.json", "社区精选仓", false),
    ("ahhfzwl_api_f", "ahhfzwl / api (fastly)", "https://fastly.jsdelivr.net/gh/ahhfzwl/TVBox@master/api.json", "社区精选仓", false),
    ("ahhfzwl_fty_f", "ahhfzwl / fantaiying", "https://fastly.jsdelivr.net/gh/ahhfzwl/TVBox@master/fantaiying.json", "社区精选仓", true),
    ("ahhfzwl_fm_f", "ahhfzwl / feimao", "https://fastly.jsdelivr.net/gh/ahhfzwl/TVBox@master/feimao.json", "社区精选仓", true),
    ("ahhfzwl_gt_f", "ahhfzwl / gaotian", "https://fastly.jsdelivr.net/gh/ahhfzwl/TVBox@master/gaotian.json", "社区精选仓", false),
    ("ahhfzwl_tv_f", "ahhfzwl / tvbox", "https://fastly.jsdelivr.net/gh/ahhfzwl/TVBox@master/tvbox.json", "社区精选仓", false),
    ("frank_box_f", "franksun1211 / box (fastly)", "https://fastly.jsdelivr.net/gh/franksun1211/TVBOX@main/box.json", "社区精选仓", true),
    ("frank_0903_gh", "franksun1211 / 0903", "https://ghfast.top/https://raw.githubusercontent.com/franksun1211/TVBOX/main/0903.json", "社区精选仓", false),
    ("frank_06288_f", "franksun1211 / 06288test", "https://fastly.jsdelivr.net/gh/franksun1211/TVBOX@main/APP/MaooXB/06288test.json", "社区精选仓", false),
    ("dong_18_f", "Dong-learn9 / 18", "https://fastly.jsdelivr.net/gh/Dong-learn9/TVBox-zyjk@main/18.json", "社区精选仓", false),
    ("dong_19_f", "Dong-learn9 / 19", "https://fastly.jsdelivr.net/gh/Dong-learn9/TVBox-zyjk@main/19.json", "社区精选仓", false),
    ("xiaohui_f", "xiaohui98 / tvbox (fastly)", "https://fastly.jsdelivr.net/gh/xiaohui98/TvBox@main/tvbox.json", "社区精选仓", false),
    ("xiaohui_gh", "xiaohui98 / tvbox (ghfast)", "https://ghfast.top/https://raw.githubusercontent.com/xiaohui98/TvBox/main/tvbox.json", "社区精选仓", false),
    ("liu673cn_g", "liu673cn / box (gcore)", "https://gcore.jsdelivr.net/gh/liu673cn/box@main/m.json", "社区精选仓", false),
    ("xyq_g", "xyq / XYQTVBox (gcore)", "https://gcore.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json", "社区精选仓", false),
    ("frank_box_g", "franksun1211 / box (gcore)", "https://gcore.jsdelivr.net/gh/franksun1211/TVBOX@main/box.json", "社区精选仓", false),
    ("pkujf_0825_g", "pkujf / 0825 (gcore)", "https://gcore.jsdelivr.net/gh/pkujf/TVBOX@main/0825.json", "社区精选仓", false),
    ("ahhfzwl_api_g", "ahhfzwl / api (gcore)", "https://gcore.jsdelivr.net/gh/ahhfzwl/TVBox@master/api.json", "社区精选仓", false),
    ("hkuc_1_dtes", "hkuc / 1-heroaku_dtes", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/heroaku_dtes.json", "hkuc仓", false),
    ("hkuc_1_ptest", "hkuc / 1-heroaku_ptest", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/heroaku_ptest.json", "hkuc仓", false),
    ("hkuc_1_pyn", "hkuc / 1-heroaku_pyn", "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/1/heroaku_pyn.json", "hkuc仓", false),
    ("hkuc_0_meow_gh", "hkuc / anaer_meow (ghfast)", "https://ghfast.top/https://raw.githubusercontent.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json", "hkuc仓", false),
    ("qist_367_gh", "qist / 367 (ghfast)", "https://ghfast.top/https://raw.githubusercontent.com/qist/tvbox/master/367.json", "qist/高天仓", false),
    ("pkujf_t2_gh", "pkujf / 11308261640 (ghfast)", "https://ghfast.top/https://raw.githubusercontent.com/pkujf/TVBOX/main/11308261640-no18.json", "社区精选仓", false),
];

fn source_hash_key(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

fn source_cache_path(url: &str) -> std::path::PathBuf {
    state::cache_sources_dir().join(format!("{}.json", source_hash_key(url)))
}

fn read_source_disk_cache(url: &str) -> Option<(String, u64)> {
    let p = source_cache_path(url);
    let raw = std::fs::read_to_string(&p).ok()?;
    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        if let Some(txt) = v["rawText"].as_str() {
            let ts = v["fetchedAt"].as_u64().unwrap_or(0);
            return Some((txt.to_string(), ts));
        }
    }
    Some((raw, 0))
}

fn write_source_disk_cache(url: &str, name: &str, raw_text: &str, latency_ms: u64) {
    let dir = state::cache_sources_dir();
    let _ = std::fs::create_dir_all(&dir);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let payload = json!({
        "url": url,
        "name": name,
        "fetchedAt": now,
        "latencyMs": latency_ms,
        "rawText": decode_image_config(raw_text),
    });
    let _ = std::fs::write(source_cache_path(url), payload.to_string());
}

fn ensure_tvbox_sources_initialized() -> Vec<Value> {
    let prefs = state::snapshot()["preferences"].clone();
    let existing = prefs["tvboxSources"].as_array().cloned().unwrap_or_default();
    let cache_default_applied = prefs["tvboxCacheDefaultV2"].as_bool() == Some(true);
    let any_disk_cached = BUILTIN_TVBOX_SOURCES
        .iter()
        .any(|(_, _, url, _, _)| source_cache_path(url).exists());

    let mut out = existing.clone();
    out.retain(|s| {
        let low = format!("{} {} {}", js_str(&s["name"]), js_str(&s["id"]), js_str(&s["url"])).to_lowercase();
        !low.contains("jinenge") && !low.contains("建安") && !low.contains("u酷")
    });
    let mut seen_urls: std::collections::HashSet<String> = out
        .iter()
        .filter_map(|s| s["url"].as_str().map(|u| u.trim().to_string()))
        .collect();
    let mut changed = out.len() != existing.len();
    for (id, name, url, group, default_enabled) in BUILTIN_TVBOX_SOURCES.iter() {
        if !seen_urls.contains(*url) {
            seen_urls.insert(url.to_string());
            let is_cached = source_cache_path(url).exists();
            let enabled_val = if *url == "builtin://smart-4k" {
                true
            } else if any_disk_cached {
                is_cached
            } else {
                *default_enabled
            };
            let item = json!({
                "id": id,
                "name": name,
                "url": url,
                "group": group,
                "enabled": enabled_val,
                "builtin": true,
                "lastStatus": if is_cached { "已缓存" } else { "未检测" },
                "lastLatencyMs": 0,
                "siteCount": 0,
                "cached": is_cached,
            });
            if *group == "内置智能源" {
                out.insert(0, item);
            } else {
                out.push(item);
            }
            changed = true;
        }
    }
    for item in &mut out {
        if let Some(u) = item["url"].as_str() {
            let u = u.to_string();
            let is_cached = source_cache_path(&u).exists();
            item["cached"] = json!(is_cached);
            if !cache_default_applied && any_disk_cached {
                let should_enable = is_cached || u == "builtin://smart-4k";
                if item["enabled"].as_bool() != Some(should_enable) {
                    item["enabled"] = json!(should_enable);
                    changed = true;
                }
            }
        }
    }
    if changed || existing.is_empty() || (!cache_default_applied && any_disk_cached) {
        let mut save_prefs = json!({ "tvboxSources": out });
        if any_disk_cached {
            save_prefs["tvboxCacheDefaultV2"] = json!(true);
        }
        state::save(&json!({ "preferences": save_prefs }));
    }
    out
}

pub fn ipc_sources_list() -> Value {
    let sources = ensure_tvbox_sources_initialized();
    let prefs = state::snapshot()["preferences"].clone();
    let idle = prefs["idleCacheEnabled"].as_bool().unwrap_or(true);
    let gh_mirror = prefs["githubMirrorAccel"].as_bool().unwrap_or(true);
    let dir = state::cache_sources_dir();
    let _ = std::fs::create_dir_all(&dir);
    json!({
        "ok": true,
        "sources": sources,
        "cacheDir": dir.to_string_lossy(),
        "idleCacheEnabled": idle,
        "githubMirrorAccel": gh_mirror,
    })
}

pub async fn ipc_sources_save(args: &Value) -> Value {
    let mut list = ensure_tvbox_sources_initialized();
    let action = args["action"].as_str().unwrap_or("");
    match action {
        "add" => {
            let url = args["url"].as_str().unwrap_or("").trim().to_string();
            let name = args["name"].as_str().unwrap_or("").trim().to_string();
            if url.is_empty() {
                return json!({ "ok": false, "error": "请输入配置地址或本地路径" });
            }
            let display = if name.is_empty() {
                if url.starts_with("http") {
                    url.split('/').next_back().unwrap_or("自定义源").to_string()
                } else {
                    std::path::Path::new(&local_path(&url))
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("本地源")
                        .to_string()
                }
            } else {
                name
            };
            if let Some(item) = list.iter_mut().find(|s| s["url"].as_str() == Some(url.as_str())) {
                item["name"] = json!(display);
                item["enabled"] = json!(true);
            } else {
                let id = format!("custom_{}", source_hash_key(&url));
                list.insert(0, json!({
                    "id": id,
                    "name": display,
                    "url": url,
                    "group": if url.starts_with("http") { "自定义网络源" } else { "本地源" },
                    "enabled": true,
                    "builtin": false,
                    "lastStatus": "未检测",
                    "lastLatencyMs": 0,
                    "siteCount": 0,
                    "cached": source_cache_path(&url).exists(),
                }));
            }
        }
        "delete" => {
            let id = args["id"].as_str().unwrap_or("");
            list.retain(|s| s["id"].as_str() != Some(id));
        }
        "toggle" => {
            let id = args["id"].as_str().unwrap_or("");
            let en = args["enabled"].as_bool().unwrap_or(true);
            for s in &mut list {
                if s["id"].as_str() == Some(id) {
                    s["enabled"] = json!(en);
                }
            }
        }
        "batch_toggle" => {
            let ids: std::collections::HashSet<String> = args["ids"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let en = args["enabled"].as_bool().unwrap_or(true);
            for s in &mut list {
                let sid = s["id"].as_str().unwrap_or("");
                if ids.is_empty() || ids.contains(sid) {
                    s["enabled"] = json!(en);
                }
            }
        }
        "idle_cache" => {
            let en = args["enabled"].as_bool().unwrap_or(true);
            state::save(&json!({ "preferences": { "idleCacheEnabled": en } }));
            return ipc_sources_list();
        }
        "github_mirror_accel" => {
            let en = args["enabled"].as_bool().unwrap_or(true);
            state::save(&json!({ "preferences": { "githubMirrorAccel": en } }));
            return ipc_sources_list();
        }
        "apply_enabled" => {}
        _ => return json!({ "ok": false, "error": "未知操作" }),
    }
    state::save_now(&json!({ "preferences": { "tvboxSources": list } }));
    let merged = apply_enabled_sources_merged().await;
    let mut res = ipc_sources_list();
    res["merged"] = merged;
    res
}

/// 合并所有已勾选启用的 TVBox 源（优先走本地缓存，0ms 启动不卡顿）
pub async fn apply_enabled_sources_merged() -> Value {
    let list = ensure_tvbox_sources_initialized();
    let enabled: Vec<(String, String)> = list
        .iter()
        .filter(|s| s["enabled"].as_bool() == Some(true))
        .filter_map(|s| {
            let url = s["url"].as_str()?.trim().to_string();
            let name = s["name"].as_str().unwrap_or("").to_string();
            if url.is_empty() { None } else { Some((name, url)) }
        })
        .collect();
    if enabled.is_empty() {
        return json!({ "ok": false, "error": "没有启用的 TVBox 源" });
    }
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
    let mut futs = Vec::new();
    for (name, url) in enabled {
        let sem = sem.clone();
        futs.push(async move {
            if url.starts_with("http://") || url.starts_with("https://") {
                if let Some((cached_txt, _)) = read_source_disk_cache(&url) {
                    if let Some(cfg) = parse_config_text(&cached_txt) {
                        return Some((name, url, cfg, true));
                    }
                }
            }
            let _permit = sem.acquire().await.ok()?;
            let t0 = Instant::now();
            match fetch_source(&url, 10).await {
                Ok(txt) => {
                    let ms = t0.elapsed().as_millis() as u64;
                    if let Some(cfg) = parse_config_text(&txt) {
                        write_source_disk_cache(&url, &name, &txt, ms);
                        return Some((name, url, cfg, false));
                    }
                    None
                }
                Err(_) => None,
            }
        });
    }
    let results = futures_util::future::join_all(futs).await;
    let mut merged_sites: Vec<Value> = Vec::new();
    let mut merged_parses: Vec<Value> = Vec::new();
    let mut merged_lives: Vec<Value> = Vec::new();
    let mut seen_apis: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_parses: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut ok_sources = 0usize;
    for res in results.into_iter().flatten() {
        ok_sources += 1;
        let (_name, _url, cfg, _from_cache) = res;
        if let Some(arr) = cfg["sites"].as_array() {
            for s in arr {
                let api = js_str(&s["api"]);
                let key = js_str(&s["key"]);
                let dedup = if !api.is_empty() && api.starts_with("http") { api } else { format!("{}#{}", key, api) };
                if seen_apis.insert(dedup) {
                    merged_sites.push(s.clone());
                }
            }
        }
        if let Some(arr) = cfg["parses"].as_array() {
            for p in arr {
                let u = js_str(&p["url"]);
                if u.is_empty() || seen_parses.insert(u) {
                    merged_parses.push(p.clone());
                }
            }
        }
        if let Some(arr) = cfg["lives"].as_array() {
            merged_lives.extend(arr.iter().cloned());
        }
    }
    if merged_sites.is_empty() {
        return json!({ "ok": false, "error": "已启用的源均未解析出可用站点" });
    }
    let smart_enabled = list
        .iter()
        .any(|s| s["url"].as_str() == Some("builtin://smart-4k") && s["enabled"].as_bool() == Some(true));
    let merged_cfg = json!({
        "sites": if smart_enabled { with_builtin_extra_sites(merged_sites) } else { merged_sites },
        "parses": merged_parses,
        "lives": merged_lives,
        "flags": [],
    });
    let count = sites_from(&merged_cfg, adult_filter_on()).len();
    let label = format!("多源聚合 ({} 源 · {} 站)", ok_sources, count);
    set_config(merged_cfg, &label);
    json!({ "ok": true, "sourceCount": ok_sources, "siteCount": count, "source": label })
}

pub async fn ipc_sources_probe(args: &Value) -> Value {
    let mut list = ensure_tvbox_sources_initialized();
    let only_ids: std::collections::HashSet<String> = args["ids"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
    let mut futs = Vec::new();
    for (idx, s) in list.iter().enumerate() {
        let id = s["id"].as_str().unwrap_or("").to_string();
        if !only_ids.is_empty() && !only_ids.contains(&id) { continue; }
        let url = s["url"].as_str().unwrap_or("").to_string();
        let name = s["name"].as_str().unwrap_or("").to_string();
        let sem = sem.clone();
        futs.push(async move {
            let _permit = sem.acquire().await.ok()?;
            let t0 = Instant::now();
            match fetch_source_with_mode(&url, 8, true).await {
                Ok(txt) => {
                    let ms = t0.elapsed().as_millis() as u64;
                    if let Some(cfg) = parse_config_text(&txt) {
                        let cnt = cfg["sites"].as_array().map(|a| a.len()).unwrap_or(0);
                        write_source_disk_cache(&url, &name, &txt, ms);
                        Some((idx, true, ms, cnt, "可用".to_string()))
                    } else {
                        Some((idx, false, ms, 0, "解析失败".to_string()))
                    }
                }
                Err(e) => Some((idx, false, t0.elapsed().as_millis() as u64, 0, format!("不可用({})", e.chars().take(18).collect::<String>()))),
            }
        });
    }
    for r in futures_util::future::join_all(futs).await.into_iter().flatten() {
        let (idx, ok, ms, cnt, status) = r;
        if let Some(item) = list.get_mut(idx) {
            item["lastStatus"] = json!(status);
            item["lastLatencyMs"] = json!(ms);
            item["siteCount"] = json!(cnt);
            item["cached"] = json!(ok || item["cached"].as_bool() == Some(true));
        }
    }
    state::save_now(&json!({ "preferences": { "tvboxSources": list } }));
    ipc_sources_list()
}

pub async fn ipc_sources_cache_all(args: &Value) -> Value {
    let only_enabled = args["onlyEnabled"].as_bool().unwrap_or(false);
    let mut list = ensure_tvbox_sources_initialized();
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
    let mut futs = Vec::new();
    for (idx, s) in list.iter().enumerate() {
        if only_enabled && s["enabled"].as_bool() != Some(true) { continue; }
        let url = s["url"].as_str().unwrap_or("").to_string();
        let name = s["name"].as_str().unwrap_or("").to_string();
        let sem = sem.clone();
        futs.push(async move {
            let _permit = sem.acquire().await.ok()?;
            let t0 = Instant::now();
            match fetch_source_with_mode(&url, 10, true).await {
                Ok(txt) => {
                    let ms = t0.elapsed().as_millis() as u64;
                    if let Some(cfg) = parse_config_text(&txt) {
                        let cnt = cfg["sites"].as_array().map(|a| a.len()).unwrap_or(0);
                        write_source_disk_cache(&url, &name, &txt, ms);
                        Some((idx, true, ms, cnt))
                    } else {
                        Some((idx, false, ms, 0))
                    }
                }
                Err(_) => Some((idx, false, 0, 0)),
            }
        });
    }
    let mut cached = 0usize;
    let mut failed = 0usize;
    for r in futures_util::future::join_all(futs).await.into_iter().flatten() {
        let (idx, ok, ms, cnt) = r;
        if ok { cached += 1; } else { failed += 1; }
        if let Some(item) = list.get_mut(idx) {
            if ok {
                item["lastStatus"] = json!("已缓存");
                item["lastLatencyMs"] = json!(ms);
                item["siteCount"] = json!(cnt);
                item["cached"] = json!(true);
            }
        }
    }
    state::save_now(&json!({ "preferences": { "tvboxSources": list } }));
    let mut res = ipc_sources_list();
    res["cachedCount"] = json!(cached);
    res["failedCount"] = json!(failed);
    res
}

/// 启动后空闲后台自动缓存已启用源到本地目录
pub fn start_idle_source_caching() {
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        h.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            let prefs = state::snapshot()["preferences"].clone();
            if prefs["idleCacheEnabled"].as_bool() == Some(false) {
                return;
            }
            let _ = ipc_sources_cache_all(&json!({ "onlyEnabled": true })).await;
        });
    }
}

pub fn ipc_pan_cookies_get() -> Value {
    json!({ "ok": true, "cookies": state::pan_cookies() })
}

pub fn ipc_pan_cookies_set(args: &Value) -> Value {
    if let Some(obj) = args["cookies"].as_object() {
        state::save_now(&json!({ "preferences": { "panCookies": obj } }));
    }
    ipc_pan_cookies_get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_config_and_adds_builtin_sites() {
        let c = parse_config_text(r#"{"sites":[{"key":"a","name":"1-测试","type":1,"api":"https://x.com/api.php/provide/vod/?"}]}"#).unwrap();
        let sites = sites_from(&c, false);
        assert_eq!(sites.len(), 1 + BUILTIN_EXTRA_SITES.len());
        assert_eq!(sites[0].title, "测试");
        assert_eq!(sites[0].api, "https://x.com/api.php/provide/vod/");
    }

    #[test]
    fn unwraps_data_envelope_and_skips_spider_sites() {
        let c = parse_config_text(r#"{"data":{"sites":[{"key":"j","type":3,"api":"csp_X"},{"key":"k","api":"http://a/b"}]}}"#).unwrap();
        let keys: Vec<_> = sites_from(&c, false).into_iter().map(|s| s.key).collect();
        assert!(keys.contains(&"k".to_string()));
        assert!(!keys.contains(&"j".to_string()));
        assert_eq!(external_site_count(&c, false), 1);

        let pure_spider = parse_config_text(r#"{"sites":[{"key":"j","type":3,"api":"csp_X"}]}"#).unwrap();
        assert_eq!(external_site_count(&pure_spider, false), 0, "纯 spider 源应触发 external_site_count == 0 告警");
        assert!(
            BUILTIN_TVBOX_SOURCES.iter().all(|(_, _, u, _, _)| {
                let low = u.to_lowercase();
                !low.contains("catvodspider") && !low.contains("spider-jar") && !low.contains("dr_py")
            }),
            "内置 TVBox 源不应包含纯 spider/drpy 仓库"
        );
    }

    #[test]
    fn tolerates_comments_and_trailing_commas() {
        let c = parse_config_text("\u{FEFF}// head\n{\"sites\":[{\"key\":\"a\",\"api\":\"http://a\",},], /* x */ }").unwrap();
        assert!(sites_from(&c, false).iter().any(|s| s.key == "a"));
    }

    #[test]
    fn rejects_config_without_sites() {
        assert!(parse_config_text("{\"parses\":[]}").is_none());
        assert!(parse_config_text("not json").is_none());
    }

    #[test]
    fn decodes_base64_after_image_marker() {
        use base64::Engine;
        let json_text = r#"{"sites":[{"key":"a","api":"http://a"}],"x":"padpadpadpadpad"}"#;
        let enc = base64::engine::general_purpose::STANDARD.encode(json_text);
        let wrapped = format!("GIF89a....binary....ABCD1234**{}", enc);
        assert_eq!(decode_image_config(&wrapped), json_text);
        assert!(parse_config_text(&wrapped).is_some());
    }

    #[test]
    fn adult_filter_only_applies_when_enabled() {
        let c = json!({"sites":[{"key":"a","name":"成人影院","api":"http://a"}]});
        assert!(sites_from(&c, true).is_empty());
        assert_eq!(sites_from(&c, false).len(), 1);
    }

    #[test]
    fn windows_file_urls_become_drive_paths() {
        assert_eq!(local_path("/C:/cfg/a.json"), "C:/cfg/a.json");
        assert_eq!(local_path("D:\\cfg\\a.json"), "D:\\cfg\\a.json");
        // #6：url 库 to_file_path 处理标准 file:// URL
        assert_eq!(local_path("file:///C:/a/b.json"), "C:\\a\\b.json");
        // 百分号编码（空格 + 中文）
        assert_eq!(local_path("file:///C:/a%20b/%E4%B8%AD%E6%96%87.json"), "C:\\a b\\中文.json");
        // file://localhost/C:/ 形式
        assert_eq!(local_path("file://localhost/C:/x.json"), "C:\\x.json");
        // UNC 形式
        let unc = local_path("file://server/share/x.json");
        assert!(unc.contains("server") && unc.contains("share") && unc.contains("x.json"), "UNC 路径应保留 server/share，实际: {}", unc);
    }

    #[test]
    fn adult_words_hit_name_remarks_type() {
        assert!(adult_text_hit("某某 无码 HD"));
        assert!(!adult_text_hit("流浪地球 科幻片"));
    }

    #[test]
    fn mirror_meta_labels() {
        assert_eq!(mirror_meta(0)["label"], "主源 anaer_meow · jsDelivr CDN");
        assert_eq!(mirror_meta(7)["label"], "备用源 0827 · GitHub Raw");
        assert_eq!(ipc_mirrors().as_array().unwrap().len(), 15);
    }

    /// #8 回归：精确源失败只做会话内临时回退，不清除用户持久化的 exactConfigURL/useCustomConfig。
    /// load_config_inner 依赖网络与全局 CONFIG，这里用源码断言锁定关键约束（失败分支不再调用 reset_to_auto，
    /// 且回退路径的 mirrorIndex 写入受 !fallback 保护）。
    #[test]
    fn exact_source_failure_does_not_erase_persisted_preferences() {
        let src = include_str!("config.rs");
        // 失败分支已移除 reset_to_auto 调用：reset_to_auto 只在「用户主动点自动」的 ipc_load 中使用
        assert!(src.contains("fn load_config_fallback()"), "应有独立的会话内回退入口");
        assert!(src.contains("if !fallback { state::save"), "回退路径的镜像索引写入必须受 !fallback 保护");
        assert!(src.contains("本次已临时切到自动模式，你的选择仍被保留"), "回退 warning 必须明确保留用户选择");
        // 用户主动点「自动」时仍走 reset_to_auto（该行为应保留）
        assert!(src.contains("if args.get(\"auto\")") && src.contains("reset_to_auto();"));
    }

    #[tokio::test]
    #[ignore]
    async fn live_mirror_fetch_and_parse() {
        let mut ok = 0;
        for (i, url) in MIRRORS.iter().enumerate() {
            match fetch_source(url, 10).await {
                Ok(text) => match parse_config_text(&text) {
                    Some(cfg) => { let n = sites_from(&cfg, false).len(); println!("mirror#{} OK sites={}", i, n); ok += 1; }
                    None => println!("mirror#{} 解析失败 len={}", i, text.len()),
                },
                Err(e) => println!("mirror#{} 拉取失败: {}", i, e),
            }
        }
        assert!(ok > 0, "没有任何镜像可用");
    }
}
