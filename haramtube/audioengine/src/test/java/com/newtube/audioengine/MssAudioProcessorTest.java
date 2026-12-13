package com.newtube.audioengine;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import androidx.media3.common.C;
import androidx.media3.common.audio.AudioProcessor;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.concurrent.TimeUnit;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class MssAudioProcessorTest {
    @Test
    public void supportedRatesAndUnsupportedLayoutsConfigureSafely() {
        MssAudioProcessor processor = new MssAudioProcessor(
                RuntimeEnvironment.getApplication(), new SilentModel());
        try {
            for (int rate : new int[] {32_000, 44_100, 48_000}) {
                assertEquals(rate, processor.configure(
                        new AudioProcessor.AudioFormat(rate, 2, C.ENCODING_PCM_16BIT)).sampleRate);
                assertTrue(processor.isActive());
            }

            assertEquals(AudioProcessor.AudioFormat.NOT_SET, processor.configure(
                    new AudioProcessor.AudioFormat(48_000, 1, C.ENCODING_PCM_16BIT)));
            assertFalse(processor.isActive());
            assertEquals(AudioProcessor.AudioFormat.NOT_SET, processor.configure(
                    new AudioProcessor.AudioFormat(48_000, 6, C.ENCODING_PCM_16BIT)));
            assertEquals(AudioProcessor.AudioFormat.NOT_SET, processor.configure(
                    new AudioProcessor.AudioFormat(96_000, 2, C.ENCODING_PCM_16BIT)));
        } finally {
            processor.reset();
        }
    }

    @Test
    public void queueEndOfStreamDrainsFinalPartialBuffer() throws Exception {
        int frames = 997;
        MssAudioProcessor processor = new MssAudioProcessor(
                RuntimeEnvironment.getApplication(), new SilentModel());
        processor.configure(new AudioProcessor.AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT));
        processor.setEnabled(true);
        ByteBuffer input = ByteBuffer.allocateDirect(frames * 2 * Short.BYTES)
                .order(ByteOrder.LITTLE_ENDIAN);
        while (input.hasRemaining()) {
            input.putShort((short) 0);
        }
        input.flip();
        processor.queueInput(input);
        assertFalse(input.hasRemaining());
        processor.queueEndOfStream();

        int outputBytes = 0;
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
        try {
            while (!processor.isEnded() && System.nanoTime() < deadline) {
                ByteBuffer output = processor.getOutput();
                if (output.hasRemaining()) {
                    outputBytes += output.remaining();
                    output.position(output.limit());
                } else {
                    Thread.sleep(2);
                }
            }
            assertTrue(processor.isEnded());
            assertEquals(frames * 2 * Short.BYTES, outputBytes);
        } finally {
            processor.reset();
        }
    }

    @Test
    public void filteringBypassesAboveTwoTimesPlaybackSpeed() {
        MssAudioProcessor processor = new MssAudioProcessor(
                RuntimeEnvironment.getApplication(), new SilentModel());
        try {
            processor.configure(new AudioProcessor.AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT));
            processor.setEnabled(true);
            assertTrue(processor.isFilteringRequested());
            processor.setPlaybackSpeed(2.01f);
            assertTrue(processor.isBypassedForSpeed());
            assertFalse(processor.isFilteringRequested());
            processor.setPlaybackSpeed(2f);
            assertTrue(processor.isFilteringRequested());
        } finally {
            processor.reset();
        }
    }

    @Test
    public void bypassOutputDoesNotRetainMedia3InputBuffer() {
        MssAudioProcessor processor = new MssAudioProcessor(
                RuntimeEnvironment.getApplication(), new SilentModel());
        try {
            processor.configure(new AudioProcessor.AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT));
            ByteBuffer input = ByteBuffer.allocateDirect(8).order(ByteOrder.LITTLE_ENDIAN);
            input.putShort((short) 101);
            input.putShort((short) -202);
            input.putShort((short) 303);
            input.putShort((short) -404);
            input.flip();

            processor.queueInput(input);
            assertFalse(input.hasRemaining());

            ByteBuffer reusedInput = input.duplicate().order(ByteOrder.LITTLE_ENDIAN);
            reusedInput.clear();
            while (reusedInput.hasRemaining()) {
                reusedInput.putShort((short) 0);
            }

            ByteBuffer output = processor.getOutput().order(ByteOrder.LITTLE_ENDIAN);
            assertTrue(output.isDirect());
            assertEquals(101, output.getShort());
            assertEquals(-202, output.getShort());
            assertEquals(303, output.getShort());
            assertEquals(-404, output.getShort());
        } finally {
            processor.reset();
        }
    }

    @Test
    public void enableBeforeConfigureSyncsWorkerGenerationAndFiltersCleanly() throws Exception {
        int frames = 997;
        MssAudioProcessor processor = new MssAudioProcessor(
                RuntimeEnvironment.getApplication(), new SilentModel());
        processor.setListener(new MssAudioProcessor.Listener() {
            @Override
            public void onFirstOutputAvailable(int generation) {
            }

            @Override
            public void onProcessingFailure(Throwable failure, int generation) {
                throw new AssertionError("Unexpected processing failure", failure);
            }
        });
        try {
            processor.setEnabled(true);
            processor.configure(new AudioProcessor.AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT));
            ByteBuffer input = ByteBuffer.allocateDirect(frames * 2 * Short.BYTES)
                    .order(ByteOrder.LITTLE_ENDIAN);
            while (input.hasRemaining()) {
                input.putShort((short) 0);
            }
            input.flip();
            processor.queueInput(input);
            assertFalse(input.hasRemaining());
            processor.queueEndOfStream();

            int outputBytes = 0;
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
            while (!processor.isEnded() && System.nanoTime() < deadline) {
                ByteBuffer output = processor.getOutput();
                if (output.hasRemaining()) {
                    outputBytes += output.remaining();
                    output.position(output.limit());
                } else {
                    Thread.sleep(2);
                }
            }
            assertTrue(processor.isEnabled());
            assertTrue(processor.isEnded());
            assertEquals(frames * 2 * Short.BYTES, outputBytes);
        } finally {
            processor.reset();
        }
    }

    private static final class SilentModel implements MssAudioWorker.Model {
        @Override
        public void prepare() {
        }

        @Override
        public float[] removeMusic(float[] analysisBlock, int generation) {
            return new float[analysisBlock.length];
        }

        @Override
        public void reset(int generation) {
        }
    }
}
