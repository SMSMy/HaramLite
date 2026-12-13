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
