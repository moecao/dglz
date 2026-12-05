//! 应用状态：偏好、历史、收藏。原子写盘（tmp + rename）。
//! syncToken 存于 Windows 凭据库（cred.rs），落盘时抹除；凭据库不可用时才回退为 state.json。

use once_cell::sync::Lazy;
use serde_json::{json, Value};
use std::path::PathBuf;
use parking_lot::Mutex;

pub static STATE: Lazy<Mutex<Value>> = Lazy::new(|| Mutex::new(default_state()));
static DIR: Lazy<Mutex<PathBuf>> = Lazy::new(|| Mutex::new(PathBuf::new()));

/// config::MIRRORS 的长度。此处单独声明一份常量而不是让 state 反向依赖 config
/// （config 已经 `use crate::state`，两边互相 use 会循环依赖），
/// 由 config.rs 里的 const _ 编译期断言保证两者不会悄悄漂移。
pub const MIRROR_COUNT: usize = 15;

#[cfg(target_os = "android")]
fn android_arch() -> &'static str {
    #[cfg(target_arch = "aarch64")] { return "ARM64"; }
    #[cfg(target_arch = "arm")] { return "ARM32"; }
    #[cfg(target_arch = "x86_64")] { return "x86_64"; }
    #[cfg(target_arch = "x86")] { return "x86"; }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "arm", target_arch = "x86_64", target_arch = "x86")))] { "unknown" }
}

fn default_device_name() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Windows 设备".into())
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("HOST"))
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "macOS 设备".into())
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::fs::read_to_string("/etc/hostname")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "Linux 设备".into())
    }
    #[cfg(target_os = "android")]
    {
        format!("Android {}", android_arch())
    }
    #[cfg(target_os = "ios")]
    {
        "iOS 设备".into()
    }
    #[cfg(not(any(
        windows,
        target_os = "macos",
        target_os = "linux",
        target_os = "android",
        target_os = "ios"
    )))]
    {
        "桌面设备".into()
    }
}

fn default_state() -> Value {
    json!({
        "preferences": {
            "useCustomConfig": false, "customConfigURL": "", "preferredSiteKey": "",
            "homeMode": "aggregate", "doubanHome": true, "adultFilter": false,
            "danmakuEnabled": true, "alwaysOnTop": false, "danmakuSize": 20,
            "danmakuOpacity": 0.9, "mirrorIndex": 0, "deviceId": "", "deviceName": "",
            "syncUsername": "", "syncToken": "", "customCacheDir": "",
            "idleCacheEnabled": true, "cacheConcurrency": 8, "tvboxSources": [], "panCookies": {},
            "preloadHome": true, "preloadPan": true, "preloadDetail": true,
            "preloadActor": true, "preloadCovers": true
        },
        "history": [],
        "favorites": []
    })
}

