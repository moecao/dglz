package androidx.media3.mpvplayer;

import androidx.annotation.Nullable;

import java.io.File;
import java.util.Set;

/** Stub inspector for mpv configuration files. */
public final class MpvConfigFileInspector {

    public MpvConfigFileInspector(File mpvDirectory) {
    }

    @Nullable
    public File readSubtitleFontsDirectory() {
        return null;
    }

    public Set<String> getEffectiveOptionNames(CharSequence content) {
        return Set.of();
    }
}
