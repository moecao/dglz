package com.fongmi.android.tv.sync;

import android.app.Activity;

import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.db.AppDatabase;

/**
 * 手机端封面卡片右上角的投屏入口：不进详情页，直接把影片推到其它设备从第一集开始播放。
 */
public final class MobileCast {

    public static void show(Activity activity, Vod item) {
        if (activity == null || item == null) return;
        History history = new History();
        history.setCid(VodConfig.getCid());
        history.setKey(item.getSiteKey() + AppDatabase.SYMBOL + item.getId() + AppDatabase.SYMBOL + VodConfig.getCid());
        history.setVodName(item.getName());
        history.setVodPic(item.getPic());
        history.setPosition(0);
        RemoteDeviceDialog.show(activity, history, 0);
    }
}
