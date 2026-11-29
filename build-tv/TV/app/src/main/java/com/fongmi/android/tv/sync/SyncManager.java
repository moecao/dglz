package com.fongmi.android.tv.sync;

import android.app.Activity;
import android.content.Intent;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.TextUtils;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.bean.Keep;
import com.fongmi.android.tv.db.AppDatabase;
import com.fongmi.android.tv.event.RefreshEvent;
import com.fongmi.android.tv.ui.activity.LockActivity;
import com.github.catvod.net.OkHttp;
import com.github.catvod.utils.Json;
import com.github.catvod.utils.Prefers;
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

import okhttp3.MediaType;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;

/**
 * 播放记录多端同步（全自动）
 * 后端: 自建 Go 同步服务（路由器）
 * 有新记录自动上传；其它设备定时自动拉取合并
 */
public class SyncManager {

    private static final String BASE_URL = "http://xushunyang.dynv6.net:1986";
    private static final MediaType JSON = MediaType.get("application/json; charset=utf-8");

    private static final String PREF_USERNAME = "sync_username";
    private static final String PREF_TOKEN = "sync_token";
    private static final String PREF_ENABLED = "sync_enabled";
    private static final String PREF_STATUS = "sync_status";
    private static final String PREF_USER_COUNT = "sync_user_count";
    private static final String PREF_USER_NO = "sync_user_no";
    private static final String PREF_APP_DISABLED = "sync_app_disabled";
    private static final String PREF_DEVICE_ID = "sync_device_id";
    private static final String PREF_DEVICE_NAME = "sync_device_name";

    /** 跨端设备心跳间隔：2 秒；服务端 60 秒内有心跳视为在线 */
    private static final long DEVICE_INTERVAL = 2_000;

    private static final long UPLOAD_DELAY = 1_500;
    /** 定时同步间隔：约一分钟拉取一次全量记录 */
    private static final long POLL_INTERVAL = 60_000;
    private static final long SYNC_THROTTLE = 3_000;
    private static final long HEALTH_INTERVAL = 30_000;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static boolean loopStarted = false;
    private static boolean watchdogStarted = false;
    private static long lastLockAt = 0;

    /** 服务端关停状态查询回调：null 表示无法连接服务器（状态未知） */
    public interface HealthCallback {

        void onResult(Boolean enabled);
    }

    /** 待上传的增量变更队列（每条是一条 upsert 或删除墓碑） */
    private static final List<JsonObject> pendingUploads = new ArrayList<>();
    private static final Object UPLOAD_LOCK = new Object();

    private static final Runnable uploadRunnable = () -> new Thread(SyncManager::uploadNow).start();

    private static final java.util.concurrent.atomic.AtomicBoolean PULLING = new java.util.concurrent.atomic.AtomicBoolean();

    // 跨端投屏：设备身份、正在播放状态、监听回调
    private static boolean deviceLoopStarted = false;
    private static volatile JsonObject playingState = null;

    public interface DevicesCallback {

        void onResult(List<JsonObject> devices, String error);
    }

    public interface SendCallback {

        void onResult(boolean success, String error);
    }

    /** 同一时刻只允许一个拉取线程，网络慢时不会越积越多 */
    private static void pullAsync() {
        if (!isEnabled() || !PULLING.compareAndSet(false, true)) return;
        new Thread(() -> {
            try {
                pullNow();
            } finally {
                PULLING.set(false);
            }
        }).start();
    }

    private static final Runnable pollRunnable = new Runnable() {
        @Override
        public void run() {
            pullAsync();
            MAIN.postDelayed(this, POLL_INTERVAL);
        }
    };

    public static boolean isEnabled() {
        return Prefers.getBoolean(PREF_ENABLED, false) && !TextUtils.isEmpty(getToken());
    }

    /** App 是否已被服务端紧急关停（持久化，重启后仍然生效） */
    public static boolean isAppDisabled() {
        return Prefers.getBoolean(PREF_APP_DISABLED, false);
    }

    /** 查询服务端 /health：true=可用，false=已关停，null=无法连接 */
    public static void checkHealthNow(HealthCallback callback) {
        new Thread(() -> {
            Boolean enabled = null;
            try {
                JsonObject json = Json.parse(get(BASE_URL + "/health")).getAsJsonObject();
                if (json.has("app_enabled")) enabled = json.get("app_enabled").getAsBoolean();
            } catch (Exception ignored) {
            }
            Boolean result = enabled;
            if (callback != null) MAIN.post(() -> callback.onResult(result));
        }).start();
    }

    /** 检查服务端开关并同步本地锁定状态（启动、定时、收到 service_disabled 时调用） */
    public static void checkAppEnabled() {
        checkHealthNow(enabled -> {
            if (enabled == null) return;
            if (enabled) unlockApp();
            else lockApp();
        });
    }

