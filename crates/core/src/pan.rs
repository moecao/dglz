//! 网盘资源聚合导航与 Cookie 携带解析。
//! - 从已启用的 TVBox 多源配置中自动识别网盘站点（夸克 / 阿里云盘 / UC / 百度 / 115 / 迅雷 / 天翼 / PikPak / 移动）
//! - 并发检索 CMS 站点中的网盘资源并按网盘类型分类筛选，支持设置页自定义各大网盘 Cookie。

use crate::{cms, config, http, state};
use futures_util::future::join_all;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;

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

    // 同时从支持直接访问的 CMS 站点中抓取最新热门影视并标注网盘/高清来源
    let cms_sites = config::current_sites();
    let mut target_sites: Vec<config::Site> = cms_sites
        .iter()
        .filter(|s| is_pan_site_name(&s.name, &s.key))
        .cloned()
        .collect();
    if target_sites.is_empty() {
        target_sites = cms_sites.into_iter().take(6).collect();
    } else {
        target_sites.truncate(8);
    }

    let futs = target_sites.into_iter().map(|site| async move {
        match cms::list(&site, "", 1, 5).await {
            Ok(res) => res
                .list
                .into_iter()
                .take(8)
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

    let mut items: Vec<Value> = Vec::new();
    let mut seen_titles = HashSet::new();
    for batch in join_all(futs).await {
        for v in batch {
            if config::is_adult_video(&v) { continue; }
            let pk = v["panProvider"].as_str().unwrap_or("other");
            if provider != "all" && pk != provider && pk != "other" {
                continue;
            }
            let title = v["name"].as_str().unwrap_or("").trim().to_string();
            if title.is_empty() || !seen_titles.insert(format!("{}#{}", title, v["siteKey"].as_str().unwrap_or(""))) {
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

/// 网盘聚合并发搜索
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
    if pan_cms.len() < 8 {
        for s in cms_sites {
            if !pan_cms.iter().any(|x| x.key == s.key) && s.searchable != 0 {
                pan_cms.push(s);
                if pan_cms.len() >= 12 { break; }
            }
        }
    }
    let futs = pan_cms.into_iter().map(|site| async move {
        match cms::search(&site, kw, 1, 5).await {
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
    });

    let mut items: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for batch in join_all(futs).await {
        for v in batch {
            if config::is_adult_video(&v) { continue; }
            let pk = v["panProvider"].as_str().unwrap_or("other");
            if provider != "all" && pk != provider && pk != "other" {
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
