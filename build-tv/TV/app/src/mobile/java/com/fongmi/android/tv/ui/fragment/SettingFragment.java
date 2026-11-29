package com.fongmi.android.tv.ui.fragment;

import android.os.Handler;
import android.os.Looper;
import android.view.LayoutInflater;
import android.view.MenuItem;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;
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
import com.fongmi.android.tv.databinding.FragmentSettingBinding;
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
import com.fongmi.android.tv.ui.activity.HomeActivity;
import com.fongmi.android.tv.ui.base.BaseFragment;
import com.fongmi.android.tv.ui.dialog.ConfigDialog;
import com.fongmi.android.tv.ui.dialog.DeviceConnectDialog;
import com.fongmi.android.tv.ui.dialog.HistoryDialog;
import com.fongmi.android.tv.ui.dialog.LiveDialog;
import com.fongmi.android.tv.ui.dialog.RestoreDialog;
import com.fongmi.android.tv.ui.dialog.SiteDialog;
import com.fongmi.android.tv.ui.dialog.ThemeDialog;
import com.fongmi.android.tv.utils.FileUtil;
import com.fongmi.android.tv.utils.Notify;
import com.fongmi.android.tv.utils.PermissionUtil;
import com.fongmi.android.tv.utils.ResUtil;
import com.github.catvod.bean.Doh;
import com.github.catvod.net.OkHttp;
import com.google.android.material.dialog.MaterialAlertDialogBuilder;

import org.greenrobot.eventbus.EventBus;
import org.greenrobot.eventbus.Subscribe;
import org.greenrobot.eventbus.ThreadMode;

import java.util.ArrayList;
import java.util.List;

public class SettingFragment extends BaseFragment implements ConfigListener, SiteListener, LiveListener, ThemeDialog.Listener {

    private FragmentSettingBinding mBinding;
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
    public void onResume() {
        super.onResume();
        statsHandler.removeCallbacks(statsRunnable);
        statsHandler.postDelayed(statsRunnable, 20_000);
    }

    @Override
    public void onPause() {
        super.onPause();
        statsHandler.removeCallbacks(statsRunnable);
    }

    public static SettingFragment newInstance() {
        return new SettingFragment();
    }

    private String getThemeText() {
        int color = Setting.getThemeColor();
        if (color == -1) return getString(R.string.setting_off);
        return getString(color == 0 ? R.string.setting_auto : R.string.setting_custom);
    }

    private int getDohIndex() {
        return Math.max(0, VodConfig.get().getDoh().indexOf(Doh.objectFrom(Setting.getDoh())));
    }

    private String[] getDohList() {
        List<String> list = new ArrayList<>();
        for (Doh item : VodConfig.get().getDoh()) list.add(item.getName());
        return list.toArray(new String[0]);
    }

    private HomeActivity getRoot() {
        return (HomeActivity) requireActivity();
    }

    @Override
    protected ViewBinding getBinding(@NonNull LayoutInflater inflater, @Nullable ViewGroup container) {
        return mBinding = FragmentSettingBinding.inflate(inflater, container, false);
    }

    @Override
    protected void initView() {
        EventBus.getDefault().register(this);
        mBinding.vodUrl.setText(VodConfig.getDesc());
        mBinding.liveUrl.setText(LiveConfig.getDesc());
        mBinding.wallUrl.setText(WallConfig.getDesc());
        mBinding.versionText.setText(BuildConfig.VERSION_NAME);
        setOtherText();
        setCacheText();
    }

    private void setOtherText() {
        mBinding.themeColorText.setText(getThemeText());
        mBinding.homeModeText.setText(Setting.isAggregateHome() ? R.string.setting_home_aggregate : Setting.isDoubanHome() ? R.string.setting_home_douban : R.string.setting_home_config);
        mBinding.dohText.setText(getDohList()[getDohIndex()]);
        mBinding.incognitoText.setText(Setting.getSwitch(Setting.isIncognito()));
        mBinding.neverUpdateText.setText(Setting.getSwitch(!Setting.getUpdate()));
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
        mBinding.module.setOnClickListener(this::onModule);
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
        mBinding.sync.setOnClickListener(this::onSync);
        mBinding.vodHistory.setOnClickListener(this::onVodHistory);
        mBinding.themeColor.setOnClickListener(this::onThemeColor);
        mBinding.liveHistory.setOnClickListener(this::onLiveHistory);
        mBinding.wallDefault.setOnClickListener(this::setWallDefault);
        mBinding.wallRefresh.setOnClickListener(this::setWallRefresh);
        mBinding.wallRefresh.setOnLongClickListener(this::onWallHistory);
        mBinding.settingToolbar.setOnMenuItemClickListener(this::onMenuItemClick);
    }