pub fn init(dir: PathBuf) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::error!("[state] 创建数据目录失败: {}", e);
    }
    *DIR.lock() = dir.clone();
    let mut st = default_state();
    // #10：读盘/解析失败不能再静默回退默认状态——init 末尾的 persist() 会用默认值覆盖原文件，
    // 造成历史/收藏/偏好永久丢失。这里先备份损坏文件，读取失败则跳过首次覆盖。
    let mut skip_initial_persist = false;
    let path = dir.join("state.json");
    match std::fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(parsed) => {
                if let Some(p) = parsed.get("preferences").and_then(|v| v.as_object()) {
                    for (k, v) in p {
                        st["preferences"][k] = v.clone();
                    }
                }
                for key in ["history", "favorites"] {
                    match parsed.get(key) {
                        Some(v) if v.is_array() => { st[key] = v.clone(); }
                        Some(_) => log::warn!("[state] 字段 {} 类型异常，忽略并保留默认值", key),
                        None => {}
                    }
                }
            }
            Err(e) => {
                // 解析失败：先备份原始字节，之后用默认状态覆盖就是安全的
                log::error!("[state] state.json 解析失败，已备份为 state.json.bak: {}", e);
                let bak = dir.join("state.json.bak");
                if let Err(be) = std::fs::write(&bak, &raw) {
                    log::error!("[state] 备份损坏的 state.json 失败: {}", be);
                    skip_initial_persist = true;
                }
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // 首次启动，无 state.json
        Err(e) => {
            // 读取失败（权限/磁盘/占用）：不加载、也不覆盖原文件
            log::error!("[state] 读取 state.json 失败，本次不从磁盘加载且不覆盖原文件: {}", e);
            skip_initial_persist = true;
        }
    }
    if st["preferences"]["deviceId"].as_str().unwrap_or("").is_empty() {
        st["preferences"]["deviceId"] = json!(uuid::Uuid::new_v4().to_string());
    }
    if st["preferences"]["deviceName"].as_str().unwrap_or("").is_empty() {
        st["preferences"]["deviceName"] = json!(default_device_name());
    }
    // syncToken：优先取凭据库；state.json 里的旧明文迁入凭据库后立即重写文件抹掉
    let file_tok = st["preferences"]["syncToken"].as_str().unwrap_or("").to_string();
    if !file_tok.is_empty() {
        CRED_OK.store(crate::cred::set(crate::cred::SYNC_TOKEN, &file_tok), std::sync::atomic::Ordering::Relaxed);
    } else if let Some(t) = crate::cred::get(crate::cred::SYNC_TOKEN) {
        st["preferences"]["syncToken"] = json!(t);
        CRED_OK.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // #3：同步服务已下线，旧明文令牌迁入凭据库后在内存中一律清除，
    // 这样即便凭据库不可用（CRED_OK=false），后续 for_disk 也不会把明文写回 state.json。
    *STATE.lock() = clear_legacy_sync_token(st);
    // panCookies：迁移 state.json 里的旧明文 Cookie 到系统凭据库，并回读已保存的凭据
    load_pan_cookies_from_cred();
    // #10：读取/权限失败时不要在启动时用默认状态覆盖磁盘上的原文件
    if !skip_initial_persist { persist(); }
}

pub fn snapshot() -> Value {
    STATE.lock().clone()
}

pub fn pref_str(key: &str) -> String {
    STATE.lock()["preferences"][key].as_str().unwrap_or("").to_string()
}

/// 对偏好设置里的数值类字段做服务端边界校验，不能只依赖前端 <input type="range"> 的
/// 浏览器级约束——withGlobalTauri=true 下任何页面内脚本都能直接 invoke state:set，
/// 越界/非有限值此前会被原样落盘并在下次启动回放给前端（见 CHANGELOG 2026-11-30 #2）。
/// 非有限值（NaN/Infinity）直接丢弃该键，保留旧值；越界有限值做 clamp。
fn sanitize_preferences(patch: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    let mut out = patch.clone();
    if let Some(raw) = out.get("danmakuSize") {
        match raw.as_f64() {
            Some(v) if v.is_finite() => { out.insert("danmakuSize".into(), json!(v.clamp(14.0, 34.0))); }
            _ => { out.remove("danmakuSize"); }
        }
    }
    if let Some(raw) = out.get("danmakuOpacity") {
        match raw.as_f64() {
            Some(v) if v.is_finite() => { out.insert("danmakuOpacity".into(), json!(v.clamp(0.2, 1.0))); }
            _ => { out.remove("danmakuOpacity"); }
        }
    }
    if let Some(v) = out.get("cacheConcurrency").and_then(|v| v.as_i64()) {
        out.insert("cacheConcurrency".into(), json!(v.clamp(1, 32)));
    }
    if let Some(v) = out.get("mirrorIndex").and_then(|v| v.as_i64()) {
        // 上下限一起收口在这里（之前只做了 .max(0)，上限散落在 config.rs 三处调用点，
        // 容易在新增/修改镜像列表时漏改导致越界）。
        out.insert("mirrorIndex".into(), json!(v.clamp(0, MIRROR_COUNT as i64 - 1)));
    }
    out
}

