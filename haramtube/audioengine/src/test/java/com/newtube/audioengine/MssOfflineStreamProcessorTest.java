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
}
