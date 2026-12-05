# 四叶草TV（SiyecaoTV）持续开发进度日志（PROGRESS）

## 初始门禁基线（2026-12-05 15:37 +08:00，分支起点 `725ff73`）
- **`cargo check --workspace`**：通过，存在 **2 条** workspace profile 警告（双壳子 `Cargo.toml` 冗余 `[profile.release]`）。
- **`cargo test -p siyecao-core`**：共 123 个测试 —— **111 通过 / 8 失败 / 4 忽略**（且未注入 Common-Controls v6 清单前在 Windows 下启动直接报 `0xc0000139`）。
  - 失败项：`douban::tests::builtin_catalog_loads_and_fallback_follows_base_type`、`detail::tests::merge_dedups_and_orders_current_source_first`、`immunity_tests::system_clock_is_never_used_for_expiry`、`immunity_tests::hostile_server_payloads_never_touch_local_data`、`immunity_tests::source_has_no_self_destruct_primitives`、`live::tests::parses_m3u_group_titles_and_ipv4_first`、`logx::tests::redacts_secrets`、`update::tests::sha256_helpers`。
- **前端语法与单测**：`node --check` 双壳 `app.js` 通过；Node 单测 2 个文件中 **1 通过（`cover-url.test.js`）/ 1 失败（`cover-queue.test.js`）**。
- **双壳 UI 一致性**：存在 **4 处文件哈希差异**（其中 `cover-url.js` 代码不同步，其余 3 处换行符差异）。

---

## 提交记录流水
| 时间 | 编号 | 提交哈希 | 改动摘要 | 验证结果 |
| :--- | :--- | :--- | :--- | :--- |
