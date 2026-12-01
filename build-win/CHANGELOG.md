# CHANGELOG（四叶草TV / SiyecaoTV-Rust，Windows build-win 项目）

格式：`#序号 日期 范围 描述 [证据层级]`。证据层级沿用本项目既有体系（见 API-CHECKLIST.md）：
`compiled < unit-tested < live-tested`；未编译/未执行的改动标记为 `[reasoned-only，待 cargo test/build 验证]`。

## 2026-12-01 批次01 — 对抗式自审续（danmaku/douban）+ IPC 字段核对 + aggregateQuickHome 取消能力

### #3 danmaku.rs：`parse_xml()` 对非有限弹幕时间戳会被 serde_json 静默序列化成 `time:null`
- **发现**：`p="..."` 属性里的时间戳用 `parts.first().and_then(|t| t.parse().ok())` 解析成 `f64`。Rust 的 `f64::parse` 会把
  `"nan"`/`"inf"`/`"-inf"` 等字符串正常解析为 NaN/Infinity（不是解析失败），而 `json!()` 对 NaN/Infinity 序列化时会静默变成
  `null`（`serde_json::Number` 无法表示非有限浮点数）。一条异常/畸形的弹幕源数据会让前端收到一条 `time:null` 的弹幕。
  与 sync.rs 的 `n()` 同属"外部数据里的非有限数值污染输出"这一类问题，只是这里污染的是单条弹幕而不是排序。
- **复现用例**：`danmaku.rs` 新增测试 `non_finite_timestamps_are_dropped_not_serialized_as_null`。
- **修复**：`parse_xml()` 解析时间戳的 `match` 增加 `t.is_finite()` 校验，非有限值直接 `continue` 丢弃该条弹幕，不再写入 `time`。
- **范围**：仅改 `parse_xml()` 的时间戳解析分支；未改 `strip_html`/`decode_xml_entities`/颜色解析等其余逻辑。
- **证据层级**：`[reasoned-only，待 cargo test 验证]`。

### #4 douban.rs：`category()` 对 IPC 传入的 `page` 没有上界，`year-(page-1)/5` / `(page-1)*20` 有整数溢出风险
- **发现**：`category(type_id, page)` 原来只做 `page.max(1)`。`page` 来自前端 `douban:list` 的 IPC 入参，Tauri 的
  `withGlobalTauri=true` 下任意页面脚本都能直接 `invoke('ipc', {channel:'douban:list', args:{page: ...}})` 传入任意 `i64`
  （包括 `i64::MAX`）。后续 `year - (page-1)/5` 与 `((page-1)%5)*20` / `(page-1)*20` 对极端 `page` 存在整数减法/乘法溢出：
  debug/`cargo test` 构建默认开启 overflow-checks，会直接 panic；`[profile.release]` 里 `panic = "abort"`，意味着一旦触发就是
  整个进程被 abort，而不只是这一次 IPC 调用失败。release 默认 `overflow-checks=false` 会静默回绕而不是崩溃，但两种情况都不是
  期望行为。与 state.rs 的 `sanitize_preferences()` 一样，属于"服务端不能只信前端 `<input>` 约束，IPC 入参本身要做边界校验"。
- **复现用例**：`douban.rs` 新增测试 `page_is_clamped_before_arithmetic_to_avoid_overflow`、
  `page_window_stays_within_i64_bounds_at_max_clamped_page`。
- **修复**：`page.max(1)` 改为 `page.clamp(1, MAX_CATALOG_PAGE)`（`MAX_CATALOG_PAGE = 100_000`），并把溢出敏感的算术抽成
  纯函数 `page_window(latest, tname, year, page)`，方便脱离网络直接测试边界值。
- **范围**：仅改 `category()` 里 `page` 的夹紧方式与算术抽取；未改页码本身的业务语义（仍是 1 起始）。
- **证据层级**：`[reasoned-only，待 cargo test 验证]`。

