package com.fongmi.android.tv.player.effect.video;

import androidx.media3.common.Effect;
import androidx.media3.common.VideoFrameProcessor;
import androidx.media3.effect.ColorToneAdjustEffect;
import androidx.media3.effect.DetailAdjustEffect;
import androidx.media3.effect.VideoAdjustment;
import androidx.media3.exoplayer.ExoPlayer;

import java.util.List;

public final class ExoVideoEffectController {

    private static final boolean AVAILABLE = checkAvailable();

    private final ColorToneAdjustEffect colorTone;
    private final DetailAdjustEffect detail;
    private final List<Effect> effects;
    private boolean configured;

    public ExoVideoEffectController() {
        this.colorTone = new ColorToneAdjustEffect();
        this.detail = new DetailAdjustEffect();
        this.effects = List.of(colorTone, detail);
    }

    public static boolean isAvailable() {
        return AVAILABLE;
    }

    private static boolean checkAvailable() {
        try {
            // 与 ExoPlayerImpl.setVideoEffects 的依赖检查完全一致（类 + 构造器），
            // R8 裁剪掉构造器时同样视为不可用，避免反射抛 NoSuchMethodException
            Class.forName("androidx.media3.effect.SingleInputVideoGraph$Factory")
                    .getConstructor(androidx.media3.common.VideoFrameProcessor.Factory.class);
            return true;
        } catch (ClassNotFoundException | NoSuchMethodException e) {
            return false;
        }
    }

    public void apply(ExoPlayer player, VideoEffectProfile profile) {
        if (!AVAILABLE || profile.isNoOp()) {
            clear(player);
            return;
        }
        VideoAdjustment adjustment = profile.toAdjustment();
        colorTone.setAdjustment(adjustment);
        detail.setAdjustment(adjustment);
        if (!configured) {
            player.setVideoEffects(effects);
            configured = true;
        } else if (!player.getPlayWhenReady()) {
            player.setVideoEffects(VideoFrameProcessor.REDRAW);
        }
    }

    public void clear(ExoPlayer player) {
        if (!configured) return;
        player.setVideoEffects(List.of());
        configured = false;
    }
}
