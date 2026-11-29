package com.fongmi.android.tv.playback.vod;

import android.os.SystemClock;
import android.text.TextUtils;

import androidx.media3.common.C;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.Player;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.R;
import com.fongmi.android.tv.api.SiteApi;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Episode;
import com.fongmi.android.tv.bean.Flag;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.bean.Keep;
import com.fongmi.android.tv.bean.Parse;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.SkipSegment;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.playback.PlaybackResult;
import com.fongmi.android.tv.player.extractor.Source;
import com.fongmi.android.tv.utils.ResUtil;
import com.fongmi.android.tv.utils.SourceUrl;
import com.fongmi.android.tv.utils.Traffic;
import com.fongmi.android.tv.utils.VodAggregator;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.stream.Collectors;

public class VodPlaybackController {

    private static final String PUSH_PREFIX = "push://";
    private static final String SEARCH_PREFIX = "msearch:";
    /** 同一条线路 10 秒内出现 2 次缓冲即换线（用户可感知的「播几秒卡几秒」） */
    private static final long STUTTER_BURST_WINDOW_MS = 10_000;
    private static final int STUTTER_BURST_COUNT = 2;
    /** 累计抖动：90 秒内卡顿次数与累计缓冲时长达到阈值同样换线 */
    private static final long STUTTER_TOTAL_WINDOW_MS = 90_000;
    private static final int STUTTER_TOTAL_COUNT = 3;
    private static final long STUTTER_TOTAL_BUFFER_MS = 8_000;
    /** 缓冲时间占统计窗口的比例（百分比），达到即视为线路抖动 */
    private static final int STUTTER_BUFFER_RATIO = 35;
    /** 抖动换线后的冷却时间，避免线路来回横跳 */
    private static final long STUTTER_SWITCH_COOLDOWN_MS = 30_000;
    /** 抖动换线最多尝试次数：需覆盖整个聚合线路池，耗尽后才判定片源问题 */
    private static final int MAX_STUTTER_SWITCH_ATTEMPTS = 20;
    /** 播放中缓冲超过该时长（含最近观看/同步记录进入的播放）即切线路 */
    private static final long STALL_SWITCH_MS = 2000;
    /** 缓冲一直不恢复时，达到该时长主动切线路（不等恢复） */
    private static final long STALL_BUFFERING_WATCHDOG_MS = 2000;
    /** 用户手动快进/快退后，缓冲超过该时长才切线路 */
    private static final long SEEK_STALL_MS = 3000;
    /** 手动快进/快退后的判定窗口 */
    private static final long SEEK_WINDOW_MS = 10000;
    /** 自动切线最短间隔，避免频繁弹跳 */
    private static final long AUTO_SWITCH_COOLDOWN_MS = 3000;
    /** 片尾保护：距离结尾该时长内的缓冲不算线路问题，直接进下一集 */
    private static final long NEAR_END_GUARD_MS = 3000;
    /** 按片名聚合全部源时的结果静默窗口 */
    private static final long AGGREGATE_NAME_DELAY_MS = 1500;
    /** 进入播放时最多等待聚合搜索结果的时长（让线路池一开始就有多条线路可切） */
    private static final long AGGREGATE_DETAIL_WAIT_MS = 2000;
    /** 同步/继续观看（聚合）入口：先用原源线路播放，缓冲超过该时长再换线 */
    private static final long AGGREGATE_STALL_MS = 3000;
    /** 聚合列表未就绪时最多再等该时长，之后即使列表没齐也用现有线路切 */
    private static final long AGGREGATE_MAX_WAIT_MS = 8000;
    /** 同一次播放（同一集）最多自动切线路次数，避免所有线路都慢时无限请求 */
    private static final int MAX_LINE_SWITCH_ATTEMPTS = 6;
    /** 刚出画面后的保护期：这段时间内即使再次缓冲也不立刻切走，避免「刚有画面就被切掉」 */
    private static final long LINE_READY_GRACE_MS = 5000;
    /** 网络仍在高速下载（≥该速率，KB/s）时，说明线路没死只是慢，多等一会再切 */
    private static final long SLOW_LINE_MIN_KBPS = 300;
    /** 网络仍在下载时使用的延长缓冲阈值 */
    private static final long SLOW_LINE_STALL_MS = 8000;
    /** 详情已就绪但既无在途播放请求也未开播：超过该时长判定失败，结束转圈并提示 */
    private static final long FIRST_PLAY_TIMEOUT_MS = 45_000;

    private final VodPlaybackHost host;
    private final VodDataSource dataSource;
    private final VodPlaybackState state;
    private final VodHistoryPolicy historyPolicy;
    private final VodFallbackPolicy fallbackPolicy;
    private final VodPreloader preloader;
    private final VodAggregateLines aggregateLines = new VodAggregateLines();
    private ExecutorService aggregateExecutor;
    private int aggregateGeneration;
    private int pendingEpisodePosition = -1;
    /** 切源前正在播放的集名，用于在新源里按集号找回同一集，避免索引错位 */
    private String pendingEpisodeName = "";
    private long pendingPositionMs = C.TIME_UNSET;
    private long pendingDurationMs = C.TIME_UNSET;
    private boolean pendingSourceSwitch;
    private History lastHistory;
    private SkipSegment activeSkip;
    private boolean manualEndingTriggered;
    private long bufferingSince = -1;
    private long lastAutoSwitchMs;
    private long lastSeekMs = -1;
    private Runnable bufferingWatchdog;
    private Runnable requestWatchdog;
    private int lineSwitchAttempts;
    private long lastProgressPosition = -1;
    private long lastProgressAt;
    private boolean playbackReady;
    private String aggregateName = "";
    private final List<Vod> aggregateNameItems = new ArrayList<>();
    /** 当前影片的形态/年份参考值，来自当前源在同一次搜索里的结果，用于排除同名不同类候选 */
    private String aggregateRefType = "";
    private String aggregateRefYear = "";
    private String aggregateRefMark = "";
    private final Set<String> appliedSources = new HashSet<>();
    private final Set<String> prefetchingSources = new HashSet<>();
    /** 已尝试换源的候选源，避免两个源来回互踢 */
    private final Set<String> triedSources = new HashSet<>();
    /** 是否已把候选源队列交给降级策略（只种一次，避免已尝试的源被重新放回） */
    private boolean aggregateSourcesSeeded;
    /** 严格同名聚合 0 命中后启用模糊匹配（含季数保护）的第二轮搜索 */
    private boolean aggregateFallbackMatching;
    private Runnable aggregateApply;
    private boolean aggregateDetailDeferred;
    private boolean catalogFailed;
    private Runnable aggregateDetailTimeout;
    /** 服务还没绑定完成就命中目录缓存源：先挂起，绑定完成后再起播，避免 player() 空指针 */
    private Vod pendingCatalogSource;
    /** 聚合线路是否已合并过其它源（列表刷新出来） */
    private boolean aggregateMerged;
    /** 缓冲已超阈值但聚合列表未就绪：等列表刷新后立即切线 */
    private boolean wantAggregateSwitch;
    private Runnable aggregateSwitchCheck;
    private long aggregateStallSince;
    /** 独立卡顿巡检：不依赖播放器回调，保证任何入口卡住都能在阈值内换线 */
    private Runnable stallTicker;
    private long tickerPosition = -1;
    private long tickerChangedAt;
    /** 开始等待播放的时间点，0 表示已发出播放结果 */
    private long waitingSince;
    /** 本次缓冲是否发生在已经出过画面之后（是才视为真正的播放卡顿） */
    private boolean bufferingDuringPlayback;
    /** 播放中每次缓冲的起止时间，用于识别反复卡顿（抖动） */
    private final List<long[]> stallEpisodes = new ArrayList<>();
    private long bufferingStartedAt = -1;
    /** 本线路首个画面出现的时间：其后的保护期内不做抖动判定 */
    private long sessionReadyAt;
    private long lastStutterSwitchMs;
    /** 整个聚合线路池都试过仍抖动：停止自动切换，提示用户手动换线路 */
    private boolean stutterGaveUp;
    /** 最近一次出画面的时间点，用于刚出画面后的保护期 */
    private long lastReadyAt;
    private int lastPlaybackState = Player.STATE_IDLE;
    /** Activity/宿主退出时设为 true，阻止所有后续 handler/tick/切线/toast */
    private volatile boolean shutdown;

    public VodPlaybackController(VodPlaybackHost host, VodDataSource dataSource, VodPlaybackState state) {
        this.host = host;
        this.dataSource = dataSource;
        this.state = state;
        this.historyPolicy = new VodHistoryPolicy();
        this.fallbackPolicy = new VodFallbackPolicy(this, state, host, dataSource);
        this.preloader = new VodPreloader(host, dataSource, state);
    }

    public void reset() {
        shutdown = false;
        pendingCatalogSource = null;
        cancelAggregatePrefetch();
        cancelAggregateByName();
        appliedSources.clear();
        prefetchingSources.clear();
        triedSources.clear();
        aggregateSourcesSeeded = false;
        aggregateFallbackMatching = false;
        aggregateLines.reset();
        pendingEpisodePosition = -1;
        pendingPositionMs = C.TIME_UNSET;
        pendingDurationMs = C.TIME_UNSET;
        pendingSourceSwitch = false;
        dataSource.cancelContent();
        preloader.clear();
        state.reset();
        clearSkipState();
        resetPlaybackWatch();
    }

