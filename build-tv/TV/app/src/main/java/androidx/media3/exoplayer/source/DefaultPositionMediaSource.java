package androidx.media3.exoplayer.source;

import androidx.media3.common.Timeline;
import androidx.media3.common.util.UnstableApi;

@UnstableApi
public final class DefaultPositionMediaSource extends WrappingMediaSource {

    private final long defaultPositionMs;

    public DefaultPositionMediaSource(MediaSource mediaSource, long defaultPositionMs) {
        super(mediaSource);
        this.defaultPositionMs = defaultPositionMs;
    }

    public long getDefaultPositionMs() { return defaultPositionMs; }

    @Override
    protected void onChildSourceInfoRefreshed(Timeline timeline) {
        refreshSourceInfo(timeline);
    }
}
