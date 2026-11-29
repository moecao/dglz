package com.fongmi.android.tv.utils;

import android.net.TrafficStats;
import android.view.View;
import android.widget.TextView;

import com.fongmi.android.tv.App;

import java.text.DecimalFormat;

public class Traffic {

    private static final DecimalFormat format = new DecimalFormat("#.0");
    private static final int UID = App.get().getApplicationInfo().uid;
    private static final String UNIT_KB = " KB/s";
    private static final String UNIT_MB = " MB/s";

    private static long lastTotalRxBytes;
    private static long lastTimeStamp;

    public static void setSpeed(TextView view) {
        if (TrafficStats.getUidRxBytes(UID) == TrafficStats.UNSUPPORTED) return;
        view.setVisibility(View.VISIBLE);
        view.setText(getSpeed());
    }

    private static String getSpeed() {
        long nowTimeStamp = System.currentTimeMillis();
        long nowTotalRxBytes = TrafficStats.getUidRxBytes(UID) / 1024;
        long speed = (nowTotalRxBytes - lastTotalRxBytes) * 1000 / Math.max(nowTimeStamp - lastTimeStamp, 1);
        lastTimeStamp = nowTimeStamp;
        lastTotalRxBytes = nowTotalRxBytes;
        return speed < 1000 ? speed + UNIT_KB : format.format(speed / 1024f) + UNIT_MB;
    }

    public static void reset() {
        lastTotalRxBytes = 0;
        lastTimeStamp = 0;
        sampleAt = 0;
        sampleBytes = 0;
        lastKbps = 0;
    }

    private static long sampleAt;
    private static long sampleBytes;
    private static long lastKbps;

    /**
     * 最近一次采样窗口（≥0.5 秒）内的下载速度，单位 KB/s；无法统计时返回 -1。
     * 用于判断「线路虽慢但确实在下载」，这类线路应多等一会再切。
     */
    public static long currentKbps() {
        long total = TrafficStats.getUidRxBytes(UID);
        if (total == TrafficStats.UNSUPPORTED) return -1;
        long now = android.os.SystemClock.elapsedRealtime();
        long bytes = total / 1024;
        if (sampleAt == 0) {
            sampleAt = now;
            sampleBytes = bytes;
            return -1;
        }
        long dt = now - sampleAt;
        if (dt < 500) return lastKbps;
        lastKbps = Math.max(0, (bytes - sampleBytes) * 1000 / Math.max(dt, 1));
        sampleAt = now;
        sampleBytes = bytes;
        return lastKbps;
    }
}
