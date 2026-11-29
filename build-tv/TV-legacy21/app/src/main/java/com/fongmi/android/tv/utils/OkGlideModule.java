package com.fongmi.android.tv.utils;

import android.app.ActivityManager;
import android.content.Context;
import android.util.Log;

import androidx.annotation.NonNull;

import com.bumptech.glide.Glide;
import com.bumptech.glide.GlideBuilder;
import com.bumptech.glide.Registry;
import com.bumptech.glide.annotation.GlideModule;
import com.bumptech.glide.integration.okhttp3.OkHttpUrlLoader;
import com.bumptech.glide.load.DecodeFormat;
import com.bumptech.glide.load.engine.DiskCacheStrategy;
import com.bumptech.glide.load.engine.executor.GlideExecutor;
import com.bumptech.glide.load.engine.cache.InternalCacheDiskCacheFactory;
import com.bumptech.glide.load.engine.bitmap_recycle.LruBitmapPool;
import com.bumptech.glide.load.engine.cache.LruResourceCache;
import com.bumptech.glide.load.model.GlideUrl;
import com.bumptech.glide.module.AppGlideModule;
import com.bumptech.glide.request.RequestOptions;
import com.github.catvod.net.OkHttp;

import java.io.InputStream;

@GlideModule
public class OkGlideModule extends AppGlideModule {

    @Override
    public void applyOptions(@NonNull Context context, @NonNull GlideBuilder builder) {
        builder.setLogLevel(Log.ERROR);
        // 加大内存缓存与磁盘缓存，第二次打开列表时封面直接来自缓存，无需重新请求
        int memoryClass = ((ActivityManager) context.getSystemService(Context.ACTIVITY_SERVICE)).getLargeMemoryClass();
        int cacheSize = Math.min(memoryClass * 1024 * 1024 / 4, 256 * 1024 * 1024);
        builder.setMemoryCache(new LruResourceCache(cacheSize));
        builder.setBitmapPool(new LruBitmapPool(cacheSize));
        builder.setDiskCache(new InternalCacheDiskCacheFactory(context, "image_cache", 256L * 1024 * 1024));
        // 手机端尽量吃满多核：解码线程数按 CPU 核心数放大，封面并发拉取/解码更快
        int cores = Runtime.getRuntime().availableProcessors();
        int threads = Math.max(4, Math.min(cores * 2, 12));
        builder.setSourceExecutor(GlideExecutor.newSourceExecutor(threads, "glide-source", GlideExecutor.UncaughtThrowableStrategy.IGNORE));
        builder.setDiskCacheExecutor(GlideExecutor.newDiskCacheExecutor(Math.max(2, Math.min(cores, 4)), "glide-disk", GlideExecutor.UncaughtThrowableStrategy.IGNORE));
        builder.setDefaultRequestOptions(new RequestOptions().diskCacheStrategy(DiskCacheStrategy.AUTOMATIC).skipMemoryCache(false).format(DecodeFormat.PREFER_RGB_565));
    }

    @Override
    public void registerComponents(@NonNull Context context, @NonNull Glide glide, Registry registry) {
        registry.replace(GlideUrl.class, InputStream.class, new OkHttpUrlLoader.Factory(OkHttp.client()));
    }
}