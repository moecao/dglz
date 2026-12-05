//! 详情页线路聚合。对应 main.js 的 mergeLine / aggregate / detail:aggregate。

use crate::{cms, config, douban, http, matching, names, search};
use futures_util::future::join_all;
use futures_util::stream::{FuturesUnordered, StreamExt};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

static LEAD_NUM: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"^\d+[-—－.、]\s*"));

fn sv(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn source_base(name: &str) -> String {
    LEAD_NUM.replace(name, "").to_lowercase()
}

fn origin_of(api: &str) -> String {
    url::Url::parse(api).ok().map(|u| u.origin().ascii_serialization()).filter(|o| o != "null").unwrap_or_default()
}

fn is_hk_context(v: &Value) -> bool {
    names::has_cantonese(v)
        || names::is_hk_text(&sv(&v["typeName"]))
        || names::is_hk_text(&sv(&v["name"]))
        || names::is_hk_text(&sv(&v["area"]))
}

fn line_lang_rank(line: &Value) -> u8 {
    let flag = sv(&line["flag"]).to_lowercase();
    let name = sv(&line["vod"]["name"]).to_lowercase();
    let remarks = sv(&line["vod"]["remarks"]).to_lowercase();
    let combined = format!("{} {} {}", flag, name, remarks);
    if combined.contains("粤语") || combined.contains("粵語") || combined.contains("cantonese") {
        0
    } else if (combined.contains("国语") || combined.contains("國語") || combined.contains("普通话"))
        && !combined.contains("双语")
        && !combined.contains("雙語")
    {
        2
    } else {
        1
    }
}

fn is_direct_playable_line(line: &Value) -> bool {
    line["episodes"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|ep| ep["url"].as_str())
        .map(|u| {
            let low = u.trim().to_lowercase();
            let path = low.split('?').next().unwrap_or("");
            (low.starts_with("http://") || low.starts_with("https://"))
                && ([".m3u8", ".mp4", ".mov", ".m4v", ".mpd", ".ts", ".flv", ".mkv"].iter().any(|ext| path.contains(ext))
                    || low.contains("m3u8"))
        })
        .unwrap_or(false)
}

fn is_excluded_source(sname: &str, skey: &str) -> bool {
    let sl = format!("{} {}", sname, skey).to_lowercase();
    sl.contains("建安")
        || sl.contains("jinenge")
        || sl.contains("u酷")
        || sl.contains("ukuzy")
        || sl.contains("ukuapi")
        || sname.starts_with("影视·")
        || sname.starts_with("影视┃")
}

pub fn merge_line(lines: &mut Vec<Value>, vod: &Value, speed: i64, order: i64) {
    let sname = sv(&vod["siteName"]);
    let skey = sv(&vod["siteKey"]);
    if is_excluded_source(&sname, &skey) {
        return;
    }
    let groups = names::parse_play_groups(vod);
    let referer = config::site_for_key(&sv(&vod["siteKey"])).map(|s| origin_of(&s.api)).unwrap_or_default();
    for (flag, eps) in groups {
        let episodes: Vec<Value> = eps
            .iter()
            .filter(|(_, u)| {
                let t = u.trim().to_lowercase();
                t.starts_with("http://") || t.starts_with("https://")
            })
            .map(|(n, u)| json!({ "name": n, "url": u }))
            .collect();
        if episodes.is_empty() {
            continue;
        }
        let id = format!("{}|{}|{}", sv(&vod["siteKey"]), sv(&vod["vodId"]), flag);
        let dup_key = format!("{}|{}|{}", source_base(&sv(&vod["siteName"])), sv(&vod["vodId"]), flag);
        if let Some(ex) = lines.iter_mut().find(|l| sv(&l["id"]) == id) {
            ex["episodes"] = json!(episodes);
            let old = ex["speedMs"].as_i64().unwrap_or(i64::MAX);
            ex["speedMs"] = json!(old.min(speed));
            ex["vod"] = vod.clone();
            continue;
        }
        if lines.iter().any(|l| format!("{}|{}|{}", source_base(&sv(&l["sourceName"])), sv(&l["sourceId"]), sv(&l["flag"])) == dup_key) {
            continue;
        }
        lines.push(json!({
            "id": id, "sourceKey": vod["siteKey"], "sourceId": vod["vodId"], "sourceName": vod["siteName"],
            "flag": flag, "episodes": episodes, "speedMs": speed, "order": order, "vod": vod, "referer": referer
        }));
    }
    // 直连可播流优先；同级别时 order==0（当前点击源）优先，再按延迟升序、语言、order 排序
    lines.sort_by(|a, b| {
        let da = is_direct_playable_line(a);
        let db = is_direct_playable_line(b);
        if da != db {
            return if da { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        let oa = a["order"].as_i64().unwrap_or(0);
        let ob = b["order"].as_i64().unwrap_or(0);
        if (oa == 0 || ob == 0) && oa != ob {
            return if oa == 0 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        let sa_raw = a["speedMs"].as_i64().unwrap_or(0);
        let sb_raw = b["speedMs"].as_i64().unwrap_or(0);
        let sa = if sa_raw > 0 { sa_raw } else { i64::MAX };
        let sb = if sb_raw > 0 { sb_raw } else { i64::MAX };
        sa.cmp(&sb)
            .then_with(|| line_lang_rank(a).cmp(&line_lang_rank(b)))
            .then_with(|| oa.cmp(&ob))
    });
}

struct Cand {
    video: Value,
    speed: i64,
    order: i64,
}

fn enrich(reference: &mut Value, other: &Value) {
    for k in ["typeName", "remarks", "year", "area"] {
        if sv(&reference[k]).is_empty() && !sv(&other[k]).is_empty() {
            reference[k] = other[k].clone();
        }
    }
}

struct State<'a> {
    app: &'a AppHandle,
    token: Value,
    lines: Vec<Value>,
    reported: usize,
    detail_deadline: Instant,
}

impl<'a> State<'a> {
    fn report(&mut self) {
        if self.lines.len() <= self.reported {
            return;
        }
        self.reported = self.lines.len();
        if self.token.is_null() {
            return; // 预取/后台刷新：不向前端推送
        }
        let _ = self.app.emit("detail:partial", json!({ "token": self.token, "lines": self.lines }));
    }

    async fn fetch_details(&mut self, cands: &[Cand]) {
        async fn fetch_one(c: &Cand) -> Option<(Value, i64, i64)> {
            let site = config::site_for_key(&sv(&c.video["siteKey"]))?;
            let t0 = Instant::now();
            let res = cms::detail(&site, &sv(&c.video["vodId"]), 5).await;
            let ms = t0.elapsed().as_millis().max(1) as i64;
            config::record_site_health(&site.key, res.is_ok(), ms as u64);
            let d = res.ok()?;
            if sv(&d["playUrl"]).is_empty() { return None; }
            let measured = if c.speed > 0 { c.speed } else { ms };
            Some((d, measured, c.order))
        }
        let mut pending = FuturesUnordered::new();
        let mut it = cands.iter();
        for c in it.by_ref().take(16) {
            pending.push(fetch_one(c));
        }
        let dl = tokio::time::Instant::from_std(self.detail_deadline);
        let mut batch_hits = 0usize;
        loop {
            let item = match tokio::time::timeout_at(dl, pending.next()).await {
                Ok(Some(res)) => res,
                _ => break,
            };
            if let Some(c) = it.next() {
                pending.push(fetch_one(c));
            }
            if let Some((d, speed, order)) = item {
                merge_line(&mut self.lines, &d, speed, order);
                batch_hits += 1;
                if batch_hits % 2 == 1 {
                    self.report();
                }
            }
        }
        self.report();
    }
}

#[allow(clippy::too_many_arguments)]
fn add_candidate_ex(
    v: &Value,
    speed: i64,
    order: i64,
    video: &Value,
    reference: &Value,
    match_titles: &[String],
    relaxed: bool,
    seen: &mut HashSet<String>,
    strict: &mut Vec<Cand>,
    fuzzy: &mut Vec<Cand>,
) {
    if sv(&v["vodId"]).is_empty() { return; }
    if is_excluded_source(&sv(&v["siteName"]), &sv(&v["siteKey"])) { return; }
    if !sv(&video["siteKey"]).is_empty() && v["siteKey"] == video["siteKey"] && sv(&v["vodId"]) == sv(&video["vodId"]) { return; }
    if !relaxed && is_hk_context(reference) && names::is_mandarin_only(v) { return; }
    let name = sv(&v["name"]);
    let is_strict = match_titles.iter().any(|t| matching::same_title(&name, t));
    let is_fuzzy = !is_strict && match_titles.iter().any(|t| matching::name_matches(&name, t));
    if !is_strict && !is_fuzzy { return; }
    if !relaxed && !matching::compatible(v, reference) { return; }
    if !seen.insert(format!("{}|{}", source_base(&sv(&v["siteName"])), sv(&v["vodId"]))) { return; }
    let c = Cand { video: v.clone(), speed, order };
    if is_strict { strict.push(c) } else { fuzzy.push(c) }
}

pub async fn aggregate(app: &AppHandle, video: &Value, sources: &Value, token: Value) -> Vec<Value> {
    let raw_name = sv(&video["name"]).trim().to_string();
    if raw_name.is_empty() {
        return vec![];
    }
    let search_deadline = Instant::now() + Duration::from_millis(6000);
    let mut st = State { app, token, lines: vec![], reported: 0, detail_deadline: Instant::now() + Duration::from_millis(7500) };
    let max_candidates = 42;
    let mut reference = video.clone();
    let mut match_titles = vec![raw_name.clone()];
    let mut pending: Vec<Cand> = vec![];
    let (mut strict, mut fuzzy): (Vec<Cand>, Vec<Cand>) = (vec![], vec![]);
    let mut seen: HashSet<String> = HashSet::new();

    // 先取当前源详情并记录真实响应延迟
    if !sv(&video["playUrl"]).is_empty() {
        let sp = video["speedMs"]
            .as_i64()
            .filter(|n| *n > 0)
            .unwrap_or_else(|| config::site_latency_score(&sv(&video["siteKey"])) as i64);
        merge_line(&mut st.lines, video, sp, 0);
    } else if !sv(&video["siteKey"]).is_empty() && !sv(&video["vodId"]).is_empty() {
        if let Some(site) = config::site_for_key(&sv(&video["siteKey"])) {
            let t0 = Instant::now();
            let res = cms::detail(&site, &sv(&video["vodId"]), 5).await;
            let ms = t0.elapsed().as_millis().max(1) as i64;
            config::record_site_health(&site.key, res.is_ok(), ms as u64);
            if let Ok(d) = res {
                enrich(&mut reference, &d);
                if !sv(&d["playUrl"]).is_empty() { merge_line(&mut st.lines, &d, ms, 0); }
            }
        }
        if st.lines.is_empty() {
            pending.push(Cand { video: video.clone(), speed: 0, order: 0 });
        }
    }
    st.report();

    let srcs: Vec<Value> = sources.as_array().cloned().unwrap_or_default();
    let doubanr = video["doubanResolved"].as_bool() == Some(true);
    if !srcs.is_empty() && (srcs.len() > 1 || doubanr) {
        if let Some(me) = srcs.iter().find(|s| s["siteKey"] == video["siteKey"] && sv(&s["vodId"]) == sv(&video["vodId"])) {
            enrich(&mut reference, me);
        }
        for (i, s) in srcs.iter().enumerate() {
            let sp = s["speedMs"].as_i64().filter(|n| *n > 0).unwrap_or(i as i64 + 1);
            add_candidate_ex(s, sp, i as i64 + 1, video, &reference, &match_titles, false, &mut seen, &mut strict, &mut fuzzy);
        }
        if srcs.len() > 1 || !strict.is_empty() || !fuzzy.is_empty() {
            let mut first: Vec<Cand> = std::mem::take(&mut pending);
            first.extend(std::mem::take(&mut strict));
            first.extend(std::mem::take(&mut fuzzy));
            first.truncate(max_candidates);
            st.fetch_details(&first).await;
        }
    }

    // 第一轮全源搜索补线路
    let mut found = search::search_all_sources_with_aliases(&raw_name, &match_titles, Some(search_deadline), false).await;
    if let Some(me) = found.iter().find(|v| !sv(&video["siteKey"]).is_empty() && v["siteKey"] == video["siteKey"] && sv(&v["vodId"]) == sv(&video["vodId"])) {
        enrich(&mut reference, me);
    }
    found.sort_by_key(|v| v["speedMs"].as_i64().unwrap_or(0));
    for (i, v) in found.iter().enumerate() {
        let sp = v["speedMs"].as_i64().unwrap_or(0);
        // 若 ac=detail 搜索已直接携带 playUrl，直接合并线路并立即推送，免去二次详情请求
        if !sv(&v["playUrl"]).is_empty()
            && !is_excluded_source(&sv(&v["siteName"]), &sv(&v["siteKey"]))
            && match_titles.iter().any(|t| matching::same_title(&sv(&v["name"]), t) || matching::name_matches(&sv(&v["name"]), t))
            && matching::compatible(v, &reference)
        {
            merge_line(&mut st.lines, v, sp, i as i64 + 1);
            continue;
        }
        add_candidate_ex(v, sp, i as i64 + 1, video, &reference, &match_titles, false, &mut seen, &mut strict, &mut fuzzy);
    }
    st.report();
    let mut last: Vec<Cand> = pending;
    last.extend(std::mem::take(&mut strict));
    last.extend(std::mem::take(&mut fuzzy));
    last.truncate(max_candidates);
    st.detail_deadline = Instant::now() + Duration::from_millis(5500);
    st.fetch_details(&last).await;

    // 第二轮兜底召回：若首轮仍无可用线路，放宽年份/分类过滤 + 尝试主标题、豆瓣港台别名/原名与冷却源兜底
    if st.lines.is_empty() {
        let mut rescue_strict = Vec::new();
        let mut rescue_fuzzy = Vec::new();
        for (i, v) in found.iter().enumerate() {
            let sp = v["speedMs"].as_i64().unwrap_or(0);
            if !sv(&v["playUrl"]).is_empty()
                && !is_excluded_source(&sv(&v["siteName"]), &sv(&v["siteKey"]))
                && match_titles.iter().any(|t| matching::same_title(&sv(&v["name"]), t) || matching::name_matches(&sv(&v["name"]), t))
            {
                merge_line(&mut st.lines, v, sp, i as i64 + 1);
                continue;
            }
            add_candidate_ex(v, sp, i as i64 + 1, video, &reference, &match_titles, true, &mut seen, &mut rescue_strict, &mut rescue_fuzzy);
        }
        st.report();
        let mut rescue: Vec<Cand> = rescue_strict;
        rescue.extend(rescue_fuzzy);
        rescue.truncate(24);
        if !rescue.is_empty() {
            st.detail_deadline = Instant::now() + Duration::from_millis(4500);
            st.fetch_details(&rescue).await;
        }
    }

    if st.lines.is_empty() {
        let mut alt_queries: Vec<String> = Vec::new();
        let stripped = raw_name
            .split(['：', ':', '(', '（'])
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if stripped.chars().count() >= 2 && stripped != raw_name {
            alt_queries.push(stripped);
        }
        let aliases = douban::fetch_title_aliases(&raw_name).await;
        for al in aliases {
            if !match_titles.iter().any(|x| x.eq_ignore_ascii_case(&al)) {
                match_titles.push(al.clone());
                alt_queries.push(al);
            }
        }
        // 如果没有任何别名，也要用原名放开冷却站再捞一次
        if alt_queries.is_empty() {
            alt_queries.push(raw_name.clone());
        }
        for aq in alt_queries.into_iter().take(3) {
            if !st.lines.is_empty() {
                break;
            }
            let dl = Instant::now() + Duration::from_millis(4500);
            let mut alt_found = search::search_all_sources_with_aliases(&aq, &match_titles, Some(dl), true).await;
            alt_found.sort_by_key(|v| v["speedMs"].as_i64().unwrap_or(0));
            let (mut s2, mut f2) = (Vec::new(), Vec::new());
            for (i, v) in alt_found.iter().enumerate() {
                let sp = v["speedMs"].as_i64().unwrap_or(0);
                if !sv(&v["playUrl"]).is_empty()
                    && !is_excluded_source(&sv(&v["siteName"]), &sv(&v["siteKey"]))
                    && match_titles.iter().any(|t| matching::same_title(&sv(&v["name"]), t) || matching::name_matches(&sv(&v["name"]), t))
                {
                    merge_line(&mut st.lines, v, sp, i as i64 + 1);
                    continue;
                }
                add_candidate_ex(v, sp, i as i64 + 1, video, &reference, &match_titles, true, &mut seen, &mut s2, &mut f2);
            }
            st.report();
            let mut batch = s2;
            batch.extend(f2);
            batch.truncate(24);
            if !batch.is_empty() {
                st.detail_deadline = Instant::now() + Duration::from_millis(4500);
                st.fetch_details(&batch).await;
            }
        }
    }

    st.lines
}

pub async fn ipc_aggregate(app: &AppHandle, args: &Value) -> Value {
    if !config::ensure_config_loaded() {
        return json!({ "ok": false, "error": "配置未加载" });
    }
    let mut video = args["video"].clone();
    let mut sources = args["sources"].clone();
    // 豆瓣/目录影片不再直接一刀切拒绝：自动先解析源，解析不到也继续走别名与全源兜底
    if (video["catalog"].as_bool() == Some(true) || !sv(&video["doubanId"]).is_empty())
        && sv(&video["siteKey"]).is_empty()
    {
        let resolved = douban::resolve(&video).await;
        if resolved["ok"].as_bool() == Some(true) {
            if resolved["video"].is_object() {
                video = resolved["video"].clone();
            }
            if resolved["sources"].is_array() {
                sources = resolved["sources"].clone();
            }
        }
    }
    let key = cache_key(&video);
    if let Some((lines, fresh)) = cache_get(&CACHE.lock(), &key, Instant::now()) {
        if !fresh {
            spawn_refresh(app, &video, &sources, key);
        }
        return json!({ "ok": true, "video": video, "lines": lines, "cached": true });
    }
    let lines = aggregate(app, &video, &sources, args["token"].clone()).await;
    if lines.is_empty() {
        return json!({ "ok": false, "error": "没有可用播放源", "lines": [] });
    }
    cache_put(&mut CACHE.lock(), key, lines.clone(), Instant::now());
    json!({ "ok": true, "video": video, "lines": lines })
}

// ------------------------------------------------------------ 预取缓存（SWR）

const FRESH: Duration = Duration::from_secs(600);
const STALE_OK: Duration = Duration::from_secs(3600);
const CACHE_MAX: usize = 64;

type LineCache = HashMap<String, (Instant, Vec<Value>)>;
static CACHE: Lazy<Mutex<LineCache>> = Lazy::new(|| Mutex::new(HashMap::new()));
static INFLIGHT: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));
static PREFETCH_SLOTS: Lazy<tokio::sync::Semaphore> = Lazy::new(|| tokio::sync::Semaphore::new(2));

fn cache_key(video: &Value) -> String {
    let sk = sv(&video["siteKey"]);
    let vid = sv(&video["vodId"]);
    if !sk.is_empty() && !vid.is_empty() {
        format!("{}|{}", sk, vid)
    } else {
        format!("name|{}", names::normalize_name(&sv(&video["name"]), false))
    }
}

/// 返回 (线路, 是否新鲜)；超过 STALE_OK 视为未命中
fn cache_get(m: &LineCache, key: &str, now: Instant) -> Option<(Vec<Value>, bool)> {
    let (at, lines) = m.get(key)?;
    let age = now.saturating_duration_since(*at);
    if age > STALE_OK {
        return None;
    }
    Some((lines.clone(), age <= FRESH))
}

fn cache_put(m: &mut LineCache, key: String, lines: Vec<Value>, now: Instant) {
    m.retain(|_, (at, _)| now.saturating_duration_since(*at) <= STALE_OK);
    while m.len() >= CACHE_MAX {
        let oldest = m.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                m.remove(&k);
            }
            None => break,
        }
    }
    m.insert(key, (now, lines));
}

