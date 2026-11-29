package androidx.media3.exoplayer.text;

import androidx.media3.common.text.CueGroup;

/**
 * Concrete no-op TextOutput used as a secondary text output sink.
 * The original Fongmi implementation renders a second subtitle track;
 * here it is intentionally inert so the player can be built without it.
 */
public class SecondaryTextOutput implements TextOutput {

    @Override
    public void onCues(CueGroup cueGroup) {
        // no-op
    }
}