    /** 每 30 秒检查一次服务端开关：运行中被关停会自动锁屏，恢复后自动解锁 */
    public static void startWatchdog() {
        if (watchdogStarted) return;
        watchdogStarted = true;
        MAIN.postDelayed(watchdogRunnable, HEALTH_INTERVAL);
    }

    private static final Runnable watchdogRunnable = new Runnable() {
        @Override
        public void run() {
            checkAppEnabled();
            MAIN.postDelayed(this, HEALTH_INTERVAL);
        }
    };

    /** 锁定 App：置位标记并拉起全屏锁定页 */
    public static void lockApp() {
        Prefers.put(PREF_APP_DISABLED, true);
        App.post(() -> {
            Activity activity = App.activity();
            if (activity == null || activity instanceof LockActivity) return;
            // 防止定时检查与生命周期回调重复拉起锁定页
            if (System.currentTimeMillis() - lastLockAt < 2_000) return;
            lastLockAt = System.currentTimeMillis();
            Intent intent = new Intent(App.get(), LockActivity.class);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
            App.get().startActivity(intent);
        });
    }

    /** 解除锁定：清除标记（锁定页会自行关闭） */
    public static void unlockApp() {
        if (!isAppDisabled()) return;
        Prefers.put(PREF_APP_DISABLED, false);
    }

    public static String getUsername() {
        return Prefers.getString(PREF_USERNAME);
    }

    public static String getToken() {
        return Prefers.getString(PREF_TOKEN);
    }

    public static String getStatus() {
        return Prefers.getString(PREF_STATUS);
    }

    /** 云端注册用户总量 */
    public static int getUserCount() {
        return Prefers.getInt(PREF_USER_COUNT);
    }

    /** 当前账号是第几位注册用户（0 表示未知） */
    public static int getUserNo() {
        return Prefers.getInt(PREF_USER_NO);
    }

    /** 设置页展示文案：用户名 · 第N位 · 共X人 */
    public static String getLabel() {
        if (!isEnabled()) return "未登录";
        StringBuilder sb = new StringBuilder(getUsername());
        int no = getUserNo();
        int count = getUserCount();
        if (no > 0) sb.append(" · 第").append(no).append("位");
        if (count > 0) sb.append(" · 共").append(count).append("人");
        return sb.toString();
    }

    private static void saveStats(JsonObject json) {
        if (json.has("userCount")) Prefers.put(PREF_USER_COUNT, json.get("userCount").getAsInt());
        if (json.has("userNo")) Prefers.put(PREF_USER_NO, json.get("userNo").getAsInt());
    }

    /** 刷新注册用户量（不需要登录），完成后可回调到主线程 */
    public static void refreshStats() {
        refreshStats(null);
    }

    public static void refreshStats(Runnable done) {
        new Thread(() -> {
            try {
                JsonObject json = Json.parse(get(BASE_URL + "/stats")).getAsJsonObject();
                if (ok(json)) saveStats(json);
            } catch (Exception ignored) {
            }
            if (done != null) MAIN.post(done);
        }).start();
    }

    private static void setStatus(String status) {
        Prefers.put(PREF_STATUS, status);
    }

    private static void save(String username, String token) {
        Prefers.put(PREF_USERNAME, username);
        Prefers.put(PREF_TOKEN, token);
        Prefers.put(PREF_ENABLED, true);
    }

    public static void clear() {
        Prefers.put(PREF_USERNAME, "");
        Prefers.put(PREF_TOKEN, "");
        Prefers.put(PREF_ENABLED, false);
        Prefers.put(PREF_STATUS, "");
        Prefers.put(PREF_USER_NO, 0);
        playingState = null;
    }

    // MARK: 跨端设备与投屏

    /** 本机设备标识：首次生成后持久化，保证设备列表里同一台设备只有一项 */
    public static synchronized String deviceId() {
        String id = Prefers.getString(PREF_DEVICE_ID);
        if (TextUtils.isEmpty(id)) {
            id = java.util.UUID.randomUUID().toString();
            Prefers.put(PREF_DEVICE_ID, id);
        }
        return id;
    }

    public static String deviceName() {
        String name = Prefers.getString(PREF_DEVICE_NAME);
        if (TextUtils.isEmpty(name)) {
            name = android.os.Build.MODEL == null ? "Android" : android.os.Build.MODEL;
        }
        return name;
    }

    public static void setDeviceName(String name) {
        if (!TextUtils.isEmpty(name)) Prefers.put(PREF_DEVICE_NAME, name);
    }

