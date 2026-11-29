package com.fongmi.android.tv.api;

import android.net.Uri;
import android.text.TextUtils;

import androidx.collection.ArrayMap;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.R;
import com.fongmi.android.tv.bean.Danmaku;
import com.fongmi.android.tv.impl.ApiCallback;
import com.fongmi.android.tv.setting.DanmakuSetting;
import com.fongmi.android.tv.utils.ResUtil;
import com.fongmi.android.tv.utils.VodAggregator;
import com.github.catvod.crawler.SpiderDebug;
import com.github.catvod.net.OkHttp;
import com.github.catvod.utils.Json;
import com.github.catvod.utils.Task;
import com.github.catvod.utils.Trans;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.Consumer;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import okhttp3.Call;
import okhttp3.Headers;
import okhttp3.Request;
import okhttp3.Response;

public class DanmakuApi {

    private static final String TAG = DanmakuApi.class.getSimpleName();
    private static final AtomicInteger REQUEST_ID = new AtomicInteger();
    private static final String BILI_SEARCH_URL = "https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword=";
    private static final String BILI_BANGUMI_URL = "https://api.bilibili.com/x/web-interface/search/type?search_type=media_bangumi&keyword=";
    private static final String BILI_PAGELIST_URL = "https://api.bilibili.com/x/player/pagelist?bvid=";
    private static final String BILI_SEASON_URL = "https://api.bilibili.com/pgc/view/web/season?season_id=";
    private static final String BILI_DM_URL = "https://comment.bilibili.com/";
    private static final String BILI_HTML_URL = "https://search.bilibili.com/all?keyword=";
    private static final String BILI_UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
    private static final Pattern BILI_BV_PATTERN = Pattern.compile("(?:https?:)?//www\\.bilibili\\.com/video/(BV[0-9A-Za-z]{10})");
    // B 站搜索接口需要基础 cookie 才能通过风控，缺少 cookie 会返回 HTML 验证页
    private static final String BILI_COOKIE = "buvid3=" + java.util.UUID.randomUUID().toString().toUpperCase() + "infoc; b_nut=" + (System.currentTimeMillis() / 1000);

    public static boolean canSearch() {
        return DanmakuSetting.isLoad() && DanmakuSetting.isAuto();
    }

    public static void cancel() {
        REQUEST_ID.incrementAndGet();
        OkHttp.cancel(TAG);
    }

    public static void search(String name, String episode, Consumer<Danmaku> found) {
        search(name, episode, items -> items.stream().findFirst().ifPresent(found), error -> {});
    }

    public static void search(String name, String episode, Consumer<List<Danmaku>> success, Consumer<Exception> error) {
        int requestId = begin();
        String url = DanmakuSetting.getEffectiveApiUrl();
        if (TextUtils.isEmpty(url)) {
            biliSearch(requestId, name, episode, success, error);
        } else {
            newCall(name, episode).enqueue(new ApiCallback<>(requestId, REQUEST_ID, response -> Danmaku.arrayFrom(read(response)), items -> {
                List<Danmaku> ranked = rank(items, name, episode);
                if (ranked.isEmpty()) biliSearch(requestId, name, episode, success, error);
                else success.accept(ranked);
            }, e -> biliSearch(requestId, name, episode, success, error)));
        }
    }

    private static void biliSearch(int requestId, String name, String episode, Consumer<List<Danmaku>> success, Consumer<Exception> error) {
        biliSearchCall(name, episode).enqueue(new ApiCallback<>(requestId, REQUEST_ID, response -> parseBili(read(response), name, episode), items -> {
            if (items.isEmpty()) {
                SpiderDebug.log("danmaku", "bili video api empty, try bangumi");
                biliBangumiSearch(requestId, name, episode, success, error);
            } else {
                success.accept(items);
            }
        }, e -> {
            SpiderDebug.log("danmaku", "bili api error: %s", e.getMessage());
            biliBangumiSearch(requestId, name, episode, success, error);
        }));
    }

