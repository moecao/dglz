# PERF

Baseline vs optimized (median / p95, >=5 runs). Verification levels: [compiled] [unit-tested] [mock-bench] [live-window] [manual-hw].

## Environment
- GPU: AMD Radeon RX 6600M (single physical GPU; dual-GPU switching cannot be tested here)
- Rust 1.100.1, Tauri 2.12.7, WebView2 158.0.4370.45

## Baseline (v6.1.4)
## Baseline v6.1.4 - cold start [live-window, bench build, 5 runs, no timeouts]

| metric | median | p95 |
|---|---|---|
| window debuggable | 297 ms | 317 ms |
| FCP | 148 ms | 216 ms |
| first cover loaded | 462 ms | 580 ms |
| cover grid appears (>=20 imgs) | 20.4 s | 21.6 s |
| in-view covers all loaded | 30.0 s | 33.3 s |

Raw: benchmarks/baseline_cold_v6.1.4.json (script: benchmarks/cold_start.js). Network: this machine only reaches mirror#1, so numbers depend on live third-party sites and vary by network.

Caveat: the ~20 s grid delay is suspected to be the 86-site category scan, NOT yet confirmed by per-stage timing.

Not yet baselined: search, detail, TTFF, line switching, scroll FPS, memory/handles.

## Baseline v6.1.4 - cold API timeline [live-window, bench build, 1 run, needs 5-run median]

| call | start | duration | result |
|---|---|---|---|
| loadConfig | 83 ms | 2472 ms | ok |
| aggregateHome | 2558 ms | 16015 ms | ok (classes only) |
| aggregateQuickHome | 2559 ms | 5004 ms | FAILS (parallel, not awaited by UI) |
| aggregateList(movie) | 18574 ms | 3720 ms | ok, 140 items |
| updateCheck | 18581 ms | 7625 ms | ok |

Conclusion: the ~20 s cover-grid delay is the UI waiting for aggregateHome (86-site category scan). Raw: benchmarks/baseline_timeline_v6.1.4.txt

## Opt 1 - discover() scans all sites concurrently [live-window, bench build, 5 runs vs baseline]

| metric | baseline median/p95 | opt1 median/p95 |
|---|---|---|
| window debuggable | 297/317 ms | 316/321 ms (noise) |
| FCP | 148/216 ms | 140/156 ms (noise) |
| first cover | 462/580 ms | 520/574 ms (noise) |
| cover grid appears | 20.4/21.6 s | 8.3/11.3 s |
| in-view covers loaded | 30.0/33.3 s | 22.8/26.3 s |

Remaining bottleneck: cover image loading (~23 s). Cause not yet located. Not yet fault-injected (slow-site behaviour untested). Raw: benchmarks/opt1_cold.json

## Cover module (frozen) - cold/hot, resilience, fallback

| metric | before (opt1) | after | level |
|---|---|---|---|
| cover cold start, 5 runs | 15.3 s | 702 ms | [live-window, bench build] |
| cover hot start (covercache kept), 5 runs | n/a | 7 ms | [live-window, bench build] |

Earlier 5 ms "hit" was a false positive (probe timing); fixed and re-measured with 5 cold + 5 hot runs (raw: benchmarks/coldhot.js output).

### Cold-start breakdown (curl, 5 runs, one real cover URL on img.ukuapi88.com, 13 KB)
| stage | typical |
|---|---|
| DNS | 5-9 ms |
| TCP connect | ~0 ms |
| TLS handshake | 450-620 ms |
| first byte after TLS | +250 ms |
| total | 0.8-2.2 s (varies) |

Conclusion: the ~0.7 s cold cost is upstream TLS + first byte on the image host, not local queueing or our code. Not worth deeper work here. Whether TLS is reused across covers on one host was NOT measured.

### Resilience and fallback [live-window unless noted]
- Dead link (404): returns local SVG poster, 200, with title; second request 192 ms (negative cache), first 5.6 s (3 jittered attempts, upstream slow).
- Literal private IP (192.168.x), loopback (127.0.0.1): SVG fallback in 2-3 ms, never reaches network.
- Non-image body (HTML): SVG fallback.
- Page: 18/18 cover imgs loaded, 0 broken. new Image() on dead/private URL: onload fires (300 px SVG), 0 onerror.
- Detail page: good cover w=270 with title param; dead cover ends as 300 px SVG (needs up to ~14 s to finish retries, never broken).
- ETag exposed to the page (Access-Control-Expose-Headers) [live-window]. 304 on If-None-Match [unit-tested]: WebView2 does not revalidate custom-protocol responses, and a manual header triggers CORS preflight, so it cannot be shown in the window.
- Redirect to private IP [unit-tested only: redirect_to_literal_private_ip_is_rejected]. NOT live-verified: httpbin.org and httpbingo.org both time out from this machine.
- Tests: 68 pass, 4 ignored (network), 6 cover; clippy 0 warnings; ui tests pass.

