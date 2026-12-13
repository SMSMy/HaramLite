package com.newtube.audioengine;

import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.util.Log;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;

/** Keeps all resampling, chunk assembly, inference and WOLA work off Media3's playback thread. */
final class MssAudioWorker {
    interface Model {
        void prepare() throws Exception;

        float[] removeMusic(float[] analysisBlock, int generation) throws Exception;

        void reset(int generation);
    }

    interface Listener {
        boolean onOutput(ByteBuffer pcm, int generation);

        void onFirstOutput(int generation);

        void onFailure(int generation, Throwable failure);

        void onFinished(int generation);
    }

    private static final String TAG = "MssAudioPipe";
    private static final long MAX_INPUT_BYTES = 4L * 1024 * 1024;

    private final Object lock = new Object();
    private final int inputRate;
    private final Model model;
    private final Listener listener;
    private final HandlerThread thread;
    private final Handler handler;
    private final ArrayDeque<InputBlock> input = new ArrayDeque<>();
    private long queuedInputBytes;
    private volatile int generation;
    private int finishingGeneration = -1;
    private int finishedGeneration = -1;
    private boolean closed;
    private boolean taskPosted;

    private int localGeneration = -1;
    private boolean modelPrepared;
    private MssDsp.StreamingResampler downsampler;
    private MssDsp.StreamingResampler upsampler;
    private final MssDsp.FloatFrameQueue pending32k = new MssDsp.FloatFrameQueue();
    private boolean firstOutputSent;
    private long inputFramesReceived;
    private long outputFramesEmitted;

    MssAudioWorker(int inputRate, Model model, Listener listener) {
        this(inputRate, 0, model, listener);
    }

