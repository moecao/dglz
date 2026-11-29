package com.fongmi.android.tv.utils;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.Locale;

public class Github {

    // 四叶草定制版自己的发布仓库
    private static final String REPO = "277383761/siyecao-tv-app";

    public static String getReleases() {
        return "https://api.github.com/repos/" + REPO + "/releases?per_page=100";
    }

    public static JSONObject getUpdate(JSONArray releases, String currentVersion, String flavor, String abi, String androidTag) {
        int[] latest = version(currentVersion);
        if (latest == null) throw new IllegalArgumentException("Invalid app version");
        JSONObject selected = null;
        for (int i = 0; i < releases.length(); i++) {
            JSONObject release = releases.optJSONObject(i);
            if (release == null || release.optBoolean("draft") || release.optBoolean("prerelease")) continue;
            if (getAsset(release, flavor, abi, androidTag) == null) continue;
            int[] candidate = version(release.optString("tag_name"));
            if (candidate == null) continue;
            if (isNewer(candidate, latest)) {
                latest = candidate;
                selected = release;
            }
        }
        return selected;
    }

    private static boolean isNewer(int[] candidate, int[] current) {
        for (int i = 0; i < current.length; i++) if (candidate[i] != current[i]) return candidate[i] > current[i];
        return false;
    }

    private static int[] version(String tag) {
        String[] parts = (tag.startsWith("v") ? tag.substring(1) : tag).split("\\.", -1);
        if (parts.length != 3) return null;
        int[] version = new int[3];
        try {
            for (int i = 0; i < parts.length; i++) {
                if (!parts[i].matches("[0-9]+")) return null;
                version[i] = Integer.parseInt(parts[i]);
            }
        } catch (NumberFormatException e) {
            return null;
        }
        return version;
    }

    public static String getNotes(String body, String flavor) {
        boolean tv = "leanback".equals(flavor);
        boolean hasSections = false;
        boolean selected = false;
        StringBuilder notes = new StringBuilder();
        for (String line : body.split("\\r?\\n")) {
            String text = line.trim();
            boolean tvHeading = text.startsWith("# 電視版 ") || text.startsWith("# 电视版 ");
            boolean mobileHeading = text.startsWith("# 手機版 ") || text.startsWith("# 手机版 ");
            if (tvHeading || mobileHeading) {
                hasSections = true;
                selected = tv ? tvHeading : mobileHeading;
            } else if (text.startsWith("# ")) {
                selected = false;
            } else if (selected && !text.isEmpty()) {
                appendNote(notes, text);
            }
        }
        return hasSections ? notes.toString() : body.trim();
    }

    private static void appendNote(StringBuilder notes, String text) {
        if (notes.length() > 0) notes.append('\n');
        if (text.startsWith("* ") || text.startsWith("- ")) text = "• " + text.substring(2);
        notes.append(text);
    }

    /**
     * 在自己的发布仓库里按「电视/手机 + CPU 架构 + 安卓 7+ 或 5-6」挑选安装包。
     * 资源命名示例：四叶草TV-安卓7+-1.6.0-电视-arm64-v8a.apk
     */
    public static JSONObject getAsset(JSONObject release, String flavor, String abi, String androidTag) {
        JSONArray assets = release.optJSONArray("assets");
        if (assets == null) return null;
        boolean tv = "leanback".equalsIgnoreCase(flavor);
        boolean arm64 = abi != null && abi.contains("arm64");
        String tag = androidTag == null ? "" : androidTag.toLowerCase(Locale.ROOT);
        boolean legacy = tag.contains("5");
        JSONObject best = null;
        int bestScore = -1;
        for (int i = 0; i < assets.length(); i++) {
            JSONObject asset = assets.optJSONObject(i);
            if (asset == null || !"uploaded".equals(asset.optString("state"))) continue;
            String name = asset.optString("name").toLowerCase(Locale.ROOT);
            if (!name.endsWith(".apk")) continue;
            // CPU 架构
            if (arm64 ? !(name.contains("arm64") || name.contains("v8a")) : !(name.contains("v7a") || name.contains("armeabi"))) continue;
            // 电视 / 手机
            if (tv ? !(name.contains("tv") || name.contains("电视") || name.contains("leanback")) : !(name.contains("手机") || name.contains("mobile"))) continue;
            // 安卓 7+ 与安卓 5-6 分开，避免旧设备装上新包或反过来
            boolean nameLegacy = name.contains("5-6") || name.contains("安卓5");
            boolean nameModern = name.contains("7+") || name.contains("安卓7");
            if (legacy ? !nameLegacy : (nameLegacy || !nameModern)) continue;
            int score = 0;
            if (name.contains("arm64")) score += 2;
            else if (name.contains("v7a")) score += 2;
            if (name.contains("电视") || name.contains("手机")) score += 2;
            if (score > bestScore) {
                best = asset;
                bestScore = score;
            }
        }
        return best;
    }
}