    private boolean onMenuItemClick(MenuItem item) {
        if (item.getItemId() != R.id.deviceConnect) return false;
        DeviceConnectDialog.show(requireActivity());
        return true;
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
                Notify.progress(requireActivity());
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

    @Override
    public void setTheme(int color) {
        Setting.putThemeColor(color);
        RefreshEvent.theme();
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
        SiteDialog.create().search().change().show(this);
    }

    private void onLiveHome(View view) {
        LiveDialog.show(this);
    }

    private void onVodHistory(View view) {
        HistoryDialog.create().vod().show(this);
    }

    private void onLiveHistory(View view) {
        HistoryDialog.create().live().show(this);
    }

    private void onPlayer(View view) {
        getRoot().change(2);
    }

    private void onModule(View view) {
        getRoot().change(6);
    }

    private void onDanmaku(View view) {
        getRoot().change(3);
    }

    private void onThemeColor(View view) {
        ThemeDialog.show(this);
    }

    private void onVersion(View view) {
        Updater.get().start(requireActivity(), true);
    }

    private void onDonate(View view) {
        ImageView image = new ImageView(requireContext());
        image.setImageResource(com.fongmi.android.tv.R.drawable.donate_qr);
        int pad = (int) android.util.TypedValue.applyDimension(android.util.TypedValue.COMPLEX_UNIT_DIP, 16, getResources().getDisplayMetrics());
        android.widget.FrameLayout container = new android.widget.FrameLayout(requireContext());
        container.addView(image, new android.widget.FrameLayout.LayoutParams(android.widget.FrameLayout.LayoutParams.MATCH_PARENT, android.widget.FrameLayout.LayoutParams.WRAP_CONTENT));
        container.setPadding(pad, pad, pad, pad);
        new androidx.appcompat.app.AlertDialog.Builder(requireContext())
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

    /** 永不更新：关闭后不再自动检查更新；手动点版本号仍可检查 */
    private void setNeverUpdate(View view) {
        Setting.putUpdate(!Setting.getUpdate());
        mBinding.neverUpdateText.setText(Setting.getSwitch(!Setting.getUpdate()));
    }

    private void onSync(View view) {
        if (SyncManager.isEnabled()) showSyncLoggedInDialog();
        else showSyncLoginDialog();
    }

    private void showSyncLoggedInDialog() {
        String status = SyncManager.getStatus();
        StringBuilder base = new StringBuilder("已登录: ").append(SyncManager.getUsername())
                .append("\n播放记录会自动同步到其它设备");
        if (status != null && !status.isEmpty()) base.append("\n").append(status);
        androidx.appcompat.app.AlertDialog dialog = new MaterialAlertDialogBuilder(requireActivity())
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
        androidx.appcompat.app.AlertDialog dialog = new MaterialAlertDialogBuilder(requireActivity())
                .setTitle(title)
                .setMessage(syncStatsMessage(head))
                .setPositiveButton("确定", null)
                .show();
        SyncManager.refreshStats(() -> {
            try { if (dialog.isShowing()) dialog.setMessage(syncStatsMessage(head)); } catch (Exception ignored) {}
        });
    }

    private void showSyncLoginDialog() {
        final android.widget.EditText etUser = new android.widget.EditText(requireActivity());
        etUser.setHint("用户名");
        final android.widget.EditText etPass = new android.widget.EditText(requireActivity());
        etPass.setHint("密码");
        etPass.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
        android.widget.LinearLayout layout = new android.widget.LinearLayout(requireActivity());
        layout.setOrientation(android.widget.LinearLayout.VERTICAL);
        int pad = (int) (16 * getResources().getDisplayMetrics().density);
        layout.setPadding(pad, pad, pad, pad);
        layout.addView(etUser);
        layout.addView(etPass);
        new MaterialAlertDialogBuilder(requireActivity())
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
        Notify.progress(requireActivity());
        new Thread(() -> {
            String err = SyncManager.register(username, password);
            requireActivity().runOnUiThread(() -> {
                Notify.dismiss();
                mBinding.syncText.setText(SyncManager.getLabel());
                if (err == null) showSyncStatsDialog("注册成功");
                else Notify.show(err);
            });
        }).start();
    }

    private void doSyncLogin(String username, String password) {
        Notify.progress(requireActivity());
        new Thread(() -> {
            String err = SyncManager.login(username, password);
            requireActivity().runOnUiThread(() -> {
                Notify.dismiss();
                mBinding.syncText.setText(SyncManager.getLabel());
                if (err == null) showSyncStatsDialog("登录成功");
                else Notify.show(err);
            });
        }).start();
    }

    private void setSize(View view) {
        new MaterialAlertDialogBuilder(requireActivity()).setTitle(R.string.setting_size).setNegativeButton(R.string.dialog_negative, null).setSingleChoiceItems(size, PlayerSetting.getSize(), (dialog, which) -> {
            mBinding.sizeText.setText(size[which]);
            PlayerSetting.putSize(which);
            RefreshEvent.size();
            dialog.dismiss();
        }).show();
    }

    private void setDoh(View view) {
        new MaterialAlertDialogBuilder(requireActivity()).setTitle(R.string.setting_doh).setNegativeButton(R.string.dialog_negative, null).setSingleChoiceItems(getDohList(), getDohIndex(), (dialog, which) -> {
            setDoh(VodConfig.get().getDoh().get(which));
            dialog.dismiss();
        }).show();
    }

    private void setDoh(Doh doh) {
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
        PermissionUtil.requestFile(this, allGranted -> RestoreDialog.create().show(requireActivity(), new Callback() {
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
        }));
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

    @Override
    public void onHiddenChanged(boolean hidden) {
        if (hidden) return;
        setCacheText();
    }

    @Override
    public void onDestroyView() {
        super.onDestroyView();
        EventBus.getDefault().unregister(this);
    }
}
