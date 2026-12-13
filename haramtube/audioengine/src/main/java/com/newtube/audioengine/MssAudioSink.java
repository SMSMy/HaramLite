package com.newtube.audioengine;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import androidx.annotation.Nullable;
import androidx.media3.common.C;
import androidx.media3.common.Format;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.audio.AudioSink;
import androidx.media3.exoplayer.audio.ForwardingAudioSink;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;

/**
 * Decouples asynchronous MSS worker production from {@code DefaultAudioSink}'s synchronous drain-before-input loop.
 */
@UnstableApi
public final class MssAudioSink extends ForwardingAudioSink {
    private static final String TAG = "MssAudioPipe";
    private static final int PCM_FRAME_BYTES = MssDsp.CHANNELS * Short.BYTES;
    private static final long TARGET_PIPELINE_LEAD_US = 7_000_000L;
    private static final int OUTPUT_SLICE_DURATION_MS = 40;
    private static final int MAX_QUEUED_OUTPUT_BYTES = 8 * 1024 * 1024;
    private static final long DISCONTINUITY_THRESHOLD_US = 200_000L;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final Object lock = new Object();
    private final ArrayDeque<ByteBuffer> readyChunks = new ArrayDeque<>();
    private final ArrayDeque<TimestampAnchor> timestampAnchors = new ArrayDeque<>();
    private final MssAudioWorker.Model model;

    private int queuedOutputBytes;
    @Nullable
    private MssAudioWorker worker;

    private volatile boolean enabled;
    private volatile float playbackSpeed = 1f;
    private volatile boolean failed;
    private volatile int generation;
    @Nullable
    private volatile MssAudioProcessor.Listener listener;
    @Nullable
    private volatile Runnable wakeupCallback;

    @Nullable
    private Format configuredInputFormat;
    private int configuredSampleRate;
    private boolean supportedInputFormat;
    @Nullable
    private Format pendingFormat;
    private boolean pendingFormatSupported;
    private int pendingSampleRate;
    private boolean activeFiltering;
    private boolean inputEnded;
    private boolean eosForwardedToDelegate;
    private boolean pendingInputDiscontinuity;
    private boolean hasWrittenToDelegateInGeneration;
    private boolean hasPassedThroughInGeneration;
    private boolean starvationLogged;

    private long acceptedInputFrames;
    private long drainedToDelegateFrames;
    private long inputAnchorFrame;
    private long inputAnchorPtsUs = C.TIME_UNSET;
    private long outputAnchorFrame;
    private long outputAnchorPtsUs = C.TIME_UNSET;

    @Nullable
    private ByteBuffer currentReadChunk;
    @Nullable
    private ByteBuffer pendingDelegateBuffer;
    private long pendingDelegatePtsUs = C.TIME_UNSET;
    private long pendingDelegateFrames;

    public MssAudioSink(Context context, AudioSink delegate) {
        this(delegate, new MssAudioWorker.Model() {
            private final Context appContext = context.getApplicationContext();

            @Override
            public void prepare() throws Exception {
                MssModelEngine.instance().prepare(appContext);
            }

            @Override
            public float[] removeMusic(float[] analysisBlock, int sampleGeneration) {
                return MssModelEngine.instance().removeMusic(analysisBlock, sampleGeneration);
            }

            @Override
            public void reset(int sampleGeneration) {
                MssModelEngine.instance().resetState(sampleGeneration);
            }
        });
    }

    MssAudioSink(AudioSink delegate, MssAudioWorker.Model model) {
        super(delegate);
        this.model = model;
    }

    public void setListener(@Nullable MssAudioProcessor.Listener listener) {
        this.listener = listener;
    }

    public void setWakeupCallback(@Nullable Runnable wakeupCallback) {
        this.wakeupCallback = wakeupCallback;
    }

    public boolean isEnabled() {
        return enabled;
    }

    public boolean isFilteringRequested() {
        return enabled && playbackSpeed <= 2f && !failed;
    }

    public boolean isBypassedForSpeed() {
        return enabled && playbackSpeed > 2f;
    }

