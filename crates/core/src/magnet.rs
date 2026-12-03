//! 磁力搜索、离线缓存下载管理与 P2P 磁力边下边播（基于纯 Rust librqbit）。
//! - 智能片名解析：中文片名自动向豆瓣检索原名/英文名与年份，大幅提升英文磁力站匹配准确率；严格相关性过滤。
//! - P2P 边下边播：通过 librqbit Session 将磁力落盘到 <cache_root>/p2p_cache，并暴露 FileStream 给本地代理做 HTTP Range 流式播放。
//! - 自动中文字幕：优先提取种子内嵌中文字幕，缺失时自动在线匹配中文字幕并转码为 WebVTT。
//! - 离线下载管理：支持未播放时添加磁力任务到后台提前缓存、暂停/继续/删除与直接播放。

use crate::{config, http, names, proxy, state, subtitle};
use futures_util::future::join_all;
use librqbit::{AddTorrent, AddTorrentOptions, DhtSessionConfig, ManagedTorrent, Session, SessionOptions};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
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

static SESSION: AsyncMutex<Option<(PathBuf, Arc<Session>)>> = AsyncMutex::const_new(None);
static RE_YEAR: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"\b(19\d{2}|20\d{2})\b"));

#[derive(Clone)]
pub struct P2pStreamEntry {
    pub handle: Arc<ManagedTorrent>,
    pub file_id: usize,
    pub file_name: String,
    pub file_len: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineTask {
    pub id: String,
    pub title: String,
    pub magnet: String,
    pub hash: String,
    pub file_name: String,
    pub total_bytes: u64,
    pub status: String, // "queued" | "downloading" | "paused" | "completed" | "error"
    pub error: String,
    pub added_at: u64,
    #[serde(default)]
    pub stream_id: String,
}

static STREAMS: Lazy<Mutex<HashMap<String, P2pStreamEntry>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static DOWNLOADS: Lazy<Mutex<Vec<OfflineTask>>> = Lazy::new(|| Mutex::new(Vec::new()));
static DOWNLOADS_LOADED: Lazy<Mutex<bool>> = Lazy::new(|| Mutex::new(false));

pub fn p2p_dir() -> PathBuf {
    let dir = state::cache_root_dir().join("p2p_cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn get_stream(id: &str) -> Option<P2pStreamEntry> {
    STREAMS.lock().get(id).cloned()
}

fn downloads_file() -> PathBuf {
    state::data_dir().join("magnet_downloads.json")
}

fn ensure_downloads_loaded() {
    let mut loaded = DOWNLOADS_LOADED.lock();
    if *loaded {
        return;
    }
    *loaded = true;
    let p = downloads_file();
    if let Ok(raw) = std::fs::read_to_string(&p) {
        if let Ok(list) = serde_json::from_str::<Vec<OfflineTask>>(&raw) {
            *DOWNLOADS.lock() = list;
        }
    }
}

fn persist_downloads() {
    let dir = state::data_dir();
    if dir.as_os_str().is_empty() {
        return;
    }
    let list = DOWNLOADS.lock().clone();
    if let Ok(text) = serde_json::to_string(&list) {
        let tmp = dir.join("magnet_downloads.json.tmp");
        let dst = downloads_file();
        let _ = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &dst));
    }
}

pub async fn clear_all() {
    STREAMS.lock().clear();
    {
        ensure_downloads_loaded();
        DOWNLOADS.lock().clear();
        persist_downloads();
    }
    let mut guard = SESSION.lock().await;
    if let Some((_, sess)) = guard.take() {
        let ids: Vec<_> = sess.with_torrents(|iter| iter.map(|(id, _)| id).collect());
        for id in ids {
            let _ = sess.delete(id.into(), true).await;
        }
        drop(sess);
    }
}

pub async fn on_cache_dir_changed() {
    let desired = p2p_dir();
    let mut guard = SESSION.lock().await;
    if let Some((ref cur_dir, _)) = *guard {
        if cur_dir != &desired {
            let active_count = guard
                .as_ref()
                .map(|(_, s)| s.with_torrents(|it| it.count()))
                .unwrap_or(0);
            if active_count == 0 {
                *guard = None;
            }
        }
    }
}