    /** TV / 手机共用一份代码，用设备特性区分类型，服务端和详情页据此显示图标 */
    public static String deviceType() {
        try {
            android.content.pm.PackageManager pm = App.get().getPackageManager();
            if (pm.hasSystemFeature(android.content.pm.PackageManager.FEATURE_LEANBACK)
                    || pm.hasSystemFeature(android.content.pm.PackageManager.FEATURE_TELEVISION)
                    || pm.hasSystemFeature("android.hardware.type.television")) {
                return "tv";
            }
        } catch (Exception ignored) {
        }
        return "phone";
    }

    /** 播放器把当前影片/集/进度上报给心跳，其它端会显示“正在播放” */
    public static void setPlaying(String name, String episode, long positionMs) {
        if (TextUtils.isEmpty(name) && TextUtils.isEmpty(episode)) {
            playingState = null;
            return;
        }
        JsonObject p = new JsonObject();
        p.addProperty("name", name == null ? "" : name);
        p.addProperty("episode", episode == null ? "" : episode);
        p.addProperty("position", Math.max(0, positionMs));
        playingState = p;
    }

    private static final Runnable deviceRunnable = new Runnable() {
        @Override
        public void run() {
            new Thread(SyncManager::deviceHeartbeat).start();
            MAIN.postDelayed(this, DEVICE_INTERVAL);
        }
    };

    /** 登录成功 / App 启动时调用；与记录同步循环相互独立 */
    public static void startDeviceLoop() {
        if (!isEnabled() || deviceLoopStarted) return;
        deviceLoopStarted = true;
        MAIN.post(deviceRunnable);
    }

    private static void deviceHeartbeat() {
        if (!isEnabled()) return;
        try {
            JsonObject body = new JsonObject();
            body.addProperty("id", deviceId());
            body.addProperty("name", deviceName());
            body.addProperty("type", deviceType());
            JsonObject playing = playingState;
            if (playing != null) body.add("playing", playing);
            JsonObject json = Json.parse(postAuth(BASE_URL + "/device/heartbeat", body.toString())).getAsJsonObject();
            if (!ok(json) || !json.has("commands")) return;
            JsonArray commands = json.getAsJsonArray("commands");
            for (int i = 0; i < commands.size(); i++) {
                JsonObject cmd = commands.get(i).getAsJsonObject();
                if (!cmd.has("id") || cmd.get("id").isJsonNull()) continue;
                String cmdId = cmd.get("id").getAsString();
                JsonObject payload = cmd.has("payload") && !cmd.get("payload").isJsonNull()
                        ? cmd.getAsJsonObject("payload") : null;
                if (payload != null) App.post(() -> RemotePlayback.play(payload));
                ackPlay(cmdId);
            }
        } catch (Exception ignored) {
        }
    }

    private static void ackPlay(String id) {
        try {
            JsonObject body = new JsonObject();
            body.addProperty("id", id);
            postAuth(BASE_URL + "/play/ack", body.toString());
        } catch (Exception ignored) {
        }
    }

    /** 详情页弹窗：拉取同账号在线设备（服务端已过滤离线设备） */
    public static void listDevices(DevicesCallback callback) {
        if (callback == null) return;
        if (!isEnabled()) {
            MAIN.post(() -> callback.onResult(null, "请先登录账号"));
            return;
        }
        new Thread(() -> {
            List<JsonObject> devices = null;
            String error = null;
            try {
                JsonObject json = Json.parse(getAuth(BASE_URL + "/devices")).getAsJsonObject();
                if (ok(json) && json.has("devices")) {
                    devices = new ArrayList<>();
                    JsonArray arr = json.getAsJsonArray("devices");
                    for (int i = 0; i < arr.size(); i++) {
                        if (arr.get(i).isJsonObject()) devices.add(arr.get(i).getAsJsonObject());
                    }
                } else {
                    error = json.has("error") ? json.get("error").getAsString() : "获取设备失败";
                }
            } catch (Exception e) {
                error = "网络错误: " + e.getMessage();
            }
            final List<JsonObject> result = devices;
            final String err = error;
            MAIN.post(() -> callback.onResult(result, err));
        }).start();
    }

    /** 把当前影片/线路/集/进度发送给目标设备 */
    public static void sendPlay(String target, History h, SendCallback callback) {
        if (callback == null) return;
        if (!isEnabled()) {
            MAIN.post(() -> callback.onResult(false, "请先登录账号"));
            return;
        }
        if (TextUtils.isEmpty(target) || h == null) {
            MAIN.post(() -> callback.onResult(false, "参数不完整"));
            return;
        }
        JsonObject payload = toPlayPayload(h);
        new Thread(() -> {
            boolean success = false;
            String error = null;
            try {
                JsonObject body = new JsonObject();
                body.addProperty("target", target);
                body.add("payload", payload);
                JsonObject json = Json.parse(postAuth(BASE_URL + "/play", body.toString())).getAsJsonObject();
                success = ok(json);
                if (!success) error = json.has("error") ? json.get("error").getAsString() : "发送失败";
            } catch (Exception e) {
                error = "网络错误: " + e.getMessage();
            }
            final boolean okResult = success;
            final String err = error;
            MAIN.post(() -> callback.onResult(okResult, err));
        }).start();
    }

