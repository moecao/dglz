//! 本地状态 IPC、窗口置顶恢复与播放态电源防息屏上报。
//! 云端账号同步与跨端远程投屏已彻底移除，不再运行任何后台网络轮询。

use crate::{config, proxy, state};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

static APP: OnceCell<AppHandle> = OnceCell::new();
static PLAYING: Lazy<Mutex<Option<Value>>> = Lazy::new(|| Mutex::new(None));

fn apply_always_on_top(top: bool) {
    if let Some(w) = APP.get().and_then(|a| a.get_webview_window("main")) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let _ = w.set_always_on_top(top);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let _ = (&w, top);
    }
}

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // 启动时恢复用户上次保存的窗口置顶状态
    let top = state::snapshot()["preferences"]["alwaysOnTop"]
        .as_bool()
        .unwrap_or(false);
    if top {
        apply_always_on_top(true);
    }
}

pub fn ipc_state_get() -> Value {
    let (loaded, count, label) = config::status();
    json!({
        "state": state::snapshot(),
        "proxyBase": proxy::base(),
        "version": env!("CARGO_PKG_VERSION"),
        "configLoaded": loaded,
        "siteCount": count,
        "configSource": label
    })
}

pub fn ipc_state_set(patch: &Value) -> Value {
    let st = state::save(patch);
    if let Some(top) = patch["preferences"]["alwaysOnTop"].as_bool() {
        apply_always_on_top(top);
    }
    st
}

pub async fn ipc(channel: &str, args: &Value) -> Option<Value> {
    Some(match channel {
        "device:playing" => {
            let now_playing = !(args.is_null() || args == &json!(false));
            *PLAYING.lock() = if now_playing { Some(args.clone()) } else { None };
            crate::power::set_playing(now_playing);
            json!({ "ok": true })
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn device_playing_updates_state_and_unknown_sync_channels_are_removed() {
        assert!(ipc("sync:login", &json!({})).await.is_none());
        assert!(ipc("sync:pull", &json!({})).await.is_none());
        assert!(ipc("devices:list", &json!({})).await.is_none());
        assert!(ipc("remote:play", &json!({})).await.is_none());

        let r1 = ipc("device:playing", &json!({ "name": "test" })).await.unwrap();
        assert_eq!(r1["ok"], json!(true));
        assert!(PLAYING.lock().is_some());

        let r2 = ipc("device:playing", &Value::Null).await.unwrap();
        assert_eq!(r2["ok"], json!(true));
        assert!(PLAYING.lock().is_none());
    }

    #[test]
    fn ipc_state_get_returns_full_boot_envelope() {
        let resp = ipc_state_get();
        assert!(resp["state"].is_object(), "state 字段必须是对象，供前端 boot() 读取 st.state.preferences");
        assert!(resp["state"]["preferences"].is_object());
        assert!(resp["state"]["history"].is_array());
        assert!(resp["state"]["favorites"].is_array());
        assert!(resp["proxyBase"].is_string());
        assert_eq!(resp["version"], json!(env!("CARGO_PKG_VERSION")));
        assert!(resp["configLoaded"].is_boolean());
        assert!(resp["siteCount"].is_u64());
        assert!(resp["configSource"].is_string());
    }
}
