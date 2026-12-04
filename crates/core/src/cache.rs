//! 边看边缓存：在后台将当前播放的 HLS(.m3u8) 或直链(.mp4/.ts 等)影片缓存到本地，
//! 缓存完成后支持另存到用户指定目录（桌面端弹出保存框，Android 存至下载目录）。

use crate::{proxy, state};
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use url::Url;

static GEN: AtomicU64 = AtomicU64::new(1);
const MEDIA_CACHE_MAX: u64 = 8 * 1024 * 1024 * 1024; // 8 GiB 磁盘配额

#[derive(Clone, Debug)]
struct CacheEntry {
    url: String,
    title: String,
    status: String, // "caching" | "ready" | "error"
    done: u64,
    total: u64,
    bytes: u64,
    speed_bps: u64,
    ext: String,
    file_path: PathBuf,
    error: String,
    gen: u64,
}

static JOBS: Lazy<Mutex<HashMap<String, CacheEntry>>> = Lazy::new(|| Mutex::new(HashMap::new()));

fn cache_dir() -> PathBuf {
    let dir = state::cache_root_dir().join("media_cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn key_of(url: &str) -> String {
    let mut h = Sha256::new();
    h.update(url.as_bytes());
    let digest = h.finalize();
    format!("{:064x}", u128::from_be_bytes(digest[..16].try_into().unwrap()))
}

fn sv(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// 缓存目录已用字节数（简单遍历，调用频率低，可接受）
fn dir_bytes(dir: &std::path::Path) -> u64 {
    let mut total = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            if let Ok(m) = entry.metadata() {
                if m.is_dir() {
                    total += dir_bytes(&entry.path());
                } else {
                    total += m.len();
                }
            }
        }
    }
    total
}

fn infer_ext(url: &str) -> &'static str {
    let lower = url.split('?').next().unwrap_or("").to_lowercase();
    if lower.ends_with(".mp4") || lower.ends_with(".m4v") {
        "mp4"
    } else if lower.ends_with(".mov") {
        "mov"
    } else if lower.ends_with(".mkv") {
        "mkv"
    } else {
        "ts"
    }
}

fn is_m3u8_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    let path = lower.split('?').next().unwrap_or("");
    path.ends_with(".m3u8") || lower.contains("m3u8")
}

fn safe_filename(title: &str, ext: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = cleaned.trim_matches(['.', ' ', '_']);
    let stem = if stem.is_empty() { "四叶草TV影片" } else { stem };
    format!("{}.{}", stem, ext)
}

async fn fetch_bytes(url: &Url, referer: &str) -> Result<(Vec<u8>, String), String> {
    if proxy::blocked(url).await {
        return Err("目标地址被安全策略拦截".into());
    }
    let ref_hdr = if referer.is_empty() {
        url.origin().ascii_serialization()
    } else {
        referer.to_string()
    };
    let resp = proxy::CLIENT
        .get(url.as_str())
        .header("Referer", ref_hdr)
        .send()
        .await
        .map_err(|e| format!("请求失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    let bytes = resp.bytes().await.map_err(|e| format!("读取失败: {}", e))?;
    Ok((bytes.to_vec(), ct))
}

fn parse_master_best(text: &str, base: &Url) -> Option<Url> {
    let mut best_bw: u64 = 0;
    let mut best_url: Option<Url> = None;
    let mut pending_bw: Option<u64> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF") {
            let bw = line
                .split(',')
                .find_map(|part| part.trim().strip_prefix("BANDWIDTH="))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(1);
            pending_bw = Some(bw);
        } else if !line.starts_with('#') {
            if let Some(bw) = pending_bw.take() {
                if let Ok(u) = base.join(line) {
                    if bw >= best_bw || best_url.is_none() {
                        best_bw = bw;
                        best_url = Some(u);
                    }
                }
            }
        }
    }
    best_url
}

