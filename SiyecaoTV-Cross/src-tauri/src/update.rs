//! 更新检查与下载。按当前平台挑选安装包；SHA256 校验后才允许安装。
//! Windows: NSIS .exe / .zip；macOS: .dmg / .app.tar.gz；Linux: .AppImage / .deb / .tar.gz；Android: .apk。

use crate::http;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const UPDATE_REPO: &str = "277383761/siyecao-tv-app";
const MAX_DOWNLOAD: usize = 512 * 1024 * 1024;

pub fn newer_version(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<i64> {
        s.trim_start_matches(['v', 'V']).split('.').map(|n| {
            n.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0)
        }).collect()
    };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y { return x > y; }
    }
    false
}

pub fn safe_file_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() || base == "." || base == ".." || base.contains(':') || base.chars().any(|c| c.is_control()) { return None; }
    let lower = base.to_lowercase();
    let ok = lower.ends_with(".zip") || lower.ends_with(".exe") || lower.ends_with(".dmg")
        || lower.ends_with(".app.tar.gz") || lower.ends_with(".appimage") || lower.ends_with(".deb")
        || lower.ends_with(".tar.gz") || lower.ends_with(".apk");
    if ok { Some(base.to_string()) } else { None }
}

static VERIFIED: once_cell::sync::Lazy<parking_lot::Mutex<Option<(std::path::PathBuf, String)>>> = once_cell::sync::Lazy::new(|| parking_lot::Mutex::new(None));

/// 按平台从发布资源里挑选安装包（排除 uninstall / sha256 文件）
pub fn pick_asset(names: &[String]) -> Option<usize> {
    let low: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let pos = |f: &dyn Fn(&str) -> bool| low.iter().position(|n| f(n) && !n.ends_with(".sha256"));
    #[cfg(windows)]
    let pick = pos(&|n| n.ends_with(".exe") && !n.contains("uninstall"))
        .or_else(|| pos(&|n| n.contains("windows") && (n.ends_with(".zip") || n.ends_with(".exe"))))
        .or_else(|| pos(&|n| n.ends_with(".zip")));
    #[cfg(target_os = "macos")]
    let pick = pos(&|n| n.ends_with(".dmg") && !n.contains("windows") && !n.contains("linux"))
        .or_else(|| pos(&|n| (n.contains("mac") || n.contains("macos") || n.contains("darwin") || n.contains("aarch64") || n.contains("apple")) && n.ends_with(".app.tar.gz")))
        .or_else(|| pos(&|n| n.contains("mac") && n.ends_with(".zip")))
        .or_else(|| pos(&|n| n.ends_with(".zip")));
    #[cfg(all(target_os = "linux", not(target_os = "android")))]
    let pick = pos(&|n| n.ends_with(".appimage"))
        .or_else(|| pos(&|n| n.ends_with(".deb")))
        .or_else(|| pos(&|n| (n.contains("linux") || n.contains("x86_64")) && n.ends_with(".tar.gz")))
        .or_else(|| pos(&|n| n.ends_with(".zip")));
    #[cfg(target_os = "android")]
    let pick = pos(&|n| n.ends_with(".apk"));
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
    let pick = pos(&|n| n.ends_with(".zip"));
    pick
}

/// 启动已校验安装包：Windows .exe 直接运行；macOS 挂载 dmg；Linux 运行 AppImage；Android 调用 pm install。
pub fn install() -> Value {
    let (path, expect) = match VERIFIED.lock().clone() { Some(v) => v, None => return json!({ "ok": false, "error": "没有已校验的安装包，请先下载更新" }) };
    let data = match std::fs::read(&path) { Ok(d) => d, Err(e) => return json!({ "ok": false, "error": format!("读取安装包失败: {}", e) }) };
    if sha256_hex(&data) != expect {
        let _ = std::fs::remove_file(&path);
        *VERIFIED.lock() = None;
        return json!({ "ok": false, "error": "安装包校验失败（文件已被改动），已删除" });
    }
    let name = path.to_string_lossy().to_string();
    let res: Result<(), String> = if cfg!(windows) {
        if !name.to_lowercase().ends_with(".exe") { return json!({ "ok": false, "error": "该更新包不是安装程序，请手动解压" }); }
        tauri_plugin_opener::open_path(&name, None::<&str>).map_err(|e| e.to_string())
    } else if cfg!(target_os = "macos") {
        if name.to_lowercase().ends_with(".dmg") {
            std::process::Command::new("open").arg(&name).spawn().map(|_| ()).map_err(|e| e.to_string())
        } else {
            tauri_plugin_opener::open_path(&name, None::<&str>).map_err(|e| e.to_string())
        }
    } else if cfg!(target_os = "android") {
        std::process::Command::new("pm").args(["install", "-r", &name]).spawn().map(|_| ()).map_err(|e| e.to_string())
    } else {
        let _ = std::process::Command::new("chmod").arg("+x").arg(&name).status();
        if name.to_lowercase().ends_with(".deb") {
            std::process::Command::new("pkexec").args(["dpkg", "-i", &name]).spawn().map(|_| ()).map_err(|e| e.to_string())
        } else {
            std::process::Command::new(&name).spawn().map(|_| ()).map_err(|e| e.to_string())
        }
    };
    match res {
        Ok(_) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": format!("启动安装程序失败: {}", e) }),
    }
}