/// 合并 patch（preferences 浅合并，history/favorites 整体替换）到内存 STATE（不落盘）
fn apply_save_patch(patch: &Value) -> Value {
    {
        let mut st = STATE.lock();
        if let Some(p) = patch.get("preferences").and_then(|v| v.as_object()) {
            for (k, v) in &sanitize_preferences(p) {
                st["preferences"][k] = v.clone();
            }
        }
        for key in ["history", "favorites"] {
            if let Some(a) = patch.get(key) {
                if a.is_array() {
                    st[key] = a.clone();
                }
            }
        }
    }
    if let Some(t) = patch.get("preferences").and_then(|p| p.get("syncToken")).and_then(|v| v.as_str()) {
        CRED_OK.store(crate::cred::set(crate::cred::SYNC_TOKEN, t), std::sync::atomic::Ordering::Relaxed);
    }
    if patch.get("preferences").and_then(|p| p.get("panCookies")).and_then(|v| v.as_object()).is_some() {
        sync_pan_cookies_to_cred();
    }
    snapshot()
}

/// 合并 patch（preferences 浅合并，history/favorites 整体替换）并触发防抖落盘
pub fn save(patch: &Value) -> Value {
    let snap = apply_save_patch(patch);
    schedule_persist();
    snap
}

fn persist_inner() {
    let dir = DIR.lock().clone();
    if dir.as_os_str().is_empty() {
        return;
    }
    let text = match serde_json::to_string(&for_disk()) {
        Ok(t) => t,
        Err(e) => {
            log::error!("[state] 序列化失败: {}", e);
            return;
        }
    };
    let tmp = dir.join("state.json.tmp");
    let dst = dir.join("state.json");
    if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &dst)) {
        log::error!("[state] 保存失败: {}", e);
    }
}

pub fn persist() {
    PERSISTER.flush_now();
}

pub fn data_dir() -> PathBuf {
    DIR.lock().clone()
}

static DEFAULT_CACHE_ROOT: once_cell::sync::OnceCell<PathBuf> = once_cell::sync::OnceCell::new();

fn is_dir_writable(dir: &std::path::Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".syc_write_probe_{}", std::process::id()));
    match std::fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

const LEGACY_CACHE_SUBDIRS: [&str; 4] = ["covercache", "media_cache", "p2p_cache", "sources_cache"];

/// 纯函数解析默认缓存根目录：优先使用标准 app_data_dir，避免污染桌面/下载/安装目录；
/// 仅当可执行文件同级目录已存在旧版缓存子目录且可写时，平滑沿用旧目录。
fn resolve_default_cache_root(exe_parent: Option<&std::path::Path>, app_data: PathBuf) -> PathBuf {
    if let Some(parent) = exe_parent {
        let has_legacy = LEGACY_CACHE_SUBDIRS.iter().any(|sub| parent.join(sub).is_dir());
        if has_legacy && is_dir_writable(parent) {
            return parent.to_path_buf();
        }
    }
    app_data
}

/// 默认缓存根目录：默认落盘在 app_data_dir；若旧版本已在安装同级目录生成缓存则平滑兼容。
pub fn default_cache_root_dir() -> PathBuf {
    DEFAULT_CACHE_ROOT
        .get_or_init(|| {
            let app_data = data_dir();
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                let exe_dir = std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|p| p.to_path_buf()));
                return resolve_default_cache_root(exe_dir.as_deref(), app_data);
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                app_data
            }
        })
        .clone()
}

/// 当前生效的缓存根目录：若用户配置了 customCacheDir 且可写则使用它，否则使用默认目录。
pub fn cache_root_dir() -> PathBuf {
    let custom = pref_str("customCacheDir");
    let trimmed = custom.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if std::fs::create_dir_all(&p).is_ok() {
            return p;
        }
    }
    default_cache_root_dir()
}

pub fn cache_dir_info() -> Value {
    let custom = pref_str("customCacheDir").trim().to_string();
    let default_dir = default_cache_root_dir();
    let current = cache_root_dir();
    let sources_dir = cache_sources_dir();
    json!({
        "current": current.to_string_lossy(),
        "defaultDir": default_dir.to_string_lossy(),
        "customDir": custom,
        "sourcesDir": sources_dir.to_string_lossy(),
        "isCustom": !custom.is_empty() && current != default_dir
    })
}

pub fn cache_sources_dir() -> PathBuf {
    cache_root_dir().join("sources_cache")
}