    /**
     * 首页推荐点击进入：先按当前源立即播放，后台按片名搜索全部源并聚合成线路池。
     */
    public void startAggregateByName(String name) {
        if (TextUtils.isEmpty(name)) return;
        aggregateName = VodAggregator.normalize(name);
        aggregateNameItems.clear();
        aggregateRefType = host.getVodType();
        aggregateRefYear = host.getVodYear();
        aggregateRefMark = host.getVodMark();
        triedSources.clear();
        aggregateSourcesSeeded = false;
        aggregateFallbackMatching = false;
        catalogFailed = false;
        state.setAggregate(true);
        state.setAutoFallback(true);
        state.setSelectFirstSource(false);
        dataSource.searchContent(getSearchableSites(), name, false);
        aggregateDetailDeferred = true;
        aggregateMerged = false;
        wantAggregateSwitch = false;
        aggregateStallSince = 0;
        if (host.isCatalog()) {
            // 豆瓣条目不是 CMS 详情 ID，必须等到严格匹配的真实站点后再请求详情
            aggregateDetailTimeout = () -> {
                if (!aggregateDetailDeferred || !host.isCatalog()) return;
                // 已经收集到真实候选就直接起播，只有完全无候选才提示未找到
                if (!aggregateNameItems.isEmpty()) {
                    Vod candidate = aggregateNameItems.remove(0);
                    VodAggregator.rememberCatalogSource(host.getVodId(), candidate);
                    startCatalogSource(candidate);
                    return;
                }
                // 严格聚合没拿到候选，交给兜底再按片名搜一轮，不直接判失败
                rescueCatalogMatch();
            };
            App.post(aggregateDetailTimeout, 10000);
            // 同一豆瓣条目此前已匹配过真实源：直接起播，搜索继续在后台补充线路
            Vod cached = VodAggregator.recallCatalogSource(host.getVodId());
            if (cached != null && !cached.getId().isEmpty()) {
                startCatalogSource(cached);
            }
        } else {
            // 普通入口保持原行为：先用原源线路起播，后台继续补充聚合线路
            fireAggregateDetail();
        }
    }

    private void cancelAggregateByName() {
        pendingCatalogSource = null;
        aggregateName = "";
        aggregateNameItems.clear();
        aggregateRefType = "";
        aggregateRefYear = "";
        aggregateRefMark = "";
        appliedSources.clear();
        aggregateDetailDeferred = false;
        if (aggregateApply != null) {
            App.removeCallbacks(aggregateApply);
            aggregateApply = null;
        }
        if (aggregateDetailTimeout != null) {
            App.removeCallbacks(aggregateDetailTimeout);
            aggregateDetailTimeout = null;
        }
    }

    /**
     * 目录页命中真实源后起播。PlaybackService 还没绑定完成时先挂起，
     * 等 onPlaybackServiceReady 再执行，避免 player() 空指针崩溃。
     */
    private void startCatalogSource(Vod item) {
        if (item == null) return;
        if (!host.isPlaybackServiceReady()) {
            pendingCatalogSource = item;
            return;
        }
        host.prepareSource(item);
        fireAggregateDetail();
    }

    private void startPendingCatalogSource() {
        Vod pending = pendingCatalogSource;
        if (pending == null) return;
        if (!host.isPlaybackServiceReady()) return;
        pendingCatalogSource = null;
        host.prepareSource(pending);
        fireAggregateDetail();
    }

    /**
     * 详情为空触发自动降级搜索时，放弃按片名聚合，改由降级策略处理搜索结果。
     */
    void onFallbackSearch() {
        cancelAggregateByName();
    }

    /** 严格聚合没有候选时的兜底：直接按片名搜索，放宽年份与形态，只保留同名且非解说 */
    private void rescueCatalogMatch() {
        final String keyword = host.getVodName();
        final String doubanId = host.getVodId();
        if (keyword == null || keyword.isEmpty()) {
            showCatalogNoSource();
            return;
        }
        new Thread(() -> {
            Vod found = null;
            for (Site site : getSearchableSites()) {
                try {
                    Result result = SiteApi.searchContent(site, keyword, true, "1");
                    for (Vod item : result.getList()) {
                        if (item == null || item.getId().isEmpty()) continue;
                        if (VodAggregator.isCommentary(item.getName())) continue;
                        if (!VodAggregator.nameMatches(item.getName(), keyword)) continue;
                        item.setSite(site);
                        found = item;
                        break;
                    }
                } catch (Throwable ignored) {
                }
                if (found != null) break;
            }
            final Vod candidate = found;
            App.post(() -> {
                if (!aggregateDetailDeferred) return;
                if (candidate == null) {
                    showCatalogNoSource();
                    return;
                }
                VodAggregator.rememberCatalogSource(doubanId, candidate);
                startCatalogSource(candidate);
            });
        }, "catalog-rescue").start();
    }

    private void showCatalogNoSource() {
        catalogFailed = true;
        cancelAggregateByName();
        host.onDetailFallbackCancelled();
        host.renderEmptyDetail();
        host.showDetailMessage("未找到与片名、年份和类型匹配的播放源");
    }

    private List<Site> getSearchableSites() {
        List<Site> sites = new ArrayList<>();
        for (Site site : VodConfig.get().getSites()) {
            if (!site.isSearchable()) continue;
            if (host.isCatalog() && site.getType() != 0 && site.getType() != 1 && site.getType() != 3) continue;
            sites.add(site);
        }
        return sites;
    }

    private void collectAggregateByName(Result result) {
        if (result == null || !state.isAggregate() || aggregateName.isEmpty()) return;
        for (Vod item : result.getList()) {
            if (item == null || item.getId().isEmpty()) continue;
            // 记录当前片子在本源的分类/年份/备注，作为其它候选源的形态基准
            if (sameSource(item, host.getVodKey(), host.getVodId())) {
                if (aggregateRefType.isEmpty()) aggregateRefType = item.getTypeName();
                if (aggregateRefYear.isEmpty()) aggregateRefYear = item.getYear();
                if (aggregateRefMark.isEmpty()) aggregateRefMark = item.getRemarks();
                continue;
            }
            // fallback 模式下用模糊匹配（含季数保护），否则严格同名
            boolean matches = aggregateFallbackMatching
                    ? VodAggregator.nameMatches(item.getName(), host.getVodName())
                    : VodAggregator.sameTitle(item.getName(), host.getVodName());
            if (!matches) continue;
            // 同名但形态不一致（电影 ↔ 剧集）或年份差太多：不是同一部作品，直接排除
            if (!aggregateRefType.isEmpty() || !aggregateRefMark.isEmpty()) {
                int refKind = VodAggregator.mediaKind(aggregateRefType, aggregateRefMark);
                int itemKind = VodAggregator.mediaKind(item.getTypeName(), item.getRemarks());
                if (refKind != VodAggregator.KIND_UNKNOWN && itemKind != VodAggregator.KIND_UNKNOWN && refKind != itemKind) continue;
            }
            if (!VodAggregator.yearCompatible(aggregateRefYear, item.getYear())) continue;
            if (containsAggregateNameItem(item)) continue;
            // 测速已由搜索任务按源记录各自请求耗时，这里直接采用，避免用相邻回调时间差误判
            aggregateNameItems.add(item);
        }
        scheduleAggregateApply();
        // 目录入口用首个真实 CMS 候选替换豆瓣占位 key/id，其余候选继续聚合
        if (host.isCatalog() && aggregateDetailDeferred && !aggregateNameItems.isEmpty()) {
            Vod candidate = aggregateNameItems.remove(0);
            VodAggregator.rememberCatalogSource(host.getVodId(), candidate);
            startCatalogSource(candidate);
        } else if (aggregateDetailDeferred && !host.isCatalog() && !aggregateNameItems.isEmpty()) {
            fireAggregateDetail();
        }
    }

    private boolean containsAggregateNameItem(Vod item) {
        for (Vod old : aggregateNameItems) if (sameSource(item, old.getSiteKey(), old.getId())) return true;
        return false;
    }

    private boolean sameSource(Vod item, String key, String id) {
        return item.getSiteKey().equals(key) && item.getId().equals(id);
    }

    private void scheduleAggregateApply() {
        if (aggregateApply != null) App.removeCallbacks(aggregateApply);
        aggregateApply = this::applyAggregateByName;
        App.post(aggregateApply, AGGREGATE_NAME_DELAY_MS);
    }

    private void applyAggregateByName() {
        aggregateApply = null;
        if (!state.isAggregate() || aggregateName.isEmpty()) return;
        List<Vod> items = new ArrayList<>();
        items.add(currentSourceVod());
        items.addAll(aggregateNameItems);
        if (items.size() < 2) {
            if (host.isCatalog() && aggregateDetailDeferred) {
                scheduleAggregateApply();
                return;
            }
            // 仅当前源命中：先等全源搜索结果，超时后开 fallback 模糊匹配再搜一轮（放宽同名条件，仍含季数保护）
            long now = SystemClock.elapsedRealtime();
            if (aggregateStallSince <= 0) aggregateStallSince = now;
            if (now - aggregateStallSince < AGGREGATE_MAX_WAIT_MS) {
                scheduleAggregateApply();
                return;
            }
            if (!aggregateFallbackMatching) {
                // 严格同名 0 命中，开 fallback 模糊匹配模式再搜一轮
                aggregateFallbackMatching = true;
                dataSource.searchContent(getSearchableSites(), host.getVodName(), false);
                // 再给 5 秒让新结果回来
                aggregateStallSince = SystemClock.elapsedRealtime();
                scheduleAggregateApply();
                return;
            }
            // fallback 也没命中，真的没别的源了——强制视为就绪，后续切线彻底无路时调用降级策略兜底
            aggregateMerged = true;
            if (wantAggregateSwitch && isStillBuffering()) {
                wantAggregateSwitch = false;
                autoSwitchLine();
            }
            return;
        }
        List<Vod> newly = new ArrayList<>();
        for (Vod item : items) {
            String identity = VodAggregateLines.identity(item.getSiteKey(), item.getId());
            if (!appliedSources.contains(identity)) newly.add(item);
        }
        aggregateLines.setSources(items);
        host.renderSources(items);
        // 只把候选源留给降级策略按源切换，当前源不参与；只种一次，避免已尝试的源被放回
        if (!aggregateSourcesSeeded) {
            state.setSources(new ArrayList<>(items.subList(1, items.size())));
            aggregateSourcesSeeded = true;
        }
        aggregateMerged = true;
        // 已成功合并的源不会重复请求，失败的可由后续批次重试
        prefetchAggregate(newly);
        // 列表刷新后仍在缓冲：立即切线路
        if (wantAggregateSwitch && isStillBuffering()) {
            wantAggregateSwitch = false;
            autoSwitchLine();
        }
    }

