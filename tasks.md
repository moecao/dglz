# 任务拆解（对应 spec.md）

## T1 搜索聚合与速度排序
- [x] T1.1 `Vod.java` 增加瞬时 `speedMs`（getter/setter，不入 Parcel/Gson）。
- [x] T1.2 新增 `utils/VodAggregator.java`：`normalize()`、`merge()`。
- [x] T1.3 mobile `CollectFragment`：记录搜索耗时、累加全部结果、按聚合结果重建 `mSearchAdapter`、维护 `mGroupMap`。
- [x] T1.4 mobile `CollectFragment#onItemClick(Vod)`：多源聚合条目 → `VideoActivity.startAggregate()`，单源走原逻辑。
- [x] T1.5 leanback `CollectActivity` 记录耗时；leanback `CollectFragment` 的“全部”页聚合重建行；点击聚合条目 → `startAggregate()`。

## T2 播放器自动选源/逐级降级
- [x] T2.1 mobile + leanback `VideoActivity`：新增 `startAggregate()`、注入 `aggregate_sources`、`isAggregateMode()`、`isSiteChangeable()` 覆盖。
- [x] T2.2 `VodPlaybackHost` 增加 `isAggregateMode()` 默认方法。
- [x] T2.3 `VodPlaybackState` 增加 `aggregate` 标志并在 `reset()` 清理。
- [x] T2.4 `VodPlaybackController` 增加 `setAggregateSources()`。
- [x] T2.5 `VodFallbackPolicy`：聚合模式绕过 changeable 限制、放宽片名匹配、保证线路→源逐级切换与提示。
- [x] T2.6 自检：候选耗尽后仍执行原有按名搜索兜底，不出现死循环。

## T3 内置配置永久自动更新
- [x] T3.1 `BuiltinConfig`：`shouldRefresh()`、`refresh(type)`、`cachedVod()/cachedLive()`、刷新时间戳、LIVE 独立索引。
- [x] T3.2 `Startup/App`：启动异步刷新 + 12h 周期刷新。
- [x] T3.3 `BaseConfig`：内置源加载失败自动轮换到下一个；成功写缓存；离线优先缓存。

## T4 直播修复
- [x] T4.1 curl 实测候选直播列表，保留可用者写入 `LIVE_URLS`（含镜像）。
- [x] T4.2 `LiveConfig`：空分组/零频道视为失败并自动换源；`ensureLoaded` 异常轮换。
- [x] T4.3 直播默认 UA/Accept（必要时 Referer）注入播放请求头。

## T5 版本与构建
- [x] T5.1 `app/build.gradle`：`5.8.8-smart3` / `590`。
- [x] T5.2 构建 4 个 release APK（日志 `/tmp/tv_build3.log`，`BUILD SUCCESSFUL`）。
- [x] T5.3 校验签名、内置 so、类是否打包；更新交付目录 `/Users/xushunyang/Documents/Trae-CN/tv-fongmi-5.8.8-smart/`。
- [x] T5.4 输出验收说明与验证结果（curl 源可用性、构建结果、APK 列表）。

## 验证结果
- 版本校验：`versionCode=590`，`versionName=5.8.8-smart3`（aapt dump badging 双端均通过）。
- 构建：`BUILD SUCCESSFUL in 9m`，4 个 APK 已覆盖到交付目录。
- 签名：4 个 APK 均为 `CN=TV`，SHA-256 `c8a1feee...a0db0a5`，彼此一致。
- 内置模块：4 个 APK 均含 `libquickjs-wrapper.so`、`libxl_stat.so`、`libxl_thunder_sdk.so`。
- 代码打包：`builtin_refresh_at`、`aggregate_sources` 已确认存在于 leanback/mobile dex。
- 直播源实测：`vbskycn/iptv` 列表中 CCTV3/CCTV5/CCTV13 采样地址均返回 HTTP 200 且为合法 m3u8；旧 `gaotianliuyun/gao/list.txt` 已从默认直播源移除并做一次性迁移。

## 验证清单
1. 同名多源搜索 → 单一聚合封面（N个源）。
2. 聚合条目播放失败 → 自动切下一源，无需返回列表。
3. 单源搜索/单站 tab 行为与旧版一致。
4. 冷启动/12h 自动刷新内置 VOD/LIVE 配置；首源失败自动换镜像。
5. 直播主流频道可播放，源列表可自动轮换。
6. 4 个 APK 可安装且签名一致。
