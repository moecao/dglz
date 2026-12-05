//! 四叶草TV 业务逻辑核心库（全平台共享唯一副本）
//!
//! 平台差异（凭据存储 cred.rs、防息屏 power.rs、安装包 update.rs、设备标识 sync.rs、
//! 窗口子系统属性）在各自模块内用 #[cfg(target_os)] / #[cfg(windows)] 隔离。
//!
//! 两个 app 壳（build-win、SiyecaoTV-Cross）只保留 tauri 入口与打包配置，
//! 通过本库的 dispatch / init_all / serve_cover / shutdown 调用全部业务逻辑。
//! 修改本 crate 一次，Windows / macOS / Linux / Android 全部同步生效。

mod aggregate;
mod cache;
mod cms;
mod config;
mod cred;
mod cover;
mod danmaku;
mod detail;
mod douban;
mod http;
mod live;
mod logx;
mod magnet;
mod matching;
mod names;
mod pan;
mod parse;
mod power;
mod proxy;
mod search;
mod state;
mod subtitle;
mod sync;
mod update;
#[cfg(test)]
mod immunity_tests;

// Windows MSVC 单元测试可执行文件不经过 tauri-build，需通过链接器指令嵌入 Common-Controls v6 清单，
// 否则加载 comctl32.dll (TaskDialogIndirect) 时回退至 v5.82 触发 0xc0000139 异常退出。
#[cfg(all(test, target_os = "windows", target_env = "msvc"))]
#[used]
#[link_section = ".drectve"]
static TEST_COMCTL6_DIRECTIVE: [u8; 168] = *b" /MANIFESTDEPENDENCY:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\" ";

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::PathBuf;

static MINI_STATE: Lazy<Mutex<Option<Value>>> = Lazy::new(|| Mutex::new(None));

