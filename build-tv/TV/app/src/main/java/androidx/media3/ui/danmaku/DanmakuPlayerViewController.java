package androidx.media3.ui.danmaku;

import android.content.Context;
import android.net.Uri;
import android.view.View;

import androidx.annotation.Nullable;
import androidx.media3.ui.PlayerView;

import java.util.List;

import okhttp3.OkHttpClient;

/**
 * Forwards danmaku commands to the {@link androidx.media3.ui.danmaku.DanmakuController}
 * owned by the bound {@link PlayerView}.
 */
public final class DanmakuPlayerViewController {

    @Nullable private PlayerView playerView;
    @Nullable private Uri source;
    @Nullable private OkHttpClient client;
    @Nullable private DanmakuConfig config;
    private boolean enabled = true;

    public DanmakuPlayerViewController() {}

    public DanmakuPlayerViewController(Context context) {}

    public View getView() { return null; }

    public void setPlayer(Object player) {}

    public void setDanmaku(Danmaku danmaku) {}

    public void bind(PlayerView playerView) {
        if (this.playerView == playerView) return;
        this.playerView = playerView;
        if (playerView == null) return;
        if (client != null) playerView.setDanmakuOkHttpClient(client);
        if (config != null) playerView.setDanmakuConfig(config);
        playerView.setDanmakuEnabled(enabled);
        playerView.setDanmakuSource(source);
    }

    public void setOkHttpClient(OkHttpClient client) {
        this.client = client;
        if (playerView != null) playerView.setDanmakuOkHttpClient(client);
    }

    public void setEnabled(boolean enabled) {
        this.enabled = enabled;
        if (playerView != null) playerView.setDanmakuEnabled(enabled);
    }

    public void setConfig(DanmakuConfig config) {
        this.config = config;
        if (playerView != null) playerView.setDanmakuConfig(config);
    }

    public void setDataSource(@Nullable Uri uri) {
        source = uri;
        if (playerView != null) playerView.setDanmakuSource(uri);
    }

    public void show() {}

    public void hide() {}

    public void post(Danmaku danmaku) {}

    public List<Danmaku> getItems() { return List.of(); }

    public void sendNow(String text) {
        if (playerView != null) playerView.sendDanmaku(text);
    }

    public void close() {
        if (playerView != null) playerView.setDanmakuSource(null);
        source = null;
        playerView = null;
    }
}
