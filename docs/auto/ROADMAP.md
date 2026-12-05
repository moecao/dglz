# 四叶草TV（SiyecaoTV）全自主研发与优化路线图（ROADMAP）

> 状态说明：`[ ]` 待执行 · `[~]` 进行中 · `[x]` 已完成 · `[!]` 受阻

---

## 阶段 0：工程初始化与门禁基础设施
- [x] **INIT-1**：创建 `auto/optimize` 分支，建立 `docs/auto/{RULES,ROADMAP,PROGRESS,DECISIONS}.md` 并记录全量门禁基线
- [x] **INIT-2**：修复 Windows 下 `cargo test -p siyecao-core` 因缺少 Common-Controls v6 清单触发 `0xc0000139` 无法直接运行的问题，并消除双壳子 `Cargo.toml` 的 2 条 workspace profile 警告

---

## 阶段 1：P0 致命缺陷与高危安全漏洞清零（最高优先级）
- [x] **P0-1**：修复 `crates/core/src/cache.rs` 中 `cache::remove` 任意目录递归删除漏洞（路径穿越/绝对路径注入防护 + canonicalize 边界约束 + 恶意输入回归测试）
- [x] **P0-2**：修复 `crates/core/src/update.rs` 与 `cache.rs` 中 SHA256 格式化宽度错误（`{:064x}` → `{:032x}`）、`http::request` 64MB 下载上限阻断大体积安装包、多资产同名匹配 SHA256、macOS 按芯片架构（`aarch64`/`x86_64`）选包及 `.github/workflows/release.yml` 自动生成上传 `.sha256` 校验文件
- [x] **P0-3**：修复 `crates/core/src/proxy.rs` 跨域与防重绑定漏洞：白名单补齐 `tauri://localhost`，`cors()` 动态回显合法请求 `Origin`，为全部 8 条路由统一接入常量时间 Token 校验与 `request_allowed`（Host + Origin）校验
- [x] **P0-4**：修复 `crates/core/src/state.rs` 防抖持久化 `schedule_persist` 并发竞态死锁（`DIRTY` 永久卡死丢数据问题），明确循环写盘状态机不变量并补充多线程并发压测回归测试
- [x] **P0-5**：迁移完整版 8,275 字节 `douban_catalog.json` 至 `crates/core/assets/douban_catalog.json`（对比双壳 `assets/` 确认无遗漏），恢复豆瓣离线/限流兜底与单测
- [x] **P0-6**：修复 `crates/core/src/subtitle.rs` 与 `crates/core/src/magnet.rs` 中 UTF-8 多字节字符串按字节下标切片导致 `panic = "abort"` 闪退的问题，并排查全仓所有潜在字节切片点，补充中文/Emoji 边界回归测试
- [x] **P0-7**：修复桌面独立小窗三重故障：`mini.html` 内联 `<style>` 抽离为外部 `mini.css` 兼容严格 CSP、`openExternalMiniPlayer` 识别 `/hls-cache/` 与 `/authed/` 避免二次代理 403、双壳 `capabilities/default.json` 补齐 `core:window:allow-set-always-on-top`（同步双壳 UI）

---

## 阶段 2：P1 逻辑缺陷、安全隐私加固与存量单测全绿
- [x] **P1-1**：修复 `crates/core/src/cover.rs` 中 `with_width` 查询串拼接错误（保留原签名 query、消除 `??w=480` / `?&w=480`）+ 补充回归测试
- [x] **P1-2**：修复前端 `ui/app.js` 播放器缓存抽屉误传本地代理地址导致进度归零及「另存到本地」锁死、4 处内联 `onerror=` 违反 CSP、`makeCard` 误传 `<div>`、`S.aggregateSections` 拼写错误、`.ep-btn` 样式缺失、启动恢复主窗口 `alwaysOnTop` 及 `cover-queue.test.js` 单测对齐（同步双壳 UI）
- [x] **P1-3**：修复 `crates/core/src/logx.rs` 日志脱敏条件写反（默认脱敏用户目录路径）与短密钥/提取码漏脱敏问题，恢复 `logx::tests::redacts_secrets`
- [x] **P1-4**：安全与跨平台凭据/网络加固：`panCookies` 迁入 `cred.rs` 系统凭据库（落盘抹除明文，macOS 避免命令行暴露密钥）、`http.rs` 首跳与重定向统一接入异步防 SSRF 私网拦截（消除同步阻塞 `to_socket_addrs`）、Linux `power.rs` 消除 `DISPLAY` shell 注入并在停止时恢复 DPMS
- [x] **P1-5**：修复 `crates/core/src/lib.rs`、`state.rs`、`sync.rs` 跨平台与异步阻塞问题：`pick_file`/`pick_folder` 移入 `spawn_blocking` 且补齐移动端 `#[cfg]`、恢复四平台 + iOS 设备名与 `DEVICE_TYPE`、默认缓存目录改用标准 `data_dir` 避免污染程序同级目录（兼容已有缓存目录平滑读取）
- [x] **P1-6**：修复 `detail.rs`（当前源首排与测速协同）、`live.rs`（分组归一与 `parses_m3u_group_titles_and_ipv4_first` 单测）、`danmaku.rs`（两位及以上中文数字集数解析）、`parse.rs`（兼容 `http://` 解析流）、`proxy.rs`（无 `.m3u8` 后缀子播放列表不误入 `SEGS`、200 响应保留 `Content-Length` 与流式体积保护）、`magnet.rs`（移除成人站 Sukebei、修复 YTS JSON 类型、兼容 ArchiveOrg 直链、波次超时 `abort` 子任务）
- [x] **P1-7**：对齐并加固守护性测试 `crates/core/src/immunity_tests.rs`：扩展源码扫描覆盖全部 `crates/core/src/*.rs` 模块，满足反自毁与时钟白名单约束，确保 `cargo test -p siyecao-core` 100% 全绿