fn parse_segments(text: &str, base: &Url) -> Vec<(Url, f64)> {
    let mut segs = Vec::new();
    let mut pending_dur = 10.0_f64;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let num_str = rest.split(',').next().unwrap_or("").trim();
            if let Ok(d) = num_str.parse::<f64>() {
                if d > 0.0 && d.is_finite() {
                    pending_dur = d;
                }
            }
            continue;
        }
        if line.starts_with("#EXT-X-MAP:") {
            if let Some(rest) = line.split("URI=\"").nth(1) {
                if let Some(uri) = rest.split('"').next() {
                    if let Ok(u) = base.join(uri) {
                        segs.push((u, 0.0));
                    }
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Ok(u) = base.join(line) {
            segs.push((u, pending_dur));
            pending_dur = 10.0;
        }
    }
    segs
}

async fn run_hls(key: String, gen: u64, url: Url, referer: String, out_path: PathBuf) -> Result<(), String> {
    let (raw, _) = fetch_bytes(&url, &referer).await?;
    let mut text = String::from_utf8_lossy(&raw).into_owned();
    let mut media_url = url.clone();
    if text.contains("#EXT-X-STREAM-INF") {
        if let Some(next_url) = parse_master_best(&text, &url) {
            let (sub_raw, _) = fetch_bytes(&next_url, &referer).await?;
            text = String::from_utf8_lossy(&sub_raw).into_owned();
            media_url = next_url;
        }
    }
    let segs = parse_segments(&text, &media_url);
    if segs.is_empty() {
        return Err("未在播放列表中找到视频分片".into());
    }
    let total = segs.len() as u64;
    {
        let mut jobs = JOBS.lock();
        if let Some(e) = jobs.get_mut(&key) {
            if e.gen != gen {
                return Ok(());
            }
            e.total = total;
        }
    }

    let part_path = out_path.with_extension("part");
    let mut file = std::fs::File::create(&part_path).map_err(|e| format!("创建缓存文件失败: {}", e))?;
    let mut done = 0u64;
    let mut total_bytes = 0u64;
    let mut seg_meta: Vec<Value> = Vec::with_capacity(segs.len());
    let concurrency = state::snapshot()["preferences"]["cacheConcurrency"]
        .as_u64()
        .unwrap_or(8)
        .clamp(1, 32) as usize;

    for chunk in segs.chunks(concurrency) {
        let t_chunk = std::time::Instant::now();
        let mut chunk_bytes = 0u64;
        if JOBS.lock().get(&key).map(|e| e.gen != gen).unwrap_or(true) {
            let _ = std::fs::remove_file(&part_path);
            return Ok(());
        }
        let mut futs = Vec::with_capacity(chunk.len());
        for (seg_url, _) in chunk {
            let r = referer.clone();
            futs.push(async move { fetch_bytes(seg_url, &r).await });
        }
        let results = futures_util::future::join_all(futs).await;
        for (idx, res) in results.into_iter().enumerate() {
            if let Ok((data, _)) = res {
                let offset = total_bytes;
                file.write_all(&data).map_err(|e| format!("写入缓存失败: {}", e))?;
                let blen = data.len() as u64;
                let dur = chunk[idx].1;
                seg_meta.push(json!([offset, blen, dur]));
                total_bytes += blen;
                chunk_bytes += blen;
                done += 1;
            }
        }
        let mut jobs = JOBS.lock();
        if let Some(e) = jobs.get_mut(&key) {
            if e.gen != gen {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Ok(());
            }
            let secs = t_chunk.elapsed().as_secs_f64().max(0.05);
            let inst_bps = (chunk_bytes as f64 / secs) as u64;
            e.done = done;
            e.bytes = total_bytes;
            e.speed_bps = if e.speed_bps == 0 { inst_bps } else { (e.speed_bps * 6 + inst_bps * 4) / 10 };
        }
    }
    if done == 0 {
        return Err("所有视频分片下载失败".into());
    }
    file.flush().map_err(|e| format!("刷新缓存失败: {}", e))?;
    drop(file);
    std::fs::rename(&part_path, &out_path).map_err(|e| format!("保存缓存文件失败: {}", e))?;
    let segs_path = cache_dir().join(format!("{}.segs.json", key));
    if let Ok(s) = serde_json::to_string(&seg_meta) {
        let _ = std::fs::write(&segs_path, s);
    }
    Ok(())
}

async fn run_direct(key: String, gen: u64, url: Url, referer: String, out_path: PathBuf) -> Result<(), String> {
    if proxy::blocked(&url).await {
        return Err("目标地址被安全策略拦截".into());
    }
    let ref_hdr = if referer.is_empty() {
        url.origin().ascii_serialization()
    } else {
        referer
    };
    let resp = proxy::CLIENT
        .get(url.as_str())
        .header("Referer", ref_hdr)
        .send()
        .await
        .map_err(|e| format!("请求失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(0);
    {
        let mut jobs = JOBS.lock();
        if let Some(e) = jobs.get_mut(&key) {
            if e.gen != gen {
                return Ok(());
            }
            e.total = total;
        }
    }
    let part_path = out_path.with_extension("part");
    let mut file = std::fs::File::create(&part_path).map_err(|e| format!("创建缓存文件失败: {}", e))?;
    let mut stream = resp.bytes_stream();
    let mut bytes = 0u64;
    let mut last_tick = std::time::Instant::now();
    let mut tick_bytes = 0u64;
    while let Some(chunk) = stream.next().await {
        if JOBS.lock().get(&key).map(|e| e.gen != gen).unwrap_or(true) {
            drop(file);
            let _ = std::fs::remove_file(&part_path);
            return Ok(());
        }
        let c = chunk.map_err(|e| format!("下载流中断: {}", e))?;
        file.write_all(&c).map_err(|e| format!("写入缓存失败: {}", e))?;
        let clen = c.len() as u64;
        bytes += clen;
        tick_bytes += clen;
        let elapsed = last_tick.elapsed().as_secs_f64();
        let mut jobs = JOBS.lock();
        if let Some(e) = jobs.get_mut(&key) {
            e.bytes = bytes;
            e.done = bytes;
            if elapsed >= 0.4 {
                let inst_bps = (tick_bytes as f64 / elapsed) as u64;
                e.speed_bps = if e.speed_bps == 0 { inst_bps } else { (e.speed_bps * 6 + inst_bps * 4) / 10 };
                tick_bytes = 0;
                last_tick = std::time::Instant::now();
            }
        }
    }
    file.flush().map_err(|e| format!("刷新缓存失败: {}", e))?;
    drop(file);
    std::fs::rename(&part_path, &out_path).map_err(|e| format!("保存缓存文件失败: {}", e))?;
    Ok(())
}

fn meta_path_for(key: &str) -> PathBuf {
    cache_dir().join(format!("{}.meta.json", key))
}

fn write_meta(key: &str, title: &str, url: &str, ext: &str) {
    let payload = json!({
        "id": key,
        "title": if title.is_empty() { "在线缓存影片" } else { title },
        "url": url,
        "ext": ext,
    });
    let _ = std::fs::write(meta_path_for(key), payload.to_string());
}

fn evict_if_over_quota() {
    let dir = cache_dir();
    let mut used = dir_bytes(&dir);
    if used <= MEDIA_CACHE_MAX {
        return;
    }
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("json") {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                if m.is_file() {
                    let mt = m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    files.push((mt, m.len(), p));
                }
            }
        }
    }
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if used <= MEDIA_CACHE_MAX * 8 / 10 {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            used = used.saturating_sub(len);
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                let _ = std::fs::remove_file(meta_path_for(stem));
                let _ = std::fs::remove_file(dir.join(format!("{}.segs.json", stem)));
            }
        }
    }
}

