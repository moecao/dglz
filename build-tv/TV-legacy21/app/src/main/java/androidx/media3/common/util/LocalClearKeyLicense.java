package androidx.media3.common.util;

import androidx.annotation.Nullable;
import androidx.media3.common.MediaItem;

import java.util.Map;
import java.util.UUID;

/** Stub: ClearKey 本地 license 解析禁用，返回空映射。 */
public final class LocalClearKeyLicense {

    public LocalClearKeyLicense(byte[] bytes) {}

    public static Map<UUID, byte[]> parse(@Nullable MediaItem.DrmConfiguration drmConfiguration) {
        return Map.of();
    }

    public static Map<UUID, byte[]> parse(@Nullable String key) {
        return Map.of();
    }
}
