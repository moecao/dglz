package com.fongmi.android.tv.api.config;

import android.text.TextUtils;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.R;
import com.fongmi.android.tv.api.BuiltinConfig;
import com.fongmi.android.tv.bean.Config;
import com.fongmi.android.tv.event.ConfigEvent;
import com.fongmi.android.tv.impl.Callback;
import com.fongmi.android.tv.server.Server;
import com.fongmi.android.tv.utils.Notify;
import com.fongmi.android.tv.utils.UrlUtil;
import com.github.catvod.bean.Header;
import com.github.catvod.bean.Proxy;
import com.github.catvod.net.OkHttp;
import com.github.catvod.utils.Json;
import com.github.catvod.utils.Task;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.io.InterruptedIOException;
import java.net.SocketTimeoutException;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.CancellationException;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicInteger;

abstract class BaseConfig {

    public static final int VOD = 0;
    public static final int LIVE = 1;
    public static final int WALL = 2;

    private final AtomicInteger taskId = new AtomicInteger(0);
    private final Object loadLock = new Object();

    protected boolean sync;
    protected volatile Config config;
    private volatile Future<?> future;

    protected abstract String getTag();

    protected abstract Config defaultConfig();

    protected abstract void load(Config config) throws Throwable;

    protected abstract boolean isLoaded();

    /**
     * 所有内置源都失败时，尝试使用上次成功缓存的配置（离线兜底）。
     */
    protected boolean loadCache() throws Throwable {
        return false;
    }

    protected void cancelLoad() {
    }

    public synchronized void ensureLoaded() {
        try {
            if (isLoaded()) return;
            if (config == null) config = defaultConfig();
            Server.get().start();
            load(config);
        } catch (Throwable e) {
            e.printStackTrace();
        }
    }

    protected void postEvent() {
        ConfigEvent.common();
    }

    public boolean needSync(String url) {
        Config selected = getConfig();
        return sync || selected.isEmpty() || url.equals(selected.getUrl());
    }

    public Config getConfig() {
        return config == null ? defaultConfig() : config;
    }

    protected void setHeaders(List<Header> headers) {
        OkHttp.responseInterceptor().addAll(headers);
    }

    protected void setProxy(List<Proxy> proxy) {
        OkHttp.selector().addAll(proxy);
    }

    protected void setHosts(List<String> hosts) {
        OkHttp.dns().addAll(hosts);
    }

    public void load(Callback callback) {
        synchronized (loadLock) {
            int id = taskId.incrementAndGet();
            if (future != null && !future.isDone()) {
                cancelLoad();
                future.cancel(true);
            }
            future = Task.submit(() -> loadConfig(id, config, callback));
        }
        callback.start();
    }

    public void cancel() {
        synchronized (loadLock) {
            taskId.incrementAndGet();
            cancelLoad();
            OkHttp.cancel(getTag());
            if (future != null && !future.isDone()) future.cancel(true);
        }
    }

