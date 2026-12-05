//! 边看边缓存：在后台将当前播放的 HLS(.m3u8) 或直链(.mp4/.ts 等)影片缓存到本地，
//! 缓存完成后支持另存到用户指定目录（桌面端弹出保存框，Android 存至下载目录）。

use crate::{proxy, state};
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use url::Url;

static GEN: AtomicU64 = AtomicU64::new(1);
const MEDIA_CACHE_MAX: u64 = 8 * 1024 * 1024 * 1024; // 8 GiB 磁盘配额

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HlsSeg {
    url: String,
    dur: f64,
    #[serde(default)]
    key_uri: Option<String>,
    #[serde(default)]
    iv_hex: Option<String>,
    #[serde(default)]
    seq: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HlsManifest {
    referer: String,
    target_duration: u64,
    segs: Vec<HlsSeg>,
}

struct HlsSession {
    key: String,
    dir: PathBuf,
    manifest: HlsManifest,
    focus_idx: AtomicUsize,
    cached_mask: Mutex<Vec<bool>>,
    inflight: Mutex<HashMap<usize, Arc<tokio::sync::Notify>>>,
    key_cache: Mutex<HashMap<String, [u8; 16]>>,
}

static HLS_SESSIONS: Lazy<Mutex<HashMap<String, Arc<HlsSession>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

fn hls_dir_for(key: &str) -> PathBuf {
    cache_dir().join(key)
}

fn hls_manifest_path(key: &str) -> PathBuf {
    hls_dir_for(key).join("manifest.json")
}

fn hls_seg_path(dir: &std::path::Path, idx: usize) -> PathBuf {
    dir.join(format!("seg_{:06}.ts", idx))
}

fn scan_hls_dir_state(dir: &std::path::Path, total: usize) -> (Vec<bool>, u64, u64) {
    let mut mask = vec![false; total];
    let mut done = 0u64;
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let fname = entry.file_name();
            let s = fname.to_string_lossy();
            if let Some(rest) = s.strip_prefix("seg_").and_then(|x| x.strip_suffix(".ts")) {
                if let Ok(idx) = rest.parse::<usize>() {
                    if idx < total {
                        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                        if len > 0 {
                            mask[idx] = true;
                            done += 1;
                            bytes += len;
                        }
                    }
                }
            }
        }
    }
    (mask, done, bytes)
}

/// 缓存 ID 安全校验（来自前端 IPC / 本地代理路径参数，一律视为不可信输入）。
/// 合法 ID 只由 ASCII 字母数字、`-`、`_` 组成，长度 1..=128：
/// 天然排除 `..`、`/`、`\`、盘符 `C:`、UNC、NTFS ADS 与绝对路径，
/// 保证 `cache_dir().join(id)` 永远落在缓存目录的直接子级。
pub(crate) fn safe_cache_id(id: &str) -> Option<&str> {
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    if id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        Some(id)
    } else {
        None
    }
}

/// 本地缓存文件名校验：`<安全ID>.<受支持扩展名>`，供 `/local-cache/:name` 路由使用。
pub(crate) fn safe_cache_file_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false; };
    safe_cache_id(stem).is_some() && matches!(ext, "ts" | "mp4" | "mkv" | "mov" | "m3u8")
}

fn load_or_init_hls_session(key: &str) -> Option<(Arc<HlsSession>, u64, u64)> {
    safe_cache_id(key)?;
    if let Some(sess) = HLS_SESSIONS.lock().get(key).cloned() {
        let done = sess.cached_mask.lock().iter().filter(|b| **b).count() as u64;
        let bytes = JOBS.lock().get(key).map(|e| e.bytes).unwrap_or_else(|| dir_bytes(&sess.dir));
        return Some((sess, done, bytes));
    }
    let mp = hls_manifest_path(key);
    let raw = std::fs::read_to_string(&mp).ok()?;
    let manifest: HlsManifest = serde_json::from_str(&raw).ok()?;
    if manifest.segs.is_empty() {
        return None;
    }
    let dir = hls_dir_for(key);
    let (mask, done, bytes) = scan_hls_dir_state(&dir, manifest.segs.len());
    let sess = Arc::new(HlsSession {
        key: key.to_string(),
        dir,
        manifest,
        focus_idx: AtomicUsize::new(0),
        cached_mask: Mutex::new(mask),
        inflight: Mutex::new(HashMap::new()),
        key_cache: Mutex::new(HashMap::new()),
    });
    HLS_SESSIONS.lock().insert(key.to_string(), sess.clone());
    Some((sess, done, bytes))
}

