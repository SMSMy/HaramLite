package com.newtube.audioengine;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;

import androidx.media3.common.C;
import androidx.media3.common.audio.AudioProcessor;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;

/** Non-blocking Media3 processor; expensive MSS work runs on a dedicated worker thread. */
public final class MssAudioProcessor implements AudioProcessor {
    public interface Listener {
        void onFirstOutputAvailable(int generation);

        void onProcessingFailure(Throwable failure, int generation);
    }

    private static final ByteBuffer EMPTY_BUFFER = ByteBuffer.allocateDirect(0)
            .order(ByteOrder.nativeOrder());
    private static final int MAX_QUEUED_OUTPUT_BYTES = 8 * 1024 * 1024;

    private final Context context;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final Object lock = new Object();
    private final ArrayDeque<ByteBuffer> output = new ArrayDeque<>();
    private final MssAudioWorker.Model model;
    private AudioFormat inputFormat = AudioFormat.NOT_SET;
    private AudioFormat outputFormat = AudioFormat.NOT_SET;
    private MssAudioWorker worker;
    private ByteBuffer currentOutput = EMPTY_BUFFER;
    private ByteBuffer deliveredOutput;
    private int deliveredRemaining;
    private int queuedOutputBytes;
    private volatile boolean enabled;
    private volatile float playbackSpeed = 1f;
    private volatile int generation;
    private volatile Listener listener;
    private boolean inputEnded;
    private volatile boolean failed;

    public MssAudioProcessor(Context context) {
        this(context, new MssAudioWorker.Model() {
            @Override
            public void prepare() throws Exception {
                MssModelEngine.instance().prepare(context);
            }

            @Override
            public float[] removeMusic(float[] analysisBlock, int generation) {
                return MssModelEngine.instance().removeMusic(analysisBlock, generation);
            }

            @Override
            public void reset(int generation) {
                MssModelEngine.instance().resetState(generation);
            }
        });
    }

    MssAudioProcessor(Context context, MssAudioWorker.Model model) {
        this.context = context.getApplicationContext();
        this.model = model;
    }

    public void setListener(Listener listener) {
        this.listener = listener;
    }

    public boolean isEnabled() {
        return enabled;
    }

    public boolean isFilteringRequested() {
        return enabled && playbackSpeed <= 2f && worker != null && !failed;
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
        restartGeneration();
    }

    public void setPlaybackSpeed(float speed) {
        if (!(speed > 0f) || playbackSpeed == speed) {
            return;
        }
        playbackSpeed = speed;
    }

    @Override
    public AudioFormat configure(AudioFormat format) {
        inputFormat = format;
        boolean supportedRate = format.sampleRate == 32_000
                || format.sampleRate == 44_100 || format.sampleRate == 48_000;
        boolean supported = supportedRate && format.channelCount == 2
                && format.encoding == C.ENCODING_PCM_16BIT;
        if (!supported) {
            stopWorker();
            outputFormat = AudioFormat.NOT_SET;
            return AudioFormat.NOT_SET;
        }
        if (worker == null || format.sampleRate != outputFormat.sampleRate) {
            stopWorker();
            worker = createWorker(format.sampleRate);
        }
        outputFormat = format;
        return format;
    }

    @Override
    public boolean isActive() {
        return outputFormat != AudioFormat.NOT_SET;
    }

    @Override
    public void queueInput(ByteBuffer inputBuffer) {
        if (!inputBuffer.hasRemaining()) {
            return;
        }
        if (!isFilteringRequested()) {
            currentOutput = copyInputBuffer(inputBuffer);
            inputBuffer.position(inputBuffer.limit());
            return;
        }

        int bytes = inputBuffer.remaining();
        if ((bytes & 3) != 0) {
            failOpen(new IllegalArgumentException("Stereo PCM input is not frame aligned"));
            currentOutput = copyInputBuffer(inputBuffer);
            inputBuffer.position(inputBuffer.limit());
            return;
        }
        ByteBuffer source = inputBuffer.duplicate().order(ByteOrder.LITTLE_ENDIAN);
        short[] copy = new short[bytes / Short.BYTES];
        for (int i = 0; i < copy.length; i++) {
            copy[i] = source.getShort();
        }
        int currentGeneration = generation;
        if (!worker.offer(copy, currentGeneration)) {
            failOpen(new IllegalStateException("MSS input ring is full"));
            currentOutput = copyInputBuffer(inputBuffer);
        }
        inputBuffer.position(inputBuffer.limit());
    }

    @Override
    public void queueEndOfStream() {
        inputEnded = true;
        if (isFilteringRequested() && worker != null) {
            worker.finish(generation);
        }
    }

