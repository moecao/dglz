package com.fongmi.android.tv.playback.vod;

import com.fongmi.android.tv.bean.Vod;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * 跨 Activity 传递聚合候选源。
 * 直接把几十个 Vod 塞进 Intent 会触发 TransactionTooLargeException（data parcel size 超过 1MB），
 * 因此只传 token，真正的数据放在进程内缓存里。
 */
public final class AggregateSourceStash {

    private static final int MAX = 4;
    private static final Map<String, List<Vod>> CACHE = new LinkedHashMap<>();
    private static int seq;

    private AggregateSourceStash() {
    }

    public static synchronized String put(List<Vod> items) {
        String token = "agg:" + (++seq);
        CACHE.put(token, new ArrayList<>(items));
        while (CACHE.size() > MAX) CACHE.remove(CACHE.keySet().iterator().next());
        return token;
    }

    public static synchronized List<Vod> get(String token) {
        if (token == null || token.isEmpty()) return null;
        List<Vod> items = CACHE.get(token);
        return items == null ? null : new ArrayList<>(items);
    }
}