### #5 douban.rs：`CATALOG_CACHE` / `RESOLVED` 两个全局缓存只插入、从不淘汰
- **发现**：`CATALOG_CACHE`（目录分页结果）与 `RESOLVED`（豆瓣解析结果）两个 `HashMap` 只有 `.insert()`，没有任何容量上限或
  淘汰逻辑，与 `detail.rs` 里已有 `CACHE_MAX` 淘汰机制的 `CACHE` 形成反差。可被重复的 `douban:list`（不同 `page`）或
  `douban:resolve`（不同 `doubanId`/`name`）IPC 调用无限撑大，是未设上限的内存增长（长时间运行或被恶意脚本高频调用时更明显）。
- **复现用例**：`douban.rs` 新增测试 `bounded_insert_caps_size_by_clearing_when_full`（用独立本地 `HashMap` 测试，不碰全局
  静态，避免并行测试互相干扰）。
- **修复**：新增通用 `bounded_insert()`：容量达到上限且是新 key 时整体清空后再写入（简单、低风险的淘汰策略，不引入 LRU 数据
  结构，降低在不能编译验证的环境下出错的概率）；`CATALOG_CACHE_MAX=200`、`RESOLVED_MAX=1000`。原来 4 处 `.insert()` 调用
  统一改为 `catalog_cache_insert()` / `resolved_insert()`。
- **范围**：仅改两个缓存的写入路径；未改读取路径（`CATALOG_CACHE.lock().get()`、`RESOLVED.lock().get()` 不变）。
- **证据层级**：`[reasoned-only，待 cargo test 验证]`。

### B. 前后端 IPC 字段一致性核对（搜索 / 详情 / 聚合首页分类 / 豆瓣 / 设置 / 更新 / 直播 / 站点列表）
逐一核对了 `ui/app.js` 里 `API.searchAll`、`API.aggregate`、`API.aggregateHome/QuickHome/List`、`API.doubanHome/List/Resolve`、
`API.home/list`（cms）、`API.getState/setState`、`API.updateCheck/Download/Install`、`API.loadLive`、`API.listSites`、
`API.configMirrors`、`onSearchProgress`/`onDetailPartial` 事件读取的字段，与 `search.rs`/`detail.rs`/`aggregate.rs`/
`douban.rs`/`cms.rs`/`sync.rs`/`update.rs`/`live.rs`/`config.rs` 里 `json!()` 实际输出的字段逐一比对——**本轮没有发现新的不
一致**（上一轮已修复 danmaku/mirror/position 三处）。

额外发现（不是不一致，是架构性死代码，本轮未改）：`sync.rs::token()`/`base()` 已被永久清空（服务器账号同步已移除），
`request()` 一开始就因 `base().is_empty()` 返回错误，导致 `sync:login/register/logout/push/pull/now`、`devices:list`、
`device:info` 的 `loggedIn`、`remote:play`、`remote:ack`、`sync:updated` 事件、`remote:command` 事件在当前架构下全部是
不会被触发的死代码。`device:playing`（本机防息屏）不受影响，仍然有效。这组 IPC 的字段是否与 app.js 一致已经不重要——
真要把这组功能重新接起来，应该是独立的一轮架构性任务，不在本轮目标范围内，仅记录在此。

### C. aggregate.rs：`quick_home()` 的探测任务新增可取消能力（ISSUES #12）
- **发现（沿用上一轮分析）**：每个探测任务自身有 20s `tokio::time::timeout` 兜底，但 `quick_home()` 每波次 10s 截止后，
  仍在执行中的探测任务不会被显式取消，会继续在后台跑到自己的 20s 上限或自然结束，是"浪费已失效请求"而非内存/任务泄漏。
