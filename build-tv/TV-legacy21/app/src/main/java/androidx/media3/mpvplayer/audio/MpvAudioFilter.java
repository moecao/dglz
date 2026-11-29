package androidx.media3.mpvplayer.audio;

public final class MpvAudioFilter {
    public static final MpvAudioFilter EMPTY = new MpvAudioFilter();

    public static final class Builder {
        public Builder append(String filter) { return this; }
        public Builder addDynamicNormalization(String id, double targetLevel, double range) { return this; }
        public Builder addCompressor(String id, float threshold, float ratio, float makeup, float mix) { return this; }
        public Builder addVolume(String id, double gain) { return this; }
        public Builder addEqualizer(String id, int frequency, double gain) { return this; }
        public Builder addLimiter(String id, double limit) { return this; }
        public Builder addRuntimeChannelMix(String id, float[][] matrix) { return this; }
        public MpvAudioFilter build() { return new MpvAudioFilter(); }
    }
}
