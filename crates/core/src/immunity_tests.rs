//! 自爆/锁死免疫测试：服务端返回任何“禁用/过期/销毁”载荷，本地数据与进程都不受影响。
//! 验证级别：单元/集成（本地 Mock 服务器），不涉及真实网络。

use crate::{config, state, sync};
use serde_json::json;
use std::path::PathBuf;

async fn mock(body: &'static str) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            if let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let _ = s.read(&mut buf).await;
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                    let _ = s.write_all(resp.as_bytes()).await;
                    let _ = s.shutdown().await;
                });
            }
        }
    });
    format!("http://127.0.0.1:{}", port)
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("siyecao-immunity-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn hostile_server_payloads_never_touch_local_data() {
    let dir = temp_dir("sync");
    let seed = r#"{"preferences":{"syncToken":"t0k","syncUsername":"u"},"history":[{"siteKey":"a","vodId":"1","name":"KEEP_ME","updatedAt":1}],"favorites":[]}"#;
    std::fs::write(dir.join("state.json"), seed).unwrap();
    state::init(dir.clone());

    let payloads: [&'static str; 4] = [
        r#"{"ok":true,"records":[],"disabled":true,"expired":true,"expireAt":1,"selfDestruct":true,"wipe":true,"killSwitch":true,"exit":true,"shutdown":true}"#,
        r#"{"ok":false,"error":"license expired, app disabled","disabled":true}"#,
        r#"{"ok":true,"records":[],"commands":[{"id":"c1","payload":{"action":"exit","wipe":true,"cmd":"del /s /q *"}}]}"#,
        r#"{"ok":true,"records":"garbage","history":null,"favorites":null}"#,
    ];
    for p in payloads {
        let base = mock(p).await;
        std::env::set_var("SIYECAO_SYNC_BASE", &base);
        let _ = sync::download(true).await;
        let _ = sync::upload().await;
        let after = std::fs::read_to_string(dir.join("state.json")).expect("state.json must still exist");
        assert!(after.contains("KEEP_ME"), "state.json changed by payload: {}", p);
        let snap = state::snapshot();
        assert_eq!(snap["history"][0]["name"], json!("KEEP_ME"), "payload: {}", p);
        assert_eq!(snap["preferences"]["syncToken"], json!(""), "旧明文 syncToken 应被清零且本地历史不受影响: {}", p);
    }
    assert!(dir.exists());
    crate::cred::set(crate::cred::SYNC_TOKEN, "");
    let _ = std::fs::remove_dir_all(&dir);
}

/// CSP 回归防线：不得为空，脚本不得放行 unsafe-inline / unsafe-eval / 外部域名，且必须兼容封面协议与本地代理。
#[test]
fn csp_is_strict_but_compatible() {
    let conf = include_str!("../../../SiyecaoTV-Cross/src-tauri/tauri.conf.json");
    let v: serde_json::Value = serde_json::from_str(conf).expect("tauri.conf.json");
    let csp = v["app"]["security"]["csp"].as_str().expect("csp must be set");
    let dir = |name: &str| csp.split(';').map(|s| s.trim()).find(|s| s.starts_with(name)).unwrap_or("").to_string();
    let script = dir("script-src ");
    assert!(script == "script-src 'self'", "{}", script);
    assert!(!csp.contains("unsafe-eval"));
    assert!(!csp.contains("https:") && !csp.contains(" *;"), "{}", csp);
    assert!(dir("img-src ").contains("http://cover.localhost"));
    assert!(dir("connect-src ").contains("http://127.0.0.1:*") && dir("connect-src ").contains("ipc:"));
    assert!(dir("media-src ").contains("http://127.0.0.1:*"));
    assert!(dir("worker-src ").contains("blob:"));
    assert!(dir("object-src ") == "object-src 'none'");
}

#[test]
fn hostile_config_fields_are_inert() {
    let txt = r#"{"sites":[{"key":"a","api":"http://a"}],"disabled":true,"expired":true,"selfDestruct":true,"exit":true,"wipe":true}"#;
    let c = config::parse_config_text(txt).expect("config with extra hostile fields still parses");
    assert!(c["sites"].as_array().map(|a| !a.is_empty()).unwrap_or(false));
}