/// 后台聚合并写缓存；同一影片同时只跑一个，全局最多 2 个并发
fn spawn_refresh(app: &AppHandle, video: &Value, sources: &Value, key: String) {
    if !INFLIGHT.lock().insert(key.clone()) {
        return;
    }
    let (app, video, sources) = (app.clone(), video.clone(), sources.clone());
    tokio::spawn(async move {
        if let Ok(_permit) = PREFETCH_SLOTS.acquire().await {
            let lines = aggregate(&app, &video, &sources, Value::Null).await;
            if !lines.is_empty() {
                cache_put(&mut CACHE.lock(), key.clone(), lines, Instant::now());
            }
        }
        INFLIGHT.lock().remove(&key);
    });
}

/// 悬停/可视区预取：已有新鲜缓存则什么都不做
pub fn ipc_prefetch(app: &AppHandle, args: &Value) -> Value {
    let video = &args["video"];
    if sv(&video["name"]).is_empty() || video["catalog"].as_bool() == Some(true) || !sv(&video["doubanId"]).is_empty() || !config::ensure_config_loaded() {
        return json!({ "ok": false });
    }
    let key = cache_key(video);
    if matches!(cache_get(&CACHE.lock(), &key, Instant::now()), Some((_, true))) {
        return json!({ "ok": true, "cached": true });
    }
    spawn_refresh(app, video, &args["sources"], key);
    json!({ "ok": true })
}

