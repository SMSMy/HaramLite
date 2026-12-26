package com.newtube.audioengine;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import java.util.concurrent.CancellationException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;

public final class MssOfflineStreamProcessorTest {

    @Test
    public void stereo44100PreservesExactFrameCountAndSubtractsMusic() throws Exception {
        int sampleRate = 44_100;
        int channels = 2;
        int totalFrames = sampleRate * 5 + 37; // 5s + non-aligned tail (matches itag 140 AAC)
        AtomicInteger inferences = new AtomicInteger();
        AtomicLong emittedFrames = new AtomicLong();
        AtomicLong maxAbsError = new AtomicLong();

        // Model claims 25% of input is music -> clean output should be ~75% of input.
        MssOfflineStreamProcessor processor = new MssOfflineStreamProcessor(
                sampleRate,
                channels,
                analysis -> {
                    inferences.incrementAndGet();
                    float[] music = new float[MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS];
                    for (int i = 0; i < music.length; i++) {
                        music[i] = analysis[i] * 0.25f;
                    }
                    return music;
                },
                (samples, count, total) -> {
                    assertEquals(0, count % channels);
                    emittedFrames.addAndGet(count / channels);
                    for (int i = 0; i < count; i++) {
                        // Constant input 16000 -> expected ~12000 after 25% subtraction.
                        long diff = Math.abs(samples[i] - 12000);
                        if (diff > maxAbsError.get()) {
                            maxAbsError.set(diff);
                        }
                    }
                },
                () -> false);

        int fed = 0;
        while (fed < totalFrames) {
            int chunk = Math.min(1024, totalFrames - fed);
            short[] pcm = new short[chunk * channels];
            for (int i = 0; i < pcm.length; i++) {
                pcm[i] = 16000;
            }
            processor.processPcm16(pcm, pcm.length);
            fed += chunk;
        }
        processor.finish();

        assertEquals(totalFrames, processor.inputFramesReceived());
        assertEquals(totalFrames, processor.outputFramesEmitted());
        assertEquals(totalFrames, emittedFrames.get());
        assertTrue("Expected >= 3 MSS chunks for 5s audio, got " + inferences.get(),
                inferences.get() >= 3);
        assertTrue("Expected DC level within rounding tolerance, maxError=" + maxAbsError.get(),
                maxAbsError.get() <= 4);
    }

    @Test
    public void mono22050ShortClipPreservesExactFrameCount() throws Exception {
        int sampleRate = 22_050;
        int channels = 1;
        int totalFrames = 15_000; // < 1 second, smaller than one 32 kHz analysis block
        AtomicInteger inferences = new AtomicInteger();
        AtomicLong emittedFrames = new AtomicLong();

        MssOfflineStreamProcessor processor = new MssOfflineStreamProcessor(
                sampleRate,
                channels,
                analysis -> {
                    inferences.incrementAndGet();
                    return new float[MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS];
                },
                (samples, count, total) -> emittedFrames.addAndGet(count),
                () -> false);

        short[] pcm = new short[totalFrames];
        for (int i = 0; i < pcm.length; i++) {
            pcm[i] = (short) (Math.sin(i * 0.1) * 10000);
        }
        processor.processPcm16(pcm, pcm.length);
        processor.finish();

        assertEquals(1, inferences.get());
        assertEquals(totalFrames, processor.outputFramesEmitted());
        assertEquals(totalFrames, emittedFrames.get());
    }

    @Test
    public void cancellationAbortsPromptlyBetweenChunks() throws Exception {
        AtomicBoolean cancelled = new AtomicBoolean(false);
        AtomicInteger inferences = new AtomicInteger();

        MssOfflineStreamProcessor processor = new MssOfflineStreamProcessor(
                48_000,
                2,
                analysis -> {
                    if (inferences.incrementAndGet() == 1) {
                        cancelled.set(true);
                    }
                    return new float[MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS];
                },
                (samples, count, total) -> { },
                cancelled::get);

        short[] bigBlock = new short[48_000 * 6 * 2]; // 6 seconds -> 3 chunks
        try {
            processor.processPcm16(bigBlock, bigBlock.length);
            fail("Expected CancellationException");
        } catch (CancellationException expected) {
            assertEquals(1, inferences.get());
        }
    }

