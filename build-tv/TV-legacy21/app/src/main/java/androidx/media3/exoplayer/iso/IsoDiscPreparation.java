package androidx.media3.exoplayer.iso;

import android.net.Uri;

import androidx.annotation.Nullable;
import androidx.media3.common.MediaItem;

/** Utilities for detecting ISO disc media items. */
public final class IsoDiscPreparation {

    private IsoDiscPreparation() {
    }

    /** Returns whether {@code mediaItem} points to a local ISO disc image. */
    public static boolean isIso(@Nullable MediaItem mediaItem) {
        if (mediaItem == null) {
            return false;
        }
        Uri uri = mediaItem.localConfiguration == null ? null : mediaItem.localConfiguration.uri;
        if (uri == null || uri.getPath() == null) {
            return false;
        }
        String path = uri.getPath().toLowerCase(java.util.Locale.US);
        return path.endsWith(".iso") || path.endsWith(".mpls") || path.endsWith(".ifo");
    }
}