    /**
     * 番剧/影视正片搜索：B 站 UGC 视频搜索命中率低，番剧库能直接拿到每一集的 cid。
     */
    private static void biliBangumiSearch(int requestId, String name, String episode, Consumer<List<Danmaku>> success, Consumer<Exception> error) {
        Task.submit(() -> {
            List<Danmaku> found = new ArrayList<>();
            try {
                String json = OkHttp.string(BILI_BANGUMI_URL + Uri.encode(Trans.t2s(name)), biliHeaders());
                JsonObject data = Json.parse(json).getAsJsonObject().getAsJsonObject("data");
                JsonArray result = data == null ? null : data.getAsJsonArray("result");
                String seasonId = pickSeason(result, name);
                if (!TextUtils.isEmpty(seasonId)) {
                    String cid = seasonEpisodeCid(seasonId, parseEpisode(episode));
                    if (!TextUtils.isEmpty(cid)) {
                        found.add(Danmaku.from(name, BILI_DM_URL + cid + ".xml"));
                        SpiderDebug.log("danmaku", "bangumi hit season=%s cid=%s", seasonId, cid);
                    }
                }
            } catch (Exception e) {
                SpiderDebug.log("danmaku", "bangumi error: %s", e.getMessage());
            }
            App.post(() -> {
                if (REQUEST_ID.get() != requestId) return;
                if (found.isEmpty()) biliHtmlSearch(requestId, name, episode, success, error);
                else success.accept(found);
            });
        });
    }

    /** 从番剧搜索结果里挑片名最接近的一部，返回 season_id。 */
    private static String pickSeason(JsonArray result, String name) {
        if (result == null) return "";
        String target = VodAggregator.normalize(name);
        String targetCore = coreName(target);
        for (JsonElement el : result) {
            JsonObject obj = el.getAsJsonObject();
            String title = stripHtml(Json.safeString(obj, "title"));
            String seasonId = Json.safeString(obj, "season_id");
            if (TextUtils.isEmpty(title) || TextUtils.isEmpty(seasonId)) continue;
            String norm = VodAggregator.normalize(title);
            String core = coreName(norm);
            if (!targetCore.isEmpty() && core.equals(targetCore)) return seasonId;
        }
        for (JsonElement el : result) {
            JsonObject obj = el.getAsJsonObject();
            String title = stripHtml(Json.safeString(obj, "title"));
            String seasonId = Json.safeString(obj, "season_id");
            if (TextUtils.isEmpty(title) || TextUtils.isEmpty(seasonId)) continue;
            if (VodAggregator.nameMatches(title, name)) return seasonId;
        }
        return "";
    }

    /** 从番剧季度信息里按集号取 cid。 */
    private static String seasonEpisodeCid(String seasonId, int ep) {
        try {
            String json = OkHttp.string(BILI_SEASON_URL + seasonId, biliHeaders());
            JsonObject result = Json.parse(json).getAsJsonObject().getAsJsonObject("result");
            JsonArray episodes = result == null ? null : result.getAsJsonArray("episodes");
            if (episodes == null || episodes.isEmpty()) return "";
            if (ep > 0) {
                for (JsonElement el : episodes) {
                    JsonObject obj = el.getAsJsonObject();
                    String title = Json.safeString(obj, "title") + Json.safeString(obj, "long_title");
                    if (extractEpisode(title) == ep) return Json.safeString(obj, "cid");
                }
                if (ep <= episodes.size()) {
                    String cid = Json.safeString(episodes.get(ep - 1).getAsJsonObject(), "cid");
                    if (!TextUtils.isEmpty(cid)) return cid;
                }
            }
            return Json.safeString(episodes.get(0).getAsJsonObject(), "cid");
        } catch (Exception e) {
            return "";
        }
    }

    /** 搜索接口被风控或返回空时，改用网页搜索结果里的 BV 号作为兜底。 */
    private static void biliHtmlSearch(int requestId, String name, String episode, Consumer<List<Danmaku>> success, Consumer<Exception> error) {
        Task.submit(() -> {
            List<Danmaku> items = new ArrayList<>();
            try {
                String html = OkHttp.string(BILI_HTML_URL + Uri.encode(searchKeyword(name, episode)), biliHeaders());
                Set<String> keys = new HashSet<>();
                Matcher matcher = BILI_BV_PATTERN.matcher(html);
                while (matcher.find() && items.size() < 20) {
                    String bvid = matcher.group(1);
                    if (!keys.add(bvid)) continue;
                    items.add(Danmaku.from(name, "https://www.bilibili.com/video/" + bvid));
                }
                SpiderDebug.log("danmaku", "bili html found %d", items.size());
            } catch (Exception e) {
                SpiderDebug.log("danmaku", "bili html error: %s", e.getMessage());
            }
            // 兜底同样按集数过滤，避免第 2 集又匹配到第 1 集的弹幕
            List<Danmaku> found = resolveBiliCid(rankStrict(items, name, episode), parseEpisode(episode));
            App.post(() -> {
                if (REQUEST_ID.get() != requestId) return;
                if (found.isEmpty()) error.accept(new IOException(ResUtil.getString(R.string.error_empty)));
                else success.accept(found);
            });
        });
    }