- **修复**：新增 `ProbeGuard(Vec<tokio::task::AbortHandle>)`，`Drop` 时对所有还没完成的任务调用 `AbortHandle::abort()`。
  `quick_home()` 里每次 `tokio::spawn` 探测任务时，同时把它的 `abort_handle()` 存进 `guard`；所有波次处理完（命中电影、
  用完 3 波、或后续出错返回）后 `drop(guard)`，统一 abort 掉所有还没完成的任务。不引入 `tokio-util`，只用 tokio 自带的
  `AbortHandle`（已满足 Cargo.toml 里 `tokio = { version = "1", features = ["full"] }` 的能力范围，未新增依赖）。
  `probe()` 内部的 `pools`/`series_fallback` 两把 `parking_lot::Mutex` 都只在同步代码块里临时持有、不跨 `await` 点，
  所以 `abort()` 不会留下被锁死的锁或撕裂的中间状态。
- **集成测试**：`aggregate.rs` 新增 `mod cancel_tests`，用 `axum`（项目已有依赖，未新增）起一个真实的本地 mock CMS 服务器：
  - `aborting_probe_task_stops_in_flight_request_before_server_completes_it`：探测任务的 `list` 请求刚命中服务器
    （`hits==1`）就立刻 `abort()`，等够服务器那次慢响应原本需要的时长后，服务器端的 `completed` 计数器必须仍为 0——
    证明请求被真正中断，而不是在后台悄悄跑完。
  - `without_aborting_the_same_slow_request_completes_normally`：对照组，不 abort 的话同样的慢请求会正常完成，
    证明上一个测试的"completed 始终为 0"是 abort 的效果，不是 mock 服务器本来就不响应。
- **范围**：仅改 `quick_home()` 的任务管理方式与新增 `ProbeGuard`；未改探测的业务逻辑（`probe()`/`discover()`/
  `category()`/`category_section()` 本身不变）。
- **证据层级**：`[reasoned-only，待 cargo test 验证]`——取消/网络中断类行为尤其依赖真实 tokio 调度，静态阅读只能验证
  "调用了正确的 API"，不能替代一次真实运行。

## 2026-11-30 批次01 — 对抗式自审：边界输入 / 非有限数值

### #1 sync.rs：`n()` 对超界数值做饱和转换，可永久污染同步排序
- **发现**：`n(v: &Value) -> i64` 对 `Value::Number` 直接 `as_f64().map(|f| f as i64)`。Rust 的 float→int 转换自 1.45 起是饱和转换（不会 panic），
  但一条恶意/异常的同步记录 `{"updatedAt": 1e30, ...}`（合法 JSON 数值，serde_json 可正常解析为有限 f64）会被饱和为 `i64::MAX`。
  `merge_records()` 按 `updatedAt` 升序比较"是否更新"、按 `Reverse(updatedAt)` 排序置顶：一旦某条记录的 `updatedAt` 变成 `i64::MAX`，
  它在未来任何一次合并里都"最新"，导致该播放记录/收藏永久无法被后续真实时间戳覆盖（同步被静默锁死，无报错、无用户可感知的提示）。
- **复现用例**：`sync.rs` 新增测试 `non_finite_and_overflow_numbers_do_not_poison_sort_order`（纯函数测试，不涉及网络）。
- **修复**：`n()` 增加 `is_finite()` 与 `abs() <= 2^53`（JS `Number.MAX_SAFE_INTEGER`，与注释里"JS Number(x) \|\| 0"的既定语义一致）校验，
  越界或非有限值回退为 `0`（复用既有的"0 = 未设置，取当前时间"兜底逻辑），不再饱和。
- **范围**：仅改 `fn n()`；未改动 `merge_records`/`history_to_records`/`favorite_to_record` 等调用方逻辑。
- **证据层级**：`[reasoned-only，待 cargo test 验证]` — 本机沙箱不含 cargo/终端，无法在此执行 `cargo test`，需用户在本机跑验收命令（见收尾报告第 3 节）。

