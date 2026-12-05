//! 账号、播放记录/收藏云同步、设备心跳与投屏。对应 main.js 的 sync* / device* / favorites* / state:set。
//! 注意：同步服务地址在原版里是明文 http，服务器同步已移除，默认不再连接任何服务器。
//! syncToken 存于 Windows 凭据库（见 state.rs）。
//!
//! 【已下线，保留 IPC 兼容】本模块里的 sync:/devices:/remote: 系列 IPC 命令为保持与现有 app.js
//! 的调用签名兼容而保留：base()/token() 恒为空，request() 立即返回 Err，不会发起任何网络请求；
//! 除本机防息屏的 device:playing 外，其余命令不改写本机数据。是否删除这组死代码另列「待决策」。

use crate::{config, http, names, proxy, state};
use once_cell::sync::{Lazy, OnceCell};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use parking_lot::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[cfg(windows)] const DEVICE_TYPE: &str = "win";
#[cfg(target_os = "macos")] const DEVICE_TYPE: &str = "mac";
#[cfg(target_os = "linux")] const DEVICE_TYPE: &str = "linux";
#[cfg(target_os = "android")] const DEVICE_TYPE: &str = "android";
#[cfg(target_os = "ios")] const DEVICE_TYPE: &str = "ios";
#[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android", target_os = "ios")))]
const DEVICE_TYPE: &str = "unknown";
const HEARTBEAT: Duration = Duration::from_secs(2);
const PULL_EVERY: Duration = Duration::from_secs(60);

static APP: OnceCell<AppHandle> = OnceCell::new();
static PLAYING: Lazy<Mutex<Option<Value>>> = Lazy::new(|| Mutex::new(None));
static TOMBSTONES: Lazy<Mutex<Vec<Value>>> = Lazy::new(|| Mutex::new(vec![]));
static DISPATCHED: Lazy<Mutex<HashMap<String, Instant>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static UPLOAD_GEN: AtomicU64 = AtomicU64::new(0);
static UPLOAD_PENDING: AtomicBool = AtomicBool::new(false);

