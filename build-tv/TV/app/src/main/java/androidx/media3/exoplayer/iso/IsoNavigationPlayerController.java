package androidx.media3.exoplayer.iso;

import android.content.Context;

import androidx.annotation.Nullable;
import androidx.media3.common.DiscMenuController;
import androidx.media3.common.Player;
import androidx.media3.datasource.DataSource;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.source.MediaSource;

/**
 * Disc-menu (Blu-ray/DVD navigation) controller placeholder.
 *
 * <p>The vendored media3 build does not include the native disc menu runtime, so this controller
 * only forwards the player and passes media sources through unchanged.
 */
public final class IsoNavigationPlayerController implements DiscMenuController {

    private final ExoPlayer player;

    public IsoNavigationPlayerController(ExoPlayer player) {
        this.player = player;
    }

    public Player getPlayer() {
        return player;
    }

    public boolean isStarted() {
        return false;
    }

    public MediaSource prepareMediaSource(Context context, MediaSource source,
            @Nullable DataSource.Factory dataSourceFactory) {
        return source;
    }

    @Override
    public void close() {
    }
}
