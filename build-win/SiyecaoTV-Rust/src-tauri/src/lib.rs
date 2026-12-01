mod aggregate;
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
mod matching;
mod names;
mod parse;
mod power;
mod proxy;
mod search;
mod state;
mod sync;
mod update;
#[cfg(test)]
mod immunity_tests;

use serde_json::{json, Value};
use tauri::Manager;

/// 统一 IPC 入口：channel 名与旧版 Electron ipcMain 保持一致。
/// 各业务模块逐步迁入，未实现的 channel 返回 {ok:false}。
#[tauri::command]
async fn ipc(app: tauri::AppHandle, channel: String, args: Value) -> Result<Value, String> {
    let _ = args;
    match channel.as_str() {
        "proxy:base" => Ok(json!(proxy::base())),
        "state:get" => Ok(sync::ipc_state_get()),
        "state:set" => Ok(sync::ipc_state_set(&args)),
        "config:load" => Ok(config::ipc_load(&args).await),
        "config:mirrors" => Ok(config::ipc_mirrors()),
        "sites:list" => Ok(config::ipc_sites()),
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
        "resolve:parse" => Ok(parse::ipc_resolve(&args).await),
        "live:load" => Ok(live::ipc_load(&args).await),
        "danmaku:fetch" => Ok(danmaku::ipc_fetch(&args).await),
        "update:check" => Ok(update::check().await),
        "update:download" => Ok(update::download(&args).await),
        "update:install" => Ok(update::install()),
        "open:external" => {
            let u = args["url"].as_str().unwrap_or("");
            if u.starts_with("http://") || u.starts_with("https://") {
                // #10：打开外部链接失败此前被静默吞掉；保留原返回形状（Null）以免影响前端契约，仅留痕
                if let Err(e) = tauri_plugin_opener::open_url(u, None::<&str>) {
                    log::error!("[open] 打开外部链接失败 {}: {}", u, e);
                }
            }
            Ok(Value::Null)
        }
        "config:pick-file" => {
            use tauri_plugin_dialog::DialogExt;
            let p = app.dialog().file().set_title("选择配置 JSON 文件").add_filter("JSON", &["json", "txt"]).blocking_pick_file();
            Ok(p.map(|f| json!(f.to_string())).unwrap_or(Value::Null))
        }
        "search:cancel" => Ok(search::cancel()),
        "search:all" => Ok(search::ipc_search_all(&app, &args).await),
        other => match sync::ipc(other, &args).await {
            Some(v) => Ok(v),
            None => Ok(json!({ "ok": false, "error": format!("未实现: {}", other) })),
        },
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("cover", |_ctx, req, responder| {
            tauri::async_runtime::spawn(async move {
                responder.respond(cover::serve(req).await);
            });
        })
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            logx::init(&dir);
            cover::init(dir.clone());
            state::init(dir);
            proxy::start();
            sync::start(app.handle());
            Ok(())
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![ipc])
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|_h, ev| {
                if let tauri::RunEvent::Exit = ev { power::shutdown(); }
            })
        })
        .unwrap_or_else(|e| log::error!("[main] 启动失败: {}", e));
}