fn base() -> String {
    String::new()
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// JS Number(x) || 0。对超界/非有限数值回退为 0，避免 float→i64 饱和转换
/// （如 updatedAt: 1e30 会饱和成 i64::MAX，导致该记录在所有后续合并里永远"最新"，
/// 从而永久锁死同步——见 CHANGELOG 2026-11-30 #1）。
const SAFE_INT_BOUND: f64 = 9_007_199_254_740_992.0; // 2^53，JS Number.MAX_SAFE_INTEGER
fn n(v: &Value) -> i64 {
    let f = match v {
        Value::Number(x) => x.as_f64(),
        Value::String(x) => x.trim().parse::<f64>().ok(),
        _ => None,
    };
    match f {
        Some(f) if f.is_finite() && f.abs() <= SAFE_INT_BOUND => f as i64,
        _ => 0,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_else(|e| {
        log::warn!("[sync] 系统时钟回拨或未初始化: {}", e);
        0
    })
}

fn token() -> String {
    // 服务器账号同步已移除：永远视为未登录，所有同步/心跳逻辑自动空转
    String::new()
}

fn playing() -> bool {
    PLAYING.lock().is_some()
}

// ------------------------------------------------------------ 记录转换（纯函数）

pub fn record_id(site_key: &str, vod_id: &str) -> String {
    format!("{}|{}", site_key, vod_id)
}

pub fn favorite_record_id(f: &Value) -> String {
    format!("fav|{}", s(&f["id"]))
}

fn is_favorite_record(r: &Value) -> bool {
    r["kind"] == "favorite" || s(&r["id"]).starts_with("fav|")
}

pub fn favorite_to_record(f: &Value) -> Value {
    let src = f["sources"].as_array().and_then(|a| a.first()).cloned().unwrap_or(json!({}));
    let vod = s(&src["vodId"]);
    let ts = n(&f["updatedAt"]);
    json!({
        "id": favorite_record_id(f), "kind": "favorite", "name": s(&f["name"]), "pic": s(&f["pic"]),
        "siteKey": s(&src["siteKey"]), "siteName": s(&src["siteName"]), "vodId": vod,
        "flag": "", "episodeIndex": 0, "episodeRemarks": "", "position": 0,
        "updatedAt": if ts == 0 { now_ms() } else { ts }
    })
}

pub fn dedupe_favorites(list: &[Value]) -> Vec<Value> {
    // 单 HashMap 保序（插入序即输出序），避免 order Vec 与 map 双份存储；
    // 更新判定用严格大于（>），同时间戳保留先出现的记录，不再 O(n²) 遍历。
    let mut map: HashMap<String, Value> = HashMap::new();
    for f in list {
        if f.is_null() { continue; }
        let mut key = names::normalize_name(&s(&f["name"]), false);
        if key.is_empty() { key = s(&f["id"]); }
        if key.is_empty() { key = s(&f["name"]); }
        if key.is_empty() { continue; }
        match map.get(&key) {
            Some(prev) if n(&f["updatedAt"]) > n(&prev["updatedAt"]) => { map.insert(key, f.clone()); }
            Some(_) => {}
            None => { map.insert(key, f.clone()); }
        }
    }
    let mut out: Vec<Value> = map.into_values().collect();
    out.sort_by_key(|f| std::cmp::Reverse(n(&f["updatedAt"])));
    out
}

pub fn history_to_records(history: &[Value]) -> Vec<Value> {
    history.iter().filter_map(|h| {
        let v = &h["video"];
        let (site, vod) = (s(&v["siteKey"]), s(&v["vodId"]));
        if site.is_empty() || vod.is_empty() { return None; }
        let name = { let a = s(&h["name"]); if a.is_empty() { s(&v["name"]) } else { a } };
        let pic = { let a = s(&v["pic"]); if a.is_empty() { s(&h["pic"]) } else { a } };
        let ts = n(&h["updatedAt"]);
        let pos = h["position"].as_f64().or_else(|| h["position"].as_str().and_then(|x| x.parse().ok())).unwrap_or(0.0);
        Some(json!({
            "id": record_id(&site, &vod), "name": name, "pic": pic, "siteKey": site, "siteName": s(&v["siteName"]),
            "vodId": vod, "flag": s(&h["lineFlag"]), "episodeIndex": n(&h["epIndex"]), "episodeRemarks": s(&h["epName"]),
            "position": (pos * 1000.0).round() as i64, "updatedAt": if ts == 0 { now_ms() } else { ts }
        }))
    }).collect()
}

/// 返回 (历史, 收藏, 历史合并数, 收藏合并数)；调用方在两个数之和 > 0 时落盘
pub fn merge_records(history: &[Value], favorites: &[Value], records: &[Value]) -> (Vec<Value>, Vec<Value>, i64, i64) {
    let (mut hist_r, mut fav_r) = (vec![], vec![]);
    for r in records {
        if r.is_null() { continue; }
        if is_favorite_record(r) { fav_r.push(r) } else { hist_r.push(r) }
    }
    let deleted: HashSet<String> = hist_r.iter().filter(|r| r["deleted"].as_bool() == Some(true) && !s(&r["id"]).is_empty()).map(|r| s(&r["id"])).collect();
    let mut list = history.to_vec();
    let mut merged = 0;
    if !deleted.is_empty() {
        let before = list.len();
        list.retain(|h| !deleted.contains(&record_id(&s(&h["video"]["siteKey"]), &s(&h["video"]["vodId"]))));
        merged += (before - list.len()) as i64;
    }
    // 预建 record_id → 索引 的 HashMap，循环内 O(1) 查找，取代每条云端记录对 list.iter().position 线性扫描。
    let mut list_idx: HashMap<String, usize> = HashMap::new();
    for (i, h) in list.iter().enumerate() {
        list_idx.insert(record_id(&s(&h["video"]["siteKey"]), &s(&h["video"]["vodId"])), i);
    }
    for r in &hist_r {
        if r["deleted"].as_bool() == Some(true) { continue; }
        let (site, vod) = (s(&r["siteKey"]), s(&r["vodId"]));
        if site.is_empty() || vod.is_empty() { continue; }
        let pos = (n(&r["position"]) as f64 / 1000.0).round() as i64;
        let updated = n(&r["updatedAt"]);
        let key = record_id(&site, &vod);
        let idx = list_idx.get(&key);
        match idx {
            Some(&i) => {
                if updated <= n(&list[i]["updatedAt"]) { continue; }
                let cur = &mut list[i];
                if !s(&r["flag"]).is_empty() {
                    cur["lineFlag"] = r["flag"].clone();
                    cur["lineName"] = if s(&r["siteName"]).is_empty() { cur["lineName"].clone() } else { r["siteName"].clone() };
                }
                if n(&r["episodeIndex"]) > 0 { cur["epIndex"] = json!(n(&r["episodeIndex"])); }
                if !s(&r["episodeRemarks"]).is_empty() { cur["epName"] = r["episodeRemarks"].clone(); }
                cur["position"] = json!(pos);
                cur["updatedAt"] = json!(updated);
                if !s(&r["pic"]).is_empty() && s(&cur["pic"]).is_empty() { cur["pic"] = r["pic"].clone(); }
                merged += 1;
            }
            None => {
                let new_id = record_id(&site, &vod);
                list.push(json!({
                    "id": new_id, "name": s(&r["name"]), "pic": s(&r["pic"]),
                    "video": { "name": s(&r["name"]), "pic": s(&r["pic"]), "siteKey": site, "siteName": s(&r["siteName"]), "vodId": vod },
                    "lineId": "", "lineName": s(&r["siteName"]), "lineFlag": s(&r["flag"]),
                    "epIndex": n(&r["episodeIndex"]), "epName": s(&r["episodeRemarks"]), "epUrl": "",
                    "position": pos, "duration": 0, "updatedAt": if updated == 0 { now_ms() } else { updated }
                }));
                list_idx.insert(key, list.len() - 1);
                merged += 1;
            }
        }
    }
    let mut fav = favorites.to_vec();
    let mut fav_merged = 0;
    if !fav_r.is_empty() {
        // 预建 favorite_record_id → 索引 的 HashMap，循环内 O(1) 查找，避免每条云端记录线性扫描。
        let mut fav_idx: HashMap<String, usize> = HashMap::new();
        for (i, f) in fav.iter().enumerate() {
            fav_idx.insert(favorite_record_id(f), i);
        }
        let mut tombs: HashMap<String, i64> = HashMap::new();
        let mut latest: Vec<(String, &Value)> = vec![];
        for r in &fav_r {
            let id = s(&r["id"]);
            if id.is_empty() { continue; }
            let ts = n(&r["updatedAt"]);
            if r["deleted"].as_bool() == Some(true) {
                let e = tombs.entry(id).or_insert(0);
                *e = (*e).max(ts);
            } else {
                match latest.iter_mut().find(|(i, _)| *i == id) {
                    Some(slot) => { if ts > n(&slot.1["updatedAt"]) { slot.1 = r; } }
                    None => latest.push((id, r)),
                }
            }
        }
        for (id, ts) in &tombs {
            if let Some(&i) = fav_idx.get(id) {
                if n(&fav[i]["updatedAt"]) > *ts { continue; }
                fav.remove(i);
                fav_merged += 1;
                // remove 后索引失效：从后往前移除并重建受影响区间，或直接整体重建（fav 规模小）
                fav_idx.clear();
                for (i, f) in fav.iter().enumerate() {
                    fav_idx.insert(favorite_record_id(f), i);
                }
            }
        }
        for (id, r) in latest {
            let ts = n(&r["updatedAt"]);
            let src = if !s(&r["siteKey"]).is_empty() && !s(&r["vodId"]).is_empty() {
                json!([{ "name": s(&r["name"]), "pic": s(&r["pic"]), "siteKey": s(&r["siteKey"]), "siteName": s(&r["siteName"]), "vodId": s(&r["vodId"]) }])
            } else { Value::Null };
            match fav_idx.get(&id) {
                Some(&i) => {
                    if ts <= n(&fav[i]["updatedAt"]) { continue; }
                    if !s(&r["name"]).is_empty() { fav[i]["name"] = r["name"].clone(); }
                    if !s(&r["pic"]).is_empty() { fav[i]["pic"] = r["pic"].clone(); }
                    if !fav[i]["sources"].is_array() && !src.is_null() { fav[i]["sources"] = src; }
                    fav[i]["updatedAt"] = json!(ts);
                    fav_merged += 1;
                }
                None => {
                    fav.push(json!({
                        "id": id.strip_prefix("fav|").unwrap_or(&id), "name": s(&r["name"]), "pic": s(&r["pic"]),
                        "year": "", "area": "", "typeName": "", "remarks": "", "content": "",
                        "sources": src, "updatedAt": if ts == 0 { now_ms() } else { ts }
                    }));
                    fav_merged += 1;
                }
            }
        }
        if fav_merged > 0 { fav.sort_by_key(|f| std::cmp::Reverse(n(&f["updatedAt"]))); fav_idx.clear(); for (i, f) in fav.iter().enumerate() { fav_idx.insert(favorite_record_id(f), i); } }
    }
    let before = favorites.len();
    let fav = dedupe_favorites(&fav);
    if fav.len() < before { fav_merged += (before - fav.len()) as i64; }
    if merged > 0 || fav_merged > 0 {
        list.sort_by_key(|h| std::cmp::Reverse(n(&h["updatedAt"])));
        list.truncate(500);
    }
    (list, fav, merged, fav_merged)
}

// ------------------------------------------------------------ 网络

async fn request(path: &str, method_post: bool, body: Option<Value>, auth: bool) -> Result<Value, String> {
    if base().is_empty() { return Err("服务器同步已停用".into()); }
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if auth {
        let t = token();
        if t.is_empty() { return Err("请先登录账号".into()); }
        headers.push(("Authorization".into(), format!("Bearer {}", t)));
    }
    let opts = http::Opts { headers, timeout_secs: 12, post_body: if method_post { Some(body.map(|b| b.to_string()).unwrap_or_else(|| "{}".into())) } else { None }, ..Default::default() };
    let r = http::request(&format!("{}{}", base(), path), &opts).await?;
    let data: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
    if !r.ok() || data["ok"] != true {
        return Err(data["error"].as_str().map(|e| e.to_string()).unwrap_or_else(|| format!("网络错误 {}", r.status)));
    }
    Ok(data)
}

fn notify(status: &str) {
    if let Some(app) = APP.get() {
        let st = state::snapshot();
        let _ = app.emit("sync:updated", json!({ "history": st["history"], "favorites": st["favorites"], "status": status }));
    }
}

pub async fn upload() -> Value {
    if token().is_empty() { return json!({ "ok": false, "error": "请先登录账号" }); }
    let st = state::snapshot();
    let mut records = history_to_records(st["history"].as_array().map(|a| a.as_slice()).unwrap_or(&[]));
    records.extend(st["favorites"].as_array().map(|a| a.iter().filter(|f| !s(&f["id"]).is_empty()).map(favorite_to_record).collect::<Vec<_>>()).unwrap_or_default());
    let tombs = TOMBSTONES.lock().clone();
    let count = records.len() + tombs.len();
    records.extend(tombs);
    match request("/sync", true, Some(json!({ "records": records })), true).await {
        Ok(d) => { TOMBSTONES.lock().clear(); json!({ "ok": true, "count": count, "username": d["username"] }) }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

pub async fn download(silent: bool) -> Value {
    if token().is_empty() { return json!({ "ok": false, "error": "请先登录账号" }); }
    let st = state::snapshot();
    if playing() { return json!({ "ok": true, "merged": 0, "history": st["history"], "favorites": st["favorites"] }); }
    match request("/sync", false, None, true).await {
        Ok(d) => {
            let records = d["records"].as_array().cloned().unwrap_or_default();
            let empty = vec![];
            let (h, f, m, fm) = merge_records(st["history"].as_array().unwrap_or(&empty), st["favorites"].as_array().unwrap_or(&empty), &records);
            if m > 0 || fm > 0 {
                state::save(&json!({ "history": h, "favorites": f }));
                let msg = if silent { String::new() } else if fm > 0 { format!("已同步 {} 条播放记录 · {} 部收藏", m, fm) } else { format!("已同步 {} 条播放记录", m) };
                notify(&msg);
            }
            let now = state::snapshot();
            json!({ "ok": true, "merged": m, "favMerged": fm, "history": now["history"], "favorites": now["favorites"] })
        }
        Err(e) => {
            if !silent { notify(&format!("同步失败：{}", e)); }
            let now = state::snapshot();
            json!({ "ok": false, "error": e, "history": now["history"], "favorites": now["favorites"] })
        }
    }
}

/// 记录变化后延迟 4 秒上传；播放中先挂起
pub fn schedule_upload() {
    if token().is_empty() { return; }
    if playing() { UPLOAD_PENDING.store(true, Ordering::SeqCst); return; }
    let gen = UPLOAD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if UPLOAD_GEN.load(Ordering::SeqCst) == gen { let _ = upload().await; }
    });
}

async fn heartbeat() {
    if token().is_empty() { return; }
    let body = json!({ "id": state::pref_str("deviceId"), "name": state::pref_str("deviceName"), "type": DEVICE_TYPE, "playing": PLAYING.lock().clone() });
    let data = match request("/device/heartbeat", true, Some(body), true).await { Ok(d) => d, Err(_) => return };
    let now = Instant::now();
    DISPATCHED.lock().retain(|_, at| now.duration_since(*at) < Duration::from_secs(600));
    for cmd in data["commands"].as_array().cloned().unwrap_or_default() {
        let id = s(&cmd["id"]);
        if id.is_empty() || DISPATCHED.lock().contains_key(&id) { continue; }
        DISPATCHED.lock().insert(id.clone(), now);
        let win = APP.get().and_then(|a| a.get_webview_window("main"));
        match win {
            Some(w) => {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
                let payload = if cmd["payload"].is_null() { json!({}) } else { cmd["payload"].clone() };
                let _ = w.emit("remote:command", json!({ "id": id, "payload": payload }));
            }
            None => { let _ = request("/play/ack", true, Some(json!({ "id": id })), true).await; }
        }
    }
}

/// 启动后台循环：设备心跳 2s、记录拉取 60s；登录态每个 tick 检查，登出后自动空转
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if state::snapshot()["preferences"]["alwaysOnTop"].as_bool() == Some(true) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.set_always_on_top(true);
        }
    }
    tauri::async_runtime::spawn(async {
        if !token().is_empty() { let _ = upload().await; }
        let mut last_pull = Instant::now() - PULL_EVERY;
        loop {
            if !token().is_empty() {
                heartbeat().await;
                if last_pull.elapsed() >= PULL_EVERY {
                    last_pull = Instant::now();
                    if !playing() { let _ = download(true).await; }
                }
            }
            tokio::time::sleep(HEARTBEAT).await;
        }
    });
}

