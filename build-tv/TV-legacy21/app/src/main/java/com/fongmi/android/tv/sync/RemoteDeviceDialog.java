package com.fongmi.android.tv.sync;

import android.app.Activity;
import android.app.AlertDialog;
import android.text.TextUtils;
import android.widget.Toast;

import com.fongmi.android.tv.bean.History;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.List;

/**
 * 详情页“在其它设备播放”的设备选择弹窗。放在 main source set，TV/手机共用。
 */
public class RemoteDeviceDialog {

    public static void show(Activity activity, History history, long position) {
        if (activity == null || history == null || activity.isFinishing()) return;
        if (!SyncManager.isEnabled()) {
            Toast.makeText(activity, "请先在设置中登录账号", Toast.LENGTH_SHORT).show();
            return;
        }

        AlertDialog loading = new AlertDialog.Builder(activity)
                .setMessage("正在获取在线设备…")
                .setCancelable(true)
                .create();
        loading.show();

        SyncManager.listDevices((devices, error) -> {
            if (loading.isShowing()) loading.dismiss();
            if (error != null) {
                Toast.makeText(activity, error, Toast.LENGTH_SHORT).show();
                return;
            }
            List<JsonObject> others = new ArrayList<>();
            List<String> labels = new ArrayList<>();
            if (devices != null) {
                for (JsonObject device : devices) {
                    String id = opt(device, "id");
                    if (TextUtils.isEmpty(id) || id.equals(SyncManager.deviceId())) continue;
                    others.add(device);
                    labels.add(label(device));
                }
            }
            if (others.isEmpty()) {
                Toast.makeText(activity, "没有其它在线设备，请确认其它端已登录同一账号", Toast.LENGTH_LONG).show();
                return;
            }

            AlertDialog.Builder builder = new AlertDialog.Builder(activity)
                    .setTitle("在其它设备播放 · " + history.getVodName())
                    .setItems(labels.toArray(new String[0]), (dialog, which) -> {
                        JsonObject device = others.get(which);
                        String target = opt(device, "id");
                        History copy = history.copy();
                        if (copy == null) copy = history;
                        copy.setPosition(Math.max(0, position));
                        SyncManager.sendPlay(target, copy, (success, err) ->
                                Toast.makeText(activity,
                                        success ? "已发送到 " + opt(device, "name") : (err == null ? "发送失败" : err),
                                        Toast.LENGTH_SHORT).show());
                    })
                    .setNegativeButton("取消", null);
            builder.show();
        });
    }

    private static String label(JsonObject device) {
        String name = opt(device, "name");
        if (TextUtils.isEmpty(name)) name = "未命名设备";
        String type = typeLabel(opt(device, "type"));
        String playing = "";
        try {
            if (device.has("playing") && device.get("playing").isJsonObject()) {
                JsonObject p = device.getAsJsonObject("playing");
                String n = opt(p, "name");
                String ep = opt(p, "episode");
                if (!TextUtils.isEmpty(n)) playing = " · 正在播放：" + n + (TextUtils.isEmpty(ep) ? "" : " " + ep);
            }
        } catch (Exception ignored) {
        }
        return name + " · " + type + playing;
    }

    private static String typeLabel(String type) {
        if ("mac".equals(type)) return "Mac";
        if ("win".equals(type)) return "Windows";
        if ("tv".equals(type)) return "TV";
        if ("phone".equals(type)) return "手机";
        return TextUtils.isEmpty(type) ? "设备" : type;
    }

    private static String opt(JsonObject o, String key) {
        try {
            return o.has(key) && !o.get(key).isJsonNull() ? o.get(key).getAsString() : "";
        } catch (Exception e) {
            return "";
        }
    }
}