fn cached_ranges_for(key: &str) -> Vec<[f64; 2]> {
    let sess = match HLS_SESSIONS.lock().get(key).cloned() {
        Some(s) => s,
        None => return vec![],
    };
    let mask = sess.cached_mask.lock();
    let total = mask.len();
    if total == 0 {
        return vec![];
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < total {
        if !mask[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < total && mask[i] {
            i += 1;
        }
        let s_pct = ((start as f64) * 1000.0 / (total as f64)).round() / 10.0;
        let e_pct = ((i as f64) * 1000.0 / (total as f64)).round() / 10.0;
        out.push([s_pct, e_pct.min(100.0)]);
    }
    out
}

pub async fn serve_hls_playlist(id: &str) -> Option<String> {
    let (sess, _, _) = load_or_init_hls_session(id)?;
    let target_dur = sess.manifest.target_duration.max(1);
    let mut m3u8 = format!(
        "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n",
        target_dur
    );
    for (idx, seg) in sess.manifest.segs.iter().enumerate() {
        let seg_url = proxy::hls_cache_seg_url(id, idx)?;
        if seg.dur <= 0.0 {
            m3u8.push_str(&format!("#EXT-X-MAP:URI=\"{}\"\n", seg_url));
        } else {
            m3u8.push_str(&format!("#EXTINF:{:.3},\n{}\n", seg.dur, seg_url));
        }
    }
    m3u8.push_str("#EXT-X-ENDLIST\n");
    Some(m3u8)
}

async fn ensure_segment_cached(sess: &Arc<HlsSession>, idx: usize) -> Result<Vec<u8>, String> {
    let seg = sess.manifest.segs.get(idx).ok_or_else(|| "分片越界".to_string())?;
    let seg_path = hls_seg_path(&sess.dir, idx);

    // 1. 磁盘已有：直接读取，0 流量秒回
    if let Ok(bytes) = tokio::fs::read(&seg_path).await {
        if !bytes.is_empty() {
            let mut mask = sess.cached_mask.lock();
            if idx < mask.len() {
                mask[idx] = true;
            }
            return Ok(bytes);
        }
    }

    // 2. Singleflight 去重：若后台预取或另一请求正在拉同一分片，等待其落盘后直接读
    let waiter = {
        let mut inflight = sess.inflight.lock();
        if let Some(n) = inflight.get(&idx) {
            Some(n.clone())
        } else {
            inflight.insert(idx, Arc::new(tokio::sync::Notify::new()));
            None
        }
    };
    if let Some(notify) = waiter {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(15), notify.notified()).await;
        if let Ok(bytes) = tokio::fs::read(&seg_path).await {
            if !bytes.is_empty() {
                return Ok(bytes);
            }
        }
        // 若前驱失败，继续自己拉取
        sess.inflight.lock().entry(idx).or_insert_with(|| Arc::new(tokio::sync::Notify::new()));
    }

    // 3. 下载、按需 AES-128-CBC 解密并原子写入明文分片（同时兼容本地播放与另存导出）
    let parsed_url = Url::parse(&seg.url).map_err(|e| format!("分片地址无效: {}", e));
    let mut fetch_res = match parsed_url {
        Ok(u) => fetch_bytes(&u, &sess.manifest.referer).await.map(|(b, _)| b),
        Err(e) => Err(e),
    };
    if let (Ok(raw_bytes), Some(key_uri)) = (&fetch_res, seg.key_uri.as_deref()) {
        match fetch_hls_key(sess, key_uri).await {
            Ok(aes_key) => {
                let iv = parse_iv_bytes(seg.iv_hex.as_deref(), seg.seq);
                fetch_res = decrypt_aes128_cbc(raw_bytes, &aes_key, &iv);
            }
            Err(e) => {
                fetch_res = Err(format!("拉取 AES-128 密钥失败: {}", e));
            }
        }
    }

    let result = match fetch_res {
        Ok(bytes) if !bytes.is_empty() => {
            let _ = std::fs::create_dir_all(&sess.dir);
            let tmp_path = sess.dir.join(format!("seg_{:06}.tmp", idx));
            let write_ok = tokio::fs::write(&tmp_path, &bytes).await.is_ok()
                && tokio::fs::rename(&tmp_path, &seg_path).await.is_ok();
            if write_ok {
                let (done_now, total_now) = {
                    let mut mask = sess.cached_mask.lock();
                    if idx < mask.len() {
                        mask[idx] = true;
                    }
                    (mask.iter().filter(|b| **b).count() as u64, mask.len() as u64)
                };
                let mut jobs = JOBS.lock();
                if let Some(e) = jobs.get_mut(&sess.key) {
                    e.done = done_now;
                    e.total = total_now;
                    e.bytes = e.bytes.saturating_add(bytes.len() as u64);
                    if total_now > 0 && done_now >= total_now {
                        e.status = "ready".into();
                        e.speed_bps = 0;
                        e.error.clear();
                    }
                }
            }
            Ok(bytes)
        }
        Ok(_) => Err("分片内容为空".into()),
        Err(e) => Err(e),
    };

    if let Some(notify) = sess.inflight.lock().remove(&idx) {
        notify.notify_waiters();
    }
    result
}

pub async fn serve_hls_segment(id: &str, idx: usize) -> Result<Vec<u8>, String> {
    let (sess, _, _) = load_or_init_hls_session(id).ok_or_else(|| "缓存会话不存在".to_string())?;
    // 记录播放器当前读取位置，后台预取协程立刻切换为从 idx 往后优先下载！
    sess.focus_idx.store(idx, Ordering::Relaxed);
    ensure_segment_cached(&sess, idx).await
}

async fn run_hls_shared(key: String, gen: u64, sess: Arc<HlsSession>) {
    let total = sess.manifest.segs.len();
    if total == 0 {
        return;
    }
    let concurrency = state::snapshot()["preferences"]["cacheConcurrency"]
        .as_u64()
        .unwrap_or(8)
        .clamp(1, 32) as usize;
    let mut failed_counts: HashMap<usize, u8> = HashMap::new();

    loop {
        if JOBS.lock().get(&key).map(|e| e.gen != gen).unwrap_or(true) {
            return;
        }
        let focus = sess.focus_idx.load(Ordering::Relaxed).min(total.saturating_sub(1));
        let batch: Vec<usize> = {
            let mask = sess.cached_mask.lock();
            let inflight = sess.inflight.lock();
            let mut picks = Vec::with_capacity(concurrency);
            // 优先从播放器当前位置（含拖拽后的新位置）向后顺序预取，尾段完成后再回头补齐前段
            for idx in (focus..total).chain(0..focus) {
                if !mask[idx] && !inflight.contains_key(&idx) && failed_counts.get(&idx).copied().unwrap_or(0) < 2 {
                    picks.push(idx);
                    if picks.len() >= concurrency {
                        break;
                    }
                }
            }
            picks
        };

        if batch.is_empty() {
            let actual_done = sess.cached_mask.lock().iter().filter(|b| **b).count() as u64;
            let failed = (total as u64).saturating_sub(actual_done);
            let mut jobs = JOBS.lock();
            if let Some(e) = jobs.get_mut(&key) {
                if e.gen == gen {
                    e.done = actual_done;
                    e.total = total as u64;
                    e.speed_bps = 0;
                    if failed == 0 && actual_done > 0 {
                        e.status = "ready".into();
                        e.error.clear();
                    } else if actual_done > 0 {
                        e.status = "ready".into();
                        e.error = format!("已缓存 {}/{} 分片（{} 片失败）", actual_done, total, failed);
                    } else {
                        e.status = "error".into();
                        e.error = "所有视频分片下载失败".into();
                    }
                }
            }
            return;
        }

        let t_batch = std::time::Instant::now();
        let futs = batch.iter().map(|&idx| {
            let s = sess.clone();
            async move { (idx, ensure_segment_cached(&s, idx).await) }
        });
        let results = futures_util::future::join_all(futs).await;
        let mut batch_bytes = 0u64;
        for (idx, res) in results {
            match res {
                Ok(b) => { batch_bytes += b.len() as u64; }
                Err(_) => { *failed_counts.entry(idx).or_insert(0) += 1; }
            }
        }
        let secs = t_batch.elapsed().as_secs_f64().max(0.05);
        let inst_bps = (batch_bytes as f64 / secs) as u64;
        let mut jobs = JOBS.lock();
        if let Some(e) = jobs.get_mut(&key) {
            if e.gen != gen {
                return;
            }
            e.speed_bps = if e.speed_bps == 0 { inst_bps } else { (e.speed_bps * 6 + inst_bps * 4) / 10 };
        }
    }
}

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

/// 缓存 ID：URL 的 SHA256 前 16 字节。注意：历史上以 `{:064x}` 格式化 u128（前补 32 个 0，共 64 字符），
/// 这只是“稳定标识符”而非摘要比对，改动格式会让用户磁盘上已有的缓存全部失联，因此刻意保持不变。
fn key_of(url: &str) -> String {
    let mut h = Sha256::new();
    h.update(url.as_bytes());
    let digest = h.finalize();
    let mut first = [0u8; 16];
    first.copy_from_slice(&digest[..16]);
    format!("{:064x}", u128::from_be_bytes(first))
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

fn parse_ext_x_key(line: &str, base: &Url) -> Option<(Option<String>, Option<String>)> {
    let rest = line.strip_prefix("#EXT-X-KEY:")?;
    let method = rest
        .split(',')
        .find_map(|p| p.trim().strip_prefix("METHOD="))
        .unwrap_or("")
        .trim()
        .to_uppercase();
    if method == "NONE" {
        return Some((None, None));
    }
    if method != "AES-128" {
        return None;
    }
    let uri_raw = rest.split("URI=\"").nth(1)?.split('"').next()?.trim();
    let key_url = base.join(uri_raw).ok()?.to_string();
    let iv_hex = rest
        .split(',')
        .find_map(|p| p.trim().strip_prefix("IV="))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    Some((Some(key_url), iv_hex))
}

fn parse_iv_bytes(iv_hex: Option<&str>, seq: u64) -> [u8; 16] {
    if let Some(raw) = iv_hex {
        let hex = raw.trim().trim_start_matches("0x").trim_start_matches("0X");
        let padded = if hex.len() < 32 {
            format!("{:0>32}", hex)
        } else {
            hex[hex.len() - 32..].to_string()
        };
        let mut out = [0u8; 16];
        let mut ok = true;
        for i in 0..16 {
            if let Ok(b) = u8::from_str_radix(&padded[i * 2..i * 2 + 2], 16) {
                out[i] = b;
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            return out;
        }
    }
    (seq as u128).to_be_bytes()
}

fn decrypt_aes128_cbc(ciphertext: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>, String> {
    use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err("AES-128 分片长度不是 16 字节倍数".into());
    }
    let mut buf = ciphertext.to_vec();
    let pt = Aes128CbcDec::new(key.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|_| "AES-128-CBC 解密或 PKCS7 填充校验失败".to_string())?;
    Ok(pt.to_vec())
}

async fn fetch_hls_key(sess: &Arc<HlsSession>, key_uri: &str) -> Result<[u8; 16], String> {
    if let Some(cached) = sess.key_cache.lock().get(key_uri).copied() {
        return Ok(cached);
    }
    let u = Url::parse(key_uri).map_err(|e| format!("密钥地址无效: {}", e))?;
    let (bytes, _) = fetch_bytes(&u, &sess.manifest.referer).await?;
    if bytes.len() != 16 {
        return Err(format!("AES-128 密钥长度异常: {} 字节", bytes.len()));
    }
    let mut key = [0u8; 16];
    key.copy_from_slice(&bytes);
    sess.key_cache.lock().insert(key_uri.to_string(), key);
    Ok(key)
}

fn parse_segments_with_keys(text: &str, base: &Url) -> Vec<HlsSeg> {
    let mut segs = Vec::new();
    let mut pending_dur = 10.0_f64;
    let mut seq: u64 = 0;
    let mut cur_key: Option<String> = None;
    let mut cur_iv: Option<String> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            if let Ok(n) = rest.trim().parse::<u64>() {
                seq = n;
            }
            continue;
        }
        if line.starts_with("#EXT-X-KEY:") {
            if let Some((k, iv)) = parse_ext_x_key(line, base) {
                cur_key = k;
                cur_iv = iv;
            }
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
                        segs.push(HlsSeg {
                            url: u.to_string(),
                            dur: 0.0,
                            key_uri: None,
                            iv_hex: None,
                            seq,
                        });
                    }
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Ok(u) = base.join(line) {
            segs.push(HlsSeg {
                url: u.to_string(),
                dur: pending_dur,
                key_uri: cur_key.clone(),
                iv_hex: cur_iv.clone(),
                seq,
            });
            seq = seq.saturating_add(1);
            pending_dur = 10.0;
        }
    }
    segs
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

#[allow(dead_code)]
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

fn evict_in_dir(dir: &std::path::Path, max_bytes: u64) {
    let mut used = dir_bytes(dir);
    if used <= max_bytes {
        return;
    }
    let target = max_bytes.saturating_mul(8) / 10;
    // 同时覆盖单文件缓存与 HLS 分片子目录，按最久未修改优先淘汰
    let mut entries: Vec<(std::time::SystemTime, u64, PathBuf, bool)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(m) = entry.metadata() else { continue };
            if m.is_file() {
                if p.extension().and_then(|e| e.to_str()) == Some("json") {
                    continue;
                }
                let mt = m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                entries.push((mt, m.len(), p, false));
            } else if m.is_dir() {
                let sz = dir_bytes(&p);
                if sz > 0 {
                    let mt = m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    entries.push((mt, sz, p, true));
                }
            }
        }
    }
    entries.sort_by_key(|f| f.0);
    for (_, len, p, is_dir) in entries {
        if used <= target {
            break;
        }
        if is_dir {
            if let Some(id) = p.file_name().and_then(|s| s.to_str()) {
                if remove_in(dir, id).is_ok() {
                    used = used.saturating_sub(len);
                    HLS_SESSIONS.lock().remove(id);
                }
            }
        } else if std::fs::remove_file(&p).is_ok() {
            used = used.saturating_sub(len);
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                let _ = std::fs::remove_file(dir.join(format!("{}.meta.json", stem)));
                let _ = std::fs::remove_file(dir.join(format!("{}.segs.json", stem)));
            }
        }
    }
}

