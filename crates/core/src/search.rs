//! 全站搜索。对应 main.js 的 searchAll / searchAllSources / emitProgress。
//! 说明：结果按片名排序用 Rust 字符串序，与 JS localeCompare('zh-CN') 的拼音序不完全相同。

use crate::{cms, config, matching, names};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

static GENERATION: AtomicU64 = AtomicU64::new(0);

fn sv(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

pub fn cancel() -> Value {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    json!({ "ok": true })
}

#[allow(dead_code)]
pub fn build_items(found: &[Value]) -> Vec<Value> {
    build_items_for(found, "")
}

fn is_http_pic(p: &str) -> bool {
    let t = p.trim();
    t.starts_with("http://") || t.starts_with("https://") || t.starts_with("//")
}

fn relevance_key(item: &Value, kw: &str) -> (u8, u8, usize, usize, std::cmp::Reverse<usize>, usize, i64, String) {
    let raw_name = sv(&item["name"]);
    let raw_lower = raw_name.trim().to_lowercase();
    let q_lower = kw.trim().to_lowercase();
    let item_norm = names::normalize_name(&raw_name, false);
    let q_norm = names::normalize_name(kw, false);
    let item_no_season = matching::strip_season(&item_norm);
    let sources_len = item["sources"].as_array().map(|a| a.len()).unwrap_or(0);
    let speed_ms = item["speedMs"].as_i64().unwrap_or(i64::MAX);

    if q_lower.is_empty() && q_norm.is_empty() {
        return (0, 0, 0, 0, std::cmp::Reverse(sources_len), 0, speed_ms, raw_name);
    }

    let commentary_penalty = if names::is_commentary(&raw_name) && !names::is_commentary(kw) { 1 } else { 0 };

    let (tier, match_pos, unmatched_tokens) = if raw_lower == q_lower || (!q_norm.is_empty() && item_norm == q_norm) {
        (0u8, 0usize, 0usize)
    } else if !q_norm.is_empty() && item_no_season == q_norm {
        (1, 0, 0)
    } else if (!q_norm.is_empty() && item_norm.starts_with(&q_norm)) || (!q_lower.is_empty() && raw_lower.starts_with(&q_lower)) {
        (2, 0, 0)
    } else if let Some(pos) = (!q_norm.is_empty()).then(|| item_norm.find(&q_norm)).flatten() {
        (3, pos, 0)
    } else if let Some(pos) = (!q_lower.is_empty()).then(|| raw_lower.find(&q_lower)).flatten() {
        (3, pos, 0)
    } else {
        let tokens: Vec<&str> = q_lower.split_whitespace().filter(|t| !t.is_empty()).collect();
        if tokens.len() > 1 {
            let matched = tokens.iter().filter(|t| raw_lower.contains(**t)).count();
            if matched > 0 {
                (4, 0, tokens.len() - matched)
            } else {
                (5, usize::MAX, tokens.len())
            }
        } else {
            let q_chars: Vec<char> = q_norm.chars().collect();
            let matched = q_chars.iter().filter(|c| item_norm.contains(**c)).count();
            if matched > 0 && !q_chars.is_empty() {
                (4, 0, q_chars.len() - matched)
            } else {
                (5, usize::MAX, q_chars.len())
            }
        }
    };

    let len_diff = item_norm.chars().count().abs_diff(q_norm.chars().count());
    (tier, commentary_penalty, match_pos, unmatched_tokens, std::cmp::Reverse(sources_len), len_diff, speed_ms, raw_name)
}

pub fn build_items_for(found: &[Value], keyword: &str) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    // 分组阶段只存索引（usize），避免对每个分组全量 clone 整个 Value
    let mut map: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in found.iter().enumerate() {
        let mut key = names::normalize_name(&sv(&f["name"]), false);
        if key.is_empty() {
            key = format!("{}#{}", sv(&f["siteKey"]), sv(&f["vodId"]));
        }
        if !map.contains_key(&key) {
            order.push(key.clone());
        }
        map.entry(key).or_default().push(i);
    }
    let mut items = Vec::new();
    for key in order {
        let mut list = map.remove(&key).unwrap_or_default();
        list.sort_by_key(|&i| found[i]["speedMs"].as_i64().unwrap_or(0)); // 稳定排序
        let mut seen = HashSet::new();
        let videos: Vec<&Value> = list
            .iter()
            .filter(|&&i| seen.insert(format!("{}#{}", sv(&found[i]["siteKey"]), sv(&found[i]["vodId"]))))
            .map(|&i| &found[i])
            .collect();
        let first = match videos.first() { Some(f) => f, None => continue };
        let pic = videos
            .iter()
            .map(|v| sv(&v["pic"]))
            .find(|p| is_http_pic(p))
            .or_else(|| videos.iter().map(|v| sv(&v["pic"])).find(|p| !p.trim().is_empty()))
            .unwrap_or_default();
        items.push(json!({
            "id": format!("agg-{}", key),
            "name": first["name"], "pic": pic,
            "remarks": format!("{} 个源", videos.len()),
            "year": first["year"], "typeName": first["typeName"], "siteName": first["siteName"],
            "sources": videos.iter().cloned().collect::<Vec<_>>(), "speedMs": found[list[0]]["speedMs"]
        }));
    }
    if keyword.trim().is_empty() {
        items.sort_by(|a, b| sv(&a["name"]).cmp(&sv(&b["name"])));
    } else {
        items.sort_by_key(|item| relevance_key(item, keyword));
    }
    items
}