    public int generation() {
        return generation;
    }

    public void setEnabled(boolean enabled) {
        if (this.enabled == enabled) {
            return;
        }
        this.enabled = enabled;
        notifyWakeup();
    }

    public void setPlaybackSpeed(float speed) {
        if (!(speed > 0f) || playbackSpeed == speed) {
            return;
        }
        playbackSpeed = speed;
    }

    @Override
    public void configure(Format inputFormat, int specifiedBufferSize, @Nullable int[] outputChannels)
            throws ConfigurationException {
        super.configure(inputFormat, specifiedBufferSize, outputChannels);
        boolean supported = isSupportedFormat(inputFormat, outputChannels);
        int sampleRate = inputFormat.sampleRate;
        boolean idle = acceptedInputFrames == 0
                && pendingDelegateBuffer == null
                && currentReadChunk == null
                && !hasWrittenToDelegateInGeneration
                && !hasPassedThroughInGeneration
                && !inputEnded
                && !eosForwardedToDelegate
                && isReadyQueueEmpty();
        if (idle) {
            applyFormatImmediate(inputFormat, supported, sampleRate);
            return;
        }
        if (activeFiltering) {
            if (!supported || sampleRate != configuredSampleRate) {
                pendingFormat = inputFormat;
                pendingFormatSupported = supported;
                pendingSampleRate = sampleRate;
                if (worker != null && !inputEnded) {
                    inputEnded = true;
                    worker.finish(generation);
                }
            } else {
                configuredInputFormat = inputFormat;
            }
            return;
        }
        int previousSampleRate = configuredSampleRate;
        configuredInputFormat = inputFormat;
        supportedInputFormat = supported;
        if (!supported) {
            stopWorker();
            configuredSampleRate = 0;
        } else {
            configuredSampleRate = sampleRate;
            if (worker == null || sampleRate != previousSampleRate) {
                stopWorker();
                worker = createWorker(sampleRate);
            }
        }
    }

    @Override
    public void handleDiscontinuity() {
        if (!activeFiltering) {
            super.handleDiscontinuity();
            return;
        }
        pendingInputDiscontinuity = true;
    }

    @Override
    public boolean handleBuffer(ByteBuffer buffer, long presentationTimeUs, int encodedAccessUnitCount)
            throws InitializationException, WriteException {
        if (isIdleAtGenerationStart()) {
            boolean shouldFilter = supportedInputFormat && isFilteringRequested();
            if (shouldFilter != activeFiltering) {
                activeFiltering = shouldFilter;
                if (activeFiltering && worker == null && supportedInputFormat && configuredSampleRate > 0) {
                    worker = createWorker(configuredSampleRate);
                }
            }
        }

        if (!activeFiltering) {
            hasPassedThroughInGeneration = true;
            return super.handleBuffer(buffer, presentationTimeUs, encodedAccessUnitCount);
        }

        drainOutput();

        if (pendingFormat != null) {
            if (isDrainedForFormatSwitch()) {
                completePendingFormatSwitch();
                if (!activeFiltering) {
                    return super.handleBuffer(buffer, presentationTimeUs, encodedAccessUnitCount);
                }
            } else {
                return false;
            }
        }

        if (failed || !isFilteringRequested()) {
            return false;
        }

        int bytes = buffer.remaining();
        if (bytes == 0) {
            return true;
        }
        if ((bytes & (PCM_FRAME_BYTES - 1)) != 0) {
            failOpen(new IllegalArgumentException("Stereo PCM input is not frame aligned"));
            return false;
        }
        if (worker == null || configuredSampleRate <= 0) {
            return false;
        }

        long maxLeadFrames = usToFrames(TARGET_PIPELINE_LEAD_US, configuredSampleRate);
        long inFlightFrames = acceptedInputFrames - drainedToDelegateFrames;
        if (inFlightFrames >= maxLeadFrames) {
            return false;
        }

        ByteBuffer source = buffer.duplicate().order(ByteOrder.LITTLE_ENDIAN);
        short[] copy = new short[bytes / Short.BYTES];
        for (int i = 0; i < copy.length; i++) {
            copy[i] = source.getShort();
        }
        int currentGeneration = generation;
        if (!worker.offer(copy, currentGeneration)) {
            return false;
        }

        int inputFrames = bytes / PCM_FRAME_BYTES;
        recordInputAnchor(presentationTimeUs);
        acceptedInputFrames += inputFrames;
        buffer.position(buffer.limit());
        return true;
    }

