# FongMi TV 5.8.8-smart 规格：聚合选源 + 源自动更新 + 直播修复

项目根：`/Users/xushunyang/Documents/Trae-CN/build-tv/TV`
版本：`5.8.8-smart2`（versionCode 589）→ 本次发布 `5.8.8-smart3`（versionCode 590）
交付目录：`/Users/xushunyang/Documents/Trae-CN/tv-fongmi-5.8.8-smart/`
双端：mobile / leanback × arm64-v8a / armeabi-v7a，共 4 个 APK

---

## 目标 1：搜索结果按片名聚合，自动用最快源播放，失败自动逐级降级

### 1.1 行为定义
- 搜索页“全部”tab 中，同名（归一化后）影视只显示 **一个封面条目**，角标显示 `N个源`。
- 该条目点击后，候选源按“搜索响应速度”升序（最快在前）启动播放。
- 播放/详情/线路/解析任意环节失败时，**无需用户返回列表**，自动按序切到下一个源；当前源内有多条线路时先换线路，再换源。
- 所有候选源耗尽后才提示错误，并保留原有“按片名再搜索兜底”逻辑。
- 单源结果仍走原来的直接播放路径（不改变现有个体行为）。

### 1.2 新增文件
**`app/src/main/java/com/fongmi/android/tv/utils/VodAggregator.java`**
- `public static String normalize(String name)`
  - 去首尾空白、全角转半角、去标点/空格；去掉常见后缀：`第xx集`、`更新至xx集`、`HD/BD/TC/TS/4K/1080P/720P`、`国语/粤语/英语/中字/字幕`、年份括号；统一小写；用 `Trans.s2t` 做繁简归一。
- `public static List<Vod> merge(List<Vod> items)`
  - `LinkedHashMap<String, List<Vod>>` 按 `normalize(vod.getName())` 分组（空名不聚合）。
  - 每组生成一个代表 `Vod`：保留首个非空封面、片名、年份/备注；`setSite(Site.get("all", "聚合"))`；`setRemarks("N个源")`；`setId("agg:" + 归一化名的 hash)`。
  - 组内候选按 `vod.getSpeedMs()` 升序稳定排序。
- `public static List<Vod> candidates(String key, Map<String, List<Vod>> groups)`（简单查表，或由调用方直接维护 Map）

**`Vod.java`（修改）**
- 新增瞬时字段 `private long speedMs = Long.MAX_VALUE;` 与 `getSpeedMs()/setSpeedMs(long)`。
- 不加 `@SerializedName`、不写入 Parcel（仅进程内用于排序）。

### 1.3 搜索页改造
**mobile：`app/src/mobile/java/com/fongmi/android/tv/ui/fragment/CollectFragment.java`**
- 新增字段：
  - `private long mSearchStart;`
  - `private final List<Vod> mAllResults = new ArrayList<>();`
  - `private final Map<String, List<Vod>> mGroupMap = new HashMap<>();`
- `search()`：调用 `mViewModel.searchContent(...)` 前记录 `mSearchStart = SystemClock.elapsedRealtime()`。
- `setCollect(Result result)`：
  - 对 `result.getList()` 每个 Vod 设置 `speedMs = now - mSearchStart`。
  - 原 per-site tab 逻辑保持不变。
  - “全部”tab：把结果累加到 `mAllResults`，调用 `VodAggregator.merge(mAllResults)` 重建 `mGroupMap`，`mSearchAdapter.setItems(merged)`（替代当前 `addAll`）。
- `onItemClick(Vod item)`：
  - `List<Vod> group = mGroupMap.get(item.getId())`；
  - 若 `group != null && group.size() > 1` → `VideoActivity.startAggregate(requireActivity(), group)`；
  - 否则保持现有 `VideoActivity.collect(...)` 路径。
- `onDestroyView()` 清理 `mAllResults/mGroupMap`。

**leanback：`app/src/leanback/java/com/fongmi/android/tv/ui/activity/CollectActivity.java` + `.../ui/fragment/CollectFragment.java`**
- `CollectActivity`：`getSearch().observe` 中，对“全部”页仍调用 `getFragment().addVideo(result.getList())`，但额外传递结果到达时间；实现方式：在 Result 到达时给 Vod 写 `speedMs`（`SystemClock.elapsedRealtime() - mSearchStart`）。
- `CollectFragment`：
  - 当 `mCollect.getSite().getKey().equals("all")` 时，维护 `mAllResults` 与 `mGroupMap`，每次新增结果后 `mAdapter.clear()`、`mLast = null`、按 `VodAggregator.merge(mAllResults)` 重建行。
  - `onItemClick(Vod item)`：同 mobile，`group.size() > 1` → `VideoActivity.startAggregate(requireActivity(), group)`。