// ------------------------------------------------------------ IPC

pub fn ipc_state_get() -> Value {
    let (loaded, count, label) = config::status();
    json!({ "state": state::snapshot(), "proxyBase": proxy::base(), "version": env!("CARGO_PKG_VERSION"), "configLoaded": loaded, "siteCount": count, "configSource": label })
}

pub fn ipc_state_set(patch: &Value) -> Value {
    let before = state::snapshot()["favorites"].as_array().cloned().unwrap_or_default();
    let mut p = patch.clone();
    if let Some(f) = patch["favorites"].as_array() { p["favorites"] = json!(dedupe_favorites(f)); }
    let st = state::save(&p);
    // 防抖竞态：save 后先 bump 代数，保证最后一次 save 必触发一次独立上传。
    UPLOAD_GEN.fetch_add(1, Ordering::SeqCst);
    if p["history"].is_array() { schedule_upload(); }
    if let Some(after) = p["favorites"].as_array() {
        let next: HashSet<String> = after.iter().map(favorite_record_id).collect();
        let removed: Vec<Value> = before.iter().filter(|f| !s(&f["id"]).is_empty() && !next.contains(&favorite_record_id(f)))
            .map(|f| json!({ "id": favorite_record_id(f), "kind": "favorite", "deleted": true, "updatedAt": now_ms() })).collect();
        TOMBSTONES.lock().extend(removed);
        schedule_upload();
    }
    if let Some(top) = patch["preferences"]["alwaysOnTop"].as_bool() {
        if let Some(w) = APP.get().and_then(|a| a.get_webview_window("main")) {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let _ = w.set_always_on_top(top);
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let _ = (&w, top);
        }
    }
    st
}

