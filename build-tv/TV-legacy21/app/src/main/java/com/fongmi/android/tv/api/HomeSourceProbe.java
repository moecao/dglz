package com.fongmi.android.tv.api;

import android.text.TextUtils;

import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Class;
import com.fongmi.android.tv.bean.Filter;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Vod;
import com.github.catvod.net.OkHttp;
import com.github.catvod.utils.Prefers;
import com.github.catvod.utils.Task;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicInteger;

import okhttp3.Request;
import okhttp3.Response;

/**
 * 启动后自动探测首页源：推荐封面可加载，且电影/电视剧/综艺/动漫等各版块都有内容才切换。
 * 不固定某个源，每次配置加载都会重新校验。
 */
public class HomeSourceProbe {

    private static final AtomicInteger TOKEN = new AtomicInteger();
    private static final String PREF_MANUAL_KEY = "home_manual_key";
    private static final String[] PREFERRED_NAMES = {"非凡", "量子", "豆瓣", "多多", "暴风", "天空", "百度"};
    private static final String[] MAIN_SECTIONS = {"电影", "连续剧", "电视剧", "剧集", "综艺", "动漫", "动画"};
    private static final int MAX_CANDIDATES = 8;
    private static final int MAX_SECTIONS = 6;
    // 主版块内容必须充足，其余版块也不能太少；总分和主版块数量都要达标
    private static final int MIN_MAIN_ITEMS = 24;
    private static final int MIN_OTHER_ITEMS = 12;
    private static final int MIN_SECTION_TOTAL = 200;
    private static final int MIN_MAIN_SECTIONS = 3;
    private static final int EXCELLENT_SCORE = 400;

    public static void schedule() {
        final int token = TOKEN.incrementAndGet();
        Task.submit(() -> {
            try {
                // 先让首页把当前源渲染出来，避免探测请求与首屏请求互相抢占
                Thread.sleep(1200);
            } catch (InterruptedException e) {
                return;
            }
            if (TOKEN.get() != token) return;
            probe(token);
        });
    }

    /**
     * 记录用户手动选择的首页源，之后自动探测不再覆盖它。
     */
    public static void markManual(Site site) {
        if (site != null && !TextUtils.isEmpty(site.getKey())) Prefers.put(PREF_MANUAL_KEY, site.getKey());
    }

    private static boolean isManual(Site current) {
        if (current == null || TextUtils.isEmpty(current.getKey())) return false;
        return current.getKey().equals(Prefers.getString(PREF_MANUAL_KEY));
    }

    private static void probe(int token) {
        // 聚合首页由多个源合并展示，不再自动挑一条线路，避免看起来像只选了单个源
        if (com.fongmi.android.tv.setting.Setting.isAggregateHome()) return;
        VodConfig config = VodConfig.get();
        Site current = config.getHome();
        // 用户手动选过的首页源不再自动覆盖
        if (isManual(current)) return;
        // 首页源已配置且基本可用时不再遍历其它源。
        // 之前每次启动都要对 8 个源 × 6 个版块发几十个请求，弱机上会把首页和选源弹窗拖到卡死。
        if (current != null && !TextUtils.isEmpty(current.getKey()) && score(current, 3, 0) > 0) return;
        Site best = null;
        int bestScore = -1;
        // 逐个探测并打分，选内容最多的源，而不是遇到第一个及格的就切换
        for (Site site : candidates(config, current)) {
            if (TOKEN.get() != token) return;
            int score = score(site);
            if (score > bestScore) {
                bestScore = score;
                best = site;
            }
            if (bestScore >= EXCELLENT_SCORE) break;
        }
        if (best != null && bestScore >= MIN_SECTION_TOTAL && !best.getKey().equals(current.getKey())) config.setHome(best);
    }

    private static List<Site> candidates(VodConfig config, Site current) {
        List<Site> result = new ArrayList<>();
        Set<String> keys = new HashSet<>();
        // 当前首页源始终优先校验（包括用户手动指定的 index 源）
        if (current != null && !TextUtils.isEmpty(current.getKey())) {
            result.add(current);
            keys.add(current.getKey());
        }
        for (String name : PREFERRED_NAMES) {
            for (Site site : config.getSites()) if (site.getName().contains(name)) add(result, keys, site);
        }
        for (Site site : config.getSites()) add(result, keys, site);
        return result.size() > MAX_CANDIDATES ? result.subList(0, MAX_CANDIDATES) : result;
    }

