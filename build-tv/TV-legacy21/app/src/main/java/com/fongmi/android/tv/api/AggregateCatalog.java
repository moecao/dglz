package com.fongmi.android.tv.api;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Class;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Vod;
import com.github.catvod.utils.Prefers;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.Callable;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorCompletionService;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.regex.Pattern;

public class AggregateCatalog {

    // 置顶硬分类：无论源是否可用都保留，且永远排在最前
    public static final String MOVIE_ID = "aggregate_pinned_movie";
    public static final String TV_ID = "aggregate_pinned_tv";
    public static final String MOVIE_NAME = "电影";
    public static final String TV_NAME = "电视剧";
    // 由内置 4K 源的剧集分类合成的分类名
    public static final String UHD_TV_NAME = "4K电视剧";
    // 记住上次一条能快速出片的线路，下次启动优先用它，直接秒开置顶分类
    private static final String PREF_LAST = "aggregate_pinned_last_";

    private static final int BATCH_SIZE = 8;
    // 置顶分类每次滚动只追加 12 部，避免一次塞入太多导致卡顿
    private static final int PAGE_SIZE = 12;
    // 和 mac 端一致：任意线路先返回少量有效封面就立即展示，不再等凑满 12 部
    private static final int FAST_ACCEPT = 6;
    // 置顶分类最多扫描的源数量；多线路并行，命中一条即可秒开
    private static final int MAX_PAGES = 6;
    // 首屏最多等待的时间，用于没有“电影”分类的站点集合
    private static final long FAST_TIMEOUT = 2500L;
    // 首屏只出「电影/电视剧」：电影封面没铺满前，其余分类至少延后这么久再放出，避免抢首屏
    private static final long FULL_TYPES_DELAY = 6000L;
    // 首屏凑够多少个含“电影/电视剧”的站点就立即出内容
    private static final int BASE_SITE_COUNT = 3;
    private static final ExecutorService EXECUTOR = Executors.newFixedThreadPool(16);
    // 分类内容请求使用独立线程池，避免首屏/后台补全时被大量站点首页任务排队阻塞（线程池饥饿会导致首页加载不出来）
    private static final ExecutorService CATEGORY_EXECUTOR = Executors.newCachedThreadPool();
    private static final Object CACHE_LOCK = new Object();
    private static final Map<String, List<SourceType>> TYPE_SOURCES = new LinkedHashMap<>();
    private static final Map<String, String> TYPE_NAMES = new HashMap<>();
    private static final Map<String, List<Vod>> CATEGORY_CACHE = new HashMap<>();
    // 分类分页扫描进度与累计结果：重试时从上次停下的源继续，把慢源也能扫到
    private static final Map<String, Integer> TYPE_SCAN_OFFSET = new HashMap<>();
    private static final Map<String, LinkedHashMap<String, Vod>> TYPE_POOL = new HashMap<>();
    // 同一分类页的抓取共享任务，页面重试只会等待同一个任务，不会把请求打断
    private static final Map<String, CompletableFuture<List<Vod>>> CATEGORY_JOBS = new HashMap<>();
    private static final List<Runnable> LISTENERS = new CopyOnWriteArrayList<>();
    // 置顶分类的预取结果、已预取的源与完成数量
    private static final Map<String, List<Vod>> EARLY = new HashMap<>();
    private static final Map<String, Set<String>> EARLY_SITES = new HashMap<>();
    private static final Map<String, Integer> EARLY_DONE = new HashMap<>();
    // 置顶分类的分页状态
    private static final Map<String, PinnedState> PINNED = new HashMap<>();

    private static final String[] MOVIE_WORDS = {"电影", "電影"};
    private static final String[] TV_WORDS = {"电视剧", "電視劇", "连续剧", "連續劇", "剧集", "劇集"};
    // 首屏基础分类只认这些标准名称，细分分类留到后台补全，避免一上来几十个分类
    private static final String[] MOVIE_EXACT = {"电影", "電影", "电影片", "電影區", "电影区"};
    private static final String[] TV_EXACT = {"电视剧", "電視劇", "连续剧", "連續劇", "电视连续剧", "電視連續劇", "剧集", "劇集"};
    private static final String[] VARIETY_EXACT = {"综艺", "綜藝", "综艺片", "綜藝片", "综艺节目", "綜藝節目", "综艺频道", "綜藝頻道"};
    private static final String[] ANIME_EXACT = {"动漫", "動漫", "动漫片", "動漫片", "动画", "動畫", "动画片", "動畫片"};
    private static final String[] DOC_EXACT = {"纪录片", "記錄片", "记录片", "紀錄片", "记录", "紀錄"};
    // 首屏分类芯片的预设顺序：保证一行先铺满，不留大片空白误导用户「没有更多分类」
    private static final String[] PRESET_ORDER = {
            "电影", "电视剧", "4K电影", "4K电视剧", "综艺", "动漫", "纪录片",
            "动作片", "喜剧片", "爱情片", "科幻片", "恐怖片",
            "剧情片", "战争片", "国产剧", "欧美剧", "日韩剧", "港台剧", "海外剧"
    };
    private static final String[] ADULT_WORDS = {
            "成人", "色情", "情色", "av", "porn", "sex", "18禁", "伦理", "三級", "三级", "成人影院", "成人专区", "激情", "性爱", "淫", "色",
            "福利", "网红", "主播", "写真", "套图", "丝袜", "尤物", "女神", "模特", "私密", "秀人", "尤果", "推女神", "dgc套图",
            "尤蜜荟", "模特学院", "尤物馆", "优星馆", "蜜桃社", "嗲味", "星乐园", "花颜", "微女郎", "糖果画报", "花漾",
            "星颜社", "画语界", "波罗社", "魅影社", "哔哔图", "情趣", "自拍", "偷拍", "午夜", "夜色"
    };

    // 电影分类里带这些标记的通常是剧集
    private static final Pattern SERIES_MARK = Pattern.compile("第\\s*[0-9一二三四五六七八九十百千]+\\s*[集话話]|全\\s*\\d+\\s*集|更新至|更新到|已完结|已完結|EP\\s*\\d+|第\\s*\\d+\\s*季", Pattern.CASE_INSENSITIVE);

    private static List<Class> lastTypes = new ArrayList<>();
    private static String configKey = "";
    private static Result homeCache;
    private static volatile long firstPublishAt;
    private static volatile long discoverAt;
    private static final java.util.concurrent.atomic.AtomicBoolean DISCOVERING = new java.util.concurrent.atomic.AtomicBoolean();

    public static void addListener(Runnable listener) {
        if (listener != null && !LISTENERS.contains(listener)) LISTENERS.add(listener);
    }

    public static void removeListener(Runnable listener) {
        LISTENERS.remove(listener);
    }

    public static List<Class> getTypes() {
        synchronized (CACHE_LOCK) {
            if (lastTypes.isEmpty()) return pinnedTypes();
            return copyTypes(lastTypes);
        }
    }