fn evict_if_over_quota() {
    evict_in_dir(&cache_dir(), MEDIA_CACHE_MAX);
}

pub async fn start(args: &Value) -> Value {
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
    let is_hls = is_m3u8_url(&raw_url);
    let ext = if is_hls { "ts" } else { infer_ext(&raw_url) };
    let out_path = if is_hls { hls_dir_for(&key) } else { cache_dir().join(format!("{}.{}", key, ext)) };
    if !title.is_empty() {
        write_meta(&key, &title, &raw_url, ext);
    }

    {
        let mut jobs = JOBS.lock();
        if let Some(cur) = jobs.get_mut(&key) {
            if !title.is_empty() && cur.title.is_empty() {
                cur.title = title.clone();
            }
            if cur.status == "caching" || (cur.status == "ready" && (cur.file_path.exists() || hls_manifest_path(&key).exists())) {
                return status_json(cur);
            }
        }
    }

    // 兼容旧版整片缓存文件命中
    let legacy_file = cache_dir().join(format!("{}.{}", key, ext));
    if legacy_file.is_file() {
        if let Ok(meta) = std::fs::metadata(&legacy_file) {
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
                    file_path: legacy_file,
                    error: String::new(),
                    gen: 0,
                };
                let res = status_json(&entry);
                JOBS.lock().insert(key, entry);
                return res;
            }
        }
    }

    // 同片同集若已通过其它线路/动态地址完整缓存（或有未完成的共享 HLS 目录缓存），直接复用/断点续传
    if !title.is_empty() {
        if let Some((hit_id, hit_ext, hit_bytes)) = find_ready_by_title(&title) {
            let stream_url = if hls_manifest_path(&hit_id).exists() {
                proxy::hls_cache_playlist_url(&hit_id).unwrap_or_default()
            } else {
                String::new()
            };
            return json!({
                "ok": true,
                "id": hit_id,
                "status": "ready",
                "progress": 100,
                "done": 1,
                "total": 1,
                "bytes": hit_bytes,
                "speedBps": 0,
                "ext": hit_ext,
                "url": raw_url,
                "streamUrl": stream_url,
                "isM3u8": !stream_url.is_empty(),
                "cachedRanges": [[0.0, 100.0]],
                "error": "",
                "cacheDir": cache_dir().to_string_lossy()
            });
        }
        // 同一部影片同一集若切换了线路（新 URL），立刻取消旧线路正在进行的缓存任务，杜绝同时缓存两份
        let want_canon = canonical_media_key(&title);
        if !want_canon.is_empty() {
            let mut jobs = JOBS.lock();
            let dup_keys: Vec<String> = jobs
                .iter()
                .filter(|(k, e)| *k != &key && e.status == "caching" && canonical_media_key(&e.title) == want_canon)
                .map(|(k, _)| k.clone())
                .collect();
            for dk in dup_keys {
                jobs.remove(&dk);
            }
        }
    }

    evict_if_over_quota();

    let gen = GEN.fetch_add(1, Ordering::SeqCst);
    let disp_title = if title.is_empty() { "在线缓存影片".into() } else { title.clone() };
    write_meta(&key, &disp_title, &raw_url, ext);

    // HLS 共享分片缓存引擎：先解析或加载已有 manifest.json（支持断点续传），立刻返回本地代理 m3u8 地址
    if is_hls {
        let session_opt = if let Some((sess, done, bytes)) = load_or_init_hls_session(&key) {
            Some((sess, done, bytes))
        } else {
            // 拉取并解析 m3u8 播放列表（6 秒超时，失败则前端优雅回退普通在线播放）
            let fetch_res = tokio::time::timeout(
                std::time::Duration::from_secs(6),
                async {
                    let (raw, _) = fetch_bytes(&parsed, &referer).await?;
                    let mut text = String::from_utf8_lossy(&raw).into_owned();
                    let mut media_url = parsed.clone();
                    if text.contains("#EXT-X-STREAM-INF") {
                        if let Some(next_url) = parse_master_best(&text, &parsed) {
                            let (sub_raw, _) = fetch_bytes(&next_url, &referer).await?;
                            text = String::from_utf8_lossy(&sub_raw).into_owned();
                            media_url = next_url;
                        }
                    }
                    let segs = parse_segments_with_keys(&text, &media_url);
                    if segs.is_empty() {
                        return Err("未在播放列表中找到视频分片".to_string());
                    }
                    let mut max_dur = 1.0_f64;
                    for s in &segs {
                        if s.dur > max_dur { max_dur = s.dur; }
                    }
                    let manifest = HlsManifest {
                        referer: referer.clone(),
                        target_duration: max_dur.ceil().max(1.0) as u64,
                        segs,
                    };
                    let dir = hls_dir_for(&key);
                    let _ = std::fs::create_dir_all(&dir);
                    if let Ok(ms) = serde_json::to_string(&manifest) {
                        let _ = std::fs::write(hls_manifest_path(&key), ms);
                    }
                    let total = manifest.segs.len();
                    let sess = Arc::new(HlsSession {
                        key: key.clone(),
                        dir,
                        manifest,
                        focus_idx: AtomicUsize::new(0),
                        cached_mask: Mutex::new(vec![false; total]),
                        inflight: Mutex::new(HashMap::new()),
                        key_cache: Mutex::new(HashMap::new()),
                    });
                    HLS_SESSIONS.lock().insert(key.clone(), sess.clone());
                    Ok((sess, 0u64, 0u64))
                },
            )
            .await;
            match fetch_res {
                Ok(Ok(tuple)) => Some(tuple),
                Ok(Err(e)) => return json!({ "ok": false, "error": e }),
                Err(_) => return json!({ "ok": false, "error": "解析播放列表超时" }),
            }
        };

        if let Some((sess, done, bytes)) = session_opt {
            let total = sess.manifest.segs.len() as u64;
            let is_ready = total > 0 && done >= total;
            let entry = CacheEntry {
                url: raw_url.clone(),
                title: disp_title,
                status: if is_ready { "ready".into() } else { "caching".into() },
                done,
                total,
                bytes,
                speed_bps: 0,
                ext: "ts".into(),
                file_path: sess.dir.clone(),
                error: String::new(),
                gen,
            };
            let res = status_json(&entry);
            JOBS.lock().insert(key.clone(), entry);
            if !is_ready {
                let key_c = key.clone();
                tauri::async_runtime::spawn(async move {
                    run_hls_shared(key_c, gen, sess).await;
                });
            }
            return res;
        }
    }

    // 非 m3u8 直链（mp4/mkv 等）继续走直链缓存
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
        let res = run_direct(key_c.clone(), gen, parsed, referer, out_path).await;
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
    let key = key_of(&e.url);
    let progress = if e.status == "ready" {
        100
    } else if e.total > 0 {
        ((e.done.saturating_mul(100)) / e.total).min(99)
    } else {
        0
    };
    let is_hls_dir = hls_manifest_path(&key).exists();
    let stream_url = if is_hls_dir {
        proxy::hls_cache_playlist_url(&key).unwrap_or_default()
    } else {
        String::new()
    };
    let ranges = if is_hls_dir {
        cached_ranges_for(&key)
    } else if e.status == "ready" {
        vec![[0.0, 100.0]]
    } else if progress > 0 {
        vec![[0.0, progress as f64]]
    } else {
        vec![]
    };
    json!({
        "ok": true,
        "id": key,
        "status": e.status,
        "progress": progress,
        "done": e.done,
        "total": e.total,
        "bytes": e.bytes,
        "speedBps": e.speed_bps,
        "ext": e.ext,
        "url": e.url,
        "streamUrl": stream_url,
        "isM3u8": is_hls_dir,
        "sharedCache": is_hls_dir,
        "cachedRanges": ranges,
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
            if p.is_dir() {
                let stem = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
                if stem.is_empty() || seen_keys.contains(&stem) || !hls_manifest_path(&stem).exists() {
                    continue;
                }
                if let Some((sess, done, bytes)) = load_or_init_hls_session(&stem) {
                    let total = sess.manifest.segs.len() as u64;
                    let is_ready = total > 0 && done >= total;
                    let progress = if is_ready { 100 } else if total > 0 { ((done.saturating_mul(100)) / total).min(99) } else { 0 };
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
                        "status": if is_ready { "ready" } else { "caching" },
                        "progress": progress,
                        "done": done,
                        "total": total,
                        "bytes": bytes,
                        "ext": "ts",
                        "fileName": format!("{} ({}/{} 分片)", stem, done, total),
                        "error": "",
                        "cacheDir": dir.to_string_lossy()
                    }));
                }
                continue;
            }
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
    if safe_cache_id(&id).is_none() {
        log::warn!("[cache] 拒绝非法缓存 ID 删除请求（长度 {}）", id.len());
        return json!({ "ok": false, "error": "非法的缓存 ID" });
    }
    JOBS.lock().remove(&id);
    HLS_SESSIONS.lock().remove(&id);
    match remove_in(&cache_dir(), &id) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// 在 `base` 下删除某个缓存 ID 对应的分片目录与单文件。
