package com.fongmi.android.tv.utils;

import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Vod;
import com.github.catvod.utils.Trans;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * 搜索结果聚合：把不同源里的同名影视合并成一个条目，组内按搜索响应速度升序排列。
 */
public final class VodAggregator {

    /** 豆瓣条目 → 上次匹配成功的真实 CMS 源，再次进入时立即起播，无需等待重新搜索 */
    private static final Map<String, Vod> CATALOG_SOURCES = new ConcurrentHashMap<>();

    private static final String SUFFIX = "(第[0-9一二三四五六七八九十百千]+[集话期季]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)";
    /** 保留季/部/篇标记的后缀，仅去集数与清晰度等，用于区分同名不同季 */
    private static final String SUFFIX_KEEP_SEASON = "(第[0-9一二三四五六七八九十百千]+[集话]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)";

    private VodAggregator() {
    }

    /** 记录豆瓣条目已匹配到的真实 CMS 候选，便于再次点击时直接起播 */
    public static void rememberCatalogSource(String doubanId, Vod source) {
        if (doubanId == null || doubanId.isEmpty() || source == null) return;
        CATALOG_SOURCES.put(doubanId, source);
    }

    public static Vod recallCatalogSource(String doubanId) {
        return doubanId == null || doubanId.isEmpty() ? null : CATALOG_SOURCES.get(doubanId);
    }

    /**
     * 归一化片名：繁转简、小写、去标点/空白、去集数与清晰度等后缀。
     */
    public static String normalize(String name) {
        return normalize(name, false);
    }

    /**
     * @param keepSeason 是否保留「第N季/部/篇/期」标记
     */
    public static String normalize(String name, boolean keepSeason) {
        if (name == null) return "";
        String text = Trans.t2s(false, name).toLowerCase(Locale.ROOT);
        text = text.replaceAll("[（(\\[【][^）)\\]】]*[）)\\]】]", "");
        text = text.replaceAll("[\\s\\p{Punct}。，、！？：；“”‘’（）《》【】·…—]+", "");
        text = text.replaceAll(keepSeason ? SUFFIX_KEEP_SEASON : SUFFIX, "");
        return text.trim();
    }

    /**
     * 严格同名（季数必须一致）：用于同步记录自动开播，避免播出同名不同季的其它片子。
     */
    private static final Pattern EXPLICIT_SEASON = Pattern.compile("(第[0-9一二三四五六七八九十百千]+季|season\\s*[0-9]{1,2}|s[0-9]{1,2})", Pattern.CASE_INSENSITIVE);

    /** 解说 / 剪辑 / 速看等二创内容不能当作正片播放 */
    private static final Pattern COMMENTARY = Pattern.compile("(解说|影视解说|电影解说|剧集解说|速看|解说版|剪辑版|混剪|片段|合集|盘点|影评|吐槽|名场面|高能片段|预告片?|花絮|彩蛋|幕后|拍摄花絮|完整解说|分钟看完|看完本片|讲电影|说电影|电影讲解|剧情讲解)");

    public static boolean isCommentary(String name) {
        return name != null && COMMENTARY.matcher(name).find();
    }

    public static boolean sameTitle(String a, String b) {
        if (a == null || b == null) return false;
        if (isCommentary(a) != isCommentary(b)) return false;
        String seasonA = explicitSeason(a);
        String seasonB = explicitSeason(b);
        if (seasonA != null && seasonB != null) {
            if (!seasonA.equals(seasonB)) return false;
            // 同季允许「（第一季）」与「第一季」等格式差异，比较去掉季数后的片名。
            a = EXPLICIT_SEASON.matcher(a).replaceAll("");
            b = EXPLICIT_SEASON.matcher(b).replaceAll("");
        }
        String na = normalize(a, true);
        String nb = normalize(b, true);
        return !na.isEmpty() && na.equals(nb);
    }

    /** 括号也会在归一化时被移除，因此需从原始片名额外提取显式季数。 */
    private static String explicitSeason(String name) {
        Matcher matcher = EXPLICIT_SEASON.matcher(name);
        return matcher.find() ? matcher.group(1).toLowerCase(Locale.ROOT).replaceAll("\\s+", "") : null;
    }

    /**
     * 去掉末尾的季数/数字后缀，用于跨源模糊匹配（如“庆余年2”与“庆余年第二季”）。
     */
    private static String stripSeason(String name) {
        if (name == null) return "";
        return name.replaceAll("(第?[0-9一二三四五六七八九十百千]+[季部篇期集]?)+$", "");
    }

