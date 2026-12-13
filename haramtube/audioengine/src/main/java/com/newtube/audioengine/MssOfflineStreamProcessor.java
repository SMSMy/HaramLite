package com.newtube.audioengine;

import java.util.concurrent.CancellationException;

/**
 * Synchronous streaming PCM processor for offline music removal (downloads).
 *
 * <p>Accepts 16-bit mono or stereo PCM at any positive sample rate, runs MSS v0.23 at 32 kHz
 * stereo via an isolated model session, and emits the exact same number of clean PCM frames so
 * audio/video sync stays sample-accurate across arbitrary file lengths.</p>
 */
final class MssOfflineStreamProcessor {
    interface Model {
        float[] removeMusic(float[] analysisBlock) throws Exception;
    }

    interface PcmConsumer {
        void onCleanPcm(short[] samples, int sampleCount, long totalEmittedFrames) throws Exception;
    }

    interface CancellationCheck {
        boolean isCancelled();
    }

    private final int channels;
    private final Model model;
    private final PcmConsumer consumer;
    private final CancellationCheck cancellation;
    private final MssDsp.StreamingResampler downsampler;
    private final MssDsp.StreamingResampler upsampler;
    private final MssDsp.FloatFrameQueue pending32k = new MssDsp.FloatFrameQueue();

    private long inputFramesReceived;
    private long outputFramesEmitted;
    private boolean finished;

    MssOfflineStreamProcessor(int sampleRate, int channels, Model model, PcmConsumer consumer,
                              CancellationCheck cancellation) {
        if (sampleRate <= 0) {
            throw new IllegalArgumentException("Invalid sample rate: " + sampleRate);
        }
        if (channels != 1 && channels != 2) {
            throw new IllegalArgumentException("Unsupported channel count: " + channels);
        }
        this.channels = channels;
        this.model = model;
        this.consumer = consumer;
        this.cancellation = cancellation;
        this.downsampler = new MssDsp.StreamingResampler(sampleRate, 32_000);
        this.upsampler = new MssDsp.StreamingResampler(32_000, sampleRate);
    }

    long inputFramesReceived() {
        return inputFramesReceived;
    }

    long outputFramesEmitted() {
        return outputFramesEmitted;
    }

    void processPcm16(short[] samples, int sampleCount) throws Exception {
        if (finished) {
            throw new IllegalStateException("Offline processor already finished");
        }
        if (sampleCount == 0) {
            return;
        }
        if (sampleCount < 0 || sampleCount > samples.length || sampleCount % channels != 0) {
            throw new IllegalArgumentException("Unaligned PCM sample count: " + sampleCount);
        }
        int frames = sampleCount / channels;
        inputFramesReceived += frames;

        float[] stereo = new float[frames * MssDsp.CHANNELS];
        if (channels == 2) {
            for (int i = 0; i < sampleCount; i++) {
                stereo[i] = samples[i] / 32768f;
            }
        } else {
            for (int f = 0; f < frames; f++) {
                float value = samples[f] / 32768f;
                stereo[f * 2] = value;
                stereo[f * 2 + 1] = value;
            }
        }

        downsampler.append(stereo);
        pending32k.append(downsampler.drain());
        while (pending32k.sizeFrames() >= MssDsp.ANALYSIS_SAMPLES) {
            checkCancelled();
            float[] analysis = pending32k.copy(MssDsp.ANALYSIS_SAMPLES);
            float[] music = model.removeMusic(analysis);
            checkCancelled();
            float[] clean = MssDsp.mixMinusMusic(analysis, music, MssDsp.CHUNK_SAMPLES);
            pending32k.discard(MssDsp.CHUNK_SAMPLES);
            upsampler.append(clean);
            emitStereo(upsampler.drain());
        }
    }

    void finish() throws Exception {
        if (finished) {
            return;
        }
        finished = true;
        checkCancelled();
        pending32k.append(downsampler.finish());
        while (pending32k.sizeFrames() > 0) {
            checkCancelled();
            int validFrames = Math.min(MssDsp.CHUNK_SAMPLES, pending32k.sizeFrames());
            float[] analysis = pending32k.copyPadded(MssDsp.ANALYSIS_SAMPLES);
            float[] music = model.removeMusic(analysis);
            checkCancelled();
            float[] clean = MssDsp.mixMinusMusic(analysis, music, validFrames);
            pending32k.discard(validFrames);
            upsampler.append(clean);
            emitStereo(upsampler.drain());
        }
        checkCancelled();
        emitStereo(upsampler.finish());

        // Resampler rounding can leave output short by <=1 frame on non-integer rate ratios; pad
        // silence so total output frames match input frames exactly.
        while (outputFramesEmitted < inputFramesReceived) {
            int padFrames = (int) Math.min(inputFramesReceived - outputFramesEmitted, 4096L);
            outputFramesEmitted += padFrames;
            consumer.onCleanPcm(new short[padFrames * channels], padFrames * channels, outputFramesEmitted);
        }
    }

    private void emitStereo(float[] stereoSamples) throws Exception {
        if (stereoSamples.length == 0) {
            return;
        }
        int frames = (int) Math.min(stereoSamples.length / MssDsp.CHANNELS,
                Math.max(0L, inputFramesReceived - outputFramesEmitted));
        if (frames == 0) {
            return;
        }
        short[] out = new short[frames * channels];
        if (channels == 2) {
            int count = frames * 2;
            for (int i = 0; i < count; i++) {
                out[i] = floatToPcm16(stereoSamples[i]);
            }
        } else {
            for (int f = 0; f < frames; f++) {
                float mono = 0.5f * (stereoSamples[f * 2] + stereoSamples[f * 2 + 1]);
                out[f] = floatToPcm16(mono);
            }
        }
        outputFramesEmitted += frames;
        consumer.onCleanPcm(out, out.length, outputFramesEmitted);
    }

    private void checkCancelled() {
        if (cancellation.isCancelled()) {
            throw new CancellationException("MSS offline music removal cancelled");
        }
    }

    private static short floatToPcm16(float sample) {
        float clamped = Math.max(-1f, Math.min(1f, sample));
        return (short) Math.round(clamped * 32767f);
    }
}