    /**
     * 触发当前源详情加载并开播：到达 2 秒超时，或已收集到其它源时调用。
     */
    private void fireAggregateDetail() {
        if (!aggregateDetailDeferred) return;
        aggregateDetailDeferred = false;
        if (aggregateDetailTimeout != null) {
            App.removeCallbacks(aggregateDetailTimeout);
            aggregateDetailTimeout = null;
        }
        // 立即用已收集到的源预取详情，再加载当前源详情开播
        applyAggregateByName();
        checkId();
    }

    private Vod currentSourceVod() {
        Vod vod = new Vod();
        vod.setSite(Site.get(host.getVodKey(), sourceName()));
        vod.setId(host.getVodId());
        vod.setName(host.getVodName());
        vod.setPic(host.getVodPic());
        vod.setSpeedMs(0);
        return vod;
    }

    /**
     * 聚合搜索结果进入播放：把其余候选源与当前源的线路合并成一个线路池。
     * 线路按源搜索速度排序（当前源优先），任一线路失败自动切到下一线路/下一源。
     */
    public void setAggregateSources(List<Vod> items) {
        if (items == null || items.isEmpty()) return;
        state.setAggregate(true);
        state.setAutoFallback(true);
        state.setSelectFirstSource(false);
        triedSources.clear();
        state.setSources(items);
        aggregateSourcesSeeded = true;
        aggregateLines.setSources(items);
        host.renderSources(items);
        // 不在预取前标记 appliedSources，否则详情预取会被整体跳过；成功合并后 onPrefetched 再标记
        prefetchAggregate(items);
    }

    private void prefetchAggregate(List<Vod> items) {
        // 新批次只追加未执行过的源，不打断正在运行的批次
        ensureAggregateExecutor();
        int generation = aggregateGeneration;
        for (Vod item : items) {
            if (item == null || item.getId().isEmpty()) continue;
            // 当前源的详情由正常详情流程加载，避免重复请求
            if (item.getSiteKey().equals(host.getVodKey()) && item.getId().equals(host.getVodId())) continue;
            String identity = VodAggregateLines.identity(item.getSiteKey(), item.getId());
            if (appliedSources.contains(identity) || !prefetchingSources.add(identity)) continue;
            aggregateExecutor.execute(() -> prefetch(item, identity, generation));
        }
    }

    private void prefetch(Vod item, String identity, int generation) {
        Result result = null;
        try {
            result = dataSource.aggregateDetail(item.getSiteKey(), item.getId());
        } catch (Throwable e) {
            e.printStackTrace();
        }
        final Result data = result;
        App.post(() -> onPrefetched(item, identity, generation, data));
    }

    private void onPrefetched(Vod item, String identity, int generation, Result result) {
        prefetchingSources.remove(identity);
        if (result == null || generation != aggregateGeneration || !state.isAggregate()) return;
        if (result.getVod().getFlags().isEmpty()) return;
        List<Flag> flags = new ArrayList<>(result.getVod().getFlags());
        if (!aggregateLines.merge(item.getSiteKey(), item.getId(), item.getSiteName(), flags)) return;
        // 只有成功合并才标记，失败的源可在后续批次重新预取
        appliedSources.add(identity);
        state.setFlags(aggregateLines.getLines());
        host.renderFlags(state.getFlags());
        if (state.hasFlags()) host.renderFlagSelection(state.getFlag());
        if (state.getPlayingRequest() != null) preloader.update(state.getQuality());
    }

    private void ensureAggregateExecutor() {
        if (aggregateExecutor != null && !aggregateExecutor.isShutdown()) return;
        aggregateExecutor = Executors.newFixedThreadPool(3, runnable -> {
            Thread thread = new Thread(runnable, "vod-aggregate");
            thread.setDaemon(true);
            return thread;
        });
    }

    private void cancelAggregatePrefetch() {
        aggregateGeneration++;
        prefetchingSources.clear();
        if (aggregateExecutor != null) {
            aggregateExecutor.shutdownNow();
            aggregateExecutor = null;
        }
    }

    private String sourceName() {
        String name = VodConfig.get().getSite(host.getVodKey()).getName();
        return name.isEmpty() ? host.getVodKey() : name;
    }

    private void clearSkipState() {
        activeSkip = null;
        manualEndingTriggered = false;
    }

    public void checkId() {
        // 按片名聚合进入时，等聚合搜索结果（最多 2 秒）再加载当前源详情
        if (aggregateDetailDeferred) return;
        String id = resolveVodId();
        if (id.isEmpty() || id.startsWith(SEARCH_PREFIX)) detailEmpty(false);
        else if (!state.isDetailRequested(host.getVodKey(), id)) requestDetail();
    }

    private String resolveVodId() {
        String id = host.getVodId();
        if (!Source.isPush(id)) return id;
        host.usePushId(id);
        return host.getVodId();
    }

    public void requestDetail() {
        String key = host.getVodKey();
        String id = host.getVodId();
        state.setDetailRequest(key, id);
        state.setBuiltin(SiteApi.PUSH.equals(key) && Source.isBuiltin(id));
        // 首次进入也要有巡检兜底：详情/起播卡住时不能一直转圈
        waitingSince = SystemClock.elapsedRealtime();
        startStallTicker();
        dataSource.detailContent(key, id, state.isBuiltin());
    }

    public void onDetailResult(VodDetailResult detail) {
        if (detail == null || !detail.matches(host.getVodKey(), host.getVodId())) {
            // 原源 key/id 在当前设备上找不到有效源 → detailContent 请求回来但 matches 不上
            // 聚合模式下如果候选源已就绪（aggregateMerged=true），主动推进下一个源；
            // 否则等聚合搜索跑完后由 tickStall 空窗期自动推进
            if (state.isAggregate() && aggregateMerged) {
                Vod next = aggregateLines.nextSource(host.getVodKey(), host.getVodId(), triedSources);
                if (next != null) {
                    state.setPendingFlag(null);
                    fallbackSource(next);
                    return;
                }
                if (fallbackPolicy.tryNextSourceFromSeed()) return;
            }
            return;
        }
        Result result = detail.result();
        if (result.getList().isEmpty()) {
            detailEmpty(result.hasMsg());
            // 聚合模式下原源详情返回空：主动推进下一个候选源
            if (state.isAggregate() && !host.isHostFinishing()) {
                Vod next = aggregateLines.nextSource(host.getVodKey(), host.getVodId(), triedSources);
                if (next != null) {
                    fallbackSource(next);
                } else if (aggregateMerged) {
                    // 候选源已就绪但 aggregateLines 没有 → 从 state.sources 拿
                    fallbackPolicy.tryNextSourceFromSeed();
                } else {
                    // 聚合搜索还在跑：等 collectAggregateByName → applyAggregateByName 跑完后再推进
                    // tickStall 空窗期会在 aggregateMerged=true 时自动推进
                }
            }
        } else {
            detailLoaded(result.getVod());
        }
        host.showDetailMessage(result.getMsg());
    }

    private void updateVod(Vod item) {
        History history = state.getHistory();
        if (history == null) return;
        replaceVodId(history, item.getId());
        mergeFlags(item.getFlags());
        if (!item.getName().isEmpty()) item.checkName(history.getVodName());
        updateHistory(history, item);
        host.renderVodUpdate(item);
        publishActivePlaybackMetadata();
    }

    private void updateHistory(History history, Vod item) {
        String pic = item.getPic();
        String name = item.getName();
        boolean hasPic = !pic.isEmpty();
        boolean hasName = !name.isEmpty();
        if (hasPic) history.setVodPic(pic);
        if (hasName) history.setVodName(name);
        if (hasName || hasPic) historyPolicy.saveCurrent(history);
    }

    private void publishActivePlaybackMetadata() {
        Episode episode = findEpisode(state.getActiveRequest());
        if (episode != null) publishPlaybackMetadata(episode);
    }

    private void replaceVodId(History history, String id) {
        if (id.isEmpty()) return;
        if (Source.isPush(host.getVodId()) && !Source.isPush(id)) id = PUSH_PREFIX + id;
        if (id.equals(host.getVodId())) return;
        String oldKey = host.getHistoryKey();
        preloader.clear();
        host.setVodId(id);
        String newKey = host.getHistoryKey();
        history.replace(newKey);
        Keep.replace(oldKey, newKey);
    }

    public void onPlaybackResult(PlaybackResult<VodPlayRequest> playback) {
        if (playback == null || cannotApply(playback)) return;
        applyPlaybackResult(playback.result(), playback.request());
    }

    private boolean redirectPush(Result result) {
        if (result.hasMsg() || !Source.isPush(result.getUrl().v())) return false;
        redirectPush(result.getUrl().v());
        return true;
    }

    public void redirectPush(String url) {
        String target = url.substring(PUSH_PREFIX.length());
        dataSource.cancelContent();
        preloader.clear();
        state.clearPlayRequest();
        String id = host.getVodId();
        boolean sameVideo = SiteApi.PUSH.equals(host.getVodKey()) && Source.isPush(id) && id.substring(PUSH_PREFIX.length()).equals(target);
        if (target.isEmpty() || sameVideo) playbackError(ResUtil.getString(R.string.error_play_url));
        else host.openPush(target);
    }

    private void applyPlaybackResult(Result result, VodPlayRequest request) {
        Episode episode = findEpisode(request);
        if (episode == null) return;
        result.getUrl().set(request.getQualityPosition());
        if (redirectPush(result)) return;
        if (!result.getResolvedEpisodes().isEmpty()) {
            resolveEpisodes(result, request);
            return;
        }
        applyPlaybackState(result, request);
        renderPlaybackResult(result, episode);
        startPlayback(result, request.getStartPositionMs() == C.TIME_UNSET ? startPositionMs() : request.getStartPositionMs(), episode);
        preloader.update(result);
    }

    private void resolveEpisodes(Result result, VodPlayRequest request) {
        updateResolvedVod(result);
        Flag flag = state.findFlag(host.getVodKey(), request);
        Episode selected = updateResolvedEpisodes(flag, request.getId(), result.getResolvedEpisodes());
        selectResolvedEpisode(flag, selected);
        requestResolvedPlayback(flag, selected, result, request);
    }

    private void updateResolvedVod(Result result) {
        if (result.getList().isEmpty()) return;
        updateVod(result.getVod());
        result.setList(List.of());
    }

