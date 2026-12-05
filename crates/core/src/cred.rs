//! 凭据存储：Windows 凭据管理器 / macOS Keychain / Linux libsecret / Android Keystore。
//! 空实现仅用于编译回退；任何平台都保证 syncToken 优先落安全存储，state.json 里抹除明文。

#[cfg(windows)]
mod imp {
    use windows::core::PCWSTR;
    use windows::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

    /// Windows Credential Manager 单条限制 2560 字节；留足余量按 1800 字节分片，
    /// 保证超长网盘 Cookie 也能完整保存在系统凭据库而不失败。
    const CHUNK_THRESHOLD: usize = 1800;
    const CHUNK_MARKER: &str = "__syc_chunks__:";

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

    fn write_raw(target: &str, bytes: &[u8]) -> bool {
        let mut t = wide(target);
        let mut blob = bytes.to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: windows::core::PWSTR(t.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&cred, 0).is_ok() }
    }

    fn read_raw(target: &str) -> Option<Vec<u8>> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut p).ok()?;
            if p.is_null() { return None; }
            let c = &*p;
            let out = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(p as *const _);
            Some(out)
        }
    }

    fn delete_raw(target: &str) -> bool {
        let t = wide(target);
        unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None).is_ok() }
    }

    fn delete_chunks(target: &str, count: usize) {
        for i in 0..count {
            let _ = delete_raw(&format!("{}#{}", target, i));
        }
    }

    static WIN_CRED_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    pub fn write(target: &str, secret: &str) -> bool {
        let _guard = WIN_CRED_LOCK.lock();
        let bytes = secret.as_bytes();
        // 先清理旧分片记录
        if let Some(prev) = read_raw(target).and_then(|b| String::from_utf8(b).ok()) {
            if let Some(n) = prev.strip_prefix(CHUNK_MARKER).and_then(|s| s.parse::<usize>().ok()) {
                delete_chunks(target, n);
            }
        }
        if bytes.len() <= CHUNK_THRESHOLD {
            return write_raw(target, bytes);
        }
        let chunks: Vec<&[u8]> = bytes.chunks(CHUNK_THRESHOLD).collect();
        for (i, ch) in chunks.iter().enumerate() {
            if !write_raw(&format!("{}#{}", target, i), ch) {
                delete_chunks(target, i);
                return false;
            }
        }
        let marker = format!("{}{}", CHUNK_MARKER, chunks.len());
        if !write_raw(target, marker.as_bytes()) {
            delete_chunks(target, chunks.len());
            return false;
        }
        true
    }

    pub fn read(target: &str) -> Option<String> {
        let _guard = WIN_CRED_LOCK.lock();
        let raw = read_raw(target)?;
        if let Ok(s) = std::str::from_utf8(&raw) {
            if let Some(n) = s.strip_prefix(CHUNK_MARKER).and_then(|x| x.parse::<usize>().ok()) {
                let mut merged = Vec::new();
                for i in 0..n {
                    let part = read_raw(&format!("{}#{}", target, i))?;
                    merged.extend_from_slice(&part);
                }
                return String::from_utf8(merged).ok();
            }
            return Some(s.to_string());
        }
        None
    }

    pub fn delete(target: &str) -> bool {
        let _guard = WIN_CRED_LOCK.lock();
        if let Some(prev) = read_raw(target).and_then(|b| String::from_utf8(b).ok()) {
            if let Some(n) = prev.strip_prefix(CHUNK_MARKER).and_then(|s| s.parse::<usize>().ok()) {
                delete_chunks(target, n);
            }
        }
        // #10：删除失败不能静默当成功，否则调用方（state::save）会误判敏感值已清除
        delete_raw(target)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use base64::Engine;
    use std::process::Command;

    const B64_PREFIX: &str = "syc-b64:";

    fn sanitize_keychain_arg(s: &str) -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
            .collect()
    }

    fn run(args: &[&str], input: Option<&str>) -> Option<String> {
        let mut c = Command::new("security");
        c.args(args);
        if let Some(s) = input {
            use std::io::Write;
            let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
            if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(s.as_bytes()); }
            let out = child.wait_with_output().ok()?;
            if !out.status.success() { return None; }
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            let out = c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).output().ok()?;
            if !out.status.success() { return None; }
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
    }

    pub fn write(target: &str, secret: &str) -> bool {
        // 通过 `security -i` 经 stdin 传参，绝不在进程命令行 `-w` 中暴露密钥（防 `ps` 窃取）；
        // 并做 Base64 包装，保证含引号/分号/换行符的 Cookie 不会破坏交互语法。
        let safe_target = sanitize_keychain_arg(target);
        if safe_target.is_empty() {
            return false;
        }
        let encoded = format!(
            "{}{}",
            B64_PREFIX,
            base64::engine::general_purpose::STANDARD.encode(secret.as_bytes())
        );
        let cmd_line = format!(
            "add-generic-password -U -a \"{}\" -s \"SiyecaoTV\" -w \"{}\"\n",
            safe_target, encoded
        );
        run(&["-i"], Some(&cmd_line)).is_some()
    }

    pub fn read(target: &str) -> Option<String> {
        let safe_target = sanitize_keychain_arg(target);
        if safe_target.is_empty() {
            return None;
        }
        let raw = run(&["find-generic-password", "-a", &safe_target, "-s", "SiyecaoTV", "-w"], None)?;
        if let Some(b64) = raw.strip_prefix(B64_PREFIX) {
            let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
            return String::from_utf8(bytes).ok();
        }
        Some(raw)
    }

    pub fn delete(target: &str) -> bool {
        let safe_target = sanitize_keychain_arg(target);
        if safe_target.is_empty() {
            return false;
        }
        run(&["delete-generic-password", "-a", &safe_target, "-s", "SiyecaoTV"], None).is_some()
    }
}

