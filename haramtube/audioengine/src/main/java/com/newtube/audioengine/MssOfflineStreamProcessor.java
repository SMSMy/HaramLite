package com.newtube.audioengine;

import java.util.concurrent.CancellationException;

/**
 * Synchronous streaming PCM processor for offline music removal (downloads).
 *
 * <p>Accepts 16-bit mono or stereo PCM at any positive sample rate, runs MSS v0.23 at 32 kHz
 * stereo via an isolated model session, upsamples ONLY the gated 32 kHz music stem to the native
 * full-band rate and subtracts it from a group-delay-aligned full-band mix with a soft limiter —
 * preserving 16-24 kHz speech/Quran harmonics without 32 kHz round-trip loss while keeping
 * output frame count sample-accurate.</p>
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

    private final int inputSampleRate;
    private final int inputChannels;
    private final int outputSampleRate;
    private final int outputChannels;
    private final Model model;
    private final PcmConsumer consumer;
    private final CancellationCheck cancellation;
    private final MssDsp.StreamingResampler downsampler;
    private final MssDsp.StreamingResampler upsampler;
    private final MssDsp.StreamingResampler fullBandResampler;
    private final MssDsp.FloatFrameQueue fullBandMix = new MssDsp.FloatFrameQueue();
    private final MssDsp.FloatFrameQueue pending32k = new MssDsp.FloatFrameQueue();

    private long inputFramesReceived;
    private long outputFramesEmitted;
    private boolean finished;

    MssOfflineStreamProcessor(int sampleRate, int channels, Model model, PcmConsumer consumer,
                              CancellationCheck cancellation) {
        this(sampleRate, channels, sampleRate, channels, model, consumer, cancellation);
    }

    MssOfflineStreamProcessor(int inputSampleRate, int inputChannels,
                              int outputSampleRate, int outputChannels,
                              Model model, PcmConsumer consumer,
                              CancellationCheck cancellation) {
        if (inputSampleRate <= 0 || outputSampleRate <= 0) {
            throw new IllegalArgumentException(
                    "Invalid sample rates: " + inputSampleRate + " -> " + outputSampleRate);
        }
        if ((inputChannels != 1 && inputChannels != 2)
                || (outputChannels != 1 && outputChannels != 2)) {
            throw new IllegalArgumentException(
                    "Unsupported channel counts: " + inputChannels + " -> " + outputChannels);
        }
        this.inputSampleRate = inputSampleRate;
        this.inputChannels = inputChannels;
        this.outputSampleRate = outputSampleRate;
        this.outputChannels = outputChannels;
        this.model = model;
        this.consumer = consumer;
        this.cancellation = cancellation;
        this.downsampler = new MssDsp.StreamingResampler(inputSampleRate, 32_000);
        this.upsampler = new MssDsp.StreamingResampler(32_000, outputSampleRate);
        this.fullBandResampler = inputSampleRate == outputSampleRate
                ? null
                : new MssDsp.StreamingResampler(inputSampleRate, outputSampleRate);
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
        if (sampleCount < 0 || sampleCount > samples.length || sampleCount % inputChannels != 0) {
            throw new IllegalArgumentException("Unaligned PCM sample count: " + sampleCount);
        }
        int frames = sampleCount / inputChannels;
        inputFramesReceived += frames;

        float[] stereo = new float[frames * MssDsp.CHANNELS];
        if (inputChannels == 2) {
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

        appendFullBand(stereo);
        downsampler.append(stereo);
        pending32k.append(downsampler.drain());
        while (pending32k.sizeFrames() >= MssDsp.ANALYSIS_SAMPLES) {
            checkCancelled();
            float[] analysis = pending32k.copy(MssDsp.ANALYSIS_SAMPLES);
            float[] music = model.removeMusic(analysis);
            checkCancelled();
            float[] gatedMusic = MssDsp.applyMusicGate(music, MssDsp.CHUNK_SAMPLES);
            pending32k.discard(MssDsp.CHUNK_SAMPLES);
            upsampler.append(gatedMusic);
            emitUpsampledMusic(upsampler.drain());
        }
    }

    void finish() throws Exception {
        if (finished) {
            return;
        }
        finished = true;
        checkCancelled();
        flushFullBand();
        pending32k.append(downsampler.finish());
        while (pending32k.sizeFrames() >= MssDsp.ANALYSIS_SAMPLES) {
            checkCancelled();
            float[] analysis = pending32k.copy(MssDsp.ANALYSIS_SAMPLES);
            float[] music = model.removeMusic(analysis);
            checkCancelled();
            float[] gatedMusic = MssDsp.applyMusicGate(music, MssDsp.CHUNK_SAMPLES);
            pending32k.discard(MssDsp.CHUNK_SAMPLES);
            upsampler.append(gatedMusic);
            emitUpsampledMusic(upsampler.drain());
        }
        while (pending32k.sizeFrames() > 0) {
            checkCancelled();
            int validFrames = Math.min(MssDsp.CHUNK_SAMPLES, pending32k.sizeFrames());
            float[] analysis = pending32k.copyPadded(MssDsp.ANALYSIS_SAMPLES);
            float[] music = model.removeMusic(analysis);
            checkCancelled();
            float[] gatedMusic = MssDsp.applyMusicGate(music, validFrames);
            pending32k.discard(validFrames);
            upsampler.append(gatedMusic);
            emitUpsampledMusic(upsampler.drain());
        }
        checkCancelled();
        emitUpsampledMusic(upsampler.finish());

        // Emit any remaining full-band frames if music upsampling rounded short by <=1 frame.
        emitRemainingFullBand();

        // Resampler rounding can leave output short by <=1 frame on non-integer rate ratios; pad
        // silence so total output frames match expected duration exactly.
        long expectedFrames = expectedOutputFrames();
        while (outputFramesEmitted < expectedFrames) {
            int padFrames = (int) Math.min(expectedFrames - outputFramesEmitted, 4096L);
            outputFramesEmitted += padFrames;
            consumer.onCleanPcm(new short[padFrames * outputChannels],
                    padFrames * outputChannels, outputFramesEmitted);
        }
    }

    private void appendFullBand(float[] stereo) {
        if (fullBandResampler == null) {
            fullBandMix.append(stereo);
        } else {
            fullBandResampler.append(stereo);
            fullBandMix.append(fullBandResampler.drain());
        }
    }

    private void flushFullBand() {
        if (fullBandResampler != null) {
            fullBandMix.append(fullBandResampler.finish());
        }
    }

    private void emitUpsampledMusic(float[] upsampledMusic) throws Exception {
        if (upsampledMusic.length == 0 || fullBandMix.sizeFrames() == 0) {
            return;
        }
        int musicFrames = upsampledMusic.length / MssDsp.CHANNELS;
        int frames = Math.min(musicFrames, fullBandMix.sizeFrames());
        if (frames == 0) {
            return;
        }
        float[] orig = fullBandMix.pop(frames);
        float[] musicSlice = frames == musicFrames
                ? upsampledMusic
                : java.util.Arrays.copyOf(upsampledMusic, frames * MssDsp.CHANNELS);
        float[] clean = MssDsp.mixMinusMusic(orig, musicSlice, frames);
        emitStereo(clean);
    }

    private void emitRemainingFullBand() throws Exception {
        if (fullBandMix.sizeFrames() == 0) {
            return;
        }
        long expected = expectedOutputFrames();
        while (fullBandMix.sizeFrames() > 0 && outputFramesEmitted < expected) {
            int take = (int) Math.min(
                    Math.min(fullBandMix.sizeFrames(), expected - outputFramesEmitted), 4096L);
            if (take <= 0) {
                break;
            }
            float[] tail = fullBandMix.pop(take);
            for (int i = 0; i < tail.length; i++) {
                tail[i] = MssDsp.softLimit(tail[i]);
            }
            emitStereo(tail);
        }
    }

    private long expectedOutputFrames() {
        if (inputSampleRate == outputSampleRate) {
            return inputFramesReceived;
        }
        return Math.round((double) inputFramesReceived * outputSampleRate / inputSampleRate);
    }

    private void emitStereo(float[] stereoSamples) throws Exception {
        if (stereoSamples.length == 0) {
            return;
        }
        int frames = (int) Math.min(stereoSamples.length / MssDsp.CHANNELS,
                Math.max(0L, expectedOutputFrames() - outputFramesEmitted));
        if (frames == 0) {
            return;
        }
        short[] out = new short[frames * outputChannels];
        if (outputChannels == 2) {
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
        float clamped = MssDsp.clamp(sample);
        return (short) Math.round(clamped * 32767f);
    }
}
