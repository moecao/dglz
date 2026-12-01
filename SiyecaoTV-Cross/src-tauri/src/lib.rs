//! 跨平台 app 壳（极薄封装）。全部业务逻辑已迁入 siyecao_core，
//! 本壳只保留 tauri 入口、打包配置与多平台 bundle 绑定，通过 core 分发调用。
//! 修改业务逻辑只需在 crates/core 做一次，Windows / macOS / Linux / Android 全部同步生效。

use serde_json::Value;
use siyecao_core as core; // 通过 workspace member 依赖 crates/core
use tauri::Manager;

/// 统一 IPC 命令：channel 名与旧版 Electron ipcMain 保持一致，分派到 core::dispatch。
#[tauri::command]
async fn ipc(app: tauri::AppHandle, channel: String, args: Value) -> Result<Value, String> {
    core::dispatch(app, channel, args).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("cover", |_ctx, req, responder| {
            tauri::async_runtime::spawn(async move {
                responder.respond(core::serve_cover(req).await);
            });
        })
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            core::init_all(app.handle().clone(), dir);
            Ok(())
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![ipc])
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|_h, ev| {
                if let tauri::RunEvent::Exit = ev { core::shutdown(); }
            })
        })
        .unwrap_or_else(|e| log::error!("[main] 启动失败: {}", e));
}
