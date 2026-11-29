package androidx.media3.common;

public interface DiscMenuController {

    enum OpenResult {
        OPENED,
        DISMISSED,
        FAILED,
        RUNTIME_MISSING,
        UNAVAILABLE,
        TIMED_OUT
    }

    interface OpenCallback {
        void onOpenResult(OpenResult result);
    }

    default boolean isActive() {
        return false;
    }

    default void setEnabled(boolean enabled) {
    }

    default boolean sendAction(String action) {
        return false;
    }

    default boolean supportsPointer() {
        return false;
    }

    default boolean isNavigationPlayback() {
        return false;
    }

    default boolean open(String action, OpenCallback callback) {
        return false;
    }

    default void close() {
    }
}
