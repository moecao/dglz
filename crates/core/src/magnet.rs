//! 磁力搜索、离线缓存下载管理与 P2P 磁力秒播引擎（基于纯 Rust librqbit）。
//! - 77 个精选高可用 BitTorrent Tracker（整理自 GitHub XIU2/TrackersListCollection & ngosang/trackerslist）。
//! - 多路并发流式磁力搜索（APIBay/TPB、Knaben 聚合、YTS/镜像、SolidTorrents、Torrents-CSV、TheRARBG、Nyaa），
//!   命中内存缓存 <1ms 返回，未命中通过 `magnet:search-progress` 事件增量推送，百毫秒级出结果。
//! - 智能容错纠错与严格相关性过滤：中文自动向豆瓣检索标准片名/英文原名/年份，支持编辑距离容错，绝不胡乱拼凑。
//! - 秒播优化：启动预热 P2P DHT、搜索 Top3 后台预取 .torrent 元数据（itorrents/btcache/torrage/yts）、
//!   77 节点并发寻种、字幕匹配异步化不阻塞起播。
//! - 每月热门磁力搜索词推荐 + 离线缓存下载管理。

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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::Emitter;
use tokio::sync::Mutex as AsyncMutex;

/// 整理自 GitHub XIU2/TrackersListCollection & ngosang/trackerslist 的 77 个精选高可用 Tracker
const TRACKERS: [&str; 77] = [
    "http://1337.abcvg.info:80/announce",
    "http://bt1.archive.org:6969/announce",
    "http://bt2.archive.org:6969/announce",
    "http://nyaa.tracker.wf:7777/announce",
    "http://torrentsmd.com:8080/announce",
    "http://tracker.23794.top:6969/announce",
    "http://tracker.dhitechnical.com:6969/announce",
    "http://tracker.dler.com:6969/announce",
    "http://tracker.internetwarriors.net:1337/announce",
    "http://tracker.mywaifu.best:6969/announce",
    "http://tracker.renfei.net:8080/announce",
    "http://tracker.waaa.moe:6969/announce",
    "http://tracker2.dler.org:80/announce",
    "http://www.wareztorrent.com:80/announce",
    "https://004430.xyz:443/announce",
    "https://1.tracker.eu.org:443/announce",
    "https://1337.abcvg.info:443/announce",
    "https://t.213891.xyz:443/announce",
    "https://tr.abiir.top:443/announce",
    "https://tr.abir.ga:443/announce",
    "https://tr.burnabyhighstar.com:443/announce",
    "https://tracker.7471.top:443/announce",
    "https://tracker.augrains.com:443/announce",
    "https://tracker.foreverpirates.co:443/announce",
    "https://tracker.kuroy.me:443/announce",
    "https://tracker.nekomi.cn:443/announce",
    "https://tracker.qingwapt.org:443/announce",
    "https://tracker.vectahosting.eu:443/announce",
    "https://tracker.yume-hatsuyuki.moe:443/announce",
    "https://tracker1.520.jp:443/announce",
    "udp://admin.52ywp.com:6969/announce",
    "udp://announce.augrains.com:6969/announce",
    "udp://bittorrent-tracker.e-n-c-r-y-p-t.net:1337/announce",
    "udp://discover.curiousfacts.blog:6969/announce",
    "udp://evan.im:6969/announce",
    "udp://explodie.org:6969/announce",
    "udp://kolankoalastree.newtrackon.co.nz:1337/announce",
    "udp://mail.segso.net:6969/announce",
    "udp://martin-gebhardt.eu:25/announce",
    "udp://ns575949.ip-51-222-82.net:6969/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://open.ftorrent.com:443/announce",
    "udp://open.stealth.si:80/announce",
    "udp://open.tracker.cl:1337/announce",
    "udp://open.tracker.ink:6969/announce",
    "udp://opentor.org:2710/announce",
    "udp://p4p.arenabg.com:1337/announce",
    "udp://retracker.hotplug.ru:2710/announce",
    "udp://retracker01-msk-virt.corbina.net:80/announce",
    "udp://stairs.lat:6969/announce",
    "udp://t1.itrus.su:1212/announce",
    "udp://t2.itrus.su:1212/announce",
    "udp://torrent.tracker.durukanbal.com:6969/announce",
    "udp://tr4ck3r.duckdns.org:6969/announce",
    "udp://tracker-udp.gbitt.info:80/announce",
    "udp://tracker.alt.cx:6969/announce",
    "udp://tracker.bittor.pw:1337/announce",
    "udp://tracker.cn.nyaa.net:6969/announce",
    "udp://tracker.corpscorp.online:80/announce",
    "udp://tracker.dler.com:6969/announce",
    "udp://tracker.dler.org:6969/announce",
    "udp://tracker.ducks.party:1984/announce",
    "udp://tracker.evergarden.uk:1914/announce",
    "udp://tracker.gmi.gd:6969/announce",
    "udp://tracker.ilibr.org:6969/announce",
    "udp://tracker.nyaa.net:6969/announce",
    "udp://tracker.nyaa.vc:6969/announce",
    "udp://tracker.okade.pro:1337/announce",
    "udp://tracker.opentrackr.com:6969/announce",
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://tracker.peerfect.org:6969/announce",
    "udp://tracker.qu.ax:6969/announce",
    "udp://tracker.skyts.net:6969/announce",
    "udp://tracker.theoks.net:6969/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://tracker.torrents.observer:80/announce",
    "udp://tracker.transfur.org:6969/announce",
];