async fn auth(path: &str, args: &Value) -> Value {
    let user = s(&args["username"]).trim().to_string();
    let pass = s(&args["password"]);
    if user.is_empty() || pass.is_empty() { return json!({ "ok": false, "error": "请输入用户名和密码" }); }
    match request(path, true, Some(json!({ "username": user, "password": pass })), false).await {
        Ok(d) => {
            state::save_now(&json!({ "preferences": { "syncUsername": user, "syncToken": s(&d["token"]) } }));
            tauri::async_runtime::spawn(async { let _ = upload().await; });
            json!({ "ok": true, "username": user, "token": s(&d["token"]), "deviceId": state::pref_str("deviceId"), "deviceName": state::pref_str("deviceName") })
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

pub async fn ipc(channel: &str, args: &Value) -> Option<Value> {
    Some(match channel {
        "sync:login" => auth("/login", args).await,
        "sync:register" => auth("/register", args).await,
        // #9：服务器账号同步已下线。前端 doSyncLogout() 是死代码（无调用点），且它自己会清内存并渲染。
        // Rust 侧保持 IPC 返回形状兼容（{"ok":true}），但不再清空本机 history/favorites，避免未登录用户丢数据。
        "sync:logout" => json!({ "ok": true }),
        "sync:push" => { let mut r = upload().await; r["history"] = state::snapshot()["history"].clone(); r }
        "sync:pull" => { let mut r = download(true).await; r["history"] = state::snapshot()["history"].clone(); r }
        "sync:now" => {
            let up = upload().await;
            let mut r = if up["ok"] == true { download(false).await } else { up };
            r["history"] = state::snapshot()["history"].clone();
            r
        }
        "device:info" => json!({ "id": state::pref_str("deviceId"), "name": state::pref_str("deviceName"), "type": DEVICE_TYPE, "username": state::pref_str("syncUsername"), "loggedIn": !token().is_empty() }),
        "device:playing" => {
            let now_playing = !(args.is_null() || args == &json!(false));
            *PLAYING.lock() = if now_playing { Some(args.clone()) } else { None };
            crate::power::set_playing(now_playing);
            if !playing() && UPLOAD_PENDING.swap(false, Ordering::SeqCst) { schedule_upload(); }
            json!({ "ok": true })
        }
        "devices:list" => match request("/devices", false, None, true).await {
            Ok(d) => json!({ "ok": true, "devices": d["devices"].as_array().cloned().unwrap_or_default() }),
            Err(e) => json!({ "ok": false, "error": e, "devices": [] }),
        },
        "remote:play" => match request("/play", true, Some(json!({ "target": args["target"], "payload": args["payload"] })), true).await {
            Ok(d) => d,
            Err(e) => json!({ "ok": false, "error": e }),
        },
        "remote:ack" => { let _ = request("/play/ack", true, Some(json!({ "id": args["id"] })), true).await; json!({ "ok": true }) }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 复现用例：恶意/异常同步记录里的超大数值（如 updatedAt: 1e30）曾会被 n() 饱和成
    /// i64::MAX，导致该记录在所有后续合并比较里永远"最新"，永久锁死同步。
    #[test]
    fn non_finite_and_overflow_numbers_do_not_poison_sort_order() {
        assert_eq!(n(&json!(1e30)), 0);
        assert_eq!(n(&json!(-1e30)), 0);
        assert_eq!(n(&json!(f64::INFINITY)), 0);
        assert_eq!(n(&json!(f64::NEG_INFINITY)), 0);
        assert_eq!(n(&json!("not a number")), 0);
        assert_eq!(n(&json!(1_700_000_000_000i64)), 1_700_000_000_000);
        assert_eq!(n(&json!("1700000000000")), 1_700_000_000_000);
        assert_eq!(n(&Value::Null), 0);
    }

    fn hist(site: &str, vod: &str, ts: i64, pos: f64) -> Value {
        json!({ "id": format!("{}|{}", site, vod), "name": "片", "video": { "siteKey": site, "vodId": vod, "siteName": "站" }, "epIndex": 2, "epName": "第3集", "lineFlag": "m3u8", "position": pos, "updatedAt": ts })
    }

    #[test]
    fn history_record_roundtrip_uses_millis() {
        let r = history_to_records(&[hist("a", "1", 100, 12.5), json!({ "video": {} })]);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["position"], 12500);
        assert_eq!(r[0]["id"], "a|1");
    }

    #[test]
    fn merge_updates_only_newer_and_adds_missing() {
        let local = vec![hist("a", "1", 100, 5.0)];
        let older = json!({ "siteKey": "a", "vodId": "1", "position": 99000, "updatedAt": 50 });
        let newer = json!({ "siteKey": "a", "vodId": "1", "position": 30000, "updatedAt": 200, "episodeIndex": 4, "flag": "x" });
        let added = json!({ "siteKey": "b", "vodId": "9", "name": "新", "position": 1000, "updatedAt": 300 });
        let (h, _, m, _) = merge_records(&local, &[], &[older]);
        assert_eq!(m, 0);
        assert_eq!(h[0]["position"], 5.0);
        let (h, _, m, _) = merge_records(&local, &[], &[newer, added]);
        assert_eq!(m, 2);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0]["id"], "b|9", "按 updatedAt 倒序");
        let a = h.iter().find(|x| x["id"] == "a|1").unwrap();
        assert_eq!(a["position"], 30);
        assert_eq!(a["epIndex"], 4);
    }

    #[test]
    fn merge_applies_history_deletions() {
        let local = vec![hist("a", "1", 100, 5.0), hist("b", "2", 100, 5.0)];
        let (h, _, m, _) = merge_records(&local, &[], &[json!({ "id": "a|1", "deleted": true })]);
        assert_eq!(m, 1);
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn favorites_tombstone_respects_newer_local_edit() {
        let favs = vec![json!({ "id": "x", "name": "甲", "updatedAt": 500 }), json!({ "id": "y", "name": "乙", "updatedAt": 100 })];
        let tombs = [json!({ "id": "fav|x", "kind": "favorite", "deleted": true, "updatedAt": 300 }), json!({ "id": "fav|y", "kind": "favorite", "deleted": true, "updatedAt": 300 })];
        let (_, f, _, fm) = merge_records(&[], &favs, &tombs);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["id"], "x");
        // 与原版一致：墓碑删除计 1 次，随后「去重前后数量差」又计 1 次，共 2（只影响提示文案里的数字）
        assert_eq!(fm, 2);
    }

    #[test]
    fn favorites_from_cloud_are_added_and_deduped_by_name() {
        let rec = json!({ "id": "fav|n1", "kind": "favorite", "name": "流浪地球", "siteKey": "a", "vodId": "7", "updatedAt": 400 });
        let local = vec![json!({ "id": "old", "name": "流浪地球 HD", "updatedAt": 100 })];
        let (_, f, _, fm) = merge_records(&[], &local, &[rec]);
        assert_eq!(f.len(), 1, "同名只保留最新");
        assert_eq!(f[0]["id"], "n1");
        assert!(fm >= 1);
        assert_eq!(f[0]["sources"][0]["vodId"], "7");
    }

    #[test]
    fn favorite_record_format() {
        let r = favorite_to_record(&json!({ "id": "k", "name": "片", "updatedAt": 9, "sources": [{ "siteKey": "a", "vodId": 5, "siteName": "站" }] }));
        assert_eq!(r["id"], "fav|k");
        assert_eq!(r["kind"], "favorite");
        assert_eq!(r["vodId"], "5");
    }
}