async fn search_site(site: &config::Site, kw: &str, timeout: u64) -> Vec<Value> {
    let t0 = Instant::now();
    match cms::search(site, kw, 1, timeout).await {
        Ok(list) => {
            let ms = t0.elapsed().as_millis() as u64;
            config::record_site_health(&site.key, true, ms);
            list.into_iter()
                .map(|mut v| {
                    v["siteKey"] = json!(site.key);
                    v["siteName"] = json!(site.name);
                    v["speedMs"] = json!(ms as i64);
                    v
                })
                .collect()
        }
        // #10：单站点搜索失败此前完全静默，用户无法区分「无结果」与「站点超时/失败」
        Err(e) => {
            config::record_site_health(&site.key, false, t0.elapsed().as_millis() as u64);
            log::warn!("[search] 站点 {} 搜索失败: {}", site.key, e);
            vec![]
        }
    }
}

pub async fn search_all(app: &AppHandle, keyword: &str) -> Vec<Value> {
    run_search(Some(app), keyword, true).await
}

/// 豆瓣预解析用：不占用全局搜索代数，也不推送进度（原版 searchAll 会让并行预搜索互相作废）
pub async fn search_quiet(keyword: &str) -> Vec<Value> {
    run_search(None, keyword, false).await
}

async fn run_search(app: Option<&AppHandle>, keyword: &str, track: bool) -> Vec<Value> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return vec![];
    }
    let gen = if track { GENERATION.fetch_add(1, Ordering::SeqCst) + 1 } else { 0 };
    let mut sites: Vec<_> = config::current_sites()
        .into_iter()
        .filter(|s| s.searchable != 0 && !config::is_site_in_cooldown(&s.key))
        .collect();
    // 按历史延迟从低到高排序；百源模式下优先并发前 64 个健康高速站点，保证秒出结果不卡顿
    sites.sort_by_key(|s| config::site_latency_score(&s.key));
    if sites.len() > 64 {
        sites.truncate(64);
    }
    let mut found: Vec<Value> = Vec::new();
    let total = sites.len();
    // 滑动窗口并发：先回先显示，慢站点不再拖住同批的快站点；窗口大小 16
    let mut pending = futures_util::stream::FuturesUnordered::new();
    let mut it = sites.iter();
    for s in it.by_ref().take(16) {
        pending.push(search_site(s, kw, 3));
    }
    let mut done = 0usize;
    let mut last_found = 0usize;
    while let Some(list) = futures_util::StreamExt::next(&mut pending).await {
        // 每个站点完成都检查取消；返回即丢弃剩余在途请求
        if track && GENERATION.load(Ordering::SeqCst) != gen {
            return vec![];
        }
        done += 1;
        if let Some(s) = it.next() {
            pending.push(search_site(s, kw, 3));
        }
        for v in list {
            if !config::is_adult_video(&v) {
                found.push(v);
            }
        }
        if let Some(app) = app {
            if found.len() != last_found || done == total || done % 4 == 0 {
                last_found = found.len();
                let items = build_items_for(&found, kw);
                let _ = app.emit("search:progress", json!({ "done": done, "total": total, "found": found.len(), "items": items }));
            }
        }
    }
    if track && GENERATION.load(Ordering::SeqCst) != gen {
        return vec![];
    }
    build_items_for(&found, kw)
}

async fn search_one_for_detail(site: &config::Site, query: &str, match_titles: &[String]) -> Option<Value> {
    let list = search_site(site, query, 5).await;
    list.iter()
        .find(|v| {
            let vn = sv(&v["name"]);
            match_titles.iter().any(|t| matching::same_title(&vn, t))
        })
        .or_else(|| {
            list.iter().find(|v| {
                let vn = sv(&v["name"]);
                match_titles.iter().any(|t| matching::name_matches(&vn, t))
            })
        })
        .cloned()
}

/// 详情聚合用：按健康度与延迟优先并发搜全源，每个站点取严格同名，其次模糊同名的一条
#[allow(dead_code)]
pub async fn search_all_sources(name: &str, deadline: Option<Instant>) -> Vec<Value> {
    search_all_sources_with_aliases(name, &[name.to_string()], deadline, false).await
}