    public void drainOutput() throws InitializationException, WriteException {
        if (!activeFiltering || configuredSampleRate <= 0) {
            return;
        }
        int maxSliceFrames = Math.max(1, (configuredSampleRate * OUTPUT_SLICE_DURATION_MS) / 1000);
        while (true) {
            if (pendingDelegateBuffer != null) {
                if (!super.handleBuffer(pendingDelegateBuffer, pendingDelegatePtsUs, 1)) {
                    return;
                }
                drainedToDelegateFrames += pendingDelegateFrames;
                hasWrittenToDelegateInGeneration = true;
                starvationLogged = false;
                pendingDelegateBuffer = null;
                pendingDelegatePtsUs = C.TIME_UNSET;
                pendingDelegateFrames = 0;
            }

            applyPendingOutputAnchors();

            if (currentReadChunk == null || !currentReadChunk.hasRemaining()) {
                int remainingReadyBytes;
                int remainingChunks;
                synchronized (lock) {
                    currentReadChunk = readyChunks.pollFirst();
                    if (currentReadChunk != null) {
                        queuedOutputBytes -= currentReadChunk.remaining();
                    }
                    remainingReadyBytes = queuedOutputBytes;
                    remainingChunks = readyChunks.size();
                }
                if (currentReadChunk == null) {
                    maybeLogStarvation();
                    return;
                }
                long nextSlicePtsUs = outputAnchorPtsUs == C.TIME_UNSET ? 0L
                        : outputAnchorPtsUs + framesToUs(
                                drainedToDelegateFrames - outputAnchorFrame, configuredSampleRate);
                long leadMs = framesToMs(acceptedInputFrames - drainedToDelegateFrames, configuredSampleRate);
                long chunkTailMs = bytesToMs(currentReadChunk.remaining() + remainingReadyBytes,
                        configuredSampleRate);
                Log.i(TAG, "sink_drain gen=" + generation
                        + " acceptedFrames=" + acceptedInputFrames
                        + " drainedFrames=" + drainedToDelegateFrames
                        + " leadMs=" + leadMs
                        + " outQueueMs=" + chunkTailMs
                        + " outChunks=" + remainingChunks
                        + " slicePtsMs=" + (nextSlicePtsUs / 1000L));
            }

            int availableFrames = currentReadChunk.remaining() / PCM_FRAME_BYTES;
            if (availableFrames <= 0) {
                currentReadChunk = null;
                continue;
            }
            int sliceFrames = Math.min(availableFrames, maxSliceFrames);
            TimestampAnchor nextAnchor = timestampAnchors.peekFirst();
            if (nextAnchor != null && nextAnchor.frameOffset > drainedToDelegateFrames) {
                long framesUntilAnchor = nextAnchor.frameOffset - drainedToDelegateFrames;
                if (framesUntilAnchor < sliceFrames) {
                    sliceFrames = (int) framesUntilAnchor;
                }
            }
            int sliceBytes = sliceFrames * PCM_FRAME_BYTES;
            int startPos = currentReadChunk.position();
            ByteBuffer slice = currentReadChunk.duplicate();
            slice.limit(startPos + sliceBytes);
            ByteBuffer sliceView = slice.slice().order(ByteOrder.LITTLE_ENDIAN);
            currentReadChunk.position(startPos + sliceBytes);
            if (!currentReadChunk.hasRemaining()) {
                currentReadChunk = null;
            }

            long basePtsUs = outputAnchorPtsUs == C.TIME_UNSET ? 0L : outputAnchorPtsUs;
            long slicePtsUs = basePtsUs + framesToUs(
                    drainedToDelegateFrames - outputAnchorFrame, configuredSampleRate);
            pendingDelegateBuffer = sliceView;
            pendingDelegatePtsUs = slicePtsUs;
            pendingDelegateFrames = sliceFrames;
        }
    }

