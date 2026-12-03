//! 详情页线路聚合。对应 main.js 的 mergeLine / aggregate / detail:aggregate。

use crate::{cms, config, douban, http, matching, names, search};
use futures_util::future::join_all;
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

pub fn merge_line(lines: &mut Vec<Value>, vod: &Value, speed: i64, order: i64) {
    let groups = names::parse_play_groups(vod);
    let referer = config::site_for_key(&sv(&vod["siteKey"])).map(|s| origin_of(&s.api)).unwrap_or_default();
    for (flag, eps) in groups {
        let id = format!("{}|{}|{}", sv(&vod["siteKey"]), sv(&vod["vodId"]), flag);
        let dup_key = format!("{}|{}|{}", source_base(&sv(&vod["siteName"])), sv(&vod["vodId"]), flag);
        let episodes: Vec<Value> = eps.iter().map(|(n, u)| json!({ "name": n, "url": u })).collect();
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
    // 稳定排序：粤语优先，其次 order==0（当前源），其次速度，其次 order
    lines.sort_by(|a, b| {
        let (la, lb) = (line_lang_rank(a), line_lang_rank(b));
        if la != lb && (la == 0 || lb == 0 || la == 2 || lb == 2) {
            return la.cmp(&lb);
        }
        let (oa, ob) = (a["order"].as_i64().unwrap_or(0), b["order"].as_i64().unwrap_or(0));
        if (oa == 0 || ob == 0) && oa != ob {
            return if oa == 0 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        let (sa, sb) = (a["speedMs"].as_i64().unwrap_or(0), b["speedMs"].as_i64().unwrap_or(0));
        sa.cmp(&sb).then(oa.cmp(&ob))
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
        for chunk in cands.chunks(4) {
            if Instant::now() >= self.detail_deadline {
                break;
            }
            let results = join_all(chunk.iter().map(|c| async move {
                let site = match config::site_for_key(&sv(&c.video["siteKey"])) {
                    Some(s) => s,
                    None => {
                        log::warn!("[detail] 候选站点 key 未配置，跳过该候选: {}", sv(&c.video["siteKey"]));
                        return None;
                    }
                };
                let d = match cms::detail(&site, &sv(&c.video["vodId"]), 5).await {
                    Ok(d) => d,
                    Err(e) => {
                        log::warn!("[detail] 获取详情失败，跳过该候选: {}", e);
                        return None;
                    }
                };
                if sv(&d["playUrl"]).is_empty() { return None; }
                Some((d, c.speed, c.order))
            })).await;
            for (d, speed, order) in results.into_iter().flatten() {
                merge_line(&mut self.lines, &d, speed, order);
            }
            self.report();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_candidate(v: &Value, speed: i64, order: i64, video: &Value, reference: &Value, seen: &mut HashSet<String>, strict: &mut Vec<Cand>, fuzzy: &mut Vec<Cand>) {
    if sv(&v["vodId"]).is_empty() { return; }
    if v["siteKey"] == video["siteKey"] && sv(&v["vodId"]) == sv(&video["vodId"]) { return; }
    if is_hk_context(reference) && names::is_mandarin_only(v) { return; }
    let name = sv(&v["name"]);
    let rname = sv(&reference["name"]);
    let is_strict = matching::same_title(&name, &rname);
    if !is_strict && !matching::name_matches(&name, &rname) { return; }
    if !matching::compatible(v, reference) { return; }
    if !seen.insert(format!("{}|{}", source_base(&sv(&v["siteName"])), sv(&v["vodId"]))) { return; }
    let c = Cand { video: v.clone(), speed, order };
    if is_strict { strict.push(c) } else { fuzzy.push(c) }
}

pub async fn aggregate(app: &AppHandle, video: &Value, sources: &Value, token: Value) -> Vec<Value> {
    if sv(&video["name"]).is_empty() {
        return vec![];
    }
    let search_deadline = Instant::now() + Duration::from_secs(22);
    let mut st = State { app, token, lines: vec![], reported: 0, detail_deadline: Instant::now() + Duration::from_secs(45) };
    let max_candidates = 20;
    let mut reference = video.clone();
    let mut pending: Vec<Cand> = vec![];
    let (mut strict, mut fuzzy): (Vec<Cand>, Vec<Cand>) = (vec![], vec![]);
    let mut seen: HashSet<String> = HashSet::new();

    // 先取当前源详情，保证详情页几秒内就有可播线路
    if !sv(&video["playUrl"]).is_empty() {
        merge_line(&mut st.lines, video, 0, 0);
    } else {
        if let Some(site) = config::site_for_key(&sv(&video["siteKey"])) {
            if let Ok(d) = cms::detail(&site, &sv(&video["vodId"]), 5).await {
                enrich(&mut reference, &d);
                if !sv(&d["playUrl"]).is_empty() { merge_line(&mut st.lines, &d, 0, 0); }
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
        for (i, s) in srcs.iter().take(max_candidates).enumerate() {
            let sp = s["speedMs"].as_i64().filter(|n| *n > 0).unwrap_or(i as i64 + 1);
            add_candidate(s, sp, i as i64 + 1, video, &reference, &mut seen, &mut strict, &mut fuzzy);
        }
        if srcs.len() > 1 {
            let mut first: Vec<Cand> = std::mem::take(&mut pending);
            first.extend(if !strict.is_empty() { std::mem::take(&mut strict) } else { std::mem::take(&mut fuzzy) });
            strict.clear();
            fuzzy.clear();
            st.fetch_details(&first).await;
        }
    }

    // 全源搜索补线路
    let mut found = search::search_all_sources(&sv(&video["name"]), Some(search_deadline)).await;
    if let Some(me) = found.iter().find(|v| v["siteKey"] == video["siteKey"] && sv(&v["vodId"]) == sv(&video["vodId"])) {
        enrich(&mut reference, me);
    }
    found.sort_by_key(|v| v["speedMs"].as_i64().unwrap_or(0));
    for (i, v) in found.iter().take(max_candidates).enumerate() {
        add_candidate(v, v["speedMs"].as_i64().unwrap_or(0), i as i64 + 1, video, &reference, &mut seen, &mut strict, &mut fuzzy);
    }
    let mut last: Vec<Cand> = pending;
    last.extend(if !strict.is_empty() { strict } else { fuzzy });
    st.fetch_details(&last).await;
    st.lines
}

pub async fn ipc_aggregate(app: &AppHandle, args: &Value) -> Value {
    if !config::ensure_config_loaded() {
        return json!({ "ok": false, "error": "配置未加载" });
    }
    let video = &args["video"];
    if video["catalog"].as_bool() == Some(true) || !sv(&video["doubanId"]).is_empty() {
        return json!({ "ok": false, "error": crate::douban::NOT_FOUND });
    }
    let key = cache_key(video);
    if let Some((lines, fresh)) = cache_get(&CACHE.lock(), &key, Instant::now()) {
        if !fresh {
            spawn_refresh(app, video, &args["sources"], key);
        }
        return json!({ "ok": true, "video": video, "lines": lines, "cached": true });
    }
    let lines = aggregate(app, video, &args["sources"], args["token"].clone()).await;
    if !lines.is_empty() {
        cache_put(&mut CACHE.lock(), key, lines.clone(), Instant::now());
    }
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
    format!("{}|{}", sv(&video["siteKey"]), sv(&video["vodId"]))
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

/// 获取影片主演列表（含豆瓣头像封面与角色名，支持 CMS actor 字段兜底）
pub async fn ipc_actors(args: &Value) -> Value {
    let title = sv(&args["title"]).trim().to_string();
    let fallback_actor = sv(&args["actor"]).trim().to_string();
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
            timeout_secs: 4,
            ..Default::default()
        };
        if let Ok(v) = http::fetch_json(&s_url, &opts).await {
            let items = v["subjects"]["items"].as_array().or_else(|| v["contents"]["items"].as_array());
            let qn = names::normalize_name(&title, false);
            let sid = items.and_then(|arr| {
                arr.iter()
                    .find(|it| names::normalize_name(&sv(&it["target"]["title"]), false) == qn)
                    .or_else(|| arr.first())
                    .map(|it| sv(&it["target"]["id"]))
            }).unwrap_or_default();
            if !sid.is_empty() {
                let d_url = format!("https://m.douban.com/rexxar/api/v2/subject/{}", sid);
                if let Ok(dv) = http::fetch_json(&d_url, &opts).await {
                    if let Some(arr) = dv["actors"].as_array() {
                        for a in arr.iter().take(12) {
                            let name = sv(&a["name"]).trim().to_string();
                            if name.is_empty() || !seen.insert(name.clone()) { continue; }
                            let av = sv(&a["avatar"]["large"]);
                            let av = if av.is_empty() { sv(&a["avatar"]["normal"]) } else { av };
                            let avatar = if av.is_empty() { String::new() } else { douban::poster(&av) };
                            let role = a["roles"].as_array().and_then(|r| r.first()).and_then(|x| x.as_str()).unwrap_or("").to_string();
                            actors.push(json!({ "name": name, "avatar": avatar, "role": role }));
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
                actors.push(json!({ "name": name, "avatar": "", "role": "主演" }));
                if actors.len() >= 12 { break; }
            }
        }
    }

    json!({ "ok": true, "actors": actors })
}

/// 查询某位演员的全部相关作品（全站并发搜索）
pub async fn ipc_actor_works(args: &Value) -> Value {
    let actor = sv(&args["actor"]).trim().to_string();
    if actor.is_empty() {
        return json!({ "ok": false, "error": "缺少演员名称" });
    }
    let items = search::search_quiet(&actor).await;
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