/// 双重防线：① ID 字符白名单；② canonicalize 后目标必须是 `base` 的直接子级（挡符号链接/联接点逃逸）。
fn remove_in(base: &std::path::Path, id: &str) -> Result<(), String> {
    let id = safe_cache_id(id).ok_or_else(|| "非法的缓存 ID".to_string())?;
    let base_canon = std::fs::canonicalize(base).map_err(|e| format!("缓存目录不可用: {}", e))?;
    let target = base.join(id);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            // 符号链接/联接点只删链接本身，绝不跟随删除其指向的目录
            let _ = std::fs::remove_file(&target).or_else(|_| std::fs::remove_dir(&target));
        } else if meta.is_dir() {
            let canon = std::fs::canonicalize(&target).map_err(|e| format!("解析缓存路径失败: {}", e))?;
            if canon.parent() != Some(base_canon.as_path()) {
                return Err("缓存路径越界，已拒绝删除".into());
            }
            std::fs::remove_dir_all(&canon).map_err(|e| format!("删除缓存目录失败: {}", e))?;
        }
    }
    for ext in ["ts", "mp4", "mkv", "mov", "part", "meta.json", "segs.json"] {
        let _ = std::fs::remove_file(base.join(format!("{}.{}", id, ext)));
    }
    Ok(())
}

