package androidx.media3.datasource;

import android.net.Uri;

public final class IsoUri {
    public static IsoUri parse(String uri) { return new IsoUri(); }
    public Uri getUri() { return null; }

    /** Returns {@code uri} with the given ISO edition index appended. */
    public static Uri withEditionIndex(Uri uri, int editionIndex) { return uri; }
}
