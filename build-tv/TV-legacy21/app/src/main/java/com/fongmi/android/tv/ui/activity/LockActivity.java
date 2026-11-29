package com.fongmi.android.tv.ui.activity;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Bundle;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.sync.SyncManager;

/** 服务端紧急关停后的锁定页：全屏拦截，服务恢复后自动退出 */
public class LockActivity extends Activity {

    private static final long RETRY_INTERVAL = 5_000;

    private TextView status;
    private boolean checking = false;

    private final Runnable retry = this::check;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        // 锁定时顺带停掉后台播放
        sendBroadcast(new Intent(getPackageName() + ".stop").setPackage(getPackageName()));
        setContentView(buildView());
        check();
    }

    @Override
    protected void onResume() {
        super.onResume();
        check();
    }

    @Override
    protected void onDestroy() {
        App.removeCallbacks(retry);
        super.onDestroy();
    }

    @Override
    public void onBackPressed() {
        // 锁定状态下屏蔽返回键
    }

    private void check() {
        App.removeCallbacks(retry);
        if (checking) return;
        checking = true;
        if (status != null) status.setText("正在检测服务状态…");
        SyncManager.checkHealthNow(enabled -> {
            checking = false;
            if (enabled == null) {
                if (status != null) status.setText("无法连接服务器，稍后自动重试…");
                App.post(retry, RETRY_INTERVAL);
            } else if (enabled) {
                SyncManager.unlockApp();
                relaunch();
            } else {
                if (status != null) status.setText("服务端仍处于停用状态，稍后自动重试…");
                App.post(retry, RETRY_INTERVAL);
            }
        });
    }

    /** 解除锁定后重新进入主界面（锁定页是任务栈内唯一界面，直接 finish 会退到桌面） */
    private void relaunch() {
        Intent intent = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (intent != null) {
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
            startActivity(intent);
        }
        finish();
    }

    private View buildView() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        root.setBackgroundColor(Color.parseColor("#0D0D0F"));
        root.setPadding(dp(48), dp(48), dp(48), dp(48));

        TextView title = text("服务已停用", 34, Color.WHITE);
        title.setTypeface(null, Typeface.BOLD);
        root.addView(title, params(0));

        TextView desc = text("四叶草TV 服务端已紧急关停，本设备暂时无法使用。", 16, Color.parseColor("#AAAAAA"));
        root.addView(desc, params(dp(12)));

        TextView hint = text("服务恢复后将自动解锁，无需重装 App。", 15, Color.parseColor("#777777"));
        root.addView(hint, params(dp(6)));

        status = text("正在检测服务状态…", 15, Color.parseColor("#FFA726"));
        root.addView(status, params(dp(26)));

        Button button = new Button(this);
        button.setText("立即重试");
        button.setAllCaps(false);
        button.setFocusable(true);
        button.setOnClickListener(v -> check());
        root.addView(button, params(dp(26)));

        root.post(button::requestFocus);
        return root;
    }

    private TextView text(String value, int sizeSp, int color) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp);
        view.setTextColor(color);
        view.setGravity(Gravity.CENTER);
        return view;
    }

    private LinearLayout.LayoutParams params(int top) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.topMargin = top;
        lp.gravity = Gravity.CENTER_HORIZONTAL;
        return lp;
    }

    private int dp(int value) {
        return (int) TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value, getResources().getDisplayMetrics());
    }
}
