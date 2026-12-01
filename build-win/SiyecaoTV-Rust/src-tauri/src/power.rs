//! 播放期 Windows 调度：解除 EcoQoS（电源节流）并开启 1ms 系统定时器。
//! 作用范围：本进程 + 其所有后代进程（含 msedgewebview2.exe）。停止播放即还原。
//! 非 Windows 平台为空实现。

use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// 播放状态变化时调用；重复调用幂等。返回是否发生了状态切换。
pub fn set_playing(on: bool) -> bool {
    if ACTIVE.swap(on, Ordering::AcqRel) == on {
        return false;
    }
    imp::apply(on);
    true
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION,
    };

    /// 本进程及所有后代进程的 pid
    fn family() -> Vec<u32> {
        let me = unsafe { GetCurrentProcessId() };
        let mut all: Vec<(u32, u32)> = Vec::new();
        unsafe {
            let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) { Ok(s) => s, Err(_) => return vec![me] };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    all.push((e.th32ProcessID, e.th32ParentProcessID));
                    if Process32NextW(snap, &mut e).is_err() { break; }
                }
            }
            let _ = CloseHandle(snap);
        }
        let mut out = vec![me];
        let mut i = 0;
        while i < out.len() {
            let parent = out[i];
            for (pid, ppid) in &all {
                if *ppid == parent && *pid != parent && !out.contains(pid) { out.push(*pid); }
            }
            i += 1;
        }
        out
    }

    fn set_throttle(pid: u32, off: bool) {
        unsafe {
            let h: HANDLE = match OpenProcess(PROCESS_SET_INFORMATION, false, pid) {
                Ok(h) => h,
                Err(e) => { log::debug!("[power] OpenProcess({}) 失败，跳过该进程的节流设置: {}", pid, e); return; }
            };
            // off=true：显式声明「不要节流」；off=false：ControlMask=0 交还系统自动管理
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

    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};

    static GEN: AtomicU64 = AtomicU64::new(0);
    static TIMER_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn timer(on: bool) {
        // 严格成对：只在状态变化时调用
        if TIMER_ON.swap(on, Ordering::AcqRel) == on { return; }
        unsafe { if on { timeBeginPeriod(1); } else { timeEndPeriod(1); } }
    }

    /// 播放期守护线程：持有防息屏状态（SetThreadExecutionState 按线程生效，所以必须由同一线程持有），
    /// 并每 5 秒重新枚举进程树，覆盖播放中途新起的 msedgewebview2.exe。
    fn spawn_worker(gen: u64) {
        let _ = std::thread::Builder::new().name("power-guard".into()).spawn(move || {
            let mut seen: Vec<u32> = Vec::new();
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED); }
            while GEN.load(Ordering::Acquire) == gen {
                for pid in family() { set_throttle(pid, true); if !seen.contains(&pid) { seen.push(pid); } }
                for _ in 0..50 {
                    if GEN.load(Ordering::Acquire) != gen { break; }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            unsafe { SetThreadExecutionState(ES_CONTINUOUS); }
            for pid in seen { set_throttle(pid, false); }
        });
    }

    pub fn apply(on: bool) {
        let gen = GEN.fetch_add(1, Ordering::AcqRel) + 1;
        if on {
            timer(true);
            spawn_worker(gen);
        } else {
            timer(false); // 守护线程见到代数变化后自行恢复防息屏与节流
        }
        log::info!("[power] playing={} EcoQoS off + 1ms timer + keep-awake {}", on, if on { "on" } else { "restored" });
    }

    /// 退出兜底：无论播放状态，保证定时器与防息屏被释放
    pub fn shutdown() {
        GEN.fetch_add(1, Ordering::AcqRel);
        timer(false);
        unsafe { SetThreadExecutionState(ES_CONTINUOUS); }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn apply(_on: bool) {}
    pub fn shutdown() {}
}

/// 应用退出时调用，保证 timeEndPeriod / 防息屏被释放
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