static ACTORS_CACHE: Lazy<Mutex<HashMap<String, Vec<Value>>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static ACTOR_WORKS_CACHE: Lazy<Mutex<HashMap<String, Vec<Value>>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static PHOTOS_CACHE: Lazy<Mutex<HashMap<String, Vec<String>>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// 获取影片主演列表（含豆瓣头像封面与角色名，使用 /credits 接口真实头像 + 内存秒开缓存）
pub async fn ipc_actors(args: &Value) -> Value {
    let title = sv(&args["title"]).trim().to_string();
    let fallback_actor = sv(&args["actor"]).trim().to_string();
    let cache_k = format!("{}|{}", title, fallback_actor);
    if !title.is_empty() {
        if let Some(cached) = ACTORS_CACHE.lock().get(&cache_k).cloned() {
            return json!({ "ok": true, "actors": cached, "cached": true });
        }
    }
    let mut actors: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();

    if !title.is_empty() {
        let enc: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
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
            let qn = names::normalize_name(&title, false);
            let picked = items.and_then(|arr| {
                arr.iter()
                    .find(|it| names::normalize_name(&sv(&it["target"]["title"]), false) == qn)
                    .or_else(|| arr.first())
            });
            let sid = picked.map(|it| sv(&it["target"]["id"])).unwrap_or_default();
            let stype = picked.map(|it| sv(&it["target_type"])).unwrap_or_else(|| "movie".into());
            if !sid.is_empty() {
                let kind = if stype == "tv" { "tv" } else { "movie" };
                let c_url = format!("https://m.douban.com/rexxar/api/v2/{}/{}/credits", kind, sid);
                let alt_kind = if kind == "movie" { "tv" } else { "movie" };
                let c_res = match http::fetch_json(&c_url, &opts).await {
                    Ok(cv) if cv["items"].as_array().map(|a| !a.is_empty()).unwrap_or(false) => Ok(cv),
                    _ => http::fetch_json(&format!("https://m.douban.com/rexxar/api/v2/{}/{}/credits", alt_kind, sid), &opts).await,
                };
                if let Ok(cv) = c_res {
                    if let Some(arr) = cv["items"].as_array() {
                        for a in arr.iter().take(16) {
                            let cat = sv(&a["category"]);
                            if !cat.is_empty() && cat != "演员" && cat != "导演" { continue; }
                            let name = sv(&a["name"]).trim().to_string();
                            if name.is_empty() || !seen.insert(name.clone()) { continue; }
                            let cid = sv(&a["id"]).trim().to_string();
                            let av = sv(&a["avatar"]["large"]);
                            let av = if av.is_empty() { sv(&a["avatar"]["normal"]) } else { av };
                            let avatar = if av.is_empty() { String::new() } else { douban::poster(&av) };
                            let role = sv(&a["simple_character"]);
                            let role = if role.is_empty() { cat } else { role };
                            actors.push(json!({ "id": cid, "name": name, "avatar": avatar, "role": role }));
                            if actors.len() >= 12 { break; }
                        }
                    }
                }
            }
        }
    }

    if actors.is_empty() && !fallback_actor.is_empty() {
        for part in fallback_actor.split(|c| c == ',' || c == '，' || c == '/' || c == '、') {
            let name = part.trim().to_string();
            if !name.is_empty() && seen.insert(name.clone()) {
                actors.push(json!({ "id": "", "name": name, "avatar": "", "role": "主演" }));
                if actors.len() >= 12 { break; }
            }
        }
    }

    // 对仍缺少头像的演员，并发用豆瓣影人搜索补全真实头像与 celebrityId
    let missing_idx: Vec<(usize, String)> = actors
        .iter()
        .enumerate()
        .filter(|(_, a)| sv(&a["avatar"]).is_empty())
        .take(8)
        .map(|(i, a)| (i, sv(&a["name"])))
        .collect();
    if !missing_idx.is_empty() {
        let opts_c = http::Opts {
            headers: vec![
                ("Referer".into(), "https://m.douban.com/".into()),
                ("User-Agent".into(), "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15".into()),
            ],
            timeout_secs: 2,
            ..Default::default()
        };
        let futs = missing_idx.into_iter().map(|(idx, name)| {
            let opts_k = opts_c.clone();
            async move {
                let enc: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
                let u = format!("https://m.douban.com/rexxar/api/v2/search?q={}&type=celebrity", enc);
                let Ok(v) = http::fetch_json(&u, &opts_k).await else { return None; };
                let arr = v["subjects"]["items"].as_array().or_else(|| v["contents"]["items"].as_array())?;
                let first = arr.first()?;
                let cid = sv(&first["target"]["id"]);
                let raw = sv(&first["target"]["cover_url"]);
                let raw = if raw.is_empty() { sv(&first["target"]["pic"]["normal"]) } else { raw };
                let avatar = if raw.is_empty() { String::new() } else { douban::poster(&raw) };
                Some((idx, cid, avatar))
            }
        });
        for res in join_all(futs).await.into_iter().flatten() {
            let (idx, cid, avatar) = res;
            if let Some(a) = actors.get_mut(idx) {
                if sv(&a["id"]).is_empty() && !cid.is_empty() {
                    a["id"] = json!(cid);
                }
                if !avatar.is_empty() {
                    a["avatar"] = json!(avatar);
                }
            }
        }
    }

    if !title.is_empty() && !actors.is_empty() {
        let mut c = ACTORS_CACHE.lock();
        if c.len() >= 256 { c.clear(); }
        c.insert(cache_k, actors.clone());
    }
    json!({ "ok": true, "actors": actors })
}