    @Override
    public void playToEndOfStream() throws WriteException {
        if (!activeFiltering) {
            super.playToEndOfStream();
            return;
        }
        if (eosForwardedToDelegate) {
            super.playToEndOfStream();
            return;
        }
        if (!inputEnded) {
            inputEnded = true;
            if (worker != null) {
                worker.finish(generation);
            }
        }
        try {
            drainOutput();
        } catch (InitializationException failure) {
            Format errorFormat = failure.format != null ? failure.format
                    : (configuredInputFormat != null ? configuredInputFormat
                            : new Format.Builder().build());
            throw new WriteException(0, errorFormat, failure.isRecoverable);
        }
        boolean workerDone = worker == null || worker.isFinished(generation);
        if (pendingDelegateBuffer == null
                && (currentReadChunk == null || !currentReadChunk.hasRemaining())
                && isReadyQueueEmpty()
                && workerDone) {
            eosForwardedToDelegate = true;
            super.playToEndOfStream();
        }
    }

    @Override
    public boolean hasPendingData() {
        if (!activeFiltering) {
            return super.hasPendingData();
        }
        return super.hasPendingData()
                || pendingDelegateBuffer != null
                || (currentReadChunk != null && currentReadChunk.hasRemaining())
                || !isReadyQueueEmpty();
    }

    @Override
    public boolean isEnded() {
        if (!activeFiltering) {
            return super.isEnded();
        }
        return eosForwardedToDelegate && super.isEnded();
    }

    @Override
    public void flush() {
        if (acceptedInputFrames > 0 || activeFiltering) {
            Log.i(TAG, "sink_flush gen=" + generation
                    + " active=" + activeFiltering
                    + " acceptedFrames=" + acceptedInputFrames
                    + " drainedFrames=" + drainedToDelegateFrames);
        }
        super.flush();
        resetGenerationState();
        if (pendingFormat != null) {
            applyFormatImmediate(pendingFormat, pendingFormatSupported, pendingSampleRate);
        } else {
            activeFiltering = supportedInputFormat && isFilteringRequested();
        }
    }

    @Override
    public void reset() {
        super.reset();
        stopWorker();
        resetGenerationState();
        configuredInputFormat = null;
        configuredSampleRate = 0;
        supportedInputFormat = false;
        pendingFormat = null;
        activeFiltering = false;
    }

    @Override
    public void release() {
        super.release();
        stopWorker();
        resetGenerationState();
        configuredInputFormat = null;
        configuredSampleRate = 0;
        supportedInputFormat = false;
        pendingFormat = null;
        activeFiltering = false;
    }

    private boolean isIdleAtGenerationStart() {
        return acceptedInputFrames == 0
                && pendingDelegateBuffer == null
                && currentReadChunk == null
                && !hasWrittenToDelegateInGeneration
                && !hasPassedThroughInGeneration
                && !inputEnded
                && !eosForwardedToDelegate
                && pendingFormat == null
                && isReadyQueueEmpty();
    }

    private boolean isDrainedForFormatSwitch() {
        boolean workerDone = worker == null || worker.isFinished(generation);
        return pendingDelegateBuffer == null
                && (currentReadChunk == null || !currentReadChunk.hasRemaining())
                && isReadyQueueEmpty()
                && workerDone;
    }

    private void completePendingFormatSwitch() {
        Format nextFormat = pendingFormat;
        boolean nextSupported = pendingFormatSupported;
        int nextRate = pendingSampleRate;
        resetGenerationState();
        if (nextFormat != null) {
            applyFormatImmediate(nextFormat, nextSupported, nextRate);
        }
    }

