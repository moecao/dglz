package com.fongmi.android.tv.playback.vod;

import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;

import java.util.List;

public interface VodDataSource {

    void detailContent(String key, String id);

    void detailContent(String key, String id, boolean builtin);

    /**
     * 聚合线路预取：同步拉取某个候选源的详情，供后台线程调用。
     */
    Result aggregateDetail(String key, String id) throws Exception;

    void cancelContent();

    void playerContent(VodPlayRequest request);

    void resolveContent(VodPlayRequest request, Result result);

    void preloadContent(VodPlayRequest request);

    void cancelPreloadContent();

    void searchContent(List<Site> sites, String keyword, boolean quick);
}