    /**
     * 首屏：先硬造“电影/电视剧”两个置顶分类，并尽快找到一条拥有 12 部以上带封面影片的线路铺满电影；
     * 其余站点在后台继续扫描，完成后增量补全全部分类芯片。
     */
    public static Result homeContent() {
        String requestKey = ensureConfig();
        synchronized (CACHE_LOCK) {
            if (homeCache != null) return copyHome(homeCache);
        }

        List<Site> sites = cmsSites();
        android.util.Log.i("SYCAGG", "home start cms=" + sites.size() + " all=" + VodConfig.get().getSites().size());
        if (sites.isEmpty()) return baseResult();

        ExecutorCompletionService<HomeResult> service = new ExecutorCompletionService<>(EXECUTOR);
        for (Site site : sites) service.submit(() -> {
            try {
                return new HomeResult(site, SiteApi.homeContent(site));
            } catch (Exception e) {
                return null;
            }
        });

        List<HomeResult> collected = new ArrayList<>();
        long start = System.currentTimeMillis();
        int done = 0;
        int baseSites = 0;
        resetPinned();
        // 上次验证过能快速出片的线路先预取，通常进入分类时已经铺满
        prefetchRemembered();
        // 首屏优先等“电影/电视剧”：已找到基础版块就最多等 2.5 秒铺封面；
        // 还没找到时放宽到 6 秒，避免只拿到细分分类的源就仓促出首页
        while (done < sites.size()) {
            long limit = start + (baseSites > 0 ? FAST_TIMEOUT : 6000L);
            // 和 mac 端一致：已有线路返回电影封面就立即出首页，不再等其它站点
            if (baseSites > 0 && earlyCount(MOVIE_ID) >= FAST_ACCEPT) break;
            // 已收集到足够的首页电影推荐就立即出首页，不必死等 3 条带电影分类的线路
            if (countRecommend(collected, MOVIE_NAME) >= FAST_ACCEPT) break;
            // 分段轮询，便于预取一到就退出等待
            long remain = Math.min(limit - System.currentTimeMillis(), 200L);
            if (remain <= 0) break;
            Future<HomeResult> future;
            try {
                future = service.poll(remain, TimeUnit.MILLISECONDS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            if (future == null) continue;
            done++;
            HomeResult home = get(future);
            if (home == null) continue;
            collected.add(home);
            if (hasBaseType(home)) baseSites++;
            startPinnedPrefetch(home);
            if (baseSites >= BASE_SITE_COUNT) break;
            // 已收集到足够的首页电影推荐就立即出首页，首屏不再空转等分类站点
            if (countRecommend(collected, MOVIE_NAME) >= FAST_ACCEPT) break;
        }

        // 一个站点都没返回时兜底等待，避免空分类导致首页无法显示
        if (collected.isEmpty()) {
            long hardDeadline = start + 8000L;
            while (done < sites.size()) {
                long remain = hardDeadline - System.currentTimeMillis();
                if (remain <= 0) break;
                Future<HomeResult> future;
                try {
                    future = service.poll(remain, TimeUnit.MILLISECONDS);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    break;
                }
                if (future == null) break;
                done++;
                HomeResult home = get(future);
                if (home == null) continue;
                collected.add(home);
                startPinnedPrefetch(home);
                if (hasBaseType(home)) break;
                if (countRecommend(collected, MOVIE_NAME) >= FAST_ACCEPT) break;
            }
        }

        // 和 mac 端一致：只等最先返回的少量封面，不阻塞首页
        if (!collected.isEmpty()) {
            // 已有推荐位兜底，这里只给最快的分类预取留一点宽限，避免首屏空转
            waitPinned(MOVIE_ID, FAST_ACCEPT, 400L);
            seedPinned();
        }

        Result home = publishBase(requestKey, collected);
        if (home == null) return baseResult();
        // publishBase 建立分类→线路映射之后才能补齐；首次启动必须在这里补，否则首页只有一部
        if (home.getList().size() < FAST_ACCEPT) {
            List<Vod> full = pinnedContent(MOVIE_ID, "1");
            if (full.size() > home.getList().size()) home.setList(full);
        }
        synchronized (CACHE_LOCK) {
            // 首屏影片太少时不缓存，避免把「只有一部」的残缺结果缓存住导致后续一直不刷新
            if (requestKey.equals(configKey) && home.getList().size() >= FAST_ACCEPT) homeCache = copyHome(home);
        }
        // 预取不足时后台继续补齐，用户滚动时无需等待
        ensurePinnedAsync(MOVIE_ID);
        ensurePinnedAsync(TV_ID);

        int remaining = sites.size() - done;
        if (remaining > 0) {
            List<HomeResult> snapshot = new ArrayList<>(collected);
            // 放到独立线程消费结果，避免排在一堆站点请求后面导致分类迟迟不补全
            CATEGORY_EXECUTOR.execute(() -> complete(requestKey, service, snapshot, remaining));
        }
        return copyHome(home);
    }

    private static void complete(String requestKey, ExecutorCompletionService<HomeResult> service, List<HomeResult> collected, int remaining) {
        int pending = 0;
        for (int i = 0; i < remaining; i++) {
            HomeResult home = null;
            try {
                home = service.take().get();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            } catch (ExecutionException ignored) {
            }
            if (home != null) collected.add(home);
            // 每拿到几个站点就刷新一次分类芯片，让其它分类逐步出现，而不是等全部扫完
            if (++pending >= 6) {
                pending = 0;
                refresh(requestKey, collected);
            }
        }
        refresh(requestKey, collected);
    }

    private static void refresh(String requestKey, List<HomeResult> collected) {
        // 电影封面未铺满前只保留「电影/电视剧」两个硬分类，
        // 其余分类等电影首屏就绪或超过宽限时间后再放出，避免一上来就是几百个分类。
        Result home = publish(requestKey, new ArrayList<>(collected), false, !fullTypesReady());
        if (home == null) return;
        synchronized (CACHE_LOCK) {
            if (!requestKey.equals(configKey)) return;
            // 后台刷新保留已铺好的首屏封面，避免再次进入首页时列表变空
            if (home.getList().isEmpty() && homeCache != null && !homeCache.getList().isEmpty()) {
                home.setList(new ArrayList<>(homeCache.getList()));
            }
            homeCache = copyHome(home);
        }
        notifyListeners();
    }

    /**
     * 手机端首页：即时结果出来后，再等「电影」置顶池铺满一页并用整页影片替换首屏列表。
     * 这样首屏就是 12 部以上，后续滚动翻页也用同一个池子的第 2、3… 页，不会滚到底没内容。
     */
    public static Result homeContentRich() {
        Result home = homeContent();
        if (home == null || home.getTypes().isEmpty()) return home;
        PinnedState state = pinnedState(MOVIE_ID);
        if (poolSize(state) < PAGE_SIZE && pinnedSources(MOVIE_ID).size() < 8) {
            requestDiscover();
            waitSources(MOVIE_ID, 8, 3500L);
        }
        requestFill(MOVIE_ID, PAGE_SIZE);
        waitPool(state, PAGE_SIZE, 4000L);
        List<Vod> slice = pinnedSlice(MOVIE_ID, 1);
        if (slice.size() > home.getList().size()) home.setList(new ArrayList<>(slice));
        return home;
    }

    /** 手机端首页滚动翻页时使用的置顶分类 id（与首屏列表同一个池子）。 */
    public static String movieTypeId() {
        return MOVIE_ID;
    }

    public static Result categoryContent(String typeId, String page) {        ensureConfig();
        if (isPinned(typeId)) {
            List<Vod> items = pinnedContent(typeId, page);
            Result result = Result.list(items);
            // 明确告诉列表已到末页，避免滚动到底反复请求
            int current = Math.max(1, parseInt(page));
            if (items.isEmpty()) result.setPageCount(Math.max(1, current - 1));
            else if (items.size() < PAGE_SIZE) result.setPageCount(current);
            return result;
        }
        String jobKey = typeId + "\n" + page;
        CompletableFuture<List<Vod>> job;
        boolean owner = false;
        synchronized (CACHE_LOCK) {
            List<Vod> cached = CATEGORY_CACHE.get(jobKey);
            if (cached != null) return Result.list(new ArrayList<>(cached));
            job = CATEGORY_JOBS.get(jobKey);
            if (job == null) {
                job = new CompletableFuture<>();
                CATEGORY_JOBS.put(jobKey, job);
                owner = true;
            }
        }
        // 抓取放到共享后台任务：页面重试会取消上一次请求，若直接在请求线程里扫源会被反复打断永远出不来
        if (owner) {
            final CompletableFuture<List<Vod>> target = job;
            // 必须用分类专用线程池：冷启动时共享池被几十个站点首页任务占满，任务会一直排队不出结果
            CATEGORY_EXECUTOR.execute(() -> {
                List<Vod> out = new ArrayList<>();
                try {
                    out = loadCategory(typeId, page);
                } catch (Throwable ignored) {
                } finally {
                    synchronized (CACHE_LOCK) {
                        CATEGORY_JOBS.remove(jobKey);
                    }
                    target.complete(out);
                }
            });
        }
        try {
            List<Vod> items = job.get(14, TimeUnit.SECONDS);
            android.util.Log.i("SYCAGG", "category done type=" + typeId + " page=" + page + " size=" + items.size());
            return Result.list(new ArrayList<>(items));
        } catch (TimeoutException e) {
            // 抓取卡住时丢掉旧任务，下一次重试重新发起，避免永远复用一个不会完成的任务
            synchronized (CACHE_LOCK) {
                if (CATEGORY_JOBS.get(jobKey) == job) CATEGORY_JOBS.remove(jobKey);
            }
            android.util.Log.w("SYCAGG", "category timeout type=" + typeId + " page=" + page);
            return Result.list(new ArrayList<>());
        } catch (Exception e) {
            return Result.list(new ArrayList<>());
        }
    }

    private static List<Vod> loadCategory(String typeId, String page) {
        String cacheKey = typeId + "\n" + page;
        List<SourceType> sources;
        String typeName;
        synchronized (CACHE_LOCK) {
            List<Vod> cached = CATEGORY_CACHE.get(cacheKey);
            if (cached != null) return new ArrayList<>(cached);
            List<SourceType> mapped = TYPE_SOURCES.get(typeId);
            sources = mapped == null ? new ArrayList<>() : new ArrayList<>(mapped);
            typeName = TYPE_NAMES.get(typeId);
        }
        if (sources.isEmpty()) return new ArrayList<>();
        // 从上一轮停下的位置继续扫：避免每次重试都从头开始，导致永远只有一两部
        int offset;
        synchronized (CACHE_LOCK) {
            Integer saved = TYPE_SCAN_OFFSET.get(cacheKey);
            offset = saved == null ? 0 : saved % sources.size();
        }
        List<SourceType> ordered = new ArrayList<>(sources.size());
        ordered.addAll(sources.subList(offset, sources.size()));
        ordered.addAll(sources.subList(0, offset));
        android.util.Log.i("SYCAGG", "category type=" + typeName + " page=" + page + " sources=" + sources.size() + " offset=" + offset);

        List<Callable<List<Vod>>> tasks = new ArrayList<>();
        for (SourceType source : ordered) tasks.add(() -> getCategory(source, page));
        List<Vod> items = new ArrayList<>();
        Set<String> keys = new HashSet<>();
        // 分类页最多扫描 36 个源、6 秒内返回，避免源多时用户滚动加载等几十秒
        int limit = Math.min(ordered.size(), 36);
        long startTime = System.currentTimeMillis();
        // 硬性截止时间：单批 8 个源各自最多 3 秒，必须整体限时，否则一批就能拖 24 秒
        long deadline = startTime + 8000L;
        int scanned = 0;
        for (int from = 0; from < limit; from += BATCH_SIZE) {
            if (System.currentTimeMillis() - startTime > 6000 || System.currentTimeMillis() >= deadline) break;
            int to = Math.min(from + BATCH_SIZE, limit);
            scanned = to;
            for (List<Vod> result : runBatch(tasks.subList(from, to), deadline)) {
                if (result == null) continue;
                for (Vod item : result) {
                    if (keys.add(videoKey(item))) items.add(item);
                }
            }
            if (items.size() >= 20) break;
        }
        List<Vod> raw = new ArrayList<>(items);
        items = filterByType(typeName, items);
        // 严格过滤后太少时，用该分类已取到的其它有效封面兜底，避免只剩一部或空白
        if (items.size() < 4) items = mergeVideos(items, raw);
        // 同一分类的不同分页之间按片名去重，避免翻页时同一部片被重复追加成两条
        Set<String> seenInOtherPages = new HashSet<>();
        synchronized (CACHE_LOCK) {
            for (Map.Entry<String, LinkedHashMap<String, Vod>> entry : TYPE_POOL.entrySet()) {
                if (entry.getKey().equals(cacheKey) || !entry.getKey().startsWith(typeId + "\n")) continue;
                seenInOtherPages.addAll(entry.getValue().keySet());
            }
        }
        if (!seenInOtherPages.isEmpty()) {
            List<Vod> unique = new ArrayList<>(items.size());
            for (Vod item : items) if (!seenInOtherPages.contains(videoKey(item))) unique.add(item);
            items = unique;
        }
        synchronized (CACHE_LOCK) {
            // 记录下次从哪个源继续；同一分类多次重试累计的结果也保留下来，越试越多
            if (scanned > 0) TYPE_SCAN_OFFSET.put(cacheKey, (offset + scanned) % sources.size());
            LinkedHashMap<String, Vod> pool = TYPE_POOL.get(cacheKey);
            if (pool == null) {
                pool = new LinkedHashMap<>();
                TYPE_POOL.put(cacheKey, pool);
            }
            for (Vod item : items) pool.putIfAbsent(videoKey(item), item);
            List<Vod> merged = new ArrayList<>(pool.values());
            // 空结果或影片太少可能是源暂时超时，不缓存，允许后台补齐源后重试
            if (TYPE_SOURCES.containsKey(typeId) && merged.size() >= 6) CATEGORY_CACHE.put(cacheKey, new ArrayList<>(merged));
            return merged;
        }
    }

    /** TV 首页使用：直接返回与点播「电影」分类一致的首屏聚合内容。 */
    public static List<Vod> getMovieHome() {
        ensureConfig();
        return pinnedSlice(MOVIE_ID, 1);
    }

    // ---------------------------------------------------------------- 置顶分类

    private static List<Vod> pinnedContent(String typeId, String pageText) {
        int page = Math.max(1, parseInt(pageText));
        PinnedState state = pinnedState(typeId);
        int needed = page * PAGE_SIZE;
        int want = Math.min(needed, PAGE_SIZE);
        List<Vod> slice = new ArrayList<>();
        // 冷启动时配置/网络可能还没就绪，最多补两轮来源，避免一次失败就落成「这里什么都没有」
        for (int round = 0; round < 2; round++) {
            if (round > 0) discoverAt = 0;
            if (poolSize(state) < want && pinnedSources(typeId).size() < 8) {
                requestDiscover();
                waitSources(typeId, 8, round == 0 ? 3500L : 3000L);
            }
            // 抓取放到独立后台任务：页面请求被重试取消时也不会丢掉已抓到的影片
            requestFill(typeId, needed);
            waitPool(state, want, round == 0 ? 4500L : 4000L);
            // 来源刚补齐、抓取还没铺满一页时再等一轮
            if (poolSize(state) < want && pinnedSources(typeId).size() >= 8) {
                requestFill(typeId, needed);
                waitPool(state, want, 4000L);
            }
            synchronized (state) {
                int from = Math.min((page - 1) * PAGE_SIZE, state.pool.size());
                int to = Math.min(needed, state.pool.size());
                slice = new ArrayList<>(state.pool.subList(from, to));
            }
            if (!slice.isEmpty()) break;
        }
        android.util.Log.i("SYCAGG", "pinned type=" + typeId + " page=" + page + " slice=" + slice.size() + " pool=" + poolSize(state) + " sources=" + pinnedSources(typeId).size());
        synchronized (CACHE_LOCK) {
            if (slice.size() >= PAGE_SIZE) CATEGORY_CACHE.put(typeId + "\n" + page, new ArrayList<>(slice));
        }
        return slice;
    }

    /** 只使用 CMS / JSON 类型的站点（api 为 http 且 type 为 0/1），与 mac 端一致。 */
    private static List<Site> cmsSites() {
        List<Site> sites = new ArrayList<>();
        for (Site site : VodConfig.get().getSites()) {
            if (site.getKey().isEmpty() || !site.getApi().startsWith("http")) continue;
            if (site.getType() != 0 && site.getType() != 1) continue;
            sites.add(site);
        }
        // 配置里一条 CMS 站点都没有时退回全部站点，避免完全无法使用
        if (sites.isEmpty()) sites.addAll(VodConfig.get().getSites());
        return sites;
    }

    /** 异步补来源：不阻塞页面请求，页面被取消也不会中断补来源过程。 */
    private static void requestDiscover() {
        if (System.currentTimeMillis() - discoverAt < 3000L) return;
        if (!DISCOVERING.compareAndSet(false, true)) return;
        discoverAt = System.currentTimeMillis();
        EXECUTOR.execute(() -> {
            try {
                discoverPinnedSources();
            } catch (Exception ignored) {
            } finally {
                DISCOVERING.set(false);
            }
        });
    }

    /** 等来源数量补到 size（或超时），用于进入点播时「先补来源再抓取」。 */
    private static void waitSources(String typeId, int size, long timeoutMs) {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline) {
            if (pinnedSources(typeId).size() >= size) return;
            try {
                Thread.sleep(120L);
            } catch (InterruptedException e) {
                return;
            }
        }
    }

    /** 主动并发拉取少量线路的版块信息，补齐「电影/电视剧」的来源映射（不提前放出全部分类） */
    private static void discoverPinnedSources() {
        List<Site> sites = cmsSites();
        if (sites.isEmpty()) return;
        int limit = Math.min(sites.size(), 16);
        ExecutorCompletionService<HomeResult> service = new ExecutorCompletionService<>(EXECUTOR);
        for (int i = 0; i < limit; i++) {
            Site site = sites.get(i);
            service.submit(() -> {
                try {
                    return new HomeResult(site, SiteApi.homeContent(site));
                } catch (Exception e) {
                    return null;
                }
            });
        }
        List<HomeResult> collected = new ArrayList<>();
        long deadline = System.currentTimeMillis() + 2400L;
        for (int i = 0; i < limit; i++) {
            long remain = deadline - System.currentTimeMillis();
            if (remain <= 0) break;
            try {
                Future<HomeResult> future = service.poll(remain, TimeUnit.MILLISECONDS);
                if (future == null) break;
                HomeResult home = get(future);
                if (home == null) continue;
                collected.add(home);
                startPinnedPrefetch(home);
                if (earlyCount(MOVIE_ID) >= FAST_ACCEPT) break;
                if (collected.size() >= 6) break;
            } catch (Exception ignored) {
            }
        }
        synchronized (CACHE_LOCK) {
            // 第一轮先收叶子分类（动作片/国产剧…），父分类后面再补，保证拿到的是有数据的分类
            for (HomeResult home : collected) {
                if (home == null || home.result == null) continue;
                for (Class type : home.result.getTypes()) {
                    String name = type.getTypeName().trim();
                    if (isMovieLeaf(name)) addTypeSource(MOVIE_ID, home.site, type.getTypeId());
                    else if (isTvLeaf(name)) addTypeSource(TV_ID, home.site, type.getTypeId());
                }
            }
            for (HomeResult home : collected) {
                if (home == null || home.result == null) continue;
                for (Class type : home.result.getTypes()) {
                    String name = type.getTypeName().trim();
                    String canonical = baseName(name);
                    if (MOVIE_NAME.equals(canonical)) addTypeSource(MOVIE_ID, home.site, type.getTypeId());
                    else if (TV_NAME.equals(canonical)) addTypeSource(TV_ID, home.site, type.getTypeId());
                    // 名称不规范时按关键字/typeId 兜底，保证置顶分类一定有可用来源
                    else if (isMovieLike(name, type.getTypeId())) addTypeSource(MOVIE_ID, home.site, type.getTypeId());
                    else if (isTvLike(name, type.getTypeId())) addTypeSource(TV_ID, home.site, type.getTypeId());
                }
            }
        }
    }

    /** 名称不规范时判断是否属于电影（含“电影/剧场版”或苹果 CMS 的 typeId=1）。 */
    private static boolean isMovieLike(String name, String typeIdInSite) {
        if (name != null && (name.contains("电影") || name.contains("電影") || name.contains("剧场版") || name.contains("劇場版"))) return true;
        return "1".equals(typeIdInSite);
    }

    /** 名称不规范时判断是否属于电视剧（含“剧集/连续剧”或苹果 CMS 的 typeId=2）。 */
    private static boolean isTvLike(String name, String typeIdInSite) {
        if (name != null && (name.contains("电视剧") || name.contains("電視劇") || name.contains("连续剧") || name.contains("連續劇") || name.contains("剧集") || name.contains("劇集"))) return true;
        return "2".equals(typeIdInSite);
    }

    /**
     * 是否为「电影」下的叶子分类（动作片/喜剧片…）。
     * 苹果 CMS 的「电影片」父分类大多没有直属影片，必须用叶子分类才能取到数据。
     */
    private static boolean isMovieLeaf(String name) {
        if (name == null) return false;
        if (name.contains("动漫") || name.contains("动画") || name.contains("動畫") || name.contains("综艺") || name.contains("綜藝")) return false;
        return name.endsWith("片") && !name.equals("电影片") && !name.equals("電影片");
    }

    /** 是否为「电视剧」下的叶子分类（国产剧/欧美剧…）。 */
    private static boolean isTvLeaf(String name) {
        if (name == null) return false;
        if (name.contains("动漫") || name.contains("动画") || name.contains("動畫")) return false;
        // 「4K电视剧」是合成分类，不能当作普通剧集叶子再并入「电视剧」
        if (name.startsWith("4K") || name.startsWith("4k")) return false;
        return (name.endsWith("剧") || name.endsWith("劇")) && !name.equals("连续剧") && !name.equals("連續劇") && !name.equals("电视剧") && !name.equals("電視劇");
    }

    private static void addTypeSource(String key, Site site, String typeIdInSite) {
        if (site == null || typeIdInSite == null || typeIdInSite.isEmpty()) return;
        List<SourceType> list = TYPE_SOURCES.get(key);
        if (list == null) TYPE_SOURCES.put(key, list = new ArrayList<>());
        for (SourceType source : list) if (source.site.getKey().equals(site.getKey()) && source.typeId.equals(typeIdInSite)) return;
        if (list.size() < 32) list.add(new SourceType(site, typeIdInSite));
    }

    private static PinnedState pinnedState(String typeId) {
        synchronized (CACHE_LOCK) {
            PinnedState state = PINNED.get(typeId);
            if (state == null) PINNED.put(typeId, state = new PinnedState(typeId));
            return state;
        }
    }

    private static void ensurePinnedAsync(String typeId) {
        requestFill(typeId, PAGE_SIZE * 3);
    }

    /** 当前是否有后台抓取任务在跑（用于避免重复提交线程池任务）。 */
    private static final Map<String, Boolean> FILLING = new HashMap<>();
    private static final Map<String, Integer> FILL_TARGET = new HashMap<>();

    /** 请求后台把置顶分类补到至少 needed 部；已在抓取时只抬高目标，不重复提交。 */
    private static void requestFill(String typeId, int needed) {
        synchronized (CACHE_LOCK) {
            Integer old = FILL_TARGET.get(typeId);
            if (old == null || old < needed) FILL_TARGET.put(typeId, needed);
            if (FILLING.containsKey(typeId)) return;
            FILLING.put(typeId, Boolean.TRUE);
        }
        CATEGORY_EXECUTOR.execute(() -> {
            try {
                fillPool(typeId);
            } catch (Exception ignored) {
            } finally {
                synchronized (CACHE_LOCK) {
                    FILLING.remove(typeId);
                    FILL_TARGET.remove(typeId);
                }
            }
        });
    }

    /** 后台抓取：按批次并发探测线路并累加，直到达到目标数量或全部线路试完。 */
    private static void fillPool(String typeId) {
        PinnedState state = pinnedState(typeId);
        int target;
        synchronized (CACHE_LOCK) {
            target = Math.max(FILL_TARGET.getOrDefault(typeId, PAGE_SIZE), PAGE_SIZE);
        }
        int index = 0;
        int batchSize = 12;
        // 来源只有父分类时（多为空列表），先补一轮叶子分类来源，再继续探测
        boolean expanded = pinnedSources(typeId).size() >= 8;
        while (true) {
            List<SourceType> current = pinnedSources(typeId);
            int maxSources = Math.min(current.size(), 24);
            if (index >= maxSources) {
                if (poolSize(state) >= target) break;
                if (!expanded) {
                    expanded = true;
                    requestDiscover();
                    waitSources(typeId, 8, 6000L);
                    current = pinnedSources(typeId);
                    if (index < Math.min(current.size(), 24)) continue;
                }
                break;
            }
            int size;
            synchronized (state) {
                size = state.pool.size();
            }
            if (size >= target) return;
            List<SourceType> batch = new ArrayList<>();
            while (index < maxSources && batch.size() < batchSize) {
                SourceType source = current.get(index++);
                String probeKey = source.site.getKey() + "\t" + source.typeId;
                synchronized (state) {
                    if (!state.probed.add(probeKey)) continue;
                }
                batch.add(source);
            }
            if (batch.isEmpty()) continue;
            fetchBatch(typeId, state, batch, 4500L, target);
        }
        // 首轮线路不够时，沿用已确定的主线路继续翻页
        for (int i = 0; i < 2; i++) {
            SourceType primary;
            int nextPage;
            int size;
            synchronized (state) {
                primary = state.primary;
                nextPage = state.nextPage;
                size = state.pool.size();
            }
            if (primary == null || size >= target || nextPage > MAX_PAGES) return;
            synchronized (state) {
                state.nextPage++;
            }
            List<Vod> list = fetchPinned(typeId, primary, nextPage);
            append(state, list);
            if (list.isEmpty()) return;
        }
    }

    /** 一批线路并行请求，谁先返回先累加；超过预算时间未返回的直接取消，避免拖住首屏。 */
    private static void fetchBatch(String typeId, PinnedState state, List<SourceType> batch, long timeoutMs, int target) {
        ExecutorCompletionService<Probe> service = new ExecutorCompletionService<>(CATEGORY_EXECUTOR);
        List<Future<Probe>> futures = new ArrayList<>();
        for (SourceType source : batch) {
            futures.add(service.submit(() -> new Probe(source, fetchPinned(typeId, source, 1))));
        }
        SourceType best = null;
        int bestSize = 0;
        long deadline = System.currentTimeMillis() + timeoutMs;
        for (int i = 0; i < futures.size(); i++) {
            long remain = deadline - System.currentTimeMillis();
            if (remain <= 0) break;
            try {
                Future<Probe> future = service.poll(remain, TimeUnit.MILLISECONDS);
                if (future == null) break;
                Probe probe = future.get();
                if (probe == null || probe.items.isEmpty()) continue;
                append(state, probe.items);
                if (probe.items.size() > bestSize) {
                    bestSize = probe.items.size();
                    best = probe.source;
                }
                // 已经铺够本次所需数量就别再等慢站点，尽快返回首屏
                if (poolSize(state) >= target) break;
            } catch (Exception ignored) {
            }
        }
        for (Future<Probe> future : futures) if (!future.isDone()) future.cancel(true);
        if (best != null) {
            synchronized (state) {
                if (state.primary == null) {
                    state.primary = best;
                    state.nextPage = 2;
                    rememberPrimary(typeId, best);
                }
            }
        }
    }

    /** 等后台抓到至少 size 部（或抓取结束/超时）再返回，避免把 3 部当成整页。 */
    private static void waitPool(PinnedState state, int size, long timeoutMs) {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline) {
            int count;
            synchronized (state) {
                count = state.pool.size();
            }
            if (count >= size) return;
            boolean filling;
            synchronized (CACHE_LOCK) {
                filling = FILLING.containsKey(state.typeId);
            }
            if (!filling) return;
            try {
                Thread.sleep(60L);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return;
            }
        }
    }