    @Test
    public void modelEngineSessionResetsCleanly() {
        MssModelEngine.Session session = new MssModelEngine.Session(64, 128);
        session.state0.putInt(0, 0x12345678);
        session.state2.putInt(0, 0x76543210);
        session.overlap[0] = 0.5f;
        session.overlapNorm[0] = 1.0f;

        session.reset();

        assertEquals(0, session.state0.getInt(0));
        assertEquals(0, session.state2.getInt(0));
        assertEquals(0f, session.overlap[0], 0f);
        assertEquals(0f, session.overlapNorm[0], 0f);
    }

    @Test
    public void offlineProcessorHandles11025Hz22227FramesEosWithoutThrowing() throws Exception {
        // 22227 frames at 11025 Hz resamples to 64511 frames during drain() (< 64512 = ANALYSIS_SAMPLES)
        // plus 3 frames during downsampler.finish() -> 64514 frames (> 64512).
        // Previously finish() skipped full-chunk extraction and passed 64514 frames to copyPadded(64512).
        int sampleRate = 11_025;
        int channels = 2;
        int totalFrames = 22_227;
        AtomicInteger inferences = new AtomicInteger();
        AtomicLong emittedFrames = new AtomicLong();

        MssOfflineStreamProcessor processor = new MssOfflineStreamProcessor(
                sampleRate,
                channels,
                analysis -> {
                    assertEquals(MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS, analysis.length);
                    inferences.incrementAndGet();
                    return new float[MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS];
                },
                (samples, count, total) -> {
                    assertEquals(0, count % channels);
                    emittedFrames.addAndGet(count / channels);
                },
                () -> false);

        short[] pcm = new short[totalFrames * channels];
        for (int i = 0; i < totalFrames; i++) {
            short v = (short) (Math.sin(i * 0.05) * 12000);
            pcm[i * 2] = v;
            pcm[i * 2 + 1] = (short) -v;
        }
        processor.processPcm16(pcm, pcm.length);
        processor.finish();

        assertEquals(totalFrames, processor.inputFramesReceived());
        assertEquals(totalFrames, processor.outputFramesEmitted());
        assertEquals(totalFrames, emittedFrames.get());
        assertEquals("Expected 2 inferences (1 full chunk + 1 padded tail chunk)", 2, inferences.get());
    }

    @Test
    public void offlineProcessorResamplesAcrossDistinctInputAndOutputFormats() throws Exception {
        int inputRate = 44_100;
        int outputRate = 48_000;
        int inputFrames = 22_050; // 0.5s
        AtomicLong emittedFrames = new AtomicLong();

        MssOfflineStreamProcessor processor = new MssOfflineStreamProcessor(
                inputRate,
                1,
                outputRate,
                2,
                analysis -> new float[MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS],
                (samples, count, total) -> {
                    assertEquals(0, count % 2);
                    emittedFrames.addAndGet(count / 2);
                },
                () -> false);

        short[] mono = new short[inputFrames];
        for (int i = 0; i < inputFrames; i++) {
            mono[i] = 8000;
        }
        processor.processPcm16(mono, mono.length);
        processor.finish();

        long expectedOutFrames = Math.round((double) inputFrames * outputRate / inputRate);
        assertEquals(expectedOutFrames, processor.outputFramesEmitted());
        assertEquals(expectedOutFrames, emittedFrames.get());
    }