### 1.4 播放器改造
**`app/src/mobile/java/com/fongmi/android/tv/ui/activity/VideoActivity.java` 与 `app/src/leanback/.../VideoActivity.java`**
- 新增静态入口：
  ```java
  public static void startAggregate(Activity activity, List<Vod> candidates)
  ```
  - 首选 = `candidates.get(0)`；`key/id/name/pic` 取自首选；
  - `intent.putParcelableArrayListExtra("aggregate_sources", new ArrayList<>(candidates.subList(1, candidates.size())))`；
  - 启动本 Activity。
- `setViewModel()` 内、`mVod = mViewModel.createPlaybackController(this)` 之后：读取 `aggregate_sources`（为空则忽略），调用 `mVod.setAggregateSources(list)`。
- 新增 `public boolean isAggregateMode()`：`getIntent().hasExtra("aggregate_sources")`。
- 重写 `isSiteChangeable()`：`isAggregateMode() || getSite().isChangeable()`。

**`app/src/main/java/com/fongmi/android/tv/playback/vod/VodPlaybackHost.java`**
- 新增 `default boolean isAggregateMode() { return false; }`。

**`app/src/main/java/com/fongmi/android/tv/playback/vod/VodPlaybackState.java`**
- 新增 `boolean aggregate`；`isAggregate()/setAggregate(boolean)`；`reset()` 置 false。

**`app/src/main/java/com/fongmi/android/tv/playback/vod/VodPlaybackController.java`**
- 新增：
  ```java
  public void setAggregateSources(List<Vod> items) {
      if (items == null || items.isEmpty()) return;
      state.setAggregate(true);
      state.setAutoFallback(true);
      state.setSelectFirstSource(false);
      state.setSources(new ArrayList<>(items));
  }
  ```

**`app/src/main/java/com/fongmi/android/tv/playback/vod/VodFallbackPolicy.java`**
- `fallbackToNextLineOrSource()`：判断改为 `if (!host.isSiteChangeable() && !state.isAggregate()) return;`
- `isPass(Site)`：`if (state.isAutoFallback() && !state.isAggregate() && !item.isChangeable()) return false;`
- `mismatch(Vod)`：聚合模式下使用 `VodAggregator.normalize(item.getName())` 与 `normalize(keyword)` 相等判断，避免片名后缀导致误过滤。
- `nextSource()`：切换前通过 `host.showSwitchSource(item)` 提示；保证“当前源 → 下一源”连续无缝。
- 自动搜索兜底仍保留（候选耗尽后按片名搜索）。

### 1.5 行为验收
- 搜同一片名，有 ≥2 个源时，“全部”只出现一个条目并标注 `N个源`。
- 点击后直接播放；断网/坏源时自动切到下一个源，无需用户返回。
- 单源结果与 per-site tab 行为不变。

---

## 目标 2：内置源配置永久全自动更新

### 2.1 现状
`BuiltinConfig` 已有 `VOD_URLS / LIVE_URLS / getPreferred / rememberSuccess / nextVod / nextLive`，但缺少“定时刷新 + 失败轮换 + 缓存兜底”的完整闭环。

### 2.2 修改
**`app/src/main/java/com/fongmi/android/tv/api/BuiltinConfig.java`**
- 新增常量：
  - `PREF_REFRESH_AT = "builtin_refresh_at"`
  - `REFRESH_INTERVAL = 12h`
  - `PREF_VOD_CACHE = "builtin_vod_cache"`、`PREF_LIVE_CACHE = "builtin_live_cache"`
- 新增 `public static boolean shouldRefresh()`：冷启动且 `now - getLong(PREF_REFRESH_AT) > 12h` 返回 true。
- 新增 `public static String refresh(int type)`（后台线程执行）：
  - 从 `getPreferred()`（VOD）/`liveDefault()`（LIVE）开始遍历内置 URL；
  - `OkHttp.newCall(url)`，10 秒超时；HTTP 2xx 且 body 非空且可被 `Json.isObj`（VOD）或含 `#genre#`/`#EXTM3U`（LIVE）解析 → 视为成功；
  - 成功：把 body 写入 `Prefers` 缓存键、`BuiltinConfig.rememberSuccess(url)`、记录 `PREF_REFRESH_AT`，返回 body；
  - 失败：`nextVod(url)` / `nextLive(url)` 继续，直到全部失败；全部失败保留旧缓存并返回 null。
- 新增 `public static String cachedVod()/cachedLive()` 供离线兜底使用。

