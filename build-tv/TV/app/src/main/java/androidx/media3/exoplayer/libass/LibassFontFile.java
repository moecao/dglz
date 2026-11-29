package androidx.media3.exoplayer.libass;

import java.io.File;

public final class LibassFontFile {
    public LibassFontFile(String path, String family) {}

    /** Returns the font family name read from {@code file}, or {@code null} when unavailable. */
    public static String getFamilyName(File file) throws java.io.IOException {
        if (file == null) return null;
        String name = file.getName();
        int dot = name.lastIndexOf('.');
        return dot > 0 ? name.substring(0, dot) : name;
    }
}