pub fn start(args: &Value) -> Value {
    let raw_url = sv(&args["url"]).trim().to_string();
    let referer = sv(&args["referer"]).trim().to_string();
    let title = sv(&args["title"]).trim().to_string();
    if raw_url.is_empty() {
        return json!({ "ok": false, "error": "播放地址为空" });
    }
    let parsed = match Url::parse(&raw_url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        _ => return json!({ "ok": false, "error": "仅支持 http/https 地址缓存" }),
    };

    let key = key_of(&raw_url);
    let ext = if is_m3u8_url(&raw_url) { "ts" } else { infer_ext(&raw_url) };
    let out_path = cache_dir().join(format!("{}.{}", key, ext));
    if !title.is_empty() {
        write_meta(&key, &title, &raw_url, ext);
    }

    {
        let mut jobs = JOBS.lock();
        if let Some(cur) = jobs.get_mut(&key) {
            if !title.is_empty() && cur.title.is_empty() {
                cur.title = title.clone();
            }
            if cur.status == "caching" || (cur.status == "ready" && cur.file_path.exists()) {
                return status_json(cur);
            }
        }
    }

    if out_path.exists() {
        if let Ok(meta) = std::fs::metadata(&out_path) {
            if meta.len() > 0 {
                let entry = CacheEntry {
                    url: raw_url.clone(),
                    title: if title.is_empty() { "在线缓存影片".into() } else { title },
                    status: "ready".into(),
                    done: 1,
                    total: 1,
                    bytes: meta.len(),
                    speed_bps: 0,
                    ext: ext.into(),
                    file_path: out_path,
                    error: String::new(),
                    gen: 0,
                };
                let res = status_json(&entry);
                JOBS.lock().insert(key, entry);
                return res;
            }
        }
    }

    evict_if_over_quota();

    let gen = GEN.fetch_add(1, Ordering::SeqCst);
    let disp_title = if title.is_empty() { "在线缓存影片".into() } else { title.clone() };
    write_meta(&key, &disp_title, &raw_url, ext);
    let entry = CacheEntry {
        url: raw_url.clone(),
        title: disp_title,
        status: "caching".into(),
        done: 0,
        total: 0,
        bytes: 0,
        speed_bps: 0,
        ext: ext.into(),
        file_path: out_path.clone(),
        error: String::new(),
        gen,
    };
    JOBS.lock().insert(key.clone(), entry);

    let key_c = key.clone();
    tauri::async_runtime::spawn(async move {
        let res = if is_m3u8_url(&raw_url) {
            run_hls(key_c.clone(), gen, parsed, referer, out_path).await
        } else {
            run_direct(key_c.clone(), gen, parsed, referer, out_path).await
        };
        let mut jobs = JOBS.lock();
        if let Some(e) = jobs.get_mut(&key_c) {
            if e.gen != gen {
                return;
            }
            match res {
                Ok(()) => {
                    e.status = "ready".into();
                    if e.total == 0 {
                        e.total = e.done.max(1);
                        e.done = e.total;
                    }
                    e.speed_bps = 0;
                    e.error.clear();
                }
                Err(err) => {
                    e.status = "error".into();
                    e.error = err;
                }
            }
        }
    });

    json!({ "ok": true, "id": key, "status": "caching", "progress": 0, "done": 0, "total": 0, "bytes": 0, "ext": ext, "url": sv(&args["url"]), "cacheDir": cache_dir().to_string_lossy() })
}

