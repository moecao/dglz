//! 应用状态：偏好、历史、收藏。原子写盘（tmp + rename）。
//! syncToken 存于 Windows 凭据库（cred.rs），落盘时抹除；凭据库不可用时才回退为 state.json。

use once_cell::sync::Lazy;
use serde_json::{json, Value};
use std::path::PathBuf;
use parking_lot::Mutex;

pub static STATE: Lazy<Mutex<Value>> = Lazy::new(|| Mutex::new(default_state()));
static DIR: Lazy<Mutex<PathBuf>> = Lazy::new(|| Mutex::new(PathBuf::new()));

#[cfg(target_os = "android")]
fn android_arch() -> &'static str {
    #[cfg(target_arch = "aarch64")] { return "ARM64"; }
    #[cfg(target_arch = "arm")] { return "ARM32"; }
    #[cfg(target_arch = "x86_64")] { return "x86_64"; }
    #[cfg(target_arch = "x86")] { return "x86"; }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "arm", target_arch = "x86_64", target_arch = "x86")))] { "unknown" }
}

fn default_state() -> Value {
    json!({
        "preferences": {
            "useCustomConfig": false, "customConfigURL": "", "preferredSiteKey": "",
            "homeMode": "aggregate", "doubanHome": true, "adultFilter": false,
            "danmakuEnabled": true, "alwaysOnTop": false, "danmakuSize": 20,
            "danmakuOpacity": 0.9, "mirrorIndex": 0, "deviceId": "", "deviceName": "",
            "syncUsername": "", "syncToken": ""
        },
        "history": [],
        "favorites": []
    })
}

pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    *DIR.lock() = dir.clone();
    let mut st = default_state();
    if let Ok(raw) = std::fs::read_to_string(dir.join("state.json")) {
        if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
            if let Some(p) = parsed.get("preferences").and_then(|v| v.as_object()) {
                for (k, v) in p {
                    st["preferences"][k] = v.clone();
                }
            }
            for key in ["history", "favorites"] {
                if parsed.get(key).map(|v| v.is_array()).unwrap_or(false) {
                    st[key] = parsed[key].clone();
                }
            }
        }
    }
    st["preferences"]["adultFilter"] = json!(false);
    if st["preferences"]["deviceId"].as_str().unwrap_or("").is_empty() {
        st["preferences"]["deviceId"] = json!(uuid::Uuid::new_v4().to_string());
    }
    if st["preferences"]["deviceName"].as_str().unwrap_or("").is_empty() {
        #[cfg(windows)]
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows 设备".into());
        #[cfg(target_os = "macos")]
        let name = std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty())
            .or_else(|| std::process::Command::new("scutil").arg("--get").arg("LocalHostName").output().ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "Mac 设备".into());
        #[cfg(all(target_os = "linux", not(target_os = "android")))]
        let name = std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "Linux 设备".into());
        #[cfg(target_os = "android")]
        let name = format!("Android {}", android_arch());
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
        let name = "设备".to_string();
        st["preferences"]["deviceName"] = json!(name);
    }
    // syncToken：优先取凭据库；state.json 里的旧明文迁入凭据库后立即重写文件抹掉
    let file_tok = st["preferences"]["syncToken"].as_str().unwrap_or("").to_string();
    if !file_tok.is_empty() {
        CRED_OK.store(crate::cred::set(crate::cred::SYNC_TOKEN, &file_tok), std::sync::atomic::Ordering::Relaxed);
    } else if let Some(t) = crate::cred::get(crate::cred::SYNC_TOKEN) {
        st["preferences"]["syncToken"] = json!(t);
        CRED_OK.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    *STATE.lock() = st;
    persist();
}

pub fn snapshot() -> Value {
    STATE.lock().clone()
}

pub fn pref_str(key: &str) -> String {
    STATE.lock()["preferences"][key].as_str().unwrap_or("").to_string()
}

/// 合并 patch（preferences 浅合并，history/favorites 整体替换）并落盘
pub fn save(patch: &Value) -> Value {
    {
        let mut st = STATE.lock();
        if let Some(p) = patch.get("preferences").and_then(|v| v.as_object()) {
            for (k, v) in p {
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
    schedule_persist();
    snapshot()
}

pub fn persist() {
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

pub fn data_dir() -> PathBuf {
    DIR.lock().clone()
}

static DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 防抖落盘：300ms 内的多次保存合并为一次写盘（播放进度频繁更新时避免整份 JSON 反复写）。
fn schedule_persist() {
    use std::sync::atomic::Ordering;
    if DIRTY.swap(true, Ordering::AcqRel) { return; }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        DIRTY.store(false, Ordering::Release);
        persist();
    });
}

/// 立即落盘版本：令牌、登录登出等不能丢的变更使用。
pub fn save_now(patch: &Value) -> Value {
    let r = save(patch);
    persist();
    r
}

/// 令牌已安全存入凭据库时为 true；此时落盘内容里不再包含 syncToken
static CRED_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn strip_token(mut v: Value, cred_ok: bool) -> Value {
    if cred_ok {
        v["preferences"]["syncToken"] = json!("");
    }
    v
}

fn for_disk() -> Value {
    strip_token(snapshot(), CRED_OK.load(std::sync::atomic::Ordering::Relaxed))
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
}
