package androidx.media3.mpvplayer;

import android.content.Context;
import androidx.media3.datasource.DataSource;
import java.io.File;

public final class MpvPlayerConfig {
    public static final class Builder {
        public Builder setDataSourceFactory(DataSource.Factory factory) { return this; }
        public Builder setDefaultFontDirectories(File dir1, File dir2) { return this; }
        public Builder addConfigDirectory(File dir) { return this; }
        public Builder addAndroidDefaults(MpvAndroidOptions options) { return this; }
        public Builder addPreInitStringOption(String name, String value) { return this; }
        public Builder addTlsCaFileFromAsset(Context context, String asset, File file) { return this; }
        public Builder addAndroidSubtitleOptions(Context context, MpvSubtitleOptions options) { return this; }
        public Builder addDiskCacheOptions(File dir, int seconds) { return this; }
        public Builder setMotionInterpolationFps(int fps) { return this; }
        public MpvPlayerConfig build() { return new MpvPlayerConfig(); }
    }
}
