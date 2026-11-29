package com.fongmi.android.tv.playback.vod;

import androidx.media3.common.MediaMetadata;

import com.fongmi.android.tv.utils.Notify;
import com.fongmi.android.tv.api.DanmakuApi;
import com.fongmi.android.tv.bean.Danmaku;
import com.fongmi.android.tv.bean.Episode;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.player.media.MediaItemFactory;
import com.fongmi.android.tv.setting.DanmakuSetting;
import com.github.catvod.crawler.SpiderDebug;

import java.util.Objects;
import java.util.function.Consumer;

public final class VodPlaybackMedia {

    public static MediaMetadata metadata(History history, Episode episode) {
        // 记录可能还没建立（例如从聚合/继续观看直接起播），这里必须空安全
        String title = history == null ? "" : Objects.toString(history.getVodName(), "");
        String name = episode == null ? "" : Objects.toString(episode.getName(), "");
        if (name.equals(title)) name = "";
        return MediaItemFactory.buildMetadata(title, name, history == null ? "" : history.getVodPic());
    }

    public static void searchDanmaku(Result result, History history, Episode episode, Consumer<Danmaku> set, Consumer<Danmaku> add) {
        if (!DanmakuApi.canSearch()) {
            SpiderDebug.log("danmaku", "skip search: load/auto disabled");
            com.fongmi.android.tv.App.post(() -> Notify.show("弹幕：自动加载已关闭"));
            return;
        }
        if (history == null || episode == null) {
            useSiteDanmaku(result, set);
            return;
        }
        String name = history.getVodName();
        String ep = episode.getName();
        DanmakuApi.search(name, ep, items -> {
            if (items.isEmpty()) {
                SpiderDebug.log("danmaku", "search empty: %s %s", name, ep);
                useSiteDanmaku(result, set);
            } else {
                SpiderDebug.log("danmaku", "search hit(%d): %s -> %s", items.size(), name, items.get(0).getName());
                com.fongmi.android.tv.App.post(() -> Notify.show("弹幕：匹配《" + items.get(0).getName() + "》"));
                apply(items.get(0), result, set, add);
            }
        }, e -> {
            SpiderDebug.log("danmaku", "search error: %s", e.getMessage());
            useSiteDanmaku(result, set);
        });
    }

    private static void apply(Danmaku danmaku, Result result, Consumer<Danmaku> set, Consumer<Danmaku> add) {
        if (DanmakuSetting.isSpiderFirst() && !result.getDanmaku().isEmpty()) add.accept(danmaku);
        else set.accept(danmaku);
    }

    /** 搜索失败时回退到站点自带弹幕，避免完全没有弹幕。 */
    private static void useSiteDanmaku(Result result, Consumer<Danmaku> set) {
        if (result.getDanmaku().isEmpty()) {
            SpiderDebug.log("danmaku", "no site danmaku either");
            com.fongmi.android.tv.App.post(() -> Notify.show("弹幕：未匹配到"));
            return;
        }
        SpiderDebug.log("danmaku", "use site danmaku: %s", result.getDanmaku().get(0).getName());
        set.accept(result.getDanmaku().get(0));
    }
}
