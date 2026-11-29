package androidx.media3.mpvplayer;

import android.content.Context;
import androidx.media3.common.TrackSelectionParameters;
import androidx.media3.mpvplayer.audio.MpvAudioFilter;
import androidx.media3.mpvplayer.video.MpvVideoEqualizer;
import java.io.File;
import java.util.List;

public final class MpvPlayer {

    public static final int VIDEO_EFFECTS_SUPPORTED = 0;
    public static final int VIDEO_EFFECTS_UNSUPPORTED_DIRECT_DOLBY_VISION_OUTPUT = 1;
    public static final int AUDIO_EFFECTS_SUPPORTED = 0;
    public static final int AUDIO_EFFECTS_UNSUPPORTED_PASSTHROUGH = 1;

    public static boolean isAvailable() {
        return false;
    }

    public int getVideoEffectsSupport() {
        return VIDEO_EFFECTS_UNSUPPORTED_DIRECT_DOLBY_VISION_OUTPUT;
    }

    public int getAudioEffectsSupport() {
        return AUDIO_EFFECTS_UNSUPPORTED_PASSTHROUGH;
    }

    public boolean setAudioFilter(MpvAudioFilter filter) {
        return false;
    }

    public void setVideoEqualizer(MpvVideoEqualizer equalizer) {
    }

    public void setVideoDecoderMode(MpvDecoderMode mode) {
    }

    public void setSubtitleContentLoader(Object loader) {
    }

    public void setSubtitleOptions(MpvSubtitleOptions options) {
    }

    public void setTrackSelectionParameters(TrackSelectionParameters params) {
    }

    public TrackSelectionParameters getTrackSelectionParameters() {
        return null;
    }

    public void addListener(Object listener) {
    }

    public void play() {
    }

    public void pause() {
    }

    public void prepare() {
    }

    public void stop() {
    }

    public void release() {
    }

    public long getCurrentPosition() {
        return 0;
    }

    public long getDuration() {
        return 0;
    }

    public int getPlaybackState() {
        return 0;
    }

    public boolean isPlaying() {
        return false;
    }

    public boolean isLoading() {
        return false;
    }

    public void seekTo(long positionMs) {
    }

    public void setPlayWhenReady(boolean playWhenReady) {
    }

    public boolean getPlayWhenReady() {
        return false;
    }

    public Object getCurrentTracks() {
        return null;
    }

    public Object getPlayerError() {
        return null;
    }

    public void clearVideoSurface() {
    }

    public void setVideoSurfaceView(Object surfaceView) {
    }

    public void setVideoTextureView(Object textureView) {
    }

    public void setVolume(float volume) {
    }

    public float getVolume() {
        return 1f;
    }

    public void unloadScript(long id) {
    }

    public String getScriptData(String name) {
        return null;
    }

    public boolean setStartupScripts(java.util.Collection<File> scripts) {
        return false;
    }

    public boolean loadScript(String path, @androidx.annotation.Nullable ScriptLoadCallback onLoaded) {
        if (onLoaded != null) onLoaded.onLoaded(false, 0L);
        return false;
    }

    public interface ScriptLoadCallback {
        void onLoaded(boolean success, long clientId);
    }

    public String getInputBindings() {
        return "";
    }

    public boolean runScriptBinding(String binding) {
        return false;
    }

    public android.os.Looper getApplicationLooper() {
        return android.os.Looper.getMainLooper();
    }

    public void setLogListener(int logLevel, @androidx.annotation.Nullable LogListener listener) {
    }

    public interface LogListener {
        void onLogMessage(String prefix, int level, String text);
    }

    public com.google.common.util.concurrent.ListenableFuture<Void> setMotionInterpolationFps(int fps) {
        return com.google.common.util.concurrent.Futures.immediateFailedFuture(
                new UnsupportedOperationException("Motion interpolation is unavailable"));
    }

    public int getMotionInterpolationFps() {
        return 0;
    }

    public int getMotionInterpolationEffectiveTargetFps() {
        return 0;
    }

    public void addMotionInterpolationListener(Runnable listener) {
    }

    public void removeMotionInterpolationListener(Runnable listener) {
    }

    public boolean isMotionInterpolationSupported() {
        return false;
    }

    public boolean isMotionInterpolationUpdatePending() {
        return false;
    }

    public static String getFamilyName(File file) {
        return null;
    }

    public void setVerboseLoggingEnabled(boolean enabled) {
    }

    public int getAudioChannelCount() {
        return 2;
    }

    public void setAudioFilterListener(@androidx.annotation.Nullable java.util.function.Consumer<Boolean> listener) {
    }

    public void setAudioOutputListener(@androidx.annotation.Nullable Runnable listener) {
    }

    public boolean isVideoSharpnessSupported() {
        return false;
    }

    public void removeListener(Object listener) {
    }

    public void setSecondaryTextTrackSelectionOverride(
            @androidx.annotation.Nullable androidx.media3.common.TrackSelectionOverride override) {
    }

    public void resetSecondaryTextTrackSelection() {
    }

    public void setSecondaryTextTrackAutoSelectionEnabled(boolean enabled) {
    }

    public androidx.media3.common.text.SubtitleSelectionState getSubtitleSelectionState() {
        return androidx.media3.common.text.SubtitleSelectionState.EMPTY;
    }

    public androidx.media3.common.text.SubtitleContent getSubtitleContentForSelection(
            androidx.media3.common.TrackSelectionOverride selection) {
        return androidx.media3.common.text.SubtitleContent.UNSUPPORTED;
    }

    public androidx.media3.common.text.SubtitleOffsets getSubtitleOffsets() {
        return new androidx.media3.common.text.SubtitleOffsets(0, 0);
    }

    public void setSubtitleOffsets(androidx.media3.common.text.SubtitleOffsets offsets) {
    }

    public void setSubtitleContentEnabled(boolean enabled) {
    }

    public boolean canRetrySubtitleContent(androidx.media3.common.Format format) {
        return false;
    }

    public void retrySubtitleContent(androidx.media3.common.Format format) {
    }

    public androidx.media3.common.MediaItem getCurrentMediaItem() {
        return null;
    }

    public boolean addSubtitle(androidx.media3.common.MediaItem.SubtitleConfiguration configuration) {
        return false;
    }

    public MpvDecoderMode getVideoDecoderMode() {
        return MpvDecoderMode.AUTO;
    }

    public void setDiscDataSourceFactory(@androidx.annotation.Nullable androidx.media3.datasource.DataSource.Factory factory) {
    }

    public void setMediaItem(androidx.media3.common.MediaItem item, long startPositionMs) {
    }

    public static final class Builder {
        public Builder(Context context) {
        }

        public Builder setVideoDecoderMode(MpvDecoderMode mode) {
            return this;
        }

        public Builder setConfig(MpvPlayerConfig config) {
            return this;
        }

        public MpvPlayer build() {
            return new MpvPlayer();
        }
    }
}
