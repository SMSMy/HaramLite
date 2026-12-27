package com.newtube.audioengine;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

import java.nio.ByteBuffer;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class MssAudioWorkerTest {
    @Test
    public void queueEndOfStreamDrainsAndCropsPartialInputToOriginalLength() throws Exception {
        int inputFrames = 997;
        AtomicInteger outputBytes = new AtomicInteger();
        AtomicReference<Throwable> failureResult = new AtomicReference<>();
        CountDownLatch finished = new CountDownLatch(1);
        MssAudioWorker worker = new MssAudioWorker(48_000, new SilentModel(),
                new MssAudioWorker.Listener() {
                    @Override
                    public boolean onOutput(ByteBuffer pcm, int generation) {
                        outputBytes.addAndGet(pcm.remaining());
                        return true;
                    }

                    @Override
                    public void onFirstOutput(int generation) {
                    }

                    @Override
                    public void onFailure(int generation, Throwable failure) {
                        failureResult.set(failure);
                        finished.countDown();
                    }

                    @Override
                    public void onFinished(int generation) {
                        finished.countDown();
                    }
                });
        try {
            assertTrue(worker.offer(new short[inputFrames * MssDsp.CHANNELS], 0));
            worker.finish(0);
            assertTrue(finished.await(5, TimeUnit.SECONDS));
            assertEquals(null, failureResult.get());
            assertEquals(inputFrames * MssDsp.CHANNELS * Short.BYTES, outputBytes.get());
            assertTrue(worker.isFinished(0));
        } finally {
            worker.close();
        }
    }

    @Test
    public void flushDropsInferenceAndOutputFromPreviousGeneration() throws Exception {
        CountDownLatch firstInferenceStarted = new CountDownLatch(1);
        CountDownLatch releaseFirstInference = new CountDownLatch(1);
        CountDownLatch secondFinished = new CountDownLatch(1);
        CopyOnWriteArrayList<Integer> outputGenerations = new CopyOnWriteArrayList<>();
        AtomicInteger inferenceCount = new AtomicInteger();
        AtomicReference<Throwable> failureResult = new AtomicReference<>();
        MssAudioWorker.Model model = new SilentModel() {
            @Override
            public float[] removeMusic(float[] analysisBlock, int generation) throws Exception {
                if (inferenceCount.getAndIncrement() == 0) {
                    firstInferenceStarted.countDown();
                    assertTrue(releaseFirstInference.await(5, TimeUnit.SECONDS));
                }
                return new float[analysisBlock.length];
            }
        };
        MssAudioWorker worker = new MssAudioWorker(48_000, model,
                new MssAudioWorker.Listener() {
                    @Override
                    public boolean onOutput(ByteBuffer pcm, int generation) {
                        outputGenerations.add(generation);
                        return true;
                    }

                    @Override
                    public void onFirstOutput(int generation) {
                    }

                    @Override
                    public void onFailure(int generation, Throwable failure) {
                        failureResult.set(failure);
                        secondFinished.countDown();
                    }

                    @Override
                    public void onFinished(int generation) {
                        if (generation == 2) {
                            secondFinished.countDown();
                        }
                    }
                });
        try {
            worker.flush(1);
            assertTrue(worker.offer(new short[100_000 * MssDsp.CHANNELS], 1));
            assertTrue(firstInferenceStarted.await(5, TimeUnit.SECONDS));
            worker.flush(2);
            assertTrue(worker.offer(new short[997 * MssDsp.CHANNELS], 2));
            worker.finish(2);
            releaseFirstInference.countDown();
            assertTrue(secondFinished.await(5, TimeUnit.SECONDS));
            assertEquals(null, failureResult.get());
            assertTrue(!outputGenerations.isEmpty());
            for (int generation : outputGenerations) {
                assertEquals(2, generation);
            }
        } finally {
            releaseFirstInference.countDown();
            worker.close();
        }
    }

    @Test
    public void workerDrainNeverStallsOnConcurrentGenerationReset() throws Exception {
        CountDownLatch gen1EnteredModel = new CountDownLatch(1);
        CountDownLatch releaseGen1Failure = new CountDownLatch(1);
        CountDownLatch gen2Finished = new CountDownLatch(1);
        AtomicInteger failureCallbacks = new AtomicInteger();
        AtomicInteger gen2OutputBytes = new AtomicInteger();
        AtomicReference<Throwable> unexpectedFailure = new AtomicReference<>();

        MssAudioWorker.Model model = new SilentModel() {
            @Override
            public float[] removeMusic(float[] analysisBlock, int generation) throws Exception {
                if (generation == 1) {
                    gen1EnteredModel.countDown();
                    assertTrue(releaseGen1Failure.await(5, TimeUnit.SECONDS));
                    throw new RuntimeException("Transient failure in superseded generation 1");
                }
                return new float[analysisBlock.length];
            }
        };

        MssAudioWorker worker = new MssAudioWorker(48_000, 1, model,
                new MssAudioWorker.Listener() {
                    @Override
                    public boolean onOutput(ByteBuffer pcm, int generation) {
                        if (generation == 2) {
                            gen2OutputBytes.addAndGet(pcm.remaining());
                        }
                        return true;
                    }

                    @Override
                    public void onFirstOutput(int generation) {
                    }

                    @Override
                    public void onFailure(int generation, Throwable failure) {
                        failureCallbacks.incrementAndGet();
                        unexpectedFailure.set(failure);
                        gen2Finished.countDown();
                    }

                    @Override
                    public void onFinished(int generation) {
                        if (generation == 2) {
                            gen2Finished.countDown();
                        }
                    }
                });

        try {
            // Queue enough frames in generation 1 so drain() enters removeMusic().
            assertTrue(worker.offer(new short[100_000 * MssDsp.CHANNELS], 1));
            assertTrue("Worker never entered gen 1 model inference",
                    gen1EnteredModel.await(5, TimeUnit.SECONDS));

            // While drain() is blocked in gen 1 (with taskPosted == true), concurrently bump
            // generation to 2 and enqueue + finish gen 2 work.
            int gen2Frames = 1_234;
            worker.flush(2);
            assertTrue(worker.offer(new short[gen2Frames * MssDsp.CHANNELS], 2));
            worker.finish(2);

            // Now let gen 1 throw! Previously drain()'s catch block skipped clearing taskPosted
            // because generation had already advanced to 2, permanently stalling gen 2 forever.
            releaseGen1Failure.countDown();

            assertTrue("Generation 2 stalled after concurrent generation reset + exception",
                    gen2Finished.await(5, TimeUnit.SECONDS));
            assertEquals("Superseded gen 1 failure must not be delivered to listener",
                    0, failureCallbacks.get());
            assertEquals(null, unexpectedFailure.get());
            assertTrue(worker.isFinished(2));
            assertEquals(gen2Frames * MssDsp.CHANNELS * Short.BYTES, gen2OutputBytes.get());
        } finally {
            releaseGen1Failure.countDown();
            worker.close();
        }
    }

    private static class SilentModel implements MssAudioWorker.Model {
        @Override
        public void prepare() {
        }

        @Override
        public float[] removeMusic(float[] analysisBlock, int generation) throws Exception {
            return new float[analysisBlock.length];
        }

        @Override
        public void reset(int generation) {
        }
    }
}
