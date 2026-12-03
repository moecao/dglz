# 四叶草TV（SiyecaoTV）Agent 开发规范

## 1. 唯一现行源码目录（只改这里）

- **`crates/core/`**：全平台共享的唯一 Rust 核心业务逻辑库（Windows / macOS / Linux / Android 全部共用）。所有后端逻辑、代理、缓存、磁力/P2P、播放解析、搜索聚合等修改都在此完成。
- **`SiyecaoTV-Cross/`**：当前唯一跨平台主工程与 CI/CD（`.github/workflows/release.yml`）打包目标：
  - `SiyecaoTV-Cross/src-tauri/`：Tauri v2 极薄入口壳（依赖 `crates/core`）
  - `SiyecaoTV-Cross/ui/`：现行前端页面与脚本
  - `SiyecaoTV-Cross/android-overlay/`：Android 定制覆盖文件（`AndroidManifest.xml`、`styles.xml`、`MainActivity.kt`）
- **`build-win/SiyecaoTV-Rust/`**：仅用于 Windows 本地快速构建的 Tauri 壳，同样依赖 `crates/core`。若修改前端 `SiyecaoTV-Cross/ui/`，需同步更新 `build-win/SiyecaoTV-Rust/ui/`。

## 2. 历史遗留与备份目录（禁止参考、禁止修改）

以下目录均为历史版本或旧快照，**不是现行代码**，搜索与开发时必须忽略：
- `build-win/SiyecaoTV-Win/`（已废弃的旧版 Electron/JS 实现）
- `build-win/archive/`、`build-win/.qw-backups/`、`build-win/.git_bak_hktv/`
- `build-mac/`、`build-tv/`
- `.qw-backups/`、`.alma-snapshots/`

## 3. 编译与跨平台约束（避免引入编译错误）

- **Windows 本地检查/编译**：由于仓库内 `target/` 可能被杀毒软件锁定（`os error 5`），执行 `cargo check` / `cargo build` 时务必指定外部 target 目录，例如：
  - PowerShell：`$env:CARGO_TARGET_DIR = "$env:TEMP\siyecao-check-target"`
- **Android 交叉编译约束**：禁止引入依赖系统 OpenSSL（`openssl-sys`）的 crate 或默认特性；`reqwest`、`librqbit` 等必须保持 `default-features = false` 并启用纯 Rust TLS（`rustls-tls` / `rust-tls`）。
- **Linux AppImage 约束**：保持 `SiyecaoTV-Cross/src-tauri/tauri.conf.json` 中 `bundle.linux.appimage.bundleMediaFramework: true`，不要移除 GStreamer 依赖。
- **修改后必做验证**：
  1. `cargo check -p siyecao-tv`
  2. `node --check SiyecaoTV-Cross/ui/app.js` 与 `node --check build-win/SiyecaoTV-Rust/ui/app.js`