static SESSION: AsyncMutex<Option<(PathBuf, Arc<Session>)>> = AsyncMutex::const_new(None);
static RE_YEAR: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"\b(19\d{2}|20\d{2})\b"));
static RE_NYAA_ITEM: Lazy<Regex> = Lazy::new(|| {
    crate::logx::re(r"(?is)<item>.*?<title>(?:<!\[CDATA\[)?(.*?)(?:\]\]>)?</title>.*?<nyaa:seeders>(\d+)</nyaa:seeders>.*?<nyaa:leechers>(\d+)</nyaa:leechers>.*?<nyaa:infoHash>([0-9a-fA-F]{40})</nyaa:infoHash>.*?<nyaa:size>(.*?)</nyaa:size>.*?</item>")
});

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
    pub status: String,
    pub error: String,
    pub added_at: u64,
    #[serde(default)]
    pub stream_id: String,
}

static STREAMS: Lazy<Mutex<HashMap<String, P2pStreamEntry>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static DOWNLOADS: Lazy<Mutex<Vec<OfflineTask>>> = Lazy::new(|| Mutex::new(Vec::new()));
static DOWNLOADS_LOADED: Lazy<Mutex<bool>> = Lazy::new(|| Mutex::new(false));

/// 毫秒级搜索结果缓存（TTL 15 分钟）
static SEARCH_CACHE: Lazy<Mutex<HashMap<String, (Instant, Value)>>> = Lazy::new(|| Mutex::new(HashMap::new()));
/// .torrent 元数据字节缓存（key = 40位小写 infohash，跳过 DHT 元数据等待实现秒播）
static TORRENT_BYTES_CACHE: Lazy<Mutex<HashMap<String, Vec<u8>>>> = Lazy::new(|| Mutex::new(HashMap::new()));
/// 每月热门磁力搜索词缓存
static HOT_CACHE: Lazy<Mutex<Option<(Instant, Value)>>> = Lazy::new(|| Mutex::new(None));
static SEARCH_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn p2p_dir() -> PathBuf {
    let dir = state::cache_root_dir().join("p2p_cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn get_stream(id: &str) -> Option<P2pStreamEntry> {
    STREAMS.lock().get(id).cloned()
}

/// 启动预热：提前初始化 librqbit Session 与 DHT 路由表，并预热本月热门搜索词
pub fn warm_up() {
    tauri::async_runtime::spawn(async {
        let _ = get_session().await;
        let hot = hot_keywords().await;
        if let Some(arr) = hot["items"].as_array() {
            for kw in arr.iter().take(2) {
                if let Some(q) = kw["keyword"].as_str() {
                    let _ = search_with_app(None, &json!({ "keyword": q })).await;
                }
            }
        }
    });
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
        concurrent_init_limit: Some(12),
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
    // 磁力串带前 24 个最核心 Tracker 保持长度可控，全部 77 个在 add_torrent 时通过 AddTorrentOptions.trackers 注入
    let trs: String = TRACKERS
        .iter()
        .take(24)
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

/// 并发从多个 .torrent 缓存镜像拉取种子字节，跳过 5~20s DHT 元数据等待
async fn fetch_torrent_bytes(hash: &str) -> Option<Vec<u8>> {
    let h_low = hash.trim().to_lowercase();
    if h_low.len() != 40 {
        return None;
    }
    if let Some(cached) = TORRENT_BYTES_CACHE.lock().get(&h_low).cloned() {
        return Some(cached);
    }
    let h_up = h_low.to_uppercase();
    let urls = [
        format!("https://itorrents.org/torrent/{}.torrent", h_up),
        format!("https://btcache.me/torrent/{}", h_up),
        format!("https://torrage.info/torrent.php?h={}", h_up),
        format!("https://yts.mx/torrent/download/{}", h_up),
    ];
    let futs = urls.into_iter().map(|u| async move {
        let resp = http::CLIENT
            .get(&u)
            .timeout(Duration::from_millis(1800))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = resp.bytes().await.ok()?;
        // bencode 种子文件一定以 'd' 开头且大于 128 字节
        if bytes.len() > 128 && bytes[0] == b'd' {
            Some(bytes.to_vec())
        } else {
            None
        }
    });
    for res in join_all(futs).await {
        if let Some(b) = res {
            let mut cache = TORRENT_BYTES_CACHE.lock();
            if cache.len() >= 64 {
                cache.clear();
            }
            cache.insert(h_low, b.clone());
            return Some(b);
        }
    }
    None
}

/// 后台预取 Top 3 搜索结果的 .torrent 元数据，点播时 0 秒起播
fn prefetch_top_torrents(items: &[Value]) {
    let hashes: Vec<String> = items
        .iter()
        .take(3)
        .filter_map(|it| {
            let h = sv(&it["hash"]).to_lowercase();
            (h.len() == 40).then_some(h)
        })
        .collect();
    if hashes.is_empty() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let futs = hashes.into_iter().map(|h| async move {
            let _ = fetch_torrent_bytes(&h).await;
        });
        let _ = join_all(futs).await;
    });
}

