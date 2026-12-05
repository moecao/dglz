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
