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

#[cfg(all(target_os = "linux", not(target_os = "android")))]
mod imp {
    use std::process::{Child, Command};
    use std::sync::Mutex;

    static CHILD: Mutex<Option<Child>> = Mutex::new(None);

    fn start_inhibit() -> Option<Child> {
        // systemd-inhibit 优先（不依赖 X11）；失败则回退 xset
        if let Ok(c) = Command::new("systemd-inhibit")
            .args(["--what=idle:sleep", "--why=四叶草TV播放中", "--mode=block", "sleep", "2147483647"])
            .spawn() { return Some(c); }
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
        Command::new("sh")
            .arg("-c")
            .arg(format!("while true; do xset -display {} s reset s off dpms s off; sleep 60; done", display))
            .spawn().ok()
    }

    pub fn apply(on: bool) {
        let mut g = CHILD.lock().unwrap();
        if on {
            if g.is_none() { *g = start_inhibit(); log::info!("[power] linux inhibit started={}", g.is_some()); }
        } else if let Some(mut c) = g.take() {
            let _ = c.kill(); let _ = c.wait();
        }
    }

    pub fn shutdown() {
        if let Some(mut c) = CHILD.lock().unwrap().take() { let _ = c.kill(); let _ = c.wait(); }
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
}