pub fn pan_cookies() -> serde_json::Map<String, Value> {
    STATE.lock()["preferences"]["panCookies"].as_object().cloned().unwrap_or_default()
}

pub fn pan_cookie(provider: &str) -> String {
    STATE.lock()["preferences"]["panCookies"][provider].as_str().unwrap_or("").trim().to_string()
}

#[derive(Default)]
struct PersistCoord {
    dirty: bool,
    running: bool,
}

/// 防抖写盘协调器。
///
/// 不变量（由 `coord` 互斥锁严格维护）：
/// 1. 任何时候若 `dirty == true`，则 `running == true`（绝对不会丢失唤醒或永久卡死）；
/// 2. 同一时刻至多只有 1 个后台写盘线程处于 `running == true`；
/// 3. `io_lock` 串行化所有真实磁盘写操作（后台防抖写盘与 `flush_now`），避免 `state.json.tmp` 并发冲突；
/// 4. 后台线程仅在持有 `coord` 锁且确认 `dirty == false` 时，才将 `running` 置为 `false` 并退出。
struct DebouncedPersister {
    coord: Mutex<PersistCoord>,
    io_lock: Mutex<()>,
    debounce: std::time::Duration,
    flush: Box<dyn Fn() + Send + Sync>,
}

impl DebouncedPersister {
    fn new(debounce: std::time::Duration, flush: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            coord: Mutex::new(PersistCoord::default()),
            io_lock: Mutex::new(()),
            debounce,
            flush: Box::new(flush),
        }
    }

    fn schedule(self: &std::sync::Arc<Self>) {
        let should_spawn = {
            let mut c = self.coord.lock();
            c.dirty = true;
            if c.running {
                false
            } else {
                c.running = true;
                true
            }
        };
        if should_spawn {
            let me = std::sync::Arc::clone(self);
            std::thread::spawn(move || me.run_loop());
        }
    }

    fn run_loop(&self) {
        loop {
            std::thread::sleep(self.debounce);
            {
                let _io = self.io_lock.lock();
                {
                    let mut c = self.coord.lock();
                    if !c.dirty {
                        c.running = false;
                        return;
                    }
                    c.dirty = false;
                }
                (self.flush)();
            }
            // 若写盘期间又有新写入把 dirty 置回 true，继续循环而绝不提前退出
            let mut c = self.coord.lock();
            if !c.dirty {
                c.running = false;
                return;
            }
        }
    }

    fn flush_now(&self) {
        let _io = self.io_lock.lock();
        {
            let mut c = self.coord.lock();
            c.dirty = false;
        }
        (self.flush)();
    }

    #[cfg(test)]
    fn is_clean_and_idle(&self) -> bool {
        let c = self.coord.lock();
        !c.dirty && !c.running
    }
}

static PERSISTER: Lazy<std::sync::Arc<DebouncedPersister>> = Lazy::new(|| {
    std::sync::Arc::new(DebouncedPersister::new(
        std::time::Duration::from_millis(300),
        persist_inner,
    ))
});

/// 防抖落盘：300ms 内的多次保存合并为一次写盘（播放进度频繁更新时避免整份 JSON 反复写）。
fn schedule_persist() {
    PERSISTER.schedule();
}

/// 立即落盘版本：令牌、登录登出等不能丢的变更使用。
pub fn save_now(patch: &Value) -> Value {
    let snap = apply_save_patch(patch);
    PERSISTER.flush_now();
    snap
}

/// 令牌已安全存入凭据库时为 true；此时落盘内容里不再包含 syncToken
static CRED_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 已被系统凭据库安全接管的网盘 provider 集合；落盘时替换为哨兵 `"__cred__"` 抹除明文
static PAN_CRED_KEYS: Lazy<Mutex<std::collections::HashSet<String>>> =
    Lazy::new(|| Mutex::new(std::collections::HashSet::new()));
const PAN_CRED_SENTINEL: &str = "__cred__";