    private static JsonObject toPlayPayload(History h) {
        JsonObject p = new JsonObject();
        p.addProperty("name", h.getVodName());
        p.addProperty("pic", h.getVodPic());
        p.addProperty("siteKey", h.getSiteKey());
        p.addProperty("siteName", safeSiteName(h));
        p.addProperty("vodId", h.getVodId());
        p.addProperty("flag", h.getVodFlag());
        p.addProperty("episodeRemarks", h.getVodRemarks());
        // 接收端优先按集名匹配，集序号只作为兜底；这里拿不到当前 flag 的集列表，固定 0
        p.addProperty("episodeIndex", 0);
        p.addProperty("position", Math.max(0, h.getPosition()));
        return p;
    }

    // MARK: 账号

    public static String register(String username, String password) {
        try {
            JsonObject body = new JsonObject();
            body.addProperty("username", username);
            body.addProperty("password", password);
            JsonObject json = Json.parse(post(BASE_URL + "/register", body.toString())).getAsJsonObject();
            if (!ok(json)) return error(json, "注册失败");
            save(username, json.get("token").getAsString());
            saveStats(json);
            setStatus("已注册，正在自动同步");
            startAutoSync();
            return null;
        } catch (Exception e) {
            return "网络错误: " + e.getMessage();
        }
    }

    public static String login(String username, String password) {
        try {
            JsonObject body = new JsonObject();
            body.addProperty("username", username);
            body.addProperty("password", password);
            JsonObject json = Json.parse(post(BASE_URL + "/login", body.toString())).getAsJsonObject();
            if (!ok(json)) return error(json, "登录失败");
            save(username, json.get("token").getAsString());
            saveStats(json);
            setStatus("已登录，正在自动同步");
            startAutoSync();
            return null;
        } catch (Exception e) {
            return "网络错误: " + e.getMessage();
        }
    }

    // MARK: 自动同步

    /** 记录新增/更新时调用，延迟合并上传（只传这一条） */
    public static void scheduleUpload(History h) {
        if (!isEnabled() || h == null) return;
        enqueue(toRecord(h, false));
    }

    /** 记录删除时调用，上传删除墓碑，让其它设备同步删除 */
    public static void scheduleDelete(History h) {
        if (!isEnabled() || h == null) return;
        enqueue(toRecord(h, true));
    }

    /** 批量删除（清空全部历史）时调用 */
    public static void scheduleDeleteAll(List<History> items) {
        if (!isEnabled() || items == null || items.isEmpty()) return;
        synchronized (UPLOAD_LOCK) {
            for (History h : items) pendingUploads.add(toRecord(h, true));
        }
        MAIN.removeCallbacks(uploadRunnable);
        MAIN.postDelayed(uploadRunnable, UPLOAD_DELAY);
    }

    // MARK: 收藏同步
    // 收藏与播放记录共用同一个 /sync 通道：id 用 fav|片名归一化结果，记录内带 kind=favorite，
    // 各端读取时按标记分流，收藏不会混进播放记录列表。

    /** 片名归一化：与 mac 的 Aggregator.normalize、Windows 的 normalizeTitle 保持同一套规则 */
    static String favoriteKey(String name) {
        if (TextUtils.isEmpty(name)) return "";
        String t = name.toLowerCase(java.util.Locale.ROOT);
        t = t.replaceAll("[（(\\[【][^）)\\]】]*[）)\\]】]", "");
        t = t.replaceAll("[\\s\\p{Punct}。，、！？：；“”‘’（）《》【】·…—-]+", "");
        t = t.replaceAll("(第[0-9一二三四五六七八九十百千]+[集话期季]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)", "");
        return t.trim();
    }

    static String favoriteRecordId(String vodName) {
        String key = favoriteKey(vodName);
        return "fav|" + (key.isEmpty() ? String.valueOf(vodName) : key);
    }

    private static boolean isFavoriteRecord(JsonObject r) {
        if (r == null) return false;
        if (r.has("kind") && !r.get("kind").isJsonNull() && "favorite".equals(r.get("kind").getAsString())) return true;
        String id = r.has("id") && !r.get("id").isJsonNull() ? r.get("id").getAsString() : "";
        return id.startsWith("fav|");
    }

    /** 收藏新增/更新时调用 */
    public static void scheduleFavoriteUpload(Keep keep) {
        if (!isEnabled() || keep == null) return;
        enqueue(toFavoriteRecord(keep, false));
    }

