package androidx.media3.datasource;

import androidx.media3.datasource.cache.Cache;

public final class ProgressiveIsoCache {
    public static DataSource.Factory withDiskCache(DataSource.Factory upstream, Cache cache) {
        return upstream;
    }
}