    private Episode updateResolvedEpisodes(Flag flag, String id, List<Episode> items) {
        List<Episode> episodes = new ArrayList<>(items);
        Episode selected = episodes.stream().filter(Episode::isSelected).findFirst().orElseThrow();
        if (state.getHistory() != null && state.getHistory().isRevSort()) Collections.reverse(episodes);
        replaceResolvedEpisodes(flag, SourceUrl.original(id), episodes);
        return selected;
    }

    private void requestResolvedPlayback(Flag flag, Episode episode, Result result, VodPlayRequest request) {
        VodPlayRequest next = request.withEpisode(episode);
        state.setPendingRequest(next);
        host.renderEpisodes(flag.getEpisodes());
        host.renderEpisodeSelection(episode);
        dataSource.resolveContent(next, result);
        host.onPlaybackRequested();
    }

    private void selectResolvedEpisode(Flag flag, Episode episode) {
        flag.toggle(true, episode);
        preloader.clear();
        History history = state.getHistory();
        if (history == null) return;
        long position = history.getPosition();
        long duration = history.getDuration();
        historyPolicy.updateEpisode(history, flag, episode);
        history.setPosition(position);
        history.setDuration(duration);
    }

    private void replaceResolvedEpisodes(Flag flag, String id, List<Episode> episodes) {
        List<Episode> current = flag.getEpisodes();
        int position = -1;
        for (int i = current.size() - 1; i >= 0; i--) {
            if (!SourceUrl.original(current.get(i).getUrl()).equals(id)) continue;
            position = i;
            current.remove(i);
        }
        if (position < 0) throw new IllegalStateException("Source episode is no longer selected");
        current.addAll(position, episodes);
    }

    private void renderPlaybackResult(Result result, Episode episode) {
        host.renderUseParse(state.isUseParse());
        host.renderQuality(result, result.getUrl().isMulti());
        if (result.hasDesc()) host.renderDescription(result.getDesc());
        if (result.hasArtwork()) host.renderArtwork(result.getArtwork());
        host.loadDanmaku(result, state.getHistory(), episode);
    }

    private void applyPlaybackState(Result result, VodPlayRequest request) {
        waitingSince = 0;
        clearSkipState();
        if (request != state.getPlayingRequest()) resetPlaybackWatch();
        cancelRequestWatchdog();
        lineSwitchAttempts = 0;
        lastProgressPosition = -1;
        state.setQuality(result);
        state.setPlayingRequest(request);
        state.setUseParse(result.isUseParse());
        state.setQualityPosition(request.getQualityPosition());
        History history = state.getHistory();
        if (history != null && request.getStartPositionMs() != C.TIME_UNSET) history.setPosition(request.getStartPositionMs());
        else if (history != null && result.hasPosition()) history.setPosition(result.getPosition());
        if (!result.getList().isEmpty()) updateVod(result.getVod());
    }

    private void startPlayback(Result result, long startPositionMs, Episode episode) {
        MediaMetadata metadata = publishPlaybackMetadata(episode);
        host.setPlaybackEnding(state.getHistory() == null ? 0 : state.getHistory().getEnding());
        host.startPlayback(result, state.isUseParse(), startPositionMs, metadata);
    }

    public void onSearchResult(Result result) {
        if (catalogFailed) return;
        if (!aggregateName.isEmpty()) collectAggregateByName(result);
        else fallbackPolicy.onSearchResult(result);
    }

    /**
     * 播放状态回调：统计可感知的缓冲卡顿，达到阈值后自动切到更快线路。
     */
    public void onPlaybackState(int playbackState) {
        lastPlaybackState = playbackState;
        if (playbackState == Player.STATE_BUFFERING) {
            if (bufferingSince < 0) {
                bufferingSince = SystemClock.elapsedRealtime();
                bufferingStartedAt = bufferingSince;
                // 已经出过画面才缓冲，才算真正的播放卡顿；起播阶段的缓冲不在这里判死
                bufferingDuringPlayback = playbackReady;
                scheduleBufferingWatchdog();
                // 播放中再次缓冲：10 秒内出现 2 次就立即换线
                if (bufferingDuringPlayback) onBufferingStarted(bufferingSince);
            }
            return;
        }
        cancelBufferingWatchdog();
        if (playbackState != Player.STATE_READY) {
            bufferingSince = -1;
            bufferingStartedAt = -1;
            return;
        }
        long now = SystemClock.elapsedRealtime();
        long waited = bufferingSince < 0 ? 0 : now - bufferingSince;
        boolean recorded = bufferingDuringPlayback && bufferingStartedAt >= 0;
        if (recorded) recordStallEpisode(bufferingStartedAt, now);
        bufferingSince = -1;
        bufferingStartedAt = -1;
        // 已经出画面：取消等待聚合列表的切线标记
        wantAggregateSwitch = false;
        aggregateStallSince = 0;
        boolean firstReady = !playbackReady;
        playbackReady = true;
        // 本线路首个画面出现后重新开始计抖动保护期
        if (firstReady) sessionReadyAt = now;
        // 刚出画面：重置进度计时并进入保护期，避免「画面刚出来就被自动切走」
        lastReadyAt = now;
        lastProgressAt = lastReadyAt;
        // 只有播放过程中的卡顿才按等待时长判切线；起播慢但已成功出画面就不再切
        if (host.isPlayerPlaying() && bufferingDuringPlayback) onStall(waited);
        bufferingDuringPlayback = false;
        // 恢复播放后按累计抖动再评估一次，覆盖「每次都能恢复但频繁卡」的情况
        if (recorded) checkStutterRules(now);
    }

    /** 缓冲开始时统计 10 秒内的缓冲次数，达到 2 次立即换线。 */
    private void onBufferingStarted(long now) {
        pruneStallEpisodes(now);
        int count = 1;
        for (long[] episode : stallEpisodes) {
            if (now - episode[1] <= STUTTER_BURST_WINDOW_MS) count++;
        }
        if (count < STUTTER_BURST_COUNT) return;
        android.util.Log.i("SYCSTALL", "burst stutter count=" + count + " -> switch line");
        requestStutterSwitch(now);
    }

    private void recordStallEpisode(long start, long end) {
        if (end <= start) return;
        stallEpisodes.add(new long[]{start, end});
    }

    private void pruneStallEpisodes(long now) {
        for (int i = stallEpisodes.size() - 1; i >= 0; i--) {
            if (now - stallEpisodes.get(i)[1] > STUTTER_TOTAL_WINDOW_MS) stallEpisodes.remove(i);
        }
    }

    /** 累计抖动判定：90 秒内卡 3 次且累计缓冲 8 秒（或缓冲占比 35%）即换线。 */
    private void checkStutterRules(long now) {
        if (stutterGaveUp || shutdown || !playbackReady) return;
        if (sessionReadyAt > 0 && now - sessionReadyAt < LINE_READY_GRACE_MS) return;
        if (isSeekWindowActive() || isNearPlaybackEnd()) return;
        pruneStallEpisodes(now);
        long from = Math.max(sessionReadyAt, now - STUTTER_TOTAL_WINDOW_MS);
        int count = 0;
        long total = 0;
        for (long[] episode : stallEpisodes) {
            if (episode[0] < from) continue;
            count++;
            total += Math.max(0, episode[1] - episode[0]);
        }
        if (count < STUTTER_TOTAL_COUNT) return;
        long elapsed = Math.max(1000, now - from);
        boolean frequent = total >= STUTTER_TOTAL_BUFFER_MS;
        boolean heavy = total * 100 >= elapsed * STUTTER_BUFFER_RATIO;
        if (!frequent && !heavy) return;
        android.util.Log.i("SYCSTALL", "cumulative stutter count=" + count + " total=" + total + " elapsed=" + elapsed);
        requestStutterSwitch(now);
    }

    /** 抖动换线：优先切到没抖过的线路，整个聚合池都试过才判定片源问题。 */
    private void requestStutterSwitch(long now) {
        if (stutterGaveUp || shutdown) return;
        if (sessionReadyAt > 0 && now - sessionReadyAt < LINE_READY_GRACE_MS) return;
        if (isSeekWindowActive() || isNearPlaybackEnd()) return;
        if (now - lastStutterSwitchMs < STUTTER_SWITCH_COOLDOWN_MS) return;
        lastStutterSwitchMs = now;
        stallEpisodes.clear();
        if (autoSwitchLine(true)) return;
        // 还在自动切线冷却里：等下一次卡顿事件再试，不急着判定片源问题
        if (now - lastAutoSwitchMs < AUTO_SWITCH_COOLDOWN_MS) return;
        if (!hasUntriedRoute()) {
            stutterGaveUp = true;
            android.util.Log.i("SYCSTALL", "aggregate routes exhausted, stop auto switch");
            host.showSourceUnstable();
        }
    }

    /** 聚合线路池里是否还有没试过的线路或候选源。 */
    private boolean hasUntriedRoute() {
        if (state.hasFlags() && state.findFastestLine(state.getFlag()) != null) return true;
        return state.isAggregate() && aggregateLines.nextSource(host.getVodKey(), host.getVodId(), triedSources) != null;
    }

    /** 网络仍在下载（≥300KB/s）说明线路只是慢，把缓冲阈值放宽，多给它一点时间 */
    private boolean slowButDownloading() {
        return Traffic.currentKbps() >= SLOW_LINE_MIN_KBPS;
    }

    /** 快进/快退后的 10 秒内放宽到 3 秒；同步/继续观看（聚合）入口 3 秒；其余 2 秒 */
    private long stallThreshold() {
        long base;
        if (isSeekWindowActive()) base = SEEK_STALL_MS;
        else if (state.isAggregate()) base = AGGREGATE_STALL_MS;
        else base = STALL_SWITCH_MS;
        return slowButDownloading() ? Math.max(base, SLOW_LINE_STALL_MS) : base;
    }

    private boolean isSeekWindowActive() {
        return lastSeekMs > 0 && SystemClock.elapsedRealtime() - lastSeekMs <= SEEK_WINDOW_MS;
    }