fn status_json(e: &CacheEntry) -> Value {
    let progress = if e.status == "ready" {
        100
    } else if e.total > 0 {
        ((e.done.saturating_mul(100)) / e.total).min(99)
    } else {
        0
    };
    json!({
        "ok": true,
        "id": key_of(&e.url),
        "status": e.status,
        "progress": progress,
        "done": e.done,
        "total": e.total,
        "bytes": e.bytes,
        "speedBps": e.speed_bps,
        "ext": e.ext,
        "url": e.url,
        "error": e.error,
        "cacheDir": cache_dir().to_string_lossy()
    })
}

pub fn status(args: &Value) -> Value {
    let raw_url = sv(&args["url"]).trim().to_string();
    let dir_str = cache_dir().to_string_lossy().to_string();
    if raw_url.is_empty() {
        return json!({ "ok": true, "status": "idle", "progress": 0, "done": 0, "total": 0, "bytes": 0, "cacheDir": dir_str });
    }
    let key = key_of(&raw_url);
    if let Some(e) = JOBS.lock().get(&key) {
        return status_json(e);
    }
    json!({ "ok": true, "status": "idle", "progress": 0, "done": 0, "total": 0, "bytes": 0, "url": raw_url, "cacheDir": dir_str })
}

fn dir_stats(dir: &std::path::Path) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, 0); };
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(m) = entry.metadata() {
            if m.is_dir() {
                let (b, f) = dir_stats(&p);
                bytes += b;
                files += f;
            } else {
                bytes += m.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

fn clear_dir_contents(dir: &std::path::Path) -> (u64, u64) {
    let mut freed = 0u64;
    let mut removed = 0u64;
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, 0); };
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(m) = entry.metadata() {
            if m.is_dir() {
                let (b, f) = clear_dir_contents(&p);
                freed += b;
                removed += f;
                let _ = std::fs::remove_dir(&p);
            } else {
                let len = m.len();
                if std::fs::remove_file(&p).is_ok() {
                    freed += len;
                    removed += 1;
                }
            }
        }
    }
    (freed, removed)
}

