# 四叶草TV Windows 版（Electron 6.1.4）问题清单

来源：通读 main.js（部分中间段被截断，标「待核实」）

## 安全
1. 本地媒体代理 `/proxy?url=` 可请求任意 http(s) 地址，且 `Access-Control-Allow-Origin: *`，监听 127.0.0.1。任何网页都能借它发请求（SSRF / 开放代理）。重写时需加 token 校验、限制来源、屏蔽内网地址。
2. 同步服务已移除，客户端不再连接任何服务器。
3. `syncToken` 明文存于 state.json。重写时改用 Windows Credential Manager (DPAPI)。
4. BrowserWindow 设置了 `sandbox: false`。
5. 自动更新只按 tag 版本比较并下载 zip，未见哈希/签名校验（下载实现段被截断，待核实）。

## 正确性
6. `file://` 本地配置路径用 `replace(/^file:\/\//,'')`，在 Windows 上得到 `/C:/...`，读取会失败。
7. `decodeBody` 非 UTF-8 一律退回 latin1，GBK 站点会乱码。重写时按 Content-Type/BOM 探测，用 encoding_rs 解码 GBK。
8. `loadConfig` 精确源失败时会改写 prefs 并递归 `loadConfig(true)`，用户手动选的源被静默清除，只在 warning 里提示。
9. `sync:logout` 会清空本机播放记录和收藏，未登录的数据也一并丢失，无确认。
10. 全文有 29 处空 `catch (_) {}`，网络、解析、写盘错误都被吞掉，排障困难。
11. `httpRequest` 整包读入内存，无大小上限。
12. `aggregateQuickHome` 里 10 秒 `setTimeout` 不会清除，探测任务无取消机制。
13. `saveState` 每次同步整份 JSON 写盘（含最多 500 条历史），播放进度频繁更新时会卡顿。
14. 成人过滤：`loadState` 强制 `adultFilter=false`，而 `rebuildSites` 里用 `!== false` 判断，逻辑矛盾，属于死代码。
15. 代理的图片缓存是内存 Map，上限 400 条，按条数而非字节数限制。

## 核实结果（对照源码）
- 第 5 条【已核实成立】update:download 仅流式写盘，无哈希/签名校验；更新源仓库为 moecao/dglz。
- 新增 16【已核实】update:download 的 name 直接 path.join 到下载目录，可用 `..\\` 路径穿越。Rust 版必须只取文件名部分并校验扩展名。
- 第 14 条【更正】adultFilter 仅在 loadState 时强制 false，前端 setState 仍可改写，rebuildSites 的 `!== false` 判断并非死代码。Rust 版保持同样语义。
- 第 6 条【已核实】file:// 路径用正则剥前缀，Windows 上会得到 /C:/...。
- 第 8 条【已核实】精确源失败会清除 exactConfigURL 并回退自动模式，只在 warning 里提示。
- 其余条目仍待核实：第 4、11、12、13、15。

## 重写方案
Tauri 2 + Rust 后端，前端 renderer/ 基本原样复用，IPC 保持同名同参数（preload.js 里 40 多个接口）。

17. 【已核实】聚合首屏 aggregateQuickHome 只探测前 6 个站点且只认父分类（电影#1），部分源父分类为空、部分站点连不上时首屏必失败。原版 JS 与 Rust 版在同网络下结果一致。方案：先对齐迁完，最后在 Rust 版统一改进（回退叶子分类、扩大探测范围）。

18. 【已核实】原版 searchAll 每次调用都递增全局 searchGeneration，豆瓣预解析 8 路并行调用 searchAll 时，先发起的搜索会被后发起的作废并返回空，且会误取消用户正在进行的搜索。Rust 版：豆瓣内部使用 search_quiet，不占用代数。

## 2026-11-30 冲刺复核（对照当前 Rust 源码，不涉及真机）

- 第 4 条（BrowserWindow sandbox:false）—— **架构性解决**。Tauri 已全面取代 Electron 的 BrowserWindow 沙箱模型；
  `tauri.conf.json` 的 CSP 为 `script-src 'self'`、`object-src 'none'`、`frame-src 'none'`、`base-uri 'none'`、`form-action 'none'`，
  且有 `immunity_tests.rs::csp_is_strict_but_compatible` 回归测试锁定该策略不被放宽。[unit-tested，随现有测试集运行]
