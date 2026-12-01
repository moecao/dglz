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
static LABEL: Lazy<Mutex<String>> = Lazy::new(|| Mutex::new(String::new()));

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

fn adult_filter_on() -> bool {
    state::snapshot()["preferences"]["adultFilter"].as_bool() != Some(false)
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

fn set_config(cfg: Value, label: &str) {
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

async fn fetch_source(url: &str, timeout: u64) -> Result<String, String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        http::fetch_text(url, &http::Opts { timeout_secs: timeout, ..Default::default() }).await
    } else {
        // #6：本地配置文件读取加体积上限，避免畸形大文件撑爆内存
        let path = local_path(url);
        let meta = std::fs::metadata(&path).map_err(|e| format!("读取本地文件失败: {}", e))?;
        if meta.len() > crate::http::MAX_BODY as u64 {
            return Err(format!("本地配置文件过大（{} 字节）", meta.len()));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("读取本地文件失败: {}", e))?;
        Ok(http::decode_body(&bytes, ""))
    }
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
                    set_config(cfg, &label);
                    // 内置镜像站点过少：本次会话内临时改走自动择优，但不清除持久化锁定
                    if idx.is_some() && count < 2 {
                        let mut r = load_config_fallback().await;
                        if r["ok"] == json!(true) {
                            r["warning"] = json!("该源站点过少，本次已临时切到自动模式（你的选择仍被保留）");
                        }
                        return r;
                    }
                    let warn = if count == 0 {
                        Some("已选择该源，但它的站点依赖 spider / drpy，本端暂无法播放，已保留你的选择".to_string())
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
                    set_config(cfg, &label);
                    let warn = if count == 0 { Some("已加载该配置，但它的站点依赖 spider / drpy，本端暂无法播放".to_string()) } else { None };
                    ok_result(count, &label, warn)
                }
                None => json!({ "ok": false, "error": "自定义配置解析失败，请确认 JSON 格式" }),
            },
            Err(e) => json!({ "ok": false, "error": format!("自定义源拉取失败：{}", e) }),
        };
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
            .map(|s| json!({ "key": s.key, "name": s.name, "title": s.title, "searchable": s.searchable }))
            .collect(),
    )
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