    /** 尽早并行拉取置顶分类第一页，首屏不必等推荐位或后台补全。 */
    private static void startPinnedPrefetch(HomeResult home) {
        if (home == null) return;
        Class movieType = findType(home, MOVIE_NAME);
        if (movieType != null) prefetchPinned(MOVIE_ID, home.site, movieType.getTypeId());
        Class tvType = findType(home, TV_NAME);
        if (tvType != null) prefetchPinned(TV_ID, home.site, tvType.getTypeId());
    }

    private static void prefetchPinned(String typeId, Site site, String typeIdInSite) {
        synchronized (CACHE_LOCK) {
            Set<String> sites = EARLY_SITES.get(typeId);
            if (sites == null) EARLY_SITES.put(typeId, sites = new HashSet<>());
            // 最多预取 12 个源，多线路并行更容易快速凑够 12 部
            if (sites.size() >= 12 || !sites.add(site.getKey())) return;
        }
        CATEGORY_EXECUTOR.execute(() -> {
            try {
                List<Vod> list = fetchPinned(typeId, new SourceType(site, typeIdInSite), 1);
                if (list.isEmpty()) return;
                synchronized (CACHE_LOCK) {
                    List<Vod> early = EARLY.get(typeId);
                    if (early == null) EARLY.put(typeId, early = new ArrayList<>());
                    Set<String> keys = new HashSet<>();
                    for (Vod item : early) keys.add(videoKey(item));
                    for (Vod item : list) if (keys.add(videoKey(item))) early.add(item);
                }
            } catch (Exception ignored) {
            } finally {
                synchronized (CACHE_LOCK) {
                    EARLY_DONE.put(typeId, EARLY_DONE.getOrDefault(typeId, 0) + 1);
                }
            }
        });
    }

