package androidx.media3.mpvplayer;

import androidx.media3.common.DecoderMode;

public final class MpvDecoderMode {

    public static final MpvDecoderMode AUTO = new MpvDecoderMode();

    public static MpvDecoderMode fromCommonDecoderMode(DecoderMode mode) {
        return AUTO;
    }

    public static MpvDecoderMode fromCommonDecoderMode(int mode) {
        return AUTO;
    }

    public DecoderMode toCommonDecoderMode() {
        return DecoderMode.AUTO;
    }
}