    private void applyFormatImmediate(Format inputFormat, boolean supported, int sampleRate) {
        configuredInputFormat = inputFormat;
        supportedInputFormat = supported;
        pendingFormat = null;
        if (!supported) {
            stopWorker();
            configuredSampleRate = 0;
            activeFiltering = false;
            return;
        }
        if (worker == null || sampleRate != configuredSampleRate) {
            stopWorker();
            worker = createWorker(sampleRate);
            configuredSampleRate = sampleRate;
        }
        activeFiltering = isFilteringRequested();
    }

    private MssAudioWorker createWorker(int sampleRate) {
        return new MssAudioWorker(sampleRate, generation, model, new MssAudioWorker.Listener() {
            @Override
            public boolean onOutput(ByteBuffer pcm, int sampleGeneration) {
                int chunkBytes = pcm.remaining();
                int totalBytes;
                int chunkCount;
                synchronized (lock) {
                    if (sampleGeneration != generation) {
                        return true;
                    }
                    if (queuedOutputBytes + chunkBytes > MAX_QUEUED_OUTPUT_BYTES) {
                        return false;
                    }
                    readyChunks.addLast(pcm);
                    queuedOutputBytes += chunkBytes;
                    totalBytes = queuedOutputBytes;
                    chunkCount = readyChunks.size();
                }
                Log.i(TAG, "sink_enqueue gen=" + sampleGeneration
                        + " chunkBytes=" + chunkBytes
                        + " outQueueBytes=" + totalBytes
                        + " outQueueMs=" + bytesToMs(totalBytes, sampleRate)
                        + " outChunks=" + chunkCount);
                notifyWakeup();
                return true;
            }

            @Override
            public void onFirstOutput(int sampleGeneration) {
                notifyWakeup();
                mainHandler.post(() -> {
                    MssAudioProcessor.Listener current = listener;
                    if (current != null && sampleGeneration == generation) {
                        current.onFirstOutputAvailable(sampleGeneration);
                    }
                });
            }

            @Override
            public void onFailure(int sampleGeneration, Throwable failure) {
                boolean matched;
                synchronized (lock) {
                    matched = sampleGeneration == generation;
                    if (matched) {
                        failed = true;
                        enabled = false;
                        readyChunks.clear();
                        queuedOutputBytes = 0;
                    }
                }
                if (!matched) {
                    return;
                }
                Log.e(TAG, "worker_failed gen=" + sampleGeneration, failure);
                notifyWakeup();
                mainHandler.post(() -> {
                    MssAudioProcessor.Listener current = listener;
                    if (current != null) {
                        current.onProcessingFailure(failure, sampleGeneration);
                    }
                });
            }

            @Override
            public void onFinished(int sampleGeneration) {
                notifyWakeup();
            }
        });
    }

    private void recordInputAnchor(long presentationTimeUs) {
        if (acceptedInputFrames == 0) {
            inputAnchorFrame = 0;
            inputAnchorPtsUs = presentationTimeUs;
            outputAnchorFrame = 0;
            outputAnchorPtsUs = presentationTimeUs;
            pendingInputDiscontinuity = false;
            return;
        }
        long expectedPtsUs = inputAnchorPtsUs
                + framesToUs(acceptedInputFrames - inputAnchorFrame, configuredSampleRate);
        if (pendingInputDiscontinuity
                || Math.abs(presentationTimeUs - expectedPtsUs) > DISCONTINUITY_THRESHOLD_US) {
            timestampAnchors.addLast(new TimestampAnchor(acceptedInputFrames, presentationTimeUs, true));
            inputAnchorFrame = acceptedInputFrames;
            inputAnchorPtsUs = presentationTimeUs;
            pendingInputDiscontinuity = false;
        }
    }

    private void applyPendingOutputAnchors() {
        while (!timestampAnchors.isEmpty()) {
            TimestampAnchor head = timestampAnchors.peekFirst();
            if (head == null || head.frameOffset > drainedToDelegateFrames) {
                break;
            }
            timestampAnchors.pollFirst();
            outputAnchorFrame = head.frameOffset;
            outputAnchorPtsUs = head.ptsUs;
            if (head.discontinuity && hasWrittenToDelegateInGeneration) {
                super.handleDiscontinuity();
            }
        }
    }

