package com.fongmi.android.tv.ui.fragment;

import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.LayoutInflater;
import android.view.ViewGroup;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;
import androidx.lifecycle.ViewModelProvider;
import androidx.recyclerview.widget.GridLayoutManager;
import androidx.recyclerview.widget.LinearLayoutManager;
import androidx.swiperefreshlayout.widget.SwipeRefreshLayout;
import androidx.viewbinding.ViewBinding;

import com.fongmi.android.tv.Product;
import com.fongmi.android.tv.api.AggregateCatalog;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Filter;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Style;
import com.fongmi.android.tv.bean.Value;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.databinding.FragmentTypeBinding;
import com.fongmi.android.tv.model.SiteViewModel;
import com.fongmi.android.tv.setting.Setting;
import com.fongmi.android.tv.ui.activity.SearchActivity;
import com.fongmi.android.tv.ui.activity.VideoActivity;
import com.fongmi.android.tv.ui.activity.WebActivity;
import com.fongmi.android.tv.ui.adapter.VodAdapter;
import com.fongmi.android.tv.ui.base.BaseFragment;
import com.fongmi.android.tv.ui.custom.CustomScroller;
import com.fongmi.android.tv.utils.ResUtil;

import java.util.HashMap;
import java.util.List;

public class TypeFragment extends BaseFragment implements CustomScroller.Callback, VodAdapter.OnClickListener, SwipeRefreshLayout.OnRefreshListener {

    private HashMap<String, String> mExtends;
    private FragmentTypeBinding mBinding;
    private CustomScroller mScroller;
    private SiteViewModel mViewModel;
    private VodAdapter mAdapter;

    public static TypeFragment newInstance(String key, String typeId, Style style, HashMap<String, String> extend, boolean folder, int y) {
        Bundle args = new Bundle();
        args.putInt("y", y);
        args.putString("key", key);
        args.putString("typeId", typeId);
        args.putBoolean("folder", folder);
        args.putParcelable("style", style);
        args.putSerializable("extend", extend);
        TypeFragment fragment = new TypeFragment();
        fragment.setArguments(args);
        return fragment;
    }

    private String getKey() {
        return getArguments().getString("key");
    }

    private String getTypeId() {
        return getArguments().getString("typeId");
    }

    private Style getStyle() {
        return isFolder() ? Style.list() : getSite().getStyle(getArguments().getParcelable("style"));
    }

    private HashMap<String, String> getExtend() {
        return (HashMap<String, String>) getArguments().getSerializable("extend");
    }

    private int getY() {
        return getArguments().getInt("y");
    }

    private boolean isFolder() {
        return getArguments().getBoolean("folder");
    }

    private boolean isHome() {
        return "home".equals(getTypeId());
    }

    private Site getSite() {
        return VodConfig.get().getSite(getKey());
    }

    private FolderFragment getParent() {
        return (FolderFragment) getParentFragment();
    }

    @Override
    protected ViewBinding getBinding(@NonNull LayoutInflater inflater, @Nullable ViewGroup container) {
        return mBinding = FragmentTypeBinding.inflate(inflater, container, false);
    }

    @Override
    protected void initView() {
        mBinding.progressLayout.showProgress();
        mScroller = new CustomScroller(this);
        mExtends = getExtend();
        setRecyclerView();
        setViewModel();
        getVideo();
    }

    @Override
    protected void initEvent() {
        mBinding.swipeLayout.setOnRefreshListener(this);
        mBinding.recycler.addOnScrollListener(mScroller);
    }

    private void setRecyclerView() {
        mBinding.recycler.setTranslationY(-ResUtil.dp2px(getY()));
        mBinding.recycler.setHasFixedSize(true);
        setStyle(getStyle());
    }

    private void setStyle(Style style) {
        mBinding.recycler.setAdapter(mAdapter = new VodAdapter(this, style, Product.getSpec(requireActivity(), style)));
        mBinding.recycler.setLayoutManager(style.isList() ? new LinearLayoutManager(requireActivity()) : new GridLayoutManager(getContext(), Product.getColumn(requireActivity(), style)));
    }

    private void setViewModel() {
        mViewModel = new ViewModelProvider(this).get(SiteViewModel.class);
        mViewModel.getResult().observe(getViewLifecycleOwner(), this::setAdapter);
        mViewModel.getAction().observe(getViewLifecycleOwner(), result -> WebActivity.handleAction(requireActivity(), result));
    }

    private void getHome() {
        mAdapter.clear(() -> mViewModel.homeContent());
    }

    private void getVideo() {
        mScroller.reset();
        mNames.clear();
        mAdapter.clear();
        mRefill = 0;
        mRefillPending = false;
        // 手机/PC 快速滑过分类时延迟 200ms 再请求，避免连续创建页面造成卡顿
        mHandler.removeCallbacks(mLoad);
        mHandler.postDelayed(mLoad, 200);
    }

    private final Handler mHandler = new Handler(Looper.getMainLooper());

    private final Runnable mLoad = new Runnable() {
        @Override
        public void run() {
            if (!isAdded()) return;
            if (!mBinding.swipeLayout.isRefreshing()) mBinding.progressLayout.showProgress();
            if (isHome()) setAdapter(getParent().getResult());
            else getVideo(getTypeId(), "1");
        }
    };

    @Override
    public void onDestroyView() {
        mHandler.removeCallbacks(mLoad);
        super.onDestroyView();
    }

    private void getVideo(String typeId, String page) {
        mViewModel.categoryContent(getKey(), typeId, page, true, mExtends);
    }