/// 支持别名匹配与冷却兜底的全源搜索
pub async fn search_all_sources_with_aliases(
    query: &str,
    match_titles: &[String],
    deadline: Option<Instant>,
    include_cooldown: bool,
) -> Vec<Value> {
    let q = query.trim();
    if q.is_empty() {
        return vec![];
    }
    let all_searchable: Vec<_> = config::current_sites()
        .into_iter()
        .filter(|s| s.searchable != 0)
        .collect();
    let mut sites: Vec<_> = all_searchable
        .iter()
        .filter(|s| include_cooldown || !config::is_site_in_cooldown(&s.key))
        .cloned()
        .collect();
    if sites.is_empty() {
        sites = all_searchable;
    }
    sites.sort_by_key(|s| {
        let low = format!("{} {}", s.name, s.key).to_lowercase();
        let deprioritize = if low.contains("建安") || low.contains("jinenge") || low.contains("u酷") || low.contains("ukuzy") || low.contains("ukuapi") || s.name.starts_with("影视·") || s.name.starts_with("影视┃") {
            2u8
        } else if low.contains("网盘") || low.contains("玩偶") || low.contains("wogg") || low.contains("夸克") || low.contains("阿里") {
            1u8
        } else {
            0u8
        };
        (deprioritize, config::site_latency_score(&s.key))
    });
    if sites.len() > 128 {
        sites.truncate(128);
    }
    let mut found: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = futures_util::stream::FuturesUnordered::new();
    let mut it = sites.iter();
    for site in it.by_ref().take(36) {
        pending.push(search_one_for_detail(site, q, match_titles));
    }
    loop {
        if deadline.map(|d| Instant::now() >= d).unwrap_or(false) {
            break;
        }
        let next_fut = futures_util::StreamExt::next(&mut pending);
        let item = if let Some(dl) = deadline {
            let rem = dl.saturating_duration_since(Instant::now());
            match tokio::time::timeout(rem, next_fut).await {
                Ok(Some(v)) => v,
                _ => break,
            }
        } else {
            match next_fut.await {
                Some(v) => v,
                None => break,
            }
        };
        if let Some(site) = it.next() {
            pending.push(search_one_for_detail(site, q, match_titles));
        }
        if let Some(v) = item {
            if sv(&v["vodId"]).is_empty() || config::is_adult_video(&v) {
                continue;
            }
            if seen.insert(format!("{}|{}", sv(&v["siteKey"]), sv(&v["vodId"]))) {
                found.push(v);
            }
        }
    }
    found
}

pub async fn ipc_search_all(app: &AppHandle, args: &Value) -> Value {
    if !config::ensure_config_loaded() {
        return json!({ "ok": false, "error": "配置未加载" });
    }
    let items = search_all(app, &sv(&args["keyword"])).await;
    json!({ "ok": true, "items": items })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(name: &str, site: &str, id: &str, ms: i64, pic: &str) -> Value {
        json!({"name":name,"siteKey":site,"vodId":id,"speedMs":ms,"pic":pic,"year":"2019","typeName":"动作片","siteName":site})
    }

    #[test]
    fn groups_by_normalized_name_sorted_by_speed() {
        let found = vec![v("流浪地球 HD", "a", "1", 300, ""), v("流浪地球", "b", "2", 100, "p.jpg"), v("流浪地球", "b", "2", 100, "p.jpg"), v("另一部", "a", "3", 50, "")];
        let items = build_items(&found);
        assert_eq!(items.len(), 2);
        let g = items.iter().find(|i| i["id"] == "agg-流浪地球").unwrap();
        assert_eq!(g["remarks"], "2 个源");
        assert_eq!(g["sources"][0]["siteKey"], "b");
        assert_eq!(g["pic"], "p.jpg");
        assert_eq!(g["speedMs"], 100);
    }

    #[test]
    fn cancel_bumps_generation() {
        let before = GENERATION.load(Ordering::SeqCst);
        cancel();
        assert!(GENERATION.load(Ordering::SeqCst) > before);
    }

    #[test]
    fn relevance_ranks_exact_prefix_contains_and_sources() {
        let found = vec![
            v("007：无暇赴死", "a", "1", 50, "https://a/1.jpg"),
            v("某电影解说 流浪地球", "a", "2", 60, "https://a/2.jpg"),
            v("大话流浪地球前传", "a", "3", 70, "https://a/3.jpg"),
            v("流浪地球2", "a", "4", 80, "https://a/4.jpg"),
            v("流浪地球", "a", "5", 200, "https://a/5.jpg"),
            v("流浪地球", "b", "6", 150, "https://b/6.jpg"),
        ];
        let items = build_items_for(&found, "流浪地球");
        let names: Vec<String> = items.iter().map(|i| sv(&i["name"])).collect();
        assert_eq!(names[0], "流浪地球");
        assert_eq!(names[1], "流浪地球2");
        assert_eq!(names[2], "大话流浪地球前传");
        assert_eq!(names[3], "某电影解说 流浪地球");
        assert_eq!(names[4], "007：无暇赴死");
    }
}
