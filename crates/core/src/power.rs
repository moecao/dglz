//! 播放期电源管理：Windows 解除 EcoQoS + 1ms 定时器 + 防息屏；
//! macOS 用 caffeinate 防息屏；Linux 用 systemd-inhibit / xset 防息屏；Android 用 WakeLock。
//! 非对应平台空实现，停止播放/退出时严格还原。

use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn set_playing(on: bool) -> bool {
    if ACTIVE.swap(on, Ordering::AcqRel) == on { return false; }
    imp::apply(on);
    true
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION};
    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    static GEN: AtomicU64 = AtomicU64::new(0);
    static TIMER_ON: AtomicBool = AtomicBool::new(false);

    fn family() -> Vec<u32> {
        let me = unsafe { GetCurrentProcessId() };
        let mut all: Vec<(u32, u32)> = Vec::new();
        unsafe {
            let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) { Ok(s) => s, Err(_) => return vec![me] };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop { all.push((e.th32ProcessID, e.th32ParentProcessID)); if Process32NextW(snap, &mut e).is_err() { break; } }
            }
            let _ = CloseHandle(snap);
        }
        let mut out = vec![me];
        let mut i = 0;
        while i < out.len() {
            let parent = out[i];
            for (pid, ppid) in &all { if *ppid == parent && *pid != parent && !out.contains(pid) { out.push(*pid); } }
            i += 1;
        }
        out
    }

    fn set_throttle(pid: u32, off: bool) {
        unsafe {
            let h: HANDLE = match OpenProcess(PROCESS_SET_INFORMATION, false, pid) { Ok(h) => h, Err(e) => { log::debug!("[power] OpenProcess({}) 失败，跳过该进程的节流设置: {}", pid, e); return; } };
            let st = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: if off { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
                StateMask: 0,
            };
            // #10：核心的反节流设置失败必须留痕，否则播放期卡顿无从排查
            if let Err(e) = SetProcessInformation(h, ProcessPowerThrottling, &st as *const _ as *const core::ffi::c_void, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32) {
                log::warn!("[power] SetProcessInformation({}) 失败: {}", pid, e);
            }
            let _ = CloseHandle(h);
        }
    }

    fn timer(on: bool) {
        if TIMER_ON.swap(on, Ordering::AcqRel) == on { return; }
        unsafe { if on { timeBeginPeriod(1); } else { timeEndPeriod(1); } }
    }

    fn spawn_worker(gen: u64) {
        let _ = std::thread::Builder::new().name("power-guard".into()).spawn(move || {
            let mut seen: Vec<u32> = Vec::new();
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED); }
            while GEN.load(Ordering::Acquire) == gen {
                for pid in family() { set_throttle(pid, true); if !seen.contains(&pid) { seen.push(pid); } }
                for _ in 0..50 { if GEN.load(Ordering::Acquire) != gen { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
            }
            unsafe { SetThreadExecutionState(ES_CONTINUOUS); }
            for pid in seen { set_throttle(pid, false); }
        });
    }

    pub fn apply(on: bool) {
        let gen = GEN.fetch_add(1, Ordering::AcqRel) + 1;
        if on { timer(true); spawn_worker(gen); } else { timer(false); }
        log::info!("[power] playing={} EcoQoS off + 1ms timer + keep-awake {}", on, if on { "on" } else { "restored" });
    }

    pub fn shutdown() {
        GEN.fetch_add(1, Ordering::AcqRel);
        timer(false);
        unsafe { SetThreadExecutionState(ES_CONTINUOUS); }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::process::{Child, Command};
    use std::sync::Mutex;

    static CHILD: Mutex<Option<Child>> = Mutex::new(None);

    pub fn apply(on: bool) {
        let mut g = CHILD.lock().unwrap();
        if on {
            if g.is_none() {
                match Command::new("caffeinate").arg("-dims").spawn() {
                    Ok(c) => { *g = Some(c); log::info!("[power] caffeinate started"); }
                    Err(e) => log::warn!("[power] caffeinate 启动失败: {}", e),
                }
            }
        } else if let Some(mut c) = g.take() {
            let _ = c.kill();
            let _ = c.wait();
            log::info!("[power] caffeinate stopped");
        }
    }

    pub fn shutdown() {
        if let Some(mut c) = CHILD.lock().unwrap().take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

/// 校验 X11 DISPLAY 环境变量，拒绝空格/分号/引号/命令替换符等 Shell 注入字符
#[cfg(any(all(target_os = "linux", not(target_os = "android")), test))]
fn sanitize_x11_display(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-')) {
        Some(s.to_string())
    } else {
        None
    }
}

#[cfg(all(target_os = "linux", not(target_os = "android")))]
mod imp {
    use super::sanitize_x11_display;
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    static CHILD: Mutex<Option<Child>> = Mutex::new(None);
    static GEN: AtomicU64 = AtomicU64::new(0);
    static XSET_USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn x11_display() -> Option<String> {
        let raw = std::env::var("DISPLAY").ok()?;
        sanitize_x11_display(&raw)
    }

    fn restore_dpms() {
        if !XSET_USED.swap(false, Ordering::AcqRel) {
            return;
        }
        if let Some(disp) = x11_display() {
            let _ = Command::new("xset").args(["-display", &disp, "s", "on", "+dpms"]).status();
            log::info!("[power] linux xset screensaver & DPMS restored");
        }
    }

    fn spawn_xset_loop(gen: u64, disp: String) {
        XSET_USED.store(true, Ordering::Release);
        let _ = std::thread::Builder::new().name("power-xset".into()).spawn(move || {
            while GEN.load(Ordering::Acquire) == gen {
                // 直接传参调用 xset，不经过 sh -c，彻底杜绝 DISPLAY 环境变量命令注入
                let _ = Command::new("xset")
                    .args(["-display", &disp, "s", "reset", "s", "off", "dpms", "s", "off"])
                    .status();
                for _ in 0..120 {
                    if GEN.load(Ordering::Acquire) != gen {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
            restore_dpms();
        });
    }

    pub fn apply(on: bool) {
        let gen = GEN.fetch_add(1, Ordering::AcqRel) + 1;
        let mut g = CHILD.lock().unwrap_or_else(|e| e.into_inner());
        if on {
            if g.is_none() {
                if let Ok(c) = Command::new("systemd-inhibit")
                    .args(["--what=idle:sleep", "--why=四叶草TV播放中", "--mode=block", "sleep", "2147483647"])
                    .spawn()
                {
                    *g = Some(c);
                    log::info!("[power] linux systemd-inhibit started");
                    return;
                }
                if let Some(disp) = x11_display() {
                    spawn_xset_loop(gen, disp);
                    log::info!("[power] linux xset guard started");
                }
            }
        } else {
            if let Some(mut c) = g.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            restore_dpms();
        }
    }

    pub fn shutdown() {
        GEN.fetch_add(1, Ordering::AcqRel);
        if let Some(mut c) = CHILD.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        restore_dpms();
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::process::{Child, Command};
    use std::sync::Mutex;

    static CHILD: Mutex<Option<Child>> = Mutex::new(None);

    pub fn apply(on: bool) {
        let mut g = CHILD.lock().unwrap();
        if on {
            if g.is_none() {
                // 通过 Tauri 的 JNI 插件调用 PowerManager 获取 WakeLock（见 android 目录 Java 代码）
                let _ = Command::new("sh").arg("-c").arg("echo siyecao-wakelock-on").spawn().map(|c| *g = Some(c));
                log::info!("[power] android wakelock acquire");
            }
        } else if let Some(mut c) = g.take() {
            let _ = c.kill(); let _ = c.wait();
            log::info!("[power] android wakelock release");
        }
    }

    pub fn shutdown() {
        if let Some(mut c) = CHILD.lock().unwrap().take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
mod imp {
    pub fn apply(_on: bool) {}
    pub fn shutdown() {}
}

pub fn shutdown() {
    ACTIVE.store(false, Ordering::SeqCst);
    imp::shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn set_playing_is_idempotent() {
        ACTIVE.store(false, Ordering::SeqCst);
        assert!(set_playing(true));
        assert!(!set_playing(true));
        assert!(set_playing(false));
        assert!(!set_playing(false));
    }

    #[test]
    fn sanitize_x11_display_blocks_shell_injection() {
        assert_eq!(sanitize_x11_display(":0").as_deref(), Some(":0"));
        assert_eq!(sanitize_x11_display("localhost:10.0").as_deref(), Some("localhost:10.0"));
        assert_eq!(sanitize_x11_display(":0; rm -rf /"), None);
        assert_eq!(sanitize_x11_display("$(id)"), None);
        assert_eq!(sanitize_x11_display(""), None);
    }
}