    /**
     * 聚合入口的卡顿处理：缓冲已超阈值但线路列表还没刷出来时先不切，
     * 标记后等列表合并进来立即切；兜底 8 秒后即使列表没齐也用现有线路切。
     */
    private boolean tryAutoSwitchOnStall() {
        long now = SystemClock.elapsedRealtime();
        // 刚出画面的保护期内不切走：先让它播一会，真的又卡了下一轮再按原规则切
        if (playbackReady && lastReadyAt > 0 && now - lastReadyAt < LINE_READY_GRACE_MS) return false;
        if (!state.isAggregate()) return autoSwitchLine();
        if (aggregateStallSince <= 0) aggregateStallSince = now;
        boolean waitExceeded = now - aggregateStallSince >= AGGREGATE_MAX_WAIT_MS;
        if (!aggregateMerged && !waitExceeded) {
            wantAggregateSwitch = true;
            scheduleAggregateSwitchCheck();
            // 返回 false 表示「还没切、继续等」，调用方的 watchdog 需要继续重排
            return false;
        }
        wantAggregateSwitch = false;
        return autoSwitchLine();
    }

    private boolean isStillBuffering() {
        if (host.isPlayerPlaying() && playbackReady) return false;
        return bufferingSince >= 0 || lastPlaybackState == Player.STATE_BUFFERING || !playbackReady || state.getPendingRequest() != null;
    }

    private void scheduleAggregateSwitchCheck() {
        if (aggregateSwitchCheck != null) return;
        aggregateSwitchCheck = () -> {
            aggregateSwitchCheck = null;
            if (!wantAggregateSwitch) return;
            if (!isStillBuffering()) {
                wantAggregateSwitch = false;
                aggregateStallSince = 0;
                return;
            }
            long now = SystemClock.elapsedRealtime();
            if (aggregateMerged || now - aggregateStallSince >= AGGREGATE_MAX_WAIT_MS) {
                wantAggregateSwitch = false;
                if (!autoSwitchLine() && lineSwitchAttempts < MAX_LINE_SWITCH_ATTEMPTS && isStillBuffering()) {
                    // 切换失败（冷却中/暂无可用线路）：继续排期重试，直到成功或次数用尽
                    wantAggregateSwitch = true;
                    scheduleAggregateSwitchCheck();
                }
                return;
            }
            scheduleAggregateSwitchCheck();
        };
        App.post(aggregateSwitchCheck, 1000);
    }

    /**
     * 缓冲一直不恢复时的兜底：2 秒（快进/快退后 3 秒）仍无画面就主动切线路。
     */
    private void scheduleBufferingWatchdog() {
        cancelBufferingWatchdog();
        long delay = stallThreshold();
        bufferingWatchdog = () -> {
            bufferingWatchdog = null;
            if (bufferingSince < 0) return;
            if (tryAutoSwitchOnStall()) return;
            // 次数用尽时：网络仍在高速下载说明线路只是慢，多等一会儿继续观察，别急着放弃
            if (lineSwitchAttempts >= MAX_LINE_SWITCH_ATTEMPTS && !slowButDownloading()) return;
            scheduleBufferingWatchdog();
        };
        App.post(bufferingWatchdog, delay);
    }

    private void cancelBufferingWatchdog() {
        if (bufferingWatchdog == null) return;
        App.removeCallbacks(bufferingWatchdog);
        bufferingWatchdog = null;
    }

    /**
     * 请求发出后迟迟没有开播（链接解析/加载超过阈值）也视为卡顿，直接换线路。
     */
    private void scheduleRequestWatchdog(VodPlayRequest request) {
        cancelRequestWatchdog();
        long delay = stallThreshold();
        requestWatchdog = () -> {
            requestWatchdog = null;
            if (state.getPendingRequest() != request) return;
            if (tryAutoSwitchOnStall()) return;
            if (lineSwitchAttempts >= MAX_LINE_SWITCH_ATTEMPTS) return;
            scheduleRequestWatchdog(request);
        };
        App.post(requestWatchdog, delay);
    }

    private void cancelRequestWatchdog() {
        if (requestWatchdog == null) return;
        App.removeCallbacks(requestWatchdog);
        requestWatchdog = null;
    }

    /**
     * 播放器仍报播放中但进度长时间不前进（流卡死时不一定回调 BUFFERING），同样触发换线。
     */
    private void monitorProgress(long position, long duration) {
        long now = SystemClock.elapsedRealtime();
        if (position != lastProgressPosition) {
            lastProgressPosition = position;
            lastProgressAt = now;
            return;
        }
        if (position <= 0 || !host.isPlayerPlaying()) return;
        if (duration > 0 && position >= duration - NEAR_END_GUARD_MS) return;
        // 刚出画面先观察一会，避免起播瞬间进度还没跳就被判成卡死
        if (playbackReady && lastReadyAt > 0 && now - lastReadyAt < LINE_READY_GRACE_MS) return;
        if (now - lastProgressAt < stallThreshold()) return;
        if (tryAutoSwitchOnStall()) lastProgressAt = now;
    }

    private void onStall(long waited) {
        if (waited < stallThreshold()) return;
        tryAutoSwitchOnStall();
    }

    /**
     * 切换到下一条可用线路（聚合池按源速度排序；非聚合入口退化为同源换线）。
     */
    private boolean autoSwitchLine() {
        return autoSwitchLine(false);
    }

    /**
     * 切换到下一条可用线路（聚合池按源速度排序；非聚合入口退化为同源换线）。
     * @param forStutter 抖动换线：需要覆盖整个线路池，不受常规次数上限约束
     */
    private boolean autoSwitchLine(boolean forStutter) {
        if (shutdown) return false;
        long now = SystemClock.elapsedRealtime();
        int limit = forStutter ? MAX_STUTTER_SWITCH_ATTEMPTS : MAX_LINE_SWITCH_ATTEMPTS;
        if (lineSwitchAttempts >= limit) return false;
        if (now - lastAutoSwitchMs < AUTO_SWITCH_COOLDOWN_MS) return false;
        // 片尾几秒内的缓冲属于正常收尾，不切线路，直接进入下一集（避免一直卡在结尾）
        if (isNearPlaybackEnd()) {
            cancelBufferingWatchdog();
            bufferingSince = -1;
            playbackEnded();
            return true;
        }
        // 失败也要计数，避免所有线路都不可用时无限重试
        lineSwitchAttempts++;
        lastAutoSwitchMs = now;
        if (!switchSlowLine()) return false;
        playbackReady = false;
        bufferingSince = -1;
        lastProgressPosition = -1;
        cancelBufferingWatchdog();
        return true;
    }

    private boolean isNearPlaybackEnd() {
        long duration = host.getPlayerDuration();
        long position = host.getPlayerPosition();
        return duration > 0 && position > 0 && position >= duration - NEAR_END_GUARD_MS;
    }

    /**
     * 当前线路卡顿时，按线路池中源速度最快的线路依次切换；
     * 线路池里没有第二条可用线路时，直接换到下一个候选源。
     */
    private boolean switchSlowLine() {
        if (shutdown) return false;
        // 聚合结果可能晚于首帧返回：只要聚合池更全就灌进当前状态，避免「无线路可切」
        if (aggregateLines.getLines().size() > state.getFlags().size()) state.setFlags(aggregateLines.getLines());
        if (state.hasFlags()) {
            Flag current = state.getFlag();
            // 加载中也可能只有 pendingRequest，有请求才标记当前线路失败
            if (state.getActiveRequest() != null) state.failLine(current);
            Flag next = state.findFastestLine(current);
            if (next != null) {
                host.showSwitchLine(next);
                selectLine(next);
                return true;
            }
        }
        return switchNextSource();
    }

    /**
     * 线路池没有可切线路时，直接换到另一个候选源并重新拉详情。
     */
    private boolean switchNextSource() {
        if (shutdown) return false;
        if (!state.isAggregate()) return false;
        Vod source = aggregateLines.nextSource(host.getVodKey(), host.getVodId(), triedSources);
        if (source != null) {
            // 清掉旧的待选线路，避免新源详情返回后被旧源的线路抢走
            state.setPendingFlag(null);
            host.showSwitchSource(source);
            switchSource(source, true);
            // 换源后详情加载期间也要有巡检盯着，避免再次卡住时无人换线
            startStallTicker();
            return true;
        }
        // 聚合池里也没别的候选源了：走真正的降级——让 fallbackPolicy 用 state.sources 里种的候选源换，
        // 再不行它自己会触发一次真正的全源搜索（search）来保底。
        if (fallbackPolicy.tryNextSourceFromSeed()) {
            startStallTicker();
            return true;
        }
        return false;
    }

    private void resetPlaybackWatch() {
        bufferingSince = -1;
        bufferingStartedAt = -1;
        stallEpisodes.clear();
        sessionReadyAt = 0;
        lastStutterSwitchMs = 0;
        stutterGaveUp = false;
        lastSeekMs = -1;
        playbackReady = false;
        bufferingDuringPlayback = false;
        lastReadyAt = 0;
        lineSwitchAttempts = 0;
        lastProgressPosition = -1;
        lastProgressAt = 0;
        cancelBufferingWatchdog();
        cancelRequestWatchdog();
        stopStallTicker();
        wantAggregateSwitch = false;
        aggregateStallSince = 0;
        if (aggregateSwitchCheck != null) {
            App.removeCallbacks(aggregateSwitchCheck);
            aggregateSwitchCheck = null;
        }
    }

    /**
     * 宿主（PlaybackActivity / Fragment / ViewModel）退出时调用：
     * 阻止所有后续 tick、切线、toast，并清掉已 post 的 handler。
     * 重复调用安全。
     */
    public void shutdown() {
        shutdown = true;
        resetPlaybackWatch();
        // cancelAggregatePrefetch 内部已关闭并置空 aggregateExecutor，不要再二次调用
        cancelAggregatePrefetch();
        cancelAggregateByName();
        dataSource.cancelContent();
        preloader.clear();
    }

    /**
     * 独立卡顿巡检：每 500ms 看一次播放进度。
     * 缓冲时播放器不一定回调 BUFFERING、也不会 report 播放中，因此这里以「进度是否前进」为准。
     * 暂停/空闲状态不参与，避免用户暂停时误切线路。
     */
    private void startStallTicker() {
        stopStallTicker();
        tickerPosition = -1;
        tickerChangedAt = SystemClock.elapsedRealtime();
        stallTicker = this::tickStall;
        App.post(stallTicker, 500);
    }