pub fn list() -> Value {
    let dir = cache_dir();
    let mut items: Vec<Value> = Vec::new();
    let mut seen_keys = std::collections::HashSet::new();
    {
        let jobs = JOBS.lock();
        for (key, e) in jobs.iter() {
            seen_keys.insert(key.clone());
            let mut j = status_json(e);
            j["id"] = json!(key);
            j["kind"] = json!("media");
            j["title"] = json!(if e.title.is_empty() { "在线缓存影片" } else { &e.title });
            j["fileName"] = json!(e.file_path.file_name().and_then(|n| n.to_str()).unwrap_or(""));
            items.push(j);
        }
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if !matches!(ext.as_str(), "ts" | "mp4" | "mkv" | "mov") {
                continue;
            }
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if stem.is_empty() || seen_keys.contains(&stem) {
                continue;
            }
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if bytes == 0 {
                continue;
            }
            let (mut title, mut url) = ("在线缓存影片".to_string(), String::new());
            if let Ok(raw_m) = std::fs::read_to_string(meta_path_for(&stem)) {
                if let Ok(mv) = serde_json::from_str::<Value>(&raw_m) {
                    if let Some(t) = mv["title"].as_str() { if !t.is_empty() { title = t.to_string(); } }
                    if let Some(u) = mv["url"].as_str() { url = u.to_string(); }
                }
            }
            items.push(json!({
                "ok": true,
                "id": stem,
                "kind": "media",
                "title": title,
                "url": url,
                "status": "ready",
                "progress": 100,
                "done": 1,
                "total": 1,
                "bytes": bytes,
                "ext": ext,
                "fileName": p.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                "error": "",
                "cacheDir": dir.to_string_lossy()
            }));
        }
    }
    items.sort_by_key(|it| match it["status"].as_str().unwrap_or("") {
        "caching" => 0u8,
        "ready" => 1u8,
        _ => 2u8,
    });
    json!({ "ok": true, "items": items, "cacheDir": dir.to_string_lossy() })
}

