package com.fongmi.android.tv.ui.adapter;

import android.view.LayoutInflater;
import android.view.ViewGroup;

import androidx.annotation.NonNull;
import androidx.recyclerview.widget.RecyclerView;

import com.fongmi.android.tv.R;
import com.fongmi.android.tv.bean.Cache;
import com.fongmi.android.tv.bean.Class;
import com.fongmi.android.tv.databinding.AdapterTypeBinding;
import com.fongmi.android.tv.utils.ResUtil;

import java.util.ArrayList;
import java.util.List;

public class TypeAdapter extends RecyclerView.Adapter<TypeAdapter.ViewHolder> {

    // TV 分类芯片分批显示，遥控移动到末尾再加载下一批；首批多放几个先铺满可见区域，避免右侧留白让人以为没有更多分类
    private static final int BATCH = 12;

    private final OnClickListener mListener;
    private final List<Class> mAll;
    private int mVisible;

    public TypeAdapter(OnClickListener listener) {
        mListener = listener;
        mAll = new ArrayList<>();
    }

    public boolean addAll(List<Class> items) {
        boolean same = samePrefix(items);
        mAll.clear();
        mAll.addAll(items);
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

    private boolean samePrefix(List<Class> items) {
        if (items.size() < mAll.size()) return false;
        for (int i = 0; i < mAll.size(); i++) if (!mAll.get(i).getTypeId().equals(items.get(i).getTypeId())) return false;
        return true;
    }

    public Class get(int position) {
        return mAll.get(position);
    }

    public int indexOf(Class item) {
        return mAll.indexOf(item);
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
        holder.binding.text.setCompoundDrawablePadding(ResUtil.dp2px(4));
        holder.binding.text.setCompoundDrawablesWithIntrinsicBounds(0, 0, getIcon(item), 0);
        holder.binding.text.setListener(() -> mListener.onRefresh(item));
        holder.binding.getRoot().setOnClickListener(v -> mListener.onItemClick(item));
    }

    private int getIcon(Class item) {
        return Cache.get(item).isEmpty() ? 0 : item.getFilter() ? R.drawable.ic_vod_filter_off : R.drawable.ic_vod_filter_on;
    }

    public interface OnClickListener {

        void onItemClick(Class item);

        void onRefresh(Class item);
    }

    public static class ViewHolder extends RecyclerView.ViewHolder {

        private final AdapterTypeBinding binding;

        ViewHolder(@NonNull AdapterTypeBinding binding) {
            super(binding.getRoot());
            this.binding = binding;
        }
    }
}
