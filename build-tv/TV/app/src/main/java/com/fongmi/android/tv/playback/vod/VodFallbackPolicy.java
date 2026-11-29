package com.fongmi.android.tv.playback.vod;

import com.fongmi.android.tv.api.config.VodConfig;
import com.fongmi.android.tv.bean.Flag;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.bean.Vod;
import com.fongmi.android.tv.utils.VodAggregator;
import com.fongmi.android.tv.utils.Notify;

import java.util.ArrayList;
import java.util.List;

class VodFallbackPolicy {

    private final VodPlaybackController controller;
    private final VodPlaybackState state;
    private final VodPlaybackHost host;
    private final VodDataSource dataSource;

    VodFallbackPolicy(VodPlaybackController controller, VodPlaybackState state, VodPlaybackHost host, VodDataSource dataSource) {
        this.controller = controller;
        this.state = state;
        this.host = host;
        this.dataSource = dataSource;
    }

    void playbackError() {
        fallbackToNextLineOrSource();
    }

    void emptyFlag() {
        fallbackToNextLineOrSource();
    }

    void emptyDetail() {
        if (state.isAggregate()) {
            fallbackToNextLineOrSource();
            return;
        }
        fallbackToNextSource(false);
    }

    void manualSwitchSource() {
        fallbackToNextSource(true);
    }

    /**
     * 聚合池里也没有可切源/线路时，尝试从预先种到 state.sources 的候选源队列里换一个源。
     * 不退出聚合模式（search() 会 cancelAggregateByName，我们不走那个）。
     * 成功返回 true，彻底无路返回 false。
     */
    boolean tryNextSourceFromSeed() {
        // state.sources 在 applyAggregateByName 里被种过（候选源列表），如果完全没有，
        // 说明严格同名 + fallback 模糊匹配都没命中任何其它源，真的无路可走
        if (!state.hasSources()) return false;
        if (!state.isAutoFallback()) state.setAutoFallback(true);
        nextSource();
        return true;
    }

    void search(String keyword, boolean autoFallback) {
        controller.onFallbackSearch();
        state.setSearchKeyword(keyword);
        state.setAutoFallback(autoFallback);
        state.setSelectFirstSource(autoFallback);
        host.onSearchStarted(keyword);
        dataSource.searchContent(getSearchableSites(), keyword, true);
    }

    void onSearchResult(Result result) {
        List<Vod> items = new ArrayList<>(result.getList());
        items.removeIf(this::mismatch);
        state.setSources(items);
        if (state.isSelectFirstSource() && state.hasSources()) nextSource();
        else host.renderSources(state.getSources());
        if (items.isEmpty()) {
            // 没有严格同名的其它源：提示用户手动选择，避免播出同名不同季的其它片子
            if (state.isAggregate()) Notify.show("没有找到同名的其它片源，请手动搜索");
            return;
        }
        host.onSearchResult();
    }

    private void fallbackToNextLineOrSource() {
        if (!host.isSiteChangeable() && !state.isAggregate()) return;
        if (fallbackToNextLine()) return;
        fallbackToNextSource(false);
    }

    private boolean fallbackToNextLine() {
        if (!state.hasFlags()) return false;
        if (state.isAggregate()) {
            // 加载中可能只有 pendingRequest，优先用请求对应的线路，避免选错线路
            Flag current = state.findFlag(host.getVodKey(), state.getActiveRequest());
            if (current == null) current = state.getFlag();
            state.failLine(current);
            Flag next = state.findFastestLine(current);
            if (next == null) return false;
            host.showSwitchLine(next);
            controller.selectLine(next);
            return true;
        }
        int position = state.getFlagPosition() + 1;
        if (position >= state.getFlags().size()) return false;
        Flag flag = state.getFlags().get(position);
        host.showSwitchLine(flag);
        controller.selectFlag(flag);
        return true;
    }

    private void fallbackToNextSource(boolean force) {
        if (!state.hasSources()) search(host.getVodName(), true);
        else if (state.isAutoFallback() || force) nextSource();
    }

    private void nextSource() {
        if (!state.hasSources()) return;
        Vod item = state.removeFirstSource();
        host.renderSources(state.getSources());
        host.showSwitchSource(item);
        state.addFailedId(host.getVodKey() + "#" + host.getVodId());
        state.addFailedId(host.getVodId());
        state.setSelectFirstSource(false);
        controller.fallbackSource(item);
    }

    private List<Site> getSearchableSites() {
        List<Site> sites = new ArrayList<>();
        for (Site site : VodConfig.get().getSites()) if (isPass(site)) sites.add(site);
        return sites;
    }

    private boolean isPass(Site item) {
        if (state.isAutoFallback() && !state.isAggregate() && !item.isChangeable()) return false;
        return item.isSearchable();
    }

    private boolean mismatch(Vod item) {
        if (host.getVodKey().equals(item.getSiteKey()) && host.getVodId().equals(item.getId())) return true;
        if (state.hasFailedId(item.getSiteKey() + "#" + item.getId())) return true;
        if (state.hasFailedId(item.getId())) return true;
        String keyword = state.getSearchKeyword();
        if (state.isAutoFallback()) {
            if (state.isAggregate()) {
                if (!VodAggregator.sameTitle(item.getName(), keyword)) return true;
                // 形态不一致（电影 ↔ 剧集）的候选直接排除，避免切到同名但不同类型的片子
                return !VodAggregator.kindCompatible(host.getVodMark(), item.getTypeName(), item.getRemarks());
            }
            return !item.getName().equals(keyword);
        }
        return !item.getName().contains(keyword);
    }
}
