package com.newtube.audioengine;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import androidx.annotation.Nullable;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.AuxEffectInfo;
import androidx.media3.common.C;
import androidx.media3.common.Format;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.exoplayer.audio.AudioSink;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.Shadows;
import org.robolectric.annotation.Config;

import android.os.Looper;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class MssAudioSinkTest {
    private static final int SAMPLE_RATE = 48_000;
    private static final int FRAME_BYTES = MssDsp.CHANNELS * Short.BYTES;

    @Test
    public void sustainedPlaybackWithAsyncLatencyExceedingAudioTrackBufferHasZeroUnderruns()
            throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        AtomicInteger inferenceCount = new AtomicInteger();
        AtomicInteger wakeupCount = new AtomicInteger();
        AtomicInteger firstOutputCount = new AtomicInteger();
        CountDownLatch firstOutputLatch = new CountDownLatch(1);
        MssAudioWorker.Model slowModel = new MssAudioWorker.Model() {
            @Override
            public void prepare() {
            }

            @Override
            public float[] removeMusic(float[] analysisBlock, int generation) throws Exception {
                inferenceCount.incrementAndGet();
                Thread.sleep(600);
                return new float[analysisBlock.length];
            }

            @Override
            public void reset(int generation) {
            }
        };

        MssAudioSink sink = new MssAudioSink(delegate, slowModel);
        sink.setWakeupCallback(wakeupCount::incrementAndGet);
        sink.setListener(new MssAudioListener() {
            @Override
            public void onFirstOutputAvailable(int generation) {
                firstOutputCount.incrementAndGet();
                firstOutputLatch.countDown();
            }

            @Override
            public void onProcessingFailure(Throwable failure, int generation) {
                throw new AssertionError("Unexpected processing failure", failure);
            }
        });

        try {
            Format pcm48k = pcmFormat(SAMPLE_RATE, 2);
            sink.configure(pcm48k, 0, null);
            sink.setEnabled(true);

            int totalFramesToFeed = SAMPLE_RATE * 13; // 13s (> 8.45s periodic failure window)
            int chunkFrames = (SAMPLE_RATE * 20) / 1000; // 20 ms decoder packets
            int fedFrames = 0;
            long inputPtsUs = 0;
            ByteBuffer currentInput = null;
            boolean startedPlaying = false;

            long lastTickNs = System.nanoTime();
            long deadlineNs = lastTickNs + TimeUnit.SECONDS.toNanos(25);
            while (System.nanoTime() < deadlineNs) {
                if (fedFrames < totalFramesToFeed) {
                    for (int burst = 0; burst < 16 && fedFrames < totalFramesToFeed; burst++) {
                        if (currentInput == null || !currentInput.hasRemaining()) {
                            int frames = Math.min(chunkFrames, totalFramesToFeed - fedFrames);
                            currentInput = zeroPcmBuffer(frames);
                        }
                        int beforeFrames = currentInput.remaining() / FRAME_BYTES;
                        if (sink.handleBuffer(currentInput, inputPtsUs, 1)) {
                            fedFrames += beforeFrames;
                            inputPtsUs += (beforeFrames * 1_000_000L) / SAMPLE_RATE;
                            currentInput = null;
                        } else {
                            break;
                        }
                    }
                } else {
                    sink.playToEndOfStream();
                }

                sink.drainOutput();
                if (!startedPlaying && sink.hasPendingData()) {
                    sink.play();
                    startedPlaying = true;
                    lastTickNs = System.nanoTime();
                }

                if (startedPlaying) {
                    long nowNs = System.nanoTime();
                    long elapsedMs = TimeUnit.NANOSECONDS.toMillis(nowNs - lastTickNs);
                    if (elapsedMs > 0) {
                        delegate.advancePlaybackMs((int) elapsedMs);
                        lastTickNs = nowNs;
                    }
                }

                if (fedFrames >= totalFramesToFeed && sink.isEnded()) {
                    break;
                }
                Thread.sleep(10);
            }

            Shadows.shadowOf(Looper.getMainLooper()).idle();
            assertTrue("First output notification never arrived", firstOutputLatch.await(2, TimeUnit.SECONDS));
            assertTrue("Expected EOS completion within deadline", sink.isEnded());
            assertTrue("Expected >= 6 HTP chunks processed, got " + inferenceCount.get(),
                    inferenceCount.get() >= 6);
            assertTrue("Expected worker wakeups >= 6, got " + wakeupCount.get(),
                    wakeupCount.get() >= 6);
            assertEquals(1, firstOutputCount.get());
            assertEquals(0, delegate.underrunCount);
            assertEquals(0, delegate.discontinuityCount);
            assertEquals((long) totalFramesToFeed * FRAME_BYTES, delegate.totalWrittenBytes);
        } finally {
            sink.release();
        }
    }

    @Test
    public void passthroughWhenDisabledOrUnsupportedFormatForwardsDirectly() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        AtomicInteger inferenceCount = new AtomicInteger();
        MssAudioSink sink = new MssAudioSink(delegate, countingModel(inferenceCount));
        try {
            Format pcm48k = pcmFormat(SAMPLE_RATE, 2);
            sink.configure(pcm48k, 0, null);
            sink.play();

            ByteBuffer buffer = zeroPcmBuffer(960);
            assertTrue(sink.handleBuffer(buffer, 0L, 1));
            assertFalse(buffer.hasRemaining());
            assertEquals(960 * FRAME_BYTES, delegate.totalWrittenBytes);
            assertEquals(0, inferenceCount.get());

            Format monoFormat = pcmFormat(SAMPLE_RATE, 1);
            sink.flush();
            sink.configure(monoFormat, 0, null);
            sink.setEnabled(true);
            ByteBuffer monoBuffer = ByteBuffer.allocateDirect(960 * Short.BYTES)
                    .order(ByteOrder.LITTLE_ENDIAN);
            monoBuffer.limit(monoBuffer.capacity());
            assertTrue(sink.handleBuffer(monoBuffer, 0L, 1));
            assertEquals(0, inferenceCount.get());
        } finally {
            sink.release();
        }
    }

    @Test
    public void flushAndSeekClearsPendingDelegateBufferAndDropsStaleGeneration() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(40); // tiny 40ms AudioTrack so delegate holds pending buffer
        CountDownLatch gen1InferenceStarted = new CountDownLatch(1);
        CountDownLatch releaseGen1 = new CountDownLatch(1);
        AtomicInteger gen2Inferences = new AtomicInteger();
        MssAudioWorker.Model blockingModel = new MssAudioWorker.Model() {
            @Override
            public void prepare() {
            }

            @Override
            public float[] removeMusic(float[] analysisBlock, int generation) throws Exception {
                if (generation == 0) {
                    gen1InferenceStarted.countDown();
                    assertTrue(releaseGen1.await(5, TimeUnit.SECONDS));
                } else {
                    gen2Inferences.incrementAndGet();
                }
                return new float[analysisBlock.length];
            }

            @Override
            public void reset(int generation) {
            }
        };

        MssAudioSink sink = new MssAudioSink(delegate, blockingModel);
        try {
            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.setEnabled(true);
            sink.play();

            // Feed enough for one full 32k analysis block (~2.02s @ 48kHz).
            feedFrames(sink, SAMPLE_RATE * 3, 0L);
            assertTrue(gen1InferenceStarted.await(5, TimeUnit.SECONDS));

            // Seek/flush while gen 0 inference is still running; this bumps generation to 1.
            sink.flush();
            releaseGen1.countDown();

            long seekPtsUs = 60_000_000L;
            int seekFrames = SAMPLE_RATE * 3;
            feedFrames(sink, seekFrames, seekPtsUs);
            sink.playToEndOfStream();

            drainUntilEnded(sink, delegate);
            assertTrue(sink.isEnded());
            assertTrue(gen2Inferences.get() >= 1);
            assertEquals(seekPtsUs, delegate.firstWrittenPtsUs);
            assertEquals((long) seekFrames * FRAME_BYTES, delegate.totalWrittenBytes);
        } finally {
            releaseGen1.countDown();
            sink.release();
        }
    }

    @Test
    public void disableMidStreamBeforeFlushNeverViolatesDelegateBufferIdentity() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(40); // holds pending buffer after 40ms slice
        MssAudioSink sink = new MssAudioSink(delegate, new SilentModel());
        try {
            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.setEnabled(true);
            sink.play();

            feedFrames(sink, SAMPLE_RATE * 3, 0L);
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
            while (delegate.heldBuffer == null && System.nanoTime() < deadline) {
                sink.drainOutput();
                Thread.sleep(5);
            }
            assertTrue("Expected delegate to retain a pending buffer", delegate.heldBuffer != null);

            // Disable MSS mid-stream before ExoPlayer calls flush(); handleBuffer must not pass
            // a raw input buffer while delegate still holds pendingDelegateBuffer.
            sink.setEnabled(false);
            ByteBuffer newRawBuffer = zeroPcmBuffer(960);
            assertFalse(sink.handleBuffer(newRawBuffer, 3_000_000L, 1));
            assertEquals(960 * FRAME_BYTES, newRawBuffer.remaining());

            // Drain delegate cleanly without identity errors, then flush switches to passthrough.
            delegate.advancePlaybackMs(100);
            sink.drainOutput();
            sink.flush();

            assertTrue(sink.handleBuffer(newRawBuffer, 3_000_000L, 1));
            assertFalse(newRawBuffer.hasRemaining());
        } finally {
            sink.release();
        }
    }

    @Test
    public void endOfStreamDrainsAllQueuedChunksBeforeForwardingPlayToEndOfStream() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        MssAudioSink sink = new MssAudioSink(delegate, new SilentModel());
        try {
            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.setEnabled(true);
            sink.play();

            int totalFrames = SAMPLE_RATE * 5;
            feedFrames(sink, totalFrames, 0L);
            sink.playToEndOfStream();
            assertFalse("EOS must wait for worker chunks and delegate drain", delegate.eosSignaled);

            drainUntilEnded(sink, delegate);
            assertTrue(delegate.eosSignaled);
            assertTrue(sink.isEnded());
            assertEquals((long) totalFrames * FRAME_BYTES, delegate.totalWrittenBytes);
        } finally {
            sink.release();
        }
    }

    @Test
    public void enableMidPassthroughWaitsForFlushAndPreservesDelegateBufferIdentity()
            throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(40);
        AtomicInteger inferenceCount = new AtomicInteger();
        MssAudioSink sink = new MssAudioSink(delegate, countingModel(inferenceCount));
        try {
            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.play();

            // 60 ms buffer exceeds 40 ms delegate capacity so delegate retains heldBuffer (20 ms left).
            ByteBuffer rawBuffer = zeroPcmBuffer((SAMPLE_RATE * 60) / 1000);
            assertFalse(sink.handleBuffer(rawBuffer, 0L, 1));
            assertTrue("Expected delegate to retain rawBuffer", delegate.heldBuffer == rawBuffer);

            // Enabling MSS mid-passthrough before flush must keep passing the held buffer cleanly
            // without switching to worker mode or violating delegate buffer identity.
            sink.setEnabled(true);
            assertFalse(sink.handleBuffer(rawBuffer, 0L, 1));
            assertEquals(0, inferenceCount.get());

            delegate.advancePlaybackMs(40);
            assertTrue(sink.handleBuffer(rawBuffer, 0L, 1));
            assertFalse(rawBuffer.hasRemaining());
            assertEquals(0, inferenceCount.get());

            // Flushing starts a new generation with MSS filtering active.
            sink.flush();
            int filteredFrames = SAMPLE_RATE * 3;
            feedFrames(sink, filteredFrames, 1_000_000L);
            sink.playToEndOfStream();
            drainUntilEnded(sink, delegate);
            assertTrue(sink.isEnded());
            assertTrue(inferenceCount.get() >= 1);
            assertEquals(1_000_000L, delegate.firstWrittenPtsUs);
            assertEquals((long) filteredFrames * FRAME_BYTES, delegate.totalWrittenBytes);
        } finally {
            sink.release();
        }
    }

    @Test
    public void coldStartFlushBeforeConfigureStartsWorkerAtCurrentGeneration() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        AtomicInteger inferenceCount = new AtomicInteger();
        AtomicInteger firstOutputGeneration = new AtomicInteger(-1);
        CountDownLatch firstOutputLatch = new CountDownLatch(1);
        MssAudioSink sink = new MssAudioSink(delegate, countingModel(inferenceCount));
        sink.setListener(new MssAudioListener() {
            @Override
            public void onFirstOutputAvailable(int generation) {
                firstOutputGeneration.set(generation);
                firstOutputLatch.countDown();
            }

            @Override
            public void onProcessingFailure(Throwable failure, int generation) {
                throw new AssertionError("Unexpected processing failure", failure);
            }
        });
        try {
            // Mirrors cold start with auto-start enabled: MediaCodecAudioRenderer.enable() calls
            // onPositionReset() -> audioSink.flush() BEFORE the decoder emits its output format.
            sink.setEnabled(true);
            sink.flush();
            assertEquals(1, sink.generation());

            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.play();

            ByteBuffer firstPacket = zeroPcmBuffer(960);
            assertTrue("First packet must be accepted after flush-before-configure",
                    sink.handleBuffer(firstPacket, 0L, 1));
            assertFalse(firstPacket.hasRemaining());

            int remainingFrames = SAMPLE_RATE * 3 - 960;
            feedFrames(sink, remainingFrames, (960L * 1_000_000L) / SAMPLE_RATE);
            sink.playToEndOfStream();
            drainUntilEnded(sink, delegate);

            Shadows.shadowOf(Looper.getMainLooper()).idle();
            assertTrue("First output notification never arrived",
                    firstOutputLatch.await(2, TimeUnit.SECONDS));
            assertEquals(1, firstOutputGeneration.get());
            assertTrue(sink.isEnded());
            assertTrue(inferenceCount.get() >= 1);
            assertEquals((long) SAMPLE_RATE * 3 * FRAME_BYTES, delegate.totalWrittenBytes);
        } finally {
            sink.release();
        }
    }

    @Test
    public void resetAndSampleRateSwitchKeepWorkerGenerationSynchronized() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        AtomicInteger inferenceCount = new AtomicInteger();
        MssAudioSink sink = new MssAudioSink(delegate, countingModel(inferenceCount));
        try {
            sink.setEnabled(true);
            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.play();
            feedFrames(sink, SAMPLE_RATE * 3, 0L);
            sink.playToEndOfStream();
            drainUntilEnded(sink, delegate);
            assertTrue(sink.isEnded());
            int afterFirstStream = inferenceCount.get();
            assertTrue(afterFirstStream >= 1);

            // Reset destroys worker and increments generation; reconfiguring at 44.1 kHz must sync.
            sink.reset();
            int nextRate = 44_100;
            sink.configure(pcmFormat(nextRate, 2), 0, null);
            sink.play();
            int secondStreamFrames = nextRate * 3;
            feedFrames(sink, secondStreamFrames, 0L, nextRate);
            sink.playToEndOfStream();
            drainUntilEnded(sink, delegate);

            assertTrue(sink.isEnded());
            int afterSecondStream = inferenceCount.get();
            assertTrue(afterSecondStream > afterFirstStream);
            assertEquals((long) secondStreamFrames * FRAME_BYTES, delegate.totalWrittenBytes);

            // Flush + sample-rate change (44.1 kHz -> 48 kHz) replaces worker while generation > 0.
            sink.flush();
            sink.configure(pcmFormat(SAMPLE_RATE, 2), 0, null);
            sink.play();
            int thirdStreamFrames = SAMPLE_RATE * 3;
            feedFrames(sink, thirdStreamFrames, 0L, SAMPLE_RATE);
            sink.playToEndOfStream();
            drainUntilEnded(sink, delegate);

            assertTrue(sink.isEnded());
            assertTrue(inferenceCount.get() > afterSecondStream);
            assertEquals((long) thirdStreamFrames * FRAME_BYTES, delegate.totalWrittenBytes);
        } finally {
            sink.release();
        }
    }

    @Test
    public void audioSinkDefersSuperConfigureUntilDrainAndEndOfStream() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        AtomicInteger inferenceCount = new AtomicInteger();
        MssAudioSink sink = new MssAudioSink(delegate, countingModel(inferenceCount));
        try {
            Format pcm48k = pcmFormat(48_000, 2);
            Format pcm44k = pcmFormat(44_100, 2);
            sink.setEnabled(true);
            sink.configure(pcm48k, 0, null);
            assertEquals(1, delegate.configuredRates.size());
            assertEquals(Integer.valueOf(48_000), delegate.configuredRates.get(0));
            sink.play();

            // Feed 3 seconds of 48 kHz stereo audio so activeFiltering is running.
            int firstStreamFrames = 48_000 * 3;
            feedFrames(sink, firstStreamFrames, 0L, 48_000);

            // Request mid-stream format switch to 44.1 kHz without flush().
            // super.configure(pcm44k) MUST be deferred until all 48 kHz chunks drain and delegate ends.
            sink.configure(pcm44k, 0, null);
            assertEquals("super.configure must be deferred while old stream is active",
                    1, delegate.configuredRates.size());
            assertFalse("sink.isEnded() must be false while pending format switch is active",
                    sink.isEnded());

            // Submitting 44.1 kHz input before old stream drains & ends must return false.
            ByteBuffer newStreamProbe = zeroPcmBuffer(960);
            assertFalse(sink.handleBuffer(newStreamProbe, 0L, 1));
            assertEquals(960 * FRAME_BYTES, newStreamProbe.remaining());

            // Drain until worker finishes and delegate receives playToEndOfStream(), while keeping
            // delegate AudioTrack buffered (do NOT advance playback to 0 yet).
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
            while (!delegate.eosSignaled && System.nanoTime() < deadline) {
                sink.drainOutput();
                delegate.advancePlaybackMs(20);
                Thread.sleep(2);
            }
            assertTrue("Expected playToEndOfStream on delegate before switching format",
                    delegate.eosSignaled);
            assertEquals("All 48 kHz frames must be written before format switch",
                    (long) firstStreamFrames * FRAME_BYTES, delegate.totalWrittenBytes);

            // Even if EOS was signaled, if delegate still has buffered audio (!delegate.isEnded()),
            // super.configure(pcm44k) must wait until delegate.isEnded() becomes true.
            if (!delegate.isEnded()) {
                assertEquals("super.configure must wait until delegate.isEnded()",
                        1, delegate.configuredRates.size());
            }

            // Now let delegate finish playing out the remaining buffered 48 kHz audio.
            while (delegate.configuredRates.size() < 2 && System.nanoTime() < deadline) {
                delegate.advancePlaybackMs(100);
                sink.drainOutput();
                Thread.sleep(2);
            }

            assertEquals("Expected deferred super.configure(44100) after drain + EOS",
                    2, delegate.configuredRates.size());
            assertEquals(Integer.valueOf(44_100), delegate.configuredRates.get(1));

            // Verify strict event ordering: configure(48k) -> playToEndOfStream -> configure(44.1k).
            int idxConfigure48k = delegate.events.indexOf("configure:48000");
            int idxEos = delegate.events.indexOf("playToEndOfStream");
            int idxConfigure44k = delegate.events.indexOf("configure:44100");
            assertTrue("Missing configure:48000", idxConfigure48k >= 0);
            assertTrue("Missing playToEndOfStream", idxEos > idxConfigure48k);
            assertTrue("configure:44100 must occur AFTER playToEndOfStream, events=" + delegate.events,
                    idxConfigure44k > idxEos);

            // Verify new 44.1 kHz stream now flows cleanly through the reconfigured sink.
            int secondStreamFrames = 44_100 * 3;
            int beforeSecondInferences = inferenceCount.get();
            feedFrames(sink, secondStreamFrames, 0L, 44_100);
            sink.playToEndOfStream();
            drainUntilEnded(sink, delegate);
            assertTrue(sink.isEnded());
            assertTrue(inferenceCount.get() > beforeSecondInferences);
            assertEquals((long) (firstStreamFrames + secondStreamFrames) * FRAME_BYTES,
                    delegate.totalWrittenBytes);
        } finally {
            sink.release();
        }
    }

    @Test
    public void onPassthroughActiveEmittedForUnsupportedFormats() throws Exception {
        FakeAudioSink delegate = new FakeAudioSink(400);
        List<Integer> passthroughGens = new ArrayList<>();
        MssAudioSink sink = new MssAudioSink(delegate, new SilentModel());
        sink.setListener(new MssAudioListener() {
            @Override
            public void onFirstOutputAvailable(int generation) {
            }

            @Override
            public void onProcessingFailure(Throwable failure, int generation) {
                throw new AssertionError("Unexpected failure", failure);
            }

            @Override
            public void onPassthroughActive(int generation) {
                passthroughGens.add(generation);
            }
        });
        try {
            sink.setEnabled(true);

            // Mono (channels != 2) triggers onPassthroughActive once for this generation.
            sink.configure(pcmFormat(48_000, 1), 0, null);
            Shadows.shadowOf(Looper.getMainLooper()).idle();
            assertEquals(1, passthroughGens.size());
            assertEquals(Integer.valueOf(sink.generation()), passthroughGens.get(0));

            // 5.1 surround on next generation triggers onPassthroughActive again.
            sink.flush();
            sink.configure(pcmFormat(48_000, 6), 0, null);
            Shadows.shadowOf(Looper.getMainLooper()).idle();
            assertEquals(2, passthroughGens.size());
            assertEquals(Integer.valueOf(sink.generation()), passthroughGens.get(1));

            // Unsupported 96 kHz stereo on next generation triggers onPassthroughActive.
            sink.flush();
            sink.configure(pcmFormat(96_000, 2), 0, null);
            Shadows.shadowOf(Looper.getMainLooper()).idle();
            assertEquals(3, passthroughGens.size());
            assertEquals(Integer.valueOf(sink.generation()), passthroughGens.get(2));

            // Supported 48 kHz stereo does NOT trigger onPassthroughActive.
            sink.flush();
            sink.configure(pcmFormat(48_000, 2), 0, null);
            Shadows.shadowOf(Looper.getMainLooper()).idle();
            assertEquals(3, passthroughGens.size());
        } finally {
            sink.release();
        }
    }

    private static void feedFrames(MssAudioSink sink, int totalFrames, long startPtsUs)
            throws Exception {
        feedFrames(sink, totalFrames, startPtsUs, SAMPLE_RATE);
    }

    private static void feedFrames(MssAudioSink sink, int totalFrames, long startPtsUs,
            int sampleRate) throws Exception {
        int fed = 0;
        int packetFrames = 960;
        while (fed < totalFrames) {
            int count = Math.min(packetFrames, totalFrames - fed);
            ByteBuffer input = zeroPcmBuffer(count);
            long ptsUs = startPtsUs + (fed * 1_000_000L) / sampleRate;
            if (sink.handleBuffer(input, ptsUs, 1)) {
                fed += count;
            } else {
                sink.drainOutput();
                Thread.sleep(5);
            }
        }
    }

    private static void drainUntilEnded(MssAudioSink sink, FakeAudioSink delegate) throws Exception {
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
        while (!sink.isEnded() && System.nanoTime() < deadline) {
            sink.playToEndOfStream();
            sink.drainOutput();
            delegate.advancePlaybackMs(40);
            Thread.sleep(2);
        }
    }

    private static Format pcmFormat(int sampleRate, int channels) {
        return new Format.Builder()
                .setSampleMimeType(MimeTypes.AUDIO_RAW)
                .setSampleRate(sampleRate)
                .setChannelCount(channels)
                .setPcmEncoding(C.ENCODING_PCM_16BIT)
                .build();
    }

    private static ByteBuffer zeroPcmBuffer(int frames) {
        ByteBuffer buffer = ByteBuffer.allocateDirect(frames * FRAME_BYTES)
                .order(ByteOrder.LITTLE_ENDIAN);
        buffer.limit(buffer.capacity());
        return buffer;
    }

    private static MssAudioWorker.Model countingModel(AtomicInteger count) {
        return new SilentModel() {
            @Override
            public float[] removeMusic(float[] analysisBlock, int generation) {
                count.incrementAndGet();
                return super.removeMusic(analysisBlock, generation);
            }
        };
    }

    private static class SilentModel implements MssAudioWorker.Model {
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

    private static final class FakeAudioSink implements AudioSink {
        private final int bufferMs;
        private int sampleRate = SAMPLE_RATE;
        private int capacityBytes;
        private int bufferedBytes;
        private boolean playing;
        private boolean hasWritten;
        private boolean needsSync;
        private boolean eosSignaled;
        private long startPtsUs;
        private long submittedBytes;
        long firstWrittenPtsUs = C.TIME_UNSET;
        long totalWrittenBytes;
        int underrunCount;
        int discontinuityCount;
        final List<Integer> configuredRates = new ArrayList<>();
        final List<String> events = new ArrayList<>();
        @Nullable
        ByteBuffer heldBuffer;
        @Nullable
        private Listener listener;
        private PlaybackParameters playbackParameters = PlaybackParameters.DEFAULT;
        private AudioAttributes audioAttributes = AudioAttributes.DEFAULT;
        private boolean skipSilenceEnabled;

        FakeAudioSink(int bufferMs) {
            this.bufferMs = bufferMs;
            this.capacityBytes = Math.max(FRAME_BYTES, ((SAMPLE_RATE * bufferMs) / 1000) * FRAME_BYTES);
        }

        void advancePlaybackMs(int ms) {
            if (!playing || ms <= 0) {
                return;
            }
            int drainBytes = ((sampleRate * ms) / 1000) * FRAME_BYTES;
            if (hasWritten && !eosSignaled && bufferedBytes < drainBytes) {
                underrunCount++;
            }
            bufferedBytes = Math.max(0, bufferedBytes - drainBytes);
        }

        @Override
        public void setListener(Listener listener) {
            this.listener = listener;
        }

        @Override
        public boolean supportsFormat(Format format) {
            return MimeTypes.AUDIO_RAW.equals(format.sampleMimeType);
        }

        @Override
        public int getFormatSupport(Format format) {
            return supportsFormat(format) ? SINK_FORMAT_SUPPORTED_DIRECTLY : SINK_FORMAT_UNSUPPORTED;
        }

        @Override
        public long getCurrentPositionUs(boolean sourceEnded) {
            if (!hasWritten) {
                return CURRENT_POSITION_NOT_SET;
            }
            long playedFrames = Math.max(0L, (totalWrittenBytes - bufferedBytes) / FRAME_BYTES);
            return startPtsUs + (playedFrames * 1_000_000L) / sampleRate;
        }

        @Override
        public void configure(Format inputFormat, int specifiedBufferSize, @Nullable int[] outputChannels) {
            this.sampleRate = inputFormat.sampleRate > 0 ? inputFormat.sampleRate : SAMPLE_RATE;
            this.capacityBytes = Math.max(FRAME_BYTES,
                    ((this.sampleRate * bufferMs) / 1000) * FRAME_BYTES);
            this.configuredRates.add(this.sampleRate);
            this.events.add("configure:" + this.sampleRate);
            if (eosSignaled && bufferedBytes == 0 && heldBuffer == null) {
                eosSignaled = false;
                hasWritten = false;
                submittedBytes = 0;
                startPtsUs = 0;
            }
        }

        @Override
        public void play() {
            playing = true;
        }

        @Override
        public void handleDiscontinuity() {
            needsSync = true;
            discontinuityCount++;
        }

        @Override
        public boolean handleBuffer(ByteBuffer buffer, long presentationTimeUs, int encodedAccessUnitCount)
                throws InitializationException, WriteException {
            assertTrue("Delegate inputBuffer identity violated",
                    heldBuffer == null || buffer == heldBuffer);
            assertEquals("Delegate inputBuffer must be LITTLE_ENDIAN",
                    ByteOrder.LITTLE_ENDIAN, buffer.order());
            if (!buffer.hasRemaining()) {
                return true;
            }
            if (heldBuffer == null) {
                if (!hasWritten) {
                    startPtsUs = presentationTimeUs;
                    firstWrittenPtsUs = presentationTimeUs;
                    hasWritten = true;
                    needsSync = false;
                } else {
                    long expectedPtsUs = startPtsUs + ((submittedBytes / FRAME_BYTES) * 1_000_000L) / sampleRate;
                    if (needsSync) {
                        startPtsUs = presentationTimeUs - ((submittedBytes / FRAME_BYTES) * 1_000_000L) / sampleRate;
                        needsSync = false;
                    } else if (Math.abs(presentationTimeUs - expectedPtsUs) > 200_000L) {
                        throw new AssertionError("Unexpected PTS discontinuity: expected="
                                + expectedPtsUs + " actual=" + presentationTimeUs);
                    }
                }
                submittedBytes += buffer.remaining();
            }

            int space = Math.max(0, capacityBytes - bufferedBytes);
            int writeBytes = Math.min(buffer.remaining(), space);
            if (writeBytes > 0) {
                buffer.position(buffer.position() + writeBytes);
                bufferedBytes += writeBytes;
                totalWrittenBytes += writeBytes;
            }
            if (buffer.hasRemaining()) {
                heldBuffer = buffer;
                return false;
            }
            heldBuffer = null;
            return true;
        }

        @Override
        public void playToEndOfStream() {
            if (!eosSignaled) {
                events.add("playToEndOfStream");
            }
            eosSignaled = true;
        }

        @Override
        public boolean isEnded() {
            return eosSignaled && bufferedBytes == 0 && heldBuffer == null;
        }

        @Override
        public boolean hasPendingData() {
            return bufferedBytes > 0 || heldBuffer != null;
        }

        @Override
        public void setPlaybackParameters(PlaybackParameters playbackParameters) {
            this.playbackParameters = playbackParameters;
        }

        @Override
        public PlaybackParameters getPlaybackParameters() {
            return playbackParameters;
        }

        @Override
        public void setSkipSilenceEnabled(boolean skipSilenceEnabled) {
            this.skipSilenceEnabled = skipSilenceEnabled;
        }

        @Override
        public boolean getSkipSilenceEnabled() {
            return skipSilenceEnabled;
        }

        @Override
        public void setAudioAttributes(AudioAttributes audioAttributes) {
            this.audioAttributes = audioAttributes;
        }

        @Override
        public AudioAttributes getAudioAttributes() {
            return audioAttributes;
        }

        @Override
        public void setAudioSessionId(int audioSessionId) {
        }

        @Override
        public void setAuxEffectInfo(AuxEffectInfo auxEffectInfo) {
        }

        @Override
        public long getAudioTrackBufferSizeUs() {
            return bufferMs * 1000L;
        }

        @Override
        public void enableTunnelingV21() {
        }

        @Override
        public void disableTunneling() {
        }

        @Override
        public void setVolume(float volume) {
        }

        @Override
        public void pause() {
            playing = false;
        }

        @Override
        public void flush() {
            bufferedBytes = 0;
            heldBuffer = null;
            hasWritten = false;
            needsSync = false;
            eosSignaled = false;
            submittedBytes = 0;
            startPtsUs = 0;
            firstWrittenPtsUs = C.TIME_UNSET;
            totalWrittenBytes = 0;
        }

        @Override
        public void reset() {
            flush();
            playing = false;
        }
    }
}