    @Override
    public ByteBuffer getOutput() {
        if (currentOutput.hasRemaining()) {
            ByteBuffer result = currentOutput;
            currentOutput = EMPTY_BUFFER;
            return result;
        }
        if (worker != null) {
            synchronized (lock) {
                releaseDeliveredBytes();
                ByteBuffer next = output.pollFirst();
                if (next != null) {
                    deliveredOutput = next;
                    deliveredRemaining = next.remaining();
                    return next;
                }
            }
        }
        return EMPTY_BUFFER;
    }

    @Override
    public boolean isEnded() {
        if (!inputEnded || currentOutput.hasRemaining()
                || deliveredOutput != null && deliveredOutput.hasRemaining()) {
            return false;
        }
        synchronized (lock) {
            if (!output.isEmpty()) {
                return false;
            }
        }
        return worker == null || !isFilteringRequested() || worker.isFinished(generation);
    }

    @Override
    public void flush() {
        inputEnded = false;
        currentOutput = EMPTY_BUFFER;
        restartGeneration();
    }

    @Override
    public void reset() {
        stopWorker();
        inputEnded = false;
        failed = false;
        inputFormat = AudioFormat.NOT_SET;
        outputFormat = AudioFormat.NOT_SET;
        currentOutput = EMPTY_BUFFER;
        synchronized (lock) {
            output.clear();
            queuedOutputBytes = 0;
            deliveredOutput = null;
            deliveredRemaining = 0;
        }
        generation++;
    }

    private MssAudioWorker createWorker(int sampleRate) {
        return new MssAudioWorker(sampleRate, generation, model, new MssAudioWorker.Listener() {
            @Override
            public boolean onOutput(ByteBuffer pcm, int sampleGeneration) {
                if (sampleGeneration != generation) {
                    return true;
                }
                synchronized (lock) {
                    if (queuedOutputBytes + pcm.remaining() > MAX_QUEUED_OUTPUT_BYTES) {
                        return false;
                    }
                    output.addLast(pcm);
                    queuedOutputBytes += pcm.remaining();
                }
                return true;
            }

            @Override
            public void onFirstOutput(int sampleGeneration) {
                mainHandler.post(() -> {
                    Listener current = listener;
                    if (current != null && sampleGeneration == generation) {
                        current.onFirstOutputAvailable(sampleGeneration);
                    }
                });
            }

            @Override
            public void onFailure(int sampleGeneration, Throwable failure) {
                mainHandler.post(() -> {
                    if (sampleGeneration != generation) {
                        return;
                    }
                    failed = true;
                    enabled = false;
                    synchronized (lock) {
                        output.clear();
                        queuedOutputBytes = 0;
                        deliveredOutput = null;
                        deliveredRemaining = 0;
                    }
                    Listener current = listener;
                    if (current != null) {
                        current.onProcessingFailure(failure, sampleGeneration);
                    }
                });
            }

            @Override
            public void onFinished(int sampleGeneration) {
                // Media3 polls isEnded while draining the sink's end-of-stream signal.
            }
        });
    }

    private void restartGeneration() {
        generation++;
        failed = false;
        inputEnded = false;
        currentOutput = EMPTY_BUFFER;
        synchronized (lock) {
            output.clear();
            queuedOutputBytes = 0;
            deliveredOutput = null;
            deliveredRemaining = 0;
        }
        if (worker != null) {
            worker.flush(generation);
        }
    }

    private void failOpen(Throwable failure) {
        int failedGeneration = generation;
        enabled = false;
        failed = true;
        if (worker != null) {
            worker.flush(++generation);
        }
        synchronized (lock) {
            output.clear();
            queuedOutputBytes = 0;
            deliveredOutput = null;
            deliveredRemaining = 0;
        }
        Listener current = listener;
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
            output.clear();
            queuedOutputBytes = 0;
            deliveredOutput = null;
            deliveredRemaining = 0;
        }
    }

    private void releaseDeliveredBytes() {
        if (deliveredOutput == null) {
            return;
        }
        int remaining = deliveredOutput.remaining();
        queuedOutputBytes -= deliveredRemaining - remaining;
        deliveredRemaining = remaining;
        if (remaining == 0) {
            deliveredOutput = null;
            deliveredRemaining = 0;
        }
    }

    private static ByteBuffer copyInputBuffer(ByteBuffer inputBuffer) {
        ByteBuffer source = inputBuffer.duplicate();
        ByteBuffer copy = ByteBuffer.allocateDirect(source.remaining())
                .order(ByteOrder.nativeOrder());
        copy.put(source);
        copy.flip();
        return copy;
    }
}
