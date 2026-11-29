package androidx.media3.mpvplayer;

public final class MpvSubtitleOptions {
    public static final class Builder {
        public Builder setFontsDirectory(String dir) { return this; }
        public Builder setPosition(double position) { return this; }
        public Builder setVerticalOffset(float offset) { return this; }
        public Builder setScale(float scale) { return this; }
        public Builder setBitmapSubtitleBrightness(float brightness) { return this; }
        public Builder setSecondarySubtitlePosition(double position) { return this; }
        public Builder setSecondaryVerticalOffset(double offset) { return this; }
        public Builder setSecondaryAssStyleOverride(boolean override) { return this; }
        public Builder setFontFamily(String family) { return this; }
        public Builder setCustomStyle(int fg, int bg, int edgeType, int edgeColor, float edgeWidth, float shadow) { return this; }
        public Builder setSystemCaptionStyle() { return this; }
        public Builder setDefaultStyle(int fg, int bg, int edgeType, int edgeColor, float edgeWidth, float shadow) { return this; }
        public MpvSubtitleOptions build() { return new MpvSubtitleOptions(); }
    }
}
