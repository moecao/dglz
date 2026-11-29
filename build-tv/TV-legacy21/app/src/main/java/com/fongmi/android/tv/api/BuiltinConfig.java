package com.fongmi.android.tv.api;

import android.text.TextUtils;

import com.fongmi.android.tv.App;
import com.github.catvod.net.OkHttp;
import com.github.catvod.utils.Json;
import com.github.catvod.utils.Prefers;
import com.github.catvod.utils.Task;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * 内置智能播放源配置。
 * 首次启动无配置时自动使用，加载失败时按顺序自动切换，保证开箱即用。
 *
 * 多路独立仓库 + GitHub 自动发现：
 * - 3 个独立仓库（hkuc / gaotianliuyun / liu673cn），每个 3 种代理
 * - 全部内置源都失败时，通过 GitHub 匿名搜索动态发现新配置源
 */
public class BuiltinConfig {

    private static final String PREF_KEY = "builtin_index";
    private static final String PREF_LIVE_KEY = "builtin_live_index";
    private static final String PREF_AUTO = "builtin_auto_mode";
    private static final String MIGRATE_KEY = "builtin_migrated_direct";
    private static final String MIGRATE_LIVE_KEY = "builtin_live_migrated";
    private static final String PREF_REFRESH_AT = "builtin_refresh_at";
    private static final String PREF_VOD_CACHE = "builtin_vod_cache";
    private static final String PREF_LIVE_CACHE = "builtin_live_cache";
    private static final long REFRESH_INTERVAL = 12 * 60 * 60 * 1000L;

    // 4 个独立仓库 × 多种代理，互不依赖，参与「自动」智能切换。
    // 仓库 1：hkuc/tvbox-config（主源）
    // 仓库 2：gaotianliuyun/gao（备用）
    // 仓库 3：liu673cn/box（备用）
    // 仓库 4：xyq254245/xyqonlinerule（备用，站点多为 spider jar / drpy）
    // 代理：jsdelivr CDN + raw.gitmirror + raw.githubusercontent
    private static final String[] VOD_URLS = {
        // —— hkuc/tvbox-config ——
        "https://cdn.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json",
        "https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json",
        "https://raw.gitmirror.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json",
        "https://raw.githubusercontent.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json",
        // —— gaotianliuyun/gao ——
        "https://cdn.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json",
        "https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json",
        "https://raw.gitmirror.com/gaotianliuyun/gao/master/0827.json",
        "https://raw.githubusercontent.com/gaotianliuyun/gao/master/0827.json",
        // —— liu673cn/box ——
        "https://cdn.jsdelivr.net/gh/liu673cn/box@main/m.json",
        "https://fastly.jsdelivr.net/gh/liu673cn/box@main/m.json",
        "https://raw.gitmirror.com/liu673cn/box/main/m.json",
        "https://raw.githubusercontent.com/liu673cn/box/main/m.json",
        // —— xyq254245/xyqonlinerule ——
        "https://cdn.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json",
        "https://fastly.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json",
        "https://raw.githubusercontent.com/xyq254245/xyqonlinerule/main/XYQTVBox.json"
    };

    // 直播源：优先使用每日自动校验维护的列表
    private static final String[] LIVE_URLS = {
        "https://cdn.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
        "https://raw.gitmirror.com/vbskycn/iptv/master/tv/iptv4.txt",
        "https://raw.githubusercontent.com/vbskycn/iptv/master/tv/iptv4.txt",
        "https://cdn.jsdelivr.net/gh/ssili126/tv@main/itvlist.txt",
        "https://raw.githubusercontent.com/ssili126/tv/main/itvlist.txt"
    };

    public static List<String> vodUrls() {
        return Arrays.asList(VOD_URLS);
    }

    public static List<String> liveUrls() {
        return Arrays.asList(LIVE_URLS);
    }

    public static String vodDefault() {
        return VOD_URLS[0];
    }