    private void tickStall() {
        stallTicker = null;
        if (shutdown) return;
        if (lastPlaybackState == Player.STATE_ENDED || host.isHostFinishing()) return;
        // 详情加载/换源空窗期没有在途请求：只保持巡检，不做卡顿判定
        if (state.getActiveRequest() == null && !pendingSourceSwitch) {
            // 聚合模式下原源详情失败/还没回来，但聚合搜索已经收集到候选源 → 主动推进下一个源
            if (state.isAggregate() && aggregateMerged && !aggregateNameItems.isEmpty()) {
                Vod next = aggregateLines.nextSource(host.getVodKey(), host.getVodId(), triedSources);
                if (next != null) {
                    fallbackSource(next);
                    stallTicker = this::tickStall;
                    App.post(stallTicker, 500);
                    return;
                }
                if (fallbackPolicy.tryNextSourceFromSeed()) {
                    stallTicker = this::tickStall;
                    App.post(stallTicker, 500);
                    return;
                }
            }
            if (!host.hasPlaybackSession() && waitingSince > 0 && SystemClock.elapsedRealtime() - waitingSince >= FIRST_PLAY_TIMEOUT_MS) {
                // 既没有在途请求也没有开播，候选源也走完了：结束转圈并提示，避免无限加载
                waitingSince = 0;
                stopStallTicker();
                host.renderEmptyDetail();
                return;
            }
            stallTicker = this::tickStall;
            App.post(stallTicker, 500);
            return;
        }
        boolean paused = lastPlaybackState == Player.STATE_READY && !host.isPlayerPlaying() && playbackReady;
        if (isNearPlaybackEnd()) {
            tickerChangedAt = SystemClock.elapsedRealtime();
        } else if (!paused) {
            // 缓冲/加载/卡死时进度不前进即视为卡顿；仅在用户暂停时不介入
            long position = host.getPlayerPosition();
            long now = SystemClock.elapsedRealtime();
            if (position != tickerPosition) {
                tickerPosition = position;
                tickerChangedAt = now;
            } else if (now - tickerChangedAt >= stallThreshold()) {
                if (tryAutoSwitchOnStall()) {
                    // 换线后从新的 request 重新计时
                    tickerPosition = -1;
                }
                tickerChangedAt = SystemClock.elapsedRealtime();
            }
        } else {
            tickerChangedAt = SystemClock.elapsedRealtime();
        }
        stallTicker = this::tickStall;
        App.post(stallTicker, 500);
    }

    private void stopStallTicker() {
        if (stallTicker != null) App.removeCallbacks(stallTicker);
        stallTicker = null;
        tickerPosition = -1;
    }

    public void selectFlag(Flag item) {
        selectFlag(item, false);
    }

    private void selectFlag(Flag item, boolean force) {
        if (!state.hasFlags()) return;
        Flag selected = resolveFlag(item);
        if (selected == null) return;
        if (!ensureSource(selected)) return;
        if (!force && selected.isSelected()) return;
        preloader.clear();
        Episode previous = state.hasEpisode() ? state.getEpisode() : null;
        int previousIndex = state.hasEpisode() ? state.getFlag().getPosition() : -1;
        bindFlag(selected);
        seamless(selected, previous, previousIndex);
        // 换线路后重新统计抖动：新线路的起播缓冲不算卡顿，首个画面出来后再开始判断
        playbackReady = false;
        bufferingDuringPlayback = false;
        bufferingStartedAt = -1;
        stallEpisodes.clear();
        sessionReadyAt = 0;
    }

    /**
     * 当前线路属于其它源时，先切源并等详情加载后再继续选中该线路。
     */
    private boolean ensureSource(Flag flag) {
        if (!state.isAggregate() || flag == null || !flag.hasSource()) return true;
        if (android.text.TextUtils.equals(flag.getSourceKey(), host.getVodKey()) && android.text.TextUtils.equals(flag.getSourceId(), host.getVodId())) return true;
        Vod source = aggregateLines.sourceOf(flag);
        if (source == null) return true;
        pendingEpisodePosition = state.hasEpisode() ? state.getFlag().getPosition() : -1;
        pendingEpisodeName = state.hasEpisode() && state.getEpisode() != null ? state.getEpisode().getName() : "";
        pendingSourceSwitch = true;
        capturePendingProgress();
        state.setPendingFlag(flag);
        saveCurrentHistory();
        preloader.clear();
        state.clearPlayRequest();
        host.showSwitchSource(source);
        host.prepareSource(source);
        requestDetail();
        startStallTicker();
        return false;
    }

    /**
     * 自动降级用：切到线路池中的指定线路（可能跨源）。
     */
    void selectLine(Flag item) {
        selectFlag(item, true);
    }

    private void bindFlag(Flag selected) {
        for (Flag flag : state.getFlags()) flag.setSelected(selected);
        host.renderFlagSelection(selected);
        host.renderEpisodes(selected.getEpisodes());
        host.renderQualityVisible(false);
    }

    public void selectEpisode(Episode item) {
        if (!state.hasFlags()) return;
        if (preloader.seek(item)) return;
        saveCurrentHistory();
        Flag selected = state.getFlag();
        for (Flag flag : state.getFlags()) flag.toggle(flag == selected, item);
        historyPolicy.updateEpisode(state.getHistory(), state.getFlag(), item);
        applyPendingProgress(state.getHistory());
        host.renderEpisodeSelection(item);
        playEpisode(item);
    }

    public void onPreloadError(VodPlayRequest request) {
        preloader.onError(request);
    }

    public void onPreloadTransition(VodPlayRequest request, long oldPositionMs, long oldDurationMs) {
        VodPlaybackState.PreloadEntry preload = state.getPreload();
        if (preload == null || preload.isPending() || preload.request() != request) return;
        Flag selected = state.findFlag(host.getVodKey(), request);
        Episode episode = state.findEpisode(host.getVodKey(), selected, request);
        if (episode == null) return;
        saveHistory(false, System.currentTimeMillis(), oldPositionMs, oldDurationMs);
        state.consumePreload(host.getVodKey(), selected, episode);
        for (Flag flag : state.getFlags()) flag.toggle(flag == selected, episode);
        historyPolicy.updateEpisode(state.getHistory(), selected, episode);
        host.renderEpisodeSelection(episode);
        applyPlaybackState(preload.result(), request);
        renderPlaybackResult(preload.result(), episode);
        publishPlaybackMetadata(episode);
        preloader.update(preload.result());
    }

    private void playEpisode(Episode item) {
        VodPlaybackState.PreloadEntry preload = preloader.consume(item);
        host.stopPlaybackForRefresh();
        if (preload == null) {
            requestSelectedEpisode();
            return;
        }
        applyPlaybackResult(preload.result(), preload.request());
    }

    public void selectQuality(Result result) {
        if (!state.hasEpisode()) return;
        if (redirectPush(result)) return;
        long position = host.getPlayerPosition();
        saveCurrentHistory();
        state.setQualityPosition(result.getUrl().getPosition());
        preloader.clear();
        host.stopPlaybackForRefresh();
        requestPlayer(state.getFlag(), state.getEpisode(), position);
    }

    public void selectParse(Parse item) {
        VodConfig.get().setParse(item);
        refresh();
    }

    private void mergeFlags(List<Flag> items) {
        if (items.isEmpty()) return;
        if (state.isAggregate()) {
            if (aggregateLines.merge(host.getVodKey(), host.getVodId(), sourceName(), items)) {
                state.setFlags(aggregateLines.getLines());
                host.renderFlags(state.getFlags());
                if (state.hasFlags()) host.renderFlagSelection(state.getFlag());
            }
            return;
        }
        if (state.hasFlags()) {
            Flag activated = state.getFlag();
            for (Flag item : items) mergeFlag(activated, item);
        } else {
            state.setFlags(items);
        }
        host.renderFlags(state.getFlags());
    }

    public void selectSource(Vod item) {
        switchSource(item, false);
    }

    void fallbackSource(Vod item) {
        switchSource(item, true);
    }

    private void switchSource(Vod item, boolean autoFallback) {
        state.setAutoFallback(autoFallback || state.isAggregate());
        if (state.isAggregate() && state.hasEpisode() && pendingEpisodePosition < 0) {
            pendingEpisodePosition = state.getFlag().getPosition();
            pendingEpisodeName = state.getEpisode() == null ? "" : state.getEpisode().getName();
        }
        if (state.isAggregate()) pendingSourceSwitch = true;
        capturePendingProgress();
        saveCurrentHistory();
        preloader.clear();
        state.clearPlayRequest();
        host.prepareSource(item);
        requestDetail();
        startStallTicker();
    }

    /**
     * 记录切线前的播放进度，切到新源后按同一集恢复到该进度，避免从头播放。
     */
    private void capturePendingProgress() {
        if (host.isLivePlayback() || !host.canTrackPlaybackProgress()) return;
        long position = host.getPlayerPosition();
        if (position <= 0) return;
        pendingPositionMs = position;
        pendingDurationMs = host.getPlayerDuration();
    }

    /**
     * 把切线前的进度迁移到新源的 History，并保留新源已有记录中更靠后的进度。
     */
    private void applyPendingProgress(History history) {
        if (history == null || pendingPositionMs < 0) return;
        long position = Math.max(pendingPositionMs, history.getPosition());
        long duration = Math.max(pendingDurationMs, history.getDuration());
        pendingPositionMs = C.TIME_UNSET;
        pendingDurationMs = C.TIME_UNSET;
        history.setPosition(position);
        if (duration > 0) history.setDuration(duration);
        historyPolicy.saveCurrent(history);
    }

    public void search(String keyword) {
        fallbackPolicy.search(keyword, false);
    }

    public void manualSwitchSource() {
        state.clearFailedLines();
        fallbackPolicy.manualSwitchSource();
    }

    public void playbackError(String msg) {
        preloader.clear();
        cancelRequestWatchdog();
        if (isResolvedPlayback()) cancelResolvedPlayback();
        host.resetPlaybackForError(msg);
        fallbackPolicy.playbackError();
    }

    private boolean isResolvedPlayback() {
        History history = state.getHistory();
        return history != null && SourceUrl.isResolved(history.getEpisodeUrl());
    }

