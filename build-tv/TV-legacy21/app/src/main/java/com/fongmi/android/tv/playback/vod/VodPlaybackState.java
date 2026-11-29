package com.fongmi.android.tv.playback.vod;

import android.os.SystemClock;
import android.text.TextUtils;

import androidx.annotation.Nullable;
import androidx.media3.common.MediaMetadata;

import com.fongmi.android.tv.bean.Episode;
import com.fongmi.android.tv.bean.Flag;
import com.fongmi.android.tv.bean.History;
import com.fongmi.android.tv.bean.Result;
import com.fongmi.android.tv.bean.Vod;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

public class VodPlaybackState {

    /** 失败线路冷却时间，超时后重新参与自动切线 */
    private static final long LINE_FAIL_COOLDOWN_MS = 60 * 1000L;

    private final Set<String> failedIds;
    private final Map<String, Long> failedLines;
    private final List<Vod> sources;
    private final List<Flag> flags;
    private VodPlayRequest pendingRequest;
    private VodPlayRequest playingRequest;
    private Flag pendingFlag;
    private MediaMetadata playbackMetadata;
    private PreloadEntry preload;
    private Result quality;
    private History history;
    private String detailKey;
    private String detailId;
    private String searchKeyword;
    private int qualityPosition;
    private boolean selectFirstSource;
    private boolean autoFallback;
    private boolean aggregate;
    private boolean useParse;
    private boolean builtin;

    public VodPlaybackState() {
        this.failedIds = new HashSet<>();
        this.failedLines = new HashMap<>();
        this.sources = new ArrayList<>();
        this.flags = new ArrayList<>();
        this.quality = Result.empty();
        this.detailKey = "";
        this.detailId = "";
        this.searchKeyword = "";
    }

    public void reset() {
        failedIds.clear();
        failedLines.clear();
        sources.clear();
        flags.clear();
        pendingFlag = null;
        clearPlayRequest();
        playbackMetadata = null;
        clearPreload();
        quality = Result.empty();
        history = null;
        detailKey = "";
        detailId = "";
        searchKeyword = "";
        qualityPosition = 0;
        selectFirstSource = false;
        autoFallback = false;
        aggregate = false;
        useParse = false;
        builtin = false;
    }

    void addFailedId(String id) {
        if (id != null && !id.isEmpty()) failedIds.add(id);
    }

    boolean hasFailedId(String id) {
        return id != null && failedIds.contains(id);
    }

    private static String lineKey(Flag flag) {
        return (flag == null ? "" : flag.getSourceKey() + "|" + flag.getSourceId() + "|" + flag.getFlag());
    }

    void failLine(Flag flag) {
        if (flag != null) failedLines.put(lineKey(flag), SystemClock.elapsedRealtime() + LINE_FAIL_COOLDOWN_MS);
    }

    /**
     * 线路失败后进入冷却期，冷却结束可重新参与自动切线。
     */
    boolean isLineFailed(Flag flag) {
        if (flag == null) return false;
        String key = lineKey(flag);
        Long expireAt = failedLines.get(key);
        if (expireAt == null) return false;
        if (SystemClock.elapsedRealtime() < expireAt) return true;
        failedLines.remove(key);
        return false;
    }

    void clearFailedLines() {
        failedLines.clear();
    }

    /**
     * 在全源线路池中找当前线路之后的下一条可用线路（跳过已失败线路）。
     */
    @Nullable
    Flag findNextLine(@Nullable Flag current) {
        if (flags.isEmpty()) return null;
        int start = current == null ? -1 : flags.indexOf(current);
        for (int pass = 0; pass < 2; pass++) {
            int from = pass == 0 ? start + 1 : 0;
            int to = pass == 0 ? flags.size() : Math.max(start, 0);
            for (int i = from; i < to; i++) {
                Flag line = flags.get(i);
                if (isLineFailed(line) || line.getEpisodes().isEmpty()) continue;
                return line;
            }
            if (current == null) break;
        }
        return null;
    }

    /**
     * 在全源线路池中找速度最快且可用的线路。
     * 线路池已按源搜索速度升序排列，因此从池头取第一条未失败、非当前、且有集数的线路即可。
     */
    @Nullable
    Flag findFastestLine(@Nullable Flag current) {
        for (Flag line : flags) {
            if (line == current || sameLine(line, current)) continue;
            if (isLineFailed(line) || line.getEpisodes().isEmpty()) continue;
            return line;
        }
        return null;
    }

    /**
     * 判断是否同一条线路（同源同名旗标），避免聚合池重建后引用不同导致把自己当备选线路。
     */
    private static boolean sameLine(Flag line, @Nullable Flag current) {
        if (current == null) return false;
        if (!TextUtils.equals(line.getFlag(), current.getFlag())) return false;
        if (!line.hasSource() && !current.hasSource()) return true;
        return TextUtils.equals(line.getSourceKey(), current.getSourceKey())
                && TextUtils.equals(line.getSourceId(), current.getSourceId());
    }

    @Nullable
    Flag getPendingFlag() {
        return pendingFlag;
    }

    void setPendingFlag(@Nullable Flag pendingFlag) {
        this.pendingFlag = pendingFlag;
    }

    List<Vod> getSources() {
        return sources;
    }

    void setSources(List<Vod> items) {
        sources.clear();
        sources.addAll(items);
    }