    private static int earlyCount(String typeId) {
        synchronized (CACHE_LOCK) {
            List<Vod> early = EARLY.get(typeId);
            return early == null ? 0 : early.size();
        }
    }

    private static void waitPinned(String typeId, int size, long timeout) {
        long deadline = System.currentTimeMillis() + timeout;
        while (System.currentTimeMillis() < deadline) {
            int count;
            int started;
            int finished;
            synchronized (CACHE_LOCK) {
                List<Vod> early = EARLY.get(typeId);
                count = early == null ? 0 : early.size();
                Set<String> sites = EARLY_SITES.get(typeId);
                started = sites == null ? 0 : sites.size();
                finished = EARLY_DONE.getOrDefault(typeId, 0);
            }
            if (count >= size) return;
            // 没有任何电影预取任务时不空等
            if (started == 0) return;
            // 预取任务都结束仍不够时立即返回，不再空等
            if (finished >= started) return;
            try {
                Thread.sleep(100);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return;
            }
        }
    }

    /** 把预取到的封面写入置顶分类的分页池，用户进入电影分类即可秒开。 */
    private static void seedPinned() {
        Map<String, List<Vod>> early = new HashMap<>();
        synchronized (CACHE_LOCK) {
            for (Map.Entry<String, List<Vod>> entry : EARLY.entrySet()) {
                early.put(entry.getKey(), new ArrayList<>(entry.getValue()));
            }
        }
        for (Map.Entry<String, List<Vod>> entry : early.entrySet()) {
            PinnedState state = pinnedState(entry.getKey());
            synchronized (state) {
                append(state, entry.getValue());
            }
        }
    }