Known limitation: a redirect to a hostname that resolves to a private IP is stopped by the DNS resolver (SafeResolver), covered by existing proxy tests, not re-tested live.

## Preview build smoke (release profile, real window) [live-window]
Binary under test = same code as the installer. Installed copy differs from the build output by 3 bytes (Tauri bundle-type marker UNK -> NSS). The shipped exe has no `remote-debugging-port`; the test binary was built separately with the bench config overlay (CDP only there).

| step | result |
|---|---|
| home | 162 cards, 0 broken imgs |
| search 流浪地球 | 4 results |
| detail | 4 lines, opens |
| first frame, default line | 21.5 s before fix -> 9.0 s after fix (one run each, network-dependent) |
| playback advances | yes (0.5 s -> 6.5 s in 6 s, 1282x502) |
| line switch | ok, first frame 9.0 s (one run) |
| JS errors | none |

### Bug found and fixed in smoke
Detail page defaulted to line 0 even when its first episode is a share-page URL that needs resolveParse. That took ~20 s and failed with "自动解析失败" while a direct m3u8 line sat next to it. Same behaviour exists in the Electron original (not a port regression). Fix: default to the first line whose first episode is directly playable (`bestLineIndex`), and keep the user's chosen line by id when lines re-sort.

### Not verified
- Episode switch: not exercised live. 流浪地球 has 1 episode; 庆余年 (36 eps) could not start because its m3u8 host timed out from this machine (curl: no response in 14 s).
- Search result covers: empty for both titles tested. The site's search API returned no `vod_pic` for them (same `wd`+`pg` request as the Electron version), so this is a data gap, not a render bug.
- Install -> upgrade -> uninstall: only silent install and launch were tested; uninstall and upgrade not yet.
- Single runs only for the timings above; no 5-run median.

## 阶段 2 真机窗口实测（bench 版 + CDP + typeperf，2026-11-30）

测试对象：当前代码编出的 bench 版（带 CDP 端口，仅用于测试，不随安装包发布）。每项为单机单次或少量重复，不是统计结论。

| 项目 | 结果 | 结论 |
|---|---|---|
| 严格 CSP | Console / Log 0 条报错；`cover.localhost` 封面 15 张已加载 | 通过 |
| `switchPage` 同步耗时 | 中位数约 1.5ms | 通过 |
| `switchPage` 到下一帧绘制 | 中位数 7~10ms（一次复测出现 16.2ms，疑为噪声，未再复现） | 通过（<16ms） |
| 首次进入「设置」页 | 51~55ms，其中样式重算 41.6ms；之后 <2ms | **未达标，原因未定位**。试过空闲预布局、二维码异步解码，均无效，已回退 |
| 切页后滚动位置 | 700 → 700 | 通过 |
| 滚动帧率 | 55~60fps，>33ms 的帧 0~1 个 | 通过 |
| 悬浮导航 | 向下滚动后隐藏；贴边立即呼出；离开 750ms 后收起；图钉固定后不隐藏，偏好已写入 state | 通过 |
| 「电视剧」子类 | 港剧排第一，点开可拉出片源（15 张卡） | 通过。实测发现站点分类名是「港澳剧」，原先没归入港剧，已加别名并补单测 |
| 起播首帧（流浪地球，真实窗口） | 约 9.1s / 11.7s，另有一轮 15s 内未起播 | **未达标** |
| 首帧瓶颈 | 代理追踪：DNS 0ms（缓存命中），上游 `hd.lz-cdn18.com` 的 send 耗时 0.2~2.0s 波动；首个 m3u8 请求跑满 hls.js 4s 清单超时后重试 | 瓶颈在上游响应与 m3u8→密钥→分片串行链 |
| m3u8 请求对冲（1.2s） | 三轮 9.1s / 11.7s / 未起播，无改善 | 已回退（`4cf16c7`） |
| 硬解 | WebView2 报告 `video_decode: enabled`，GPU 为 AMD Radeon RX 6600M；播放时进程树 `Video Codec 0` 峰值 5.1%，`Video Decode 1` 为 0；234 帧丢 0 帧；`HW_DECODE_PROFILES` 返回 0 项 | **间接证据支持硬解，未做关闭硬解的对照，不能算实证** |
| EcoQoS 解除 | 代码已提交（`7999e16`、`f96312b`），**未验证** `SetProcessInformation` 对 msedgewebview2.exe 是否返回成功 | 待测 |

### 尚未完成
- 首帧 9~11s 的根因（上游慢 vs. 串行链）需要用本地 Mock 靶场隔离上游变量后才能确定，目前只能说瓶颈不在 DNS/连接。
- 慢但可用线路（如 3.2s TTFB）是否被 2.5s 起播熔断误杀，需要 Mock 验证；在此之前不调熔断阈值。
- 播放中途切线保持进度：代码已补 startPosition 与倍速恢复，未在真机验证。
- 阶段 3、4（Mock 靶场、v6.2.0 安装包、500 次切线、200 次搜索、2 小时浸泡）均未开始。