async fn get_session() -> Result<Arc<Session>, String> {
    let mut guard = SESSION.lock().await;
    let desired = p2p_dir();
    if let Some((ref cur_dir, ref s)) = *guard {
        if cur_dir == &desired || s.with_torrents(|it| it.count()) > 0 {
            return Ok(s.clone());
        }
        *guard = None;
    }
    let opts = SessionOptions {
        dht: Some(DhtSessionConfig {
            persistence: None,
            ..Default::default()
        }),
        persistence: None,
        concurrent_init_limit: Some(8),
        ..Default::default()
    };
    let sess = Session::new_with_opts(desired.clone(), opts)
        .await
        .map_err(|e| format!("初始化 P2P 引擎失败: {}", e))?;
    *guard = Some((desired, sess.clone()));
    Ok(sess)
}

fn sv(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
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

fn extract_btih(magnet: &str) -> String {
    let low = magnet.to_lowercase();
    if let Some(pos) = low.find("xt=urn:btih:") {
        let rest = &low[pos + 12..];
        let hash: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if hash.len() >= 32 {
            return hash;
        }
    }
    String::new()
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

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

/// 若关键词含中文，向豆瓣建议接口查询对应的英文/原名与年份，用于英文磁力站精准检索
async fn resolve_douban_alias(kw: &str) -> (Option<String>, Option<String>) {
    if !has_cjk(kw) {
        return (None, None);
    }
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://movie.douban.com/j/subject_suggest?q={}", enc);
    let opts = http::Opts {
        headers: vec![("Referer".into(), "https://movie.douban.com/".into())],
        timeout_secs: 3,
        ..Default::default()
    };
    let Ok(v) = http::fetch_json(&url, &opts).await else {
        return (None, None);
    };
    let Some(arr) = v.as_array() else {
        return (None, None);
    };
    let q_norm = names::normalize_name(kw, false);
    let best = arr
        .iter()
        .find(|it| names::normalize_name(it["title"].as_str().unwrap_or(""), false) == q_norm)
        .or_else(|| arr.first());
    let Some(item) = best else {
        return (None, None);
    };
    let sub = item["sub_title"].as_str().unwrap_or("").trim().to_string();
    let year = item["year"].as_str().unwrap_or("").trim().to_string();
    let en = if sub.is_empty() || has_cjk(&sub) { None } else { Some(sub) };
    let yr = if year.len() == 4 { Some(year) } else { None };
    (en, yr)
}

fn tokenize_query(s: &str) -> Vec<String> {
    let stop: HashSet<&str> = [
        "the", "a", "an", "of", "and", "in", "on", "at", "to", "for", "part",
        "1080p", "720p", "2160p", "4k", "hd", "bd", "mp4", "mkv", "x264", "x265",
    ]
    .into_iter()
    .collect();
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && !('\u{4E00}'..='\u{9FFF}').contains(&c))
        .map(|w| w.trim().to_string())
        .filter(|w| w.len() >= 2 && !stop.contains(w.as_str()))
        .collect()
}

/// 计算磁力标题与查询词的相关性得分（0 表示完全不相关，直接剔除）
fn relevance_score(torrent_title: &str, query_variants: &[String], target_year: Option<&str>) -> u32 {
    let t_norm = names::normalize_name(torrent_title, false);
    let t_low = torrent_title.to_lowercase();
    let t_tokens: HashSet<String> = torrent_title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && !('\u{4E00}'..='\u{9FFF}').contains(&c))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect();

    let mut best = 0u32;
    for q in query_variants {
        let q_norm = names::normalize_name(q, false);
        if !q_norm.is_empty() {
            if t_norm == q_norm {
                best = best.max(100);
                continue;
            }
            if t_norm.contains(&q_norm) && q_norm.len() >= 3 {
                best = best.max(85);
                continue;
            }
        }
        let q_tokens = tokenize_query(q);
        if q_tokens.is_empty() {
            continue;
        }
        let matched = q_tokens
            .iter()
            .filter(|qt| t_tokens.contains(*qt) || t_low.contains(qt.as_str()))
            .count();
        if matched == 0 {
            continue;
        }
        let ratio = (matched * 100) / q_tokens.len();
        // 多词片名至少命中一半以上关键词才算有效匹配，防止单词撞车匹配到错片
        if q_tokens.len() == 1 || matched * 2 >= q_tokens.len() {
            best = best.max((ratio as u32).min(80));
        }
    }

    if best == 0 {
        return 0;
    }

    if let Some(yr) = target_year {
        let years_in_title: Vec<&str> = RE_YEAR.find_iter(torrent_title).map(|m| m.as_str()).collect();
        if years_in_title.contains(&yr) {
            best += 15;
        } else if !years_in_title.is_empty() {
            // 标题明确带有其他年份且不包含目标年份，大概率是同名老片/翻拍片，大幅降权
            best = best.saturating_sub(45);
        }
    }
    best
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

async fn search_one_query(q: &str) -> Vec<Value> {
    let (a, b, c, d) = tokio::join!(
        search_apibay(q),
        search_yts(q),
        search_solidtorrents(q),
        search_torrents_csv(q)
    );
    let mut combined = Vec::new();
    combined.extend(a);
    combined.extend(b);
    combined.extend(c);
    combined.extend(d);
    combined
}

pub async fn search(args: &Value) -> Value {
    let kw = sv(&args["keyword"]).trim().to_string();
    if kw.is_empty() {
        return json!({ "ok": false, "error": "请输入搜索关键词" });
    }
    let extra_en = sv(&args["enTitle"]).trim().to_string();
    let extra_year = sv(&args["year"]).trim().to_string();

    let (douban_en, douban_year) = if extra_en.is_empty() {
        resolve_douban_alias(&kw).await
    } else {
        (Some(extra_en.clone()), None)
    };
    let target_year = if extra_year.len() == 4 {
        Some(extra_year)
    } else {
        douban_year
    };

    let mut query_variants = vec![kw.clone()];
    if let Some(ref en) = douban_en {
        if !en.is_empty() && !query_variants.iter().any(|x| x.eq_ignore_ascii_case(en)) {
            query_variants.push(en.clone());
        }
    }

    // 若有英文原名，优先并发搜英文原名与原关键词
    let mut futs = Vec::new();
    for q in query_variants.iter().take(2) {
        let qc = q.clone();
        futs.push(tokio::spawn(async move { search_one_query(&qc).await }));
    }
    let mut combined = Vec::new();
    for res in join_all(futs).await {
        if let Ok(list) = res {
            combined.extend(list);
        }
    }

    let mut seen = HashSet::new();
    let mut scored: Vec<(u32, Value)> = Vec::new();
    for it in combined {
        let title = sv(&it["title"]);
        let low = title.to_lowercase();
        if config::adult_text_hit(&title)
            || names::is_sensitive_category(&title)
            || low.contains(".iso")
            || low.contains("bdmv")
            || low.contains("sample")
        {
            continue;
        }
        let score = relevance_score(&title, &query_variants, target_year.as_deref());
        if score == 0 {
            continue;
        }
        let hash = sv(&it["hash"]);
        let dedup = if !hash.is_empty() { hash } else { sv(&it["magnet"]) };
        if !seen.insert(dedup) {
            continue;
        }
        scored.push((score, it));
    }

    scored.sort_by_key(|(score, it)| {
        let raw_title = sv(&it["title"]);
        let low = raw_title.to_lowercase();
        let seeders = it["seeders"].as_u64().unwrap_or(0);
        let size_bytes = it["sizeBytes"].as_u64().unwrap_or(0);
        let no_seed: u8 = if seeders == 0 { 1 } else { 0 };
        let match_tier: u8 = if *score >= 85 { 0 } else if *score >= 55 { 1 } else { 2 };
        let good_size = (150 * 1024 * 1024..=12 * 1024 * 1024 * 1024).contains(&size_bytes);
        let format_tier: u8 = if (low.contains("mp4") || low.contains("x264") || low.contains("h264")) && good_size {
            0
        } else if good_size {
            1
        } else {
            2
        };
        (no_seed, match_tier, format_tier, std::cmp::Reverse(*score), std::cmp::Reverse(seeders))
    });

    let items: Vec<Value> = scored.into_iter().take(40).map(|(_, it)| it).collect();
    json!({
        "ok": true,
        "items": items,
        "resolvedTitle": douban_en.unwrap_or_default(),
        "resolvedYear": target_year.unwrap_or_default()
    })
}

fn pick_video_and_subs(handle: &Arc<ManagedTorrent>, episode_hint: &str) -> Option<(usize, String, u64, Vec<(usize, String, u64)>)> {
    let ep_num: Option<u32> = episode_hint
        .chars()
        .collect::<String>()
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())
        .and_then(|s| s.parse().ok());

    handle
        .with_metadata(|meta| {
            let files: Vec<(usize, String, u64)> = meta
                .file_infos
                .iter()
                .enumerate()
                .map(|(i, f)| (i, f.relative_filename.to_string_lossy().to_string(), f.len))
                .collect();

            let videos: Vec<(usize, String, u64)> = files
                .iter()
                .filter(|(_, n, _)| is_video_file(n) && !n.to_lowercase().contains("sample"))
                .cloned()
                .collect();

            let picked_video = if let Some(ep) = ep_num {
                let p1 = format!("e{:02}", ep);
                let p2 = format!("ep{:02}", ep);
                let p3 = format!("第{}集", ep);
                let p4 = format!("e{}", ep);
                videos
                    .iter()
                    .find(|(_, n, _)| {
                        let low = n.to_lowercase();
                        low.contains(&p1) || low.contains(&p2) || low.contains(&p3) || low.contains(&p4)
                    })
                    .cloned()
                    .or_else(|| videos.iter().max_by_key(|(_, _, len)| *len).cloned())
            } else {
                videos.iter().max_by_key(|(_, _, len)| *len).cloned()
            }
            .or_else(|| files.iter().max_by_key(|(_, _, len)| *len).cloned())?;

            let mut subs: Vec<(usize, String, u64)> = files
                .iter()
                .filter(|(_, n, len)| subtitle::is_subtitle_file(n) && *len > 0 && *len <= 4 * 1024 * 1024)
                .cloned()
                .collect();
            subs.sort_by_key(|(_, n, _)| std::cmp::Reverse(subtitle::subtitle_lang_score(n)));
            subs.truncate(4);

            Some((picked_video.0, picked_video.1, picked_video.2, subs))
        })
        .ok()
        .flatten()
}