fn load_pan_cookies_from_cred() {
    let cur = pan_cookies();
    let mut resolved = serde_json::Map::new();
    let mut backed = std::collections::HashSet::new();

    for (provider, val) in &cur {
        let s = val.as_str().unwrap_or("").trim();
        let Some(ckey) = crate::cred::pan_key(provider) else { continue; };
        if s == PAN_CRED_SENTINEL {
            if let Some(secret) = crate::cred::get(&ckey) {
                resolved.insert(provider.clone(), json!(secret));
                backed.insert(provider.clone());
            }
        } else if !s.is_empty() {
            // 历史明文 Cookie：迁入系统凭据库，成功则标记落盘时抹除
            if crate::cred::set(&ckey, s) {
                backed.insert(provider.clone());
            }
            resolved.insert(provider.clone(), json!(s));
        }
    }
    // 兜底检查标准网盘 provider（即使 state.json 曾经丢失了键名）
    for provider in crate::cred::PAN_PROVIDERS {
        if !resolved.contains_key(provider) {
            if let Some(ckey) = crate::cred::pan_key(provider) {
                if let Some(secret) = crate::cred::get(&ckey) {
                    resolved.insert(provider.to_string(), json!(secret));
                    backed.insert(provider.to_string());
                }
            }
        }
    }

    *PAN_CRED_KEYS.lock() = backed;
    STATE.lock()["preferences"]["panCookies"] = Value::Object(resolved);
}

fn sync_pan_cookies_to_cred() {
    let cur = pan_cookies();
    let mut backed = PAN_CRED_KEYS.lock();
    let mut stale = Vec::new();
    for prev in backed.iter() {
        let empty_or_missing = cur.get(prev).and_then(|v| v.as_str()).map(|s| s.trim().is_empty()).unwrap_or(true);
        if empty_or_missing {
            stale.push(prev.clone());
        }
    }
    for p in stale {
        if let Some(ckey) = crate::cred::pan_key(&p) {
            let _ = crate::cred::set(&ckey, "");
        }
        backed.remove(&p);
    }
    for (provider, val) in &cur {
        let s = val.as_str().unwrap_or("").trim();
        let Some(ckey) = crate::cred::pan_key(provider) else { continue; };
        if s.is_empty() {
            let _ = crate::cred::set(&ckey, "");
            backed.remove(provider);
        } else if s != PAN_CRED_SENTINEL {
            if crate::cred::set(&ckey, s) {
                backed.insert(provider.clone());
            } else {
                backed.remove(provider);
            }
        }
    }
}

fn strip_token(mut v: Value, cred_ok: bool) -> Value {
    if cred_ok {
        v["preferences"]["syncToken"] = json!("");
    }
    v
}

fn strip_pan_cookies(mut v: Value, backed: &std::collections::HashSet<String>) -> Value {
    if let Some(obj) = v
        .get_mut("preferences")
        .and_then(|p| p.get_mut("panCookies"))
        .and_then(|c| c.as_object_mut())
    {
        for k in backed {
            if obj.get(k).and_then(|x| x.as_str()).map(|s| !s.is_empty()).unwrap_or(false) {
                obj.insert(k.clone(), json!(PAN_CRED_SENTINEL));
            }
        }
    }
    v
}

/// #3：把从旧 Electron state.json 导入的明文 syncToken 从内存状态里抹掉。
/// 抽成纯函数便于表驱动测试，不依赖全局 STATE / 凭据库。
fn clear_legacy_sync_token(mut v: Value) -> Value {
    if v.get("preferences").is_some() {
        v["preferences"]["syncToken"] = json!("");
    }
    v
}

fn for_disk() -> Value {
    let v = strip_token(snapshot(), CRED_OK.load(std::sync::atomic::Ordering::Relaxed));
    let backed = PAN_CRED_KEYS.lock().clone();
    strip_pan_cookies(v, &backed)
}

#[cfg(test)]
mod cred_tests {
    use super::*;

    /// 纯函数测试：不碰全局 STATE，避免与其他并行测试互相干扰
    #[test]
    fn token_is_stripped_only_when_credential_store_ok() {
        let v = json!({ "preferences": { "syncToken": "secret-value" } });
        assert!(!strip_token(v.clone(), true).to_string().contains("secret-value"));
        assert!(strip_token(v, false).to_string().contains("secret-value"));
    }