/// 统一 IPC 分派：channel 名与旧版 Electron ipcMain 保持一致。
/// 由 app 壳的 #[tauri::command] ipc 调用；未实现的 channel 返回 {ok:false}。
pub async fn dispatch(app: tauri::AppHandle, channel: String, args: Value) -> Result<Value, String> {
    let _ = args;
    match channel.as_str() {
        "proxy:base" => Ok(json!(proxy::base())),
        "state:get" => Ok(sync::ipc_state_get()),
        "state:set" => Ok(sync::ipc_state_set(&args)),
        "config:load" => Ok(config::ipc_load(&args).await),
        "config:mirrors" => Ok(config::ipc_mirrors()),
        "sites:list" => Ok(config::ipc_sites()),
        "sources:list" => Ok(config::ipc_sources_list()),
        "sources:save" => Ok(config::ipc_sources_save(&args).await),
        "sources:probe" => Ok(config::ipc_sources_probe(&args).await),
        "sources:cache-all" => Ok(config::ipc_sources_cache_all(&args).await),
        "sources:pick-dir" => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                use tauri_plugin_dialog::DialogExt;
                let app_handle = app.clone();
                let p = tokio::task::spawn_blocking(move || {
                    app_handle.dialog().file().set_title("选择本地 TVBox 源目录").blocking_pick_folder()
                })
                .await
                .map_err(|e| format!("目录选择器执行失败: {}", e))?;
                Ok(p.map(|f| json!(f.to_string())).unwrap_or(Value::Null))
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                Ok(Value::Null)
            }
        }
        "pan:cookies-get" => Ok(config::ipc_pan_cookies_get()),
        "pan:cookies-set" => Ok(config::ipc_pan_cookies_set(&args)),
        "pan:list" => Ok(pan::ipc_list(&args).await),
        "pan:search" => Ok(pan::ipc_search(&args).await),
        "pan:probe" => Ok(pan::ipc_probe_with_cookie(&args).await),
        "pan:list-share" => Ok(pan::ipc_list_share(&args).await),
        "pan:play-share" => Ok(pan::ipc_play_share(&args).await),
        "pan:open-login" => Ok(pan::ipc_open_login(&app, &args).await),
        "pan:capture-cookies" => Ok(pan::ipc_capture_cookies(&app, &args).await),
        "cms:home" => Ok(cms::ipc_home(&args).await),
        "cms:list" => Ok(cms::ipc_list(&args).await),
        "aggregate:home" => Ok(aggregate::ipc_home().await),
        "aggregate:quick-home" => Ok(aggregate::ipc_quick_home().await),
        "aggregate:list" => Ok(aggregate::ipc_list(&args).await),
        "douban:home" => Ok(douban::ipc_home().await),
        "douban:list" => Ok(douban::ipc_list(&args).await),
        "douban:resolve" => Ok(douban::ipc_resolve(&args).await),
        "detail:aggregate" => Ok(detail::ipc_aggregate(&app, &args).await),
        "detail:prefetch" => Ok(detail::ipc_prefetch(&app, &args)),
        "detail:actors" => Ok(detail::ipc_actors(&args).await),
        "detail:actor-works" => Ok(detail::ipc_actor_works(&args).await),
        "detail:photos" => Ok(detail::ipc_photos(&args).await),
        "cover:match" => Ok(pan::ipc_match_cover(&args).await),
        "cover:prewarm" => Ok(cover::ipc_prewarm(&args)),
        "resolve:parse" => Ok(parse::ipc_resolve(&args).await),
        "live:load" => Ok(live::ipc_load(&args).await),
        "live:probe-channels" => Ok(live::ipc_probe_channels(&app, &args).await),
        "danmaku:fetch" => Ok(danmaku::ipc_fetch(&args).await),
        "update:check" => Ok(update::check().await),
        "update:download" => Ok(update::download(&args).await),
        "update:install" => Ok(update::install()),
        "cache:start" => Ok(cache::start(&args).await),
        "cache:status" => Ok(cache::status(&args)),
        "cache:list" => Ok(cache::list()),
        "cache:remove" => Ok(cache::remove(&args)),
        "cache:play" => Ok(cache::play_url(&args)),
        "cache:find" => Ok(cache::find_ready(&args)),
        "cache:save" => Ok(cache::save(&app, &args).await),
        "cache:info" => Ok(cache::info()),
        "cache:clear" => Ok(cache::clear().await),
        "cache:open-dir" => Ok(cache::open_dir(&args)),
        "cache:set-dir" => Ok(cache::set_dir(&args).await),
        "cache:pick-dir" => Ok(cache::pick_dir(&app).await),
        "line:probe" => Ok(proxy::probe_lines(&args).await),
        "subtitle:search" => Ok(subtitle::ipc_search(&args).await),
        "magnet:search" => Ok(magnet::search(&app, &args).await),
        "magnet:hot-keywords" => Ok(magnet::hot_keywords().await),
        "magnet:play" => Ok(magnet::play(&args).await),
        "magnet:status" => Ok(magnet::status(&args)),
        "magnet:pause-stream" => Ok(magnet::pause_stream(&args).await),
        "magnet:add-download" => Ok(magnet::add_download(&args).await),
        "magnet:list-downloads" => Ok(magnet::list_downloads().await),
        "magnet:pause-download" => Ok(magnet::pause_download(&args).await),
        "magnet:resume-download" => Ok(magnet::resume_download(&args).await),
        "magnet:remove-download" => Ok(magnet::remove_download(&args).await),
        "magnet:play-download" => Ok(magnet::play_download(&args).await),
        "open:external" => {
            let u = args["url"].as_str().unwrap_or("");
            if u.starts_with("http://") || u.starts_with("https://") {
                if let Ok(parsed) = url::Url::parse(u) {
                    if parsed.username().is_empty() && parsed.password().is_none() {
                        if let Err(e) = tauri_plugin_opener::open_url(u, None::<&str>) {
                            log::error!("[open] 打开外部链接失败 {}: {}", u, e);
                        }
                    }
                }
            }
            Ok(Value::Null)
        }
        "config:pick-file" => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                use tauri_plugin_dialog::DialogExt;
                let app_handle = app.clone();
                let p = tokio::task::spawn_blocking(move || {
                    app_handle
                        .dialog()
                        .file()
                        .set_title("选择配置 JSON 文件")
                        .add_filter("JSON", &["json", "txt"])
                        .blocking_pick_file()
                })
                .await
                .map_err(|e| format!("文件选择器执行失败: {}", e))?;
                Ok(p.map(|f| json!(f.to_string())).unwrap_or(Value::Null))
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                Ok(Value::Null)
            }
        }
        "search:cancel" => Ok(search::cancel()),
        "search:all" => Ok(search::ipc_search_all(&app, &args).await),
        "player:mini-open" => Ok(mini_open(&app, &args)),
        "player:mini-state" => Ok(MINI_STATE.lock().clone().unwrap_or(Value::Null)),
        "player:mini-sync" => Ok(mini_sync(&app, &args)),
        "player:mini-close" => Ok(mini_close(&app)),
        other => match sync::ipc(other, &args).await {
            Some(v) => Ok(v),
            None => Ok(json!({ "ok": false, "error": format!("未实现: {}", other) })),
        },
    }
}

