//! 应用状态：偏好、历史、收藏。原子写盘（tmp + rename）。
//! syncToken 存于 Windows 凭据库（cred.rs），落盘时抹除；凭据库不可用时才回退为 state.json。

use once_cell::sync::Lazy;
use serde_json::{json, Value};
use std::path::PathBuf;
use parking_lot::Mutex;

pub static STATE: Lazy<Mutex<Value>> = Lazy::new(|| Mutex::new(default_state()));
static DIR: Lazy<Mutex<PathBuf>> = Lazy::new(|| Mutex::new(PathBuf::new()));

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
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows 设备".into());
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
    if let Some(v) = out.get("mirrorIndex").and_then(|v| v.as_i64()) {
        out.insert("mirrorIndex".into(), json!(v.max(0)));
    }
    out
}

/// 合并 patch（preferences 浅合并，history/favorites 整体替换）并落盘
pub fn save(patch: &Value) -> Value {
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

    /// 复现用例：越界/非有限的偏好数值此前会被原样落盘，下次启动回放给前端。
    #[test]
    fn sanitize_preferences_clamps_and_rejects_non_finite() {
        let p = json!({ "danmakuSize": -999999, "danmakuOpacity": 99.0, "mirrorIndex": -5, "syncUsername": "kept" }).as_object().unwrap().clone();
        let out = sanitize_preferences(&p);
        assert_eq!(out["danmakuSize"], json!(14.0));
        assert_eq!(out["danmakuOpacity"], json!(1.0));
        assert_eq!(out["mirrorIndex"], json!(0));
        assert_eq!(out["syncUsername"], json!("kept"), "无关键不受影响");

        let within = json!({ "danmakuSize": 20, "danmakuOpacity": 0.5 }).as_object().unwrap().clone();
        let out2 = sanitize_preferences(&within);
        assert_eq!(out2["danmakuSize"], json!(20.0));
        assert_eq!(out2["danmakuOpacity"], json!(0.5));

        let bad = json!({ "danmakuSize": "not-a-number", "danmakuOpacity": null }).as_object().unwrap().clone();
        let out3 = sanitize_preferences(&bad);
        assert!(!out3.contains_key("danmakuSize"), "非有限/非数值应被丢弃而非写入 0");
        assert!(!out3.contains_key("danmakuOpacity"));
    }
}