pub fn remove(args: &Value) -> Value {
    let id = sv(&args["id"]).trim().to_string();
    if id.is_empty() {
        return json!({ "ok": false, "error": "缺少缓存 ID" });
    }
    JOBS.lock().remove(&id);
    let dir = cache_dir();
    for ext in ["ts", "mp4", "mkv", "mov", "part", "meta.json", "segs.json"] {
        let _ = std::fs::remove_file(dir.join(format!("{}.{}", id, ext)));
    }
    json!({ "ok": true })
}

pub fn play_url(args: &Value) -> Value {
    let id = sv(&args["id"]).trim().to_string();
    if id.is_empty() {
        return json!({ "ok": false, "error": "缺少缓存 ID" });
    }
    let dir = cache_dir();
    for ext in ["ts", "mp4", "mkv", "mov"] {
        let fname = format!("{}.{}", id, ext);
        let p = dir.join(&fname);
        if p.exists() {
            if ext == "ts" && dir.join(format!("{}.segs.json", id)).exists() {
                if let Some(stream_url) = proxy::local_cache_url(&format!("{}.m3u8", id)) {
                    return json!({ "ok": true, "streamUrl": stream_url, "ext": ext, "isM3u8": true, "fileName": fname });
                }
            }
            if let Some(stream_url) = proxy::local_cache_url(&fname) {
                return json!({ "ok": true, "streamUrl": stream_url, "ext": ext, "isM3u8": false, "fileName": fname });
            }
        }
    }
    json!({ "ok": false, "error": "本地缓存文件尚未完成或已被删除" })
}

pub fn info() -> Value {
    let media_dir = cache_dir();
    let p2p_dir = crate::magnet::p2p_dir();
    let cover_dir = state::cache_root_dir().join("covercache");
    let _ = std::fs::create_dir_all(&cover_dir);
    let root_info = state::cache_dir_info();

    let (mb, mf) = dir_stats(&media_dir);
    let (pb, pf) = dir_stats(&p2p_dir);
    let (cb, cf) = dir_stats(&cover_dir);
    json!({
        "ok": true,
        "cacheRoot": root_info["current"],
        "defaultCacheRoot": root_info["defaultDir"],
        "customCacheDir": root_info["customDir"],
        "isCustomCacheDir": root_info["isCustom"],
        "mediaCache": { "path": media_dir.to_string_lossy(), "bytes": mb, "files": mf },
        "p2pCache": { "path": p2p_dir.to_string_lossy(), "bytes": pb, "files": pf },
        "coverCache": { "path": cover_dir.to_string_lossy(), "bytes": cb, "files": cf },
        "totalBytes": mb + pb + cb
    })
}

pub async fn clear() -> Value {
    GEN.fetch_add(1, Ordering::SeqCst);
    JOBS.lock().clear();
    crate::magnet::clear_all().await;

    let media_dir = cache_dir();
    let p2p_dir = crate::magnet::p2p_dir();
    let cover_dir = state::cache_root_dir().join("covercache");

    let (mb, mf) = clear_dir_contents(&media_dir);
    let (pb, pf) = clear_dir_contents(&p2p_dir);
    let (cb, cf) = clear_dir_contents(&cover_dir);
    json!({
        "ok": true,
        "freedBytes": mb + pb + cb,
        "filesRemoved": mf + pf + cf
    })
}

pub fn open_dir(args: &Value) -> Value {
    let kind = sv(&args["kind"]);
    let dir = match kind.as_str() {
        "p2p" => crate::magnet::p2p_dir(),
        "cover" => state::cache_root_dir().join("covercache"),
        "root" => state::cache_root_dir(),
        _ => cache_dir(),
    };
    let _ = std::fs::create_dir_all(&dir);
    match tauri_plugin_opener::open_path(dir.to_string_lossy().as_ref(), None::<&str>) {
        Ok(_) => json!({ "ok": true, "path": dir.to_string_lossy() }),
        Err(e) => json!({ "ok": false, "error": format!("打开目录失败: {}", e), "path": dir.to_string_lossy() }),
    }
}