    private void cancelResolvedPlayback() {
        dataSource.cancelContent();
        state.clearPlayRequest();
        Source.get().exit();
    }

    public void playbackEnded() {
        nextEpisode(true);
    }

    private boolean isPlaybackResolutionFailed() {
        Result result = state.getQuality();
        return result.hasMsg() && result.getUrl().isEmpty();
    }

    public void replay() {
        if (state.getHistory() != null) state.getHistory().setPosition(C.TIME_UNSET);
        if (isResolvedPlayback() || isPlaybackResolutionFailed()) reloadPlayback();
        else if (host.isPlayerEmpty()) refresh();
        else host.replay(startPositionMs());
    }

    public void refresh() {
        saveCurrentHistory();
        reloadPlayback();
    }

    private void reloadPlayback() {
        preloader.clear();
        host.stopPlaybackForRefresh();
        restorePlaybackSelection(state.getPlayingRequest());
        requestSelectedEpisode();
    }

    public void onPlaybackServiceReady() {
        startPendingCatalogSource();
        MediaMetadata metadata = state.getPlaybackMetadata();
        if (metadata != null) host.renderPlaybackMetadata(metadata);
        VodPlayRequest request = state.getPlayingRequest();
        if (request == null) return;
        if (host.hasPlaybackSession()) {
            if (state.getPreload() == null) preloader.update(state.getQuality());
            return;
        }
        restorePlaybackSelection(request);
        requestSelectedEpisode();
    }

    private void requestSelectedEpisode() {
        History history = state.getHistory();
        if (state.hasFlags() && history != null && SourceUrl.isResolved(history.getEpisodeUrl())) requestSavedEpisode(history);
        else if (state.hasEpisode()) requestPlayer(state.getFlag(), state.getEpisode(), C.TIME_UNSET);
    }

    public void nextEpisode(boolean notify) {
        boolean reversed = state.getHistory() != null && state.getHistory().isRevPlay();
        moveEpisode(reversed ? -1 : 1, notify, reversed);
    }

    public void prevEpisode(boolean notify) {
        boolean reversed = state.getHistory() != null && state.getHistory().isRevPlay();
        moveEpisode(reversed ? 1 : -1, notify, reversed);
    }

    private void moveEpisode(int offset, boolean notify, boolean reversed) {
        if (!state.hasEpisode()) return;
        Episode item = state.getRelativeEpisode(offset);
        if (!item.isSelected()) selectEpisode(item);
        else if (notify && offset > 0) host.showNoNext(reversed);
        else if (notify) host.showNoPrev(reversed);
    }

    public void reverseEpisode(boolean scroll) {
        if (!state.hasFlags()) return;
        for (Flag flag : state.getFlags()) reverseEpisodes(flag);
        host.renderReverseEpisodes(state.getFlag().getEpisodes(), scroll);
        if (state.getPlayingRequest() != null) preloader.update(state.getQuality());
    }

    private void reverseEpisodes(Flag flag) {
        List<Episode> episodes = flag.getEpisodes();
        int position = flag.getPosition();
        Collections.reverse(episodes);
        if (position >= 0 && position < episodes.size()) flag.setPosition(episodes.size() - position - 1);
    }

    private void saveCurrentHistory() {
        if (state.getPlayingRequest() == null || !host.canTrackPlaybackProgress()) historyPolicy.save(currentHistory());
        else saveHistory(false, System.currentTimeMillis(), host.getPlayerPosition(), host.getPlayerDuration());
    }

    public void saveHistory(boolean exit, long time, long position, long duration) {
        History history = exit ? historyForExit() : currentHistory();
        if (host.isLivePlayback()) historyPolicy.saveVisit(history, exit, time);
        else if (host.isIsoNavigationPlayback()) historyPolicy.saveDiscVisit(history, exit, time);
        else historyPolicy.saveProgress(history, exit, time, position, duration);
    }

    public void onPlayingChanged(boolean playing) {
        preloader.onPlayingChanged(playing);
    }

    public void onPlaybackSeek() {
        lastSeekMs = SystemClock.elapsedRealtime();
        // 快进/快退后按 3 秒阈值重新计时
        if (bufferingSince >= 0) scheduleBufferingWatchdog();
        preloader.onPlayingChanged(host.isPlayerPlaying());
    }

    public void onTimeChanged(long time, long position, long duration) {
        VodPlayRequest request = state.getPlayingRequest();
        if (request == null) return;
        monitorProgress(position, duration);
        preloader.onTimeChanged();
        History history = currentHistory();
        host.setPlaybackEnding(history == null ? 0 : history.getEnding());
        historyPolicy.updateProgress(history, time, position, duration);
        if (history != null && duration > 0 && history.getEnding() > 0 && history.getEnding() + position >= duration) {
            skipEnding(history, duration, request);
            return;
        }
        manualEndingTriggered = false;
        skipSegment(history, position, duration, request);
    }

    private void skipEnding(History history, long duration, VodPlayRequest request) {
        if (!host.isPlaybackEndingManaged() && !manualEndingTriggered) {
            boolean triggered = skipToEnd(history, duration);
            if (state.getPlayingRequest() == request) manualEndingTriggered = triggered;
        }
    }

    private void skipSegment(History history, long position, long duration, VodPlayRequest request) {
        SkipSegment segment = VodSkipPolicy.activeSegment(history, state.getQuality(), position);
        if (segment == null) {
            activeSkip = null;
            return;
        }
        if (segment == activeSkip) return;
        if (!segment.isToEnd()) {
            activeSkip = segment;
            host.seekPlayback(segment.getEnd());
            return;
        }
        if (skipToEnd(history, duration) && state.getPlayingRequest() == request) activeSkip = segment;
    }

    private boolean skipToEnd(History history, long duration) {
        if (!state.hasEpisode()) return false;
        boolean reversed = history != null && history.isRevPlay();
        if (!state.getRelativeEpisode(reversed ? -1 : 1).isSelected()) {
            nextEpisode(false);
            return true;
        }
        if (duration <= 0) return false;
        host.seekPlayback(duration);
        return true;
    }

    public long startPositionMs() {
        History history = state.getHistory();
        return VodSkipPolicy.startPositionMs(history, state.getQuality(), history == null ? C.TIME_UNSET : history.getPosition());
    }

    public long openingPositionMs() {
        return Math.max(0, VodSkipPolicy.startPositionMs(state.getHistory(), state.getQuality(), C.TIME_UNSET));
    }

    private History currentHistory() {
        History history = state.getHistory();
        if (history != null) lastHistory = history;
        return history;
    }

    private History historyForExit() {
        History history = currentHistory();
        return history == null ? lastHistory : history;
    }

    public void onPreloadResult(PlaybackResult<VodPlayRequest> preload) {
        preloader.onResult(preload);
    }

    public void setOpening(long opening) {
        if (state.getHistory() != null) state.getHistory().setOpening(opening);
        activeSkip = null;
        if (state.getPlayingRequest() != null) preloader.update(state.getQuality());
    }

    public void setEnding(long ending) {
        if (state.getHistory() != null) state.getHistory().setEnding(ending);
        clearSkipState();
        host.setPlaybackEnding(ending);
    }

    public void setScale(int scale) {
        if (state.getHistory() != null) state.getHistory().setScale(scale);
    }

    public void setRevSort(boolean revSort) {
        if (state.getHistory() != null) state.getHistory().setRevSort(revSort);
    }

    public void setRevPlay(boolean revPlay) {
        if (state.getHistory() != null) state.getHistory().setRevPlay(revPlay);
        if (state.getPlayingRequest() != null) preloader.update(state.getQuality());
    }

    private void detailEmpty(boolean shouldFinish) {
        if (state.isAggregate()) {
            // 换源失败：丢弃旧源的集号与待选线路，等下一个源的详情按记录里的集名恢复
            pendingEpisodePosition = -1;
            state.setPendingFlag(null);
            fallbackPolicy.emptyDetail();
            return;
        }
        if (shouldFinish || host.isFromCollect()) {
            host.finishVod();
            return;
        }
        String name = host.getVodName();
        if (name.isEmpty()) {
            host.renderEmptyDetail();
        } else {
            host.renderFallbackName(name);
            host.onDetailFallbackScheduled();
            fallbackPolicy.emptyDetail();
        }
    }

    private void detailLoaded(Vod item) {
        if (state.isAggregate()) {
            aggregateDetailLoaded(item);
            return;
        }
        VodPlayRequest activeRequest = state.getActiveRequest();
        History history = applyDetail(item);
        if (state.hasFlags()) restoreDetail(activeRequest, history);
        else fallbackPolicy.emptyFlag();
        ensurePlaybackStarted();
    }

    /**
     * 聚合模式详情加载：把当前源的线路并入全源线路池，并继续播放待切换线路。
     */
    private void aggregateDetailLoaded(Vod item) {
        item.checkPic(host.getVodPic());
        item.checkName(host.getVodName());
        for (Flag flag : item.getFlags()) restoreExpandedEpisodes(flag);
        aggregateLines.addPrimary(host.getVodKey(), host.getVodId(), sourceName(), item.getFlags());
        state.setFlags(aggregateLines.getLines());
        History history = findHistory(item);
        state.setHistory(history);
        lastHistory = history;
        host.renderDetail(item, history);
        host.renderHistory(history);
        host.renderFlags(state.getFlags());
        host.onDetailFallbackCancelled();
        Flag target = resolveAggregateTarget(history);
        state.setPendingFlag(null);
        if (target == null || target.getEpisodes().isEmpty()) {
            fallbackPolicy.emptyFlag();
            return;
        }
        int targetEpisode = pendingEpisodePosition;
        String targetEpisodeName = pendingEpisodeName;
        boolean resume = pendingSourceSwitch;
        pendingEpisodePosition = -1;
        pendingEpisodeName = "";
        pendingSourceSwitch = false;
        preloader.clear();
        if (targetEpisode >= 0) {
            // 优先按集号找回同一集：不同源的集数顺序/预告片数量常有差异，直接按索引会错位
            int index = VodAggregator.matchEpisode(target.getEpisodes(), targetEpisodeName);
            if (index < 0) index = Math.clamp(targetEpisode, 0, target.getEpisodes().size() - 1);
            Episode episode = target.getEpisodes().get(index);
            bindFlag(target);
            for (Flag flag : state.getFlags()) flag.toggle(flag == target, episode);
            historyPolicy.updateEpisode(history, target, episode);
            applyPendingProgress(history);
            host.renderEpisodeSelection(episode);
            playEpisode(episode);
            publishPlaybackMetadata(episode);
        } else if (resume || !target.isSelected()) {
            bindFlag(target);
            seamless(target);
        }
        publishPlaybackMetadata(state.getEpisode());
        if (history.isRevSort()) reverseEpisode(true);
        if (state.getPlayingRequest() != null && !host.hasPlaybackSession()) requestSelectedEpisode();
        ensurePlaybackStarted();
    }