/// 简单编辑距离（用于英文拼写容错与标题相似度判断）
fn edit_distance(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    if av.is_empty() { return bv.len(); }
    if bv.is_empty() { return av.len(); }
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut curr = vec![0; bv.len() + 1];
    for (i, ca) in av.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in bv.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bv.len()]
}

/// 智能容错解析：向豆瓣检索标准中文片名（纠错）、英文原名与年份
async fn resolve_douban_alias(kw: &str) -> (Option<String>, Option<String>, Option<String>) {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://movie.douban.com/j/subject_suggest?q={}", enc);
    let opts = http::Opts {
        headers: vec![("Referer".into(), "https://movie.douban.com/".into())],
        timeout_secs: 2,
        ..Default::default()
    };
    let Ok(v) = http::fetch_json(&url, &opts).await else {
        return (None, None, None);
    };
    let Some(arr) = v.as_array() else {
        return (None, None, None);
    };
    let q_norm = names::normalize_name(kw, false);
    let best = arr
        .iter()
        .find(|it| names::normalize_name(it["title"].as_str().unwrap_or(""), false) == q_norm)
        .or_else(|| arr.first());
    let Some(item) = best else {
        return (None, None, None);
    };
    let std_cn = item["title"].as_str().unwrap_or("").trim().to_string();
    let sub = item["sub_title"].as_str().unwrap_or("").trim().to_string();
    let year = item["year"].as_str().unwrap_or("").trim().to_string();
    let cn = if std_cn.is_empty() { None } else { Some(std_cn) };
    let en = if sub.is_empty() || has_cjk(&sub) { None } else { Some(sub) };
    let yr = if year.len() == 4 { Some(year) } else { None };
    (cn, en, yr)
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

/// 严格相关性评分：支持轻微拼写容错（edit_distance <= 1），绝不胡乱拼凑无关片源
fn relevance_score(torrent_title: &str, query_variants: &[String], target_year: Option<&str>) -> u32 {
    let t_norm = names::normalize_name(torrent_title, false);
    let t_low = torrent_title.to_lowercase();
    let t_tokens: Vec<String> = t_low
        .split(|c: char| !c.is_alphanumeric() && !('\u{4E00}'..='\u{9FFF}').contains(&c))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect();
    let t_set: HashSet<&str> = t_tokens.iter().map(|s| s.as_str()).collect();

    let mut best = 0u32;
    for q in query_variants {
        let q_norm = names::normalize_name(q, false);
        if !q_norm.is_empty() {
            if t_norm == q_norm {
                best = best.max(100);
                continue;
            }
            if t_norm.contains(&q_norm) && q_norm.len() >= 3 {
                best = best.max(88);
                continue;
            }
        }
        let q_tokens = tokenize_query(q);
        if q_tokens.is_empty() {
            continue;
        }
        let mut matched = 0usize;
        let mut fuzzy_penalty = 0u32;
        for qt in &q_tokens {
            if t_set.contains(qt.as_str()) || t_low.contains(qt.as_str()) {
                matched += 1;
            } else if qt.len() >= 5 && qt.is_ascii() {
                // 允许长英文单词 1 个字母拼写误差（搜错容错）
                if t_tokens.iter().any(|tt| tt.len() >= 4 && edit_distance(qt, tt) <= 1) {
                    matched += 1;
                    fuzzy_penalty += 8;
                }
            }
        }
        if matched == 0 {
            continue;
        }
        let ratio = (matched * 100) / q_tokens.len();
        // 多词片名要求至少命中一半以上关键词；且不允许仅靠年份数字命中
        let has_non_year_match = q_tokens.iter().any(|qt| {
            !(qt.len() == 4 && qt.chars().all(|c| c.is_ascii_digit()))
                && (t_set.contains(qt.as_str()) || t_low.contains(qt.as_str()))
        });
        if has_non_year_match && (q_tokens.len() == 1 || matched * 2 >= q_tokens.len()) {
            best = best.max((ratio as u32).min(82).saturating_sub(fuzzy_penalty));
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
            // 年份冲突：直接剔除或大幅降权，防止播成同名老片/翻拍片
            if best < 80 {
                return 0;
            }
            best = best.saturating_sub(50);
        }
    }
    best
}

async fn search_apibay(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://apibay.org/q.php?q={}&cat=200", enc);
    let opts = http::Opts { timeout_secs: 3, ..Default::default() };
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

async fn search_knaben(kw: &str) -> Vec<Value> {
    let body = json!({
        "search_type": "100%",
        "search_field": "title",
        "query": kw,
        "order_by": "seeders",
        "order_direction": "desc",
        "size": 30,
        "hide_unsafe": true,
        "hide_xxx": true
    })
    .to_string();
    let opts = http::Opts {
        headers: vec![("Content-Type".into(), "application/json".into())],
        timeout_secs: 4,
        post_body: Some(body),
    };
    let Ok(v) = http::fetch_json("https://api.knaben.org/v1", &opts).await else { return vec![]; };
    let Some(hits) = v["hits"].as_array() else { return vec![]; };
    hits.iter()
        .filter_map(|it| {
            let title = sv(&it["title"]);
            let hash = sv(&it["hash"]).to_lowercase();
            let mag = sv(&it["magnetUrl"]);
            if title.is_empty() || (hash.len() != 40 && !mag.starts_with("magnet:?")) {
                return None;
            }
            let size_bytes = it["bytes"].as_u64().unwrap_or(0);
            let seeders = it["seeders"].as_u64().unwrap_or(0);
            let leechers = it["peers"].as_u64().unwrap_or(0);
            let final_mag = if mag.starts_with("magnet:?") { mag } else { build_magnet(&hash, &title) };
            Some(json!({
                "title": title,
                "hash": if hash.len() == 40 { hash } else { extract_btih(&final_mag) },
                "magnet": final_mag,
                "sizeBytes": size_bytes,
                "size": format_size(size_bytes),
                "seeders": seeders,
                "leechers": leechers,
                "source": "Knaben"
            }))
        })
        .collect()
}

async fn search_yts(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let opts = http::Opts { timeout_secs: 3, ..Default::default() };
    let mut v = http::fetch_json(&format!("https://yts.mx/api/v2/list_movies.json?query_term={}&limit=15", enc), &opts).await;
    if v.is_err() {
        v = http::fetch_json(&format!("https://yts.lt/api/v2/list_movies.json?query_term={}&limit=15", enc), &opts).await;
    }
    let Ok(v) = v else { return vec![]; };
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
    let opts = http::Opts { timeout_secs: 3, ..Default::default() };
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
    let opts = http::Opts { timeout_secs: 3, ..Default::default() };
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

async fn search_therarbg(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://therarbg.com/get-posts/keywords:{}/?format=json", enc);
    let opts = http::Opts { timeout_secs: 4, ..Default::default() };
    let Ok(v) = http::fetch_json(&url, &opts).await else { return vec![]; };
    let Some(arr) = v["results"].as_array() else { return vec![]; };
    arr.iter()
        .filter_map(|it| {
            let name = sv(&it["n"]);
            let hash = sv(&it["h"]).to_lowercase();
            if name.is_empty() || hash.len() != 40 {
                return None;
            }
            let size_bytes = it["s"].as_u64().unwrap_or(0);
            let seeders = it["se"].as_u64().unwrap_or(0);
            let leechers = it["le"].as_u64().unwrap_or(0);
            Some(json!({
                "title": name,
                "hash": hash,
                "magnet": build_magnet(&hash, &name),
                "sizeBytes": size_bytes,
                "size": format_size(size_bytes),
                "seeders": seeders,
                "leechers": leechers,
                "source": "RARBG"
            }))
        })
        .collect()
}

async fn search_nyaa(kw: &str) -> Vec<Value> {
    let enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
    let url = format!("https://nyaa.si/?page=rss&q={}&c=1_0", enc);
    let opts = http::Opts { timeout_secs: 3, ..Default::default() };
    let Ok(xml) = http::fetch_text(&url, &opts).await else { return vec![]; };
    let mut out = Vec::new();
    for cap in RE_NYAA_ITEM.captures_iter(&xml).take(20) {
        let title = cap[1].trim().to_string();
        let seeders: u64 = cap[2].parse().unwrap_or(0);
        let leechers: u64 = cap[3].parse().unwrap_or(0);
        let hash = cap[4].to_lowercase();
        let size_str = cap[5].trim().to_string();
        if title.is_empty() || hash.len() != 40 {
            continue;
        }
        out.push(json!({
            "title": title,
            "hash": hash,
            "magnet": build_magnet(&hash, &title),
            "sizeBytes": 0,
            "size": size_str,
            "seeders": seeders,
            "leechers": leechers,
            "source": "Nyaa"
        }));
    }
    out
}

fn filter_and_rank(raw: Vec<Value>, query_variants: &[String], target_year: Option<&str>) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut scored: Vec<(u32, Value)> = Vec::new();
    for it in raw {
        let title = sv(&it["title"]);
        let low = title.to_lowercase();
        if config::adult_text_hit(&title)
            || names::is_sensitive_category(&title)
            || low.contains(".iso")
            || low.contains("bdmv")
            || low.contains("sample")
            || low.contains("trailer")
        {
            continue;
        }
        let score = relevance_score(&title, query_variants, target_year);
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
        let is_cam: u8 = if low.contains("cam") || low.contains("hdcam") || low.contains("telesync") || low.contains(".ts.") { 1 } else { 0 };
        let match_tier: u8 = if *score >= 85 { 0 } else if *score >= 55 { 1 } else { 2 };
        let good_size = (150 * 1024 * 1024..=12 * 1024 * 1024 * 1024).contains(&size_bytes);
        let format_tier: u8 = if (low.contains("mp4") || low.contains("x264") || low.contains("h264")) && good_size {
            0
        } else if good_size {
            1
        } else {
            2
        };
        (no_seed, is_cam, match_tier, format_tier, std::cmp::Reverse(*score), std::cmp::Reverse(seeders))
    });

    scored.into_iter().take(40).map(|(_, it)| it).collect()
}

pub async fn search(app: &tauri::AppHandle, args: &Value) -> Value {
    search_with_app(Some(app), args).await
}

async fn search_with_app(app: Option<&tauri::AppHandle>, args: &Value) -> Value {
    let kw = sv(&args["keyword"]).trim().to_string();
    if kw.is_empty() {
        return json!({ "ok": false, "error": "请输入搜索关键词" });
    }
    let extra_en = sv(&args["enTitle"]).trim().to_string();
    let extra_year = sv(&args["year"]).trim().to_string();
    let cache_key = format!("{}|{}|{}", kw.to_lowercase(), extra_en.to_lowercase(), extra_year);

    // 1. 毫秒级内存缓存命中（15分钟内）
    {
        let mut cache = SEARCH_CACHE.lock();
        if let Some((ts, cached_val)) = cache.get(&cache_key) {
            if ts.elapsed() < Duration::from_secs(900) {
                if let Some(items) = cached_val["items"].as_array() {
                    prefetch_top_torrents(items);
                }
                return cached_val.clone();
            }
        }
        if cache.len() >= 80 {
            cache.clear();
        }
    }

    let search_id = SEARCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let (douban_cn, douban_en, douban_year) = if extra_en.is_empty() {
        resolve_douban_alias(&kw).await
    } else {
        (None, Some(extra_en.clone()), None)
    };
    let target_year = if extra_year.len() == 4 {
        Some(extra_year)
    } else {
        douban_year
    };

    let mut query_variants = vec![kw.clone()];
    if let Some(ref cn) = douban_cn {
        if !cn.is_empty() && !query_variants.iter().any(|x| x.eq_ignore_ascii_case(cn)) {
            query_variants.push(cn.clone());
        }
    }
    if let Some(ref en) = douban_en {
        if !en.is_empty() && !query_variants.iter().any(|x| x.eq_ignore_ascii_case(en)) {
            query_variants.push(en.clone());
        }
    }

    // 主查询词：若解析出英文原名则用英文原名并发搜外网，否则用用户词
    let primary_q = douban_en
        .clone()
        .or_else(|| douban_cn.clone())
        .unwrap_or_else(|| kw.clone());

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<Value>>(16);
    let mut total_tasks = 0usize;
    macro_rules! spawn_src {
        ($fn:ident, $q:expr) => {{
            let tx_c = tx.clone();
            let q_c = $q.clone();
            total_tasks += 1;
            tokio::spawn(async move {
                let res = $fn(&q_c).await;
                let _ = tx_c.send(res).await;
            });
        }};
    }

    spawn_src!(search_apibay, primary_q);
    spawn_src!(search_knaben, primary_q);
    spawn_src!(search_yts, primary_q);
    spawn_src!(search_solidtorrents, primary_q);
    spawn_src!(search_torrents_csv, primary_q);
    spawn_src!(search_therarbg, primary_q);
    spawn_src!(search_nyaa, primary_q);
    if primary_q != kw && !has_cjk(&kw) {
        spawn_src!(search_apibay, kw);
        spawn_src!(search_knaben, kw);
    }
    drop(tx);

    let mut all_raw: Vec<Value> = Vec::new();
    let mut done_tasks = 0usize;
    let deadline = tokio::time::sleep(Duration::from_millis(4500));
    tokio::pin!(deadline);

    let corrected = douban_cn
        .as_ref()
        .filter(|cn| names::normalize_name(cn, false) != names::normalize_name(&kw, false))
        .cloned()
        .unwrap_or_default();

    loop {
        tokio::select! {
            maybe = rx.recv() => {
                let Some(batch) = maybe else { break; };
                done_tasks += 1;
                if !batch.is_empty() {
                    all_raw.extend(batch);
                    let ranked = filter_and_rank(all_raw.clone(), &query_variants, target_year.as_deref());
                    if !ranked.is_empty() {
                        if let Some(a) = app {
                            let _ = a.emit("magnet:search-progress", json!({
                                "searchId": search_id,
                                "keyword": kw,
                                "items": ranked,
                                "done": done_tasks,
                                "total": total_tasks,
                                "resolvedTitle": douban_en.as_deref().unwrap_or(""),
                                "correctedTitle": corrected
                            }));
                        }
                    }
                }
            }
            _ = &mut deadline => {
                break;
            }
        }
    }

    let items = filter_and_rank(all_raw, &query_variants, target_year.as_deref());
    prefetch_top_torrents(&items);

    let res = json!({
        "ok": true,
        "items": items,
        "resolvedTitle": douban_en.unwrap_or_default(),
        "correctedTitle": corrected,
        "resolvedYear": target_year.unwrap_or_default(),
        "trackerCount": TRACKERS.len()
    });
    if !items.is_empty() {
        SEARCH_CACHE.lock().insert(cache_key, (Instant::now(), res.clone()));
    }
    res
}

/// 每月热门磁力搜索词推荐（结合当前年月 + 豆瓣实时热门 + 内置高热度兜底）
pub async fn hot_keywords() -> Value {
    if let Some((ts, val)) = HOT_CACHE.lock().as_ref() {
        if ts.elapsed() < Duration::from_secs(6 * 3600) {
            return val.clone();
        }
    }

    let mut items: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    let opts = http::Opts {
        headers: vec![("Referer".into(), "https://movie.douban.com/".into())],
        timeout_secs: 3,
        ..Default::default()
    };
    let (m_res, t_res) = tokio::join!(
        http::fetch_json("https://movie.douban.com/j/search_subjects?type=movie&tag=%E7%83%AD%E9%97%A8&sort=recommend&page_limit=8&page_start=0", &opts),
        http::fetch_json("https://movie.douban.com/j/search_subjects?type=tv&tag=%E7%83%AD%E9%97%A8&sort=recommend&page_limit=6&page_start=0", &opts)
    );
    for resp in [m_res, t_res].into_iter().flatten() {
        if let Some(arr) = resp["subjects"].as_array() {
            for s in arr {
                let title = s["title"].as_str().unwrap_or("").trim().to_string();
                let rate = s["rate"].as_str().unwrap_or("").trim().to_string();
                if !title.is_empty() && seen.insert(title.clone()) {
                    items.push(json!({ "keyword": title, "tag": if rate.is_empty() { "热门".to_string() } else { format!("豆瓣 {}", rate) } }));
                }
            }
        }
    }

    let fallback = [
        ("沙丘2", "科幻热映"),
        ("奥本海默", "奥斯卡佳片"),
        ("星际穿越", "经典4K"),
        ("死侍与金刚狼", "动作大片"),
        ("头脑特工队2", "高分动画"),
        ("异形：夺命舰", "科幻惊悚"),
        ("肖申克的救赎", "TOP250"),
        ("怪奇物语", "热门美剧"),
        ("黑袍纠察队", "热门美剧"),
        ("阿凡达：水之道", "视效大片"),
    ];
    for (kw, tag) in fallback {
        if items.len() >= 12 {
            break;
        }
        if seen.insert(kw.to_string()) {
            items.push(json!({ "keyword": kw, "tag": tag }));
        }
    }

    let val = json!({
        "ok": true,
        "label": "本月热门磁力热搜",
        "items": items
    });
    *HOT_CACHE.lock() = Some((Instant::now(), val.clone()));
    val
}

fn is_bonus_or_sample(name: &str) -> bool {
    let low = name.to_lowercase();
    ["sample", "trailer", "teaser", "featurette", "behind the scenes", "deleted scene", "extras", "bonus"]
        .iter()
        .any(|w| low.contains(w))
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

            let mut videos: Vec<(usize, String, u64)> = files
                .iter()
                .filter(|(_, n, _)| is_video_file(n) && !is_bonus_or_sample(n))
                .cloned()
                .collect();
            if videos.is_empty() {
                videos = files
                    .iter()
                    .filter(|(_, n, _)| is_video_file(n))
                    .cloned()
                    .collect();
            }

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
    for (sub_id, sub_name, sub_len) in subs.iter().take(2) {
        if let Ok(mut stream) = handle.clone().stream(*sub_id).await {
            let mut buf = Vec::with_capacity((*sub_len as usize).min(2 * 1024 * 1024));
            let read_res = tokio::time::timeout(Duration::from_millis(1200), stream.read_to_end(&mut buf)).await;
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
    let episode_hint = sv(&args["episode"]).trim().to_string();
    if !magnet.starts_with("magnet:?") {
        return json!({ "ok": false, "error": "无效的磁力链接" });
    }
    let sess = match get_session().await {
        Ok(s) => s,
        Err(e) => return json!({ "ok": false, "error": e }),
    };

    let btih = extract_btih(&magnet);
    let opts = AddTorrentOptions {
        overwrite: true,
        trackers: Some(TRACKERS.iter().map(|s| s.to_string()).collect()),
        ..Default::default()
    };

    // 秒播关键：优先用 .torrent 字节直接初始化，跳过 5~20s DHT 元数据等待
    let add_source = if let Some(torrent_bytes) = fetch_torrent_bytes(&btih).await {
        AddTorrent::from_bytes(torrent_bytes)
    } else {
        AddTorrent::from_url(&magnet)
    };

    let added = match sess.add_torrent(add_source, Some(opts)).await {
        Ok(r) => r,
        Err(e) => return json!({ "ok": false, "error": format!("添加磁力任务失败: {}", e) }),
    };
    let handle = match added.into_handle() {
        Some(h) => h,
        None => return json!({ "ok": false, "error": "无法获取磁力任务句柄" }),
    };

    match tokio::time::timeout(Duration::from_secs(20), handle.wait_until_initialized()).await {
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

    // 只快速读取内嵌字幕（<=1.2s），在线中文字幕交由前端异步拉取，绝不阻塞秒播起播
    let subtitles = if !sub_files.is_empty() {
        read_torrent_subtitles(&handle, &sub_files).await
    } else {
        Vec::new()
    };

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

    let existing = DOWNLOADS.lock().iter().find(|t| t.id == task_id).cloned();
    if let Some(existing) = existing {
        let _ = resume_download(&json!({ "id": existing.id })).await;
        return json!({ "ok": true, "task": existing, "alreadyExists": true });
    }

    let task = OfflineTask {
        id: task_id.clone(),
        title: if title_in.is_empty() { "磁力离线任务".into() } else { title_in.clone() },
        magnet: magnet.clone(),
        hash: btih.clone(),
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
        let add_src = if let Some(tb) = fetch_torrent_bytes(&btih).await {
            AddTorrent::from_bytes(tb)
        } else {
            AddTorrent::from_url(&magnet)
        };
        let added = match sess.add_torrent(add_src, Some(opts)).await {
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
        if tokio::time::timeout(Duration::from_secs(45), handle.wait_until_initialized()).await.is_err() {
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
            return json!({
                "ok": true,
                "streamUrl": format!("{}/p2p/{}", base, t.stream_id),
                "streamId": t.stream_id,
                "hash": t.hash,
                "fileName": entry.file_name,
                "size": entry.file_len,
                "magnet": t.magnet,
                "title": t.title,
                "subtitles": [],
                "cacheDir": p2p_dir().to_string_lossy()
            });
        }
    }
    play(&json!({ "magnet": t.magnet, "title": t.title })).await
}