    @Test
    public void downmixToStereoHandlesSurroundChannelLayoutsWithoutClipping() {
        // 5.1 (6 channels): FL, FR, FC, LFE, BL, BR all full-scale -> stereo must stay in short range.
        short[] surround51 = new short[] {
                32767, 32767, 32767, 32767, 32767, 32767,
                -32768, 0, 16000, 0, -16000, 16000
        };
        short[] stereo51 = MssAudioFileCleaner.downmixToStereo(surround51, 6);
        assertEquals(4, stereo51.length);
        assertTrue(stereo51[0] > 30000);
        assertTrue(stereo51[1] > 30000);

        // 7.1 (8 channels)
        short[] surround71 = new short[] {10000, -10000, 8000, 4000, 6000, -6000, 4000, -4000};
        short[] stereo71 = MssAudioFileCleaner.downmixToStereo(surround71, 8);
        assertEquals(2, stereo71.length);
        assertTrue(stereo71[0] > 0);
        assertTrue(stereo71[1] < 0);

        // Generic odd layout (5 channels)
        short[] ch5 = new short[] {12000, -12000, 12000, -12000, 12000};
        short[] stereo5 = MssAudioFileCleaner.downmixToStereo(ch5, 5);
        assertEquals(2, stereo5.length);
        assertEquals(12000, stereo5[0]);
        assertEquals(-12000, stereo5[1]);
    }

    @Test
    public void invertedPipelinePreservesHighFrequencySpeechAbove16kHz() throws Exception {
        int sampleRate = 48_000;
        int channels = 2;
        int totalFrames = 120_000; // 2.5s
        java.util.List<short[]> outputChunks = new java.util.ArrayList<>();

        MssOfflineStreamProcessor processor = new MssOfflineStreamProcessor(
                sampleRate,
                channels,
                analysis -> {
                    float[] music = new float[MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS];
                    System.arraycopy(analysis, 0, music, 0, music.length);
                    return music;
                },
                (samples, count, total) -> outputChunks.add(samples.clone()),
                () -> false);

        short[] inputPcm = new short[totalFrames * channels];
        for (int f = 0; f < totalFrames; f++) {
            double t = f / (double) sampleRate;
            double v = 0.35 * Math.sin(2.0 * Math.PI * 1_000.0 * t)
                    + 0.35 * Math.sin(2.0 * Math.PI * 19_000.0 * t);
            short q = (short) Math.round(v * 32767.0);
            inputPcm[f * 2] = q;
            inputPcm[f * 2 + 1] = q;
        }

        processor.processPcm16(inputPcm, inputPcm.length);
        processor.finish();

        assertEquals(totalFrames, processor.outputFramesEmitted());
        short[] cleanPcm = new short[totalFrames * channels];
        int pos = 0;
        for (short[] chunk : outputChunks) {
            System.arraycopy(chunk, 0, cleanPcm, pos, chunk.length);
            pos += chunk.length;
        }
        assertEquals(cleanPcm.length, pos);

        int startFrame = 12_000;
        int endFrame = 108_000;
        double in1k = toneMagnitude(inputPcm, sampleRate, 1_000.0, startFrame, endFrame);
        double out1k = toneMagnitude(cleanPcm, sampleRate, 1_000.0, startFrame, endFrame);
        double in19k = toneMagnitude(inputPcm, sampleRate, 19_000.0, startFrame, endFrame);
        double out19k = toneMagnitude(cleanPcm, sampleRate, 19_000.0, startFrame, endFrame);

        double musicAttenDb = 20.0 * Math.log10(in1k / Math.max(out1k, 1e-9));
        double speechLossDb = Math.abs(20.0 * Math.log10(out19k / Math.max(in19k, 1e-9)));
        assertTrue("Expected >30 dB attenuation of 1 kHz music stem, got " + musicAttenDb + " dB",
                musicAttenDb > 30.0);
        assertTrue("Expected <1 dB loss at 19 kHz speech harmonic, got " + speechLossDb + " dB",
                speechLossDb < 1.0);
    }

    private static double toneMagnitude(short[] stereo, int sampleRate, double freqHz,
                                        int startFrame, int endFrame) {
        double re = 0.0;
        double im = 0.0;
        double omega = 2.0 * Math.PI * freqHz / sampleRate;
        for (int f = startFrame; f < endFrame; f++) {
            double x = stereo[f * 2] / 32768.0;
            double ang = omega * f;
            re += x * Math.cos(ang);
            im += x * Math.sin(ang);
        }
        int n = endFrame - startFrame;
        return Math.hypot(re, im) / n;
    }
}
