package androidx.media3.exoplayer.iso;

import android.content.Context;
import android.os.CancellationSignal;

/** Placeholder for the Blu-ray disc navigation runtime (disabled in this build). */
public final class BdjRuntime {

    private BdjRuntime() {
    }

    /** Prepares the BD-J runtime and returns the installed version code. */
    public static long prepare(Context context, CancellationSignal signal) throws Exception {
        if (signal != null) signal.throwIfCanceled();
        return 0L;
    }

    /** Returns the current BD-J runtime status. */
    public static Status getStatus(Context context) {
        return new Status();
    }

    public static final class Status {
        public final boolean restartRequired = false;

        public Status() {
        }
    }
}