    MssAudioWorker(int inputRate, int initialGeneration, Model model, Listener listener) {
        this.inputRate = inputRate;
        this.generation = initialGeneration;
        this.model = model;
        this.listener = listener;
        thread = new HandlerThread("MssAudioWorker");
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    boolean offer(short[] samples, int sampleGeneration) {
        if (samples.length == 0) {
            return true;
        }
        synchronized (lock) {
            long bytes = (long) samples.length * Short.BYTES;
            if (closed || sampleGeneration != generation || finishingGeneration == sampleGeneration
                    || queuedInputBytes + bytes > MAX_INPUT_BYTES) {
                return false;
            }
            input.addLast(new InputBlock(samples, sampleGeneration));
            queuedInputBytes += bytes;
            postDrainLocked();
            return true;
        }
    }

    void finish(int sampleGeneration) {
        synchronized (lock) {
            if (closed || sampleGeneration != generation) {
                return;
            }
            finishingGeneration = sampleGeneration;
            postDrainLocked();
        }
    }

    void flush(int nextGeneration) {
        synchronized (lock) {
            generation = nextGeneration;
            input.clear();
            queuedInputBytes = 0;
            finishingGeneration = -1;
            finishedGeneration = -1;
            postDrainLocked();
        }
    }

    long queuedInputBytes() {
        synchronized (lock) {
            return queuedInputBytes;
        }
    }

    boolean isFinished(int sampleGeneration) {
        synchronized (lock) {
            return finishedGeneration == sampleGeneration;
        }
    }

    void close() {
        synchronized (lock) {
            closed = true;
            input.clear();
            queuedInputBytes = 0;
        }
        handler.removeCallbacksAndMessages(null);
        thread.quitSafely();
    }

    private void postDrainLocked() {
        if (!taskPosted && !closed) {
            taskPosted = true;
            handler.post(this::drain);
        }
    }

    private void drain() {
        try {
            while (true) {
                InputBlock block;
                int currentGeneration;
                boolean shouldFinish;
                synchronized (lock) {
                    if (closed) {
                        return;
                    }
                    currentGeneration = generation;
                    block = input.pollFirst();
                    if (block != null) {
                        queuedInputBytes -= (long) block.samples.length * Short.BYTES;
                    }
                    shouldFinish = block == null && finishingGeneration == currentGeneration
                            && finishedGeneration != currentGeneration;
                    if (block == null && !shouldFinish) {
                        taskPosted = false;
                        if (!input.isEmpty() || finishingGeneration == generation
                                && finishedGeneration != generation) {
                            postDrainLocked();
                        }
                        return;
                    }
                }

                if (currentGeneration != localGeneration) {
                    resetLocal(currentGeneration);
                }
                if (block != null) {
                    if (block.generation == currentGeneration) {
                        processInput(block.samples, currentGeneration);
                    }
                } else if (shouldFinish) {
                    finishInput(currentGeneration);
                    synchronized (lock) {
                        if (generation == currentGeneration) {
                            finishedGeneration = currentGeneration;
                        }
                    }
                    listener.onFinished(currentGeneration);
                }
            }
        } catch (Exception | LinkageError failure) {
            int failedGeneration = generation;
            synchronized (lock) {
                if (failedGeneration == generation) {
                    input.clear();
                    queuedInputBytes = 0;
                    finishingGeneration = -1;
                    finishedGeneration = failedGeneration;
                    taskPosted = false;
                }
            }
            listener.onFailure(failedGeneration, failure);
        }
    }

    private void resetLocal(int nextGeneration) {
        pending32k.clear();
        downsampler = new MssDsp.StreamingResampler(inputRate, 32_000);
        upsampler = new MssDsp.StreamingResampler(32_000, inputRate);
        modelPrepared = false;
        firstOutputSent = false;
        inputFramesReceived = 0;
        outputFramesEmitted = 0;
        model.reset(nextGeneration);
        localGeneration = nextGeneration;
    }

    private void processInput(short[] pcm, int sampleGeneration) throws Exception {
        inputFramesReceived += pcm.length / MssDsp.CHANNELS;
        float[] normalized = new float[pcm.length];
        for (int i = 0; i < pcm.length; i++) {
            normalized[i] = pcm[i] / 32768f;
        }
        downsampler.append(normalized);
        pending32k.append(downsampler.drain());
        while (pending32k.sizeFrames() >= MssDsp.ANALYSIS_SAMPLES) {
            if (closed || sampleGeneration != generation) {
                return;
            }
            processChunk(pending32k.copy(MssDsp.ANALYSIS_SAMPLES),
                    MssDsp.CHUNK_SAMPLES, sampleGeneration);
            pending32k.discard(MssDsp.CHUNK_SAMPLES);
        }
    }

    private void finishInput(int sampleGeneration) throws Exception {
        pending32k.append(downsampler.finish());
        while (pending32k.sizeFrames() > 0) {
            if (closed || sampleGeneration != generation) {
                return;
            }
            int validFrames = Math.min(MssDsp.CHUNK_SAMPLES, pending32k.sizeFrames());
            processChunk(pending32k.copyPadded(MssDsp.ANALYSIS_SAMPLES),
                    validFrames, sampleGeneration);
            pending32k.discard(validFrames);
        }
        if (closed || sampleGeneration != generation) {
            return;
        }
        emit(upsampler.finish(), sampleGeneration, 0L);
    }

    private void processChunk(float[] analysis, int validFrames, int sampleGeneration) throws Exception {
        long chunkStartMs = SystemClock.elapsedRealtime();
        if (!modelPrepared) {
            model.prepare();
            modelPrepared = true;
        }
        if (closed || sampleGeneration != generation) {
            return;
        }
        float[] music = model.removeMusic(analysis, sampleGeneration);
        if (closed || sampleGeneration != generation) {
            return;
        }
        float[] clean = MssDsp.mixMinusMusic(analysis, music, validFrames);
        upsampler.append(clean);
        long dspMs = SystemClock.elapsedRealtime() - chunkStartMs;
        emit(upsampler.drain(), sampleGeneration, dspMs);
    }

    private void emit(float[] samples, int sampleGeneration, long dspMs) {
        if (samples.length == 0) {
            return;
        }
        int frames = (int) Math.min(samples.length / MssDsp.CHANNELS,
                Math.max(0, inputFramesReceived - outputFramesEmitted));
        if (frames == 0) {
            return;
        }
        ByteBuffer pcm = ByteBuffer.allocateDirect(frames * MssDsp.CHANNELS * Short.BYTES)
                .order(ByteOrder.LITTLE_ENDIAN);
        for (int i = 0; i < frames * MssDsp.CHANNELS; i++) {
            float sample = samples[i];
            int value = Math.round(Math.max(-1f, Math.min(1f, sample)) * 32767f);
            pcm.putShort((short) value);
        }
        pcm.flip();
        long inputQueueBytes;
        synchronized (lock) {
            if (closed || sampleGeneration != generation) {
                return;
            }
            inputQueueBytes = queuedInputBytes;
        }
        long nextOutFrames = outputFramesEmitted + frames;
        Log.i(TAG, "worker_emit gen=" + sampleGeneration
                + " frames=" + frames
                + " inFrames=" + inputFramesReceived
                + " outFrames=" + nextOutFrames
                + " dspMs=" + dspMs
                + " inQueueBytes=" + inputQueueBytes);
        if (!listener.onOutput(pcm, sampleGeneration)) {
            throw new IllegalStateException("MSS output ring exceeded its bounded capacity");
        }
        outputFramesEmitted = nextOutFrames;
        if (!firstOutputSent) {
            firstOutputSent = true;
            listener.onFirstOutput(sampleGeneration);
        }
    }

    private static final class InputBlock {
        final short[] samples;
        final int generation;

        InputBlock(short[] samples, int generation) {
            this.samples = samples;
            this.generation = generation;
        }
    }
}