async fn read_torrent_subtitles(handle: &Arc<ManagedTorrent>, subs: &[(usize, String, u64)]) -> Vec<Value> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    for (sub_id, sub_name, sub_len) in subs {
        if let Ok(mut stream) = handle.clone().stream(*sub_id).await {
            let mut buf = Vec::with_capacity((*sub_len as usize).min(2 * 1024 * 1024));
            let read_res = tokio::time::timeout(Duration::from_secs(4), stream.read_to_end(&mut buf)).await;
            if let Ok(Ok(_)) = read_res {
                if let Some(vtt) = subtitle::to_vtt(&buf) {
                    let url = proxy::register_subtitle(vtt);
                    if !url.is_empty() {
                        let is_zh = subtitle::subtitle_lang_score(sub_name) >= 3;
                        out.push(json!({
                            "label": if is_zh { format!("内嵌中字 · {}", sub_name) } else { format!("内嵌字幕 · {}", sub_name) },
                            "lang": if is_zh { "zh" } else { "und" },
                            "url": url,
                            "source": "种子内嵌"
                        }));
                    }
                }
            }
        }
    }
    out
}

pub async fn play(args: &Value) -> Value {
    let magnet = sv(&args["magnet"]).trim().to_string();
    let title = sv(&args["title"]).trim().to_string();
    let episode_hint = sv(&args["episode"]).trim().to_string();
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

    let Some((file_id, file_name, file_len, sub_files)) = pick_video_and_subs(&handle, &episode_hint) else {
        return json!({ "ok": false, "error": "磁力中未包含可播放的视频文件" });
    };

    let mut only_ids = HashSet::from([file_id]);
    for (sid, _, _) in &sub_files {
        only_ids.insert(*sid);
    }
    let _ = sess.update_only_files(&handle, &only_ids).await;
    let _ = sess.unpause(&handle).await;

    let base = proxy::base();
    if base.is_empty() {
        return json!({ "ok": false, "error": "本地代理未就绪" });
    }

    let hash = format!("{:?}", handle.info_hash()).trim_matches('"').to_string();
    let stream_id = format!("{}_{}", hash, file_id);
    let entry = P2pStreamEntry {
        handle: handle.clone(),
        file_id,
        file_name: file_name.clone(),
        file_len,
    };
    STREAMS.lock().insert(stream_id.clone(), entry);

    // 优先读取种子内嵌字幕；若无中文内嵌字幕则并发在线匹配中文字幕
    let mut subtitles = read_torrent_subtitles(&handle, &sub_files).await;
    let has_zh_embedded = subtitles.iter().any(|s| s["lang"].as_str() == Some("zh"));
    if !has_zh_embedded {
        let online_subs = subtitle::auto_match_chinese(&title, &file_name).await;
        subtitles.extend(online_subs);
    }

    json!({
        "ok": true,
        "streamUrl": format!("{}/p2p/{}", base, stream_id),
        "streamId": stream_id,
        "hash": hash,
        "fileName": file_name,
        "size": file_len,
        "magnet": magnet,
        "subtitles": subtitles,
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

// ------------------------------------------------------------ 磁力离线缓存下载管理

pub async fn add_download(args: &Value) -> Value {
    ensure_downloads_loaded();
    let magnet = sv(&args["magnet"]).trim().to_string();
    let title_in = sv(&args["title"]).trim().to_string();
    let episode_hint = sv(&args["episode"]).trim().to_string();
    if !magnet.starts_with("magnet:?") {
        return json!({ "ok": false, "error": "无效的磁力链接" });
    }
    let sess = match get_session().await {
        Ok(s) => s,
        Err(e) => return json!({ "ok": false, "error": e }),
    };

    let btih = extract_btih(&magnet);
    let task_id = if !btih.is_empty() {
        btih.clone()
    } else {
        uuid::Uuid::new_v4().simple().to_string()
    };

    // 若已存在同 hash 任务，直接恢复并返回
    let existing = DOWNLOADS.lock().iter().find(|t| t.id == task_id).cloned();
    if let Some(existing) = existing {
        let _ = resume_download(&json!({ "id": existing.id })).await;
        return json!({ "ok": true, "task": existing, "alreadyExists": true });
    }

    let task = OfflineTask {
        id: task_id.clone(),
        title: if title_in.is_empty() { "磁力离线任务".into() } else { title_in.clone() },
        magnet: magnet.clone(),
        hash: btih,
        file_name: String::new(),
        total_bytes: args["sizeBytes"].as_u64().unwrap_or(0),
        status: "queued".into(),
        error: String::new(),
        added_at: now_secs(),
        stream_id: String::new(),
    };
    {
        let mut list = DOWNLOADS.lock();
        list.insert(0, task.clone());
    }
    persist_downloads();

    let id_c = task_id.clone();
    tauri::async_runtime::spawn(async move {
        let opts = AddTorrentOptions {
            overwrite: true,
            trackers: Some(TRACKERS.iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        };
        let added = match sess.add_torrent(AddTorrent::from_url(&magnet), Some(opts)).await {
            Ok(r) => r,
            Err(e) => {
                let mut list = DOWNLOADS.lock();
                if let Some(t) = list.iter_mut().find(|x| x.id == id_c) {
                    t.status = "error".into();
                    t.error = format!("添加失败: {}", e);
                }
                persist_downloads();
                return;
            }
        };
        let Some(handle) = added.into_handle() else { return };
        if let Err(_) = tokio::time::timeout(Duration::from_secs(60), handle.wait_until_initialized()).await {
            let mut list = DOWNLOADS.lock();
            if let Some(t) = list.iter_mut().find(|x| x.id == id_c) {
                t.status = "error".into();
                t.error = "解析元数据超时（可能无做种节点）".into();
            }
            persist_downloads();
            return;
        }
        let Some((file_id, file_name, file_len, sub_files)) = pick_video_and_subs(&handle, &episode_hint) else {
            let mut list = DOWNLOADS.lock();
            if let Some(t) = list.iter_mut().find(|x| x.id == id_c) {
                t.status = "error".into();
                t.error = "未包含视频文件".into();
            }
            persist_downloads();
            return;
        };

        let mut only_ids = HashSet::from([file_id]);
        for (sid, _, _) in &sub_files {
            only_ids.insert(*sid);
        }
        let _ = sess.update_only_files(&handle, &only_ids).await;
        let _ = sess.unpause(&handle).await;

        let hash = format!("{:?}", handle.info_hash()).trim_matches('"').to_string();
        let stream_id = format!("{}_{}", hash, file_id);
        STREAMS.lock().insert(
            stream_id.clone(),
            P2pStreamEntry {
                handle: handle.clone(),
                file_id,
                file_name: file_name.clone(),
                file_len,
            },
        );
        {
            let mut list = DOWNLOADS.lock();
            if let Some(t) = list.iter_mut().find(|x| x.id == id_c) {
                t.hash = hash;
                t.file_name = file_name;
                t.total_bytes = file_len;
                t.stream_id = stream_id;
                t.status = "downloading".into();
                t.error.clear();
            }
        }
        persist_downloads();
    });

    json!({ "ok": true, "task": task })
}

pub async fn list_downloads() -> Value {
    ensure_downloads_loaded();
    let mut list = DOWNLOADS.lock().clone();
    let mut dirty = false;
    for t in &mut list {
        if let Some(entry) = (!t.stream_id.is_empty()).then(|| get_stream(&t.stream_id)).flatten() {
            let st = entry.handle.stats();
            let total = st.total_bytes.max(entry.file_len).max(t.total_bytes);
            t.total_bytes = total;
            if st.finished && t.status != "completed" {
                t.status = "completed".into();
                dirty = true;
            }
        }
    }
    if dirty {
        *DOWNLOADS.lock() = list.clone();
        persist_downloads();
    }

    let items: Vec<Value> = list
        .into_iter()
        .map(|t| {
            let entry = (!t.stream_id.is_empty()).then(|| get_stream(&t.stream_id)).flatten();
            let (downloaded, total, progress, speed_mbps, finished, paused) = if let Some(e) = entry {
                let st = e.handle.stats();
                let tot = st.total_bytes.max(e.file_len).max(t.total_bytes);
                let prog = if tot > 0 {
                    ((st.progress_bytes.saturating_mul(100)) / tot).min(100)
                } else {
                    0
                };
                let spd = st.live.as_ref().map(|l| l.download_speed.mbps).unwrap_or(0.0);
                (st.progress_bytes, tot, prog, spd, st.finished, e.handle.is_paused())
            } else {
                let prog = if t.status == "completed" { 100 } else { 0 };
                (if t.status == "completed" { t.total_bytes } else { 0 }, t.total_bytes, prog, 0.0, t.status == "completed", t.status == "paused")
            };
            let status = if finished {
                "completed"
            } else if t.status == "error" {
                "error"
            } else if paused || t.status == "paused" {
                "paused"
            } else if t.status == "queued" && t.stream_id.is_empty() {
                "queued"
            } else {
                "downloading"
            };
            json!({
                "id": t.id,
                "title": t.title,
                "magnet": t.magnet,
                "hash": t.hash,
                "fileName": t.file_name,
                "streamId": t.stream_id,
                "status": status,
                "error": t.error,
                "progress": progress,
                "downloadedBytes": downloaded,
                "totalBytes": total,
                "size": format_size(total),
                "speedMbps": speed_mbps,
                "addedAt": t.added_at
            })
        })
        .collect();

    json!({
        "ok": true,
        "items": items,
        "cacheDir": p2p_dir().to_string_lossy()
    })
}

pub async fn pause_download(args: &Value) -> Value {
    ensure_downloads_loaded();
    let id = sv(&args["id"]);
    let stream_id = {
        let mut list = DOWNLOADS.lock();
        let Some(t) = list.iter_mut().find(|x| x.id == id) else {
            return json!({ "ok": false, "error": "任务不存在" });
        };
        t.status = "paused".into();
        t.stream_id.clone()
    };
    persist_downloads();
    if let Some(entry) = get_stream(&stream_id) {
        if let Ok(sess) = get_session().await {
            let _ = sess.pause(&entry.handle).await;
        }
    }
    json!({ "ok": true })
}

pub async fn resume_download(args: &Value) -> Value {
    ensure_downloads_loaded();
    let id = sv(&args["id"]);
    let (magnet, title, stream_id) = {
        let mut list = DOWNLOADS.lock();
        let Some(t) = list.iter_mut().find(|x| x.id == id) else {
            return json!({ "ok": false, "error": "任务不存在" });
        };
        t.status = "downloading".into();
        t.error.clear();
        (t.magnet.clone(), t.title.clone(), t.stream_id.clone())
    };
    persist_downloads();
    if let Some(entry) = get_stream(&stream_id) {
        if let Ok(sess) = get_session().await {
            let _ = sess.unpause(&entry.handle).await;
            return json!({ "ok": true });
        }
    }
    // 进程重启后内存中没有 handle，重新挂回 librqbit（会复用磁盘已下分片）
    {
        let mut list = DOWNLOADS.lock();
        list.retain(|x| x.id != id);
    }
    Box::pin(add_download(&json!({ "magnet": magnet, "title": title }))).await
}

pub async fn remove_download(args: &Value) -> Value {
    ensure_downloads_loaded();
    let id = sv(&args["id"]);
    let delete_files = args["deleteFiles"].as_bool().unwrap_or(true);
    let removed = {
        let mut list = DOWNLOADS.lock();
        let pos = list.iter().position(|x| x.id == id);
        pos.map(|i| list.remove(i))
    };
    persist_downloads();
    if let Some(t) = removed {
        let entry = STREAMS.lock().remove(&t.stream_id);
        if let Some(entry) = entry {
            if let Ok(sess) = get_session().await {
                let _ = sess.delete(entry.handle.id().into(), delete_files).await;
            }
        }
    }
    json!({ "ok": true })
}

pub async fn play_download(args: &Value) -> Value {
    ensure_downloads_loaded();
    let id = sv(&args["id"]);
    let task = DOWNLOADS.lock().iter().find(|x| x.id == id).cloned();
    let Some(t) = task else {
        return json!({ "ok": false, "error": "任务不存在" });
    };
    if let Some(entry) = (!t.stream_id.is_empty()).then(|| get_stream(&t.stream_id)).flatten() {
        let base = proxy::base();
        if !base.is_empty() {
            let _ = get_session().await.map(|s| {
                let h = entry.handle.clone();
                tauri::async_runtime::spawn(async move { let _ = s.unpause(&h).await; });
            });
            let subtitles = subtitle::auto_match_chinese(&t.title, &entry.file_name).await;
            return json!({
                "ok": true,
                "streamUrl": format!("{}/p2p/{}", base, t.stream_id),
                "streamId": t.stream_id,
                "hash": t.hash,
                "fileName": entry.file_name,
                "size": entry.file_len,
                "magnet": t.magnet,
                "title": t.title,
                "subtitles": subtitles,
                "cacheDir": p2p_dir().to_string_lossy()
            });
        }
    }
    play(&json!({ "magnet": t.magnet, "title": t.title })).await
}