fn normalize_cache_title(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '·' | '-' | '_' | '|' | '/' | '\\' | '•' | ':' | '：'))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// 将「片名 · 集名」归并为稳定的同片同集标识：
/// - 单集电影不同线路的集名（如「正片」「HD中字」「蓝光」「1080P」「超清」）统一归为同一部电影，避免重复缓存两份
/// - 多集剧集保留明确集数（如「第161集」「E05」），不同集互不冲突
fn canonical_media_key(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (film_raw, ep_raw) = match trimmed.rsplit_once('·') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (trimmed, ""),
    };
    let film = normalize_cache_title(film_raw);
    if film.is_empty() {
        return normalize_cache_title(trimmed);
    }
    if ep_raw.is_empty() {
        return format!("movie:{}", film);
    }
    let ep_low = ep_raw.to_lowercase();
    let is_generic_movie_ep = [
        "正片", "完整版", "hd", "bd", "tc", "ts", "4k", "2160p", "1080p", "720p",
        "高清", "超清", "蓝光", "抢先版", "未删减", "中字", "国语", "粤语", "双语", "全集",
    ]
    .iter()
    .any(|w| ep_low.contains(w))
        && !ep_low.contains('集')
        && !ep_low.contains('话')
        && !ep_low.contains('期')
        && !ep_low.starts_with("ep")
        && !ep_low.starts_with('e');
    if is_generic_movie_ep {
        return format!("movie:{}", film);
    }
    let ep_num: String = ep_raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if !ep_num.is_empty() {
        let num_val = ep_num.parse::<u64>().unwrap_or(0);
        return format!("ep:{}#{}", film, num_val);
    }
    format!("raw:{}:{}", film, normalize_cache_title(ep_raw))
}

