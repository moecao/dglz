package com.fongmi.android.tv.api;

import android.net.Uri;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.utils.CatalogPrefetcher;
import com.github.catvod.net.OkHttp;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

import okhttp3.Request;
import okhttp3.Response;

public class DoubanCatalog {

    public static final String KEY = "douban";
    private static final String LIST_URL = "https://movie.douban.com/j/new_search_subjects";
    private static final String DETAIL_URL = "https://m.douban.com/rexxar/api/v2/subject/";
    private static final Map<String, List<Vod>> CACHE = new ConcurrentHashMap<>();
    /**
     * 分类表：id、显示名、豆瓣检索标签、排序（U=近期热门，S=高分，T=综合热度）、内置目录兜底分类。
     * 所有分类统一按近期热门排序，保证新片优先且都带正规海报。
     */
    private static final String[][] SECTIONS = {
            {"movie", "电影", "电影", "U", "电影"},
            {"tv", "电视剧", "电视剧", "U", "电视剧"},
            {"show", "综艺", "综艺", "U", "综艺"},
            {"anime", "动漫", "动漫", "U", "动漫"},
            {"documentary", "纪录片", "纪录片", "U", "纪录片"},
            {"us_tv", "美剧", "美剧", "U", "电视剧"},
            {"kr_tv", "韩剧", "韩剧", "U", "电视剧"},
            {"jp_tv", "日剧", "日剧", "U", "电视剧"},
            {"cn_tv", "国产剧", "国产剧", "U", "电视剧"},
            {"hk_tv", "港剧", "港剧", "U", "电视剧"},
            {"uk_tv", "英剧", "英剧", "U", "电视剧"},
            {"jp_anime", "日本动画", "日本动画", "U", "动漫"},
            {"cn_anime", "国产动画", "国产动画", "U", "动漫"},
            {"us_anime", "欧美动画", "欧美动画", "U", "动漫"},
            {"anime_movie", "动画电影", "动画电影", "U", "动漫"},
            {"suspense", "悬疑", "悬疑", "U", ""},
            {"scifi", "科幻", "科幻", "U", ""},
            {"comedy", "喜剧", "喜剧", "U", ""},
            {"action", "动作", "动作", "U", ""},
            {"romance", "爱情", "爱情", "U", ""},
            {"crime", "犯罪", "犯罪", "U", ""},
            {"horror", "恐怖", "恐怖", "U", ""},
            {"fantasy", "奇幻", "奇幻", "U", ""}
    };

    public static Result homeContent() {
        Result result = categoryContent("movie", "1");
        result.setTypes(buildTypes());
        return result;
    }

    public static Result categoryContent(String typeId, String page) {
        int pageNum;
        try {
            pageNum = Math.max(1, Integer.parseInt(page));
        } catch (Exception e) {
            pageNum = 1;
        }
        String cacheKey = typeId + "_" + pageNum;
        List<Vod> cached = CACHE.get(cacheKey);
        if (cached != null) return listResult(cached);
        try {
            String typeName = getDisplayType(typeId);
            String url = Uri.parse(LIST_URL).buildUpon().appendQueryParameter("sort", getSort(typeId)).appendQueryParameter("range", "0,10").appendQueryParameter("tags", getTags(typeId, pageNum)).appendQueryParameter("start", String.valueOf(getStart(typeId, pageNum))).build().toString();
            JSONObject object = new JSONObject(get(url));
            JSONArray array = object.optJSONArray("data");
            List<Vod> items = fetchDetails(array, typeName);
            // 当年片源不足时补上一年的最新影片
            if (items.isEmpty() && pageNum == 1 && isLatest(typeId)) {
                String prev = Uri.parse(LIST_URL).buildUpon().appendQueryParameter("sort", getSort(typeId)).appendQueryParameter("range", "0,10").appendQueryParameter("tags", getLastYearTags(typeId)).appendQueryParameter("start", "0").build().toString();
                items = fetchDetails(new JSONObject(get(prev)).optJSONArray("data"), typeName);
            }
            if (items.isEmpty() && pageNum == 1) return fallback(typeId);
            CACHE.put(cacheKey, new ArrayList<>(items));
            return listResult(items);
        } catch (Exception e) {
            e.printStackTrace();
            return pageNum == 1 ? fallback(typeId) : Result.empty();
        }
    }

    /** 列表展示的同时后台预搜索，点击时直接使用已匹配的真实源 */
    private static Result listResult(List<Vod> items) {
        try {
            CatalogPrefetcher.prefetch(new ArrayList<>(items));
        } catch (Throwable ignored) {
        }
        return Result.list(new ArrayList<>(items));
    }

    private static List<Vod> fetchDetails(JSONArray array, String typeName) throws Exception {
        if (array == null || array.length() == 0) return new ArrayList<>();
        ExecutorService executor = Executors.newFixedThreadPool(Math.min(4, array.length()));
        List<Future<Vod>> futures = new ArrayList<>();
        try {
            for (int i = 0; i < array.length(); i++) {
                final JSONObject item = array.optJSONObject(i);
                if (item == null) continue;
                // 豆瓣无真实封面的冷门片基本也搜不到播放源，直接过滤
                if (isDefaultPoster(item.optString("cover"))) continue;
                futures.add(executor.submit(new Callable<Vod>() {
                    @Override
                    public Vod call() {
                        return parseItem(item, typeName);
                    }
                }));
            }
            List<Vod> items = new ArrayList<>();
            for (Future<Vod> future : futures) {
                Vod item = future.get();
                if (item != null) items.add(item);
            }
            return items;
        } finally {
            executor.shutdownNow();
        }
    }