### #2 state.rs：`save()` 对偏好设置数值无服务端边界校验
- **发现**：前端 `danmakuSize`/`danmakuOpacity` 仅靠 `<input type="range" min max>` 的浏览器级约束（`ui/index.html` 第 218/222 行），
  但 Tauri 的 `state:set` IPC 在 `withGlobalTauri: true` 下对页面内任意脚本上下文都是可直接调用的；`state.rs::save()` 把 `patch.preferences`
  逐键原样写入全局 `STATE` 并落盘，没有任何范围/有限性校验。一次越界或非有限写入（如 `danmakuSize: -999999` 或非数值）会被持久化到
  `state.json`，下次启动即带着越界值回放给前端。CSP 为 `script-src 'self'`，常规路径下外部脚本注入风险低，但后端对自身 IPC 入参零校验
  属于纵深防御缺口，和前端渲染逻辑的任何未来改动都强耦合。
- **复现用例**：`state.rs` 新增测试 `save_clamps_danmaku_prefs_and_rejects_non_finite`。
- **修复**：新增 `sanitize_preferences()`，在 `save()` 写入前对 `danmakuSize`（14~34）、`danmakuOpacity`（0.2~1.0）做 `clamp`，
  非有限值（NaN/Infinity，若能从反序列化通道产生）直接丢弃该键（保留旧值），`mirrorIndex` 下限钳制为 0。其余偏好键不受影响。
- **范围**：仅改 `fn save()` 并新增一个纯函数；未改动 `init()`/`persist()`/`schedule_persist()`。
- **证据层级**：`[reasoned-only，待 cargo test 验证]` — 同上，需用户本机执行。

### 文档更新（无代码改动）
- `ISSUES.md`：核对「待核实」第 4、11、12、13、15 条against 当前 Rust 源码：
  - 第 11 条（httpRequest 无体积上限）—— **已核实解决**：`http.rs::MAX_BODY=64MB`，流式读取中超限即报错。
  - 第 13 条（saveState 每次整份同步写盘）—— **已核实解决**：`state.rs::schedule_persist()` 300ms 防抖合并写盘。
  - 第 15 条（图片缓存按条数非字节数限制）—— **已核实解决**：`proxy.rs::ImageCache` 已改为按字节数（64MB）+ LRU 淘汰。
  - 第 4 条（BrowserWindow sandbox:false）—— **架构性解决**：Tauri 全面取代 Electron BrowserWindow 模型，CSP 为
    `script-src 'self'`/`object-src 'none'`/`frame-src 'none'`，并有 `immunity_tests.rs::csp_is_strict_but_compatible` 回归保护。
  - 第 12 条（aggregateQuickHome 10s 探测无取消机制）—— **部分改善，未完全解决**：`aggregate.rs::quick_home()` 的每个探测任务自身有
    20s `tokio::time::timeout` 兜底（不会像原版一样无限挂起），但外层每波次 10s 截止后，仍在执行中的探测任务会被放弃等待（不被 await），
    任务本身继续在后台跑到 20s 上限或自然结束，造成浪费的网络请求，不是原始问题描述的"内存/任务泄漏"，而是"已失效结果仍在消耗网络"。
    本轮未改动该逻辑（需要引入显式取消令牌，属于架构性改动，未点名范围，此处仅记录+建议，不顺手改）。

## 2026-12-01 新一轮（批次0-8 安全与闭环冲刺）

备份目录：`.qw-backups/2026-12-01-02/`（src-tauri/src 全部 23 个 .rs + Cargo.toml + tauri.conf.json + capabilities/default.json + ISSUES.md + CHANGELOG.md 已逐文件转录落盘；ui/、Cargo.lock、build.rs 因长行截断未做字节级备份，本轮不改这些）。

证据层级说明：本会话 shell 全部不可用（bash/pwsh/win_bash/glob/grep 均报子进程启动失败），无法运行 cargo/rustfmt/python，故本轮所有代码改动一律 `[已修复-待验证]`，绝不使用 `[已验证]`。结构核对靠逐行通读，未做编译或自动括号配对检查。

