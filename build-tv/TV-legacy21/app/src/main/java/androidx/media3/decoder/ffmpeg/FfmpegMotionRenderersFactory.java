package androidx.media3.decoder.ffmpeg;

import android.content.Context;

import androidx.media3.exoplayer.DefaultRenderersFactory;

public class FfmpegMotionRenderersFactory extends DefaultRenderersFactory {

    public FfmpegMotionRenderersFactory(Context context, int motionFps, int maxWidth, boolean enableMotion) {
        super(context);
    }

    public FfmpegMotionRenderersFactory setDecoderManager(Object decoderManager) { return this; }
}