    private static Vod parseItem(JSONObject item, String typeName) {
        try {
            String id = item.optString("id");
            JSONObject detail = new JSONObject(get(DETAIL_URL + id + "?for_mobile=1"));
            JSONObject rating = detail.optJSONObject("rating");
            JSONObject pic = detail.optJSONObject("pic");
            String image = pic == null ? "" : pic.optString("large", pic.optString("normal"));
            if (isDefaultPoster(image)) image = item.optString("cover");
            if (isDefaultPoster(image)) return null;
            String score = rating == null ? "" : rating.optString("value");
            if (score.isEmpty() || "0".equals(score)) score = item.optString("rate");
            Vod vod = new Vod();
            vod.setId(id);
            vod.setName(detail.optString("title", item.optString("title")));
            vod.setPic(withReferer(image));
            vod.setRemarks(score);
            vod.setYear(detail.optString("year"));
            vod.setTypeName(typeName);
            vod.setContent(detail.optString("intro"));
            return vod;
        } catch (Exception e) {
            return null;
        }
    }

    private static String get(String url) throws Exception {
        Map<String, String> headers = new HashMap<>();
        headers.put("User-Agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148");
        headers.put("Referer", "https://m.douban.com/");
        Request request = new Request.Builder().url(url).header("User-Agent", headers.get("User-Agent")).header("Referer", headers.get("Referer")).build();
        try (Response response = OkHttp.client(10000).newCall(request).execute()) {
            if (!response.isSuccessful() || response.body() == null) throw new IllegalStateException("Douban HTTP " + response.code());
            return response.body().string();
        }
    }

    private static String withReferer(String url) {
        return url.isEmpty() ? "" : url + "@Referer=https://movie.douban.com/";
    }

    /** 豆瓣默认占位图（无真实海报）判定 */
    private static boolean isDefaultPoster(String url) {
        if (url == null || url.isEmpty()) return true;
        String u = url.split("@Referer=")[0];
        return u.contains("movie_default") || u.contains("/f/frodo/");
    }

    private static String getTypeName(String typeId) {
        for (String[] section : SECTIONS) if (section[0].equals(typeId)) return section[1];
        return SECTIONS[0][1];
    }

    /** 条目形态用基础分类（电影/电视剧/综艺/动漫），子分类与题材分类回退到分类名 */
    private static String getDisplayType(String typeId) {
        String fallback = getFallbackType(typeId);
        return fallback.isEmpty() ? getTypeName(typeId) : fallback;
    }

    private static String getTags(String typeId) {
        for (String[] section : SECTIONS) if (section[0].equals(typeId)) return section[2];
        return SECTIONS[0][2];
    }

    private static boolean isLatest(String typeId) {
        return "movie".equals(typeId) || "tv".equals(typeId);
    }

    /** 电影 / 电视剧 额外用年份标签取当年最新影片，其余分类直接按最新上映排序 */
    private static String getTags(String typeId, int pageNum) {
        if (!isLatest(typeId)) return getTags(typeId);
        int year = java.util.Calendar.getInstance().get(java.util.Calendar.YEAR);
        return getTags(typeId) + "," + (year - (pageNum - 1) / 5);
    }

    private static String getLastYearTags(String typeId) {
        int year = java.util.Calendar.getInstance().get(java.util.Calendar.YEAR) - 1;
        return getTags(typeId) + "," + year;
    }

    private static int getStart(String typeId, int pageNum) {
        if (!isLatest(typeId)) return (pageNum - 1) * 20;
        return ((pageNum - 1) % 5) * 20;
    }

    private static String getSort(String typeId) {
        for (String[] section : SECTIONS) if (section[0].equals(typeId)) return section[3];
        return SECTIONS[0][3];
    }

    private static String getFallbackType(String typeId) {
        for (String[] section : SECTIONS) if (section[0].equals(typeId)) return section[4];
        return "";
    }

    private static java.util.List<com.fongmi.android.tv.bean.Class> buildTypes() {
        java.util.List<com.fongmi.android.tv.bean.Class> types = new ArrayList<>();
        for (String[] section : SECTIONS) {
            com.fongmi.android.tv.bean.Class type = new com.fongmi.android.tv.bean.Class();
            type.setTypeId(section[0]);
            type.setTypeName(section[1]);
            types.add(type);
        }
        return types;
    }

    private static Result fallback(String typeId) {
        Result local = builtin();
        List<Vod> items = new ArrayList<>();
        String typeName = getFallbackType(typeId);
        if (typeName.isEmpty()) return Result.list(items);
        for (Vod item : local.getList()) if (typeName.equals(item.getTypeName())) items.add(item);
        return listResult(items);
    }

    private static Result builtin() {
        try (InputStream input = App.get().getAssets().open("douban_catalog.json")) {
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            int count;
            while ((count = input.read(buffer)) != -1) output.write(buffer, 0, count);
            return Result.fromJson(new String(output.toByteArray(), StandardCharsets.UTF_8));
        } catch (Exception e) {
            e.printStackTrace();
            Result result = Result.empty();
            result.setTypes(Collections.emptyList());
            return result;
        }
    }
}
