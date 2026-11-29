package com.fongmi.android.tv.sync;

import android.content.Intent;
import android.os.Build;
import android.provider.Settings;
import android.text.TextUtils;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.db.AppDatabase;
import com.fongmi.android.tv.utils.ImgUtil;
import com.google.gson.JsonObject;

/**
 * 接收其它端（mac/Win/TV/手机）发来的播放指令，拉起 VideoActivity 继续播放。
 *
 * 本类位于 main source set，不能直接引用 leanback/mobile flavor 里的 VideoActivity，
 * 因此用组件名 + extras 启动；extras 与 VideoActivity.startAggregateByName 保持一致。
 */
public class RemotePlayback {

    private static volatile JsonObject pending;

    public static void play(JsonObject payload) {
        if (payload == null) return;
        // 后台待机时优先直接拉起播放页；Android 10+ 无悬浮窗权限会被系统拦截，先缓存等回到前台补发
        if (App.activity() == null && !canStartFromBackground()) {
            pending = payload;
            return;
        }
        launch(payload);
    }

    private static boolean canStartFromBackground() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return true;
        try {
            return Settings.canDrawOverlays(App.get());
        } catch (Throwable e) {
            return false;
        }
    }

    /** App 回到前台时调用，补发后台期间收到的播放指令 */
    public static void deliverPending() {
        JsonObject p = pending;
        if (p == null) return;
        pending = null;
        play(p);
    }

    private static void launch(JsonObject p) {
        String name = opt(p, "name");
        String vodId = opt(p, "vodId");
        String siteKey = opt(p, "siteKey");
        if (TextUtils.isEmpty(name) && TextUtils.isEmpty(vodId)) return;

        History h = new History();
        h.setCid(VodConfig.getCid());
        h.setKey(siteKey + AppDatabase.SYMBOL + vodId + AppDatabase.SYMBOL + VodConfig.getCid());
        h.setVodName(name);
        h.setVodPic(opt(p, "pic"));
        h.setVodFlag(opt(p, "flag"));
        h.setVodRemarks(opt(p, "episodeRemarks"));
        h.setPosition(position(p));
        h.setCreateTime(System.currentTimeMillis());

        Intent intent = new Intent();
        intent.setClassName(App.get(), "com.fongmi.android.tv.ui.activity.VideoActivity");
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        intent.putExtra("collect", false);
        intent.putExtra("cast", false);
        intent.putExtra("aggregate_by_name", name);
        intent.putExtra("name", name);
        intent.putExtra("key", siteKey);
        intent.putExtra("id", vodId);
        intent.putExtra("mark", opt(p, "episodeRemarks"));
        intent.putExtra("history", h.toString());
        String pic = ImgUtil.cache(opt(p, "pic"));
        if (!TextUtils.isEmpty(pic)) intent.putExtra("pic", pic);
        try {
            App.get().startActivity(intent);
        } catch (Exception ignored) {
        }
    }

    private static String opt(JsonObject p, String key) {
        try {
            return p.has(key) && !p.get(key).isJsonNull() ? p.get(key).getAsString() : "";
        } catch (Exception e) {
            return "";
        }
    }

    private static long position(JsonObject p) {
        try {
            return p.has("position") && !p.get("position").isJsonNull()
                    ? Math.max(0, p.get("position").getAsLong()) : 0;
        } catch (Exception e) {
            return 0;
        }
    }
}
