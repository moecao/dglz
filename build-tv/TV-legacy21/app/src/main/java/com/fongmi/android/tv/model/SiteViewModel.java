package com.fongmi.android.tv.model;

import android.os.SystemClock;

import androidx.lifecycle.LiveData;
import androidx.lifecycle.MutableLiveData;
import androidx.lifecycle.ViewModel;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.Constant;
import com.fongmi.android.tv.api.AggregateCatalog;
import com.fongmi.android.tv.api.DoubanCatalog;
import com.fongmi.android.tv.api.SiteApi;
import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.setting.Setting;
import com.fongmi.android.tv.utils.Notify;
import com.fongmi.android.tv.utils.Util;

import java.util.HashMap;
import java.util.List;
import java.util.concurrent.Callable;

public class SiteViewModel extends ViewModel {

    private final MutableLiveData<Result> result;
    private final MutableLiveData<Result> search;
    private final MutableLiveData<Result> action;
    private final MutableLiveData<List<com.fongmi.android.tv.bean.Class>> types;
    private final Runnable catalogListener;

    private final ViewModelTaskRunner<TaskType> tasks;
    private final ViewModelSearchRunner searches;

    public SiteViewModel() {
        result = new MutableLiveData<>();
        search = new MutableLiveData<>();
        action = new MutableLiveData<>();
        types = new MutableLiveData<>();
        tasks = new ViewModelTaskRunner<>(TaskType.class);
        searches = new ViewModelSearchRunner();
        // 聚合首页后台补全分类后，主动刷新芯片列表（不触发首屏重新请求）
        catalogListener = () -> types.postValue(AggregateCatalog.getTypes());
        AggregateCatalog.addListener(catalogListener);
    }

    public LiveData<List<com.fongmi.android.tv.bean.Class>> getTypes() {
        return types;
    }

    public LiveData<Result> getResult() {
        return result;
    }

    public LiveData<Result> getSearch() {
        return search;
    }

    public LiveData<Result> getAction() {
        return action;
    }

    public SiteViewModel init() {
        search.setValue(null);
        result.setValue(null);
        action.setValue(null);
        return this;
    }

    public void homeContent() {
        execute(TaskType.RESULT, result, () -> {
            if (Setting.isAggregateHome()) {
                // 手机端等电影池铺满一页再返回，首屏就有整页影片；TV 端保持瞬时首页
                Result home = Util.isLeanback() ? AggregateCatalog.homeContent() : AggregateCatalog.homeContentRich();
                // 聚合源全部不可用时退回当前首页源，避免空白首页
                if (home.getTypes().isEmpty() && home.getList().isEmpty()) return SiteApi.homeContent(VodConfig.get().getHome());
                return home;
            }
            if (Setting.isDoubanHome()) return DoubanCatalog.homeContent();
            return SiteApi.homeContent(VodConfig.get().getHome());
        });
    }

    public void categoryContent(String key, String tid, String page, boolean filter, HashMap<String, String> extend) {
        execute(TaskType.RESULT, result, () -> {
            // aggregate_ 前缀只可能来自聚合分类，不再要求 key 必须等于首页源，避免切换芯片时走错分支
            if (Setting.isAggregateHome() && tid.startsWith("aggregate_")) return AggregateCatalog.categoryContent(tid, page);
            if (Setting.isDoubanHome() && key.equals(VodConfig.get().getHome().getKey())) return DoubanCatalog.categoryContent(tid, page);
            return SiteApi.categoryContent(key, tid, page, filter, extend);
        });
    }

    public void action(String key, String act) {
        execute(TaskType.ACTION, action, () -> SiteApi.action(key, act));
    }

    public void detailContent(String key, String id) {
        execute(TaskType.RESULT, result, () -> SiteApi.detailContent(key, id));
    }

    public void searchContent(Site site, String keyword, boolean quick, String page) {
        execute(TaskType.RESULT, result, new SearchTask(site, keyword, quick, page));
    }

    public void searchContent(List<Site> sites, String keyword, boolean quick) {
        searches.start(sites, site -> new SearchTask(site, keyword, quick, "1"), search::postValue);
    }

    private void execute(TaskType type, MutableLiveData<Result> liveData, Callable<Result> callable) {
        tasks.execute(type, Constant.TIMEOUT_VOD, callable, liveData::postValue, error -> handleError(type, liveData, error));
    }

    private void handleError(TaskType type, MutableLiveData<Result> liveData, Throwable error) {
        String message = Notify.getError(error);
        liveData.postValue(message != null ? Result.error(message) : Result.empty());
        if (type == TaskType.RESULT && message != null) App.post(() -> Notify.show(message));
        error.printStackTrace();
    }

    public void stopSearch() {
        searches.stop();
    }

    @Override
    protected void onCleared() {
        AggregateCatalog.removeListener(catalogListener);
        stopSearch();
        tasks.cancelAll();
    }

    private record SearchTask(Site site, String keyword, boolean quick, String page) implements Callable<Result> {

        @Override
        public Result call() throws Exception {
            if (quick && !site.isQuickSearch()) return Result.empty();
            // 每个源单独计时，回调时按该源自身耗时计算测速
            long start = SystemClock.elapsedRealtime();
            Result result = SiteApi.searchContent(site, keyword, quick, page);
            long cost = SystemClock.elapsedRealtime() - start;
            for (Vod vod : result.getList()) vod.setSpeedMs(cost);
            return result;
        }
    }

    private enum TaskType {RESULT, ACTION}
}