    private static List<SourceType> pinnedSources(String typeId) {
        List<SourceType> sources;
        synchronized (CACHE_LOCK) {
            List<SourceType> mapped = TYPE_SOURCES.get(typeId);
            sources = mapped == null ? new ArrayList<>() : new ArrayList<>(mapped);
        }
        // 记住的线路排到最前，优先请求
        SourceType remembered = rememberedSource(typeId);
        if (remembered != null) {
            for (int i = 0; i < sources.size(); i++) {
                SourceType source = sources.get(i);
                if (!source.site.getKey().equals(remembered.site.getKey()) || !source.typeId.equals(remembered.typeId)) continue;
                if (i > 0) sources.add(0, sources.remove(i));
                break;
            }
        }
        return sources;
    }

    private static void rememberPrimary(String typeId, SourceType source) {
        if (source == null) return;
        try {
            Prefers.put(PREF_LAST + typeId, source.site.getKey() + "\t" + source.typeId);
        } catch (Exception ignored) {
        }
    }

    private static SourceType rememberedSource(String typeId) {
        try {
            String value = Prefers.getString(PREF_LAST + typeId);
            if (value == null || value.isEmpty()) return null;
            String[] parts = value.split("\t");
            if (parts.length != 2 || parts[0].isEmpty() || parts[1].isEmpty()) return null;
            Site site = VodConfig.get().getSite(parts[0]);
            if (site == null || site.getKey().isEmpty()) return null;
            return new SourceType(site, parts[1]);
        } catch (Exception e) {
            return null;
        }
    }

