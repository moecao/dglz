package androidx.media3.common.text;

import androidx.annotation.Nullable;
import androidx.media3.common.TrackSelectionOverride;

import java.util.List;

public final class SubtitleSelectionState {

    public static final SubtitleSelectionState EMPTY = new SubtitleSelectionState(null, null, List.of());

    @Nullable public final TrackSelectionOverride primarySelection;
    @Nullable public final TrackSelectionOverride activeSecondarySelection;
    public final List<TrackSelectionOverride> items;
    public final List<TrackSelectionOverride> secondaryCandidates;
    @Nullable public final TrackSelectionOverride requestedSecondarySelection;
    public final boolean secondaryPromotedToPrimary;

    public SubtitleSelectionState(@Nullable TrackSelectionOverride primarySelection,
                                  @Nullable TrackSelectionOverride activeSecondarySelection,
                                  List<TrackSelectionOverride> items) {
        this.primarySelection = primarySelection;
        this.activeSecondarySelection = activeSecondarySelection;
        this.items = items;
        this.secondaryCandidates = items;
        this.requestedSecondarySelection = activeSecondarySelection;
        this.secondaryPromotedToPrimary = false;
    }

    public boolean isPrimary(TrackSelectionOverride selection) {
        return primarySelection != null && primarySelection.equals(selection);
    }

    public boolean isActiveSecondary(TrackSelectionOverride selection) {
        return activeSecondarySelection != null && activeSecondarySelection.equals(selection);
    }
}