fn check_writable_dir(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("无法创建缓存目录: {}", e))?;
    let probe = dir.join(format!(".syc_probe_{}", std::process::id()));
    std::fs::write(&probe, b"ok").map_err(|e| format!("缓存目录不可写: {}", e))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

pub async fn set_dir(args: &Value) -> Value {
    let raw = sv(&args["path"]).trim().to_string();
    if !raw.is_empty() {
        let target = PathBuf::from(&raw);
        if let Err(e) = check_writable_dir(&target) {
            return json!({ "ok": false, "error": e });
        }
    }
    state::save_now(&json!({ "preferences": { "customCacheDir": raw } }));
    crate::cover::set_cache_root(state::cache_root_dir());
    crate::magnet::on_cache_dir_changed().await;
    let mut res = info();
    res["ok"] = json!(true);
    res
}

pub async fn pick_dir(app: &tauri::AppHandle) -> Value {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_dialog::DialogExt;
        let app_c = app.clone();
        let picked = tokio::task::spawn_blocking(move || {
            app_c
                .dialog()
                .file()
                .set_title("选择视频缓存目录")
                .blocking_pick_folder()
        })
        .await
        .ok()
        .flatten();
        let Some(folder) = picked else {
            return json!({ "ok": false, "canceled": true });
        };
        let path = match folder.into_path() {
            Ok(p) => p,
            Err(e) => return json!({ "ok": false, "error": format!("目录路径无效: {}", e) }),
        };
        return set_dir(&json!({ "path": path.to_string_lossy() })).await;
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        json!({ "ok": false, "error": "移动端暂不支持自定义目录选择" })
    }
}

pub async fn save(app: &tauri::AppHandle, args: &Value) -> Value {
    let raw_url = sv(&args["url"]).trim().to_string();
    let title = sv(&args["title"]);
    if raw_url.is_empty() {
        return json!({ "ok": false, "error": "播放地址为空" });
    }
    let key = key_of(&raw_url);
    let entry = match JOBS.lock().get(&key).cloned() {
        Some(e) => e,
        None => return json!({ "ok": false, "error": "当前影片尚未开始缓存" }),
    };
    if entry.status != "ready" || !entry.file_path.exists() {
        return json!({ "ok": false, "error": "影片尚未缓存完成，请等待缓存到 100%" });
    }

    let filename = safe_filename(&title, &entry.ext);

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_dialog::DialogExt;
        let app_c = app.clone();
        let src = entry.file_path.clone();
        let ext = entry.ext.clone();
        let fname = filename.clone();
        return tokio::task::spawn_blocking(move || {
            let picked = app_c
                .dialog()
                .file()
                .set_title("另存缓存影片")
                .set_file_name(&fname)
                .add_filter("视频文件", &[ext.as_str()])
                .blocking_save_file();
            let Some(dest) = picked else {
                return json!({ "ok": false, "canceled": true });
            };
            let dest_path = match dest.into_path() {
                Ok(p) => p,
                Err(e) => return json!({ "ok": false, "error": format!("保存路径无效: {}", e) }),
            };
            match std::fs::copy(&src, &dest_path) {
                Ok(_) => json!({ "ok": true, "path": dest_path.to_string_lossy() }),
                Err(e) => json!({ "ok": false, "error": format!("保存失败: {}", e) }),
            }
        })
        .await
        .unwrap_or_else(|e| json!({ "ok": false, "error": format!("保存任务异常: {}", e) }));
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        let candidates = [
            PathBuf::from("/storage/emulated/0/Download").join(&filename),
            state::data_dir().join("downloads").join(&filename),
        ];
        for dest in candidates {
            if let Some(p) = dest.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            if std::fs::copy(&entry.file_path, &dest).is_ok() {
                return json!({ "ok": true, "path": dest.to_string_lossy() });
            }
        }
        json!({ "ok": false, "error": "保存到本地目录失败" })
    }
}