- 第 11 条（httpRequest 整包读入内存，无体积上限）—— **已核实解决**：`http.rs::request()` 流式读取时按 `MAX_BODY=64MB` 实时截断报错，不会无限增长。[compiled，代码可见]
- 第 13 条（saveState 每次同步整份 JSON 写盘）—— **已核实解决**：`state.rs::schedule_persist()` 做 300ms 防抖，窗口内多次 save 合并为一次落盘。[compiled，代码可见]
- 第 15 条（代理图片缓存按条数非字节数限制）—— **已核实解决**：`proxy.rs::ImageCache` 已改为按总字节数（`IMAGE_CACHE_BYTES=64MB`）+ 到达顺序 LRU 淘汰，单张图超过 `IMAGE_MAX_ONE=8MB` 不入缓存。[compiled，代码可见]
- 第 12 条（aggregateQuickHome 后台探测无取消机制）—— **已解决**：`quick_home()` 新增 `ProbeGuard`，持有每个探测任务的
  `tokio::task::AbortHandle`；所有波次处理完（命中电影、用完 3 波、或出错返回）后统一 `abort()` 掉还没完成的任务，不再让它们
  继续在后台跑到自己的 20s 上限。本地 mock 服务器集成测试验证了"abort 后请求确实不会跑到自然完成"。详见 `CHANGELOG.md`
  2026-12-01 批次01 的 C 节。本轮（2026-12-01 新一轮）批次0 已逐行复核 ProbeGuard 的 Drop 路径与取消后状态残留，静态无问题；
  因本会话无法运行 cargo，状态由「已解决」降级为 `[已修复-待验证]`——取消/网络中断类行为依赖真实 tokio 调度，静态阅读不能替代一次真实运行。
- 新增发现：详见 `CHANGELOG.md` 2026-11-30 批次01 的 #1（sync.rs 同步排序可被超界数值永久污染）与 #2（state.rs 偏好设置无服务端边界校验）。

## 2026-12-01 批次01（对抗式自审续 + IPC 字段核对，对照当前 Rust 源码，不涉及真机）

- 新增发现：详见 `CHANGELOG.md` 2026-12-01 批次01 的 #3（danmaku.rs：非有限弹幕时间戳被 serde_json 静默序列化成
  `time:null`）、#4（douban.rs：IPC 传入的 `page` 无上界，存在整数溢出风险）、#5（douban.rs：`CATALOG_CACHE`/`RESOLVED`
  两个全局缓存无上限增长）。三处均已修复并配有可复现测试。[reasoned-only，待 cargo test 验证]
- IPC 字段一致性核对（B 节，覆盖搜索/详情/聚合首页分类/豆瓣/设置/更新/直播/站点列表）：**本轮未发现新的不一致**，
  上一轮已修复的 danmaku/mirror/position 三处之外，app.js 读取的字段与 Rust 侧 `json!()` 输出逐一核对后一致。[代码可见]
- 架构性观察（不是不一致，本轮未改，仅记录）：`sync.rs::token()`/`base()` 已被永久清空（服务器账号同步已移除），
  导致 `sync:login/register/logout/push/pull/now`、`devices:list`、`device:info` 的 `loggedIn`、`remote:play`、
  `remote:ack`、`sync:updated` 事件、`remote:command` 事件在当前架构下全部是不会被触发的死代码；`device:playing`
  （本机防息屏）不受影响。若要重新接通这组功能，应是独立的一轮架构性任务。[代码可见]

## 2026-12-01 新一轮（批次0-8 冲刺）状态更新

