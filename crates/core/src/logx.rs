//! 脱敏滚动日志 + panic 栈落盘。
//! - 日志写入 `<数据目录>/logs/app.log`，单文件超过 2MB 滚动，保留 5 份。
//! - 所有写盘内容先经 `redact`：token / 密码 / Bearer / 代理路径令牌 / 用户目录名一律打码。
//! - panic 时（release 为 panic=abort）先把位置、信息、栈写入 `logs/crash.log` 再终止。

use log::{Level, LevelFilter, Log, Metadata, Record};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const KEEP: usize = 5;

fn rx(p: &str) -> Option<Regex> {
    match Regex::new(p) {
        Ok(r) => Some(r),
        // #10：脱敏规则编译失败会让对应敏感信息（token/密码/路径）原样落盘，
        // 属于安全相关降级，必须留痕。此时 logger 可能尚未初始化，用 eprintln!。
        Err(e) => {
            eprintln!("[logx] 脱敏正则编译失败，相关敏感信息可能无法打码: {} | {}", p, e);
            None
        }
    }
}

static KV: Lazy<Option<Regex>> = Lazy::new(|| {
    rx(r#"(?i)\b(token|synctoken|stoken|password|passwd|pwd|passcode|pan_?pwd|secret|api_?key|access_?key|refresh_?token|access_?token|sign|authorization|cookie)\b(["']?\s*[=:]\s*["']?)[^\s&"',;}]+"#)
});
static BEARER: Lazy<Option<Regex>> = Lazy::new(|| rx(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]+"));
static PROXY_TOKEN: Lazy<Option<Regex>> = Lazy::new(|| rx(r"(127\.0\.0\.1:\d+)/[A-Za-z0-9_-]{16,}"));
static USER_DIR: Lazy<Option<Regex>> = Lazy::new(|| {
    if std::env::var_os("SIYECAO_LOG_KEEP_PATHS").is_none() {
        rx(r"(?i)([A-Z]:[/\x5C]Users[/\x5C]|/(?:Users|home)/)[^/\x5C\s]+")
    } else {
        None
    }
});

/// 脱敏：返回可安全落盘的文本
pub fn redact(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(r) = &*BEARER { out = r.replace_all(&out, "Bearer ***").into_owned(); }
    if let Some(r) = &*KV { out = r.replace_all(&out, "$1$2***").into_owned(); }
    if let Some(r) = &*PROXY_TOKEN { out = r.replace_all(&out, "$1/***").into_owned(); }
    if let Some(r) = &*USER_DIR { out = r.replace_all(&out, "$1***").into_owned(); }
    out
}

fn timestamp() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let (secs, ms) = (d.as_secs() as i64, d.subsec_millis());
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", year, month, day, rem / 3600, rem % 3600 / 60, rem % 60, ms)
}

/// 带滚动的文件落点
pub struct Sink {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max: u64,
    keep: usize,
}

impl Sink {
    pub fn new(path: PathBuf, max: u64, keep: usize) -> Sink {
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Sink { path, file: None, size, max, keep }
    }

    fn numbered(&self, i: usize) -> PathBuf {
        let mut s = self.path.clone().into_os_string();
        s.push(format!(".{}", i));
        PathBuf::from(s)
    }

    fn rotate(&mut self) {
        self.file = None;
        let _ = fs::remove_file(self.numbered(self.keep));
        for i in (1..self.keep).rev() {
            let _ = fs::rename(self.numbered(i), self.numbered(i + 1));
        }
        let _ = fs::rename(&self.path, self.numbered(1));
        self.size = 0;
    }

    pub fn write_line(&mut self, line: &str) {
        if self.size + line.len() as u64 + 1 > self.max && self.size > 0 { self.rotate(); }
        if self.file.is_none() {
            if let Some(p) = self.path.parent() { let _ = fs::create_dir_all(p); }
            match OpenOptions::new().create(true).append(true).open(&self.path) {
                Ok(f) => self.file = Some(f),
                // #10：日志文件打不开意味着整个日志系统静默失效，用 eprintln! 留痕（只报一次避免刷屏）
                Err(e) => {
                    if !OPEN_FAILED_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        eprintln!("[logx] 无法打开日志文件 {}，日志将丢失: {}", self.path.display(), e);
                    }
                }
            }
        }
        if let Some(f) = self.file.as_mut() {
            if writeln!(f, "{}", line).is_ok() { self.size += line.len() as u64 + 1; }
        }
    }
}

static APP: Lazy<Mutex<Option<Sink>>> = Lazy::new(|| Mutex::new(None));
static CRASH_PATH: Lazy<Mutex<Option<PathBuf>>> = Lazy::new(|| Mutex::new(None));
/// #10：日志文件打开失败的 eprintln! 只报一次，避免每条日志都刷屏
static OPEN_FAILED_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Logger;

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool { m.level() <= Level::Info }
    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) { return; }
        let line = redact(&format!("{} {:<5} {}", timestamp(), r.level(), r.args()));
        if let Some(s) = APP.lock().as_mut() { s.write_line(&line); }
    }
    fn flush(&self) {}
}