    private static void prefetchRemembered() {
        SourceType movie = rememberedSource(MOVIE_ID);
        if (movie != null) prefetchPinned(MOVIE_ID, movie.site, movie.typeId);
        SourceType tv = rememberedSource(TV_ID);
        if (tv != null) prefetchPinned(TV_ID, tv.site, tv.typeId);
    }

    private static List<Vod> fetchPinned(String typeId, SourceType source, int page) {
        List<Vod> preferred = new ArrayList<>();
        List<Vod> others = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        try {
            Result result = SiteApi.categoryContent(source.site.getKey(), source.typeId, String.valueOf(page), false, new HashMap<>());
            for (Vod item : result.getList()) {
                if (!isValid(item) || !matchPinned(typeId, item)) continue;
                item.setSite(source.site);
                if (!seen.add(videoKey(item))) continue;
                // 电影分类优先放正片，电视剧优先放带集数标记的条目，其余仅作补位，保证两者内容不会完全相同
                boolean wanted = MOVIE_ID.equals(typeId) ? !isSeries(item) : isSeries(item);
                if (wanted) preferred.add(item);
                else others.add(item);
            }
        } catch (Exception ignored) {
        }
        preferred.addAll(others);
        return preferred;
    }

    private static boolean matchPinned(String typeId, Vod item) {
        // 分类本身已经区分电影/电视剧，这里不再按备注强过滤；分类内容优先展示，避免严格过滤后只剩一两部
        return true;
    }

    private static void append(PinnedState state, List<Vod> list) {
        if (list == null) return;
        for (Vod item : list) {
            if (item == null || !isValid(item)) continue;
            if (state.keys.add(videoKey(item))) state.pool.add(item);
        }
    }

    private static List<Vod> pinnedSlice(String typeId, int page) {
        PinnedState state = pinnedState(typeId);
        synchronized (state) {
            int from = Math.min((page - 1) * PAGE_SIZE, state.pool.size());
            int to = Math.min(page * PAGE_SIZE, state.pool.size());
            return new ArrayList<>(state.pool.subList(from, to));
        }
    }

    private static int poolSize(PinnedState state) {
        synchronized (state) {
            return state.pool.size();
        }
    }

    private static boolean isPinned(String typeId) {
        return MOVIE_ID.equals(typeId) || TV_ID.equals(typeId);
    }

    private static int parseInt(String text) {
        try {
            return Integer.parseInt(text);
        } catch (Exception e) {
            return 1;
        }
    }

    // ---------------------------------------------------------------- 原有分类逻辑

    private static List<Vod> getCategory(SourceType source, String page) {
        List<Vod> items = new ArrayList<>();
        try {
            Result result = SiteApi.categoryContent(source.site.getKey(), source.typeId, page, false, new HashMap<>());
            for (Vod item : result.getList()) {
                if (!isValid(item)) continue;
                item.setSite(source.site);
                items.add(item);
            }
        } catch (Exception ignored) {
        }
        return items;
    }

    private static boolean isValid(Vod item) {
        if (item == null || item.getId().isEmpty() || item.getName().isEmpty()) return false;
        String pic = item.getPic();
        String lower = pic.toLowerCase(Locale.ROOT);
        return (lower.startsWith("http://") || lower.startsWith("https://")) && !lower.contains("movie_default") && !lower.contains("/f/frodo/");
    }

    private static List<Vod> filterByType(String typeName, List<Vod> items) {
        if (items.isEmpty() || typeName == null) return items;
        List<Vod> result = new ArrayList<>();
        if (isMovieType(typeName)) {
            for (Vod item : items) if (!isSeries(item)) result.add(item);
        } else if (isTvType(typeName)) {
            for (Vod item : items) if (!isMovieItem(item)) result.add(item);
        } else {
            result.addAll(items);
        }
        return result;
    }

    private static boolean isSeries(Vod item) {
        String text = (item.getRemarks() == null ? "" : item.getRemarks()) + " " + (item.getName() == null ? "" : item.getName());
        return SERIES_MARK.matcher(text).find();
    }

    private static boolean isMovieItem(Vod item) {
        String text = ((item.getRemarks() == null ? "" : item.getRemarks()) + " " + (item.getName() == null ? "" : item.getName()) + " " + (item.getTypeName() == null ? "" : item.getTypeName())).toLowerCase(Locale.ROOT);
        return text.contains("电影") || text.contains("電影") || text.contains("剧场版") || text.contains("劇場版");
    }

    private static boolean isMovieType(String name) {
        return containsAny(name, MOVIE_WORDS);
    }

    private static boolean isTvType(String name) {
        return containsAny(name, TV_WORDS);
    }

    private static boolean containsAny(String text, String[] words) {
        if (text == null) return false;
        for (String word : words) if (text.contains(word)) return true;
        return false;
    }

    private static boolean isAdultType(String name) {
        if (name == null) return false;
        String text = name.toLowerCase(Locale.ROOT);
        for (String word : ADULT_WORDS) if (text.contains(word.toLowerCase(Locale.ROOT))) return true;
        return false;
    }

    private static int rank(String name) {
        // 电影固定第一、电视剧固定第二，其余按预设顺序排，成人分类固定最后
        String base = baseName(name);
        if (MOVIE_NAME.equals(base)) return 0;
        if (TV_NAME.equals(base)) return 1;
        if (isAdultType(name)) return 100;
        for (int i = 0; i < PRESET_ORDER.length; i++) if (PRESET_ORDER[i].equals(name)) return 2 + i;
        return 60;
    }

    private static boolean hasBaseType(HomeResult home) {
        for (Class type : home.result.getTypes()) if (baseName(type.getTypeName().trim()) != null) return true;
        return false;
    }

    private static Class findType(HomeResult home, String canonical) {
        for (Class type : home.result.getTypes()) {
            if (canonical.equals(baseName(type.getTypeName().trim()))) return type;
        }
        return null;
    }

    private static HomeResult get(Future<HomeResult> future) {
        try {
            return future.get();
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return null;
        } catch (ExecutionException e) {
            return null;
        }
    }

    private static Result publish(String requestKey, List<HomeResult> collected, boolean fill) {
        return publish(requestKey, collected, fill, false);
    }

    private static Result publish(String requestKey, List<HomeResult> collected, boolean fill, boolean baseOnly) {
        Result home = finish(requestKey, merge(collected, baseOnly));
        if (home != null && fill) fillFromRecommend(home, collected);
        return home;
    }

    /** 电影首屏是否已铺满；未铺满且还在宽限期内时，分类芯片先只显示电影/电视剧 */
    private static boolean fullTypesReady() {
        if (firstPublishAt == 0) return false;
        if (pinnedSlice(MOVIE_ID, 1).size() >= PAGE_SIZE) return true;
        return System.currentTimeMillis() - firstPublishAt >= FULL_TYPES_DELAY;
    }

    /**
     * 首屏只输出“电影/电视剧”两个置顶分类，其余分类等后台补全，
     * 避免首页一上来只有一条线路的内容。
     */
    private static Result publishBase(String requestKey, List<HomeResult> collected) {
        Result home = finish(requestKey, merge(collected, true));
        if (home == null) return null;
        firstPublishAt = System.currentTimeMillis();
        // 置顶分类不足一屏时，用已收集的首页推荐位补齐：电影只取非剧集、电视剧只取带集数标记，
        // 两者不会混同，且保证首屏「更新推荐」始终有足够影片，不再只显示一部
        List<Vod> movie = pinnedSlice(MOVIE_ID, 1);
        if (movie.size() < FAST_ACCEPT) {
            fillPinnedFallback(MOVIE_ID, recommendList(collected, MOVIE_NAME));
            movie = pinnedSlice(MOVIE_ID, 1);
        }
        List<Vod> tv = pinnedSlice(TV_ID, 1);
        if (tv.size() < FAST_ACCEPT) {
            fillPinnedFallback(TV_ID, recommendList(collected, TV_NAME));
            tv = pinnedSlice(TV_ID, 1);
        }
        if (movie.isEmpty()) movie = recommendList(collected, MOVIE_NAME);
        home.setList(movie);
        return home;
    }