    /** 取消收藏时调用，上传删除墓碑 */
    public static void scheduleFavoriteDelete(Keep keep) {
        if (!isEnabled() || keep == null) return;
        enqueue(toFavoriteRecord(keep, true));
    }

    /** 批量取消收藏（清空收藏/删配置）时调用 */
    public static void scheduleFavoriteDeletes(List<Keep> keeps) {
        if (!isEnabled() || keeps == null || keeps.isEmpty()) return;
        synchronized (UPLOAD_LOCK) {
            for (Keep k : keeps) pendingUploads.add(toFavoriteRecord(k, true));
        }
        MAIN.removeCallbacks(uploadRunnable);
        MAIN.postDelayed(uploadRunnable, UPLOAD_DELAY);
    }

    private static JsonObject toFavoriteRecord(Keep keep, boolean deleted) {
        JsonObject r = new JsonObject();
        r.addProperty("id", favoriteRecordId(keep.getVodName()));
        r.addProperty("kind", "favorite");
        r.addProperty("deleted", deleted);
        if (!deleted) {
            r.addProperty("name", keep.getVodName() == null ? "" : keep.getVodName());
            r.addProperty("pic", keep.getVodPic() == null ? "" : keep.getVodPic());
            r.addProperty("siteKey", keep.getSiteKey());
            r.addProperty("siteName", keep.getSiteName() == null ? "" : keep.getSiteName());
            r.addProperty("vodId", keep.getVodId());
        }
        long updatedAt = deleted || keep.getCreateTime() <= 0 ? System.currentTimeMillis() : keep.getCreateTime();
        r.addProperty("updatedAt", updatedAt);
        return r;
    }

    /** 登录/启动时把本地全量历史与收藏入队上传，保证登录前已有的数据也能同步上去 */
    public static void enqueueAllLocal() {
        if (!isEnabled()) return;
        new Thread(() -> {
            try {
                List<JsonObject> all = new ArrayList<>();
                for (History h : History.get()) all.add(toRecord(h, false));
                for (Keep k : Keep.getVod()) all.add(toFavoriteRecord(k, false));
                if (all.isEmpty()) return;
                synchronized (UPLOAD_LOCK) {
                    pendingUploads.addAll(all);
                }
                MAIN.removeCallbacks(uploadRunnable);
                MAIN.postDelayed(uploadRunnable, UPLOAD_DELAY);
            } catch (Exception ignored) {
            }
        }, "sync-enqueue-local").start();
    }

    private static void enqueue(JsonObject record) {
        synchronized (UPLOAD_LOCK) {
            pendingUploads.add(record);
        }
        MAIN.removeCallbacks(uploadRunnable);
        MAIN.postDelayed(uploadRunnable, UPLOAD_DELAY);
    }

    private static JsonObject toRecord(History h, boolean deleted) {
        JsonObject r = new JsonObject();
        r.addProperty("id", h.getSiteKey() + "|" + h.getVodId());
        r.addProperty("deleted", deleted);
        if (!deleted) {
            r.addProperty("name", h.getVodName());
            r.addProperty("pic", h.getVodPic());
            r.addProperty("siteKey", h.getSiteKey());
            r.addProperty("siteName", safeSiteName(h));
            r.addProperty("vodId", h.getVodId());
            r.addProperty("flag", h.getVodFlag());
            r.addProperty("position", h.getPosition());
            r.addProperty("duration", h.getDuration());
            // 集名（如"第11集"）：跨端/跨源匹配同一集的关键字段
            if (!TextUtils.isEmpty(h.getVodRemarks())) r.addProperty("episodeRemarks", h.getVodRemarks());
        }
        // 用实际播放时间作为版本号：多端合并时“最后播放”的记录才能排在最前
        long updatedAt = deleted || h.getCreateTime() <= 0 ? System.currentTimeMillis() : h.getCreateTime();
        r.addProperty("updatedAt", updatedAt);
        return r;
    }

    /** 从云端记录里取出 siteKey / vodId；删除墓碑只有 id 字段 */
    private static String[] splitId(JsonObject r) {
        if (r.has("siteKey") && r.has("vodId") && !r.get("siteKey").isJsonNull() && !r.get("vodId").isJsonNull()) {
            return new String[]{r.get("siteKey").getAsString(), r.get("vodId").getAsString()};
        }
        if (!r.has("id") || r.get("id").isJsonNull()) return null;
        String id = r.get("id").getAsString();
        int pos = id.indexOf('|');
        if (pos <= 0 || pos >= id.length() - 1) return null;
        return new String[]{id.substring(0, pos), id.substring(pos + 1)};
    }

    private static volatile long lastSyncAt;

