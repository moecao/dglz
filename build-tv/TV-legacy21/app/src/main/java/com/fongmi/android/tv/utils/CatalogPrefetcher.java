package com.fongmi.android.tv.utils;

import com.fongmi.android.tv.api.SiteApi;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.setting.Setting;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

/**
 * 豆瓣目录预搜索：分类列表一显示，就在后台把其中所有影片并行预搜索一遍，
 * 点击时直接用已缓存源起播，不必再等全站搜索。
 *
 * 速度策略：
 * 1. 同一部影片的所有可搜索站点同时请求，任意一个站点命中立刻返回；
 * 2. 站点搜索共享一个大的线程池，不再为每部影片新建线程池（避免大量线程创建/销毁）；
 * 3. 按历史命中率给站点排序，容易命中的站点先搜，缩短首个命中的等待；
 * 4. 严格匹配没命中才跑第二轮兜底匹配；两轮都没命中不缓存，下次可重试。
 */
public class CatalogPrefetcher {

    // 同时预搜索的影片数
    private static final int ITEM_PARALLEL = 12;
    // 站点搜索并发（所有影片共享同一个池）
    private static final int SITE_PARALLEL = 48;
    private static final ExecutorService ITEM_POOL = Executors.newFixedThreadPool(ITEM_PARALLEL);
    private static final ExecutorService SITE_POOL = Executors.newFixedThreadPool(SITE_PARALLEL);
    private static final Set<String> PREFETCHED = ConcurrentHashMap.newKeySet();
    /** 站点命中评分：命中一次 +1，用于把容易命中的站点排到前面 */
    private static final Map<String, AtomicInteger> SITE_SCORE = new ConcurrentHashMap<>();
    // 单页最多预搜索的影片数
    private static final int MAX_PER_PAGE = 60;
    // 单轮搜索（严格/兜底）最长等待时间
    private static final int ROUND_TIMEOUT_MS = 2000;

    public static void prefetch(List<Vod> items) {
        if (items == null || items.isEmpty() || !Setting.isDoubanHome()) return;
        int count = 0;
        for (Vod item : items) {
            if (count >= MAX_PER_PAGE) break;
            if (item.getId().isEmpty()) continue;
            if (VodAggregator.recallCatalogSource(item.getId()) != null) continue;
            if (!PREFETCHED.add(item.getId())) continue;
            count++;
            final Vod reference = item;
            ITEM_POOL.execute(() -> resolve(reference));
        }
    }

    private static void resolve(Vod reference) {
        try {
            Vod found = searchConcurrent(reference, true);
            if (found == null) found = searchConcurrent(reference, false);
            if (found != null) {
                VodAggregator.rememberCatalogSource(reference.getId(), found);
                return;
            }
            // 这一轮没找到（例如配置还没加载完），允许下次重新预搜
            PREFETCHED.remove(reference.getId());
        } catch (Throwable ignored) {
            PREFETCHED.remove(reference.getId());
        }
    }

    /** 可搜索站点：按历史命中率从高到低排，命中率相同的保持配置顺序 */
    private static List<Site> sites() {
        List<Site> list = new ArrayList<>();
        for (Site site : VodConfig.get().getSites()) {
            if (site.isSearchable()) list.add(site);
        }
        list.sort((a, b) -> Integer.compare(score(b), score(a)));
        return list;
    }

    private static int score(Site site) {
        AtomicInteger value = SITE_SCORE.get(site.getKey());
        return value == null ? 0 : value.get();
    }

    private static void scoreUp(Site site) {
        SITE_SCORE.computeIfAbsent(site.getKey(), key -> new AtomicInteger()).incrementAndGet();
    }

    /**
     * 所有站点并发搜索，任一站点命中立刻返回，不再按提交顺序等待慢站点。
     */
    private static Vod searchConcurrent(Vod reference, boolean strict) {
        List<Site> siteList = sites();
        if (siteList.isEmpty()) return null;

        CountDownLatch hitLatch = new CountDownLatch(1);
        AtomicReference<Vod> hitRef = new AtomicReference<>(null);
        List<Future<?>> futures = new ArrayList<>(siteList.size());

        for (Site site : siteList) {
            futures.add(SITE_POOL.submit(() -> {
                if (hitRef.get() != null) return;
                Result result;
                try {
                    result = SiteApi.searchContent(site, reference.getName(), true, "1");
                } catch (Throwable e) {
                    return;
                }
                if (result == null) return;
                for (Vod candidate : result.getList()) {
                    if (hitRef.get() != null) return;
                    if (candidate == null || candidate.getId().isEmpty()) continue;
                    if (VodAggregator.isCommentary(candidate.getName())) continue;
                    if (!matches(reference, candidate, strict)) continue;
                    candidate.setSite(site);
                    if (hitRef.compareAndSet(null, candidate)) {
                        scoreUp(site);
                        hitLatch.countDown();
                    }
                    return;
                }
            }));
        }

        try {
            hitLatch.await(ROUND_TIMEOUT_MS, TimeUnit.MILLISECONDS);
        } catch (InterruptedException ignored) {
        } finally {
            // 还没开始的排队任务直接取消，把线程让给其它影片
            for (Future<?> future : futures) future.cancel(false);
        }
        return hitRef.get();
    }

    private static boolean matches(Vod reference, Vod candidate, boolean strict) {
        if (!strict) return VodAggregator.nameMatches(candidate.getName(), reference.getName());
        if (!VodAggregator.sameTitle(candidate.getName(), reference.getName())) return false;
        // 同名但电影/剧集形态不一致，不是同一部作品
        int refKind = VodAggregator.mediaKind(reference.getTypeName(), reference.getRemarks());
        int itemKind = VodAggregator.mediaKind(candidate.getTypeName(), candidate.getRemarks());
        if (refKind != VodAggregator.KIND_UNKNOWN && itemKind != VodAggregator.KIND_UNKNOWN && refKind != itemKind) return false;
        // 双方都有年份才校验
        if (!reference.getYear().isEmpty() && !candidate.getYear().isEmpty()) {
            return VodAggregator.yearCompatible(reference.getYear(), candidate.getYear());
        }
        return true;
    }
}
