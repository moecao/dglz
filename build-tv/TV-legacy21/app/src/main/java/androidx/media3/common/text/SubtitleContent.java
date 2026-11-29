package androidx.media3.common.text;

import java.util.List;

public final class SubtitleContent {

    public enum State {
        LOADING,
        COMPLETE,
        PARTIAL,
        TRUNCATED,
        ERROR,
        UNSUPPORTED,
        UNAVAILABLE,
        TIMED_OUT
    }

    public static final class Entry {
        public long startTimeUs;
        public long endTimeUs;
        public String text = "";
        public boolean image;
        public Object subtitle;

        public Entry() {
        }

        public Entry(long startTimeUs, long endTimeUs, String text, boolean image) {
            this.startTimeUs = startTimeUs;
            this.endTimeUs = endTimeUs;
            this.text = text;
            this.image = image;
        }
    }

    public static final SubtitleContent LOADING = new SubtitleContent(State.LOADING, List.of());
    public static final SubtitleContent UNSUPPORTED = new SubtitleContent(State.UNSUPPORTED, List.of());
    public static final SubtitleContent ZERO = new SubtitleContent(State.COMPLETE, List.of());

    public final State state;
    public final List<Entry> entries;

    public SubtitleContent(State state, List<Entry> entries) {
        this.state = state;
        this.entries = entries;
    }
}