---

## 阶段 3：P2 停用模块清理、双壳同步、冗余文件清除与门禁入库
- [x] **P2-1**：彻底清理已下线的云同步/投屏模块：移除 `sync.rs` 常驻空转循环、`TOMBSTONES` 累加及无用 `sync:*`/`devices:*`/`remote:*` 通道，成对清除前端 `shim.js`、`app.js`、`styles.css` 中的账号/投屏死代码
- [x] **P2-2**：合并设置页重复预加速卡片，消除 4 个假开关（为 `preloadHome` / `preloadPan` / `preloadActor` / `prefetchAccel` 接入真实预热与下一集预取逻辑），并为播放器 `#player-magnet-hot` 接入真实热搜词渲染
- [x] **P2-3**：核验资源无遗漏后，删除双壳 `src-tauri/src/` 下 42 个未引用旧 `.rs` 文件、冗余依赖、子级 `[profile.release]` 与子级 `Cargo.lock`，消除 `cargo check --workspace` 全部 warning，对齐双壳 `capabilities` 与 `tauri.conf.json`
- [x] **P2-4**：统一版本号（以 Cargo Workspace `6.4.0` 为唯一真源），编写版本同步脚本同步 `package.json`、`tauri.conf.json`、`.bat` 构建脚本、`release.yml` 及 `build-*.sh` 产物路径与 `MainActivity.kt` 覆盖逻辑
- [x] **P2-5**：编写可重复执行的自动化门禁脚本（IPC 前后端契约一致性校验脚本 + 双壳 `ui/` 零差异同步校验脚本），入库并接入 `.github/workflows/release.yml` CI 门禁

---

## 阶段 4：八大待完善功能按序攻坚（每项独立提交与测试）
- [x] **FEAT-1**：前端交互硬伤全面修复（触屏点屏先唤出控制栏不误暂停、聚合首页第 5 页后触屏/高分屏可继续加载、`goBack` 与 `Escape` 按层级关闭所有顶层弹窗与全屏、历史/收藏删除按钮触屏可见、全屏自动锁定横屏、`cover://` 配合前端实现真实豆瓣封面自愈）
- [x] **FEAT-2**：缓存与下载引擎升级（支持 `#EXT-X-KEY` AES-128 加密 HLS 分片解密缓存与导出、8GB 配额覆盖 HLS 子目录并真实统计失败分片、磁力离线任务持久化续传且已完成任务断网直读本地文件、切换播放及时释放 `STREAMS` 句柄）
- [x] **FEAT-3**：夸克/UC 云播深度完善与阿里云盘可用登录方案（云播临时目录自动容量/生命周期清理、多层子目录递归与分页、修复子目录视频转存 `pdir_fid`、阿里云盘支持通过 WebView `localStorage`/扫码接口提取 `refresh_token`）
- [x] **FEAT-4**：Android 原生能力真实现（`MainActivity.kt` + WebView 桥接真实屏幕常亮 `FLAG_KEEP_SCREEN_ON`、Android Keystore 加密存储凭据、APK 更新改走 `FileProvider` + `ACTION_VIEW` 系统安装器与 `REQUEST_INSTALL_PACKAGES`）
- [x] **FEAT-5**：Android TV 遥控器全链路适配（`LEANBACK_LAUNCHER` 与非触屏声明、卡片/频道/按钮 `tabindex` 与高对比焦点框、方向键二维空间焦点导航、播放器遥控器按键控制）
- [x] **FEAT-6**：弹幕与字幕源升级（B 站 Web 搜索接入实时 WBI 签名防 `-412`、OpenSubtitles 切换可用接口并支持 `.gz`/`.zip` 压缩字幕流内存解压）
- [x] **FEAT-7**：TVBox 源治理与 JS 源支持（清理内置纯 Spider 不可用源、修复 `count == 0` 告警可达性、评估并按可行性接入轻量纯 Rust JS 引擎运行 `drpy`/JS 源）
- [x] **FEAT-8**：其余网盘云播扩展（按公开协议可行性依次推进阿里云盘、天翼云盘、115、百度、迅雷、PikPak、移动云盘的分享解析与直链云播，每家配备本地 Mock 集成测试）

---

## 阶段 5：持续精进循环（永不收工）
- [~] **OPT-LOOP**：全仓多维度二次深度审计（稳定性 / 安全 / 正确性 / 量化性能 / 体验 / 工程化），新发现项按 P0/P1/P2 入队持续迭代
  - [x] **OPT-1（P1 稳定性）**：消除全仓生产源码中残留的 `.unwrap()` 潜在 panic 点（`cred.rs` `p.parent()`、macOS `power.rs` `CHILD.lock()`、`update.rs` `COM`/`LPT` 保留名校验）
  - [x] **OPT-2（P2 工程化）**：清零全仓 32 条存量 `clippy::all` 警告，实现 `cargo clippy --workspace --no-deps -- -D warnings` 零警告通过

---

## 受阻区（尝试 ≥3 种方案仍受阻时记录于此）
_当前无受阻项。_