fn find_ready_file_for_id(id: &str) -> Option<(String, u64)> {
    safe_cache_id(id)?;
    if hls_manifest_path(id).exists() {
        if let Some((sess, done, bytes)) = load_or_init_hls_session(id) {
            let total = sess.manifest.segs.len() as u64;
            if total > 0 && done >= total && bytes > 0 {
                return Some(("ts".to_string(), bytes));
            }
        }
    }
    let dir = cache_dir();
    for ext in ["ts", "mp4", "mkv", "mov"] {
        let p = dir.join(format!("{}.{}", id, ext));
        if let Ok(meta) = std::fs::metadata(&p) {
            if meta.len() > 0 {
                return Some((ext.to_string(), meta.len()));
            }
        }
    }
    None
}

fn find_partial_hls_for_id(id: &str) -> Option<(u64, u64, u64)> {
    if !hls_manifest_path(id).exists() {
        return None;
    }
    let (sess, done, bytes) = load_or_init_hls_session(id)?;
    let total = sess.manifest.segs.len() as u64;
    if total > 0 && done > 0 {
        Some((done, total, bytes))
    } else {
        None
    }
}

fn find_partial_hls_by_title(title: &str) -> Option<(String, String, u64, u64, u64)> {
    let want = canonical_media_key(title);
    if want.is_empty() {
        return None;
    }
    let dir = cache_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else { return None; };
    for entry in rd.flatten() {
        let p = entry.path();
        let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let Some(stem) = fname.strip_suffix(".meta.json") else { continue; };
        let Ok(raw) = std::fs::read_to_string(&p) else { continue; };
        let Ok(mv) = serde_json::from_str::<Value>(&raw) else { continue; };
        let t = mv["title"].as_str().unwrap_or("");
        if canonical_media_key(t) == want {
            if let Some((done, total, bytes)) = find_partial_hls_for_id(stem) {
                let orig_url = mv["url"].as_str().unwrap_or("").to_string();
                return Some((stem.to_string(), orig_url, done, total, bytes));
            }
        }
    }
    None
}

