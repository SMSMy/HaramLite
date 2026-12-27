package com.newtube.audioengine;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

public final class MssDspTest {
    @Test
    public void stftIdentityWolaHasNoPrimingDelay() {
        float[] input = new float[MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS];
        int impulseFrame = 12_345;
        input[impulseFrame * 2] = 0.75f;
        input[impulseFrame * 2 + 1] = -0.5f;

        float[] output = MssDsp.stftIdentityWola(input);

        int peak = peakFrame(output, 0);
        assertEquals(impulseFrame, peak);
        assertEquals(0.75f, output[impulseFrame * 2], 1e-5f);
        assertEquals(-0.5f, output[impulseFrame * 2 + 1], 1e-5f);
    }

    @Test
    public void resampleRoundTripPreservesTimingAndExpectedDuration() {
        int frames = 48_000;
        float[] input = new float[frames * 2];
        input[2_400 * 2] = 1f;
        input[2_400 * 2 + 1] = 1f;

        float[] down = MssDsp.resample(input, 48_000, 32_000);
        float[] up = MssDsp.resample(down, 32_000, 48_000);

        assertEquals(32_000, down.length / 2);
        assertEquals(frames, up.length / 2);
        assertTrue(Math.abs(peakFrame(up, 0) - 2_400) <= 1);
    }

    @Test
    public void streamingResamplersPreserveTimingAcrossIrregularInputBlocks() {
        int frames = 48_000;
        float[] input = new float[frames * MssDsp.CHANNELS];
        input[2_400 * MssDsp.CHANNELS] = 1f;
        input[2_400 * MssDsp.CHANNELS + 1] = 1f;

        float[] down = stream(input, 48_000, 32_000, 1_379);
        float[] up = stream(down, 32_000, 48_000, 911);

        assertEquals(32_000, down.length / MssDsp.CHANNELS);
        assertEquals(frames, up.length / MssDsp.CHANNELS);
        assertTrue(Math.abs(peakFrame(up, 0) - 2_400) <= 1);
    }

    @Test
    public void completeResampleStftIdentityWolaChainHasNoNetDelay() {
        int frames = 48_000;
        float[] input = new float[frames * MssDsp.CHANNELS];
        int impulseFrame = 2_400;
        input[impulseFrame * MssDsp.CHANNELS] = 0.75f;
        input[impulseFrame * MssDsp.CHANNELS + 1] = -0.5f;

        float[] analysisRate = stream(input, 48_000, 32_000, 1_379);
        MssDsp.FloatFrameQueue pending = new MssDsp.FloatFrameQueue();
        pending.append(analysisRate);
        java.io.ByteArrayOutputStream reconstructed = new java.io.ByteArrayOutputStream();
        while (pending.sizeFrames() > 0) {
            int validFrames = Math.min(MssDsp.CHUNK_SAMPLES, pending.sizeFrames());
            float[] block = pending.copyPadded(MssDsp.ANALYSIS_SAMPLES);
            float[] output = MssDsp.stftIdentityWola(block);
            writeFloats(reconstructed, java.util.Arrays.copyOf(output,
                    validFrames * MssDsp.CHANNELS));
            pending.discard(validFrames);
        }
        float[] roundTrip = stream(toFloats(reconstructed), 32_000, 48_000, 911);

        assertEquals(frames, roundTrip.length / MssDsp.CHANNELS);
        assertTrue(Math.abs(peakFrame(roundTrip, 0) - impulseFrame) <= 1);
        assertTrue(Math.abs(peakFrame(roundTrip, 1) - impulseFrame) <= 1);
    }