    private static void fillPinnedFallback(String typeId, List<Vod> items) {
        if (items == null || items.isEmpty()) return;
        PinnedState state = pinnedState(typeId);
        synchronized (state) {
            if (state.pool.size() >= PAGE_SIZE) return;
            append(state, items);
        }
    }

    private static void fillFromRecommend(Result home, List<HomeResult> collected) {
        List<Vod> movie = pinnedSlice(MOVIE_ID, 1);
        if (movie.isEmpty()) movie = recommendList(collected, MOVIE_NAME);
        if (movie.isEmpty()) movie = looseList(collected);
        if (!movie.isEmpty()) home.setList(movie);
    }

    private static Map<String, MergedType> merge(List<HomeResult> collected, boolean baseOnly) {
        Map<String, MergedType> merged = new LinkedHashMap<>();
        for (HomeResult home : collected) {
            if (home == null) continue;
            for (Class type : home.result.getTypes()) {
                String raw = type.getTypeName().trim();
                if (raw.isEmpty() || home.site.getKey().isEmpty()) continue;
                // 电影片/电影统一成电影，连续剧/电视剧统一成电视剧，避免出现重复分类
                String canonical = baseName(raw);
                String typeName = canonical != null ? canonical : raw;
                // 首屏除了硬分类，还预置一排常见分类把可见行填满，避免右侧大片空白
                if (baseOnly && canonical == null && !isPresetChip(typeName)) continue;
                MergedType target = merged.get(typeName);
                if (target == null) merged.put(typeName, target = new MergedType(typeName));
                target.add(home.site, type.getTypeId());
            }
        }
        // 内置 4K 源的剧集分类合成「4K电视剧」，排在「4K电影」之后
        augmentUhdTv(merged);
        if (baseOnly) {
            // 只保留预设分类，且数量足以铺满一行（其余分类等后台补全后再放出）
            Map<String, MergedType> kept = new LinkedHashMap<>();
            for (String name : PRESET_ORDER) {
                MergedType item = merged.get(name);
                if (item != null) kept.put(name, item);
            }
            return kept;
        }
        return merged;
    }

    /** 「4K电视剧」：由内置 4K 源（key 以 syc_uhd_ 开头）的剧集叶子分类合成一个独立分类。 */
    private static void augmentUhdTv(Map<String, MergedType> merged) {
        if (merged.containsKey(UHD_TV_NAME)) return;
        MergedType uhd = new MergedType(UHD_TV_NAME);
        for (MergedType item : merged.values()) {
            if (!isTvLeaf(item.name)) continue;
            for (SourceType source : item.sources) {
                if (source.site.getKey().startsWith("syc_uhd_")) uhd.add(source.site, source.typeId);
            }
        }
        if (!uhd.sources.isEmpty()) merged.put(UHD_TV_NAME, uhd);
    }

    private static Result finish(String requestKey, Map<String, MergedType> merged) {
        // 置顶分类永远存在，即使没有任何源支持也不消失
        if (!merged.containsKey(MOVIE_NAME)) merged.put(MOVIE_NAME, new MergedType(MOVIE_NAME));
        if (!merged.containsKey(TV_NAME)) merged.put(TV_NAME, new MergedType(TV_NAME));
        List<MergedType> items = new ArrayList<>(merged.values());
        items.sort(Comparator.comparingInt(item -> rank(item.name)));

        List<Class> types = new ArrayList<>();
        Map<String, List<SourceType>> sources = new LinkedHashMap<>();
        Map<String, String> names = new HashMap<>();
        for (MergedType item : items) {
            Class type = new Class();
            type.setTypeId(typeId(item.name));
            type.setTypeName(item.name);
            types.add(type);
            sources.put(type.getTypeId(), new ArrayList<>(item.sources));
            names.put(type.getTypeId(), item.name);
        }
        // 「电影/电视剧」优先使用叶子分类（动作片/国产剧…）：
        // 苹果 CMS 的父分类「电影片/连续剧」多数站点没有直属影片，按父分类请求会永远空列表
        List<SourceType> movieSources = sources.get(MOVIE_ID);
        List<SourceType> tvSources = sources.get(TV_ID);
        if (movieSources == null) movieSources = new ArrayList<>();
        if (tvSources == null) tvSources = new ArrayList<>();
        List<SourceType> movieLeaf = new ArrayList<>();
        List<SourceType> tvLeaf = new ArrayList<>();
        for (MergedType item : items) {
            if (item.sources.isEmpty()) continue;
            if (isMovieLeaf(item.name)) {
                for (SourceType source : item.sources) if (!containsSource(movieLeaf, source) && movieLeaf.size() < 24) movieLeaf.add(source);
            } else if (isTvLeaf(item.name)) {
                for (SourceType source : item.sources) if (!containsSource(tvLeaf, source) && tvLeaf.size() < 24) tvLeaf.add(source);
            }
        }
        if (!movieLeaf.isEmpty()) {
            List<SourceType> movieMerged = new ArrayList<>(movieLeaf);
            for (SourceType source : movieSources) if (!containsSource(movieMerged, source) && movieMerged.size() < 28) movieMerged.add(source);
            movieSources = movieMerged;
        }
        if (!tvLeaf.isEmpty()) {
            List<SourceType> tvMerged = new ArrayList<>(tvLeaf);
            for (SourceType source : tvSources) if (!containsSource(tvMerged, source) && tvMerged.size() < 28) tvMerged.add(source);
            tvSources = tvMerged;
        }
        sources.put(MOVIE_ID, movieSources);
        sources.put(TV_ID, tvSources);
        android.util.Log.i("SYCAGG", "finish movieSources=" + movieSources.size() + " tvSources=" + tvSources.size());
        // 来源补齐后立刻在后台预热置顶分类，用户点进「电影/电视剧」时直接有内容
        if (!movieSources.isEmpty() && poolSize(pinnedState(MOVIE_ID)) < PAGE_SIZE) requestFill(MOVIE_ID, PAGE_SIZE);
        if (!tvSources.isEmpty() && poolSize(pinnedState(TV_ID)) < PAGE_SIZE) requestFill(TV_ID, PAGE_SIZE);

        synchronized (CACHE_LOCK) {
            if (!requestKey.equals(configKey)) return null;
            // 仅当某个分类可用的源数量变化时才失效它的分页缓存，其余保留以便切回时直接复用
            for (Map.Entry<String, List<SourceType>> entry : sources.entrySet()) {
                List<SourceType> old = TYPE_SOURCES.get(entry.getKey());
                if (old == null || old.size() != entry.getValue().size()) clearCategoryCache(entry.getKey());
            }
            TYPE_SOURCES.clear();
            TYPE_SOURCES.putAll(sources);
            TYPE_NAMES.clear();
            TYPE_NAMES.putAll(names);
            lastTypes = copyTypes(types);
        }

        Result home = Result.list(new ArrayList<>());
        home.setTypes(types);
        return home;
    }

    private static Result baseResult() {
        List<Class> types = pinnedTypes();
        Result home = Result.list(new ArrayList<>());
        home.setTypes(types);
        synchronized (CACHE_LOCK) {
            lastTypes = copyTypes(types);
        }
        return home;
    }

    private static List<Class> pinnedTypes() {
        List<Class> types = new ArrayList<>();
        types.add(createType(MOVIE_ID, MOVIE_NAME));
        types.add(createType(TV_ID, TV_NAME));
        return types;
    }

    private static Class createType(String typeId, String typeName) {
        Class type = new Class();
        type.setTypeId(typeId);
        type.setTypeName(typeName);
        return type;
    }

    private static boolean containsSource(List<SourceType> list, SourceType source) {
        for (SourceType item : list) {
            if (item.site.getKey().equals(source.site.getKey()) && item.typeId.equals(source.typeId)) return true;
        }
        return false;
    }

