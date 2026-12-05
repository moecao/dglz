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

/// 按平台和 CPU 架构从发布资源里挑选安装包（排除 uninstall / sha256 / sig 文件）
pub fn pick_asset(names: &[String]) -> Option<usize> {
    pick_asset_for(names, std::env::consts::OS, std::env::consts::ARCH)
}

pub fn pick_asset_for(names: &[String], os: &str, arch: &str) -> Option<usize> {
    let low: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let pos = |f: &dyn Fn(&str) -> bool| {
        low.iter()
            .position(|n| f(n) && !n.ends_with(".sha256") && !n.ends_with(".sig"))
    };
    let is_arm = arch == "aarch64" || arch == "arm";
    match os {
        "windows" => {
            let prefer_arm = |n: &str| n.contains("arm64") || n.contains("aarch64");
            let prefer_x64 = |n: &str| n.contains("x64") || n.contains("x86_64") || n.contains("amd64");
            pos(&|n| {
                n.ends_with(".exe")
                    && !n.contains("uninstall")
                    && if is_arm { prefer_arm(n) } else { !prefer_arm(n) }
            })
            .or_else(|| pos(&|n| n.ends_with(".exe") && !n.contains("uninstall")))
            .or_else(|| pos(&|n| n.contains("windows") && (n.ends_with(".zip") || n.ends_with(".exe"))))
            .or_else(|| {
                pos(&|n| {
                    n.ends_with(".zip") && if is_arm { prefer_arm(n) } else { prefer_x64(n) || !prefer_arm(n) }
                })
            })
            .or_else(|| pos(&|n| n.ends_with(".zip")))
        }
        "macos" => {
            let mac_ok = |n: &str| !n.contains("windows") && !n.contains("linux");
            let has_arm = |n: &str| n.contains("aarch64") || n.contains("arm64") || n.contains("apple");
            let has_x64 = |n: &str| n.contains("x64") || n.contains("x86_64") || n.contains("intel");
            pos(&|n| {
                n.ends_with(".dmg")
                    && mac_ok(n)
                    && if is_arm { has_arm(n) } else { has_x64(n) }
            })
            .or_else(|| {
                pos(&|n| {
                    n.ends_with(".dmg")
                        && mac_ok(n)
                        && if is_arm { !has_x64(n) } else { !has_arm(n) }
                })
            })
            .or_else(|| pos(&|n| n.ends_with(".dmg") && mac_ok(n)))
            .or_else(|| {
                pos(&|n| {
                    (n.contains("mac") || n.contains("macos") || n.contains("darwin") || has_arm(n) || has_x64(n))
                        && n.ends_with(".app.tar.gz")
                        && if is_arm { !has_x64(n) } else { !has_arm(n) }
                })
            })
            .or_else(|| pos(&|n| n.contains("mac") && n.ends_with(".zip")))
            .or_else(|| pos(&|n| n.ends_with(".zip")))
        }
        "linux" => {
            let has_arm = |n: &str| n.contains("aarch64") || n.contains("arm64");
            let arch_ok = |n: &str| if is_arm { has_arm(n) } else { !has_arm(n) };
            pos(&|n| n.ends_with(".appimage") && arch_ok(n))
                .or_else(|| pos(&|n| n.ends_with(".appimage")))
                .or_else(|| pos(&|n| n.ends_with(".deb") && arch_ok(n)))
                .or_else(|| pos(&|n| n.ends_with(".deb")))
                .or_else(|| pos(&|n| (n.contains("linux") || n.contains("x86_64") || n.contains("amd64")) && n.ends_with(".tar.gz")))
                .or_else(|| pos(&|n| n.ends_with(".zip")))
        }
        "android" => {
            let is_arm32 = arch == "arm";
            pos(&|n| n.ends_with(".apk") && n.contains("universal"))
                .or_else(|| {
                    pos(&|n| {
                        n.ends_with(".apk")
                            && if is_arm32 {
                                n.contains("armeabi") || n.contains("armv7") || n.contains("arm32")
                            } else if arch == "aarch64" {
                                n.contains("arm64") || n.contains("aarch64")
                            } else {
                                n.contains(arch)
                            }
                    })
                })
                .or_else(|| pos(&|n| n.ends_with(".apk")))
        }
        _ => pos(&|n| n.ends_with(".zip")),
    }
}

