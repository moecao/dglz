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