    private static String baseName(String name) {
        if (name == null) return null;
        for (String word : MOVIE_EXACT) if (word.equals(name)) return MOVIE_NAME;
        for (String word : TV_EXACT) if (word.equals(name)) return TV_NAME;
        // 苹果 CMS 各家命名不一致（综艺/综艺片、动漫/动画片），统一成一个芯片，来源才会聚合起来
        for (String word : VARIETY_EXACT) if (word.equals(name)) return "综艺";
        for (String word : ANIME_EXACT) if (word.equals(name)) return "动漫";
        for (String word : DOC_EXACT) if (word.equals(name)) return "纪录片";
        return null;
    }

    private static boolean isPresetChip(String name) {
        for (String preset : PRESET_ORDER) if (preset.equals(name)) return true;
        return false;
    }

    private static List<Vod> looseList(List<HomeResult> collected) {
        List<Vod> list = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        for (HomeResult home : collected) {
            if (home == null) continue;
            for (Vod item : home.result.getList()) {
                if (!isValid(item)) continue;
                item.setSite(home.site);
                if (!seen.add(videoKey(item))) continue;
                list.add(item);
                if (list.size() >= 30) return list;
            }
        }
        return list;
    }

    private static List<Vod> mergeVideos(List<Vod> base, List<Vod> extra) {
        List<Vod> merged = new ArrayList<>(base);
        Set<String> keys = new HashSet<>();
        for (Vod item : merged) keys.add(videoKey(item));
        for (Vod item : extra) {
            if (item == null || !isValid(item)) continue;
            if (keys.add(videoKey(item))) merged.add(item);
            if (merged.size() >= 30) break;
        }
        return merged;
    }

    private static String videoKey(Vod item) {
        // 同一部影片在不同线路/不同条目 id 下会重复，按片名去重
        String name = item.getName() == null ? "" : item.getName().replaceAll("[\\s\\u3000]+", "").toLowerCase(Locale.ROOT);
        if (!name.isEmpty()) return name;
        return (item.getSiteKey() == null ? "" : item.getSiteKey()) + "\n" + item.getId();
    }

    /** 统计已收集站点首页推荐位中属于某分类的去重影片数，用于判断是否够首屏立即出内容。 */
    private static int countRecommend(List<HomeResult> collected, String typeName) {
        boolean movie = MOVIE_NAME.equals(baseName(typeName));
        int count = 0;
        Set<String> seen = new HashSet<>();
        for (HomeResult home : collected) {
            if (home == null) continue;
            for (Vod item : home.result.getList()) {
                if (!isValid(item)) continue;
                if (movie == isSeries(item)) continue;
                if (!seen.add(videoKey(item))) continue;
                if (++count >= FAST_ACCEPT) return count;
            }
        }
        return count;
    }

    private static List<Vod> recommendList(List<HomeResult> collected, String typeName) {
        boolean movie = MOVIE_NAME.equals(baseName(typeName));
        List<Vod> list = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        for (HomeResult home : collected) {
            if (home == null) continue;
            for (Vod item : home.result.getList()) {
                if (!isValid(item)) continue;
                boolean series = isSeries(item);
                // 电影只取非剧集条目，电视剧只取带集数标记的条目
                if (movie == series) continue;
                item.setSite(home.site);
                if (!seen.add(videoKey(item))) continue;
                list.add(item);
                if (list.size() >= 30) return list;
            }
        }
        return list;
    }

    private static <T> List<T> runBatch(List<Callable<T>> tasks, long deadline) {
        List<T> results = new ArrayList<>();
        for (int from = 0; from < tasks.size(); from += BATCH_SIZE) {
            int to = Math.min(from + BATCH_SIZE, tasks.size());
            List<Future<T>> futures = new ArrayList<>();
            for (int i = from; i < to; i++) futures.add(CATEGORY_EXECUTOR.submit(tasks.get(i)));
            for (Future<T> future : futures) {
                // 到了整体截止时间就不再等剩下的源，直接取消返回，保证整页有上限耗时
                long remain = Math.min(3000L, deadline - System.currentTimeMillis());
                if (remain <= 0) {
                    for (Future<T> item : futures) item.cancel(true);
                    return results;
                }
                try {
                    // 单个站点最多等 3 秒，避免某个源卡住把整批（乃至整个分类页）拖死
                    T result = future.get(remain, TimeUnit.MILLISECONDS);
                    if (result != null) results.add(result);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    for (Future<T> item : futures) item.cancel(true);
                    return results;
                } catch (TimeoutException e) {
                    future.cancel(true);
                } catch (ExecutionException ignored) {
                }
            }
        }
        return results;
    }

    private static void resetPinned() {
        synchronized (CACHE_LOCK) {
            EARLY.clear();
            EARLY_SITES.clear();
            EARLY_DONE.clear();
            PINNED.clear();
        }
    }

    private static String ensureConfig() {
        String key = getConfigKey();
        synchronized (CACHE_LOCK) {
            if (key.equals(configKey)) return key;
            configKey = key;
            TYPE_SOURCES.clear();
            TYPE_NAMES.clear();
            CATEGORY_CACHE.clear();
            EARLY.clear();
            EARLY_SITES.clear();
            EARLY_DONE.clear();
            PINNED.clear();
            lastTypes = pinnedTypes();
            homeCache = null;
        }
        return key;
    }

    private static String getConfigKey() {
        StringBuilder key = new StringBuilder(VodConfig.getUrl());
        for (Site site : VodConfig.get().getSites()) {
            key.append('\n').append(site.getKey()).append('\t').append(site.getApi()).append('\t').append(site.getExt()).append('\t').append(site.getType()).append('\t').append(site.getCategories());
        }
        return key.toString();
    }

    private static String typeId(String name) {
        if (MOVIE_NAME.equals(name)) return MOVIE_ID;
        if (TV_NAME.equals(name)) return TV_ID;
        return "aggregate_" + Integer.toHexString(name.hashCode());
    }

    // 调用方需持有 CACHE_LOCK
    private static void clearCategoryCache(String typeId) {
        String prefix = typeId + "\n";
        CATEGORY_CACHE.keySet().removeIf(key -> key.startsWith(prefix));
    }

    private static void notifyListeners() {
        for (Runnable listener : LISTENERS) App.post(listener);
    }

    private static Result copyHome(Result home) {
        Result copy = Result.list(new ArrayList<>(home.getList()));
        copy.setTypes(copyTypes(home.getTypes()));
        return copy;
    }

    private static List<Class> copyTypes(List<Class> source) {
        List<Class> types = new ArrayList<>();
        for (Class item : source) {
            Class type = new Class();
            type.setTypeId(item.getTypeId());
            type.setTypeName(item.getTypeName());
            types.add(type);
        }
        return types;
    }

    private static class PinnedState {

        private final String typeId;
        private final List<Vod> pool = new ArrayList<>();
        private final Set<String> keys = new HashSet<>();
        private final Set<String> probed = new HashSet<>();
        private SourceType primary;
        private int nextPage = 1;

        private PinnedState(String typeId) {
            this.typeId = typeId;
        }
    }

    private static class Probe {

        private final SourceType source;
        private final List<Vod> items;

        private Probe(SourceType source, List<Vod> items) {
            this.source = source;
            this.items = items;
        }
    }

    private static class HomeResult {

        private final Site site;
        private final Result result;

        private HomeResult(Site site, Result result) {
            this.site = site;
            this.result = result;
        }
    }

    private static class MergedType {

        private final String name;
        private final List<SourceType> sources = new ArrayList<>();

        private MergedType(String name) {
            this.name = name;
        }

        private void add(Site site, String typeId) {
            for (SourceType source : sources) {
                if (source.site.getKey().equals(site.getKey()) && source.typeId.equals(typeId)) return;
            }
            sources.add(new SourceType(site, typeId));
        }
    }

    private static class SourceType {

        private final Site site;
        private final String typeId;

        private SourceType(Site site, String typeId) {
            this.site = site;
            this.typeId = typeId;
        }
    }
}
