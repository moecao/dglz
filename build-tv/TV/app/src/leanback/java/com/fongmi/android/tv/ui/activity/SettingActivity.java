package com.fongmi.android.tv.ui.activity;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.TypedValue;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.ImageView;

import androidx.appcompat.app.AlertDialog;
import androidx.viewbinding.ViewBinding;

import com.fongmi.android.tv.BuildConfig;
import com.fongmi.android.tv.R;
import com.fongmi.android.tv.Updater;
import com.fongmi.android.tv.api.HomeSourceProbe;
import com.fongmi.android.tv.api.config.LiveConfig;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.api.config.WallConfig;
import com.fongmi.android.tv.bean.Config;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.bean.Keep;
import com.fongmi.android.tv.bean.Live;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.databinding.ActivitySettingBinding;
import com.fongmi.android.tv.db.BackupManager;
import com.fongmi.android.tv.event.ConfigEvent;
import com.fongmi.android.tv.event.RefreshEvent;
import com.fongmi.android.tv.impl.Callback;
import com.fongmi.android.tv.impl.ConfigListener;
import com.fongmi.android.tv.impl.LiveListener;
import com.fongmi.android.tv.impl.SiteListener;
import com.fongmi.android.tv.setting.PlayerSetting;
import com.fongmi.android.tv.setting.Setting;
import com.fongmi.android.tv.sync.SyncManager;
import com.fongmi.android.tv.ui.base.BaseActivity;
import com.fongmi.android.tv.ui.dialog.ConfigDialog;
import com.fongmi.android.tv.ui.dialog.DohDialog;
import com.fongmi.android.tv.ui.dialog.HistoryDialog;
import com.fongmi.android.tv.ui.dialog.LiveDialog;
import com.fongmi.android.tv.ui.dialog.RestoreDialog;
import com.fongmi.android.tv.ui.dialog.SiteDialog;
import com.fongmi.android.tv.utils.FileUtil;
import com.fongmi.android.tv.utils.Notify;
import com.fongmi.android.tv.utils.PermissionUtil;
import com.fongmi.android.tv.utils.ResUtil;
import com.github.catvod.bean.Doh;
import com.github.catvod.net.OkHttp;

import org.greenrobot.eventbus.Subscribe;
import org.greenrobot.eventbus.ThreadMode;

import java.util.ArrayList;
import java.util.List;

public class SettingActivity extends BaseActivity implements ConfigListener, SiteListener, LiveListener, DohDialog.Listener {

    private ActivitySettingBinding mBinding;
    private String[] size;

    private final Handler statsHandler = new Handler(Looper.getMainLooper());
    /** 设置页停留期间每 20 秒刷新一次注册用户总数 */
    private final Runnable statsRunnable = new Runnable() {
        @Override
        public void run() {
            SyncManager.refreshStats(() -> {
                try { mBinding.syncText.setText(SyncManager.getLabel()); } catch (Exception ignored) {}
            });
            statsHandler.postDelayed(this, 20_000);
        }
    };

    @Override
    protected void onResume() {
        super.onResume();
        statsHandler.removeCallbacks(statsRunnable);
        statsHandler.postDelayed(statsRunnable, 20_000);
    }

    @Override
    protected void onPause() {
        super.onPause();
        statsHandler.removeCallbacks(statsRunnable);
    }

    public static void start(Activity activity) {
        activity.startActivity(new Intent(activity, SettingActivity.class));
    }

    private int getDohIndex() {
        return Math.max(0, VodConfig.get().getDoh().indexOf(Doh.objectFrom(Setting.getDoh())));
    }

    private String[] getDohList() {
        List<String> list = new ArrayList<>();
        for (Doh item : VodConfig.get().getDoh()) list.add(item.getName());
        return list.toArray(new String[0]);
    }

    @Override
    protected ViewBinding getBinding() {
        return mBinding = ActivitySettingBinding.inflate(getLayoutInflater());
    }

    @Override
    protected void initView(Bundle savedInstanceState) {
        mBinding.vod.requestFocus();
        mBinding.vodUrl.setText(VodConfig.getDesc());
        mBinding.liveUrl.setText(LiveConfig.getDesc());
        mBinding.wallUrl.setText(WallConfig.getDesc());
        mBinding.versionText.setText(BuildConfig.VERSION_NAME);
        setCacheText();
        setOtherText();
    }