    @Test
    public void copyPaddedReflectionIsTrueMirrorNotSawtooth() {
        MssDsp.FloatFrameQueue queue = new MssDsp.FloatFrameQueue();
        // 4 stereo frames: L = [0, 1, 2, 3], R = [10, 11, 12, 13]
        queue.append(new float[] {
                0f, 10f,
                1f, 11f,
                2f, 12f,
                3f, 13f
        });

        // True edge-exclusive mirror reflection (period = 2*(4-1) = 6):
        // indices: 0, 1, 2, 3, 2, 1, 0, 1, 2, 3, 2, 1, 0
        int targetFrames = 13;
        float[] padded = queue.copyPadded(targetFrames);
        int[] expected = {0, 1, 2, 3, 2, 1, 0, 1, 2, 3, 2, 1, 0};
        for (int f = 0; f < targetFrames; f++) {
            assertEquals("Left frame " + f, expected[f], padded[f * 2], 0f);
            assertEquals("Right frame " + f, 10 + expected[f], padded[f * 2 + 1], 0f);
            if (f > 0) {
                float step = Math.abs(padded[f * 2] - padded[(f - 1) * 2]);
                assertEquals("Consecutive reflected frames must be continuous, no sawtooth jump at " + f,
                        1f, step, 0f);
            }
        }

        // Edge case: 1 available frame repeats that single frame cleanly.
        MssDsp.FloatFrameQueue single = new MssDsp.FloatFrameQueue();
        single.append(new float[] {0.25f, -0.75f});
        float[] singlePadded = single.copyPadded(5);
        for (int f = 0; f < 5; f++) {
            assertEquals(0.25f, singlePadded[f * 2], 0f);
            assertEquals(-0.75f, singlePadded[f * 2 + 1], 0f);
        }

        // Edge case: 2 available frames alternate 0, 1, 0, 1, 0 without duplicating endpoints.
        MssDsp.FloatFrameQueue pair = new MssDsp.FloatFrameQueue();
        pair.append(new float[] {1f, -1f, 2f, -2f});
        float[] pairPadded = pair.copyPadded(6);
        int[] expectedPair = {1, 2, 1, 2, 1, 2};
        for (int f = 0; f < 6; f++) {
            assertEquals(expectedPair[f], pairPadded[f * 2], 0f);
            assertEquals(-expectedPair[f], pairPadded[f * 2 + 1], 0f);
        }
    }

