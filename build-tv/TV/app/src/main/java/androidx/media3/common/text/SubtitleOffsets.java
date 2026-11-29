package androidx.media3.common.text;

public final class SubtitleOffsets {

    public static final SubtitleOffsets ZERO = new SubtitleOffsets(0, 0);

    public final long primaryMs;
    public final long secondaryMs;

    public SubtitleOffsets(long primaryMs, long secondaryMs) {
        this.primaryMs = primaryMs;
        this.secondaryMs = secondaryMs;
    }

    @Override
    public boolean equals(Object o) {
        if (this == o) return true;
        if (!(o instanceof SubtitleOffsets)) return false;
        SubtitleOffsets that = (SubtitleOffsets) o;
        return primaryMs == that.primaryMs && secondaryMs == that.secondaryMs;
    }

    @Override
    public int hashCode() {
        return (int) (primaryMs * 31 + secondaryMs);
    }
}
