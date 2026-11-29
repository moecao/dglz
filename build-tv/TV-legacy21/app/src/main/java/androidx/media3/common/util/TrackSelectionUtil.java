package androidx.media3.common.util;

import androidx.media3.common.C;
import androidx.media3.common.Player;
import androidx.media3.common.TrackSelectionParameters;
import java.util.List;

public final class TrackSelectionUtil {

    private TrackSelectionUtil() {}

    public static boolean cycleTrack(Player player, int trackType, boolean reverse, boolean includeDisabled) {
        return false;
    }

    public static boolean cycleTrack(Player player, int trackType, List<String> trackIds, boolean reverse, boolean includeDisabled) {
        return false;
    }

    public static boolean setTrackTypeDisabled(Player player, int trackType, boolean disabled) {
        TrackSelectionParameters params = player.getTrackSelectionParameters().buildUpon().setTrackTypeDisabled(trackType, disabled).build();
        player.setTrackSelectionParameters(params);
        return true;
    }

    public static boolean resetTrackSelection(Player player, int trackType) {
        TrackSelectionParameters params = player.getTrackSelectionParameters().buildUpon().clearOverridesOfType(trackType).setTrackTypeDisabled(trackType, false).build();
        player.setTrackSelectionParameters(params);
        return true;
    }

    public static boolean selectTrack(Player player, int trackType, String trackId) {
        return false;
    }
}