    /** 搜索关键词带上集数，否则搜索结果首页几乎总是第 1 集。 */
    private static String searchKeyword(String name, String episode) {
        String keyword = Trans.t2s(name);
        int ep = parseEpisode(episode);
        if (ep > 0) {
            // 各站集名格式五花八门（第01集 / 01 / EP01），统一成 B 站更常见的「第N集」
            keyword = keyword + " 第" + ep + "集";
        } else if (!TextUtils.isEmpty(episode)) {
            keyword = keyword + " " + Trans.t2s(episode);
        }
        return keyword;
    }

    private static int begin() {
        cancel();
        return REQUEST_ID.get();
    }

    private static Call newCall(String name, String episode) {
        name = Trans.t2s(name);
        episode = Trans.t2s(episode);
        String url = DanmakuSetting.getEffectiveApiUrl();
        return url.contains("{name}") || url.contains("{episode}") ? getCall(url, name, episode) : postCall(url, name, episode);
    }

    private static Call getCall(String url, String name, String episode) {
        return OkHttp.newCall(url.replace("{name}", Uri.encode(name)).replace("{episode}", Uri.encode(episode)), TAG);
    }

    private static Call postCall(String url, String name, String episode) {
        ArrayMap<String, String> params = new ArrayMap<>();
        params.put("name", name);
        params.put("episode", episode);
        return OkHttp.newCall(url, OkHttp.toBody(params), TAG);
    }

    private static Call biliSearchCall(String name, String episode) {
        String url = BILI_SEARCH_URL + Uri.encode(searchKeyword(name, episode));
        Request request = new Request.Builder().url(url).headers(Headers.of(biliHeaders())).tag(TAG).build();
        return OkHttp.client(10000).newCall(request);
    }

    private static Map<String, String> biliHeaders() {
        Map<String, String> headers = new HashMap<>();
        headers.put("User-Agent", BILI_UA);
        headers.put("Referer", "https://search.bilibili.com/");
        headers.put("Cookie", BILI_COOKIE);
        return headers;
    }

    private static List<Danmaku> parseBili(String text, String name, String episode) {
        List<Danmaku> items = new ArrayList<>();
        try {
            JsonObject root = Json.parse(text).getAsJsonObject();
            if (root.get("code").getAsInt() != 0) return items;
            JsonObject data = root.getAsJsonObject("data");
            if (data == null || !data.has("result")) return items;
            JsonArray result = data.getAsJsonArray("result");
            for (JsonElement el : result) {
                JsonObject obj = el.getAsJsonObject();
                String bvid = Json.safeString(obj, "bvid");
                String title = stripHtml(Json.safeString(obj, "title"));
                String arcurl = Json.safeString(obj, "arcurl");
                if (TextUtils.isEmpty(bvid) || TextUtils.isEmpty(arcurl)) continue;
                if (!arcurl.startsWith("http")) arcurl = "https:" + arcurl;
                items.add(Danmaku.from(TextUtils.isEmpty(title) ? bvid : title, arcurl));
            }
        } catch (Exception e) {
            e.printStackTrace();
        }
        return resolveBiliCid(rankStrict(items, name, episode), parseEpisode(episode));
    }

    /**
     * 把候选视频解析成「直接指向某一集弹幕 XML」的链接。
     * B 站合集/分P视频如果只取第一个 cid，所有集都会放第 1 集的弹幕；
     * 这里按集号从 pagelist 里挑对应的分P。
     */
    private static List<Danmaku> resolveBiliCid(List<Danmaku> ranked, int ep) {
        if (ranked == null || ranked.isEmpty()) return new ArrayList<>();
        for (int i = 0; i < Math.min(3, ranked.size()); i++) {
            Danmaku item = ranked.get(i);
            Matcher m = Pattern.compile("/video/(BV[0-9A-Za-z]{10})").matcher(item.getUrl());
            if (!m.find()) continue;
            // 标题已经写明这一集：允许单P视频；否则必须从分P里确认
            boolean titleMatch = ep > 0 && extractEpisode(VodAggregator.normalize(item.getName())) == ep;
            String cid = pagelistCid(m.group(1), ep, titleMatch);
            if (TextUtils.isEmpty(cid)) continue;
            List<Danmaku> result = new ArrayList<>();
            result.add(Danmaku.from(item.getName(), BILI_DM_URL + cid + ".xml"));
            return result;
        }
        // 无法确认对应哪一集时宁可不放弹幕，也不要放错集的
        return ep > 1 ? new ArrayList<>() : ranked;
    }