/// 获取影片 3-8 张高清剧照预览图（带内存秒开缓存）
pub async fn ipc_photos(args: &Value) -> Value {
    let title = sv(&args["title"]).trim().to_string();
    let douban_id = sv(&args["doubanId"]).trim().to_string();
    let cache_k = if !douban_id.is_empty() { douban_id.clone() } else { title.clone() };
    if cache_k.is_empty() {
        return json!({ "ok": false, "photos": [] });
    }
    if let Some(cached) = PHOTOS_CACHE.lock().get(&cache_k).cloned() {
        return json!({ "ok": true, "photos": cached, "cached": true });
    }
    let opts = http::Opts {
        headers: vec![
            ("Referer".into(), "https://m.douban.com/".into()),
            ("User-Agent".into(), "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15".into()),
        ],
        timeout_secs: 3,
        ..Default::default()
    };
    let mut sid = douban_id;
    let mut kind = "movie".to_string();
    if sid.is_empty() && !title.is_empty() {
        let enc: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
        let s_url = format!("https://m.douban.com/rexxar/api/v2/search?q={}&type=movie", enc);
        if let Ok(v) = http::fetch_json(&s_url, &opts).await {
            let items = v["subjects"]["items"].as_array().or_else(|| v["contents"]["items"].as_array());
            let qn = names::normalize_name(&title, false);
            if let Some(picked) = items.and_then(|arr| {
                arr.iter()
                    .find(|it| names::normalize_name(&sv(&it["target"]["title"]), false) == qn)
                    .or_else(|| arr.first())
            }) {
                sid = sv(&picked["target"]["id"]);
                let st = sv(&picked["target_type"]);
                if st == "tv" { kind = "tv".into(); }
            }
        }
    }
    let mut photos: Vec<String> = Vec::new();
    if !sid.is_empty() {
        let p_url = format!("https://m.douban.com/rexxar/api/v2/{}/{}/photos?count=8", kind, sid);
        let alt_kind = if kind == "movie" { "tv" } else { "movie" };
        let res = match http::fetch_json(&p_url, &opts).await {
            Ok(pv) if pv["photos"].as_array().map(|a| !a.is_empty()).unwrap_or(false) => Ok(pv),
            _ => http::fetch_json(&format!("https://m.douban.com/rexxar/api/v2/{}/{}/photos?count=8", alt_kind, sid), &opts).await,
        };
        if let Ok(pv) = res {
            if let Some(arr) = pv["photos"].as_array() {
                for p in arr.iter().take(8) {
                    let u = sv(&p["image"]["normal"]["url"]);
                    let u = if u.is_empty() { sv(&p["image"]["small"]["url"]) } else { u };
                    if !u.is_empty() {
                        photos.push(douban::poster(&u));
                    }
                }
            }
        }
    }
    if !photos.is_empty() {
        let mut c = PHOTOS_CACHE.lock();
        if c.len() >= 256 { c.clear(); }
        c.insert(cache_k, photos.clone());
    }
    json!({ "ok": true, "photos": photos })
}