    private static void add(List<Site> result, Set<String> keys, Site site) {
        if (usable(site) && keys.add(site.getKey())) result.add(site);
    }

    private static boolean usable(Site site) {
        return site != null && !TextUtils.isEmpty(site.getApi()) && !site.isIndex();
    }

    /** 返回该首页源的总内容量评分，不合格返回 -1。 */
    private static int score(Site site) {
        return score(site, MAX_SECTIONS, MIN_SECTION_TOTAL);
    }

    /** maxSections / minTotal 可调：启动时快速校验当前首页源，只查几个版块 */
    private static int score(Site site, int maxSections, int minTotal) {
        try {
            Result home = SiteApi.homeContent(site);
            List<Vod> list = home.getList();
            if (list.size() < 4) return -1;
            int withPic = 0;
            for (Vod vod : list) if (!TextUtils.isEmpty(vod.getPic())) withPic++;
            // 至少 4 张封面，且 80% 以上条目带封面，避免出现空封面墙
            if (withPic < 4 || withPic * 10 < list.size() * 8) return -1;
            // 封面必须真的能加载：抽前 3 张验证，一张都下不动说明图床/线路不通，不能作为首页预设源
            if (!coverLoadable(list)) return -1;
            List<Class> sections = sections(home.getTypes(), maxSections);
            if (sections.isEmpty()) return -1;
            int total = list.size();
            int mainSections = 0;
            for (Class section : sections) {
                boolean main = matches(section.getTypeName());
                // 与真实点播页一致：filter=true，并带上筛选初始值，否则部分源会返回空列表
                Result result = SiteApi.categoryContent(site.getKey(), section.getTypeId(), "1", true, extendOf(section));
                int count = result.getList().size();
                if (main) {
                    if (count < MIN_MAIN_ITEMS) return -1;
                    mainSections++;
                } else if (count < MIN_OTHER_ITEMS) {
                    return -1;
                }
                total += count;
            }
            // 电影/连续剧/综艺等主版块必须同时有充足内容
            if (mainSections < MIN_MAIN_SECTIONS) return -1;
            return total >= minTotal ? total : -1;
        } catch (Throwable e) {
            return -1;
        }
    }

    /** 沿用点播页的默认筛选条件（每个筛选项的 init 值）。 */
    private static HashMap<String, String> extendOf(Class type) {
        HashMap<String, String> extend = new HashMap<>();
        for (Filter filter : type.getFilters()) if (filter.getInit() != null) extend.put(filter.getKey(), filter.getInit());
        return extend;
    }

    /** 推荐列表里至少有一张封面能真正下载下来（部分源返回的封面是死链） */
    private static boolean coverLoadable(List<Vod> list) {
        int checked = 0;
        for (Vod vod : list) {
            String pic = vod.getPic();
            if (TextUtils.isEmpty(pic)) continue;
            if (coverOk(pic)) return true;
            if (++checked >= 3) break;
        }
        return false;
    }

    /** 先 HEAD，图床不支持 HEAD 时改成只取前 1KB 的 Range 请求 */
    private static boolean coverOk(String url) {
        try {
            Request head = new Request.Builder().url(url).head().build();
            try (Response res = OkHttp.client().newCall(head).execute()) {
                if (res.isSuccessful()) return true;
            }
            Request range = new Request.Builder().url(url).header("Range", "bytes=0-1023").build();
            try (Response res = OkHttp.client().newCall(range).execute()) {
                return res.isSuccessful() && res.body() != null && res.body().contentLength() != 0;
            }
        } catch (Throwable e) {
            return false;
        }
    }

    private static List<Class> sections(List<Class> types, int maxSections) {
        List<Class> main = new ArrayList<>();
        List<Class> others = new ArrayList<>();
        for (Class type : types) {
            if (type.isHome() || type.isFolder()) continue;
            if (matches(type.getTypeName())) main.add(type);
            else others.add(type);
        }
        List<Class> result = new ArrayList<>(main);
        for (Class type : others) {
            if (result.size() >= maxSections) break;
            result.add(type);
        }
        return result.size() > maxSections ? result.subList(0, maxSections) : result;
    }

    private static boolean matches(String name) {
        if (TextUtils.isEmpty(name)) return false;
        for (String keyword : MAIN_SECTIONS) if (name.contains(keyword)) return true;
        return false;
    }
}