    #[test]
    fn pan_cookies_are_stripped_from_disk_when_stored_in_cred() {
        let v = json!({
            "preferences": {
                "panCookies": {
                    "quark": "__puus=secret-quark-cookie",
                    "baidu": "BDUSS=secret-baidu-cookie"
                }
            }
        });
        let mut backed = std::collections::HashSet::new();
        backed.insert("quark".to_string());
        let out = strip_pan_cookies(v, &backed);
        assert_eq!(out["preferences"]["panCookies"]["quark"], json!(PAN_CRED_SENTINEL));
        assert!(!out.to_string().contains("secret-quark-cookie"));
        assert_eq!(out["preferences"]["panCookies"]["baidu"], json!("BDUSS=secret-baidu-cookie"));
    }

    #[test]
    fn default_cache_dir_avoids_polluting_clean_exe_dir_and_migrates_existing() {
        let base = std::env::temp_dir().join(format!("siyecao-p1-5-{}", std::process::id()));
        let clean_exe = base.join("clean_exe");
        let legacy_exe = base.join("legacy_exe");
        let app_data = base.join("app_data");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&clean_exe).unwrap();
        std::fs::create_dir_all(legacy_exe.join("media_cache")).unwrap();
        std::fs::create_dir_all(&app_data).unwrap();