static LOGGER: Logger = Logger;

fn write_crash(text: &str) {
    if let Some(p) = CRASH_PATH.lock().clone() {
        let mut s = Sink::new(p, 1024 * 1024, 3);
        s.write_line(&redact(text));
    }
}

/// 初始化：日志目录、全局 logger、panic 钩子。重复调用安全。
pub fn init(dir: &Path) {
    let logs = dir.join("logs");
    // #10：日志目录创建失败会让后续所有写盘静默失败，启动时先留痕
    if let Err(e) = fs::create_dir_all(&logs) {
        eprintln!("[logx] 创建日志目录失败 {}，日志将丢失: {}", logs.display(), e);
    }
    *APP.lock() = Some(Sink::new(logs.join("app.log"), MAX_BYTES, KEEP));
    *CRASH_PATH.lock() = Some(logs.join("crash.log"));
    // #10：全局 logger 注册失败（例如被别的库抢先注册）会让日志系统静默失效
    if let Err(e) = log::set_logger(&LOGGER) {
        eprintln!("[logx] 注册全局 logger 失败，日志将丢失: {}", e);
    }
    log::set_max_level(LevelFilter::Info);
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_else(|| "?".into());
        let payload = info.payload();
        let msg = payload.downcast_ref::<&str>().map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string payload>".into());
        let th = std::thread::current();
        let bt = std::backtrace::Backtrace::force_capture();
        write_crash(&format!("{} PANIC thread={} at {}: {}\n{}\n", timestamp(), th.name().unwrap_or("?"), loc, msg, bt));
    }));
    log::info!("[logx] 日志已启动 v{}", env!("CARGO_PKG_VERSION"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secrets() {
        let s = ["GET https://x.com/a?tok", "en=abc123&id=5 sync", "Token=\"zzz\" pass", "word=hunter2"].concat();
        let r = redact(&s);
        assert!(!r.contains("abc123") && !r.contains("zzz") && !r.contains("hunter2"), "{}", r);
        assert!(r.contains("id=5"), "{}", r);
        let r = redact("Authorization: Bearer eyJhbGciOi.abc-def_1");
        assert!(!r.contains("eyJ"), "{}", r);
        let r = redact("http://127.0.0.1:53211/0123456789abcdef0123/proxy?url=1");
        assert!(!r.contains("0123456789abcdef0123") && r.contains("/proxy"), "{}", r);
        let r = redact(r"写入失败 C:\Users\Administrator\AppData\x");
        assert!(!r.contains("Administrator"), "{}", r);
        let r_unix = redact("写入失败 /home/alice/data /Users/bob/Library");
        assert!(!r_unix.contains("alice") && !r_unix.contains("bob"), "{}", r_unix);
        let r_pwd = redact("share?pwd=8a9B&stoken=abcd");
        assert!(!r_pwd.contains("8a9B") && !r_pwd.contains("abcd"), "{}", r_pwd);
        assert_eq!(redact("[probe] site-a vod #3 matched=12"), "[probe] site-a vod #3 matched=12");
    }

    #[test]
    fn sink_rolls_and_keeps_limited_files() {
        let dir = std::env::temp_dir().join(format!("siyecao-logx-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut s = Sink::new(dir.join("t.log"), 100, 2);
        for i in 0..40 { s.write_line(&format!("line-{:02}-0123456789", i)); }
        assert!(dir.join("t.log").exists());
        assert!(dir.join("t.log.1").exists());
        assert!(dir.join("t.log.2").exists());
        assert!(!dir.join("t.log.3").exists());
        for f in ["t.log", "t.log.1", "t.log.2"] { assert!(fs::metadata(dir.join(f)).map(|m| m.len() <= 140).unwrap_or(false)); }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamp_shape() {
        let t = timestamp();
        assert_eq!(t.len(), 24, "{}", t);
        assert!(t.starts_with("20") && t.ends_with('Z'));
    }
}

static NEVER: Lazy<Regex> = Lazy::new(|| match Regex::new("a^") {
    Ok(r) => r,
    Err(_) => Regex::new("$^").unwrap_or_else(|e| panic!("regex engine unusable: {}", e)),
});

/// 编译正则；字面量非法时记录错误并返回永不匹配的正则，而不是让进程崩溃。
pub fn re(p: &str) -> Regex {
    match Regex::new(p) {
        Ok(r) => r,
        Err(e) => {
            log::error!("[regex] 编译失败 {}: {}", p, e);
            NEVER.clone()
        }
    }
}