    /** 分P视频按集号取 cid；取不到时退回第一个分P。 */
    private static String pagelistCid(String bvid, int ep, boolean allowSingle) {
        try {
            String json = OkHttp.string(BILI_PAGELIST_URL + bvid, biliHeaders());
            JsonArray pages = Json.parse(json).getAsJsonObject().getAsJsonArray("data");
            if (pages == null || pages.isEmpty()) return "";
            if (pages.size() == 1) {
                // 只有一个分P且标题里没有本集编号：无法确认是目标集
                if (ep > 1 && !allowSingle) return "";
                return Json.safeString(pages.get(0).getAsJsonObject(), "cid");
            }
            if (ep > 0) {
                for (JsonElement el : pages) {
                    JsonObject page = el.getAsJsonObject();
                    String part = Json.safeString(page, "part");
                    if (extractEpisode(part) == ep) return Json.safeString(page, "cid");
                }
                if (ep <= pages.size()) {
                    String cid = Json.safeString(pages.get(ep - 1).getAsJsonObject(), "cid");
                    if (!TextUtils.isEmpty(cid)) return cid;
                }
            }
            return Json.safeString(pages.get(0).getAsJsonObject(), "cid");
        } catch (Exception e) {
            return "";
        }
    }

    /** 明显不是正片的内容（解说/剪辑/预告等），直接排除 */
    private static final java.util.regex.Pattern NOISE_TITLE = java.util.regex.Pattern.compile(
            "预告|pv|p\\.v|花絮|解说|剪辑|混剪|片段|彩蛋|测评|吐槽|reaction|录播|搬运|主题曲|片头|片尾|预告片|抢先看|幕后");

    /**
     * 按片名与集数给搜索结果打分排序，优先选中真正对应本集的视频。
     * 片名核心不匹配或集数冲突的结果会被直接排除，避免加载到毫不相干的弹幕。
     * 自定义弹幕接口已经按集数查询过，标题里没有集数时保留结果（宽松模式）；
     * B 站按标题搜索时必须严格校验集数（严格模式）。
     */
    private static List<Danmaku> rank(List<Danmaku> items, String name, String episode) {
        return rank(items, name, episode, false);
    }

    private static List<Danmaku> rankStrict(List<Danmaku> items, String name, String episode) {
        return rank(items, name, episode, true);
    }

    private static List<Danmaku> rank(List<Danmaku> items, String name, String episode, boolean strictEp) {
        if (items == null || items.isEmpty()) return new ArrayList<>();
        String target = VodAggregator.normalize(name);
        int targetEp = parseEpisode(episode);
        List<Danmaku> matched = new ArrayList<>();
        for (Danmaku item : items) {
            String title = VodAggregator.normalize(item.getName());
            if (TextUtils.isEmpty(title)) continue;
            if (NOISE_TITLE.matcher(title).find()) continue;
            // 片名核心必须能对上，否则视为无关视频
            String core = coreName(title);
            String targetCore = coreName(target);
            boolean nameOk = !targetCore.isEmpty() && (core.equals(targetCore) || core.contains(targetCore)
                    || (targetCore.contains(core) && core.length() >= 2)
                    || VodAggregator.nameMatches(item.getName(), name));
            if (!nameOk) continue;
            // 集数冲突的视频直接排除，避免放错集的弹幕
            int titleEp = extractEpisode(title);
            if (targetEp > 0 && titleEp != targetEp) {
                // 标题写了别的集数：确定不是这一集，直接排除
                if (titleEp > 0) continue;
                // 标题没写集数：可能是合集/分P，交给 pagelist 进一步校验
            }
            matched.add(item);
        }
        // 没有任何可靠匹配时宁可不显示弹幕，也不播放错误内容
        if (matched.isEmpty()) return new ArrayList<>();
        matched.sort((a, b) -> Integer.compare(score(b, target, targetEp), score(a, target, targetEp)));
        return matched;
    }

    private static int score(Danmaku item, String target, int targetEp) {
        String title = VodAggregator.normalize(item.getName());
        if (title.isEmpty() || target.isEmpty()) return 0;
        String core = coreName(title);
        String targetCore = coreName(target);
        int score = 0;
        // 片名核心匹配：完全相等 > 包含 > 被包含 > 模糊匹配
        if (core.equals(targetCore)) score += 120;
        else if (core.contains(targetCore) && targetCore.length() >= 2) score += 90;
        else if (targetCore.contains(core) && core.length() >= 2) score += 55;
        else if (VodAggregator.nameMatches(item.getName(), target)) score += 30;
        // 集数匹配：集数一致优先
        if (targetEp > 0 && extractEpisode(title) == targetEp) score += 50;
        return score;
    }