    @Test
    public void nonFiniteSamplesNeverPoisonWolaOrRecurrentState() {
        // 1) clamp() sanitizes NaN / +/-Inf instead of propagating NaN.
        assertEquals(0f, MssDsp.clamp(Float.NaN), 0f);
        assertEquals(0f, MssDsp.clamp(Float.POSITIVE_INFINITY), 0f);
        assertEquals(0f, MssDsp.clamp(Float.NEGATIVE_INFINITY), 0f);
        assertEquals(1f, MssDsp.clamp(2.5f), 0f);
        assertEquals(-1f, MssDsp.clamp(-2.5f), 0f);

        // 2) writeInputSpectrum handles NaN / +Inf / -Inf input samples cleanly.
        float[] poisonedInput = new float[MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS];
        poisonedInput[0] = Float.NaN;
        poisonedInput[1] = Float.POSITIVE_INFINITY;
        poisonedInput[100] = Float.NEGATIVE_INFINITY;
        poisonedInput[200] = 0.5f;
        int signalBytes = MssDsp.CHANNELS * MssDsp.FRAMES * MssDsp.BINS
                * MssDsp.COMPLEX * Float.BYTES;
        ByteBuffer inputTensor = ByteBuffer.allocateDirect(signalBytes).order(ByteOrder.nativeOrder());
        MssDsp.writeInputSpectrum(poisonedInput, inputTensor);
        for (int i = 0; i < signalBytes / Float.BYTES; i++) {
            assertTrue("Input spectrum element " + i + " must be finite",
                    Float.isFinite(inputTensor.getFloat(i * Float.BYTES)));
        }

        // 3) reconstructMusic with NaN, +Inf, -Inf, and huge spectrum magnitudes (> 1e17)
        //    must produce all-finite audio and leave overlap/overlapNorm finite for the next chunk.
        int outputBytes = MssDsp.MODEL_STEMS * signalBytes;
        ByteBuffer outputTensor = ByteBuffer.allocateDirect(outputBytes).order(ByteOrder.nativeOrder());
        int musicOffset = 2 * MssDsp.CHANNELS * MssDsp.FRAMES * MssDsp.BINS * MssDsp.COMPLEX;
        // Inject NaN, +Inf, -Inf, and extreme magnitude 1e20f (> 1e17 where pow(mag, 7/3) overflows float).
        outputTensor.putFloat((musicOffset + 0) * Float.BYTES, Float.NaN);
        outputTensor.putFloat((musicOffset + 1) * Float.BYTES, 0.5f);
        outputTensor.putFloat((musicOffset + 2) * Float.BYTES, Float.POSITIVE_INFINITY);
        outputTensor.putFloat((musicOffset + 3) * Float.BYTES, 0f);
        outputTensor.putFloat((musicOffset + 4) * Float.BYTES, Float.NEGATIVE_INFINITY);
        outputTensor.putFloat((musicOffset + 5) * Float.BYTES, Float.POSITIVE_INFINITY);
        outputTensor.putFloat((musicOffset + 6) * Float.BYTES, 1e20f);
        outputTensor.putFloat((musicOffset + 7) * Float.BYTES, 0f);
        outputTensor.putFloat((musicOffset + 8) * Float.BYTES, 5e17f);
        outputTensor.putFloat((musicOffset + 9) * Float.BYTES, -5e17f);
        // Also poison the last frame (which feeds the WOLA overlap tail).
        int lastFrameBase = musicOffset
                + (((0 * MssDsp.FRAMES + (MssDsp.FRAMES - 1)) * MssDsp.BINS + 4) * MssDsp.COMPLEX);
        outputTensor.putFloat(lastFrameBase * Float.BYTES, 2e17f);
        outputTensor.putFloat((lastFrameBase + 1) * Float.BYTES, Float.NaN);

        float[] overlap = new float[MssDsp.HOP * MssDsp.CHANNELS];
        float[] overlapNorm = new float[MssDsp.HOP];
        // Even pre-poisoned overlap state must be sanitized.
        overlap[0] = Float.NaN;
        overlap[1] = Float.POSITIVE_INFINITY;
        overlapNorm[0] = Float.NaN;

        float[] music = MssDsp.reconstructMusic(outputTensor, overlap, overlapNorm);
        for (int i = 0; i < music.length; i++) {
            assertTrue("Reconstructed music[" + i + "] must be finite", Float.isFinite(music[i]));
        }
        for (int i = 0; i < overlap.length; i++) {
            assertTrue("WOLA overlap[" + i + "] must be finite", Float.isFinite(overlap[i]));
        }
        for (int i = 0; i < overlapNorm.length; i++) {
            assertTrue("WOLA overlapNorm[" + i + "] must be finite", Float.isFinite(overlapNorm[i]));
        }

        // Subsequent clean chunk must not be poisoned by prior bad chunk's WOLA overlap.
        ByteBuffer cleanTensor = ByteBuffer.allocateDirect(outputBytes).order(ByteOrder.nativeOrder());
        cleanTensor.putFloat((musicOffset + 10) * Float.BYTES, 0.25f);
        float[] nextMusic = MssDsp.reconstructMusic(cleanTensor, overlap, overlapNorm);
        for (int i = 0; i < nextMusic.length; i++) {
            assertTrue("Next chunk music[" + i + "] must stay finite", Float.isFinite(nextMusic[i]));
        }

        // 4) mixMinusMusic sanitizes non-finite inputs cleanly.
        float[] cleanMix = MssDsp.mixMinusMusic(
                new float[] {Float.NaN, Float.POSITIVE_INFINITY, 0.5f, -0.5f},
                new float[] {0.1f, Float.NaN, Float.NEGATIVE_INFINITY, 0.25f},
                2);
        for (float v : cleanMix) {
            assertTrue("mixMinusMusic output must be finite", Float.isFinite(v));
        }

        // 5) MssModelEngine.copyState sanitizes NaN / +/-Inf in recurrent state tensors.
        ByteBuffer dstState = ByteBuffer.allocateDirect(6 * Float.BYTES).order(ByteOrder.nativeOrder());
        ByteBuffer srcState = ByteBuffer.allocateDirect(6 * Float.BYTES).order(ByteOrder.nativeOrder());
        srcState.putFloat(0, 0.5f);
        srcState.putFloat(Float.BYTES, Float.NaN);
        srcState.putFloat(2 * Float.BYTES, Float.POSITIVE_INFINITY);
        srcState.putFloat(3 * Float.BYTES, Float.NEGATIVE_INFINITY);
        srcState.putFloat(4 * Float.BYTES, -0.25f);
        srcState.putFloat(5 * Float.BYTES, 1.5f);
        MssModelEngine.copyState(dstState, srcState);
        assertEquals(0.5f, dstState.getFloat(0), 0f);
        assertEquals(0f, dstState.getFloat(Float.BYTES), 0f);
        assertEquals(0f, dstState.getFloat(2 * Float.BYTES), 0f);
        assertEquals(0f, dstState.getFloat(3 * Float.BYTES), 0f);
        assertEquals(-0.25f, dstState.getFloat(4 * Float.BYTES), 0f);
        assertEquals(1.5f, dstState.getFloat(5 * Float.BYTES), 0f);
        assertFalse(Float.isNaN(dstState.getFloat(Float.BYTES)));
    }

