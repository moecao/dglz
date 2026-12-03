# 四叶草TV（SiyecaoTV）开发指引

请严格遵守根目录 `AGENTS.md` 中的目录划分与编译约束：

1. **现行唯一核心 Rust 代码**：`crates/core/`
2. **现行跨平台主工程与前端**：`SiyecaoTV-Cross/`（修改 `ui/` 时同步 `build-win/SiyecaoTV-Rust/ui/`）
3. **禁止修改或当成现行代码的旧目录**：`build-win/SiyecaoTV-Win/`、`build-win/archive/`、`build-mac/`、`build-tv/`、`.qw-backups/`、`.alma-snapshots/`
4. **Windows 编译**：设置 `$env:CARGO_TARGET_DIR = "$env:TEMP\siyecao-check-target"` 后再跑 `cargo check -p siyecao-tv`。
5. **Android / Linux 约束**：禁止引入 `openssl-sys`，保持纯 Rust TLS（`rust-tls` / `rustls-tls`）。