    /**
     * 去掉片名末尾的季/部/篇标记，得到用于跨源比较的核心片名（如“庆余年第二季”→“庆余年”）。
     */
    private static String coreName(String normalized) {
        if (TextUtils.isEmpty(normalized)) return "";
        String core = normalized.replaceAll("(第?[0-9一二三四五六七八九十百千]+[季部篇])+$", "");
        return TextUtils.isEmpty(core) ? normalized : core;
    }

    /**
     * 从剧集名里取出集数（如“第3集”→“3”），识别不到返回 0。
     * 只认“第N集/话/期”、EP N、以及纯数字，避免把 4K/1080P 当成第 4 集。
     */
    private static int parseEpisode(String episode) {
        if (TextUtils.isEmpty(episode)) return 0;
        String text = episode.trim();
        java.util.regex.Matcher m = java.util.regex.Pattern.compile("^第?\\s*([0-9一二三四五六七八九十百]{1,3})\\s*[集话期弹回]?$").matcher(text);
        if (m.find()) return parseNumber(m.group(1));
        m = java.util.regex.Pattern.compile("第\\s*([0-9一二三四五六七八九十百]{1,3})\\s*[集话期弹回]").matcher(text);
        if (m.find()) return parseNumber(m.group(1));
        m = java.util.regex.Pattern.compile("[Ee][Pp]\\.?\\s*([0-9]{1,3})").matcher(text);
        if (m.find()) return parseInt(m.group(1));
        return 0;
    }

    /**
     * 从 B 站视频标题里提取集数，支持：第N集/话/期/弹、EP N、#N、[N]、【N】、孤立数字 N 等。
     * 返回 0 表示未识别到集数。
     */
    private static int extractEpisode(String title) {
        if (TextUtils.isEmpty(title)) return 0;
        // 1) 第N集/话/期/弹/回（支持中文数字“第二集”）
        java.util.regex.Matcher m = java.util.regex.Pattern.compile("第\\s*([0-9]{1,3}|[一二三四五六七八九十百]{1,4})\\s*[集话期弹回]").matcher(title);
        if (m.find()) return parseNumber(m.group(1));
        // 2) EP/ep/Episode 后跟数字
        m = java.util.regex.Pattern.compile("[Ee][Pp]\\.?\\s*(\\d{1,3})").matcher(title);
        if (m.find()) return parseInt(m.group(1));
        // 3) #数字
        m = java.util.regex.Pattern.compile("#\\s*(\\d{1,3})").matcher(title);
        if (m.find()) return parseInt(m.group(1));
        // 4) [数字] 或 【数字】（排除年份如 2024）
        m = java.util.regex.Pattern.compile("[\\[【]\\s*(\\d{1,2})\\s*[\\]】]").matcher(title);
        if (m.find()) return parseInt(m.group(1));
        // 5) N话/N集/N期（数字1-3位且不是年份）
        m = java.util.regex.Pattern.compile("(?:^|[^\\d])(\\d{1,2})\\s*[集话期弹回]").matcher(title);
        if (m.find()) return parseInt(m.group(1));
        // 6) 标题里孤立的两位数字（如"番剧名01"、"番剧名-12"）；片名归一化后分隔符会被去掉，
        //    因此只要前后不是数字即可，同时排除 1080/4K 这类分辨率
        m = java.util.regex.Pattern.compile("(?:^|[^0-9])(\\d{2})(?:$|[^0-9])").matcher(title);
        if (m.find()) return parseInt(m.group(1));
        return 0;
    }

    /** 解析阿拉伯数字或中文数字（一 ~ 九百九十九）。 */
    private static int parseNumber(String s) {
        if (TextUtils.isEmpty(s)) return 0;
        if (s.matches("\\d+")) return parseInt(s);
        int total = 0, current = 0;
        for (char c : s.toCharArray()) {
            int digit = "零一二三四五六七八九".indexOf(c);
            if (digit >= 0) {
                current = digit;
            } else if (c == '十') {
                total += (current == 0 ? 1 : current) * 10;
                current = 0;
            } else if (c == '百') {
                total += (current == 0 ? 1 : current) * 100;
                current = 0;
            } else {
                return 0;
            }
        }
        return total + current;
    }

    private static int parseInt(String s) {
        try { return Integer.parseInt(s); } catch (Exception e) { return 0; }
    }

    private static String stripHtml(String text) {
        if (TextUtils.isEmpty(text)) return "";
        return text.replaceAll("<[^>]+>", "").trim();
    }

    private static String read(Response response) throws IOException {
        String text = response.body().string();
        if (!response.isSuccessful()) throw new IOException("HTTP " + response.code() + " " + response.message());
        if (TextUtils.isEmpty(text)) throw new IOException(ResUtil.getString(R.string.error_empty));
        return text;
    }
}