    @Test
    public void polyphaseDownsampleAttenuatesAliasingAbove16kHzByOver40dB() {
        int frames = 48_000;
        int inRate = 48_000;
        int outRate = 32_000;
        double freq = 19_000.0;
        float[] input = new float[frames * MssDsp.CHANNELS];
        for (int f = 0; f < frames; f++) {
            float s = (float) Math.sin(2.0 * Math.PI * freq * f / inRate);
            input[f * 2] = s;
            input[f * 2 + 1] = s;
        }

        float[] output = MssDsp.resample(input, inRate, outRate);
        int outFrames = output.length / MssDsp.CHANNELS;
        assertEquals(outRate, outFrames);

        double inSq = 0.0;
        double outSq = 0.0;
        for (int f = 2_000; f < outFrames - 2_000; f++) {
            double inSample = Math.sin(2.0 * Math.PI * freq * ((double) f * inRate / outRate) / inRate);
            inSq += inSample * inSample;
            double outSample = output[f * MssDsp.CHANNELS];
            outSq += outSample * outSample;
        }
        double inRms = Math.sqrt(inSq / (outFrames - 4_000));
        double outRms = Math.sqrt(outSq / (outFrames - 4_000));
        double attenuationDb = 20.0 * Math.log10(inRms / Math.max(outRms, 1e-12));
        assertTrue("Expected >40 dB aliasing attenuation at 19 kHz, got " + attenuationDb + " dB",
                attenuationDb > 40.0);
    }

    @Test
    public void polyphaseRoundTripPreservesPassbandSnr() {
        int frames = 48_000;
        float[] input = new float[frames * MssDsp.CHANNELS];
        for (int f = 0; f < frames; f++) {
            double t = f / 48_000.0;
            float s = (float) ((0.3 * Math.sin(2.0 * Math.PI * 1_000.0 * t)
                    + 0.3 * Math.sin(2.0 * Math.PI * 5_000.0 * t)
                    + 0.3 * Math.sin(2.0 * Math.PI * 10_000.0 * t)) / 3.0);
            input[f * 2] = s;
            input[f * 2 + 1] = s;
        }

        float[] down = stream(input, 48_000, 32_000, 1_379);
        float[] up = stream(down, 32_000, 48_000, 911);
        assertEquals(frames, up.length / MssDsp.CHANNELS);

        int start = 2_000;
        int end = frames - 2_000;
        double sigSq = 0.0;
        double errSq = 0.0;
        for (int f = start; f < end; f++) {
            double ref = input[f * 2];
            double err = up[f * 2] - ref;
            sigSq += ref * ref;
            errSq += err * err;
        }
        double snrDb = 10.0 * Math.log10(sigSq / Math.max(errSq, 1e-15));
        assertTrue("Expected >45 dB round-trip passband SNR, got " + snrDb + " dB",
                snrDb > 45.0);
    }

    @Test
    public void softLimitIsLinearBelowKneeAndSmoothlyBoundedAbove() {
        assertEquals(0f, MssDsp.softLimit(0f), 0f);
        assertEquals(0.5f, MssDsp.softLimit(0.5f), 0f);
        assertEquals(-0.89f, MssDsp.softLimit(-0.89f), 0f);
        assertEquals(0.90f, MssDsp.softLimit(0.90f), 0f);
        assertEquals(-0.90f, MssDsp.softLimit(-0.90f), 0f);

        float s1 = MssDsp.softLimit(1.0f);
        float s2 = MssDsp.softLimit(2.0f);
        float s10 = MssDsp.softLimit(10.0f);
        assertTrue(s1 > 0.90f && s1 < 1.0f);
        assertTrue(s2 > s1 && s2 < 1.0f);
        assertTrue(s10 > s2 && s10 < 1.0f);

        assertEquals(-MssDsp.softLimit(1.5f), MssDsp.softLimit(-1.5f), 1e-6f);
        float m05 = MssDsp.softLimit(0.95f);
        float m15 = MssDsp.softLimit(1.5f);
        float m50 = MssDsp.softLimit(5.0f);
        assertTrue(m05 < m15 && m15 < m50);

        assertEquals(0f, MssDsp.softLimit(Float.NaN), 0f);
        assertEquals(0f, MssDsp.softLimit(Float.POSITIVE_INFINITY), 0f);
        assertEquals(0f, MssDsp.softLimit(Float.NEGATIVE_INFINITY), 0f);
    }

