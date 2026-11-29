package androidx.media3.exoplayer;

public enum DecoderMode {
    AUTO,
    HARDWARE,
    SOFTWARE,
    FFMPEG;

    public static DecoderMode fromCommonDecoderMode(androidx.media3.common.DecoderMode mode) {
        if (mode == null) return AUTO;
        switch (mode) {
            case HARDWARE: return HARDWARE;
            case SOFTWARE: return SOFTWARE;
            case FFMPEG: return FFMPEG;
            default: return AUTO;
        }
    }

    public androidx.media3.common.DecoderMode toCommonDecoderMode() {
        switch (this) {
            case HARDWARE: return androidx.media3.common.DecoderMode.HARDWARE;
            case SOFTWARE: return androidx.media3.common.DecoderMode.SOFTWARE;
            case FFMPEG: return androidx.media3.common.DecoderMode.FFMPEG;
            default: return androidx.media3.common.DecoderMode.AUTO;
        }
    }
}
