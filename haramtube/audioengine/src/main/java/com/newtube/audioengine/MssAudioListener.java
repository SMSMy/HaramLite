package com.newtube.audioengine;

/** Lifecycle callbacks emitted by {@link MssAudioSink} on the main thread. */
public interface MssAudioListener {
    void onFirstOutputAvailable(int generation);

    void onProcessingFailure(Throwable failure, int generation);

    /**
     * Called when music removal is requested on a format MSS cannot filter (for example mono,
     * surround, or an unsupported sample rate) so the sink is passing audio through unmodified.
     */
    default void onPassthroughActive(int generation) {
    }
}
