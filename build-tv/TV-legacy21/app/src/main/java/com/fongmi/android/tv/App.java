package com.fongmi.android.tv;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.Application;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.util.Log;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;
import androidx.core.os.HandlerCompat;
import androidx.media3.mpvplayer.MpvLibrary;

import com.fongmi.android.tv.player.mpv.MpvUtil;
import com.fongmi.android.tv.receiver.RuntimeReceiver;
import com.fongmi.android.tv.setting.DanmakuSetting;
import com.fongmi.android.tv.sync.RemotePlayback;
import com.fongmi.android.tv.sync.SyncManager;
import com.fongmi.android.tv.ui.activity.LockActivity;
import com.fongmi.android.tv.ui.dialog.SpiderDialog;
import com.fongmi.android.tv.utils.Notify;
import com.fongmi.android.tv.utils.RuntimeInstaller;
import com.fongmi.hook.Hook;
import com.github.catvod.Runtime;
import com.github.catvod.utils.RuntimeModule;
import com.google.gson.Gson;

import java.io.IOException;
import java.util.concurrent.CancellationException;

public class App extends Application implements Application.ActivityLifecycleCallbacks {

    private static volatile App instance;

    private final Handler handler;
    private final Gson gson;
    private final long time;

    private volatile Activity activity;
    private Hook hook;

    public App() {
        instance = this;
        gson = new Gson();
        time = System.currentTimeMillis();
        handler = HandlerCompat.createAsync(Looper.getMainLooper());
    }

    public static App get() {
        return instance;
    }

    public static Gson gson() {
        return get().gson;
    }

    public static long time() {
        return get().time;
    }

    public static Activity activity() {
        return get().activity;
    }

    public static void post(Runnable runnable) {
        get().handler.post(runnable);
    }

    public static void post(Runnable runnable, long delayMillis) {
        get().handler.removeCallbacks(runnable);
        if (delayMillis >= 0) get().handler.postDelayed(runnable, delayMillis);
    }

    public static void removeCallbacks(Runnable runnable) {
        get().handler.removeCallbacks(runnable);
    }

    public static void removeCallbacks(Runnable... runnable) {
        for (Runnable r : runnable) get().handler.removeCallbacks(r);
    }

    public void setHook(Hook hook) {
        this.hook = hook;
    }

    @Override
    protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        Runtime.set(base);
        Runtime.setActivity(App::activity);
        Runtime.setToast(text -> App.post(() -> Notify.show(text)));
        Runtime.setDialog(SpiderDialog::show);
    }

    @Override
    public void onCreate() {
        super.onCreate();
        installBackgroundCrashGuard();
        initRuntime();
        DanmakuSetting.migrateDefaults();
        Notify.createChannel();
        registerActivityLifecycleCallbacks(this);
        com.fongmi.android.tv.sync.SyncManager.checkAppEnabled();
        com.fongmi.android.tv.sync.SyncManager.startWatchdog();
        com.fongmi.android.tv.sync.SyncManager.startAutoSync();
    }

    /**
     * 后台线程因“任务被取消”抛出的 InterruptedException / CancellationException
     * 不应让整个进程崩溃。只拦截这类明确属于取消的异常，其余异常仍交给原有崩溃处理器，
     * 保留真实崩溃的上报。
     */
    private void installBackgroundCrashGuard() {
        Thread.UncaughtExceptionHandler original = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((thread, throwable) -> {
            if (thread != Looper.getMainLooper().getThread() && isCancellationThrowable(throwable)) {
                Log.w("CrashGuard", "swallowed background cancellation on " + thread.getName(), throwable);
                return;
            }
            // 第三方动图/图片库在回收后仍会回调绘制，抛出 Bitmap.isRecycled() 空指针，
            // 与业务无关但会导致整页崩溃，这里兜底拦截，避免用户看到崩溃页。
            if (isBitmapRecycledNpe(throwable)) {
                Log.w("CrashGuard", "swallowed bitmap recycled NPE on " + thread.getName());
                return;
            }
            if (original != null) original.uncaughtException(thread, throwable);
        });
    }

    private static boolean isBitmapRecycledNpe(Throwable t) {
        if (!(t instanceof NullPointerException)) return false;
        String message = t.getMessage();
        return message != null && message.contains("android.graphics.Bitmap.isRecycled");
    }

    private static boolean isCancellationThrowable(Throwable t) {
        while (t != null) {
            if (t instanceof InterruptedException || t instanceof CancellationException) return true;
            t = t.getCause();
        }
        return false;
    }

    private void initRuntime() {
        MpvLibrary.setLibraryLoader(MpvUtil::loadRuntime);
        RuntimeModule.refresh();
        cleanRuntime();
        RuntimeReceiver.register(this);
    }

    private void cleanRuntime() {
        if (!isMainProcess()) return;
        for (RuntimeModule module : RuntimeModule.values()) if (module != RuntimeModule.NODEJS) cleanRuntime(module);
    }

    private void cleanRuntime(RuntimeModule module) {
        try {
            module.clean();
        } catch (IOException e) {
            Log.w("RuntimeModule", "Unable to clean runtime cache", e);
        }
    }

    private boolean isMainProcess() {
        String name = getBaseContext().getPackageName();
        if (Build.VERSION.SDK_INT >= 28) return name.equals(Application.getProcessName());
        // API 22 及以下没有 Context.getSystemService(Class)，必须用字符串方式获取
        ActivityManager manager = (ActivityManager) getSystemService(ACTIVITY_SERVICE);
        var processes = manager == null ? null : manager.getRunningAppProcesses();
        if (processes != null) for (var process : processes) if (process.pid == Process.myPid()) return name.equals(process.processName);
        return false;
    }

    @Override
    public PackageManager getPackageManager() {
        return hook != null ? hook : getBaseContext().getPackageManager();
    }

    @Override
    public String getPackageName() {
        return hook != null ? hook.getPackageName() : getBaseContext().getPackageName();
    }

    @Override
    public void onActivityResumed(@NonNull Activity activity) {
        if (activity != activity()) this.activity = activity;
        RuntimeModule.refresh();
        RuntimeInstaller.resumeUpdate(activity);
        Updater.get().notifyModules();
        // 已关停时，任何界面回到前台都会立刻被锁定页接管
        if (SyncManager.isAppDisabled() && !(activity instanceof LockActivity)) SyncManager.lockApp();
        // 回到 App 立即拉一次云端记录，不必等定时轮询
        SyncManager.syncNow();
        // 补发后台期间收到的跨端播放指令
        RemotePlayback.deliverPending();
    }

    @Override
    public void onActivityPaused(@NonNull Activity activity) {
        if (activity == activity()) this.activity = null;
    }

    @Override
    public void onActivityCreated(@NonNull Activity activity, @Nullable Bundle savedInstanceState) {
    }

    @Override
    public void onActivityDestroyed(@NonNull Activity activity) {
    }

    @Override
    public void onActivitySaveInstanceState(@NonNull Activity activity, @NonNull Bundle outState) {
    }

    @Override
    public void onActivityStarted(@NonNull Activity activity) {
    }

    @Override
    public void onActivityStopped(@NonNull Activity activity) {
    }
}
