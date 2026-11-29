package androidx.media3.exoplayer.text;

import androidx.annotation.Nullable;
import androidx.media3.common.Format;
import androidx.media3.common.MediaItem;
import androidx.media3.common.Player;
import androidx.media3.common.text.SubtitleContent;
import androidx.media3.mpvplayer.MpvSubtitleContentLoader;

/** Stub: 字幕转录（外挂字幕预加载）功能在此构建中禁用。 */
public final class SubtitleTranscriptSession {

    public void setLoader(MpvSubtitleContentLoader loader) {
    }

    public void setPlayer(Player player) {
    }

    public void setPreloadMediaItem(@Nullable MediaItem mediaItem) {
    }

    public SubtitleTranscript forMediaItem(MediaItem mediaItem) {
        return new SubtitleTranscript();
    }

    public SubtitleContent getContent(Format format, long timeMs) {
        return SubtitleContent.UNSUPPORTED;
    }

    public void setContentEnabled(boolean enabled) {
    }

    public boolean canRetryContent(Format format) {
        return false;
    }

    public void retryContent(Format format) {
    }

    public void close() {
    }
}