    @Test
    public void musicGateSilencesNoiseFloorAndPassesRealMusic() {
        int frames = MssDsp.GATE_SUBFRAME;
        int count = frames * MssDsp.CHANNELS;

        float[] noise = new float[count];
        for (int i = 0; i < count; i++) {
            noise[i] = (i % 2 == 0 ? 1f : -1f) * 0.0005f;
        }
        float[] gatedNoise = MssDsp.applyMusicGate(noise, frames);
        assertEquals(count, gatedNoise.length);
        for (float v : gatedNoise) {
            assertEquals(0f, v, 0f);
        }

        float[] music = new float[count];
        for (int i = 0; i < count; i++) {
            music[i] = (i % 2 == 0 ? 1f : -1f) * 0.2f;
        }
        float[] gatedMusic = MssDsp.applyMusicGate(music, frames);
        for (int i = 0; i < count; i++) {
            assertEquals(music[i], gatedMusic[i], 0f);
        }

        float[] mid = new float[count];
        for (int i = 0; i < count; i++) {
            mid[i] = (i % 2 == 0 ? 1f : -1f) * 0.0029f;
        }
        float[] gatedMid = MssDsp.applyMusicGate(mid, frames);
        float outRms = (float) Math.sqrt((double) gatedMid[0] * gatedMid[0]);
        assertTrue(outRms > 0f && outRms < 0.0029f);
    }

    private static float[] stream(float[] input, int inputRate, int outputRate, int blockFrames) {
        MssDsp.StreamingResampler resampler =
                new MssDsp.StreamingResampler(inputRate, outputRate);
        java.io.ByteArrayOutputStream bytes = new java.io.ByteArrayOutputStream();
        int totalFrames = input.length / MssDsp.CHANNELS;
        for (int start = 0; start < totalFrames; start += blockFrames) {
            int count = Math.min(blockFrames, totalFrames - start);
            resampler.append(java.util.Arrays.copyOfRange(input,
                    start * MssDsp.CHANNELS, (start + count) * MssDsp.CHANNELS));
            writeFloats(bytes, resampler.drain());
        }
        writeFloats(bytes, resampler.finish());
        java.nio.ByteBuffer buffer = java.nio.ByteBuffer.wrap(bytes.toByteArray())
                .order(java.nio.ByteOrder.nativeOrder());
        float[] result = new float[buffer.remaining() / Float.BYTES];
        for (int i = 0; i < result.length; i++) {
            result[i] = buffer.getFloat();
        }
        return result;
    }

    private static void writeFloats(java.io.ByteArrayOutputStream output, float[] samples) {
        java.nio.ByteBuffer buffer = java.nio.ByteBuffer.allocate(samples.length * Float.BYTES)
                .order(java.nio.ByteOrder.nativeOrder());
        for (float sample : samples) {
            buffer.putFloat(sample);
        }
        output.write(buffer.array(), 0, buffer.position());
    }

    private static float[] toFloats(java.io.ByteArrayOutputStream output) {
        java.nio.ByteBuffer buffer = java.nio.ByteBuffer.wrap(output.toByteArray())
                .order(java.nio.ByteOrder.nativeOrder());
        float[] result = new float[buffer.remaining() / Float.BYTES];
        for (int i = 0; i < result.length; i++) {
            result[i] = buffer.getFloat();
        }
        return result;
    }

    private static int peakFrame(float[] interleaved, int channel) {
        int peak = 0;
        for (int i = 1; i < interleaved.length / 2; i++) {
            if (Math.abs(interleaved[i * 2 + channel]) > Math.abs(interleaved[peak * 2 + channel])) {
                peak = i;
            }
        }
        return peak;
    }
}