    public static String liveDefault() {
        return LIVE_URLS[0];
    }

    // —— 自动模式 / 手动锁定 —— 默认自动（不锁定），用户在列表里手动点选某个源后置为 false
    public static boolean isAutoMode() {
        return Prefers.getBoolean(PREF_AUTO, true);
    }

    public static void setAutoMode(boolean auto) {
        Prefers.put(PREF_AUTO, auto);
    }

    /** 内置源分组列表：顶部「自动」+ 每个仓库一个代表项（用该仓库第一个代理 URL）。 */
    public static List<Entry> vodEntries() {
        List<Entry> list = new ArrayList<>();
        list.add(new Entry("自动", null, "自动选择可用源，稳定可靠"));
        list.add(new Entry("主源 · anaer_meow", VOD_URLS[0], "hkuc/tvbox-config"));
        list.add(new Entry("备用 · 0827", VOD_URLS[4], "gaotianliuyun/gao"));
        list.add(new Entry("备用 · m.json", VOD_URLS[8], "liu673cn/box"));
        list.add(new Entry("备用 · XYQTVBox", VOD_URLS[12], "xyq254245/xyqonlinerule"));
        return list;
    }

    public static class Entry {
        public final String label;
        public final String url;   // null 表示「自动」
        public final String desc;

        public Entry(String label, String url, String desc) {
            this.label = label;
            this.url = url;
            this.desc = desc;
        }

        public boolean isAuto() {
            return url == null;
        }
    }

    public static String nextVod(String current) {
        return next(VOD_URLS, current);
    }

    public static String nextLive(String current) {
        return next(LIVE_URLS, current);
    }

    private static String next(String[] array, String current) {
        if (TextUtils.isEmpty(current)) return array[0];
        for (int i = 0; i < array.length; i++) {
            if (array[i].equals(current)) return array[(i + 1) % array.length];
        }
        return array[0];
    }

    public static boolean isBuiltin(String url) {
        if (TextUtils.isEmpty(url)) return false;
        for (String s : VOD_URLS) if (s.equals(url)) return true;
        for (String s : LIVE_URLS) if (s.equals(url)) return true;
        return false;
    }

    private static final String[] LEGACY_URLS = {
        "https://raw.githubusercontent.com/gaotianliuyun/gao/master/js.json",
        "https://cdn.jsdelivr.net/gh/gaotianliuyun/gao@master/js.json",
        "https://raw.githubusercontent.com/hkuc/tvbox-config/main/tv/0/js.json",
        "https://raw.githubusercontent.com/gaotianliuyun/gao/master/0827.json",
        "https://cdn.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json"
    };

    public static String migrateLegacy(String url) {
        if (Prefers.getBoolean(MIGRATE_KEY, false)) return url;
        Prefers.put(MIGRATE_KEY, true);
        for (String legacy : LEGACY_URLS) {
            if (legacy.equals(url)) return vodDefault();
        }
        return url;
    }

    public static String migrateLegacyLive(String url) {
        if (Prefers.getBoolean(MIGRATE_LIVE_KEY, false)) return url;
        Prefers.put(MIGRATE_LIVE_KEY, true);
        if (TextUtils.isEmpty(url)) return url;
        if (url.contains("gaotianliuyun/gao")) return liveDefault();
        return url;
    }

    public static void rememberSuccess(String url) {
        for (int i = 0; i < VOD_URLS.length; i++) {
            if (VOD_URLS[i].equals(url)) {
                Prefers.put(PREF_KEY, i);
                return;
            }
        }
    }