fn is_installable_asset(name: &str) -> bool {
    let low = name.to_lowercase();
    if cfg!(windows) {
        low.ends_with(".exe")
    } else if cfg!(target_os = "macos") {
        low.ends_with(".dmg")
    } else if cfg!(target_os = "android") {
        low.ends_with(".apk")
    } else {
        low.ends_with(".appimage") || low.ends_with(".deb")
    }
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
        if !name.to_lowercase().ends_with(".apk") {
            return json!({ "ok": false, "error": "该更新包不是 APK 安装包" });
        }
        return json!({ "ok": true, "useAndroidInstaller": true, "androidApkPath": name });
    } else {
        let lower = name.to_lowercase();
        if lower.ends_with(".tar.gz") || lower.ends_with(".zip") {
            return json!({ "ok": false, "error": "该更新包为压缩包，请手动解压覆盖安装" });
        }
        let _ = std::process::Command::new("chmod").arg("+x").arg(&name).status();
        if lower.ends_with(".deb") {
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

/// 从多资产发布说明中精确匹配属于 `asset_name` 的 SHA256：
/// 1) 优先从包含 `asset_name`（不区分大小写）的行中提取；
/// 2) 仅当文本里总共只有唯一 1 个 64 位哈希时，才回退为全局首个哈希（防止多平台发布拿错他平台哈希）。
pub fn find_sha256_for_asset(text: &str, asset_name: &str) -> Option<String> {
    let needle = asset_name.trim().to_lowercase();
    if !needle.is_empty() {
        for line in text.lines() {
            if line.to_lowercase().contains(&needle) {
                if let Some(h) = find_sha256(line) {
                    return Some(h);
                }
            }
        }
    }
    let mut found: Vec<String> = Vec::new();
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 64 <= bytes.len() {
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
        let after_ok = i + 64 == bytes.len() || !bytes[i + 64].is_ascii_hexdigit();
        if before_ok && after_ok && bytes[i..i + 64].iter().all(|b| b.is_ascii_hexdigit()) {
            let h = lower[i..i + 64].to_string();
            if !found.contains(&h) {
                found.push(h);
                if found.len() > 1 {
                    return None;
                }
            }
            i += 64;
            continue;
        }
        i += 1;
    }
    found.into_iter().next()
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
    // 逐字节两位小写十六进制：标准 64 字符 SHA256 摘要（此前误用 {:064x} 拼两个 u128，输出 128 字符恒校验失败）
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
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
        let note_sha = find_sha256_for_asset(&notes, &name);
        return json!({ "ok": true, "current": current, "latest": tag, "notes": notes, "url": asset["browser_download_url"], "name": name, "sha256": note_sha, "sha256Url": sha_asset });
    }
    json!({ "ok": true, "current": current, "latest": "" })
}

/// 流式下载安装包到临时文件并边下载边计算 SHA256，校验通过后原子重命名到 `dest`。
/// 绕过 `http::request` 的 64MB 内存上限（支持最大 `max_bytes` 安装包，且不占用整包内存）。
async fn stream_download_verified(
    url: &str,
    dest: &std::path::Path,
    expect_sha256: &str,
    max_bytes: usize,
    opts: http::Opts,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut res = http::send(url, &opts).await?;
    let status = res.status().as_u16();
    if !(200..400).contains(&status) {
        return Err(format!("下载失败 {}", status));
    }
    if let Some(cl) = res.content_length() {
        if cl == 0 || cl as usize > max_bytes {
            return Err(format!("下载体积超限或为空 ({} 字节)", cl));
        }
    }
    let tmp = dest.with_extension(format!(
        "{}.tmp-{}",
        dest.extension().and_then(|e| e.to_str()).unwrap_or("part"),
        uuid::Uuid::new_v4().simple()
    ));
    let mut file = match tokio::fs::File::create(&tmp).await {
        Ok(f) => f,
        Err(e) => return Err(format!("创建临时文件失败: {}", e)),
    };
    let mut hasher = Sha256::new();
    let mut total: usize = 0;
    loop {
        match res.chunk().await {
            Ok(Some(chunk)) => {
                total = total.saturating_add(chunk.len());
                if total > max_bytes {
                    drop(file);
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err("下载文件超过最大体积限制".into());
                }
                hasher.update(&chunk);
                if let Err(e) = file.write_all(&chunk).await {
                    drop(file);
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(format!("写入失败: {}", e));
                }
            }
            Ok(None) => break,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(format!("下载读取失败: {}", e));
            }
        }
    }
    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(format!("刷新写入失败: {}", e));
    }
    drop(file);
    if total == 0 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err("下载内容为空".into());
    }
    let got: String = hasher.finalize().iter().map(|b| format!("{:02x}", b)).collect();
    if got != expect_sha256 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err("SHA256 校验失败，已丢弃下载内容".into());
    }
    if let Err(e) = tokio::fs::rename(&tmp, dest).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(format!("落盘失败: {}", e));
    }
    Ok(())
}