    /**
     * 跨源片名匹配：先精确归一化，再去季数后缀比较，最后用包含关系兜底。
     */
    public static boolean nameMatches(String a, String b) {
        if (a == null || b == null) return false;
        if (isCommentary(a) != isCommentary(b)) return false;
        String na = normalize(a);
        String nb = normalize(b);
        if (na.isEmpty() || nb.isEmpty()) return false;
        if (na.equals(nb)) return true;
        String sa = stripSeason(na);
        String sb = stripSeason(nb);
        if (!sa.isEmpty() && sa.equals(sb)) return true;
        int min = Math.min(sa.length(), sb.length());
        return min >= 2 && (sa.contains(sb) || sb.contains(sa));
    }

    private static final Pattern SERIES_REMARKS = Pattern.compile("(全[0-9]+集|共[0-9]+集|更新至|已完结|[0-9]+集全|第[0-9一二三四五六七八九十百千]+[集话期])");
    private static final Pattern MOVIE_REMARKS = Pattern.compile("(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|正片|完整版|抢先版|未删减|加长版)");
    private static final Pattern YEAR = Pattern.compile("((?:19|20)[0-9]{2})");

    public static final int KIND_UNKNOWN = 0;
    public static final int KIND_MOVIE = 1;
    public static final int KIND_SERIES = 2;

    public static int mediaKind(String typeName, String remarks) {
        String type = typeName == null ? "" : typeName.toLowerCase(Locale.ROOT);
        if (type.contains("电影") || type.equals("片")) return KIND_MOVIE;
        if (type.contains("剧") || type.contains("动漫") || type.contains("动画") || type.contains("番") || type.contains("综艺") || type.contains("记录")) return KIND_SERIES;
        String mark = remarks == null ? "" : remarks.toLowerCase(Locale.ROOT);
        if (SERIES_REMARKS.matcher(mark).find()) return KIND_SERIES;
        if (MOVIE_REMARKS.matcher(mark).find()) return KIND_MOVIE;
        return KIND_UNKNOWN;
    }

    public static boolean yearCompatible(String a, String b) {
        int ya = parseYear(a);
        int yb = parseYear(b);
        if (ya <= 0 || yb <= 0) return true;
        return Math.abs(ya - yb) <= 2;
    }

    private static int parseYear(String text) {
        if (text == null) return 0;
        Matcher m = YEAR.matcher(text);
        return m.find() ? Integer.parseInt(m.group(1)) : 0;
    }

    /**
     * 按归一化片名聚合。
     *
     * @param items  全部搜索结果（可包含重复项）
     * @param groups 输出参数：聚合条目 id -> 组内候选源（按速度升序）
     * @return 聚合后的展示条目
     */
    public static List<Vod> group(List<Vod> items, Map<String, List<Vod>> groups) {
        groups.clear();
        LinkedHashMap<String, List<Vod>> map = new LinkedHashMap<>();
        for (Vod item : items) {
            if (item == null || item.getName().isEmpty()) continue;
            String key = normalize(item.getName());
            if (key.isEmpty()) key = item.getSiteKey() + "#" + item.getId();
            List<Vod> list = map.computeIfAbsent(key, k -> new ArrayList<>());
            String unique = item.getSiteKey() + "#" + item.getId();
            if (list.stream().noneMatch(v -> (v.getSiteKey() + "#" + v.getId()).equals(unique))) list.add(item);
        }
        List<Vod> result = new ArrayList<>();
        Set<String> ids = new HashSet<>();
        for (Map.Entry<String, List<Vod>> entry : map.entrySet()) {
            List<Vod> list = entry.getValue();
            list.sort(Comparator.comparingLong(Vod::getSpeedMs));
            Vod first = list.get(0);
            Vod merged = new Vod();
            String id = "agg:" + Integer.toHexString(entry.getKey().hashCode());
            while (ids.contains(id)) id = id + "0";
            ids.add(id);
            merged.setId(id);
            merged.setName(first.getName());
            merged.setPic(firstPic(list));
            merged.setRemarks(list.size() + "个源");
            merged.setYear(first.getYear());
            merged.setTypeName(first.getTypeName());
            merged.setSite(Site.get("all", "聚合"));
            merged.setSpeedMs(first.getSpeedMs());
            groups.put(id, list);
            result.add(merged);
        }
        return result;
    }

    private static String firstPic(List<Vod> list) {
        for (Vod vod : list) if (!vod.getPic().isEmpty()) return vod.getPic();
        return "";
    }
}