    private void setOtherText() {
        mBinding.homeModeText.setText(Setting.isAggregateHome() ? R.string.setting_home_aggregate : Setting.isDoubanHome() ? R.string.setting_home_douban : R.string.setting_home_config);
        mBinding.dohText.setText(getDohList()[getDohIndex()]);
        mBinding.incognitoText.setText(Setting.getSwitch(Setting.isIncognito()));
        mBinding.neverUpdateText.setText(Setting.getSwitch(!Setting.getUpdate()));
        mBinding.standbyText.setText(Setting.getSwitch(Setting.isStandby()));
        mBinding.syncText.setText(SyncManager.getLabel());
        SyncManager.refreshStats(() -> {
            try { mBinding.syncText.setText(SyncManager.getLabel()); } catch (Exception ignored) {}
        });
        mBinding.sizeText.setText((size = ResUtil.getStringArray(R.array.select_size))[PlayerSetting.getSize()]);
    }

    private void setCacheText() {
        FileUtil.getCacheSize(new Callback() {
            @Override
            public void success(String result) {
                mBinding.cacheText.setText(result);
            }
        });
    }

    @Override
    protected void initEvent() {
        mBinding.vod.setOnClickListener(this::onVod);
        mBinding.homeMode.setOnClickListener(view -> {
            Setting.nextHomeMode();
            mBinding.homeModeText.setText(Setting.isAggregateHome() ? R.string.setting_home_aggregate : Setting.isDoubanHome() ? R.string.setting_home_douban : R.string.setting_home_config);
            RefreshEvent.home();
        });
        mBinding.doh.setOnClickListener(this::setDoh);
        mBinding.live.setOnClickListener(this::onLive);
        mBinding.wall.setOnClickListener(this::onWall);
        mBinding.size.setOnClickListener(this::setSize);
        mBinding.cache.setOnClickListener(this::onCache);
        mBinding.backup.setOnClickListener(this::onBackup);
        mBinding.player.setOnClickListener(this::onPlayer);
        mBinding.module.setOnClickListener(view -> ModuleActivity.start(this));
        mBinding.danmaku.setOnClickListener(this::onDanmaku);
        mBinding.restore.setOnClickListener(this::onRestore);
        mBinding.version.setOnClickListener(this::onVersion);
        mBinding.donate.setOnClickListener(this::onDonate);
        mBinding.vod.setOnLongClickListener(this::onVodEdit);
        mBinding.vodHome.setOnClickListener(this::onVodHome);
        mBinding.live.setOnLongClickListener(this::onLiveEdit);
        mBinding.liveHome.setOnClickListener(this::onLiveHome);
        mBinding.wall.setOnLongClickListener(this::onWallEdit);
        mBinding.incognito.setOnClickListener(this::setIncognito);
        mBinding.neverUpdate.setOnClickListener(this::setNeverUpdate);
        mBinding.standby.setOnClickListener(this::setStandby);
        mBinding.sync.setOnClickListener(this::onSync);
        mBinding.vodHistory.setOnClickListener(this::onVodHistory);
        mBinding.liveHistory.setOnClickListener(this::onLiveHistory);
        mBinding.wallDefault.setOnClickListener(this::setWallDefault);
        mBinding.wallRefresh.setOnClickListener(this::setWallRefresh);
        mBinding.wallRefresh.setOnLongClickListener(this::onWallHistory);
    }

    @Override
    public void setConfig(Config config) {
        if (config.getUrl().startsWith("file")) PermissionUtil.requestFile(this, allGranted -> load(config));
        else load(config);
    }

    private void load(Config config) {
        switch (config.getType()) {
            case 0:
                VodConfig.load(config, getCallback());
                break;
            case 1:
                LiveConfig.load(config, getCallback());
                break;
            case 2:
                Setting.putWall(0);
                WallConfig.load(config, getCallback());
                break;
        }
    }

    private Callback getCallback() {
        return new Callback() {
            @Override
            public void start() {
                Notify.progress(getActivity());
            }

            @Override
            public void success() {
                Notify.dismiss();
                setCacheText();
            }

            @Override
            public void error(String msg) {
                Notify.dismiss();
                Notify.show(msg);
            }
        };
    }

    @Override
    public void setSite(Site item) {
        HomeSourceProbe.markManual(item);
        VodConfig.get().setHome(item);
    }

    @Override
    public void setLive(Live item) {
        LiveConfig.get().setHome(item);
    }

    private void onVod(View view) {
        ConfigDialog.create().vod().show(this);
    }

    private void onLive(View view) {
        ConfigDialog.create().live().show(this);
    }

    private void onWall(View view) {
        ConfigDialog.create().wall().show(this);
    }

    private boolean onVodEdit(View view) {
        ConfigDialog.create().vod().edit().show(this);
        return true;
    }

