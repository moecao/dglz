# 四叶草TV（SiyecaoTV）自主技术决策记录（DECISIONS）

本文件记录全自主开发过程中所有关键架构、安全、兼容性与取舍决策。决策优先级准则：
① `CLAUDE.md` / `AGENTS.md` / `spec.md` / `tasks.md` 与审计结论 → ② 安全与数据不丢失 → ③ 可回滚、影响面小 → ④ 四平台一致 → ⑤ 用户可感知价值最大。

---

## D-001：Windows 下 `siyecao-core` 单元测试 `0xc0000139` 根因与修复方案
- **问题**：直接运行 `cargo test -p siyecao-core` 时，测试可执行文件在启动阶段立即以 `0xc0000139 (STATUS_ENTRYPOINT_NOT_FOUND)` 异常退出。
- **选项**：
  1. 每次跑测试前手动用 `mt.exe` 向生成的测试 `.exe` 注入清单；
  2. 在 `crates/core/src/lib.rs` 中针对 `#[cfg(all(test, target_os = "windows", target_env = "msvc"))]` 通过 PE `.drectve` 段写入 `/MANIFESTDEPENDENCY` 嵌入 `Microsoft.Windows.Common-Controls` v6.0.0.0 SxS 清单。
- **选择**：选项 2。
- **理由**：`Cargo` 的 `build.rs` 不支持对纯 `[lib]` 的单元测试目标发出 `rustc-link-arg-tests`，而 `.drectve` 链接器指令仅在 `#[cfg(test)]` 编译测试目标时生效，零编译器/链接器警告、不影响正式库编译产物，让 `cargo test -p siyecao-core` 直接原生运行。

## D-002：工程统一版本号真源确定
- **问题**：仓库内存在 `6.4.0`（Cargo Workspace / 双壳 `tauri.conf.json`）、`6.1.4`（`package.json` / `.bat` 脚本 / 目录名）、`6.2.0`（`release.yml` 回退值）及 `5.8.8-smart3`（根目录历史 `spec.md`，对应已废弃的 `build-tv` Java 版 FongMi TV）。
- **选项**：
  1. 回退到 `6.1.4`；
  2. 以现行 Rust Cargo Workspace 根 `Cargo.toml` 的 `6.4.0` 为唯一真源（注：`spec.md` 顶部写明路径为 `/Users/.../build-tv/TV`，属于 `CLAUDE.md` 明令忽略的旧版 Java 工程规格，仅其中的业务行为目标如聚合选源、自动换源、源缓存兜底、直播默认头作为跨平台功能验收参考）。
- **选择**：选项 2（统一为 `6.4.0`）。
- **理由**：避免版本号倒退导致已安装 `6.4.0` 的客户端无法检测后续更新，且与现行双壳 `tauri.conf.json` 和 Workspace 完全一致。

## D-003：`immunity_tests.rs` 守护性测试与现行核心模块对齐策略
- **问题**：`immunity_tests.rs` 原本只扫描 18 个旧文件，且有 3 项测试与现行 v6.4.0 代码冲突失败：
  1. `hostile_server_payloads_never_touch_local_data` 断言旧明文 `syncToken == "t0k"`，但现行安全规范在 `state::load` 时主动清除旧明文 `syncToken`；
  2. `source_has_no_self_destruct_primitives` 禁止所有 `Command::new` / `remove_dir_all`，与系统更新安装器（`update.rs`）、Linux GStreamer 检测（`lib.rs`）、系统凭据库（`cred.rs`）、防息屏（`power.rs`）、带 `canonicalize` 边界的 HLS 缓存清理（`cache.rs`）冲突；
  3. `system_clock_is_never_used_for_expiry` 白名单缺少后来新增的缓存 TTL/日志/磁力时间戳模块（`aggregate.rs`、`config.rs`、`logx.rs`、`magnet.rs`）。
- **选项**：
  1. 删除或 `#[ignore]` 失败的免疫测试（违反铁律）；
  2. 先清除 `power.rs` Android 分支中无意义的 `Command::new("sh")`，再将 `immunity_tests.rs` 扫描范围从 18 个文件扩展至全部 25 个生产源码文件，保留对 `process::exit`/`process::abort`/`app.exit`/`TerminateProcess`/`Command::new("sh")`/`Command::new("cmd")` 的全仓零容忍禁止、仅对合法 OS 集成模块开放 `Command::new` 与 `cache.rs` 开放 `remove_dir_all`，并同步更新 `syncToken == ""` 断言与时间白名单（仍严禁 `UNIX_EPOCH` 常量到期比较）。
- **选择**：选项 2。
- **理由**：在满足现行规格与安全设计的前提下，不仅没有弱化守护测试，反而将安全扫描覆盖率从 18 个文件提升到 100%（25/25 生产文件），并新增了对 `sh`/`cmd` shell 注入原语的全仓封禁。

## D-004：引入纯 Rust `aes = "0.8"` 与 `cbc = "0.1"` 支持 `#EXT-X-KEY` AES-128 HLS 解密缓存与导出
- **问题**：现行 HLS 缓存与本地导出仅拼接原始分片字节，遇到 `#EXT-X-KEY:METHOD=AES-128` 加密片源时本地缓存与导出的 `.ts` 无法播放。
- **选项**：
  1. 自行手写 AES-128-CBC 算法（易引入安全/填充边界缺陷）；
  2. 引入 RustCrypto 官方纯 Rust crate `aes = "0.8"` + `cbc = "0.1"`（MIT/Apache-2.0 双许可、零 OpenSSL / C 依赖、支持 Android 交叉编译、体积极小）。
- **选择**：选项 2。
- **理由**：符合 Android 零 OpenSSL 约束与纯 Rust 加密最佳实践，且在分片落盘前完成解密，使本地播放与导出合并自动同时兼容加密 HLS。

## D-005：TVBox `drpy` / JS 源内嵌 JS 引擎可行性评估与治理策略
- **问题**：评估是否在 `crates/core` 中内嵌 JS 引擎以运行 TVBox `drpy` / JS 源。
- **选项**：
  1. 接入 `rquickjs`（依赖 C/QuickJS 原生编译，违反 Android 跨平台纯 Rust 轻量化约束）或 `boa_engine`（纯 Rust 但显著增大包体积与编译耗时，且仍需完整维护 `drpy2.min.js` + DOM/Cheerio/CryptoJS/同步网络沙箱，执行不受信任远端 JS 脚本还存在安全面扩张）；
  2. 暂不引入 JS 引擎，转而彻底清理内置纯 Spider/drpy 不可用仓库（5 个），并通过 `external_site_count` 让纯 spider/drpy 配置的告警分支真正可达，同时保留内置直连站群兜底。
- **选择**：选项 2。
- **理由**：兼顾跨平台包体积、零 C 工具链约束、安全性与用户可感知体验（不让用户勾选后白等）。