    private void maybeLogStarvation() {
        if (hasWrittenToDelegateInGeneration && !inputEnded && !starvationLogged) {
            starvationLogged = true;
            long inQueueBytes = worker != null ? worker.queuedInputBytes() : 0L;
            Log.w(TAG, "sink_starve gen=" + generation
                    + " acceptedFrames=" + acceptedInputFrames
                    + " drainedFrames=" + drainedToDelegateFrames
                    + " delegateHasPending=" + super.hasPendingData()
                    + " workerInQueueBytes=" + inQueueBytes);
        }
    }

    private void resetGenerationState() {
        generation++;
        failed = false;
        inputEnded = false;
        eosForwardedToDelegate = false;
        pendingInputDiscontinuity = false;
        hasWrittenToDelegateInGeneration = false;
        hasPassedThroughInGeneration = false;
        starvationLogged = false;
        acceptedInputFrames = 0;
        drainedToDelegateFrames = 0;
        inputAnchorFrame = 0;
        inputAnchorPtsUs = C.TIME_UNSET;
        outputAnchorFrame = 0;
        outputAnchorPtsUs = C.TIME_UNSET;
        timestampAnchors.clear();
        currentReadChunk = null;
        pendingDelegateBuffer = null;
        pendingDelegatePtsUs = C.TIME_UNSET;
        pendingDelegateFrames = 0;
        synchronized (lock) {
            readyChunks.clear();
            queuedOutputBytes = 0;
        }
        if (worker != null) {
            worker.flush(generation);
        }
    }

    private void failOpen(Throwable failure) {
        int failedGeneration = generation;
        enabled = false;
        failed = true;
        Log.e(TAG, "sink_fail_open gen=" + failedGeneration, failure);
        super.flush();
        resetGenerationState();
        activeFiltering = false;
        MssAudioProcessor.Listener current = listener;
        if (current != null) {
            mainHandler.post(() -> current.onProcessingFailure(failure, failedGeneration));
        }
    }

    private void stopWorker() {
        if (worker != null) {
            worker.close();
            worker = null;
        }
        synchronized (lock) {
            readyChunks.clear();
            queuedOutputBytes = 0;
        }
    }

    private boolean isReadyQueueEmpty() {
        synchronized (lock) {
            return readyChunks.isEmpty();
        }
    }

    private void notifyWakeup() {
        Runnable callback = wakeupCallback;
        if (callback != null) {
            callback.run();
        }
    }

    private static boolean isSupportedFormat(Format format, @Nullable int[] outputChannels) {
        if (!MimeTypes.AUDIO_RAW.equals(format.sampleMimeType)) {
            return false;
        }
        if (outputChannels != null && (outputChannels.length != 2
                || outputChannels[0] != 0 || outputChannels[1] != 1)) {
            return false;
        }
        boolean supportedRate = format.sampleRate == 32_000
                || format.sampleRate == 44_100 || format.sampleRate == 48_000;
        return supportedRate && format.channelCount == 2
                && format.pcmEncoding == C.ENCODING_PCM_16BIT;
    }

    private static long framesToUs(long frames, int sampleRate) {
        return (frames * 1_000_000L) / sampleRate;
    }

    private static long usToFrames(long durationUs, int sampleRate) {
        return (durationUs * sampleRate) / 1_000_000L;
    }

    private static long framesToMs(long frames, int sampleRate) {
        return sampleRate > 0 ? (frames * 1000L) / sampleRate : 0L;
    }

    private static long bytesToMs(int bytes, int sampleRate) {
        return sampleRate > 0 ? ((long) (bytes / PCM_FRAME_BYTES) * 1000L) / sampleRate : 0L;
    }

    private static final class TimestampAnchor {
        final long frameOffset;
        final long ptsUs;
        final boolean discontinuity;

        TimestampAnchor(long frameOffset, long ptsUs, boolean discontinuity) {
            this.frameOffset = frameOffset;
            this.ptsUs = ptsUs;
            this.discontinuity = discontinuity;
        }
    }
}