### 批次0：上下文恢复与上两轮改动复核（静态核实，无代码改动）
- 完整重读 sync.rs（526行）、state.rs（209行）、danmaku.rs（271行）、douban.rs（351行）、aggregate.rs（674行）。
- `aggregate.rs::ProbeGuard`（337-345）Drop 对所有 AbortHandle 调 abort()；`quick_home()`（385-432）所有返回路径 drop guard；`probe()`（347-383）的 Mutex 不跨 await → 取消无状态残留。表驱动 mock 测试（642/667）绑定 127.0.0.1:0。复核结论：静态无问题，但取消类行为仍需真实 tokio 运行验证，**#12 从上一轮的「已解决」降级为 `[已修复-待验证]`**。
- `douban.rs:254` 调用 `search::search_quiet` → 不推进 GENERATION、不取消用户搜索，#18 已实现。

### 批次1：安全（proxy.rs + Tauri 权限面）`[已修复-待验证]`
- `proxy.rs`：
  - token 校验失败由 404 改 403；`token_ok()` 改常量时间比较（长度不等也跑完整循环）。
  - CORS 去掉 `*`，改固定白名单 `ALLOWED_ORIGINS`（tauri.localhost/ipc.localhost 的 http/https + localhost + 127.0.0.1）；Methods=GET/HEAD/OPTIONS，Allow-Headers=Range。
  - 新增 Host 头校验（只许 127.0.0.1:<port>/localhost:<port>）与 Origin 校验（存在则须在白名单），防 DNS rebinding；`PORT: OnceCell<u16>` 在 start() 里设置。
  - 目标地址校验补强：userinfo 拒绝、域名尾点归一、`private_v4`/`private_v6` 增加组播判定。url crate 已按 WHATWG 归一数字 IP。
  - 新增测试：host_and_origin_source_checks / userinfo_and_trailing_dot_host_are_rejected / multicast_addresses_are_blocked / numeric_ip_literals_are_normalized_then_blocked。
  - 保留既有：绑定 127.0.0.1:0、uuid v4 token、校验过的 IP 直连、每跳重定向校验+10跳上限、m3u8 子资源带 token、按字节 LRU。
- `douban.rs` 新增 #18 回归测试 `resolve_uses_quiet_search_and_never_bumps_generation`（源码断言，模式串用 concat! 拆分防止测试自命中）。
- Tauri 权限面（静态核实，无改动）：capabilities 仅 core:default/core:event:default/dialog:default，无 shell/opener/fs 权限、无 dangerous 选项；CSP 与 immunity_tests 一致；open:external 仅 http/https。
- **编辑失误与重试（如实记录）**：一度在 douban.rs 尚无备份时先加了 #18 测试（违反规则1），随即 edit 撤销、等 agent 备份 351 行原文后才重新应用。

### 批次2：更新模块 update.rs（#5/#16）`[已修复-待验证]`
- `safe_file_name()` 增加 Windows 保留设备名（CON/PRN/AUX/NUL、COM1-9、LPT1-9）、NTFS ADS（冒号）、尾部点/空格、主名尾部点/空格检查；扩展名仍限 .zip/.exe。
- 新增 `download_url_ok()`：只允许 https、拒绝 userinfo、host 限 github.com（路径含 moecao/dglz/releases/）与 GitHub 资产重定向域名（路径含 moecao/dglz/）；download() 与 sha256Url 都改用它。
- 下载落盘改临时文件 + 原子 rename，写/改名失败清理临时文件；create_dir_all 失败显式报错。
- 完整性校验沿用既有：无 SHA256 则拒绝下载；install() 启动前重算哈希。本模块不涉及 zip 解压，无 zip-slip 面。
- 测试扩充：file_name_is_sanitized 增加保留名/ADS/尾点空格用例；新增 download_url_only_allows_github_repo_releases。
- **编辑失误与修正（如实记录）**：is_windows_reserved 初版用 `("1"..="9").contains(&rest)`（rest 为 &str，类型不成立），改回 matches 闭包；`safe_file_name("a .exe")` 测试期望 is_none 但初版只查整名尾部，补加主名尾部点/空格检查以自洽。

