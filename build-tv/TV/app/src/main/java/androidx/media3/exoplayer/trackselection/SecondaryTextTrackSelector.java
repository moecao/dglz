package androidx.media3.exoplayer.trackselection;

import android.content.Context;

/**
 * Delegating TrackSelector.Factory. Fongmi's real implementation creates a
 * selector that handles a secondary text track; here we just delegate to the
 * wrapped factory so playback still works with the primary track only.
 */
public final class SecondaryTextTrackSelector {

    public static final class Factory implements TrackSelector.Factory {

        private final TrackSelector.Factory delegate;

        public Factory(TrackSelector.Factory delegate) {
            this.delegate = delegate;
        }

        @Override
        public TrackSelector createTrackSelector(Context context) {
            return delegate.createTrackSelector(context);
        }
    }
}
