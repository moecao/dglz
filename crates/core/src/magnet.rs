//! 磁力搜索与 P2P 磁力边下边播（基于纯 Rust librqbit）。
//! - 多源并发搜索磁力链接（TPB/apibay、YTS、SolidTorrents），按相关性与做种数排序并过滤敏感内容。
//! - P2P 边下边播：通过 librqbit Session 将磁力落盘到 <app_data_dir>/p2p_cache，并暴露 FileStream 给本地代理做 HTTP Range 流式播放。

use crate::{config, http, names, proxy, state};
use futures_util::future::join_all;
use librqbit::{AddTorrent, AddTorrentOptions, DhtSessionConfig, ManagedTorrent, Session, SessionOptions};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;

const TRACKERS: [&str; 12] = [
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://exodus.desync.com:6969/announce",
    "udp://explodie.org:6969/announce",
    "udp://tracker.tiny-vps.com:6969/announce",
    "udp://tracker.moeking.me:6969/announce",
    "udp://retracker.lanta.me:2710/announce",
    "http://tracker.openbittorrent.com:80/announce",
    "https://tracker.tamersunion.org:443/announce",
    "https://tracker.lilithraws.org:443/announce",
];

static SESSION: AsyncMutex<Option<Arc<Session>>> = AsyncMutex::const_new(None);

#[derive(Clone)]
pub struct P2pStreamEntry {
    pub handle: Arc<ManagedTorrent>,
    pub file_id: usize,
    pub file_name: String,
    pub file_len: u64,
}

static STREAMS: Lazy<Mutex<HashMap<String, P2pStreamEntry>>> = Lazy::new(|| Mutex::new(HashMap::new()));

pub fn p2p_dir() -> PathBuf {
    let dir = state::data_dir().join("p2p_cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn get_stream(id: &str) -> Option<P2pStreamEntry> {
    STREAMS.lock().get(id).cloned()
}

pub async fn clear_all() {
    STREAMS.lock().clear();
    let mut guard = SESSION.lock().await;
    if let Some(sess) = guard.take() {
        let ids: Vec<_> = sess.with_torrents(|iter| iter.map(|(id, _)| id).collect());
        for id in ids {
            let _ = sess.delete(id.into(), true).await;
        }
        drop(sess);
    }
}

async fn get_session() -> Result<Arc<Session>, String> {
    let mut guard = SESSION.lock().await;
    if let Some(s) = guard.as_ref() {
        return Ok(s.clone());
    }
    let dir = p2p_dir();
    let opts = SessionOptions {
        dht: Some(DhtSessionConfig {
            persistence: None,
            ..Default::default()
        }),
        persistence: None,
        concurrent_init_limit: Some(8),
        ..Default::default()
    };
    let sess = Session::new_with_opts(dir, opts)
        .await
        .map_err(|e| format!("初始化 P2P 引擎失败: {}", e))?;
    *guard = Some(sess.clone());
    Ok(sess)
}

fn sv(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn build_magnet(hash: &str, name: &str) -> String {
    let h = hash.trim().to_lowercase();
    let dn: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    let trs: String = TRACKERS
        .iter()
        .map(|t| {
            let enc: String = url::form_urlencoded::byte_serialize(t.as_bytes()).collect();
            format!("&tr={}", enc)
        })
        .collect();
    format!("magnet:?xt=urn:btih:{}&dn={}{}", h, dn, trs)
}

fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "未知大小".into();
    }
    let b = bytes as f64;
    if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    }
}

fn is_video_file(name: &str) -> bool {
    let low = name.to_lowercase();
    [".mp4", ".mkv", ".avi", ".mov", ".m4v", ".ts", ".webm", ".flv", ".wmv"]
        .iter()
        .any(|ext| low.ends_with(ext))
}

