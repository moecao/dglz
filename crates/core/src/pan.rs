//! 网盘资源聚合导航与 Cookie 携带解析。
//! - 从已启用的 TVBox 多源配置中自动识别网盘站点（夸克 / 阿里云盘 / UC / 百度 / 115 / 迅雷 / 天翼 / PikPak / 移动）
//! - 并发检索 CMS 站点中的网盘资源并按网盘类型分类筛选，支持设置页自定义各大网盘 Cookie。

use crate::{cms, config, http, state};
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
    let opts = http::Opts { timeout_secs: 6, ..Default::default() };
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

/// 列出当前已启用 TVBox 源中识别到的网盘站点清单 + 最新网盘聚合条目
pub async fn ipc_list(args: &Value) -> Value {
    let _ = config::ensure_config_loaded();
    let provider = args["provider"].as_str().unwrap_or("all").trim().to_lowercase();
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

    // 2. 从 PanSou 聚合接口并发拉取热门电影/4K/剧集资源，确保夸克/UC/阿里/百度/115/迅雷/天翼/PikPak/移动分类均不为空
    let seed_queries: Vec<&str> = match provider.as_str() {
        "uc" => vec!["4K", "电影", "剧集", "合集"],
        "pan115" => vec!["4K", "蓝光", "电影"],
        "tianyi" => vec!["电影", "4K", "合集"],
        "pikpak" => vec!["4K", "电影", "2025"],
        "pan139" => vec!["电影", "剧集", "合集"],
        _ => vec!["4K", "电影", "剧集"],
    };
    let ps_futs = seed_queries.into_iter().map(|q| query_pansou(q));
    let ps_batches = join_all(ps_futs).await;

    let mut items: Vec<Value> = Vec::new();
    let mut seen_urls = HashSet::new();
    for batch in ps_batches {
        for v in batch {
            let pk = v["panProvider"].as_str().unwrap_or("other");
            if provider != "all" && pk != provider {
                continue;
            }
            let u = v["panUrl"].as_str().unwrap_or("").to_string();
            if !u.is_empty() && seen_urls.insert(u) {
                items.push(v);
            }
        }
    }

    // 3. 补充已启用 TVBox 源中的网盘直连 CMS 站点条目
    let cms_sites = config::current_sites();
    let mut target_sites: Vec<config::Site> = cms_sites
        .iter()
        .filter(|s| is_pan_site_name(&s.name, &s.key))
        .cloned()
        .collect();
    target_sites.truncate(6);

    let futs = target_sites.into_iter().map(|site| async move {
        match cms::list(&site, "", 1, 4).await {
            Ok(res) => res
                .list
                .into_iter()
                .take(6)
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
    });

    for batch in join_all(futs).await {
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

/// 网盘聚合并发搜索（PanSou 全网盘接口 + TVBox 网盘站点）
pub async fn ipc_search(args: &Value) -> Value {
    let kw = args["keyword"].as_str().unwrap_or("").trim();
    if kw.is_empty() {
        return ipc_list(args).await;
    }
    let provider = args["provider"].as_str().unwrap_or("all").trim().to_lowercase();
    let _ = config::ensure_config_loaded();
    let cms_sites = config::current_sites();
    let mut pan_cms: Vec<config::Site> = cms_sites
        .iter()
        .filter(|s| is_pan_site_name(&s.name, &s.key))
        .cloned()
        .collect();
    pan_cms.truncate(6);

    let cms_fut = join_all(pan_cms.into_iter().map(|site| async move {
        match cms::search(&site, kw, 1, 4).await {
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
    let (ps_list, cms_batches) = tokio::join!(query_pansou(kw), cms_fut);

    let mut items: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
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
        "quark" => Some(("夸克网盘", "https://pan.quark.cn/", "支持 夸克App扫码 / 手机号短信验证码 / 淘宝微信登录", &["__puus", "b-user-id"])),
        "aliyun" => Some(("阿里云盘", "https://www.alipan.com/sign/in", "支持 阿里云盘App扫码 / 手机号短信验证码 / 支付宝微信登录", &["cna", "token", "refresh_token", "isg"])),
        "uc" => Some(("UC 网盘", "https://drive.uc.cn/", "支持 UC App扫码 / 手机号短信验证码登录", &["__puus", "kps"])),
        "baidu" => Some(("百度网盘", "https://pan.baidu.com/", "支持 百度App扫码 / 短信验证码 / 微信 / QQ 登录", &["BDUSS", "STOKEN"])),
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
    let mut names: HashSet<String> = HashSet::new();
    for c in &cookies {
        let n = c.name().trim();
        let v = c.value().trim();
        if !n.is_empty() && !v.is_empty() {
            names.insert(n.to_string());
            pairs.push(format!("{}={}", n, v));
        }
    }
    let joined = pairs.join("; ");
    (!joined.is_empty(), true);
    let _ = names;
    (joined, !cookies.is_empty())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn has_auth_cookie(provider: &str, cookie_str: &str) -> bool {
    let Some((_, _, _, keys)) = provider_login_info(provider) else { return false; };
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
    .title(format!("{} 登录（登录后自动获取 Cookie）", label_cn))
    .inner_size(980.0, 720.0)
    .center();
    match builder.build() {
        Ok(_win) => {
            let app_c = app.clone();
            let prov_c = provider.clone();
            let lbl_c = win_label.clone();
            let url_c = login_url.to_string();
            tauri::async_runtime::spawn(async move {
                for _ in 0..150 {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    let Some(w) = app_c.get_webview_window(&lbl_c) else { break; };
                    let (cookie_str, _) = extract_window_cookies(&w, &url_c);
                    if !cookie_str.is_empty() && has_auth_cookie(&prov_c, &cookie_str) {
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