fn find_ready_by_title(title: &str) -> Option<(String, String, u64)> {
    let want = canonical_media_key(title);
    if want.is_empty() {
        return None;
    }
    // 1. 先查内存 JOBS
    {
        let jobs = JOBS.lock();
        for (id, e) in jobs.iter() {
            if e.status == "ready" && canonical_media_key(&e.title) == want {
                if let Some((ext, bytes)) = find_ready_file_for_id(id) {
                    return Some((id.clone(), ext, bytes));
                }
            }
        }
    }
    // 2. 再扫磁盘 meta.json（重启后同样秒命中）
    let dir = cache_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else { return None; };
    for entry in rd.flatten() {
        let p = entry.path();
        let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let Some(stem) = fname.strip_suffix(".meta.json") else { continue; };
        let Ok(raw) = std::fs::read_to_string(&p) else { continue; };
        let Ok(mv) = serde_json::from_str::<Value>(&raw) else { continue; };
        let t = mv["title"].as_str().unwrap_or("");
        if canonical_media_key(t) == want {
            if let Some((ext, bytes)) = find_ready_file_for_id(stem) {
                return Some((stem.to_string(), ext, bytes));
            }
        }
    }
    None
}

/// 按播放地址或「片名 · 集数」快速查找已下载完成的本地缓存文件，命中直接返回本地代理播放地址
pub fn find_ready(args: &Value) -> Value {
    let raw_url = sv(&args["url"]).trim().to_string();
    let title = sv(&args["title"]).trim().to_string();
    let dir_str = cache_dir().to_string_lossy().to_string();

    if !raw_url.is_empty() {
        let key = key_of(&raw_url);
        if let Some((_, bytes)) = find_ready_file_for_id(&key) {
            let mut res = play_url(&json!({ "id": key }));
            if res["ok"].as_bool() == Some(true) {
                res["id"] = json!(key);
                res["bytes"] = json!(bytes);
                res["matchedBy"] = json!("url");
                res["cacheDir"] = json!(dir_str);
                return res;
            }
        }
    }

    if !title.is_empty() {
        if let Some((id, _, bytes)) = find_ready_by_title(&title) {
            let mut res = play_url(&json!({ "id": id }));
            if res["ok"].as_bool() == Some(true) {
                res["id"] = json!(id);
                res["bytes"] = json!(bytes);
                res["status"] = json!("ready");
                res["progress"] = json!(100);
                res["cachedRanges"] = json!([[0.0, 100.0]]);
                res["matchedBy"] = json!("title");
                res["cacheDir"] = json!(dir_str);
                return res;
            }
        }
        // 未完整缓存完的共享分片 HLS 同样直接复用并断点续传！
        if let Some((id, orig_url, done, total, bytes)) = find_partial_hls_by_title(&title) {
            if let Some(stream_url) = proxy::hls_cache_playlist_url(&id) {
                let progress = ((done.saturating_mul(100)) / total.max(1)).min(99);
                return json!({
                    "ok": true,
                    "id": id,
                    "url": orig_url,
                    "streamUrl": stream_url,
                    "ext": "ts",
                    "isM3u8": true,
                    "sharedCache": true,
                    "status": "caching",
                    "progress": progress,
                    "done": done,
                    "total": total,
                    "bytes": bytes,
                    "cachedRanges": cached_ranges_for(&id),
                    "matchedBy": "partial_title",
                    "cacheDir": dir_str
                });
            }
        }
    }

    json!({ "ok": false })
}