pub async fn download(args: &Value) -> Value {
    let url = args["url"].as_str().unwrap_or("");
    if !download_url_ok(url) { return json!({ "ok": false, "error": "下载地址不合法：只允许 https 的 GitHub moecao/dglz 发布资源" }); }
    let raw_name = args["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("siyecao-update.zip");
    let name = match safe_file_name(raw_name) { Some(n) => n, None => return json!({ "ok": false, "error": "文件名不合法" }) };
    // 期望哈希：先取精确匹配当前包的 sha256，否则从同名 .sha256 资源拉取；都没有就拒绝
    let mut expect = args["sha256"].as_str().and_then(|s| find_sha256_for_asset(s, &name));
    if expect.is_none() {
        if let Some(su) = args["sha256Url"].as_str().filter(|u| download_url_ok(u)) {
            match http::fetch_text(su, &gh_opts()).await {
                Ok(t) => expect = find_sha256_for_asset(&t, &name).or_else(|| find_sha256(&t)),
                // #10：拉取校验文件失败此前静默，会导致明明有 SHA256 却报「未提供」而拒绝更新
                Err(e) => log::warn!("[update] 拉取 SHA256 校验文件失败 {}: {}", su, e),
            }
        }
    }
    let expect = match expect { Some(h) => h, None => return json!({ "ok": false, "error": "该版本没有提供 SHA256，已拒绝下载" }) };
    let dir = if cfg!(windows) {
        std::env::var("USERPROFILE").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir())
    } else if cfg!(target_os = "android") {
        let d = crate::state::data_dir();
        if d.as_os_str().is_empty() { std::env::temp_dir() } else { d.join("updates") }
    } else {
        std::env::var("HOME").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|_| std::env::temp_dir())
    };
    if let Err(e) = std::fs::create_dir_all(&dir) { return json!({ "ok": false, "error": format!("创建下载目录失败: {}", e) }); }
    let dest = dir.join(&name);
    let opts = http::Opts { timeout_secs: 600, ..Default::default() };
    if let Err(e) = stream_download_verified(url, &dest, &expect, MAX_DOWNLOAD, opts).await {
        return json!({ "ok": false, "error": e });
    }
    *VERIFIED.lock() = Some((dest.clone(), expect.clone()));
    json!({
        "ok": true,
        "path": dest.to_string_lossy(),
        "sha256": expect,
        "installable": is_installable_asset(&name)
    })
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
        assert_eq!(sha256_hex(b"abc").len(), 64);
        let t = "SHA256: BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  a.zip";
        assert_eq!(find_sha256(t).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(find_sha256("no hash here").is_none());
        assert!(find_sha256(&"a".repeat(65)).is_none());
    }

    #[test]
    fn macos_and_multiplatform_asset_picking_respects_arch() {
        let assets = [
            "SiyecaoTV_v6.4.0_macos_aarch64.dmg",
            "SiyecaoTV_v6.4.0_macos_aarch64.dmg.sha256",
            "SiyecaoTV_v6.4.0_macos_x64.dmg",
            "SiyecaoTV_v6.4.0_macos_x64.dmg.sha256",
            "SiyecaoTV_v6.4.0_windows_x64-setup.exe",
            "SiyecaoTV_v6.4.0_linux_amd64.AppImage",
            "SiyecaoTV_v6.4.0_android.apk",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
        assert_eq!(pick_asset_for(&assets, "macos", "aarch64"), Some(0));
        assert_eq!(pick_asset_for(&assets, "macos", "x86_64"), Some(2));
        assert_eq!(pick_asset_for(&assets, "windows", "x86_64"), Some(4));
        assert_eq!(pick_asset_for(&assets, "linux", "x86_64"), Some(5));
        assert_eq!(pick_asset_for(&assets, "android", "aarch64"), Some(6));
    }

    #[test]
    fn multi_asset_notes_do_not_mismatch_sha256() {
        let h_win = "1111111111111111111111111111111111111111111111111111111111111111";
        let h_mac = "2222222222222222222222222222222222222222222222222222222222222222";
        let notes = format!(
            "SHA256:\n- SiyecaoTV_v6.4.0_windows_x64-setup.exe: {}\n- SiyecaoTV_v6.4.0_macos_x64.dmg: {}\n",
            h_win, h_mac
        );
        assert_eq!(find_sha256_for_asset(&notes, "SiyecaoTV_v6.4.0_macos_x64.dmg").as_deref(), Some(h_mac));
        // 若公告中未列出某个包名且存在多个哈希，不能拿其他平台的哈希张冠李戴
        assert_eq!(find_sha256_for_asset(&notes, "SiyecaoTV_v6.4.0_android.apk"), None);
        // 单一哈希文本仍允许回退
        assert_eq!(find_sha256_for_asset(h_win, "any.exe").as_deref(), Some(h_win));
    }

    #[tokio::test]
    async fn stream_download_verifies_sha256_and_enforces_max_bytes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let payload = b"hello-siyecao-stream-update-payload-123456";
        let expected_hash = sha256_hex(payload);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for _ in 0..3 {
                if let Ok((mut s, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                    let _ = s.write_all(payload).await;
                    let _ = s.shutdown().await;
                }
            }
        });

        let dir = std::env::temp_dir().join(format!("siyecao-upd-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let url = format!("http://127.0.0.1:{}/setup.exe", port);
        let dest = dir.join("setup.exe");

        let test_opts = http::Opts { timeout_secs: 30, allow_local_in_tests: true, ..Default::default() };

        // 1. 正常流式下载 + SHA256 校验通过
        assert!(stream_download_verified(&url, &dest, &expected_hash, 1024, test_opts.clone()).await.is_ok());
        assert_eq!(std::fs::read(&dest).unwrap().as_slice(), payload);

        // 2. 哈希不匹配必须拒绝且不落盘
        let bad_dest = dir.join("bad.exe");
        let wrong_hash = "0".repeat(64);
        assert!(stream_download_verified(&url, &bad_dest, &wrong_hash, 1024, test_opts.clone()).await.is_err());
        assert!(!bad_dest.exists());

        // 3. 超过体积上限必须拦截
        let big_dest = dir.join("big.exe");
        assert!(stream_download_verified(&url, &big_dest, &expected_hash, 10, test_opts).await.is_err());
        assert!(!big_dest.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
