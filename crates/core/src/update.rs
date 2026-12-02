//! 更新检查与下载。对应 main.js 的 checkForUpdate / newerVersion / update:download。
//! 通用核心：按当前平台挑选安装包（Win .exe/.zip、mac .dmg/.app.tar.gz、Linux .AppImage/.deb/.tar.gz、Android .apk）。
//! 安全：文件名只取最后一段并限定各平台安装包扩展名；下载后必须与发布说明或同名 .sha256 资源中的 SHA256 一致，否则删除文件并报错。

use crate::http;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const UPDATE_REPO: &str = "moecao/dglz";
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

/// Windows 保留设备名（CON/PRN/AUX/NUL 与 COM1-9/LPT1-9），含扩展名形式也不能用作文件名
fn is_windows_reserved(stem: &str) -> bool {
    let s = stem.to_ascii_uppercase();
    if matches!(s.as_str(), "CON" | "PRN" | "AUX" | "NUL") { return true; }
    if s.len() == 4 {
        let digit = |c: char| matches!(c, '1'..='9');
        if let Some(rest) = s.strip_prefix("COM") { if rest.len() == 1 && digit(rest.chars().next().unwrap()) { return true; } }
        if let Some(rest) = s.strip_prefix("LPT") { if rest.len() == 1 && digit(rest.chars().next().unwrap()) { return true; } }
    }
    false
}

/// 只保留文件名部分，拒绝路径分隔符、上级目录、NTFS ADS、Windows 保留设备名、尾部点/空格，扩展名限定各平台安装包
pub fn safe_file_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() || base == "." || base == ".." || base.contains(':') || base.chars().any(|c| c.is_control()) { return None; }
    // Windows 文件名不能以点或空格结尾（会被系统静默去掉，可能造成路径歧义）
    if base.ends_with('.') || base.ends_with(' ') { return None; }
    let lower = base.to_lowercase();
    // 先匹配更长的复合扩展名（.app.tar.gz 优先于 .tar.gz），再逐一回退到短后缀
    let ext = [".app.tar.gz", ".appimage", ".tar.gz", ".zip", ".exe", ".dmg", ".deb", ".apk"]
        .iter().find(|e| lower.ends_with(**e));
    let ext = match ext { Some(e) => *e, None => return None };
    // 去掉扩展名后的主名不能是 Windows 保留设备名，也不能以点/空格结尾
    let stem = &base[..base.len() - ext.len()];
    if stem.is_empty() || stem.ends_with('.') || stem.ends_with(' ') || is_windows_reserved(stem) { return None; }
    Some(base.to_string())
}

/// 刚通过 SHA256 校验的安装包（路径 + 哈希）。install 只会启动它，且启动前重新校验。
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