/// 应用启动初始化：由 app 壳的 .setup() 调用。
/// dir 由 app.path().app_data_dir() 取得，由平台层注入，core 不直接依赖 tauri 路径解析细节。
pub fn init_all(app: tauri::AppHandle, dir: PathBuf) {
    logx::init(&dir);
    state::init(dir);
    cover::init(state::cache_root_dir());
    proxy::start();
    sync::start(&app);
    magnet::warm_up();
    config::start_idle_source_caching();
    #[cfg(all(target_os = "linux", not(target_os = "android")))]
    gst_preflight(app);
}

/// Linux 启动自检：WebKitGTK 的 <video> 走系统 GStreamer 管线（AppImage 不自带插件），
/// 缺 autoaudiosink / hlsdemux / 解码器时播放管线静默起不来，
/// 表现为「点击播放后无限缓冲」且不触发 error 事件。这里启动时检测关键元素，
/// 缺失就发 gst:missing 事件给前端提示安装，避免用户只能盯着转圈。
/// 注意：检测放后台线程跑，每个 gst-inspect 调用约几十 ms，不阻塞启动。
#[cfg(all(target_os = "linux", not(target_os = "android")))]
fn gst_preflight(app: tauri::AppHandle) {
    use tauri::Emitter;
    const REQUIRED: [(&str, &str); 3] = [
        ("autoaudiosink", "音频输出 gst-plugins-good"),
        ("hlsdemux", "HLS/m3u8 播放 gst-plugins-bad"),
        ("avdec_h264", "H.264 解码 gst-libav"),
    ];
    std::thread::spawn(move || {
        let probe = |el: &str| {
            std::process::Command::new("gst-inspect-1.0")
                .arg(el)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        // gst-inspect-1.0 本身不存在（连基础 gstreamer 都没装）时三个探测全部失败，一并提示
        let missing: Vec<Value> = REQUIRED
            .iter()
            .filter(|(el, _)| !probe(el))
            .map(|(el, why)| json!({ "element": el, "why": why }))
            .collect();
        if !missing.is_empty() {
            log::warn!("[gst] 系统缺少 GStreamer 元素: {}", missing.iter().map(|m| m["element"].as_str().unwrap_or("?")).collect::<Vec<_>>().join(", "));
            let _ = app.emit(
                "gst:missing",
                json!({
                    "missing": missing,
                    "hint": "Arch: sudo pacman -S --needed gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav；Debian/Ubuntu: sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav；安装后需重启本应用"
                }),
            );
        }
    });
}

/// cover:// 协议请求处理：由 app 壳注册的异步 URI scheme 调用。
pub async fn serve_cover(req: tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    cover::serve(req).await
}

/// 应用退出清理：由 app 壳的 RunEvent::Exit 调用。
pub fn shutdown() {
    power::shutdown();
}

fn mini_open(app: &tauri::AppHandle, args: &Value) -> Value {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri::{Emitter, Manager};
        *MINI_STATE.lock() = Some(args.clone());
        if let Some(w) = app.get_webview_window("mini-player") {
            let _ = w.show();
            let _ = w.set_focus();
            let _ = w.emit("mini:load", args);
            return json!({ "ok": true });
        }
        match tauri::WebviewWindowBuilder::new(
            app,
            "mini-player",
            tauri::WebviewUrl::App("mini.html".into()),
        )
        .title("四叶草TV 小窗")
        .inner_size(440.0, 268.0)
        .min_inner_size(280.0, 170.0)
        .decorations(false)
        .always_on_top(true)
        .resizable(true)
        .skip_taskbar(true)
        .focused(true)
        .build()
        {
            Ok(_) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": format!("创建小窗失败: {}", e) }),
        }
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, args);
        json!({ "ok": false, "error": "移动端不支持桌面独立小窗" })
    }
}

fn mini_sync(app: &tauri::AppHandle, args: &Value) -> Value {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri::{Emitter, Manager};
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.emit("mini:sync", args);
            if args["restore"].as_bool() == Some(true) {
                let _ = main.unminimize();
                let _ = main.show();
                let _ = main.set_focus();
            }
        }
        if args["restore"].as_bool() == Some(true) || args["closed"].as_bool() == Some(true) {
            if let Some(w) = app.get_webview_window("mini-player") {
                let _ = w.close();
            }
        }
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _ = (app, args);
    json!({ "ok": true })
}

fn mini_close(app: &tauri::AppHandle) -> Value {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri::Manager;
        if let Some(w) = app.get_webview_window("mini-player") {
            let _ = w.close();
        }
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _ = app;
    json!({ "ok": true })
}
