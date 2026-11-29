package com.fongmi.android.tv.ui.adapter;

import android.view.LayoutInflater;
import android.view.ViewGroup;

import androidx.annotation.NonNull;
import androidx.recyclerview.widget.RecyclerView;

import com.fongmi.android.tv.R;
import com.fongmi.android.tv.bean.Class;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.databinding.AdapterTypeBinding;
import com.fongmi.android.tv.setting.Setting;
import com.fongmi.android.tv.utils.ResUtil;

import java.util.ArrayList;
import java.util.List;

public class TypeAdapter extends RecyclerView.Adapter<TypeAdapter.ViewHolder> {

    // 分类芯片分批显示，滚到边缘再加载下一批，避免几百个分类一次性渲染卡顿
    private static final int BATCH = 12;

    private final OnClickListener listener;
    private final List<Class> mAll;
    private int mVisible;

    public TypeAdapter(OnClickListener listener) {
        this.listener = listener;
        this.mAll = new ArrayList<>();
    }

    public interface OnClickListener {

        void onItemClick(int position, Class item);
    }

    private Class home() {
        Class type = new Class();
        type.setTypeName(ResUtil.getString(R.string.vod_home));
        type.setTypeId("home");
        return type;
    }

    public void clear() {
        mAll.clear();
        mVisible = 0;
        notifyDataSetChanged();
    }

    public void addAll(Result result) {
        String selected = selectedId();
        mAll.clear();
        mAll.addAll(result.getTypes());
        // 仅配置源首页插入「推荐」页，聚合/豆瓣均从首个分类直接展示
        if (!result.getList().isEmpty() && Setting.isConfigHome()) mAll.add(0, home());
        restore(selected);
        mVisible = Math.max(Math.min(mVisible, mAll.size()), Math.min(BATCH, mAll.size()));
        notifyDataSetChanged();
    }

    public boolean updateTypes(List<Class> types) {
        if (types == null || types.isEmpty()) return true;
        String selected = selectedId();
        boolean same = samePrefix(types);
        mAll.clear();
        mAll.addAll(types);
        restore(selected);
        mVisible = Math.max(Math.min(mVisible, mAll.size()), Math.min(BATCH, mAll.size()));
        notifyDataSetChanged();
        return same;
    }

    public boolean expandMore() {
        if (mVisible >= mAll.size()) return false;
        int from = mVisible;
        mVisible = Math.min(mAll.size(), mVisible + BATCH);
        notifyItemRangeInserted(from, mVisible - from);
        return true;
    }

    private boolean samePrefix(List<Class> types) {
        if (types.size() < mAll.size()) return false;
        for (int i = 0; i < mAll.size(); i++) if (!mAll.get(i).getTypeId().equals(types.get(i).getTypeId())) return false;
        return true;
    }

    private String selectedId() {
        for (Class item : mAll) if (item.isSelected()) return item.getTypeId();
        return null;
    }

    private void restore(String selected) {
        if (mAll.isEmpty()) return;
        for (Class item : mAll) item.setSelected(selected != null && selected.equals(item.getTypeId()));
        for (int i = 0; i < mAll.size(); i++) {
            if (mAll.get(i).isSelected()) {
                // 选中的分类必须可见
                if (i >= mVisible) mVisible = Math.min(mAll.size(), i + 1);
                return;
            }
        }
        mAll.get(0).setSelected(true);
    }

    public void setSelected(int position) {
        for (Class item : mAll) item.setSelected(false);
        mAll.get(position).setSelected(true);
        notifyItemRangeChanged(0, mVisible);
    }

    public Class get(int position) {
        return mAll.get(position);
    }

    @Override
    public int getItemCount() {
        return mVisible;
    }

    @NonNull
    @Override
    public ViewHolder onCreateViewHolder(@NonNull ViewGroup parent, int viewType) {
        return new ViewHolder(AdapterTypeBinding.inflate(LayoutInflater.from(parent.getContext()), parent, false));
    }

    @Override
    public void onBindViewHolder(@NonNull ViewHolder holder, int position) {
        Class item = mAll.get(position);
        holder.binding.text.setText(item.getTypeName());
        holder.binding.text.setSelected(item.isSelected());
        holder.binding.text.setOnClickListener(v -> listener.onItemClick(position, item));
    }

    public class ViewHolder extends RecyclerView.ViewHolder {

        private final AdapterTypeBinding binding;

        ViewHolder(@NonNull AdapterTypeBinding binding) {
            super(binding.getRoot());
            this.binding = binding;
        }
    }
}