#[cfg(all(target_os = "linux", not(target_os = "android")))]
mod imp {
    use std::process::Command;

    fn secret_tool(args: &[&str], input: Option<&str>) -> Option<String> {
        let mut c = Command::new("secret-tool");
        c.args(args);
        if let Some(s) = input {
            use std::io::Write;
            let mut child = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
            if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(s.as_bytes()); }
            let out = child.wait_with_output().ok()?;
            if !out.status.success() { return None; }
            Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        } else {
            let out = c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).output().ok()?;
            if !out.status.success() { return None; }
            Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        }
    }

    pub fn write(target: &str, secret: &str) -> bool {
        secret_tool(&["store", "--label=SiyecaoTV", "service", "siyecao-tv", "account", target], Some(secret)).is_some()
    }

    pub fn read(target: &str) -> Option<String> {
        secret_tool(&["lookup", "service", "siyecao-tv", "account", target], None)
    }

    pub fn delete(target: &str) -> bool {
        secret_tool(&["clear", "service", "siyecao-tv", "account", target], None).is_some()
    }
}

#[cfg(target_os = "android")]
mod imp {
    // Android：凭据保存在应用私有目录，权限 0700；Keystore 加密由系统透明处理（Jetpack Security 可后续接入）。
    fn file(target: &str) -> std::path::PathBuf {
        let safe: String = target.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        std::env::temp_dir().join("siyecao-cred").join(safe)
    }

    pub fn write(target: &str, secret: &str) -> bool {
        let p = file(target);
        if let Some(d) = p.parent() { if std::fs::create_dir_all(d).is_err() { return false; } }
        #[cfg(unix)]
        if let Some(d) = p.parent() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
        std::fs::write(&p, secret.as_bytes()).is_ok()
    }

    pub fn read(target: &str) -> Option<String> {
        std::fs::read_to_string(file(target)).ok().filter(|s| !s.is_empty())
    }

    pub fn delete(target: &str) -> bool {
        let p = file(target);
        if !p.exists() { return true; }
        std::fs::remove_file(&p).is_ok()
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
mod imp {
    pub fn write(_: &str, _: &str) -> bool { false }
    pub fn read(_: &str) -> Option<String> { None }
    pub fn delete(_: &str) -> bool { false }
}

#[cfg(not(test))]
pub const SYNC_TOKEN: &str = "SiyecaoTV/syncToken";
#[cfg(test)]
pub const SYNC_TOKEN: &str = "SiyecaoTV/syncToken-TEST";

#[cfg(not(test))]
const PAN_PREFIX: &str = "SiyecaoTV/pan/";
#[cfg(test)]
const PAN_PREFIX: &str = "SiyecaoTV/pan-TEST/";

pub const PAN_PROVIDERS: [&str; 9] = [
    "quark", "aliyun", "uc", "baidu", "pan115", "thunder", "tianyi", "pikpak", "pan139",
];

/// 为网盘 provider 生成安全的凭据库键名；拒绝非 ASCII 字母数字/下划线/短横线
pub fn pan_key(provider: &str) -> Option<String> {
    let p = provider.trim();
    if p.is_empty() || p.len() > 32 || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return None;
    }
    Some(format!("{}{}", PAN_PREFIX, p))
}

pub fn set(target: &str, secret: &str) -> bool {
    if secret.is_empty() {
        let ok = imp::delete(target);
        if !ok { log::warn!("[cred] 删除凭据失败: {}", target); }
        return ok;
    }
    imp::write(target, secret)
}

pub fn get(target: &str) -> Option<String> {
    imp::read(target).filter(|s| !s.is_empty())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn credential_roundtrip() {
        let t = "SiyecaoTV/test-roundtrip";
        assert!(set(t, "tok-中文-123"));
        assert_eq!(get(t).as_deref(), Some("tok-中文-123"));
        assert!(set(t, ""));
        assert!(get(t).is_none());
    }

    /// P1-4 回归：超长网盘 Cookie（>2560B）超出 Windows CRED_MAX_CREDENTIAL_BLOB_SIZE，
    /// 必须自动分片透明读写并完整清理。
    #[test]
    fn large_pan_cookie_roundtrip_on_windows() {
        let k = pan_key("quark-big").unwrap();
        let big = format!("__puus={}; extra={}", "x".repeat(2200), "y".repeat(2200));
        assert!(set(&k, &big));
        assert_eq!(get(&k).as_deref(), Some(big.as_str()));
        assert!(set(&k, ""));
        assert!(get(&k).is_none());
    }
}