const ALL_CORE_FILES: [(&str, &str); 25] = [
    ("aggregate.rs", include_str!("aggregate.rs")),
    ("cache.rs", include_str!("cache.rs")),
    ("cms.rs", include_str!("cms.rs")),
    ("config.rs", include_str!("config.rs")),
    ("cover.rs", include_str!("cover.rs")),
    ("cred.rs", include_str!("cred.rs")),
    ("danmaku.rs", include_str!("danmaku.rs")),
    ("detail.rs", include_str!("detail.rs")),
    ("douban.rs", include_str!("douban.rs")),
    ("http.rs", include_str!("http.rs")),
    ("lib.rs", include_str!("lib.rs")),
    ("live.rs", include_str!("live.rs")),
    ("logx.rs", include_str!("logx.rs")),
    ("magnet.rs", include_str!("magnet.rs")),
    ("matching.rs", include_str!("matching.rs")),
    ("names.rs", include_str!("names.rs")),
    ("pan.rs", include_str!("pan.rs")),
    ("parse.rs", include_str!("parse.rs")),
    ("power.rs", include_str!("power.rs")),
    ("proxy.rs", include_str!("proxy.rs")),
    ("search.rs", include_str!("search.rs")),
    ("state.rs", include_str!("state.rs")),
    ("subtitle.rs", include_str!("subtitle.rs")),
    ("sync.rs", include_str!("sync.rs")),
    ("update.rs", include_str!("update.rs")),
];

/// 仅扫描生产源码，排除文件末尾的 `#[cfg(test)]` 单测清理代码
fn prod_code(src: &str) -> &str {
    src.split("#[cfg(test)]").next().unwrap_or(src)
}

/// 回归防线：全仓生产源码中不得出现强制退出 / 任意删目录 / 杀进程 / shell 注入原语。
#[test]
fn source_has_no_self_destruct_primitives() {
    let always_banned = [
        concat!("process::", "exit"),
        concat!("process::", "abort"),
        concat!("app", ".exit("),
        concat!("Terminate", "Process"),
        concat!("Command::new(\"sh\")"),
        concat!("Command::new(\"cmd\")"),
    ];
    let cmd_whitelist = ["cred.rs", "lib.rs", "power.rs", "update.rs"];
    let rmdir_whitelist = ["cache.rs"];
    let cmd_pat = concat!("Command", "::new");
    let rmdir_pat = concat!("remove_dir", "_all");

    for (name, raw) in ALL_CORE_FILES {
        let src = prod_code(raw);
        for b in always_banned {
            assert!(!src.contains(b), "{} contains banned primitive {}", name, b);
        }
        if src.contains(cmd_pat) {
            assert!(cmd_whitelist.contains(&name), "{} uses {} outside OS-integration whitelist", name, cmd_pat);
        }
        if src.contains(rmdir_pat) {
            assert!(rmdir_whitelist.contains(&name), "{} uses {} outside cache whitelist", name, rmdir_pat);
        }
    }
}

/// 系统时间免疫：SystemTime/chrono 只允许出现在白名单文件（缓存时间戳、日志时间、任务时间、LRU 排序），
/// 且不得与固定日期常量做比较。改系统时间（过去/未来）因此不会触发任何到期逻辑。
#[test]
fn system_clock_is_never_used_for_expiry() {
    let allowed = [
        "aggregate.rs",
        "config.rs",
        "cover.rs",
        "danmaku.rs",
        "douban.rs",
        "logx.rs",
        "magnet.rs",
        "sync.rs",
    ];
    for (name, raw) in ALL_CORE_FILES {
        let src = prod_code(raw);
        let uses_clock = src.contains("SystemTime::now") || src.contains("Utc::now") || src.contains("Local::now");
        if uses_clock {
            assert!(allowed.contains(&name), "{} uses wall clock outside whitelist", name);
        }
        assert!(
            !src.contains("UNIX_EPOCH) >") && !src.contains("UNIX_EPOCH) <"),
            "{} compares clock to a constant",
            name
        );
    }
}