    Vod removeFirstSource() {
        return sources.remove(0);
    }

    boolean hasSources() {
        return !sources.isEmpty();
    }

    List<Flag> getFlags() {
        return flags;
    }

    void setFlags(List<Flag> items) {
        flags.clear();
        flags.addAll(items);
    }

    boolean hasFlags() {
        return !flags.isEmpty();
    }

    int getFlagPosition() {
        for (int i = 0; i < flags.size(); i++) if (flags.get(i).isSelected()) return i;
        return 0;
    }

    Flag getFlag() {
        return flags.get(getFlagPosition());
    }

    Episode getEpisode() {
        Flag flag = getFlag();
        int position = flag.getPosition();
        return flag.getEpisodes().get(position >= 0 && position < flag.getEpisodes().size() ? position : 0);
    }

    boolean hasEpisode() {
        return hasFlags() && !getFlag().getEpisodes().isEmpty();
    }

    Episode getRelativeEpisode(int offset) {
        Flag flag = getFlag();
        List<Episode> episodes = flag.getEpisodes();
        int position = Math.clamp(flag.getPosition() + offset, 0, episodes.size() - 1);
        return episodes.get(position);
    }

    @Nullable
    Episode findEpisode(String key, VodPlayRequest request) {
        if (request == null) return null;
        for (Flag flag : flags) {
            Episode episode = findEpisode(key, flag, request);
            if (episode != null) return episode;
        }
        return null;
    }

    @Nullable
    Episode findEpisode(String key, Flag flag, VodPlayRequest request) {
        if (flag == null || request == null) return null;
        if (flag.hasSource() && !android.text.TextUtils.equals(flag.getSourceKey(), key)) return null;
        for (Episode episode : flag.getEpisodes()) if (request.matches(key, flag, episode)) return episode;
        return null;
    }

    @Nullable
    Flag findFlag(String key, VodPlayRequest request) {
        if (request == null) return null;
        for (Flag flag : flags) if (findEpisode(key, flag, request) != null) return flag;
        return null;
    }

    Result getQuality() {
        return quality;
    }

    void setQuality(Result quality) {
        this.quality = quality;
    }

    int getQualityPosition() {
        return qualityPosition;
    }

    void setQualityPosition(int qualityPosition) {
        this.qualityPosition = qualityPosition;
    }

    History getHistory() {
        return history;
    }

    void setHistory(History history) {
        this.history = history;
    }

    boolean isDetailRequested(String key, String id) {
        return detailKey.equals(key) && detailId.equals(id);
    }

    void setDetailRequest(String key, String id) {
        detailKey = key == null ? "" : key;
        detailId = id == null ? "" : id;
    }

    VodPlayRequest getPendingRequest() {
        return pendingRequest;
    }

    void setPendingRequest(VodPlayRequest pendingRequest) {
        this.pendingRequest = pendingRequest;
        this.playingRequest = null;
    }

    VodPlayRequest getPlayingRequest() {
        return playingRequest;
    }

    void setPlayingRequest(VodPlayRequest playingRequest) {
        this.playingRequest = playingRequest;
        this.pendingRequest = null;
    }

    @Nullable
    VodPlayRequest getActiveRequest() {
        return pendingRequest != null ? pendingRequest : playingRequest;
    }

    void clearPlayRequest() {
        pendingRequest = null;
        playingRequest = null;
    }

    @Nullable
    PreloadEntry getPreload() {
        return preload;
    }

    void beginPreload(VodPlayRequest request) {
        preload = new PreloadEntry(request, null);
    }

    void completePreload(Result result) {
        if (preload != null) preload = new PreloadEntry(preload.request(), result);
    }

    @Nullable
    PreloadEntry consumePreload(String key, Flag flag, Episode episode) {
        if (preload == null || preload.isPending() || !preload.request().matches(key, flag, episode)) return null;
        PreloadEntry result = preload;
        clearPreload();
        return result;
    }

    void clearPreload() {
        preload = null;
    }

    @Nullable
    MediaMetadata getPlaybackMetadata() {
        return playbackMetadata;
    }

    void setPlaybackMetadata(MediaMetadata playbackMetadata) {
        this.playbackMetadata = playbackMetadata;
    }

    boolean isSelectFirstSource() {
        return selectFirstSource;
    }

    void setSelectFirstSource(boolean selectFirstSource) {
        this.selectFirstSource = selectFirstSource;
    }

    boolean isAutoFallback() {
        return autoFallback;
    }

    void setAutoFallback(boolean autoFallback) {
        this.autoFallback = autoFallback;
    }

    boolean isAggregate() {
        return aggregate;
    }

    void setAggregate(boolean aggregate) {
        this.aggregate = aggregate;
    }

    boolean isUseParse() {
        return useParse;
    }

    boolean isBuiltin() {
        return builtin;
    }

    void setBuiltin(boolean builtin) {
        this.builtin = builtin;
    }

    void setUseParse(boolean useParse) {
        this.useParse = useParse;
    }

    String getSearchKeyword() {
        return searchKeyword;
    }

    void setSearchKeyword(String searchKeyword) {
        this.searchKeyword = searchKeyword == null ? "" : searchKeyword;
    }

    record PreloadEntry(VodPlayRequest request, @Nullable Result result) {

        boolean isPending() {
            return result == null;
        }
    }
}