### 批次3：状态与已下线的同步功能（#3/#9/#14）`[已修复-待验证]`
- `state.rs::init()`（52-62）：旧明文 syncToken 迁入凭据库后，内存状态统一经 `clear_legacy_sync_token()` 清除（新增纯函数，166-182），即使凭据库不可用也不会把明文写回 state.json。新增测试 `legacy_sync_token_is_cleared_before_disk_write`。
- `state.rs` 测试 `adult_filter_semantics_are_preserved`：锁定 #14 三点语义（loadState 强制 false、setState 仍可改写、config.rs 的 `adult_filter_on()` 用 `as_bool() != Some(false)`）。
- `sync.rs::ipc()` 的 `sync:logout` 分支（原 404-411）：改为直接返回 `{"ok":true}`，不再清空本机 history/favorites，也不再发网络请求/改 UPLOAD_PENDING。依据：subagent 通读 app.js 3111 行确认 `doSyncLogout()`（L2583-2592）是死代码（无调用点），且前端自己清内存并渲染、不检查返回值；字段形状保持 `{"ok":true}` 兼容。UPLOAD_GEN 仍被 schedule_upload（313/316）使用，无 unused。
- `sync.rs` 模块头加「已下线，保留 IPC 兼容」注释：说明 sync:/devices:/remote: 系列 request() 立即 Err、不联网、不改本机数据（device:playing 本机防息屏除外）。删除死代码另列「待决策」。

### 批次4：配置加载与解码（#6/#7/#8）`[已修复-待验证]`
- #6 `config.rs::fetch_source()`：本地文件读取前用 `std::fs::metadata` 检查体积，超过 `http::MAX_BODY`（64MB）报错。测试 `windows_file_urls_become_drive_paths` 扩充：file:///C:/、%20+中文百分号编码、file://localhost/C:/、UNC file://server/share/。
- #7 `http.rs::decode_body()` 重写为 BOM → Content-Type charset → HTML meta charset（只扫前 4KB，新增 `charset_from_content_type`/`charset_from_html_meta`）→ UTF-8 严格 → GBK → lossy；声明 utf-8 但字节非法时不静默替换而是走 GBK 回退。新增测试：decodes_gbk_chinese_bytes / decodes_utf8_bom_without_leading_marker / charset_mismatch_falls_back_to_actual_bytes / decodes_via_html_meta_charset。encoding_rs 已在 Cargo.toml 声明，无新增依赖。
- #8 `config.rs`：新增 `load_config_fallback()`（会话内临时回退入口，fallback=true）；`load_config_inner` 加 `fallback` 参数，精确源失败/镜像站点过少时改走该回退，**不再调用 reset_to_auto() 清除持久化 prefs**，回退路径跳过自定义配置、不写 mirrorIndex（两处 `if !fallback` 保护），warning 文案改为「本次已临时切到自动模式，你的选择仍被保留」。用户主动点「自动」时 ipc_load 仍走 reset_to_auto（行为保留）。测试 `exact_source_failure_does_not_erase_persisted_preferences`（源码断言关键约束）。reset_to_auto 仍被 ipc_load 使用，无 unused。