    /** 回到前台/切页/暂停播放时主动同步一次（3 秒内不重复）：先补传本地变更，再拉全量 */
    public static void syncNow() {
        if (!isEnabled()) return;
        long now = SystemClock.elapsedRealtime();
        if (lastSyncAt > 0 && now - lastSyncAt < SYNC_THROTTLE) return;
        lastSyncAt = now;
        new Thread(SyncManager::uploadNow).start();
        pullAsync();
    }

    /** 登录成功 / App 启动时调用：先补传本地全量数据，再立即拉一次，之后定时轮询 */
    public static void startAutoSync() {
        if (!isEnabled()) return;
        enqueueAllLocal();
        syncNow();
        startDeviceLoop();
        if (loopStarted) return;
        loopStarted = true;
        MAIN.postDelayed(pollRunnable, POLL_INTERVAL);
    }

    private static void uploadNow() {
        if (!isEnabled()) return;
        List<JsonObject> batch;
        synchronized (UPLOAD_LOCK) {
            if (pendingUploads.isEmpty()) return;
            batch = new ArrayList<>(pendingUploads);
            pendingUploads.clear();
        }
        try {
            JsonObject body = new JsonObject();
            body.add("records", new JsonArray());
            for (JsonObject r : batch) body.getAsJsonArray("records").add(r);
            JsonObject json = Json.parse(postAuth(BASE_URL + "/sync", body.toString()))
                    .getAsJsonObject();
            if (!ok(json)) {
                // 上传失败：把这批重新塞回队头，下次重试
                synchronized (UPLOAD_LOCK) {
                    pendingUploads.addAll(0, batch);
                }
                setStatus(error(json, "上传失败"));
                return;
            }
            setStatus("已自动上传 " + batch.size() + " 条");
        } catch (Exception e) {
            synchronized (UPLOAD_LOCK) {
                pendingUploads.addAll(0, batch);
            }
            setStatus("上传失败: " + e.getMessage());
        }
    }

    private static void pullNow() {
        if (!isEnabled()) return;
        try {
            // 直接拉全量记录，不再走 since 增量：逻辑简单、不会因服务端版本号变化漏数据
            JsonObject json = Json.parse(getAuth(BASE_URL + "/sync")).getAsJsonObject();
            if (!ok(json)) {
                setStatus(error(json, "同步失败"));
                return;
            }
            if (!json.has("records")) return;
            JsonArray records = json.getAsJsonArray("records");
            List<History> local = History.get();
            Map<String, JsonObject> latest = new LinkedHashMap<>();
            List<JsonObject> favoriteRecords = new ArrayList<>();
            int merged = 0;

            // 1) 先执行云端删除墓碑；同一影片只保留 updatedAt 最新的一条
            for (int i = 0; i < records.size(); i++) {
                JsonObject r = records.get(i).getAsJsonObject();
                // 收藏记录走独立通道，不能按 siteKey|vodId 拆分
                if (isFavoriteRecord(r)) {
                    favoriteRecords.add(r);
                    continue;
                }
                // 删除墓碑只有 id/deleted/updatedAt 三个字段，必须用 id 拆分出站点与影片
                String[] key = splitId(r);
                if (key == null) continue;
                if (r.has("deleted") && r.get("deleted").getAsBoolean()) {
                    History found = findByKey(local, key[0], key[1]);
                    if (found == null) continue;
                    // 云端已删除，本地直接删（不再回调上传，避免循环）
                    AppDatabase.get().getHistoryDao().delete(found.getCid(), found.getKey());
                    local.remove(found);
                    merged++;
                    continue;
                }
                if (!r.has("name")) continue;
                String group = nameKey(r.get("name").getAsString());
                if (group.isEmpty()) continue;
                JsonObject prev = latest.get(group);
                if (prev == null || recordTime(r) > recordTime(prev)) latest.put(group, r);
            }

            // 2) 每个影片只应用最新的一条，同名的旧记录从本地清掉
            for (JsonObject r : latest.values()) {
                if (applyRecord(r, local)) merged++;
            }

            // 3) 兜底：本地同一影片也只保留最后播放的一条，避免继续观看出现重复卡片
            Map<String, History> kept = new LinkedHashMap<>();
            for (History item : local) {
                String group = nameKey(item.getVodName());
                if (group.isEmpty()) continue;
                History cur = kept.get(group);
                if (cur == null || item.getCreateTime() > cur.getCreateTime()) kept.put(group, item);
            }
            for (History item : new ArrayList<>(local)) {
                History cur = kept.get(nameKey(item.getVodName()));
                if (cur == null || cur.getKey().equals(item.getKey())) continue;
                AppDatabase.get().getHistoryDao().delete(item.getCid(), item.getKey());
                local.remove(item);
                merged++;
            }

            // 4) 收藏：同一 id 只取最新一条，再与本地收藏合并
            if (!favoriteRecords.isEmpty()) {
                Map<String, JsonObject> favLatest = new LinkedHashMap<>();
                for (JsonObject r : favoriteRecords) {
                    String id = r.has("id") && !r.get("id").isJsonNull() ? r.get("id").getAsString() : "";
                    if (id.isEmpty()) continue;
                    JsonObject prev = favLatest.get(id);
                    if (prev == null || recordTime(r) > recordTime(prev)) favLatest.put(id, r);
                }
                List<Keep> keeps = new ArrayList<>(Keep.getVod());
                int favMerged = 0;
                for (JsonObject r : favLatest.values()) {
                    if (applyFavorite(r, keeps)) favMerged++;
                }
                if (favMerged > 0) {
                    merged += favMerged;
                    App.post(RefreshEvent::keep);
                }
            }
            if (merged > 0) {
                setStatus("已同步 " + merged + " 条记录");
                // 合并成功后主动通知历史列表刷新，不用重启 App 才能看到新记录
                App.post(RefreshEvent::history);
            }
        } catch (Exception ignored) {
        }
    }

