package com.fongmi.android.tv.receiver;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

import com.fongmi.android.tv.setting.Setting;
import com.fongmi.android.tv.ui.activity.HomeActivity;

public class BootReceiver extends BroadcastReceiver {

    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null || !isBootAction(intent.getAction())) return;
        // 旧版本开机用前台服务做“静默待机”，Android 15+ 从 BOOT_COMPLETED 启动
        // mediaPlayback 前台服务会直接抛异常，导致电视停在黑屏错误页。
        // 现在：关闭时不启动任何进程，完全不干扰电视进入系统主页；
        // 开启时直接打开完整首页（没有后台弹出界面权限时系统会忽略，也不会崩溃）。
        if (Setting.isStandby()) startHome(context);
    }

    private boolean isBootAction(String action) {
        return Intent.ACTION_BOOT_COMPLETED.equals(action) || "android.intent.action.QUICKBOOT_POWERON".equals(action);
    }

    private void startHome(Context context) {
        try {
            context.startActivity(new Intent(context, HomeActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        } catch (Throwable ignored) {
        }
    }
}