### 批次5：被吞掉的错误与数据丢失风险（#10）`[已修复-待验证]`
- **最严重（agent-3 确认）** `state.rs::init()`：原读盘/JSON 解析/history 字段类型异常一律静默回退默认状态，且 init 末尾 `persist()` 会用默认值覆盖原文件 → 历史/收藏/偏好永久丢失。修复：重写读取逻辑为 `match`——解析失败先把原始字节备份为 `state.json.bak` 再覆盖；读取失败（权限/磁盘/占用，非 NotFound）设 `skip_initial_persist=true` 跳过首次覆盖；字段类型异常 `log::warn!`；目录创建失败 `log::error!`。首次启动（NotFound）行为不变。新增源码断言测试 `corrupt_state_file_is_backed_up_and_not_overwritten`。
- `search.rs::search_site()`：单站点搜索失败由 `Err(_) => vec![]` 静默改为 `log::warn!` 留痕（用户可区分无结果与站点失败）。
- `http.rs::fetch_json()`：JoinError（解析任务 panic）与 serde 解析失败此前压成泛化错误且无现场，改为 `log::error!`/`log::warn!` 记录原因，对外错误文案保持不变（兼容调用方）。
- `update.rs::install()`：哈希不符时删除失败此前谎报「已删除」，改为按删除结果返回不同文案，删除失败 `log::error!` 并提示手动删除；无论成败都清空 VERIFIED 防止再次启动。
- `update.rs::download()`：拉取 sha256Url 文件失败此前静默导致误报「未提供 SHA256」，改为 `log::warn!`。
- `cred.rs`：Windows `delete()` 与 `set()` 空串路径改为返回删除是否成功，失败 `log::warn!`（此前删除失败仍返回 true 谎称敏感值已清除）。
- `lib.rs::open:external`：open_url 失败此前静默吞，改为 `log::error!` 留痕，但保留原返回形状 `Value::Null` 以免影响前端契约。
- `power.rs::set_throttle()`：OpenProcess / SetProcessInformation 失败由静默 `let _ =` 改为 `log::debug!`/`log::warn!`（核心反节流/防息屏失败此前无从排查）。
- `logx.rs`：`rx()` 脱敏正则编译失败、日志目录创建失败、全局 logger 注册失败、日志文件打开失败全部改为 `eprintln!` 留痕（日志系统自身静默失效时 logger 可能尚未初始化）。文件打开失败只报一次（`OPEN_FAILED_WARNED` 原子标志）避免刷屏。
- 优先级说明：sync/danmaku/douban 的其余吞错点经核实均为功能降级（拿不到数据即无结果，用户可感知、非数据丢失/安全问题），保持原样未改，见收尾报告第 4 节。

### 批次6：对抗式自审确认的两个真问题 ` [已修复-待验证]`
- **#19 `http.rs` 重定向 SSRF（agent-7 确认，最高优先级）**：`CLIENT` 原配 `.redirect(Policy::limited(10))` 自动跟随，reqwest 不校验 Location 的 host/IP，恶意源可用 302 把请求引向 127.0.0.1 / 169.254.169.254 造成内网/元数据泄露。修复：`CLIENT` 与兜底客户端一律改 `Policy::none()`；`request()` 重写为手动逐跳跟随（最多 10 跳），每跳经新增 `redirect_target_ok()` 校验——scheme 仅 http/https、拒 userinfo；与初始 origin 相同则信任（用户配置的本地/局域网源）；跨 origin 时目标 host（字面 IP 或 DNS 解析出的**全部** IP）须为公网地址，由 `ip_is_unsafe()` 判定（环回/私网/链路本地/169.254/CGNAT 100.64/组播/0.0.0.0/ULA fc00/fe80/IPv4-mapped 先拆 v4）。重定向后 POST 转 GET 防内容泄露。新增测试 `redirect_target_validation_blocks_ssrf`、`unsafe_ip_classification`。
- **#19 `aggregate.rs::271` 翻页缓存无界增长（agent-6 确认）**：`CACHE.pages` 的 key 含 page_num，反复翻页只增不减（`pages.clear()` 仅在站点集合变化时触发）。修复：新增 `PAGES_CACHE_MAX=128` 与 `pages_cache_put()`，达到上限时整体清空后再写（缓存可随时重算，清空安全）；原 insert 调用改为 `pages_cache_put`。新增测试 `pages_cache_is_bounded`。
- 已排除（agent-6/7 逐维度核实，非问题）：Content-Length 处理正确（按实际 chunk 累计到 MAX_BODY）、超时完整、UTF-8 切片均由 ASCII 分隔符决定边界、matching.rs 无 f64、search/detail 的 i64 运算无实际溢出路径。