    // 4K 直连 CMS 源：均带「4K电影」分类，实测有 3840x2160 的 HLS 流，
    // 由 withExtraSites 注入内置配置，保证聚合首页/分类能直接看到 4K 片源
    private static final String[] EXTRA_SITE_ITEMS = {
            "{\"key\":\"syc_uhd_zuida\",\"name\":\"4K·最大资源\",\"type\":1,\"api\":\"https://zuidazy.co/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_zuida2\",\"name\":\"4K·最大备用\",\"type\":1,\"api\":\"https://api.zuidapi.com/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_zuida3\",\"name\":\"4K·最大镜像\",\"type\":1,\"api\":\"https://zuida.xyz/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_niuniu\",\"name\":\"4K·牛牛资源\",\"type\":1,\"api\":\"https://niuniuzy3.com/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_niuniu2\",\"name\":\"4K·牛牛镜像\",\"type\":1,\"api\":\"https://niuniuzy6.com/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_yaya\",\"name\":\"4K·丫丫资源\",\"type\":1,\"api\":\"https://yayazy2.com/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_shandian\",\"name\":\"4K·闪电资源\",\"type\":1,\"api\":\"https://sdzyapi.com/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_shandian2\",\"name\":\"4K·闪电镜像\",\"type\":1,\"api\":\"https://shandianzy.com/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}",
            "{\"key\":\"syc_uhd_ok\",\"name\":\"4K·OK资源\",\"type\":1,\"api\":\"https://api.okzyw.net/api.php/provide/vod/\",\"searchable\":1,\"quickSearch\":1}"
    };

    /** 把内置 4K 源按 key 幂等补齐到配置的 sites 数组，老缓存升级后也能拿到新增源。 */
    public static String withExtraSites(String json) {
        if (TextUtils.isEmpty(json)) return json;
        int key = json.indexOf("\"sites\"");
        if (key < 0) return json;
        int start = json.indexOf('[', key);
        if (start < 0) return json;
        StringBuilder add = new StringBuilder();
        for (String item : EXTRA_SITE_ITEMS) {
            int k = item.indexOf("\"key\":\"") + 7;
            String siteKey = item.substring(k, item.indexOf('"', k));
            if (!json.contains("\"" + siteKey + "\"")) add.append(item).append(',');
        }
        if (add.length() == 0) return json;
        return json.substring(0, start + 1) + add + json.substring(start + 1);
    }

    public static String getPreferred() {
        int idx = Prefers.getInt(PREF_KEY, 0);
        if (idx < 0 || idx >= VOD_URLS.length) idx = 0;
        return VOD_URLS[idx];
    }

    public static void resetPreferred() {
        Prefers.put(PREF_KEY, 0);
    }

    public static void resetPreferredLive() {
        Prefers.put(PREF_LIVE_KEY, 0);
    }

    public static void rememberLiveSuccess(String url) {
        for (int i = 0; i < LIVE_URLS.length; i++) {
            if (LIVE_URLS[i].equals(url)) {
                Prefers.put(PREF_LIVE_KEY, i);
                return;
            }
        }
    }

    public static String getPreferredLive() {
        int idx = Prefers.getInt(PREF_LIVE_KEY, 0);
        if (idx < 0 || idx >= LIVE_URLS.length) idx = 0;
        return LIVE_URLS[idx];
    }

    public static void cacheVod(String json) {
        if (!TextUtils.isEmpty(json)) Prefers.put(PREF_VOD_CACHE, json);
    }

    public static void cacheLive(String text) {
        if (!TextUtils.isEmpty(text)) Prefers.put(PREF_LIVE_CACHE, text);
    }

    public static String cachedVod() {
        return Prefers.getString(PREF_VOD_CACHE);
    }

    public static String cachedLive() {
        return Prefers.getString(PREF_LIVE_CACHE);
    }

    public static boolean shouldRefresh() {
        return System.currentTimeMillis() - Prefers.getLong(PREF_REFRESH_AT, 0) > REFRESH_INTERVAL;
    }