pub fn find_sha256(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 64 <= bytes.len() {
        let w = &bytes[i..i + 64];
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
        let after_ok = i + 64 == bytes.len() || !bytes[i + 64].is_ascii_hexdigit();
        if before_ok && after_ok && w.iter().all(|b| b.is_ascii_hexdigit()) { return Some(lower[i..i + 64].to_string()); }
        i += 1;
    }
    None
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn gh_opts() -> http::Opts {
    http::Opts { headers: vec![("Accept".into(), "application/vnd.github+json".into())], timeout_secs: 30, ..Default::default() }
}

pub async fn check() -> Value {
    let current = env!("CARGO_PKG_VERSION");
    let url = format!("https://api.github.com/repos/{}/releases?per_page=30", UPDATE_REPO);
    let list = match http::fetch_json(&url, &gh_opts()).await { Ok(v) => v, Err(e) => return json!({ "ok": false, "error": e }) };
    let arr = match list.as_array() { Some(a) => a, None => return json!({ "ok": false, "error": "更新接口返回异常" }) };
    for rel in arr {
        if rel["draft"] == true || rel["prerelease"] == true { continue; }
        let tag = rel["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string();
        if !newer_version(&tag, current) { continue; }
        let assets = rel["assets"].as_array().cloned().unwrap_or_default();
        let nm = |a: &Value| a["name"].as_str().unwrap_or("").to_lowercase();
        let all_names: Vec<String> = assets.iter().map(|a| a["name"].as_str().unwrap_or("").to_string()).collect();
        let asset = match pick_asset(&all_names).map(|i| &assets[i]) { Some(a) => a, None => continue };
        let name = asset["name"].as_str().unwrap_or("").to_string();
        let sha_asset = assets.iter().find(|a| nm(a) == format!("{}.sha256", name.to_lowercase())).and_then(|a| a["browser_download_url"].as_str().map(|s| s.to_string()));
        let notes = rel["body"].as_str().unwrap_or("").to_string();
        return json!({ "ok": true, "current": current, "latest": tag, "notes": notes, "url": asset["browser_download_url"], "name": name, "sha256": find_sha256(&notes), "sha256Url": sha_asset });
    }
    json!({ "ok": true, "current": current, "latest": "" })
}

pub async fn download(args: &Value) -> Value {
    let url = args["url"].as_str().unwrap_or("");
    if !url.starts_with("https://") { return json!({ "ok": false, "error": "只允许 https 下载地址" }); }
    let raw_name = args["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("siyecao-update.zip");
    let name = match safe_file_name(raw_name) { Some(n) => n, None => return json!({ "ok": false, "error": "文件名不合法" }) };
    let mut expect = args["sha256"].as_str().and_then(find_sha256);
    if expect.is_none() {
        if let Some(su) = args["sha256Url"].as_str().filter(|u| u.starts_with("https://")) {
            if let Ok(t) = http::fetch_text(su, &gh_opts()).await { expect = find_sha256(&t); }
        }
    }
    let expect = match expect { Some(h) => h, None => return json!({ "ok": false, "error": "该版本没有提供 SHA256，已拒绝下载" }) };
    let opts = http::Opts { timeout_secs: 600, ..Default::default() };
    let r = match http::request(url, &opts).await { Ok(r) => r, Err(e) => return json!({ "ok": false, "error": e }) };
    if !r.ok() || r.body.is_empty() || r.body.len() > MAX_DOWNLOAD { return json!({ "ok": false, "error": format!("下载失败 {}", r.status) }); }
    let got = sha256_hex(&r.body);
    if got != expect { return json!({ "ok": false, "error": "SHA256 校验失败，已丢弃下载内容" }); }
    let dir = if cfg!(windows) {
        std::env::var("USERPROFILE").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir())
    } else {
        std::env::var("HOME").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir())
    };
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(&name);
    if let Err(e) = std::fs::write(&dest, &r.body) { return json!({ "ok": false, "error": format!("写入失败: {}", e) }); }
    *VERIFIED.lock() = Some((dest.clone(), got.clone()));
    json!({ "ok": true, "path": dest.to_string_lossy(), "sha256": got, "installable": true })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_compare() {
        assert!(newer_version("6.1.5", "6.1.4"));
        assert!(newer_version("v7.0", "6.9.9"));
        assert!(!newer_version("6.1.4", "6.1.4"));
        assert!(!newer_version("6.1", "6.1.4"));
        assert!(newer_version("6.1.4.1", "6.1.4"));
    }
    #[test]
    fn file_name_is_sanitized() {
        assert_eq!(safe_file_name("a.zip").unwrap(), "a.zip");
        assert_eq!(safe_file_name(r"..\..\evil.zip").unwrap(), "evil.zip");
        assert!(safe_file_name("run.bat").is_none());
        assert!(safe_file_name("C:evil.zip").is_none());
        assert!(safe_file_name("..").is_none());
    }
    #[test]
    fn install_refuses_without_verified_package() {
        *VERIFIED.lock() = None;
        assert_eq!(install()["ok"], json!(false));
    }
    #[test]
    fn sha256_helpers() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(find_sha256("no hash here").is_none());
    }
}