### 批次7：#17 聚合首屏回退叶子分类 `[已修复-待验证]`
- `aggregate.rs::probe()`：原候选分类排序为「父分类(canonical/tid) 全在前、叶子在后」，而探测只取 `take(4)`；某源电影父分类多于 4 个且都返回空时，有数据的叶子分类（动作片/喜剧片等）永远轮不到 → 首屏失败（#17 核心场景）。修复：抽出纯函数 `interleave_preferred_leaves()`，把父分类与叶子分类交错排列，保证 take(4) 窗口内一定含叶子分类；保留原优先级（canonical 同名 > 数字 tid > 其余）。探测范围仍是分波 [6,12,12]、每任务 20s、波次 10s、总上限不变，连不上的站点不拖垮首屏的语义不变。新增纯函数测试 `preferred_and_leaf_sections_are_interleaved`。

### 批次8：收尾通读与文档同步
- 逐行通读复核本轮改动最大的 `state.rs::init()`（26-90）、`http.rs`（CLIENT/redirect/request 全段）、`aggregate.rs`（probe/quick_home/缓存）、`cred.rs`、`logx.rs`、`power.rs`、`lib.rs::open:external`；结构完整。
- CHANGELOG.md / ISSUES.md / PROGRESS.txt 同步批次5-8 状态与新问题 #19。

### 2026-12-01 源码结构重构（workspace + crates/core）`[已修复-待验证]`

- 背景：两份源码分叉（`build-win/SiyecaoTV-Rust` 与 `SiyecaoTV-Cross`）独立演进，CI 构建全用 `SiyecaoTV-Cross`，导致上一轮批次0-8 的安全修复没有进入发布产品，产生"昨天优化的 Rust 跟今天不一样"的困惑。
- 新增：项目根 `Cargo.toml` workspace（resolver="2"，members = `crates/core`、`build-win/SiyecaoTV-Rust/src-tauri`、`SiyecaoTV-Cross/src-tauri`）；`crates/core/Cargo.toml`（package `siyecao-core`，公共依赖 + windows0.62）；`crates/core/src/lib.rs`（20 mod + dispatch/init_all/serve_cover/shutdown）。
- 新增 core/src：aggregate/cms/config/cover/cred/danmaku/detail/douban/http/live/logx/matching/names/parse/power/proxy/search/state/sync/update（20 个模块，逐字或融合 Win/Cross 基线，测试改平台无关）。
- app 壳：两个 `lib.rs` 替换为极薄封装，只调用 `core::dispatch`/`core::init_all`/`core::serve_cover`/`core::shutdown`，不再含 20 个 mod 和 IPC 分发逻辑；两个 `Cargo.toml` 加 `siyecao-core` 路径依赖（win `../../../crates/core`，cross `../../crates/core`）；去重 package 名（win `siyecao-tv-win`，cross `siyecao-tv-cross`，跟随 package.json）。
- CI：`release.yml` 四个 job（windows/macos/linux/android）的 `swatinem/rust-cache@v2` workspaces 统一改为 `.`，缓存基于 workspace 根的 Cargo.lock；`projectPath` 仍指向 `SiyecaoTV-Cross`（构建入口不变）。
- 限制：本轮无 shell/cargo 可用，所有改动均 `[已修复-待验证]`，不打 `[已验证]`；需要后续在可编译环境下执行 `cargo check --all-targets / cargo test --all-targets`。