    private boolean onLiveEdit(View view) {
        ConfigDialog.create().live().edit().show(this);
        return true;
    }

    private boolean onWallEdit(View view) {
        ConfigDialog.create().wall().edit().show(this);
        return true;
    }

    private void onVodHome(View view) {
        SiteDialog.create().action().show(this);
    }

    private void onLiveHome(View view) {
        LiveDialog.create().action().show(this);
    }

    private void onVodHistory(View view) {
        HistoryDialog.create().vod().show(this);
    }

    private void onLiveHistory(View view) {
        HistoryDialog.create().live().show(this);
    }

    private void onPlayer(View view) {
        SettingPlayerActivity.start(this);
    }

    private void onDanmaku(View view) {
        SettingDanmakuActivity.start(this);
    }

    private void onVersion(View view) {
        Updater.get().start(this, true);
    }

    private void onDonate(View view) {
        ImageView image = new ImageView(this);
        image.setImageResource(R.drawable.donate_qr);
        int pad = (int) TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, 16, getResources().getDisplayMetrics());
        FrameLayout container = new FrameLayout(this);
        container.addView(image, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT));
        container.setPadding(pad, pad, pad, pad);
        new AlertDialog.Builder(this)
                .setTitle("打赏作者")
                .setMessage("感谢你的支持，扫码请作者喝杯咖啡 ~")
                .setView(container)
                .setPositiveButton(android.R.string.ok, null)
                .show();
    }

    private void setWallDefault(View view) {
        Setting.putWall(Setting.getWall() == 4 ? 1 : Setting.getWall() + 1);
        Setting.putWallType(0);
        ConfigEvent.wall();
    }

    private void setWallRefresh(View view) {
        Setting.putWall(0);
        WallConfig.get().load(getCallback());
    }

    private boolean onWallHistory(View view) {
        HistoryDialog.create().wall().show(this);
        return true;
    }

    private void setIncognito(View view) {
        Setting.putIncognito(!Setting.isIncognito());
        mBinding.incognitoText.setText(Setting.getSwitch(Setting.isIncognito()));
    }

    /** 开机自启动：开启后开机直接打开完整首页；关闭则完全不启动进程，不影响电视正常开机 */
    private void setStandby(View view) {
        Setting.putStandby(!Setting.isStandby());
        mBinding.standbyText.setText(Setting.getSwitch(Setting.isStandby()));
    }

    /** 永不更新：关闭后不再自动检查更新，也不会弹更新提示；手动点版本号仍可检查 */
    private void setNeverUpdate(View view) {
        Setting.putUpdate(!Setting.getUpdate());
        mBinding.neverUpdateText.setText(Setting.getSwitch(!Setting.getUpdate()));
    }

    private void onSync(View view) {
        if (SyncManager.isEnabled()) {
            showSyncLoggedInDialog();
        } else {
            showSyncLoginDialog();
        }
    }

    private void showSyncLoggedInDialog() {
        String status = SyncManager.getStatus();
        StringBuilder base = new StringBuilder("已登录: ").append(SyncManager.getUsername())
                .append("\n播放记录会自动同步到其它设备");
        if (status != null && !status.isEmpty()) base.append("\n").append(status);
        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("播放记录同步")
                .setMessage(syncStatsMessage(base.toString()))
                .setPositiveButton("确定", null)
                .setNegativeButton("退出登录", (d, w) -> {
                    // 退出账号时清空本机播放记录与收藏，其它设置保持不变
                    History.clearAllLocal();
                    Keep.clearAllLocal();
                    SyncManager.clear();
                    RefreshEvent.history();
                    RefreshEvent.keep();
                    mBinding.syncText.setText("未登录");
                })
                .show();
        // 打开时再刷新一次人数，拿到新值后原地更新
        SyncManager.refreshStats(() -> {
            try {
                if (dialog.isShowing()) dialog.setMessage(syncStatsMessage(base.toString()));
                mBinding.syncText.setText(SyncManager.getLabel());
            } catch (Exception ignored) {}
        });
    }

    /** 注册用户总数 / 您是第几位用户 */
    private String syncStatsMessage(String head) {
        int count = SyncManager.getUserCount();
        int no = SyncManager.getUserNo();
        StringBuilder msg = new StringBuilder(head);
        msg.append("\n\n注册用户总数：").append(count > 0 ? String.valueOf(count) : "—");
        msg.append("\n您是第 ").append(no > 0 ? String.valueOf(no) : "—").append(" 位用户");
        return msg.toString();
    }

    /** 注册/登录成功后展示用户量与注册序号 */
    private void showSyncStatsDialog(String title) {
        String head = "账号: " + SyncManager.getUsername() + "\n播放记录会自动同步到其它设备";
        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle(title)
                .setMessage(syncStatsMessage(head))
                .setPositiveButton("确定", null)
                .show();
        SyncManager.refreshStats(() -> {
            try { if (dialog.isShowing()) dialog.setMessage(syncStatsMessage(head)); } catch (Exception ignored) {}
        });
    }

    private void showSyncLoginDialog() {
        final android.widget.EditText etUser = new android.widget.EditText(this);
        etUser.setHint("用户名");
        final android.widget.EditText etPass = new android.widget.EditText(this);
        etPass.setHint("密码");
        etPass.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
        android.widget.LinearLayout layout = new android.widget.LinearLayout(this);
        layout.setOrientation(android.widget.LinearLayout.VERTICAL);
        int pad = (int) TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, 16, getResources().getDisplayMetrics());
        layout.setPadding(pad, pad, pad, pad);
        layout.addView(etUser);
        layout.addView(etPass);
        new AlertDialog.Builder(this)
                .setTitle("注册 / 登录")
                .setMessage("在其它设备用同一账号登录即可自动同步播放记录")
                .setView(layout)
                .setPositiveButton("注册", (d, w) -> {
                    String u = etUser.getText().toString().trim();
                    String p = etPass.getText().toString().trim();
                    if (u.isEmpty() || p.isEmpty()) { Notify.show("请输入用户名和密码"); return; }
                    doSyncRegister(u, p);
                })
                .setNeutralButton("登录", (d, w) -> {
                    String u = etUser.getText().toString().trim();
                    String p = etPass.getText().toString().trim();
                    if (u.isEmpty() || p.isEmpty()) { Notify.show("请输入用户名和密码"); return; }
                    doSyncLogin(u, p);
                })
                .setNegativeButton("取消", null)
                .show();
    }

    private void doSyncRegister(String username, String password) {
        Notify.progress(this);
        new Thread(() -> {
            String err = SyncManager.register(username, password);
            runOnUiThread(() -> {
                Notify.dismiss();
                if (err == null) {
                    mBinding.syncText.setText(SyncManager.getLabel());
                    showSyncStatsDialog("注册成功");
                } else {
                    Notify.show(err);
                }
            });
        }).start();
    }

    private void doSyncLogin(String username, String password) {
        Notify.progress(this);
        new Thread(() -> {
            String err = SyncManager.login(username, password);
            runOnUiThread(() -> {
                Notify.dismiss();
                if (err == null) {
                    mBinding.syncText.setText(SyncManager.getLabel());
                    showSyncStatsDialog("登录成功");
                } else {
                    Notify.show(err);
                }
            });
        }).start();
    }

    private void setSize(View view) {
        int index = (PlayerSetting.getSize() + 1) % size.length;
        mBinding.sizeText.setText(size[index]);
        PlayerSetting.putSize(index);
        RefreshEvent.size();
    }

    private void setDoh(View view) {
        DohDialog.create().index(getDohIndex()).show(this);
    }

    @Override
    public void setDoh(Doh doh) {
        OkHttp.dns().setDoh(doh);
        Setting.putDoh(doh.toString());
        mBinding.dohText.setText(doh.getName());
    }

    private void onCache(View view) {
        FileUtil.clearCache(new Callback() {
            @Override
            public void success() {
                setCacheText();
            }
        });
    }

    private void onBackup(View view) {
        PermissionUtil.requestFile(this, allGranted -> BackupManager.backup(new Callback() {
            @Override
            public void success() {
                Notify.show(R.string.backup_success);
            }

            @Override
            public void error() {
                Notify.show(R.string.backup_fail);
            }
        }));
    }

    private void onRestore(View view) {
        PermissionUtil.requestFile(this, allGranted -> RestoreDialog.create().callback(new Callback() {
            @Override
            public void success() {
                Notify.show(R.string.restore_success);
                setOtherText();
                initConfig();
            }

            @Override
            public void error() {
                Notify.show(R.string.restore_fail);
            }
        }).show(this));
    }

    private void initConfig() {
        VodConfig.get().init().load(getCallback());
        LiveConfig.get().init().load();
        WallConfig.get().init().load();
    }

    @Subscribe(threadMode = ThreadMode.MAIN)
    public void onConfigEvent(ConfigEvent event) {
        if (event.type() != ConfigEvent.Type.COMMON) return;
        mBinding.vodUrl.setText(VodConfig.getDesc());
        mBinding.liveUrl.setText(LiveConfig.getDesc());
        mBinding.wallUrl.setText(WallConfig.getDesc());
    }

}