async fn search_apibay(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://apibay.org/q.php?q={}&cat=200", enc);
    let opts = http::Opts { timeout_secs: 6, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(arr) = v.as_array() else { return vec![]; };
    arr.iter()
        .filter_map(|it| {
            let name = sv(&it["name"]);
            let hash = sv(&it["info_hash"]).to_lowercase();
            if hash.len() != 40 || hash.chars().all(|c| c == '0') || name.is_empty() {
                return None;
            }
            let size_bytes: u64 = sv(&it["size"]).parse().unwrap_or(0);
            let seeders: u64 = sv(&it["seeders"]).parse().unwrap_or(0);
            let leechers: u64 = sv(&it["leechers"]).parse().unwrap_or(0);
            Some(json!({
                "title": name,
                "hash": hash,
                "magnet": build_magnet(&hash, &name),
                "sizeBytes": size_bytes,
                "size": format_size(size_bytes),
                "seeders": seeders,
                "leechers": leechers,
                "source": "TPB"
            }))
        })
        .collect()
}

async fn search_yts(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://yts.mx/api/v2/list_movies.json?query_term={}&limit=15", enc);
    let opts = http::Opts { timeout_secs: 6, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(movies) = v["data"]["movies"].as_array() else { return vec![]; };
    let mut out = Vec::new();
    for m in movies {
        let base_title = sv(&m["title_long"]);
        let title = if base_title.is_empty() { sv(&m["title"]) } else { base_title };
        if let Some(tors) = m["torrents"].as_array() {
            for t in tors {
                let hash = sv(&t["hash"]).to_lowercase();
                if hash.len() != 40 { continue; }
                let quality = sv(&t["quality"]);
                let full_title = if quality.is_empty() { title.clone() } else { format!("{} [{}]", title, quality) };
                let size_bytes = t["size_bytes"].as_u64().unwrap_or(0);
                let seeders = t["seeds"].as_u64().unwrap_or(0);
                let leechers = t["peers"].as_u64().unwrap_or(0);
                out.push(json!({
                    "title": full_title,
                    "hash": hash,
                    "magnet": build_magnet(&hash, &full_title),
                    "sizeBytes": size_bytes,
                    "size": if sv(&t["size"]).is_empty() { format_size(size_bytes) } else { sv(&t["size"]) },
                    "seeders": seeders,
                    "leechers": leechers,
                    "source": "YTS"
                }));
            }
        }
    }
    out
}

async fn search_solidtorrents(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://solidtorrents.to/api/v1/search?q={}&category=Video&sort=seeders", enc);
    let opts = http::Opts { timeout_secs: 6, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(arr) = v["results"].as_array() else { return vec![]; };
    arr.iter()
        .filter_map(|it| {
            let title = sv(&it["title"]);
            let magnet = sv(&it["magnet"]);
            let hash = sv(&it["infohash"]).to_lowercase();
            if title.is_empty() || (magnet.is_empty() && hash.len() != 40) {
                return None;
            }
            let size_bytes = it["size"].as_u64().unwrap_or(0);
            let seeders = it["swarm"]["seeders"].as_u64().unwrap_or(0);
            let leechers = it["swarm"]["leechers"].as_u64().unwrap_or(0);
            let mag = if magnet.is_empty() { build_magnet(&hash, &title) } else { magnet };
            Some(json!({
                "title": title,
                "hash": hash,
                "magnet": mag,
                "sizeBytes": size_bytes,
                "size": format_size(size_bytes),
                "seeders": seeders,
                "leechers": leechers,
                "source": "Solid"
            }))
        })
        .collect()
}

async fn search_torrents_csv(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://torrents-csv.com/service/search?q={}&size=25", enc);
    let opts = http::Opts { timeout_secs: 6, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(arr) = v["torrents"].as_array() else { return vec![]; };
    arr.iter()
        .filter_map(|it| {
            let name = sv(&it["name"]);
            let hash = sv(&it["infohash"]).to_lowercase();
            if hash.len() != 40 || name.is_empty() {
                return None;
            }
            let size_bytes = it["size_bytes"].as_u64().unwrap_or(0);
            let seeders = it["seeders"].as_u64().unwrap_or(0);
            let leechers = it["leechers"].as_u64().unwrap_or(0);
            Some(json!({
                "title": name,
                "hash": hash,
                "magnet": build_magnet(&hash, &name),
                "sizeBytes": size_bytes,
                "size": format_size(size_bytes),
                "seeders": seeders,
                "leechers": leechers,
                "source": "T-CSV"
            }))
        })
        .collect()
}

pub async fn search(args: &Value) -> Value {
    let kw = sv(&args["keyword"]).trim().to_string();
    if kw.is_empty() {
        return json!({ "ok": false, "error": "请输入搜索关键词" });
    }
    let (a, b, c, d) = tokio::join!(
        search_apibay(&kw),
        search_yts(&kw),
        search_solidtorrents(&kw),
        search_torrents_csv(&kw)
    );
    let mut combined = Vec::new();
    combined.extend(a);
    combined.extend(b);
    combined.extend(c);
    combined.extend(d);

    let q_norm = names::normalize_name(&kw, false);
    let mut seen = HashSet::new();
    let mut items: Vec<Value> = Vec::new();
    for it in combined {
        let title = sv(&it["title"]);
        let low = title.to_lowercase();
        if config::adult_text_hit(&title)
            || names::is_sensitive_category(&title)
            || low.contains(".iso")
            || low.contains("bdmv")
        {
            continue;
        }
        let hash = sv(&it["hash"]);
        let dedup = if !hash.is_empty() { hash } else { sv(&it["magnet"]) };
        if !seen.insert(dedup) {
            continue;
        }
        items.push(it);
    }

    items.sort_by_key(|it| {
        let raw_title = sv(&it["title"]);
        let low = raw_title.to_lowercase();
        let t_norm = names::normalize_name(&raw_title, false);
        let seeders = it["seeders"].as_u64().unwrap_or(0);
        let size_bytes = it["sizeBytes"].as_u64().unwrap_or(0);
        let no_seed: u8 = if seeders == 0 { 1 } else { 0 };
        let match_tier: u8 = if !q_norm.is_empty() && t_norm == q_norm {
            0
        } else if !q_norm.is_empty() && t_norm.contains(&q_norm) {
            1
        } else {
            2
        };
        let good_size = (150 * 1024 * 1024..=8 * 1024 * 1024 * 1024).contains(&size_bytes);
        let format_tier: u8 = if (low.contains("mp4") || low.contains("x264") || low.contains("h264")) && good_size {
            0
        } else if good_size {
            1
        } else {
            2
        };
        (no_seed, match_tier, format_tier, std::cmp::Reverse(seeders))
    });
    items.truncate(40);

    json!({ "ok": true, "items": items })
}

pub async fn play(args: &Value) -> Value {
    let magnet = sv(&args["magnet"]).trim().to_string();
    if !magnet.starts_with("magnet:?") {
        return json!({ "ok": false, "error": "无效的磁力链接" });
    }
    let sess = match get_session().await {
        Ok(s) => s,
        Err(e) => return json!({ "ok": false, "error": e }),
    };

    let opts = AddTorrentOptions {
        overwrite: true,
        trackers: Some(TRACKERS.iter().map(|s| s.to_string()).collect()),
        ..Default::default()
    };
    let added = match sess.add_torrent(AddTorrent::from_url(&magnet), Some(opts)).await {
        Ok(r) => r,
        Err(e) => return json!({ "ok": false, "error": format!("添加磁力任务失败: {}", e) }),
    };
    let handle = match added.into_handle() {
        Some(h) => h,
        None => return json!({ "ok": false, "error": "无法获取磁力任务句柄" }),
    };

    match tokio::time::timeout(Duration::from_secs(45), handle.wait_until_initialized()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return json!({ "ok": false, "error": format!("解析磁力元数据失败: {}", e) }),
        Err(_) => return json!({ "ok": false, "error": "解析磁力元数据超时（可能无做种节点）" }),
    }

    let picked = handle.with_metadata(|meta| {
        let files: Vec<(usize, String, u64)> = meta
            .file_infos
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f.relative_filename.to_string_lossy().to_string(), f.len))
            .collect();
        files
            .iter()
            .filter(|(_, n, _)| is_video_file(n))
            .max_by_key(|(_, _, len)| *len)
            .cloned()
            .or_else(|| files.into_iter().max_by_key(|(_, _, len)| *len))
    });

    let Ok(Some((file_id, file_name, file_len))) = picked else {
        return json!({ "ok": false, "error": "磁力中未包含可播放的视频文件" });
    };
    let _ = sess.update_only_files(&handle, &HashSet::from([file_id])).await;

    let base = proxy::base();
    if base.is_empty() {
        return json!({ "ok": false, "error": "本地代理未就绪" });
    }

    let hash = format!("{:?}", handle.info_hash());
    let stream_id = format!("{}_{}", hash.trim_matches('"'), file_id);
    let entry = P2pStreamEntry {
        handle: handle.clone(),
        file_id,
        file_name: file_name.clone(),
        file_len,
    };
    STREAMS.lock().insert(stream_id.clone(), entry);

    json!({
        "ok": true,
        "streamUrl": format!("{}/p2p/{}", base, stream_id),
        "streamId": stream_id,
        "hash": hash,
        "fileName": file_name,
        "size": file_len,
        "magnet": magnet,
        "cacheDir": p2p_dir().to_string_lossy()
    })
}

pub fn status(args: &Value) -> Value {
    let id = sv(&args["streamId"]);
    let Some(entry) = get_stream(&id) else {
        return json!({ "ok": true, "status": "idle", "progress": 0 });
    };
    let st = entry.handle.stats();
    let total = st.total_bytes.max(entry.file_len);
    let progress = if total > 0 {
        ((st.progress_bytes.saturating_mul(100)) / total).min(100)
    } else {
        0
    };
    let down_mbps = st.live.as_ref().map(|l| l.download_speed.mbps).unwrap_or(0.0);
    json!({
        "ok": true,
        "status": if st.finished { "ready" } else { "caching" },
        "progress": progress,
        "bytes": st.progress_bytes,
        "total": total,
        "speedMbps": down_mbps,
        "finished": st.finished,
        "fileName": entry.file_name,
        "cacheDir": p2p_dir().to_string_lossy()
    })
}

#[allow(dead_code)]
async fn _unused_join_hint() {
    let _ = join_all(std::iter::empty::<std::future::Ready<()>>()).await;
}