    /** 应用一条云端记录：直接写库，不触发上传，避免多端互相回传形成循环。 */
    private static boolean applyRecord(JsonObject r, List<History> local) {
        String[] key = splitId(r);
        if (key == null || !r.has("name")) return false;
        String siteKey = key[0];
        String vodId = key[1];
        long updatedAt = recordTime(r);
        String name = r.get("name").getAsString();
        String group = nameKey(name);
        String flag = r.has("flag") ? r.get("flag").getAsString() : "";
        String remarks = r.has("episodeRemarks") && !r.get("episodeRemarks").isJsonNull()
                ? r.get("episodeRemarks").getAsString() : "";
        long position = r.has("position") ? r.get("position").getAsLong() : 0;
        long duration = r.has("duration") ? r.get("duration").getAsLong() : 0;

        History found = findByKey(local, siteKey, vodId);
        // 本地记录的播放时间更新，说明这条云端数据是旧的，不能覆盖当前进度
        if (found != null && found.getCreateTime() > updatedAt) return false;

        // 同一影片的其它来源记录全部删除，只保留最后播放的一条
        for (History item : new ArrayList<>(local)) {
            if (found != null && item.getKey().equals(found.getKey())) continue;
            if (!group.equals(nameKey(item.getVodName()))) continue;
            if (item.getCreateTime() > updatedAt) continue;
            AppDatabase.get().getHistoryDao().delete(item.getCid(), item.getKey());
            local.remove(item);
        }

        if (found == null) {
            History h = new History();
            h.setCid(VodConfig.getCid());
            h.setKey(siteKey + AppDatabase.SYMBOL + vodId + AppDatabase.SYMBOL + VodConfig.getCid());
            h.setVodName(name);
            h.setVodPic(r.has("pic") ? r.get("pic").getAsString() : "");
            h.setVodFlag(flag);
            h.setVodRemarks(remarks);
            h.setPosition(position);
            h.setDuration(duration);
            h.setCreateTime(updatedAt);
            AppDatabase.get().getHistoryDao().insertOrUpdate(h);
            local.add(h);
        } else {
            // 数据完全一致时直接跳过写库：全量同步每分钟一次，避免无谓的数据库写入和列表刷新造成卡顿
            boolean changed = false;
            if (!flag.isEmpty() && !flag.equals(found.getVodFlag())) {
                found.setVodFlag(flag);
                changed = true;
            }
            if (!remarks.isEmpty() && !remarks.equals(found.getVodRemarks())) {
                found.setVodRemarks(remarks);
                changed = true;
            }
            if (found.getPosition() != position) {
                found.setPosition(position);
                changed = true;
            }
            if (found.getDuration() != duration) {
                found.setDuration(duration);
                changed = true;
            }
            if (found.getCreateTime() != updatedAt) {
                found.setCreateTime(updatedAt);
                changed = true;
            }
            if (!changed) return false;
            AppDatabase.get().getHistoryDao().insertOrUpdate(found);
        }
        return true;
    }

