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
- 第 12 条（aggregateQuickHome 后台探测无取消机制）—— **部分改善，未完全解决**：每个探测任务自带 20s `tokio::time::timeout` 兜底，不再无限挂起；
  但 `quick_home()` 外层每波次 10s 截止后仍在跑的探测任务不会被显式取消，会继续消耗网络直到自然到期（20s）或完成——是"浪费已失效请求"而非原始描述的"任务泄漏"。
  需要引入取消令牌才能完全解决，属于架构改动，本轮未动（范围外建议，见本次收尾报告）。[reasoned-only，未做真机对照]
- 新增发现：详见 `CHANGELOG.md` 2026-11-30 批次01 的 #1（sync.rs 同步排序可被超界数值永久污染）与 #2（state.rs 偏好设置无服务端边界校验）。