/// 查询某位演员的全部相关作品（豆瓣影人作品直连 + 健康快站并发搜索，秒级返回且全部带封面）
pub async fn ipc_actor_works(args: &Value) -> Value {
    let actor = sv(&args["actor"]).trim().to_string();
    let cid = sv(&args["celebrityId"]).trim().to_string();
    if actor.is_empty() {
        return json!({ "ok": false, "error": "缺少演员名称" });
    }
    let cache_k = format!("{}|{}", actor, cid);
    if let Some(cached) = ACTOR_WORKS_CACHE.lock().get(&cache_k).cloned() {
        return json!({ "ok": true, "actor": actor, "items": cached, "cached": true });
    }

    let opts = http::Opts {
        headers: vec![
            ("Referer".into(), "https://m.douban.com/".into()),
            ("User-Agent".into(), "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15".into()),
        ],
        timeout_secs: 3,
        ..Default::default()
    };
    let db_fut = async {
        let mut resolved_cid = cid.clone();
        if resolved_cid.is_empty() {
            let enc: String = url::form_urlencoded::byte_serialize(actor.as_bytes()).collect();
            let u = format!("https://m.douban.com/rexxar/api/v2/search?q={}&type=celebrity", enc);
            if let Ok(v) = http::fetch_json(&u, &opts).await {
                if let Some(arr) = v["subjects"]["items"].as_array().or_else(|| v["contents"]["items"].as_array()) {
                    if let Some(first) = arr.first() {
                        resolved_cid = sv(&first["target"]["id"]);
                    }
                }
            }
        }
        if resolved_cid.is_empty() {
            return vec![];
        }
        let w_url = format!("https://m.douban.com/rexxar/api/v2/celebrity/{}/works?count=24", resolved_cid);
        let Ok(wv) = http::fetch_json(&w_url, &opts).await else { return vec![]; };
        let mut out = Vec::new();
        if let Some(arr) = wv["works"].as_array() {
            for item in arr {
                let w = &item["work"];
                let name = sv(&w["title"]).trim().to_string();
                let id = sv(&w["id"]).trim().to_string();
                let raw_pic = sv(&w["pic"]["normal"]);
                let raw_pic = if raw_pic.is_empty() { sv(&w["cover_url"]) } else { raw_pic };
                if name.is_empty() || id.is_empty() || raw_pic.is_empty() { continue; }
                let pic = douban::poster(&raw_pic);
                let year = sv(&w["year"]);
                let rating = w["rating"]["value"].as_f64().unwrap_or(0.0);
                let remarks = if rating > 0.0 { format!("豆瓣 {:.1}", rating) } else { sv(&w["card_subtitle"]) };
                out.push(json!({
                    "vodId": format!("db:{}", id),
                    "doubanId": id,
                    "name": name,
                    "pic": pic,
                    "year": year,
                    "remarks": remarks,
                    "siteKey": "douban",
                    "siteName": "豆瓣影视",
                    "typeName": sv(&w["type"]),
                }));
            }
        }
        out
    };

    // 同时仅探测最快健康的 10 个 CMS 站点（2.5s 上限），不扫死站
    let cms_fut = async {
        let mut sites: Vec<config::Site> = config::current_sites()
            .into_iter()
            .filter(|s| !config::is_site_in_cooldown(&s.key))
            .collect();
        sites.sort_by_key(|s| config::site_latency_score(&s.key));
        sites.truncate(10);
        let futs = sites.into_iter().map(|s| {
            let q = actor.clone();
            async move {
                let t0 = Instant::now();
                let r = cms::search(&s, &q, 1, 3).await;
                config::record_site_health(&s.key, r.is_ok(), t0.elapsed().as_millis() as u64);
                r.unwrap_or_default()
            }
        });
        let batches = tokio::time::timeout(Duration::from_millis(2600), join_all(futs)).await.unwrap_or_default();
        batches.into_iter().flatten().filter(|v| !config::is_adult_video(v)).collect::<Vec<Value>>()
    };

    let (db_works, cms_works) = tokio::join!(db_fut, cms_fut);
    let mut items: Vec<Value> = Vec::new();
    let mut seen_names = HashSet::new();
    for mut v in cms_works {
        let name = sv(&v["name"]).trim().to_string();
        if name.is_empty() { continue; }
        let norm = names::normalize_name(&name, false);
        if norm.is_empty() || !seen_names.insert(norm) { continue; }
        if crate::pan::is_bad_cover(&sv(&v["pic"])) {
            if let Some(m) = db_works.iter().find(|d| names::normalize_name(&sv(&d["name"]), false) == names::normalize_name(&name, false)) {
                v["pic"] = m["pic"].clone();
            }
        }
        if !crate::pan::is_bad_cover(&sv(&v["pic"])) {
            items.push(v);
        }
    }
    for v in db_works {
        let norm = names::normalize_name(&sv(&v["name"]), false);
        if norm.is_empty() || !seen_names.insert(norm) { continue; }
        items.push(v);
    }
    // 同步只应用已有封面缓存（毫秒级返回），豆瓣封面匹配放后台继续补
    crate::pan::enrich_covers_fast(&mut items);
    let bg_items = items.clone();
    tokio::spawn(async move {
        crate::pan::enrich_covers_bg(bg_items).await;
    });
    items.retain(|v| !crate::pan::is_bad_cover(&sv(&v["pic"])));

    if !items.is_empty() {
        let mut c = ACTOR_WORKS_CACHE.lock();
        if c.len() >= 128 { c.clear(); }
        c.insert(cache_k, items.clone());
    }
    json!({ "ok": true, "actor": actor, "items": items })
}

