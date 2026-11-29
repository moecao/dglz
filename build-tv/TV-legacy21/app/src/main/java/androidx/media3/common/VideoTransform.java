package androidx.media3.common;

import java.util.Objects;

public final class VideoTransform {
    public static final VideoTransform DEFAULT = new VideoTransform(1f, 1f, 0f, 0f, 0f);
    public static final float MAX_SCALE = 4f;

    public final float scaleX;
    public final float scaleY;
    public final float translationX;
    public final float translationY;
    public final float rotation;

    public final float panX;
    public final float panY;

    public VideoTransform(float scaleX, float scaleY, float translationX, float translationY, float rotation) {
        this.scaleX = scaleX;
        this.scaleY = scaleY;
        this.translationX = translationX;
        this.translationY = translationY;
        this.rotation = rotation;
        this.panX = translationX;
        this.panY = translationY;
    }

    public VideoTransform(float scaleX, float scaleY, float panX, float panY) {
        this(scaleX, scaleY, panX, panY, 0f);
    }

    @Override
    public boolean equals(Object o) {
        if (this == o) return true;
        if (!(o instanceof VideoTransform)) return false;
        VideoTransform that = (VideoTransform) o;
        return Float.compare(that.scaleX, scaleX) == 0
                && Float.compare(that.scaleY, scaleY) == 0
                && Float.compare(that.translationX, translationX) == 0
                && Float.compare(that.translationY, translationY) == 0
                && Float.compare(that.rotation, rotation) == 0;
    }

    @Override
    public int hashCode() {
        return Objects.hash(scaleX, scaleY, translationX, translationY, rotation);
    }
}
