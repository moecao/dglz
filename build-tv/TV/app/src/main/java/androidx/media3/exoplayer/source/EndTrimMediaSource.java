package androidx.media3.exoplayer.source;

import androidx.media3.common.C;
import androidx.media3.common.Timeline;
import androidx.media3.common.util.UnstableApi;

/** Wraps a {@link MediaSource} and tracks an optional end trim duration. */
@UnstableApi
public final class EndTrimMediaSource extends WrappingMediaSource {

    private long endTrimMs;
    private long originalDurationMs = C.TIME_UNSET;

    public EndTrimMediaSource(MediaSource mediaSource, long endTrimMs) {
        super(mediaSource);
        this.endTrimMs = endTrimMs;
    }

    public void setEndTrimDurationMs(long endTrimMs) {
        this.endTrimMs = endTrimMs;
    }

    public boolean isEndTrimActive() {
        return endTrimMs > 0;
    }

    public long getOriginalDurationMs() {
        return originalDurationMs;
    }

    @Override
    protected void onChildSourceInfoRefreshed(Timeline timeline) {
        if (timeline.getWindowCount() > 0) {
            originalDurationMs = timeline.getWindow(0, new Timeline.Window()).getDurationMs();
        }
        refreshSourceInfo(timeline);
    }
}