    private void setAdapter(Result result) {
        boolean first = mScroller.first();
        int size = result.getList().size();
        // 静默补齐失败（返回空）时保留已有内容，不要把好不容易出的一两部也清掉
        if (size == 0 && mRefillPending) {
            mRefillPending = false;
            mBinding.swipeLayout.setRefreshing(false);
            return;
        }
        mBinding.progressLayout.showContent(first, size);
        mBinding.swipeLayout.setRefreshing(false);
        mScroller.endLoading(result);
        if (size > 0) {
            mRetry = 0;
            // 补齐拿到更多影片时覆盖之前的一两部残缺结果
            if (first && mRefillPending) {
                mRefillPending = false;
                if (size > mAdapter.getItemCount()) mAdapter.clear();
            }
            addVideo(result);
            if (size >= 4) mRefill = 0;
            // 冷启动时分类源还没扫描完，首屏可能只出一两部：稍后静默重取，源补齐后自动补满
            if (first && size < 4 && getTypeId().startsWith("aggregate_") && mRefill < 3) {
                mRefill++;
                mRefillPending = true;
                mBinding.recycler.postDelayed(this::refill, 2500L);
            }
            return;
        }
        // 分类页在首页扫描完成前就创建过，拿到的是空结果：切回来时自动重试，避免一直「这里什么都没有」
        if (first && getTypeId().startsWith("aggregate_") && mRetry < 5) {
            mRetry++;
            mBinding.progressLayout.showProgress();
            mBinding.recycler.postDelayed(() -> {
                if (isAdded()) getVideo(getTypeId(), "1");
            }, 1500L);
        }
    }

    private void refill() {
        if (!isAdded()) {
            mRefillPending = false;
            return;
        }
        mViewModel.categoryContent(getKey(), getTypeId(), "1", true, mExtends);
    }

    private int mRetry;
    private int mRefill;
    private boolean mRefillPending;

    @Override
    public void setUserVisibleHint(boolean isVisibleToUser) {
        super.setUserVisibleHint(isVisibleToUser);
        // ViewPager 切到该分类时如果还是空页，主动再取一次（源可能刚就绪）
        if (isVisibleToUser && mAdapter != null && !isHome()
                && getTypeId().startsWith("aggregate_") && mAdapter.getItemCount() == 0 && mRetry < 5) {
            mRetry++;
            getVideo();
        }
    }

    private final java.util.Set<String> mNames = new java.util.HashSet<>();

    private void addVideo(Result result) {
        Style style = result.getVod().getStyle(getStyle());
        if (!style.equals(mAdapter.getStyle())) setStyle(style);
        // 同一部片可能在翻页/不同线路重复返回，按片名去重后再追加，避免列表出现两条一样的
        java.util.List<Vod> unique = new java.util.ArrayList<>(result.getList().size());
        for (Vod item : result.getList()) {
            if (mNames.add(uniqueName(item.getName()))) unique.add(item);
        }
        mAdapter.addAll(unique, this::checkMore);
    }

    private static String uniqueName(String name) {
        return name == null ? "" : name.replaceAll("[\\s\\u3000]+", "").toLowerCase(java.util.Locale.ROOT);
    }

    private void checkMore() {
        mBinding.recycler.post(() -> mScroller.checkMore(mBinding.recycler));
    }

    public void scrollToTop() {
        mBinding.recycler.smoothScrollToPosition(0);
    }

    public void setFilter(String key, Value value) {
        if (value.isSelected()) mExtends.put(key, value.getV());
        else mExtends.remove(key);
        onRefresh();
    }

    public List<Filter> getFilters() {
        return getParent().getType().getFilters().stream().map(this::copyFilter).toList();
    }

    private Filter copyFilter(Filter filter) {
        Filter copy = filter.copy();
        Value selected = mExtends.containsKey(copy.getKey()) ? Value.create(mExtends.get(copy.getKey())) : null;
        copy.getValue().forEach(value -> value.setSelected(value.equals(selected)));
        return copy;
    }

    @Override
    public void onRefresh() {
        if (isHome()) getHome();
        else getVideo();
    }

    @Override
    public boolean onLoadMore(String page) {
        if (isHome() && Setting.isAggregateHome()) {
            // 首页首屏已经用「电影」置顶池铺满，滚动继续翻同一个池子的下一页，保证有内容
            getVideo(AggregateCatalog.MOVIE_ID, page);
            return true;
        }
        if (isHome()) return false;
        getVideo(getTypeId(), page);
        return true;
    }

    @Override
    public void onItemClick(Vod item) {
        if (item.isAction()) {
            mViewModel.action(getKey(), item.getAction());
        } else if (item.isFolder()) {
            getParent().openFolder(item.getId(), mExtends);
        } else {
            if (com.fongmi.android.tv.setting.Setting.isAggregateHome() && getKey().equals(VodConfig.get().getHome().getKey()) && !item.getSiteKey().isEmpty()) VideoActivity.startAggregateByName(requireActivity(), item.getSiteKey(), item.getId(), item.getName(), item.getPic());
            else if (com.fongmi.android.tv.setting.Setting.isDoubanHome() && getKey().equals(VodConfig.get().getHome().getKey())) VideoActivity.startCatalog(requireActivity(), item);
            else if (getSite().isIndex()) SearchActivity.start(requireActivity(), item.getName());
            else VideoActivity.startAggregateByName(requireActivity(), getKey(), item.getId(), item.getName(), item.getPic(), isFolder() ? item.getName() : null);
        }
    }

    @Override
    public boolean onLongClick(Vod item) {
        if (item.isAction() || item.isFolder()) return false;
        SearchActivity.start(requireActivity(), item.getName());
        return true;
    }
}