    public static String refresh(int type) {
        String[] urls = type == 1 ? LIVE_URLS : VOD_URLS;
        int start = indexOf(urls, type == 1 ? getPreferredLive() : getPreferred());
        for (int i = 0; i < urls.length; i++) {
            String url = urls[(start + i) % urls.length];
            try {
                String body = OkHttp.string(url);
                if (!isValid(type, body)) continue;
                // 特殊伪装接口需要先解码成纯 JSON 再写入缓存
                if (type == 0) body = normalizeVodBody(body);
                if (type == 1) {
                    cacheLive(body);
                    rememberLiveSuccess(url);
                } else {
                    cacheVod(body);
                    rememberSuccess(url);
                }
                Prefers.put(PREF_REFRESH_AT, System.currentTimeMillis());
                return body;
            } catch (Throwable ignored) {
            }
        }
        // 全部内置源失败 → 尝试 GitHub 自动发现（仅 VOD 类型）
        if (type == 0) {
            String discoveredUrl = discoverFromGitHub();
            if (!TextUtils.isEmpty(discoveredUrl)) {
                try {
                    String body = OkHttp.string(discoveredUrl);
                    if (!TextUtils.isEmpty(body) && isValid(0, body)) {
                        cacheVod(body);
                        Prefers.put(PREF_REFRESH_AT, System.currentTimeMillis());
                        return body;
                    }
                } catch (Throwable ignored) {
                }
            }
        }
        return null;
    }

    public static void schedule() {
        Task.submit(() -> {
            if (!shouldRefresh()) return;
            refresh(0);
            refresh(1);
        });
        App.post(new Runnable() {
            @Override
            public void run() {
                Task.submit(() -> {
                    refresh(0);
                    refresh(1);
                });
                App.post(this, REFRESH_INTERVAL);
            }
        }, REFRESH_INTERVAL);
    }

    private static int indexOf(String[] urls, String url) {
        for (int i = 0; i < urls.length; i++) if (urls[i].equals(url)) return i;
        return 0;
    }

    private static boolean isValid(int type, String body) {
        if (TextUtils.isEmpty(body)) return false;
        if (type == 1) return body.contains("#EXTM3U") || body.contains("#genre#");
        return Json.isObj(normalizeVodBody(body));
    }

    /**
     * 把配置内容统一还原成纯 JSON，兼容两类特殊格式：
     * 1. 图片伪装接口：JSON 以 base64 追加在图片末尾，分隔符为「8 位字母数字 + **」；
     * 2. 带行/块注释与尾逗号的配置（xyq 等），Gson 无法直接解析。
     * 无法还原时原样返回。
     */
    public static String normalizeVodBody(String body) {
        if (TextUtils.isEmpty(body)) return body;
        if (Json.isObj(body)) return withExtraSites(body);
        int sep = body.lastIndexOf("**");
        if (sep >= 8 && body.substring(sep - 8, sep).matches("[A-Za-z0-9]{8}")) {
            try {
                byte[] raw = android.util.Base64.decode(body.substring(sep + 2), android.util.Base64.NO_WRAP);
                String decoded = new String(raw, java.nio.charset.StandardCharsets.UTF_8);
                if (Json.isObj(decoded)) return withExtraSites(decoded);
                body = decoded;
            } catch (Throwable ignored) {
            }
        }
        String cleaned = stripComments(body);
        return Json.isObj(cleaned) ? withExtraSites(cleaned) : body;
    }

    /** 去掉 JSON 中的 // 与块注释、尾逗号，字符串内的 // 不受影响。 */
    private static String stripComments(String src) {
        StringBuilder sb = new StringBuilder(src.length());
        boolean inStr = false, esc = false, line = false, block = false;
        for (int i = 0; i < src.length(); i++) {
            char c = src.charAt(i);
            char n = i + 1 < src.length() ? src.charAt(i + 1) : 0;
            if (line) {
                if (c == '\n') { line = false; sb.append(c); }
                continue;
            }
            if (block) {
                if (c == '*' && n == '/') { block = false; i++; }
                continue;
            }
            if (inStr) {
                sb.append(c);
                if (esc) esc = false;
                else if (c == '\\') esc = true;
                else if (c == '"') inStr = false;
                continue;
            }
            if (c == '"') { inStr = true; sb.append(c); continue; }
            if (c == '/' && n == '/') { line = true; i++; continue; }
            if (c == '/' && n == '*') { block = true; i++; continue; }
            sb.append(c);
        }
        return sb.toString().replaceAll(",\\s*([}\\]])", "$1");
    }

