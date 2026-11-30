package com.siyecao.tv;

import android.os.Bundle;
import android.os.PowerManager;
import android.content.Context;
import android.view.WindowManager;

import com.siyecao.tv.BuildConfig;

/** Android 主 Activity：承载 Tauri WebView，提供播放防息屏 WakeLock。 */
public class MainActivity extends app.tauri.app.TauriActivity {
    static {
        if (BuildConfig.DEBUG) {
            System.loadLibrary("siyecao_tv_lib");
        }
    }

    private PowerManager.WakeLock wakeLock = null;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    /** 播放开始时调用，防止系统息屏/休眠（由 Rust power.rs 播放状态触发）。 */
    public void acquireWakeLock() {
        if (wakeLock == null) {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            wakeLock = pm.newWakeLock(PowerManager.SCREEN_DIM_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP,
                    "siyecao:playback");
        }
        if (!wakeLock.isHeld()) wakeLock.acquire(8 * 60 * 60 * 1000L);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    /** 播放结束时释放。 */
    public void releaseWakeLock() {
        if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    @Override
    protected void onDestroy() {
        if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        super.onDestroy();
    }
}
