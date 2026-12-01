//! Windows 凭据管理器封装：syncToken 等敏感值不再明文落在 state.json。
//! 非 Windows 平台为空实现（仅用于编译与测试）。

#[cfg(windows)]
mod imp {
    use windows::core::PCWSTR;
    use windows::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn write(target: &str, secret: &str) -> bool {
        let mut t = wide(target);
        let mut blob = secret.as_bytes().to_vec();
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

    pub fn read(target: &str) -> Option<String> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut p).ok()?;
            if p.is_null() { return None; }
            let c = &*p;
            let out = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Some(String::new())
            } else {
                let b = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
                String::from_utf8(b.to_vec()).ok()
            };
            CredFree(p as *const _);
            out
        }
    }

    pub fn delete(target: &str) -> bool {
        let t = wide(target);
        // #10：删除失败不能静默当成功，否则调用方会误判敏感值已清除
        unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None).is_ok() }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn write(_: &str, _: &str) -> bool { false }
    pub fn read(_: &str) -> Option<String> { None }
    pub fn delete(_: &str) -> bool { false }
}

#[cfg(not(test))]
pub const SYNC_TOKEN: &str = "SiyecaoTV/syncToken";
/// 测试使用独立条目，绝不触碰用户真实令牌
#[cfg(test)]
pub const SYNC_TOKEN: &str = "SiyecaoTV/syncToken-TEST";

/// 写入；空串等于删除。返回是否成功落入凭据库（删除时返回删除是否成功）。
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
}