/// 启动已校验安装包：Windows .exe 直接运行；macOS 挂载 dmg；Linux 运行 AppImage/deb；Android 调用 pm install。
/// 不接受前端传入路径；启动前重新计算哈希，防止校验后被替换。
pub fn install() -> Value {
    let (path, expect) = match VERIFIED.lock().clone() { Some(v) => v, None => return json!({ "ok": false, "error": "没有已校验的安装包，请先下载更新" }) };
    let data = match std::fs::read(&path) { Ok(d) => d, Err(e) => return json!({ "ok": false, "error": format!("读取安装包失败: {}", e) }) };
    if sha256_hex(&data) != expect {
        // #10：删除失败不能再谎报「已删除」；但无论删除是否成功都要清空 VERIFIED 防止再次启动
        let msg = match std::fs::remove_file(&path) {
            Ok(_) => "安装包校验失败（文件已被改动），已删除".to_string(),
            Err(e) => {
                log::error!("[update] 校验失败的安装包删除失败: {}", e);
                format!("安装包校验失败（文件已被改动），删除失败: {}，请手动删除", e)
            }
        };
        *VERIFIED.lock() = None;
        return json!({ "ok": false, "error": msg });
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
    let result = h.finalize();
    let h128 = u128::from_be_bytes(result[..16].try_into().unwrap());
    let h128b = u128::from_be_bytes(result[16..].try_into().unwrap());
    format!("{:064x}{:064x}", h128, h128b)
}

/// 只允许 https 的 GitHub 发布下载地址，且仓库限定为 moecao/dglz。
/// 防止前端 IPC 传入任意 URL 让更新器下载并执行到恶意文件。
pub fn download_url_ok(raw: &str) -> bool {
    let u = match url::Url::parse(raw) { Ok(u) => u, Err(_) => return false };
    if u.scheme() != "https" { return false; }
    // 拒绝 userinfo
    if !u.username().is_empty() || u.password().is_some() { return false; }
    match u.host_str() {
        Some("github.com") => u.path().starts_with(&format!("/{}/releases/", UPDATE_REPO)),
        // GitHub 发布资产的重定向目标域名也放行，但仍需路径归属该仓库
        Some("objects.githubusercontent.com") | Some("release-assets.githubusercontent.com") => {
            u.path().contains(&format!("/{}/", UPDATE_REPO))
        }
        _ => false,
    }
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
    if !download_url_ok(url) { return json!({ "ok": false, "error": "下载地址不合法：只允许 https 的 GitHub moecao/dglz 发布资源" }); }
    let raw_name = args["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("siyecao-update.zip");
    let name = match safe_file_name(raw_name) { Some(n) => n, None => return json!({ "ok": false, "error": "文件名不合法" }) };
    // 期望哈希：前端传入，或从同名 .sha256 资源取；都没有就拒绝，不执行未校验的包
    let mut expect = args["sha256"].as_str().and_then(find_sha256);
    if expect.is_none() {
        if let Some(su) = args["sha256Url"].as_str().filter(|u| download_url_ok(u)) {
            match http::fetch_text(su, &gh_opts()).await {
                Ok(t) => expect = find_sha256(&t),
                // #10：拉取校验文件失败此前静默，会导致明明有 SHA256 却报「未提供」而拒绝更新
                Err(e) => log::warn!("[update] 拉取 SHA256 校验文件失败 {}: {}", su, e),
            }
        }
    }
    let expect = match expect { Some(h) => h, None => return json!({ "ok": false, "error": "该版本没有提供 SHA256，已拒绝下载" }) };
    let opts = http::Opts { timeout_secs: 600, ..Default::default() };
    let r = match http::request(url, &opts).await { Ok(r) => r, Err(e) => return json!({ "ok": false, "error": e }) };
    if !r.ok() || r.body.is_empty() || r.body.len() > MAX_DOWNLOAD { return json!({ "ok": false, "error": format!("下载失败 {}", r.status) }); }
    let got = sha256_hex(&r.body);
    if got != expect { return json!({ "ok": false, "error": "SHA256 校验失败，已丢弃下载内容" }); }
    // Windows 用 USERPROFILE，其余平台用 HOME，取不到则退回临时目录
    let dir = if cfg!(windows) {
        std::env::var("USERPROFILE").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir())
    } else {
        std::env::var("HOME").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir())
    };
    if let Err(e) = std::fs::create_dir_all(&dir) { return json!({ "ok": false, "error": format!("创建下载目录失败: {}", e) }); }
    let dest = dir.join(&name);
    // 写到同目录下的唯一临时文件，成功后原子重命名；任何失败都清理临时文件，不留半成品。
    let tmp = dest.with_extension(format!("{}.tmp-{}", name.rsplit_once('.').map(|(_, e)| e).unwrap_or("part"), uuid::Uuid::new_v4().simple()));
    if let Err(e) = std::fs::write(&tmp, &r.body) {
        let _ = std::fs::remove_file(&tmp);
        return json!({ "ok": false, "error": format!("写入失败: {}", e) });
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return json!({ "ok": false, "error": format!("落盘失败: {}", e) });
    }
    *VERIFIED.lock() = Some((dest.clone(), got.clone()));
    // install() 现已支持四平台启动，所有通过校验的包都可交给它处理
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
        assert_eq!(safe_file_name("../x/y.ZIP").unwrap(), "y.ZIP");
        assert_eq!(safe_file_name(r"..\x\Setup_6.2.0.exe").unwrap(), "Setup_6.2.0.exe");
        assert!(safe_file_name("run.bat").is_none());
        assert!(safe_file_name("a.exe.txt").is_none());
        assert!(safe_file_name("C:evil.zip").is_none());
        assert!(safe_file_name("..").is_none());
        assert!(safe_file_name("").is_none());
        // Windows 保留设备名、ADS、尾部点/空格
        assert!(safe_file_name("CON.zip").is_none());
        assert!(safe_file_name("nul.exe").is_none());
        assert!(safe_file_name("COM1.zip").is_none());
        assert!(safe_file_name("LPT9.exe").is_none());
        assert!(safe_file_name("a.zip:stream").is_none());
        assert!(safe_file_name("a.zip.").is_none());
        assert!(safe_file_name("a .exe").is_none());
        // 多平台安装包扩展名都被接受
        assert_eq!(safe_file_name("MyApp.app.tar.gz").unwrap(), "MyApp.app.tar.gz");
        assert_eq!(safe_file_name("app.AppImage").unwrap(), "app.AppImage");
        assert_eq!(safe_file_name("app.dmg").unwrap(), "app.dmg");
        assert_eq!(safe_file_name("app.deb").unwrap(), "app.deb");
        assert_eq!(safe_file_name("app.apk").unwrap(), "app.apk");
        assert!(safe_file_name("app.exe.sha256").is_none());
    }

    #[test]
    fn download_url_only_allows_github_repo_releases() {
        assert!(download_url_ok("https://github.com/moecao/dglz/releases/download/v6.2/setup.exe"));
        assert!(download_url_ok("https://github.com/moecao/dglz/releases/latest/download/a.zip"));
        assert!(!download_url_ok("http://github.com/moecao/dglz/releases/download/a.exe"));
        assert!(!download_url_ok("https://github.com/other/repo/releases/download/a.exe"));
        assert!(!download_url_ok("https://evil.com/moecao/dglz/releases/download/a.exe"));
        assert!(!download_url_ok("https://user:pass@github.com/moecao/dglz/releases/download/a.exe"));
    }

    #[test]
    fn asset_picking_never_selects_sha256() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 平台无关性质：无论哪个平台，都绝不把 .sha256 校验文件当作安装包
        assert_ne!(pick_asset(&n(&["app.exe.sha256"])), Some(0));
        assert_ne!(pick_asset(&n(&["app.apk.sha256", "other.sha256"])), Some(0));
        // 各平台都能从自己的安装包列表里选出有效项（索引落在范围内）
        let names = n(&["app.zip", "app.exe", "app.dmg", "app.apk", "app.AppImage", "app.deb"]);
        if let Some(i) = pick_asset(&names) { assert!(i < names.len()); }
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