- 第 1 条（本地代理 SSRF / 开放代理）：`proxy.rs` 补常量时间 token 校验（失败 403）、CORS 去 `*` 改白名单、Host/Origin 校验防 DNS rebinding、userinfo 拒绝、组播/尾点 IP 校验，保留校验过的 IP 直连与每跳重定向校验。`[已修复-待验证]`（batch1）。
- 第 5/16 条（更新无校验 / 文件名路径穿越）：`update.rs` 文件名清洗增加 Windows 保留设备名、ADS、尾点空格；下载地址限定 https + GitHub moecao/dglz 发布资源；无 SHA256 拒绝下载；临时文件 + 原子重命名落盘。`[已修复-待验证]`（batch2）。
- 第 12 条：复核 ProbeGuard 后由「已解决」改为 `[已修复-待验证]`（batch0）。
- 第 18 条（豆瓣 quiet 搜索）：`douban.rs:254` 已用 `search::search_quiet`；本轮补回归测试锁定。`[已修复-待验证]`（batch1）。
- 第 3 条（syncToken 明文）：`state.rs::init()` 加载旧明文迁入凭据库后统一清除内存字段，`clear_legacy_sync_token()` + 测试 `legacy_sync_token_is_cleared_before_disk_write`。`[已修复-待验证]`（batch3）。
- 第 9 条（sync:logout 清本机数据）：`sync.rs::ipc()` 的 sync:logout 改为直接返回 `{"ok":true}`，不清 history/favorites；app.js 的 doSyncLogout 是死代码且前端自清内存。`[已修复-待验证]`（batch3）。
- 第 14 条（成人过滤语义）：`state.rs` 测试 `adult_filter_semantics_are_preserved` 三点全锁定，语义不变。`[已修复-待验证]`（batch3）。
- 第 6 条（file:// 路径）：`config.rs::local_path()` 已用 url::to_file_path，测试补齐 C:/、%20+中文、localhost、UNC；本地读取加 64MB 上限。`[已修复-待验证]`（batch4）。
- 第 7 条（GBK 解码）：`http.rs::decode_body()` 改为 BOM→Content-Type→HTML meta→UTF-8 严格→GBK→lossy，4 个新测试。`[已修复-待验证]`（batch4）。
- 第 8 条（精确源失败改写 prefs）：`config.rs` 新增 `load_config_fallback()`，失败只会话内临时回退、不写持久化、warning 明确保留选择。`[已修复-待验证]`（batch4）。
- 第 10 条（被吞掉的错误 / 数据丢失）：最严重的 `state.rs::init()` 读盘/解析失败后用默认值覆盖原文件导致历史/收藏永久丢失已修复（解析失败先备份 state.json.bak、读取失败跳过首次覆盖）；search/http/update/cred/lib/power/logx 各吞错点补留痕。`[已修复-待验证]`（batch5）。
- 第 17 条（聚合首屏只认父分类、探测范围窄）：`aggregate.rs::probe()` 父分类与叶子分类交错，`take(4)` 窗口内必含叶子分类，回退叶子分类能力补齐；探测范围/并发上限/超时语义不变。`[已修复-待验证]`（batch7）。
- 其余第 4、11、13、15 条此前已核实解决，本轮未再改动。

## 2026-12-01 新一轮新增问题

- 19. 【本轮新增，已修复】两处确认问题，均 `[已修复-待验证]`（batch6）：
  - (a) `http.rs` 自动重定向 SSRF：CLIENT 的 `.redirect(Policy::limited(10))` 不校验 Location 的 host/IP，恶意源可用 302 引向 127.0.0.1 / 169.254.169.254 泄露内网/元数据。改为 `Policy::none()` + `request()` 手动逐跳校验（同 origin 信任；跨 origin 校验 host 解析出的全部 IP 为公网，覆盖环回/私网/169.254/CGNAT/组播/ULA/IPv4-mapped），重定向 POST 转 GET。测试 `redirect_target_validation_blocks_ssrf` / `unsafe_ip_classification`。
  - (b) `aggregate.rs::271` 翻页缓存 `CACHE.pages` 无界增长：加 `PAGES_CACHE_MAX=128` + 超限整体清空，测试 `pages_cache_is_bounded`。

## 2026-12-01 源码结构重构（workspace + crates/core）

- 背景：两份源码分叉（`build-win/SiyecaoTV-Rust` 与 `SiyecaoTV-Cross`）独立演进，CI 构建全用 `SiyecaoTV-Cross`，导致上一轮批次0-8 的安全修复没有进入发布产品，产生"昨天优化的 Rust 跟今天不一样"的困惑。
- 方案：项目根新增 `Cargo.toml` 声明 workspace（members = `crates/core`、`build-win/SiyecaoTV-Rust/src-tauri`、`SiyecaoTV-Cross/src-tauri`）。新建 `crates/core` 作为全平台共享的唯一业务逻辑副本，20 个业务模块（aggregate/cms/config/cover/cred/danmaku/detail/douban/http/live/logx/matching/names/parse/power/proxy/search/state/sync/update + 20 mod + dispatch/init_all/serve_cover/shutdown）整体复制进去，模块间 `crate::` 引用零改动，平台差异在模块内用 `#[cfg(target_os)]` 隔离（cred/power/sync/update/config/state）。
- app 壳：两个 `lib.rs` 替换为极薄封装，只调用 `core::dispatch`/`core::init_all`/`core::serve_cover`/`core::shutdown`，不再含 20 个 mod 和 IPC 分发逻辑；两个 `Cargo.toml` 加 `siyecao-core` 路径依赖（win 路径 `../../../crates/core`，cross 路径 `../../crates/core`）；去重 package 名（win `siyecao-tv-win`，cross `siyecao-tv-cross`，跟随 package.json）。
- CI：`release.yml` 四个 job（windows/macos/linux/android）的 `swatinem/rust-cache@v2` workspaces 统一改为 `.`，缓存基于 workspace 根的 Cargo.lock；`projectPath` 仍指向 `SiyecaoTV-Cross`（构建入口不变）。
- 限制：本轮无 shell/cargo 可用，所有改动均 `[已修复-待验证]`，不打 `[已验证]`；需要后续在可编译环境下执行 `cargo check --all-targets / cargo test --all-targets`。
