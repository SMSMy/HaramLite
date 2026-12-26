package com.newtube.audioengine;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import android.app.Application;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.HashMap;
import java.util.Map;
import java.util.Properties;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.CyclicBarrier;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class MssModelEngineTest {
    @Rule
    public final TemporaryFolder temporaryFolder = new TemporaryFolder();

    @Test
    public void prebuiltContextMustMatchEveryFingerprintField() {
        Properties metadata = new Properties();
        metadata.setProperty("device", "e3q");
        metadata.setProperty("sdk", "37");
        metadata.setProperty("qnn_version", "[0, 24, 0]");
        metadata.setProperty("model_sha256", "approved-model");

        assertTrue(MssModelEngine.matchesMetadata(metadata, "e3q", 37,
                "[0, 24, 0]", "approved-model"));
        assertFalse(MssModelEngine.matchesMetadata(metadata, "other-device", 37,
                "[0, 24, 0]", "approved-model"));
        assertFalse(MssModelEngine.matchesMetadata(metadata, "e3q", 36,
                "[0, 24, 0]", "approved-model"));
        assertFalse(MssModelEngine.matchesMetadata(metadata, "e3q", 37,
                "[0, 23, 0]", "approved-model"));
        assertFalse(MssModelEngine.matchesMetadata(metadata, "e3q", 37,
                "[0, 24, 0]", "other-model"));
        assertFalse(MssModelEngine.matchesMetadata(null, "e3q", 37,
                "[0, 24, 0]", "approved-model"));
    }

    @Test
    public void contextIsNotUsableWithoutNonemptyQnnBinary() throws Exception {
        File directory = temporaryFolder.newFolder();
        assertFalse(MssModelEngine.hasQnnBinary(directory));

        File binary = new File(directory, "qnn_binary_context.bin");
        assertTrue(binary.createNewFile());
        assertFalse(MssModelEngine.hasQnnBinary(directory));

        try (FileOutputStream output = new FileOutputStream(binary)) {
            output.write(new byte[] {1});
        }
        assertTrue(MssModelEngine.hasQnnBinary(directory));
    }

    @Test
    public void extractsQnnSkelAssetsOnceAndRecoversFromTruncation() throws Exception {
        File targetDir = new File(temporaryFolder.getRoot(), "mss-qnn-skel/v2_34_0");
        byte[] skelBytes = "HEXAGON_SKEL_PAYLOAD_V75".getBytes(StandardCharsets.UTF_8);
        Map<String, Long> expected = new HashMap<>();
        expected.put("libQnnHtpV75Skel.so", (long) skelBytes.length);
        expected.put("../escapeSkel.so", 4L);

        AtomicInteger openCount = new AtomicInteger();
        MssModelEngine.AssetOpener opener = name -> {
            openCount.incrementAndGet();
            assertEquals("libQnnHtpV75Skel.so", name);
            return new ByteArrayInputStream(skelBytes);
        };

        MssModelEngine.ensureExtractedSkels(expected, opener, targetDir);
        assertEquals(1, openCount.get());
        File extracted = new File(targetDir, "libQnnHtpV75Skel.so");
        assertTrue(extracted.isFile());
        assertFalse(new File(temporaryFolder.getRoot(), "mss-qnn-skel/escapeSkel.so").exists());
        byte[] actual = new byte[skelBytes.length];
        try (FileInputStream in = new FileInputStream(extracted)) {
            assertEquals(skelBytes.length, in.read(actual));
        }
        assertArrayEquals(skelBytes, actual);

        // Second call with matching file size reuses the extracted file without re-opening the asset.
        MssModelEngine.ensureExtractedSkels(expected, opener, targetDir);
        assertEquals(1, openCount.get());

        // A truncated file on disk is detected by size mismatch and re-extracted atomically.
        try (FileOutputStream out = new FileOutputStream(extracted)) {
            out.write(new byte[] {1, 2, 3});
        }
        assertEquals(3L, extracted.length());
        MssModelEngine.ensureExtractedSkels(expected, opener, targetDir);
        assertEquals(2, openCount.get());
        assertEquals(skelBytes.length, extracted.length());
    }

    @Test
    public void staleInitializingWithDeadPidOrExpiredTtlRecoversToFailed() throws Exception {
        File parent = temporaryFolder.newFolder("qnn-status");
        long nowMs = 1_700_000_000_000L;

        // 1) Dead helper (init.lock released + PID absent) immediately recovers to FAILED.
        MssModelEngine.writeInitializationStatus(parent, "initializing", 40, "Building", null,
                99999, nowMs - 10_000L, MssModelEngine::atomicReplaceFile);
        MssModelEngine.EngineStatus deadStatus = MssModelEngine.resolveInitializationStatus(
                parent, nowMs, MssModelEngine::isInitializationLockHeld, pid -> Boolean.FALSE);
        assertEquals(MssModelEngine.EngineState.FAILED, deadStatus.state);
        assertNotNull(deadStatus.detail);
        assertEquals("failed",
                MssModelEngine.readInitializationStatus(parent).getProperty(MssModelEngine.PROP_STATE));

        // 2) Live helper holding init.lock with live PID and fresh timestamp remains INITIALIZING.
        try (MssModelEngine.InitializationLock lock =
                     MssModelEngine.tryAcquireInitializationLock(parent)) {
            assertNotNull("Expected init.lock acquisition to succeed", lock);
            assertTrue(MssModelEngine.isInitializationLockHeld(parent));

            MssModelEngine.writeInitializationStatus(parent, "initializing", 55, "Warming up",
                    null, 4242, nowMs - 30_000L, MssModelEngine::atomicReplaceFile);
            MssModelEngine.EngineStatus liveStatus = MssModelEngine.resolveInitializationStatus(
                    parent, nowMs, MssModelEngine::isInitializationLockHeld,
                    pid -> pid == 4242);
            assertEquals(MssModelEngine.EngineState.INITIALIZING, liveStatus.state);
            assertEquals(55, liveStatus.progress);
            assertEquals("Warming up", liveStatus.detail);

            // 3) Expired TTL (>= 10 min) recovers to FAILED even if init.lock is still held.
            long expiredNowMs = nowMs + MssModelEngine.INITIALIZATION_TIMEOUT_MS;
            MssModelEngine.EngineStatus expiredStatus = MssModelEngine.resolveInitializationStatus(
                    parent, expiredNowMs, MssModelEngine::isInitializationLockHeld,
                    pid -> pid == 4242);
            assertEquals(MssModelEngine.EngineState.FAILED, expiredStatus.state);
            assertEquals("failed",
                    MssModelEngine.readInitializationStatus(parent)
                            .getProperty(MssModelEngine.PROP_STATE));

            // 4) Dead PID reported by ActivityManager recovers even when lock probe reports held.
            MssModelEngine.writeInitializationStatus(parent, "initializing", 20, "Preparing",
                    null, 5151, nowMs - 1_000L, MssModelEngine::atomicReplaceFile);
            MssModelEngine.EngineStatus deadPidStatus = MssModelEngine.resolveInitializationStatus(
                    parent, nowMs, p -> true, pid -> Boolean.FALSE);
            assertEquals(MssModelEngine.EngineState.FAILED, deadPidStatus.state);
        }

        // 5) Legacy status file (missing pid/startedAtMs) without held lock recovers cleanly.
        File statusFile = new File(parent, MssModelEngine.INITIALIZATION_STATUS);
        try (FileOutputStream out = new FileOutputStream(statusFile)) {
            out.write("state=initializing\nprogress=12\nphase=Legacy\n"
                    .getBytes(StandardCharsets.UTF_8));
        }
        MssModelEngine.EngineStatus legacyStatus = MssModelEngine.resolveInitializationStatus(
                parent, nowMs, MssModelEngine::isInitializationLockHeld, pid -> null);
        assertEquals(MssModelEngine.EngineState.FAILED, legacyStatus.state);
    }

    @Test
    public void writeInitializationStatusUsesAtomicRenameWithoutPreDelete() throws Exception {
        File parent = temporaryFolder.newFolder("atomic-status");
        File target = new File(parent, MssModelEngine.INITIALIZATION_STATUS);

        MssModelEngine.writeInitializationStatus(parent, "initializing", 10, "initial", null,
                100, 1_000_000L, MssModelEngine::atomicReplaceFile);
        assertTrue(target.isFile());

        // When atomic move fails, target must NEVER have been pre-deleted and temp must be cleaned.
        AtomicBoolean targetStillExistedAtMove = new AtomicBoolean(false);
        AtomicReference<File> capturedTemp = new AtomicReference<>();
        try {
            MssModelEngine.writeInitializationStatus(parent, "initializing", 50, "updated", null,
                    200, 2_000_000L, (source, destination) -> {
                        capturedTemp.set(source);
                        assertTrue("Expected unique init_status.<uuid>.tmp temp file, got " + source.getName(),
                                source.getName().startsWith(MssModelEngine.INITIALIZATION_STATUS_TMP_PREFIX)
                                        && source.getName().endsWith(".tmp"));
                        assertTrue(source.isFile());
                        targetStillExistedAtMove.set(destination.isFile());
                        return false;
                    });
            fail("Expected IOException when atomic mover returns false");
        } catch (IOException expected) {
            // Expected.
        }
        assertTrue("Target status file must not be deleted prior to atomic rename",
                targetStillExistedAtMove.get());
        assertNotNull(capturedTemp.get());
        assertFalse("Temporary status file should be cleaned up on failure",
                capturedTemp.get().exists());
        Properties preserved = MssModelEngine.readInitializationStatus(parent);
        assertEquals("10", preserved.getProperty(MssModelEngine.PROP_PROGRESS));
        assertEquals("initial", preserved.getProperty(MssModelEngine.PROP_PHASE));

        // Real overwrite atomically replaces existing target with all required fields.
        MssModelEngine.writeInitializationStatus(parent, "initializing", 75, "saving", null,
                300, 3_000_000L, MssModelEngine::atomicReplaceFile);
        Properties updated = MssModelEngine.readInitializationStatus(parent);
        assertEquals("initializing", updated.getProperty(MssModelEngine.PROP_STATE));
        assertEquals("75", updated.getProperty(MssModelEngine.PROP_PROGRESS));
        assertEquals("saving", updated.getProperty(MssModelEngine.PROP_PHASE));
        assertEquals("300", updated.getProperty(MssModelEngine.PROP_PID));
        assertEquals("3000000", updated.getProperty(MssModelEngine.PROP_STARTED_AT_MS));
        File[] lingeringTmps = parent.listFiles((dir, name) -> name.endsWith(".tmp"));
        assertTrue(lingeringTmps == null || lingeringTmps.length == 0);
    }

    @Test
    public void qnnContextDirLivesInNoBackupFilesDirAndMigratesLegacyCache() throws Exception {
        Application app = RuntimeEnvironment.getApplication();
        File noBackupRoot = new File(app.getNoBackupFilesDir(), MssModelEngine.CACHE_ROOT);
        File legacyRoot = new File(app.getCacheDir(), MssModelEngine.CACHE_ROOT);
        deleteRecursive(noBackupRoot);
        deleteRecursive(legacyRoot);

        // 1) Legacy cache dir migrates into getNoBackupFilesDir() on resolveContextRoot().
        File legacyCtx = new File(legacyRoot, "sample-ctx");
        assertTrue(legacyCtx.mkdirs());
        byte[] payload = "QNN_COMPILED_CONTEXT_V1".getBytes(StandardCharsets.UTF_8);
        try (FileOutputStream out = new FileOutputStream(new File(legacyCtx, "qnn_binary_0.bin"))) {
            out.write(payload);
        }

        File resolved = MssModelEngine.resolveContextRoot(app);
        assertEquals(noBackupRoot, resolved);
        assertFalse("QNN context root must not live in getCacheDir()",
                resolved.getAbsolutePath().startsWith(app.getCacheDir().getAbsolutePath()));
        File migratedBin = new File(resolved, "sample-ctx/qnn_binary_0.bin");
        assertTrue("Migrated QNN binary should exist in no_backup directory", migratedBin.isFile());
        assertArrayEquals(payload, Files.readAllBytes(migratedBin.toPath()));
        assertFalse("Legacy cache copy should be removed after migration", legacyRoot.exists());

        // 2) Fallback copy -> staging -> atomic rename -> delete legacy when renameTo fails.
        File fallbackLegacy = temporaryFolder.newFolder("legacy-fallback");
        File fallbackCtx = new File(fallbackLegacy, "ctx-copy");
        assertTrue(fallbackCtx.mkdirs());
        byte[] fallbackPayload = "QNN_FALLBACK_COPY_PAYLOAD".getBytes(StandardCharsets.UTF_8);
        try (FileOutputStream out = new FileOutputStream(new File(fallbackCtx, "qnn_binary_1.bin"))) {
            out.write(fallbackPayload);
        }
        File targetParent = temporaryFolder.newFolder("nobackup-parent");
        File fallbackTarget = new File(targetParent, MssModelEngine.CACHE_ROOT);

        MssModelEngine.migrateLegacyContextRoot(fallbackLegacy, fallbackTarget, (src, dst) -> false);
        File copiedBin = new File(fallbackTarget, "ctx-copy/qnn_binary_1.bin");
        assertTrue(copiedBin.isFile());
        assertArrayEquals(fallbackPayload, Files.readAllBytes(copiedBin.toPath()));
        assertFalse(fallbackLegacy.exists());
        File[] stagingLeftovers = targetParent.listFiles((dir, name) -> name.contains(".migrating-"));
        assertTrue(stagingLeftovers == null || stagingLeftovers.length == 0);
    }

    @Test
    public void isIsolatedHelperProcessMatchesAudioInitSuffix() throws Exception {
        assertTrue(MssProcessGuard.isIsolatedHelperProcessName(
                "com.haramlite.haramtube:audio_init"));
        assertTrue(MssProcessGuard.isIsolatedHelperProcessName(
                "com.haramlite.haramtube.debug:audio_init"));
        assertFalse(MssProcessGuard.isIsolatedHelperProcessName("com.haramlite.haramtube"));
        assertFalse(MssProcessGuard.isIsolatedHelperProcessName(
                "com.haramlite.haramtube:audio_init_other"));
        assertFalse(MssProcessGuard.isIsolatedHelperProcessName("com.haramlite.haramtube:other"));
        assertFalse(MssProcessGuard.isIsolatedHelperProcessName(""));
        assertFalse(MssProcessGuard.isIsolatedHelperProcessName(null));

        // Verify /proc/self/cmdline NUL-byte stripping used on API 24-27.
        File cmdlineHelper = temporaryFolder.newFile("cmdline-helper");
        try (FileOutputStream out = new FileOutputStream(cmdlineHelper)) {
            out.write("com.haramlite.haramtube:audio_init\0\0\0"
                    .getBytes(StandardCharsets.UTF_8));
        }
        String parsedHelper = MssProcessGuard.readProcessNameFromCmdline(cmdlineHelper);
        assertEquals("com.haramlite.haramtube:audio_init", parsedHelper);
        assertTrue(MssProcessGuard.isIsolatedHelperProcessName(parsedHelper));

        File cmdlineMain = temporaryFolder.newFile("cmdline-main");
        try (FileOutputStream out = new FileOutputStream(cmdlineMain)) {
            out.write("com.haramlite.haramtube\0".getBytes(StandardCharsets.UTF_8));
        }
        String parsedMain = MssProcessGuard.readProcessNameFromCmdline(cmdlineMain);
        assertEquals("com.haramlite.haramtube", parsedMain);
        assertFalse(MssProcessGuard.isIsolatedHelperProcessName(parsedMain));
    }

    @Test
    public void twoConcurrentModelSessionsDoNotShareRecurrentState() throws Exception {
        int stateBytes = 16 * Float.BYTES;
        int musicOffset = 2 * MssDsp.CHANNELS * MssDsp.FRAMES * MssDsp.BINS * MssDsp.COMPLEX;
        int lastFrameDcIndex = musicOffset
                + (((0 * MssDsp.FRAMES + (MssDsp.FRAMES - 1)) * MssDsp.BINS) * MssDsp.COMPLEX);
        int firstFrameDcIndex = musicOffset;

        // Stateful runner:
        // - Reads input state0[0] + state2[0] and the input spectrum's first bin to distinguish sessions.
        // - Advances nextState0[0] = prevState0[0] + sessionDelta, nextState2[0] = prevState2[0] + 2 * sessionDelta.
        // - Also injects a NaN into nextState0[1] on step 2 to verify copyState sanitizes it.
        // - Writes a music spectrum proportional to nextState0[0] so WOLA overlap & music output diverge cleanly.
        MssModelEngine engine = MssModelEngine.createForTesting((inputs, outputs) -> {
            ByteBuffer inState0 = (ByteBuffer) inputs[0];
            ByteBuffer inSignal = (ByteBuffer) inputs[1];
            ByteBuffer inState2 = (ByteBuffer) inputs[2];
            ByteBuffer outAudio = (ByteBuffer) outputs.get(0);
            ByteBuffer outState0 = (ByteBuffer) outputs.get(1);
            ByteBuffer outState2 = (ByteBuffer) outputs.get(2);

            float prev0 = inState0.getFloat(0);
            float prev2 = inState2.getFloat(0);
            // Input signal DC bin (channel 0, frame 0, bin 0 real) is positive for session A, negative for session B.
            float dc = inSignal.getFloat(0);
            float delta = dc >= 0f ? 1f : -10f;
            float next0 = prev0 + delta;
            float next2 = prev2 + 2f * delta;

            outState0.putFloat(0, next0);
            outState0.putFloat(Float.BYTES, Float.NaN); // must be sanitized to 0f by copyState
            outState2.putFloat(0, next2);
            outState2.putFloat(Float.BYTES, Float.POSITIVE_INFINITY); // must be sanitized to 0f

            // Write compressed magnitude into music stem frame 0 and last frame (feeds WOLA overlap tail).
            float packed = Math.signum(next0) * (float) Math.pow(Math.min(Math.abs(next0), 50f), 0.3);
            outAudio.putFloat(firstFrameDcIndex * Float.BYTES, packed);
            outAudio.putFloat(lastFrameDcIndex * Float.BYTES, packed);
        }, stateBytes, stateBytes);

        float[] blockA = new float[MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS];
        float[] blockB = new float[MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS];
        for (int i = 0; i < blockA.length; i += 2) {
            blockA[i] = 0.25f;
            blockB[i] = -0.25f;
        }

        int steps = 5;
        CyclicBarrier barrier = new CyclicBarrier(2);
        ExecutorService pool = Executors.newFixedThreadPool(2);
        try (MssModelEngine.Session sessionA = engine.openSessionForTesting();
             MssModelEngine.Session sessionB = engine.openSessionForTesting()) {
            assertTrue(engine.hasActiveSessions());

            // closeIfIdle() must NOT close the engine while sessions are active.
            engine.closeIfIdle();
            assertTrue(engine.isPrepared());

            Future<float[]> taskA = pool.submit(() -> {
                float[] lastMusic = null;
                for (int step = 1; step <= steps; step++) {
                    barrier.await(5, TimeUnit.SECONDS);
                    lastMusic = engine.removeMusic(sessionA, blockA);
                    assertEquals("Session A state0 contaminated at step " + step,
                            (float) step, sessionA.state0.getFloat(0), 0f);
                    assertEquals("Session A state2 contaminated at step " + step,
                            2f * step, sessionA.state2.getFloat(0), 0f);
                    assertEquals("Session A NaN state0 must be sanitized",
                            0f, sessionA.state0.getFloat(Float.BYTES), 0f);
                    assertEquals("Session A Inf state2 must be sanitized",
                            0f, sessionA.state2.getFloat(Float.BYTES), 0f);
                    assertTrue("Session A overlap tail must stay positive",
                            sessionA.overlap[0] > 0f);
                }
                return lastMusic;
            });

            Future<float[]> taskB = pool.submit(() -> {
                float[] lastMusic = null;
                for (int step = 1; step <= steps; step++) {
                    barrier.await(5, TimeUnit.SECONDS);
                    lastMusic = engine.removeMusic(sessionB, blockB);
                    assertEquals("Session B state0 contaminated at step " + step,
                            -10f * step, sessionB.state0.getFloat(0), 0f);
                    assertEquals("Session B state2 contaminated at step " + step,
                            -20f * step, sessionB.state2.getFloat(0), 0f);
                    assertEquals("Session B NaN state0 must be sanitized",
                            0f, sessionB.state0.getFloat(Float.BYTES), 0f);
                    assertEquals("Session B Inf state2 must be sanitized",
                            0f, sessionB.state2.getFloat(Float.BYTES), 0f);
                    assertTrue("Session B overlap tail must stay negative",
                            sessionB.overlap[0] < 0f);
                }
                return lastMusic;
            });

            float[] musicA = taskA.get(10, TimeUnit.SECONDS);
            float[] musicB = taskB.get(10, TimeUnit.SECONDS);
            assertNotNull(musicA);
            assertNotNull(musicB);
            assertTrue("Session A music output should be positive", musicA[0] > 0f);
            assertTrue("Session B music output should be negative", musicB[0] < 0f);

            // Resetting session A must not disturb session B's recurrent or WOLA state.
            sessionA.reset();
            assertEquals(0f, sessionA.state0.getFloat(0), 0f);
            assertEquals(0f, sessionA.overlap[0], 0f);
            assertEquals(-50f, sessionB.state0.getFloat(0), 0f);
            assertEquals(-100f, sessionB.state2.getFloat(0), 0f);
            assertTrue(sessionB.overlap[0] < 0f);
        } finally {
            pool.shutdownNow();
        }

        // Once both sessions are closed, engine becomes idle and closeIfIdle() releases it.
        assertFalse(engine.hasActiveSessions());
        engine.closeIfIdle();
        assertFalse(engine.isPrepared());
    }

    @Test
    public void stftAndIstftRunOutsideInferenceLock() throws Exception {
        int stateBytes = 16 * Float.BYTES;
        CountDownLatch aInsideInference = new CountDownLatch(1);
        CountDownLatch bFinishedStft = new CountDownLatch(1);
        CountDownLatch bEnteredInference = new CountDownLatch(1);
        CountDownLatch aStartedRunner = new CountDownLatch(1);
        AtomicInteger runnerCalls = new AtomicInteger();

        MssModelEngine engine = MssModelEngine.createForTesting((inputs, outputs) -> {
            int call = runnerCalls.incrementAndGet();
            if (call == 1) {
                aInsideInference.countDown();
                try {
                    assertTrue("Session B STFT must finish while Session A holds inferenceLock",
                            bFinishedStft.await(5, TimeUnit.SECONDS));
                } catch (InterruptedException interrupted) {
                    Thread.currentThread().interrupt();
                    throw new RuntimeException(interrupted);
                }
            } else if (call == 2) {
                bEnteredInference.countDown();
            }
        }, stateBytes, stateBytes);

        float[] block = new float[MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS];
        block[0] = 0.25f;
        block[1] = -0.25f;

        ExecutorService pool = Executors.newFixedThreadPool(2);
        try (MssModelEngine.Session sessionA = engine.openSessionForTesting();
             MssModelEngine.Session sessionB = engine.openSessionForTesting()) {
            AtomicInteger stftCallSeq = new AtomicInteger();
            engine.onAfterStft = () -> {
                int seq = stftCallSeq.incrementAndGet();
                if (seq == 2) {
                    bFinishedStft.countDown();
                }
            };
            engine.onAfterInference = () -> {
                int seq = runnerCalls.get();
                if (seq == 1) {
                    try {
                        assertTrue("Session B must enter inference while Session A is outside lock in ISTFT",
                                bEnteredInference.await(5, TimeUnit.SECONDS));
                    } catch (InterruptedException interrupted) {
                        Thread.currentThread().interrupt();
                        throw new RuntimeException(interrupted);
                    }
                }
            };

            Future<float[]> taskA = pool.submit(() -> {
                aStartedRunner.countDown();
                return engine.removeMusic(sessionA, block);
            });

            assertTrue(aInsideInference.await(5, TimeUnit.SECONDS));
            Future<float[]> taskB = pool.submit(() -> engine.removeMusic(sessionB, block));

            float[] outA = taskA.get(10, TimeUnit.SECONDS);
            float[] outB = taskB.get(10, TimeUnit.SECONDS);

            assertNotNull(outA);
            assertNotNull(outB);
            assertEquals(MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS, outA.length);
            assertEquals(MssDsp.CHUNK_SAMPLES * MssDsp.CHANNELS, outB.length);
            for (float v : outA) {
                assertTrue(Float.isFinite(v));
            }
            for (float v : outB) {
                assertTrue(Float.isFinite(v));
            }
            assertEquals(0L, bFinishedStft.getCount());
            assertEquals(0L, bEnteredInference.getCount());
        } finally {
            engine.onAfterStft = null;
            engine.onAfterInference = null;
            pool.shutdownNow();
        }
    }

    private static void deleteRecursive(File file) {
        if (file == null || !file.exists()) {
            return;
        }
        File[] children = file.listFiles();
        if (children != null) {
            for (File child : children) {
                deleteRecursive(child);
            }
        }
        //noinspection ResultOfMethodCallIgnored
        file.delete();
    }
}
