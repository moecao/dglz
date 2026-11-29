package androidx.media3.exoplayer.source;

import androidx.annotation.Nullable;
import androidx.media3.common.MediaItem;
import androidx.media3.common.Timeline;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.DataSource;
import androidx.media3.exoplayer.drm.DrmSessionManagerProvider;
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy;

@UnstableApi
public final class ContentTypeResolvingMediaSource extends WrappingMediaSource {

    public ContentTypeResolvingMediaSource(MediaSource mediaSource) {
        super(mediaSource);
    }

    @Override
    protected void onChildSourceInfoRefreshed(Timeline timeline) {
        refreshSourceInfo(timeline);
    }

    public static final class Factory implements MediaSource.Factory {

        private final MediaSource.Factory mediaSourceFactory;
        private final DataSource.Factory dataSourceFactory;

        public Factory(MediaSource.Factory mediaSourceFactory, DataSource.Factory dataSourceFactory) {
            this.mediaSourceFactory = mediaSourceFactory;
            this.dataSourceFactory = dataSourceFactory;
        }

        @Override
        public MediaSource createMediaSource(MediaItem mediaItem) {
            return new ContentTypeResolvingMediaSource(mediaSourceFactory.createMediaSource(mediaItem));
        }

        @Override
        public int[] getSupportedTypes() {
            return mediaSourceFactory.getSupportedTypes();
        }

        @Override
        public Factory setDrmSessionManagerProvider(DrmSessionManagerProvider drmSessionManagerProvider) {
            mediaSourceFactory.setDrmSessionManagerProvider(drmSessionManagerProvider);
            return this;
        }

        @Override
        public Factory setLoadErrorHandlingPolicy(LoadErrorHandlingPolicy loadErrorHandlingPolicy) {
            mediaSourceFactory.setLoadErrorHandlingPolicy(loadErrorHandlingPolicy);
            return this;
        }
    }
}