    /**
     * 详情已就绪，但既没有在途播放请求、也没有播放会话时，直接选当前集起播。
     * 云端同步记录没有 episodeUrl/vodRemarks，按记录匹配不到集，
     * 会导致首次打开一直转圈不播放。
     */
    private void ensurePlaybackStarted() {
        if (host.isHostFinishing() || host.hasPlaybackSession()) return;
        if (state.getActiveRequest() != null || !state.hasEpisode()) return;
        selectEpisode(state.getEpisode());
    }

    private Flag resolveAggregateTarget(History history) {
        Flag pending = state.getPendingFlag();
        if (pending != null) {
            Flag found = aggregateLines.find(pending.getSourceKey(), pending.getSourceId(), pending.getFlag());
            if (found != null) return found;
        }
        String key = host.getVodKey();
        String id = host.getVodId();
        if (history != null && !history.getVodFlag().isEmpty()) {
            Flag line = aggregateLines.find(key, id, history.getVodFlag());
            if (line != null) return line;
        }
        Flag first = aggregateLines.findFirst(key, id);
        if (first != null) return first;
        return state.hasFlags() ? state.getFlags().get(0) : null;
    }

    private History applyDetail(Vod item) {
        item.checkPic(host.getVodPic());
        item.checkName(host.getVodName());
        List<Flag> flags = item.getFlags();
        for (Flag flag : flags) restoreExpandedEpisodes(flag);
        state.setFlags(flags);
        History history = findHistory(item);
        state.setHistory(history);
        restoreSavedEpisode(history);
        lastHistory = history;
        host.renderDetail(item, history);
        host.renderFlags(flags);
        host.renderHistory(history);
        host.onDetailFallbackCancelled();
        return history;
    }

    private History findHistory(Vod item) {
        String key = host.getHistoryKey();
        History history = host.takeCastHistory();
        History current = state.getHistory();
        if (history == null && current != null && key.equals(current.getKey())) history = current;
        return historyPolicy.findOrCreate(key, host.getVodMark(), item, history);
    }

    private void restoreExpandedEpisodes(Flag flag) {
        Flag previous = findFlag(flag);
        if (previous == null || previous == flag) return;
        for (int i = flag.getEpisodes().size() - 1; i >= 0; i--) restoreExpandedEpisode(flag, previous, i);
    }

    private void restoreExpandedEpisode(Flag flag, Flag previous, int position) {
        String id = flag.getEpisodes().get(position).getUrl();
        if (SourceUrl.isResolved(id)) return;
        List<Episode> episodes = previous.getEpisodes().stream().filter(episode -> SourceUrl.isResolved(episode.getUrl()) && SourceUrl.original(episode.getUrl()).equals(id)).collect(Collectors.toCollection(ArrayList::new));
        if (episodes.isEmpty()) return;
        if (state.getHistory() != null && state.getHistory().isRevSort()) Collections.reverse(episodes);
        flag.getEpisodes().remove(position);
        flag.getEpisodes().addAll(position, episodes);
    }

    private void restoreSavedEpisode(History history) {
        if (!host.getVodMark().isEmpty()) return;
        String saved = history.getEpisodeUrl();
        Flag flag = state.getFlags().stream().filter(item -> item.getFlag().equals(history.getVodFlag())).findFirst().orElse(null);
        if (flag == null) return;
        for (int i = 0; i < flag.getEpisodes().size(); i++) if (restoreResolvedSelection(flag, history, saved, i)) return;
    }

    private boolean restoreResolvedSelection(Flag flag, History history, String saved, int position) {
        Episode episode = flag.getEpisodes().get(position);
        String selected = SourceUrl.restore(saved, episode.getUrl());
        if (selected == null) return false;
        history.setEpisodeUrl(selected);
        flag.getEpisodes().set(position, Episode.create(history.getVodRemarks(), episode.getDesc(), selected));
        return true;
    }

    private void restoreDetail(VodPlayRequest activeRequest, History history) {
        if (restorePlaybackSelection(activeRequest)) publishPlaybackMetadata(state.getEpisode());
        else if (host.getVodMark().isEmpty() && SourceUrl.isResolved(history.getEpisodeUrl())) requestSavedEpisode(history);
        else selectFlag(history.getFlag(), true);
        if (history.isRevSort()) reverseEpisode(true);
        if (state.getPlayingRequest() != null && !host.hasPlaybackSession()) requestSelectedEpisode();
    }

    private void requestSavedEpisode(History history) {
        VodPlayRequest request = VodPlayRequest.create(host.getVodKey(), history.getFlag(), history.getEpisode());
        if (restorePlaybackSelection(request)) requestPlayer(state.getFlag(), state.getEpisode(), C.TIME_UNSET);
        else showMissingEpisode(history);
    }

    private void showMissingEpisode(History history) {
        bindFlag(resolveFlag(history.getFlag()));
        preloader.clear();
        cancelResolvedPlayback();
        host.resetPlaybackForError(ResUtil.getString(R.string.error_episode_missing));
    }

    private boolean restorePlaybackSelection(VodPlayRequest request) {
        Flag flag = state.findFlag(host.getVodKey(), request);
        Episode episode = state.findEpisode(host.getVodKey(), flag, request);
        if (flag == null || episode == null) return false;
        for (Flag item : state.getFlags()) item.setSelected(flag);
        for (Flag item : state.getFlags()) item.toggle(item == flag, episode);
        historyPolicy.updateEpisode(state.getHistory(), flag, episode);
        host.renderFlagSelection(flag);
        host.renderEpisodes(flag.getEpisodes());
        host.renderEpisodeSelection(episode);
        host.renderQualityVisible(state.getQuality().getUrl().isMulti());
        return true;
    }

    private void requestPlayer(Flag flag, Episode episode, long startPositionMs) {
        if (!ensureSource(flag)) return;
        clearSkipState();
        historyPolicy.updateEpisode(state.getHistory(), flag, episode);
        VodPlayRequest request = VodPlayRequest.create(host.getVodKey(), flag, episode, state.isBuiltin(), state.getQualityPosition(), startPositionMs);
        state.setPendingRequest(request);
        publishPlaybackMetadata(episode);
        dataSource.playerContent(request);
        scheduleRequestWatchdog(request);
        startStallTicker();
        host.onPlaybackRequested();
    }

    private Episode findEpisode(VodPlayRequest request) {
        return state.findEpisode(host.getVodKey(), request);
    }

    private MediaMetadata publishPlaybackMetadata(Episode episode) {
        VodPlaybackInfo.update(state.getHistory(), state.getFlag(), episode);
        MediaMetadata metadata = VodPlaybackMedia.metadata(state.getHistory(), episode);
        state.setPlaybackMetadata(metadata);
        host.renderPlaybackMetadata(metadata);
        return metadata;
    }

    private void seamless(Flag flag) {
        seamless(flag, null, -1);
    }

    private void seamless(Flag flag, Episode previous, int previousIndex) {
        History history = state.getHistory();
        Episode episode = findHistoryEpisode(flag, history);
        // 换线后记录里的集名可能对不上新源，退化为按集名/集号匹配同一集，避免换线后不播放
        if (episode == null) episode = matchEpisode(flag, previous, previousIndex);
        host.renderQualityVisible(episode != null && episode.isSelected() && state.getQuality().getUrl().isMulti());
        if (episode == null || episode.isSelected()) return;
        if (history != null) history.setVodRemarks(episode.getName());
        selectEpisode(episode);
    }

    private Episode matchEpisode(Flag flag, Episode previous, int previousIndex) {
        List<Episode> episodes = flag.getEpisodes();
        if (episodes.isEmpty()) return null;
        if (previous != null && !previous.getName().isEmpty()) {
            Episode matched = flag.find(previous.getName(), true);
            if (matched != null) return matched;
        }
        if (previousIndex < 0) return null;
        return episodes.get(Math.clamp(previousIndex, 0, episodes.size() - 1));
    }

    private Episode findHistoryEpisode(Flag flag, History history) {
        if (history == null) return null;
        boolean strict = host.getVodMark().isEmpty();
        if (strict && flag.getFlag().equals(history.getVodFlag()) && SourceUrl.isResolved(history.getEpisodeUrl())) return flag.getEpisodes().stream().filter(episode -> episode.getUrl().equals(history.getEpisodeUrl())).findFirst().orElse(null);
        return flag.find(history.getVodRemarks(), strict);
    }

    private void mergeFlag(Flag activated, Flag item) {
        Flag target = findFlag(item);
        if (target == null) {
            state.getFlags().add(item);
        } else {
            restoreExpandedEpisodes(item);
            target.mergeEpisodes(item.getEpisodes(), state.getHistory() != null && state.getHistory().isRevSort());
            if (target.equals(activated)) host.renderEpisodes(target.getEpisodes());
        }
    }

    private Flag resolveFlag(Flag item) {
        Flag flag = findFlag(item);
        return flag == null ? state.getFlags().get(0) : flag;
    }

    private Flag findFlag(Flag item) {
        if (item != null) for (Flag flag : state.getFlags()) if (flag.equals(item)) return flag;
        return null;
    }

    private boolean cannotApply(PlaybackResult<VodPlayRequest> playback) {
        VodPlayRequest pending = state.getPendingRequest();
        VodPlayRequest request = playback.request();
        if (host.isHostFinishing() || pending == null || request == null) return true;
        return pending != request || findEpisode(request) == null || !request.accepts(playback.result());
    }
}
