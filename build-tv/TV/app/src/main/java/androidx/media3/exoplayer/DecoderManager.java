package androidx.media3.exoplayer;

import android.content.Context;

import androidx.media3.common.Player;
import androidx.media3.exoplayer.trackselection.DecodeTrackSelector;

public final class DecoderManager {
    private DecoderMode audioMode;
    private DecoderMode videoMode;

    public DecoderManager(DecoderMode audioMode, DecoderMode videoMode) {
        this.audioMode = audioMode;
        this.videoMode = videoMode;
    }

    public DecodeTrackSelector createTrackSelector(Context context) {
        return new DecodeTrackSelector(context);
    }

    public void attach(Player player) {
    }

    public void detach() {
    }

    public void selectAudioDecoder(DecoderMode mode) {
        this.audioMode = mode;
    }

    public void selectVideoDecoder(DecoderMode mode) {
        this.videoMode = mode;
    }

    public DecoderMode getAudioMode() { return audioMode; }
    public DecoderMode getVideoMode() { return videoMode; }
}
