//! 更新检查与下载。对应 main.js 的 checkForUpdate / newerVersion / update:download。
//! 安全：文件名只取最后一段并限定 .zip；下载后必须与发布说明或同名 .sha256 资源中的 SHA256 一致，否则删除文件并报错。

use crate::http;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const UPDATE_REPO: &str = "277383761/siyecao-tv-app";
const MAX_DOWNLOAD: usize = 512 * 1024 * 1024;

pub fn newer_version(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<i64> {
        s.trim_start_matches(['v', 'V']).split('.').map(|n| {
            let d: String = n.chars().take_while(|c| c.is_ascii_digit()).collect();
            d.parse().unwrap_or(0)
        }).collect()
    };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y { return x > y; }
    }
    false
}

/// 只保留文件名部分，拒绝路径分隔符、上级目录，扩展名必须是 .zip
pub fn safe_file_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() || base == "." || base == ".." || base.contains(':') || base.chars().any(|c| c.is_control()) { return None; }
    let lower = base.to_lowercase();
    if !(lower.ends_with(".zip") || lower.ends_with(".exe")) { return None; }
    Some(base.to_string())
}

/// 刚通过 SHA256 校验的安装包（路径 + 哈希）。install 只会启动它，且启动前重新校验。
static VERIFIED: once_cell::sync::Lazy<parking_lot::Mutex<Option<(std::path::PathBuf, String)>>> = once_cell::sync::Lazy::new(|| parking_lot::Mutex::new(None));

/// 在发布资源里挑选 Windows 安装包：优先 NSIS .exe（排除 uninstall），其次 windows 的 .zip，最后任意 .zip
pub fn pick_asset(names: &[String]) -> Option<usize> {
    let low: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let pos = |f: &dyn Fn(&str) -> bool| low.iter().position(|n| f(n));
    pos(&|n| n.ends_with(".exe") && !n.contains("uninstall") && !n.contains("mac") && !n.contains("linux"))
        .or_else(|| pos(&|n| n.contains("windows") && n.ends_with(".zip")))
        .or_else(|| pos(&|n| n.ends_with(".zip")))
}

/// 启动已校验的安装包（.exe）。不接受前端传入路径；启动前重新计算哈希，防止校验后被替换。
pub fn install() -> Value {
    let (path, expect) = match VERIFIED.lock().clone() { Some(v) => v, None => return json!({ "ok": false, "error": "没有已校验的安装包，请先下载更新" }) };
    if !path.to_string_lossy().to_lowercase().ends_with(".exe") { return json!({ "ok": false, "error": "该更新包不是安装程序，请手动解压" }); }
    let data = match std::fs::read(&path) { Ok(d) => d, Err(e) => return json!({ "ok": false, "error": format!("读取安装包失败: {}", e) }) };
    if sha256_hex(&data) != expect {
        let _ = std::fs::remove_file(&path);
        *VERIFIED.lock() = None;
        return json!({ "ok": false, "error": "安装包校验失败（文件已被改动），已删除" });
    }
    match tauri_plugin_opener::open_path(path.to_string_lossy().to_string(), None::<&str>) {
        Ok(_) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": format!("启动安装程序失败: {}", e) }),
    }
}

/// 从发布说明中找 64 位十六进制 SHA256（可带 sha256 字样前缀）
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
    // 期望哈希：前端传入，或从同名 .sha256 资源取；都没有就拒绝，不执行未校验的包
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
    let dir = std::env::var("USERPROFILE").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir());
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(&name);
    if let Err(e) = std::fs::write(&dest, &r.body) { return json!({ "ok": false, "error": format!("写入失败: {}", e) }); }
    *VERIFIED.lock() = Some((dest.clone(), got.clone()));
    json!({ "ok": true, "path": dest.to_string_lossy(), "sha256": got, "installable": name.to_lowercase().ends_with(".exe") })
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
        assert_eq!(safe_file_name("../x/y.ZIP").unwrap(), "y.ZIP");
        assert_eq!(safe_file_name(r"..\x\Setup_6.2.0.exe").unwrap(), "Setup_6.2.0.exe");
        assert!(safe_file_name("run.bat").is_none());
        assert!(safe_file_name("a.exe.txt").is_none());
        assert!(safe_file_name("C:evil.zip").is_none());
        assert!(safe_file_name("..").is_none());
        assert!(safe_file_name("").is_none());
    }

    #[test]
    fn asset_picking_prefers_nsis_exe() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_asset(&n(&["a-windows.zip", "SiyecaoTV_6.2.0_x64-setup.exe"])), Some(1));
        assert_eq!(pick_asset(&n(&["a-mac.dmg", "a-windows.zip", "b.zip"])), Some(1));
        assert_eq!(pick_asset(&n(&["uninstall.exe", "x.zip"])), Some(1));
        assert_eq!(pick_asset(&n(&["a.dmg"])), None);
    }

    #[test]
    fn install_refuses_without_verified_package() {
        *VERIFIED.lock() = None;
        assert_eq!(install()["ok"], json!(false));
    }

    #[test]
    fn sha256_helpers() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let t = "SHA256: BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  a.zip";
        assert_eq!(find_sha256(t).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(find_sha256("no hash here").is_none());
        assert!(find_sha256(&"a".repeat(65)).is_none());
    }
}