    /**
     * 全部内置源失败时，通过 GitHub 匿名搜索动态发现新的 tvbox 配置源。
     * 返回有效的配置 URL，全部失败返回 null。
     *
     * 匿名 repos search 限额 10 次/分钟，contents 60 次/分钟。
     */
    public static String discoverFromGitHub() {
        try {
            String searchUrl = "https://api.github.com/search/repositories?q=tvbox+config+language:json&sort=stars&order=desc&per_page=10";
            String searchText = OkHttp.string(searchUrl);
            if (TextUtils.isEmpty(searchText)) return null;
            JsonObject searchObj = Json.parse(searchText).getAsJsonObject();
            JsonArray items = searchObj.has("items") ? searchObj.getAsJsonArray("items") : null;
            if (items == null || items.size() == 0) return null;

            int limit = Math.min(items.size(), 8);
            for (int i = 0; i < limit; i++) {
                JsonObject repo = items.get(i).getAsJsonObject();
                if (!repo.has("full_name")) continue;
                String fullName = repo.get("full_name").getAsString();

                String contentsUrl = "https://api.github.com/repos/" + fullName + "/contents/";
                String contentsText;
                try {
                    contentsText = OkHttp.string(contentsUrl);
                } catch (Throwable t) {
                    continue;
                }
                if (TextUtils.isEmpty(contentsText)) continue;
                JsonArray files = Json.parse(contentsText).getAsJsonArray();

                for (JsonElement fileEl : files) {
                    JsonObject file = fileEl.getAsJsonObject();
                    if (!file.has("name") || !file.has("download_url")) continue;
                    String name = file.get("name").getAsString();
                    String downloadUrl = file.get("download_url").getAsString();
                    if (!name.toLowerCase().endsWith(".json")) continue;
                    if (name.contains("package") || name.contains("node")) continue;

                    String[] candidates = {
                        downloadUrl,
                        downloadUrl.replace("raw.githubusercontent.com", "cdn.jsdelivr.net/gh")
                    };
                    for (String candidateUrl : candidates) {
                        String configText;
                        try {
                            configText = OkHttp.string(candidateUrl);
                        } catch (Throwable t) {
                            continue;
                        }
                        if (!TextUtils.isEmpty(configText) && isValidTvBoxConfig(configText)) {
                            return candidateUrl;
                        }
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        return null;
    }

    /**
     * 验证 JSON 是否包含有效的 TVBox sites 数组。
     * 支持两种根结构：{"sites":[...]} 或 {"data":{"sites":[...]}}。
     */
    private static boolean isValidTvBoxConfig(String json) {
        try {
            JsonObject obj = Json.parse(json).getAsJsonObject();
            if (obj.has("sites")) {
                JsonElement sites = obj.get("sites");
                if (sites.isJsonArray()) {
                    JsonArray arr = sites.getAsJsonArray();
                    for (JsonElement el : arr) {
                        if (el.isJsonObject()) {
                            JsonObject site = el.getAsJsonObject();
                            if (site.has("api") || site.has("url") || site.has("key")) {
                                return true;
                            }
                        }
                    }
                    // 是数组但每个元素没 api 字段，也算 sites 配置
                    return arr.size() > 0;
                }
            }
            if (obj.has("data") && obj.get("data").isJsonObject()) {
                return isValidTvBoxConfig(obj.get("data").toString());
            }
            return false;
        } catch (Throwable e) {
            return false;
        }
    }
}
