package com.fongmi.android.tv.server.process;

import androidx.media3.common.MediaMetadata;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.player.PlaybackSnapshot;
import com.fongmi.android.tv.server.Nano;
import com.fongmi.android.tv.server.Server;
import com.fongmi.android.tv.server.impl.Process;
import com.fongmi.android.tv.service.PlaybackService;
import com.google.gson.JsonObject;

import java.util.Map;
import java.util.Objects;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import fi.iki.elonen.NanoHTTPD.IHTTPSession;
import fi.iki.elonen.NanoHTTPD.Response;

public class Media implements Process {

    @Override
    public boolean isRequest(IHTTPSession session, String url) {
        return url.startsWith("/media");
    }

    @Override
    public Response doResponse(IHTTPSession session, String url, Map<String, String> files) {
        PlaybackService service = Server.get().getService();
        if (service == null) return Nano.ok("{}");
        // 用 CountDownLatch 代替 CompletableFuture：避免 Android 5/6 上缺少该 API 导致崩溃
        CountDownLatch latch = new CountDownLatch(1);
        AtomicReference<String> result = new AtomicReference<>("{}");
        App.post(() -> {
            try {
                result.set(build(PlaybackSnapshot.capture(service.player())).toString());
            } finally {
                latch.countDown();
            }
        });
        try {
            if (!latch.await(3, TimeUnit.SECONDS)) return Nano.ok("{}");
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return Nano.ok("{}");
        }
        return Nano.ok(result.get());
    }

    private JsonObject build(PlaybackSnapshot snapshot) {
        if (snapshot.released()) return new JsonObject();
        MediaMetadata meta = snapshot.playingMetadata();
        JsonObject result = new JsonObject();
        result.addProperty("state", snapshot.state());
        result.addProperty("speed", snapshot.speed());
        result.addProperty("duration", snapshot.duration());
        result.addProperty("position", snapshot.position());
        result.addProperty("url", snapshot.url());
        result.addProperty("title", Objects.toString(meta.title, ""));
        result.addProperty("artist", Objects.toString(meta.artist, ""));
        result.addProperty("artwork", Objects.toString(meta.artworkUri, ""));
        return result;
    }
}