pub fn play_url(args: &Value) -> Value {
    let id = sv(&args["id"]).trim().to_string();
    if id.is_empty() {
        return json!({ "ok": false, "error": "缺少缓存 ID" });
    }
    if safe_cache_id(&id).is_none() {
        return json!({ "ok": false, "error": "非法的缓存 ID" });
    }
    if hls_manifest_path(&id).exists() {
        if let Some(stream_url) = proxy::hls_cache_playlist_url(&id) {
            return json!({ "ok": true, "streamUrl": stream_url, "ext": "ts", "isM3u8": true, "sharedCache": true, "fileName": format!("{}.ts", id) });
        }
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
    HLS_SESSIONS.lock().clear();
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

fn export_cache_to_path(key: &str, src: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    if hls_manifest_path(key).exists() {
        let (sess, _, _) = load_or_init_hls_session(key).ok_or_else(|| "无法读取缓存清单".to_string())?;
        let mut out = std::fs::File::create(dest).map_err(|e| format!("创建目标文件失败: {}", e))?;
        for idx in 0..sess.manifest.segs.len() {
            let sp = hls_seg_path(&sess.dir, idx);
            if let Ok(bytes) = std::fs::read(&sp) {
                out.write_all(&bytes).map_err(|e| format!("写入失败: {}", e))?;
            }
        }
        out.flush().map_err(|e| format!("刷新失败: {}", e))?;
        return Ok(());
    }
    std::fs::copy(src, dest).map(|_| ()).map_err(|e| format!("保存失败: {}", e))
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
    if entry.status != "ready" || (!entry.file_path.exists() && !hls_manifest_path(&key).exists()) {
        return json!({ "ok": false, "error": "影片尚未缓存完成，请等待缓存到 100%" });
    }

    let filename = safe_filename(&title, &entry.ext);

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_dialog::DialogExt;
        let app_c = app.clone();
        let src = entry.file_path.clone();
        let key_c = key.clone();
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
            match export_cache_to_path(&key_c, &src, &dest_path) {
                Ok(()) => json!({ "ok": true, "path": dest_path.to_string_lossy() }),
                Err(e) => json!({ "ok": false, "error": e }),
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
            if export_cache_to_path(&key, &entry.file_path, &dest).is_ok() {
                return json!({ "ok": true, "path": dest.to_string_lossy() });
            }
        }
        json!({ "ok": false, "error": "保存到本地目录失败" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("siyecao-cache-test-{}-{}-{}", tag, std::process::id(), uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(d.join("media_cache")).unwrap();
        d
    }

    #[test]
    fn cache_id_whitelist_rejects_traversal_and_absolute_paths() {
        for bad in [
            "", "..", ".", "../..", "..\\..", "a/b", "a\\b", "/etc", "\\\\server\\share",
            "C:", "C:x", "C:\\Windows", "D:/data", "a.b", "a:stream", "中文", "😀", "a b",
            &"a".repeat(129),
        ] {
            assert!(safe_cache_id(bad).is_none(), "应拒绝: {:?}", bad);
        }
        for good in ["00000000000000000000000000000000ba7816bf8f01cfea414140de5dae2223", "abc-DEF_123"] {
            assert_eq!(safe_cache_id(good), Some(good));
        }
        assert!(safe_cache_file_name("abc.ts"));
        assert!(safe_cache_file_name("abc.m3u8"));
        assert!(!safe_cache_file_name("C:abc.ts"));
        assert!(!safe_cache_file_name("..ts"));
        assert!(!safe_cache_file_name("abc.exe"));
        assert!(!safe_cache_file_name("abc"));
    }

    /// 回归：修复前 `remove({"id":"../victim"})` 会 remove_dir_all 掉缓存目录之外的兄弟目录。
    #[test]
    fn remove_in_never_escapes_base_dir() {
        let root = temp_base("escape");
        let base = root.join("media_cache");
        let victim = root.join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("keep.txt"), b"keep").unwrap();
        let abs = victim.to_string_lossy().to_string();
        for bad in ["../victim", "..\\victim", abs.as_str(), "..", "."] {
            assert!(remove_in(&base, bad).is_err(), "应拒绝: {}", bad);
        }
        assert!(victim.join("keep.txt").exists(), "缓存目录外的文件绝不能被删除");
        assert!(base.exists(), "缓存根目录本身不能被删除");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_in_deletes_only_matching_entries() {
        let root = temp_base("ok");
        let base = root.join("media_cache");
        let id = "abc123";
        std::fs::create_dir_all(base.join(id)).unwrap();
        std::fs::write(base.join(id).join("seg_000000.ts"), b"x").unwrap();
        std::fs::write(base.join(format!("{}.meta.json", id)), b"{}").unwrap();
        std::fs::write(base.join(format!("{}.mp4", id)), b"x").unwrap();
        std::fs::write(base.join("other.mp4"), b"x").unwrap();
        assert!(remove_in(&base, id).is_ok());
        assert!(!base.join(id).exists());
        assert!(!base.join(format!("{}.meta.json", id)).exists());
        assert!(!base.join(format!("{}.mp4", id)).exists());
        assert!(base.join("other.mp4").exists(), "其他缓存不受影响");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ipc_remove_and_play_reject_malicious_ids() {
        for bad in ["../..", "C:\\Windows", "/"] {
            assert_eq!(remove(&json!({ "id": bad }))["ok"], json!(false));
            assert_eq!(play_url(&json!({ "id": bad }))["ok"], json!(false));
        }
    }

    #[test]
    fn parse_segments_with_aes128_keys_and_media_sequence() {
        let m3u8 = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:10\n#EXT-X-KEY:METHOD=AES-128,URI=\"enc.key\",IV=0x0000000000000000000000000000000a\n#EXTINF:4.0,\nseg0.ts\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:5.0,\nseg1.ts\n";
        let base = Url::parse("https://cdn.example.com/hls/index.m3u8").unwrap();
        let segs = parse_segments_with_keys(m3u8, &base);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].seq, 10);
        assert_eq!(segs[0].key_uri.as_deref(), Some("https://cdn.example.com/hls/enc.key"));
        assert_eq!(parse_iv_bytes(segs[0].iv_hex.as_deref(), segs[0].seq), 10u128.to_be_bytes());
        assert_eq!(segs[1].seq, 11);
        assert!(segs[1].key_uri.is_none());
    }

    #[test]
    fn aes128_cbc_decrypt_roundtrip() {
        use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
        let key = *b"0123456789abcdef";
        let iv = *b"fedcba9876543210";
        let plain = b"\x47\x40\x11\x10hello encrypted ts payload!";
        let mut buf = [0u8; 64];
        buf[..plain.len()].copy_from_slice(plain);
        let ct = Aes128CbcEnc::new(&key.into(), &iv.into())
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len())
            .unwrap()
            .to_vec();
        let dec = decrypt_aes128_cbc(&ct, &key, &iv).expect("decrypt ok");
        assert_eq!(dec, plain);
    }

    #[test]
    fn evict_in_dir_covers_hls_subdirectories() {
        let root = std::env::temp_dir().join(format!("siyecao-evict-hls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d1 = root.join("hls_old");
        let d2 = root.join("hls_new");
        std::fs::create_dir_all(&d1).unwrap();
        std::fs::write(d1.join("seg_000000.ts"), vec![1u8; 4096]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(&d2).unwrap();
        std::fs::write(d2.join("seg_000000.ts"), vec![2u8; 4096]).unwrap();

        evict_in_dir(&root, 6000);
        assert!(!d1.exists(), "超配额时应淘汰较旧的 HLS 子目录");
        assert!(d2.exists(), "未超目标阈值后应保留较新的 HLS 子目录");
        let _ = std::fs::remove_dir_all(&root);
    }
}