#[cfg(test)]
mod prefetch_tests {
    use super::*;

    #[test]
    fn swr_fresh_stale_expired() {
        let t0 = Instant::now();
        let mut m: LineCache = HashMap::new();
        cache_put(&mut m, "a|1".into(), vec![json!({"id": 1})], t0);
        assert_eq!(cache_get(&m, "a|1", t0 + Duration::from_secs(599)).map(|r| r.1), Some(true));
        assert_eq!(cache_get(&m, "a|1", t0 + Duration::from_secs(601)).map(|r| r.1), Some(false));
        assert!(cache_get(&m, "a|1", t0 + Duration::from_secs(3601)).is_none());
        assert!(cache_get(&m, "zzz", t0).is_none());
    }

    #[test]
    fn cache_is_bounded_and_evicts_oldest() {
        let t0 = Instant::now();
        let mut m: LineCache = HashMap::new();
        for i in 0..(CACHE_MAX + 10) {
            cache_put(&mut m, format!("s|{}", i), vec![], t0 + Duration::from_millis(i as u64));
        }
        assert!(m.len() <= CACHE_MAX);
        assert!(!m.contains_key("s|0"));
        assert!(m.contains_key(&format!("s|{}", CACHE_MAX + 9)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vod(site: &str, id: &str, from: &str, url: &str) -> Value {
        json!({ "siteKey": site, "siteName": format!("1-{}", site), "vodId": id, "playFrom": from, "playUrl": url })
    }

    #[test]
    fn merge_dedups_and_orders_current_source_first() {
        let mut lines = vec![];
        merge_line(&mut lines, &vod("b", "2", "m3u8", "第1集$http://b/1.m3u8"), 100, 1);
        merge_line(&mut lines, &vod("a", "1", "m3u8", "第1集$http://a/1.m3u8"), 900, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["sourceKey"], "a", "order==0 的当前源应排最前");
        // 同 id 再来一次：更新剧集并取更小速度，不新增
        merge_line(&mut lines, &vod("b", "2", "m3u8", "第1集$http://b/new.m3u8"), 50, 1);
        assert_eq!(lines.len(), 2);
        let b = lines.iter().find(|l| l["sourceKey"] == "b").unwrap();
        assert_eq!(b["speedMs"], 50);
        assert_eq!(b["episodes"][0]["url"], "http://b/new.m3u8");
    }

    #[test]
    fn merge_skips_same_source_name_same_vod_flag() {
        let mut lines = vec![];
        let mut a = vod("a", "1", "x", "e$http://a/1");
        merge_line(&mut lines, &a, 10, 1);
        a["siteKey"] = json!("a2"); // 站点 key 不同但站名、vodId、线路相同
        a["siteName"] = json!("9-a");
        merge_line(&mut lines, &a, 20, 2);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn source_base_strips_leading_number() {
        assert_eq!(source_base("12-ABC"), "abc");
        assert_eq!(source_base("Abc"), "abc");
    }
}