**`app/src/main/java/com/fongmi/android/tv/Startup.java`（或 `App.java` 启动任务）**
- 应用启动后 `Task.execute(() -> { if (BuiltinConfig.shouldRefresh()) { BuiltinConfig.refresh(0); BuiltinConfig.refresh(1); } })`。
- 应用存活期间用 `App.postDelayed` 每 12h 再执行一次 `BuiltinConfig.refresh(0/1)`（“永久自动更新”）。
- 新增 `BuiltinConfig.schedule()` 负责该循环；`Startup` 调用一次。

**`app/src/main/java/com/fongmi/android/tv/api/config/BaseConfig.java`（VOD/LIVE 共用加载逻辑）**
- 加载失败回调中：若当前 URL 属于 `BuiltinConfig.isBuiltin(url)`，自动 `BuiltinConfig.nextVod/nextLive` 并重新 `load`（限制遍历一轮，防死循环）。
- 加载成功回调中：`BuiltinConfig.rememberSuccess(url)` + 写缓存。
- 网络不可用时优先使用 `cachedVod()/cachedLive()`（若 BaseConfig 已有 json 缓存字段则直接复用，避免破坏现有逻辑）。

### 2.3 验收
- 首次安装可开箱加载直连接口配置。
- 首源返回 404/超时，自动换下一内置镜像，用户无感知。
- 断网重启仍能用上次缓存配置，界面不空白。
- 12h 后或重启后自动尝试更新，无需手动操作。

---

## 目标 3：直播几乎全部无法播放

### 3.1 根因（已确认）
- 默认直播源 `gaotianliuyun/gao/list.txt` 可下载（HTTP 200，16KB），但其中频道地址大量为运营商旧 IPTV 地址，已失效；且无 UA/Referer，部分源拒绝播放。
- 目前 `LIVE_URLS` 只有单一列表的 raw/CDN 镜像，没有真正多列表轮换。

### 3.2 修改
**`BuiltinConfig.LIVE_URLS`**
- 替换为经 curl 实测可访问、内容可解析的多份维护中列表（实施时逐条 `curl -sI/-s` 验证后保留）：
  1. `https://raw.githubusercontent.com/ssili126/tv/main/itvlist.txt`
  2. `https://live.fanmingming.com/tv/m3u/ipv4.m3u`
  3. `https://raw.githubusercontent.com/iptv-org/iptv/master/streams/CN.m3u`
  4. 对应 jsDelivr/ghproxy 镜像各一条
- 加载失败自动轮换到下一份；成功记录 `rememberSuccess`（需为 LIVE 单独建 `PREF_LIVE_INDEX`，避免与 VOD 索引串用）。

**`app/src/main/java/com/fongmi/android/tv/api/config/LiveConfig.java`**
- `parseText(...)` 后若 `live.getGroups().isEmpty()`（或频道总数为 0），视为该源不可用：自动调用下一个内置直播 URL 重新加载；全部失败才展示原有错误。
- `ensureLoaded()` 捕获异常后同样尝试轮换。

**直播播放头**
- `app/src/main/java/com/fongmi/android/tv/api/LiveApi.java` / 播放器请求头：
  - 当频道/线路未显式配置 Header 时，默认加 `User-Agent: okhttp/4.12.0`、`Accept: */*`；对已知需要 Referer 的域名加对应 Referer。
  - 确认 `PlayerManager` 对 live 的 `DefaultHttpDataSource.Factory` 使用这些 header（已有 `Result.getHeaders()` 路径则复用）。

### 3.3 验收
- 打开直播，央视/卫视主流频道可播放；单频道失败时可切线路。
- 直播源列表可自动更新/轮换，不会一直停留在已失效列表。

---

## 构建与验证
1. 修改 `app/build.gradle`：`versionName "5.8.8-smart3"`、`versionCode 590`。
2. 构建（必须 `dangerouslyDisableSandbox=true`，前置 JAVA_HOME）：
   ```
   JAVA_HOME=/Users/xushunyang/Documents/Trae-CN/build-tv/jdk-21.0.5+11/Contents/Home ./gradlew :app:assembleMobileRelease :app:assembleLeanbackRelease -x :catvod:extractReleaseAnnotations -x lintVitalAnalyzeLeanbackRelease -x lintVitalAnalyzeMobileRelease -x lintVitalLeanbackRelease -x lintVitalMobileRelease -x lintVitalReportLeanbackRelease -x lintVitalReportMobileRelease -Dkotlin.compiler.execution.strategy=in-process --offline
   ```
   日志 `/tmp/tv_build3.log`；成功标志 `BUILD SUCCESSFUL`。
3. 校验 4 个 APK 签名与内置 so（`libquickjs-wrapper.so`、`libxl_stat.so`、`libxl_thunder_sdk.so`），复制到交付目录并覆盖旧包。
4. 构建前用 curl 验证所有内置 VOD/LIVE URL 返回 2xx；构建后 grep/apkanalyzer 确认新类与方法已打包。
