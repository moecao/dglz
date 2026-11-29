package com.fongmi.android.tv.utils;

import android.content.Context;
import android.view.LayoutInflater;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.appcompat.widget.AppCompatImageView;

import com.fongmi.android.tv.R;
import com.fongmi.android.tv.api.BuiltinConfig;

/**
 * 把「智能内置源」列表（顶部自动 + 各仓库）渲染到指定容器。
 * leanback / mobile 两套 ConfigDialog 共用。
 */
public class BuiltinSourceView {

    public interface OnPick {
        void onPick(BuiltinConfig.Entry entry);
    }

    public static void render(Context context, LinearLayout container, String currentUrl, OnPick onPick) {
        if (container == null) return;
        container.removeAllViews();
        LayoutInflater inflater = LayoutInflater.from(context);
        boolean auto = BuiltinConfig.isAutoMode();
        for (BuiltinConfig.Entry entry : BuiltinConfig.vodEntries()) {
            View row = inflater.inflate(R.layout.item_builtin_source, container, false);
            TextView label = row.findViewById(R.id.label);
            TextView desc = row.findViewById(R.id.desc);
            AppCompatImageView check = row.findViewById(R.id.check);
            label.setText(entry.label);
            desc.setText(entry.desc);
            // 自动项高亮 = 自动模式；仓库项高亮 = 手动锁定且当前 URL 匹配
            boolean selected = entry.isAuto() ? auto : (!auto && entry.url != null && entry.url.equals(currentUrl));
            row.setSelected(selected);
            check.setVisibility(selected ? View.VISIBLE : View.GONE);
            row.setOnClickListener(v -> {
                if (onPick != null) onPick.onPick(entry);
            });
            container.addView(row);
            // 行间距
            LinearLayout.LayoutParams lp = (LinearLayout.LayoutParams) row.getLayoutParams();
            lp.bottomMargin = (int) (6 * context.getResources().getDisplayMetrics().density);
            row.setLayoutParams(lp);
        }
    }
}