    /** 应用一条云端收藏：直接写 KeepDao，不触发上传，避免多端互相回传形成循环。 */
    private static boolean applyFavorite(JsonObject r, List<Keep> local) {
        String id = r.has("id") && !r.get("id").isJsonNull() ? r.get("id").getAsString() : "";
        if (id.isEmpty()) return false;
        long ts = recordTime(r);
        if (r.has("deleted") && r.get("deleted").getAsBoolean()) {
            boolean changed = false;
            for (Keep k : new ArrayList<>(local)) {
                if (!id.equals(favoriteRecordId(k.getVodName()))) continue;
                if (k.getCreateTime() > ts) continue;
                AppDatabase.get().getKeepDao().delete(k.getCid(), k.getKey());
                local.remove(k);
                changed = true;
            }
            return changed;
        }
        if (!r.has("name")) return false;
        String name = r.get("name").getAsString();
        String siteKey = r.has("siteKey") && !r.get("siteKey").isJsonNull() ? r.get("siteKey").getAsString() : "";
        String vodId = r.has("vodId") && !r.get("vodId").isJsonNull() ? r.get("vodId").getAsString() : "";
        if (TextUtils.isEmpty(name) || TextUtils.isEmpty(siteKey) || TextUtils.isEmpty(vodId)) return false;
        String pic = r.has("pic") && !r.get("pic").isJsonNull() ? r.get("pic").getAsString() : "";
        String siteName = r.has("siteName") && !r.get("siteName").isJsonNull() ? r.get("siteName").getAsString() : "";
        for (Keep k : local) {
            if (!id.equals(favoriteRecordId(k.getVodName()))) continue;
            boolean changed = false;
            if (ts > 0 && k.getCreateTime() < ts) {
                k.setCreateTime(ts);
                changed = true;
            }
            if (!TextUtils.isEmpty(pic) && !pic.equals(k.getVodPic())) {
                k.setVodPic(pic);
                changed = true;
            }
            if (!TextUtils.isEmpty(siteName) && !siteName.equals(k.getSiteName())) {
                k.setSiteName(siteName);
                changed = true;
            }
            if (changed) AppDatabase.get().getKeepDao().insertOrUpdate(k);
            return changed;
        }
        Keep keep = new Keep();
        keep.setCid(VodConfig.getCid());
        keep.setKey(siteKey + AppDatabase.SYMBOL + vodId + AppDatabase.SYMBOL + VodConfig.getCid());
        keep.setVodName(name);
        keep.setVodPic(pic);
        keep.setSiteName(siteName);
        keep.setType(0);
        keep.setCreateTime(ts > 0 ? ts : System.currentTimeMillis());
        AppDatabase.get().getKeepDao().insertOrUpdate(keep);
        local.add(keep);
        return true;
    }

    private static History findByKey(List<History> local, String siteKey, String vodId) {
        for (History item : local) {
            if (siteKey.equals(item.getSiteKey()) && vodId.equals(item.getVodId())) return item;
        }
        return null;
    }

    private static long recordTime(JsonObject r) {
        return r.has("updatedAt") ? r.get("updatedAt").getAsLong() : 0;
    }

    /** 影片名称归一化：忽略空格与常见标点差异，用于合并同一影片的多条记录。 */
    private static String nameKey(String name) {
        if (TextUtils.isEmpty(name)) return "";
        StringBuilder sb = new StringBuilder(name.length());
        for (char c : name.toLowerCase(java.util.Locale.ROOT).toCharArray()) {
            if (Character.isWhitespace(c) || "·・:：-—_()（）[]【】《》".indexOf(c) >= 0) continue;
            sb.append(c);
        }
        return sb.toString();
    }

    // MARK: 网络

    private static String safeSiteName(History h) {
        try {
            String name = h.getSiteName();
            return name == null ? "" : name;
        } catch (Exception e) {
            return "";
        }
    }

    private static boolean ok(JsonObject json) {
        return json.has("ok") && json.get("ok").getAsBoolean();
    }

    private static String error(JsonObject json, String def) {
        String err = json.has("error") ? json.get("error").getAsString() : def;
        if ("service_disabled".equals(err)) {
            lockApp();
        }
        return err;
    }

    private static String post(String url, String jsonBody) throws Exception {
        RequestBody body = RequestBody.create(jsonBody, JSON);
        Request request = new Request.Builder().url(url).post(body).build();
        try (Response res = OkHttp.client().newCall(request).execute()) {
            return res.body().string();
        }
    }

    private static String postAuth(String url, String jsonBody) throws Exception {
        RequestBody body = RequestBody.create(jsonBody, JSON);
        Request request = new Request.Builder().url(url).post(body)
                .header("Authorization", "Bearer " + getToken()).build();
        try (Response res = OkHttp.client().newCall(request).execute()) {
            return res.body().string();
        }
    }

    private static String get(String url) throws Exception {
        Request request = new Request.Builder().url(url).build();
        try (Response res = OkHttp.client().newCall(request).execute()) {
            return res.body().string();
        }
    }

    private static String getAuth(String url) throws Exception {
        Request request = new Request.Builder().url(url)
                .header("Authorization", "Bearer " + getToken()).build();
        try (Response res = OkHttp.client().newCall(request).execute()) {
            return res.body().string();
        }
    }
}