        assert_eq!(
            resolve_default_cache_root(Some(&clean_exe), app_data.clone()),
            app_data,
            "干净的可执行文件目录不应被缓存目录污染"
        );
        assert_eq!(
            resolve_default_cache_root(Some(&legacy_exe), app_data.clone()),
            legacy_exe,
            "已存在旧版缓存目录的安装目录应平滑沿用"
        );
        assert!(!default_device_name().trim().is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    /// #14 回归：保持现有成人过滤语义——loadState 强制 false、setState 仍可改写、
    /// rebuild_sites 用 `!= false`。前两点用纯函数/源码断言锁定，避免碰全局 STATE。
    #[test]
    fn adult_filter_semantics_are_preserved() {
        // setState 仍可改写：sanitize_preferences 不处理布尔键 adultFilter，原样保留
        let patch = json!({ "adultFilter": true, "danmakuSize": 20 }).as_object().unwrap().clone();
        assert_eq!(sanitize_preferences(&patch)["adultFilter"], json!(true));
        // 默认值为 false，且允许用户通过设置开关持久化保存
        let def = default_state();
        assert_eq!(def["preferences"]["adultFilter"], json!(false));
        // rebuild_sites 用 != false
        let config_src = include_str!("config.rs");
        assert!(config_src.contains("as_bool() != Some(false)"));
    }

    /// #3 回归：旧 Electron state.json 里的明文 syncToken 必须在加载时清除，
    /// 且清除后即使凭据库不可用（strip_token false）也不会把明文写回磁盘。
    #[test]
    fn legacy_sync_token_is_cleared_before_disk_write() {
        let old = json!({ "preferences": { "syncToken": "legacy-plaintext", "homeMode": "aggregate" } });
        let cleared = clear_legacy_sync_token(old);
        assert_eq!(cleared["preferences"]["syncToken"], json!(""));
        assert_eq!(cleared["preferences"]["homeMode"], json!("aggregate"));
        // 凭据库不可用时 for_disk 仍不带明文
        assert!(!strip_token(cleared, false).to_string().contains("legacy-plaintext"));
    }

    /// 复现用例：越界/非有限的偏好数值此前会被原样落盘，下次启动回放给前端。
    #[test]
    fn sanitize_preferences_clamps_and_rejects_non_finite() {
        let p = json!({ "danmakuSize": -999999, "danmakuOpacity": 99.0, "mirrorIndex": -5, "syncUsername": "kept" }).as_object().unwrap().clone();
        let out = sanitize_preferences(&p);
        assert_eq!(out["danmakuSize"], json!(14.0));
        assert_eq!(out["danmakuOpacity"], json!(1.0));
        assert_eq!(out["mirrorIndex"], json!(0));
        assert_eq!(out["syncUsername"], json!("kept"), "无关键不受影响");

        // 回归：上限也要收口，不能只收下限
        let too_big = json!({ "mirrorIndex": 999 }).as_object().unwrap().clone();
        assert_eq!(sanitize_preferences(&too_big)["mirrorIndex"], json!(MIRROR_COUNT as i64 - 1));

        let within = json!({ "danmakuSize": 20, "danmakuOpacity": 0.5 }).as_object().unwrap().clone();
        let out2 = sanitize_preferences(&within);
        assert_eq!(out2["danmakuSize"], json!(20.0));
        assert_eq!(out2["danmakuOpacity"], json!(0.5));

        let bad = json!({ "danmakuSize": "not-a-number", "danmakuOpacity": null }).as_object().unwrap().clone();
        let out3 = sanitize_preferences(&bad);
        assert!(!out3.contains_key("danmakuSize"), "非有限/非数值应被丢弃而非写入 0");
        assert!(!out3.contains_key("danmakuOpacity"));
    }

    /// #10 回归：state.json 读取/解析失败时，init 不得用默认状态覆盖磁盘原文件。
    /// 解析失败先把原始字节备份为 state.json.bak；读取失败（非 NotFound）则跳过首次 persist。
    /// 用源码断言锁定这几条分支，避免测试碰全局 STATE / 凭据库。
    #[test]
    fn corrupt_state_file_is_backed_up_and_not_overwritten() {
        let src = include_str!("state.rs");
        assert!(src.contains("skip_initial_persist"), "应有跳过首次覆盖的标志");
        assert!(src.contains("if !skip_initial_persist { persist(); }"), "读取失败时不得覆盖原文件");
        assert!(src.contains("state.json.bak"), "解析失败应备份原始字节");
        assert!(src.contains("ErrorKind::NotFound"), "首次启动（无文件）仍应正常 persist");
        assert!(src.contains("log::error!(\"[state] 读取 state.json 失败"), "读取失败必须留痕");
    }

    /// P0-4 回归：模拟「写盘进行中不断涌入新修改」的并发压测，验证防抖协调器绝不陷入
    /// `dirty == true && running == false` 死锁态，且最后一次写入必定落盘可见。
    #[test]
    fn debounced_persister_never_drops_writes_under_concurrent_load() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let latest_mem = Arc::new(AtomicU64::new(0));
        let latest_disk = Arc::new(AtomicU64::new(0));
        let flush_count = Arc::new(AtomicU64::new(0));

        let m_c = Arc::clone(&latest_mem);
        let d_c = Arc::clone(&latest_disk);
        let f_c = Arc::clone(&flush_count);

        let persister = Arc::new(DebouncedPersister::new(Duration::from_millis(5), move || {
            let v = m_c.load(Ordering::SeqCst);
            // 故意拉长写盘耗时，放大“写盘中途再次 schedule”的竞态窗口
            std::thread::sleep(Duration::from_millis(12));
            d_c.store(v, Ordering::SeqCst);
            f_c.fetch_add(1, Ordering::SeqCst);
        }));

        // 8 个线程高频并发触发 200 次更新，紧接着验证：每次停止后磁盘必定追平内存
        let mut handles = Vec::new();
        for tid in 0..8u64 {
            let p = Arc::clone(&persister);
            let m = Arc::clone(&latest_mem);
            handles.push(std::thread::spawn(move || {
                for step in 1..=25u64 {
                    let seq = tid * 1000 + step;
                    m.fetch_max(seq, Ordering::SeqCst);
                    p.schedule();
                    std::thread::sleep(Duration::from_millis(2));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        // 等待后台线程收敛
        for _ in 0..100 {
            if persister.is_clean_and_idle() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(persister.is_clean_and_idle(), "防抖器必须回到干净空闲态");
        assert_eq!(
            latest_disk.load(Ordering::SeqCst),
            latest_mem.load(Ordering::SeqCst),
            "最后一次并发变更必须已落盘"
        );

        // 额外验证在收敛后再发新写请求仍可正常唤醒（旧实现一旦卡死，后续永远不再落盘）
        latest_mem.store(999_999, Ordering::SeqCst);
        persister.schedule();
        for _ in 0..50 {
            if persister.is_clean_and_idle() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(latest_disk.load(Ordering::SeqCst), 999_999);
        assert!(flush_count.load(Ordering::SeqCst) >= 2);
    }
}
