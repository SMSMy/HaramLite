package com.newtube.audioengine;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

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