    protected void loadConfig(int id, Config config, Callback callback) {
        Config origin = config;
        Config current = config;
        Set<String> tried = new HashSet<>();
        while (true) {
            try {
                Server.get().start();
                OkHttp.cancel(getTag());
                load(current);
                if (taskId.get() != id) return;
                // 加载成功后才采用该源，并记录内置源以便下次优先使用
                this.config = current;
                if (BuiltinConfig.isBuiltin(current.getUrl())) {
                    if (getType() == LIVE) BuiltinConfig.rememberLiveSuccess(current.getUrl());
                    else BuiltinConfig.rememberSuccess(current.getUrl());
                }
                completeLoad(id, current, callback);
                break;
            } catch (Throwable e) {
                if (isCanceled(e)) return;
                e.printStackTrace();
                if (taskId.get() != id) return;
                tried.add(current.getUrl());
                // 自动切换只发生在内置源之间：用户自填源失败时不能用内置源覆盖当前配置
                boolean switchable = BuiltinConfig.isBuiltin(current.getUrl());
                String nextUrl = switchable ? nextBuiltin(tried) : null;
                if (!TextUtils.isEmpty(nextUrl)) {
                    App.post(() -> Notify.show("当前配置源加载失败，正在尝试备用配置源…"));
                    // 轮询期间不写入持久化配置，全部失败后恢复原配置
                    current = Config.find(nextUrl, getType());
                    continue;
                }
                // 所有内置源均失败：先尝试 GitHub 自动发现新配置源
                if (getType() == VOD) {
                    try {
                        App.post(() -> Notify.show("所有内置源已失效，正在从 GitHub 搜索新配置源…"));
                        String discoveredUrl = BuiltinConfig.discoverFromGitHub();
                        if (!TextUtils.isEmpty(discoveredUrl)) {
                            App.post(() -> Notify.show("GitHub 自动发现新配置源，正在加载…"));
                            current = Config.find(discoveredUrl, getType());
                            continue;
                        }
                    } catch (Throwable ignored) {
                    }
                }
                // 优先使用上次成功的缓存内容
                try {
                    if (loadCache()) {
                        if (taskId.get() != id) return;
                        this.config = origin;
                        completeLoad(id, origin, callback);
                        break;
                    }
                } catch (Throwable ignored) {
                }
                // 全部失败：恢复原配置并重置首选记录
                this.config = origin;
                if (getType() == LIVE) BuiltinConfig.resetPreferredLive();
                else BuiltinConfig.resetPreferred();
                final Config failed = current;
                App.post(() -> {
                    if (taskId.get() == id) callback.error(TextUtils.isEmpty(failed.getUrl()) ? "" : Notify.getError(R.string.error_config_get, e));
                });
                break;
            }
        }
        if (taskId.get() == id) postEvent();
    }

    /**
     * 从上次成功的内置源开始环形遍历，返回本次会话尚未尝试过的地址。
     */
    private String nextBuiltin(Set<String> tried) {
        List<String> urls = getType() == LIVE ? BuiltinConfig.liveUrls() : BuiltinConfig.vodUrls();
        if (!urls.isEmpty()) {
            String preferred = getType() == LIVE ? BuiltinConfig.getPreferredLive() : BuiltinConfig.getPreferred();
            int start = Math.max(urls.indexOf(preferred), 0);
            for (int i = 0; i < urls.size(); i++) {
                String url = urls.get((start + i) % urls.size());
                if (!tried.contains(url)) return url;
            }
        }
        return null;
    }

    /**
     * 由子类返回当前配置类型（VOD / LIVE / WALL），用于选择对应的内置源列表。
     */
    protected int getType() {
        return VOD;
    }

    private void completeLoad(int id, Config config, Callback callback) {
        if (config.equals(this.config)) config.update();
        String notice = config.getNotice();
        App.post(() -> {
            if (taskId.get() != id) return;
            Notify.show(notice);
            callback.success();
        });
    }

    protected boolean isCanceled(Throwable e) {
        if (Thread.currentThread().isInterrupted()) return true;
        boolean canceled = false;
        boolean timedOut = false;
        for (Throwable current = e; current != null; current = current.getCause()) {
            if (current instanceof InterruptedException || current instanceof CancellationException) return true;
            canceled |= current instanceof InterruptedIOException || "Canceled".equals(current.getMessage());
            timedOut |= current instanceof SocketTimeoutException;
        }
        return canceled && !timedOut;
    }

    protected JsonArray fetchArray(JsonObject object, String key) {
        if (!object.has(key)) return new JsonArray();
        JsonElement element = object.get(key);
        if (element.isJsonObject()) return new JsonArray();
        if (element.isJsonPrimitive()) element = fetch(element.getAsString());
        JsonArray result = new JsonArray();
        for (JsonElement item : element.getAsJsonArray()) {
            if (item.isJsonPrimitive()) result.addAll(fetch(item.getAsString()));
            else if (item.isJsonObject()) result.add(item);
        }
        return result;
    }

    private JsonArray fetch(String url) {
        try {
            JsonElement parsed = Json.parse(OkHttp.string(UrlUtil.convert(url)));
            return parsed.isJsonArray() ? parsed.getAsJsonArray() : new JsonArray();
        } catch (Exception e) {
            return new JsonArray();
        }
    }
}
