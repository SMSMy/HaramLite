package com.newtube.audioengine;

import android.annotation.SuppressLint;
import android.app.ActivityManager;
import android.content.Context;
import android.content.res.AssetFileDescriptor;
import android.content.res.AssetManager;
import android.os.Build;
import android.os.Process;
import android.os.SystemClock;
import android.util.Log;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;

import com.qualcomm.qti.QnnDelegate;

import org.tensorflow.lite.DataType;
import org.tensorflow.lite.Interpreter;
import org.tensorflow.lite.Tensor;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.channels.OverlappingFileLockException;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Properties;
import java.util.UUID;
import java.util.concurrent.locks.ReentrantLock;

/** Process-wide warm LiteRT/QNN engine for the fixed MSS v0.23 model. */
public final class MssModelEngine implements AutoCloseable {
    private static final String TAG = "MssModelEngine";
    public interface ProgressListener {
        void onProgress(int progress, String phase);
    }

    public enum EngineState {
        READY,
        INITIALIZING,
        NOT_INITIALIZED,
        FAILED
    }

    public static final class EngineStatus {
        public final EngineState state;
        public final int progress;
        public final String detail;

        private EngineStatus(EngineState state, int progress, String detail) {
            this.state = state;
            this.progress = progress;
            this.detail = detail;
        }

        public static EngineStatus initializing(int progress, @Nullable String detail) {
            return new EngineStatus(EngineState.INITIALIZING,
                    Math.max(0, Math.min(100, progress)), detail);
        }
    }

    public static final class Session implements AutoCloseable {
        @Nullable
        private final MssModelEngine owner;
        final ByteBuffer state0;
        final ByteBuffer state2;
        final ByteBuffer inputSpectrum;
        final ByteBuffer musicSpectrum;
        final MssDsp.Scratch dspScratch = new MssDsp.Scratch();
        final float[] overlap = new float[MssDsp.HOP * MssDsp.CHANNELS];
        final float[] overlapNorm = new float[MssDsp.HOP];
        private volatile boolean closed;

        Session(int state0Bytes, int state2Bytes) {
            this(null, state0Bytes, state2Bytes);
        }

        private Session(@Nullable MssModelEngine owner, int state0Bytes, int state2Bytes) {
            this.owner = owner;
            state0 = ByteBuffer.allocateDirect(state0Bytes).order(ByteOrder.nativeOrder());
            state2 = ByteBuffer.allocateDirect(state2Bytes).order(ByteOrder.nativeOrder());
            inputSpectrum = ByteBuffer.allocateDirect(MssDsp.SIGNAL_BYTES)
                    .order(ByteOrder.nativeOrder());
            musicSpectrum = ByteBuffer.allocateDirect(MssDsp.SIGNAL_BYTES)
                    .order(ByteOrder.nativeOrder());
            reset();
        }

        public boolean isClosed() {
            return closed;
        }

        public void reset() {
            zeroBuffer(state0);
            zeroBuffer(state2);
            zeroBuffer(inputSpectrum);
            zeroBuffer(musicSpectrum);
            Arrays.fill(overlap, 0f);
            Arrays.fill(overlapNorm, 0f);
        }

        @Override
        public void close() {
            if (owner == null) {
                closed = true;
                return;
            }
            owner.releaseSession(this);
        }
    }

    /** Kernel-backed file lock held by {@code :audio_init} for the lifetime of cold context init. */
    public static final class InitializationLock implements AutoCloseable {
        private final RandomAccessFile raf;
        private final FileLock lock;
        private boolean closed;

        private InitializationLock(RandomAccessFile raf, FileLock lock) {
            this.raf = raf;
            this.lock = lock;
        }

        @Override
        public void close() {
            if (closed) {
                return;
            }
            closed = true;
            try {
                if (lock != null && lock.isValid()) {
                    lock.release();
                }
            } catch (IOException ignored) {
            }
            try {
                raf.close();
            } catch (IOException ignored) {
            }
        }
    }

    interface AtomicFileMover {
        boolean move(File source, File target) throws IOException;
    }

    interface DirectoryMover {
        boolean moveDirectory(File source, File target);
    }

    interface LockProbe {
        boolean isLockHeld(File parent);
    }

    interface RunningProcessLookup {
        @Nullable
        Boolean isInitializerProcessAlive(int pid);
    }

    interface InferenceRunner {
        void run(Object[] inputs, Map<Integer, Object> outputs);
    }

    public static final String MODEL_ASSET = "mss_v0.23.0_VMWO_2_fp32.tflite";
    public static final String MODEL_SHA256 =
            "13da95d6d4a594242c166153a202b2023079b5519ee604a62a80080b46cfa182";
    static final String CACHE_ROOT = "mss-qnn-context";
    private static final String PREBUILT_CONTEXTS_ASSET = "qnn-contexts";
    private static final String SKEL_ASSETS_DIR = "qnn-skel";
    private static final String SKEL_MANIFEST = "manifest.properties";
    private static final String SKEL_EXTRACT_ROOT = "mss-qnn-skel";
    private static final String SKEL_EXTRACT_LOCK_FILE = ".extract.lock";
    private static final String METADATA = "metadata.properties";
    static final String INITIALIZATION_STATUS = "initialization.properties";
    static final String INITIALIZATION_STATUS_TMP_PREFIX = "init_status.";
    static final String INITIALIZATION_LOCK_FILE = "init.lock";
    private static final String CONTEXT_MIGRATE_LOCK_FILE = CACHE_ROOT + ".migrate.lock";
    static final long INITIALIZATION_TIMEOUT_MS = 10L * 60L * 1000L;
    static final String PROP_STATE = "state";
    static final String PROP_PID = "pid";
    static final String PROP_STARTED_AT_MS = "startedAtMs";
    static final String PROP_PROGRESS = "progress";
    static final String PROP_PHASE = "phase";
    static final String PROP_ERROR = "error";
    private static final String META_DEVICE = "device";
    private static final String META_SDK = "sdk";
    private static final String META_QNN = "qnn_version";
    private static final String META_MODEL = "model_sha256";
    private static final Object SKEL_EXTRACT_LOCK = new Object();
    private static final Object CONTEXT_MIGRATION_LOCK = new Object();
    private static final Object INIT_LOCK_PROBE_MUTEX = new Object();
    private static volatile boolean qnnNativeLibraryLoaded;
    private static final int WARMUP_RUNS = 3;
    private static final int EXPECTED_INPUTS = 3;
    private static final int EXPECTED_OUTPUTS = 3;
    private static final byte[] ZERO_BYTES = new byte[65536];
    private static final MssModelEngine INSTANCE = new MssModelEngine();

    private final ReentrantLock inferenceLock = new ReentrantLock(true);
    @Nullable
    private final InferenceRunner testRunner;
    @Nullable
    volatile Runnable onAfterStft;
    @Nullable
    volatile Runnable onAfterInference;
    @Nullable
    volatile Runnable onAfterIstft;
    private QnnDelegate delegate;
    private Interpreter interpreter;
    private volatile boolean prepared;
    private volatile int activeSessions;
    private ByteBuffer modelBuffer;
    private List<ByteBuffer> inputs;
    private Map<Integer, Object> outputs;

    private MssModelEngine() {
        this.testRunner = null;
    }

    private MssModelEngine(InferenceRunner testRunner, int state0Bytes, int state2Bytes) {
        this.testRunner = testRunner;
        int signalBytes = MssDsp.CHANNELS * MssDsp.FRAMES * MssDsp.BINS
                * MssDsp.COMPLEX * Float.BYTES;
        int separatedBytes = MssDsp.MODEL_STEMS * signalBytes;
        this.inputs = Arrays.asList(
                ByteBuffer.allocateDirect(state0Bytes).order(ByteOrder.nativeOrder()),
                ByteBuffer.allocateDirect(signalBytes).order(ByteOrder.nativeOrder()),
                ByteBuffer.allocateDirect(state2Bytes).order(ByteOrder.nativeOrder()));
        this.outputs = new HashMap<>(EXPECTED_OUTPUTS);
        this.outputs.put(0, ByteBuffer.allocateDirect(separatedBytes).order(ByteOrder.nativeOrder()));
        this.outputs.put(1, ByteBuffer.allocateDirect(state0Bytes).order(ByteOrder.nativeOrder()));
        this.outputs.put(2, ByteBuffer.allocateDirect(state2Bytes).order(ByteOrder.nativeOrder()));
        this.prepared = true;
    }

    static MssModelEngine createForTesting(InferenceRunner runner, int state0Bytes, int state2Bytes) {
        return new MssModelEngine(runner, state0Bytes, state2Bytes);
    }

    Session openSessionForTesting() {
        inferenceLock.lock();
        try {
            if (inputs == null) {
                throw new IllegalStateException("Test MSS model engine is closed");
            }
            Session session = new Session(this, inputs.get(0).capacity(), inputs.get(2).capacity());
            activeSessions++;
            return session;
        } finally {
            inferenceLock.unlock();
        }
    }

    public static MssModelEngine instance() {
        return INSTANCE;
    }

    public static boolean isContextReady(Context context) {
        return getStatus(context).state == EngineState.READY;
    }

    public static EngineStatus getStatus(Context context) {
        Context appContext = context.getApplicationContext();
        if (!modelAssetExists(appContext)) {
            return new EngineStatus(EngineState.FAILED, 0, "MSS model asset is missing");
        }
        try {
            String qnnVersion = qnnVersion();
            File parent = resolveContextRoot(appContext);
            if (isContextUsable(contextDirectory(parent, qnnVersion), qnnVersion)) {
                return new EngineStatus(EngineState.READY, 100, null);
            }
            return resolveInitializationStatus(
                    parent,
                    System.currentTimeMillis(),
                    MssModelEngine::isInitializationLockHeld,
                    pid -> isInitializerProcessRunning(appContext, pid));
        } catch (IOException | LinkageError | RuntimeException failure) {
            Log.e(TAG, "Unable to inspect QNN engine status", failure);
            return new EngineStatus(EngineState.FAILED, 0, failureMessage(failure));
        }
    }

    static EngineStatus resolveInitializationStatus(File parent, long nowMs,
                                                    LockProbe lockProbe,
                                                    RunningProcessLookup processLookup)
            throws IOException {
        Properties initialization = readInitializationStatus(parent);
        String state = initialization.getProperty(PROP_STATE);
        if ("initializing".equals(state)) {
            int savedPid = parseInt(initialization.getProperty(PROP_PID), -1);
            long startedAtMs = parseLong(initialization.getProperty(PROP_STARTED_AT_MS), -1L);
            if (startedAtMs <= 0L) {
                File statusFile = new File(parent, INITIALIZATION_STATUS);
                long lastModified = statusFile.lastModified();
                if (lastModified > 0L) {
                    startedAtMs = lastModified;
                }
            }
            boolean expired = startedAtMs > 0L
                    && (nowMs - startedAtMs) >= INITIALIZATION_TIMEOUT_MS;
            boolean lockHeld = lockProbe.isLockHeld(parent);
            Boolean pidAlive = savedPid > 0
                    ? processLookup.isInitializerProcessAlive(savedPid) : null;
            boolean alive = lockHeld && !expired && !Boolean.FALSE.equals(pidAlive);
            if (alive) {
                return new EngineStatus(EngineState.INITIALIZING,
                        parseProgress(initialization.getProperty(PROP_PROGRESS)),
                        initialization.getProperty(PROP_PHASE));
            }
            String recoveryError = expired
                    ? "QNN initialization timed out"
                    : "QNN initialization stopped unexpectedly";
            Log.w(TAG, "Recovering stale QNN initialization status: lockHeld=" + lockHeld
                    + " savedPid=" + savedPid + " pidAlive=" + pidAlive + " expired=" + expired);
            try {
                writeInitializationStatus(parent, "failed", 0, null, recoveryError,
                        -1, 0L, MssModelEngine::atomicReplaceFile);
            } catch (IOException recoveryFailure) {
                Log.w(TAG, "Unable to persist recovered QNN failure status", recoveryFailure);
            }
            return new EngineStatus(EngineState.FAILED, 0, recoveryError);
        }
        if ("failed".equals(state)) {
            return new EngineStatus(EngineState.FAILED, 0,
                    initialization.getProperty(PROP_ERROR, "QNN initialization failed"));
        }
        return new EngineStatus(EngineState.NOT_INITIALIZED, 0, null);
    }

    @Nullable
    public static InitializationLock tryAcquireInitializationLock(Context context)
            throws IOException {
        return tryAcquireInitializationLock(resolveContextRoot(context.getApplicationContext()));
    }

    @Nullable
    static InitializationLock tryAcquireInitializationLock(File parent) throws IOException {
        if (!parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Unable to create QNN status directory");
        }
        File lockFile = new File(parent, INITIALIZATION_LOCK_FILE);
        RandomAccessFile raf = new RandomAccessFile(lockFile, "rw");
        try {
            FileLock lock = raf.getChannel().tryLock();
            if (lock == null) {
                raf.close();
                return null;
            }
            return new InitializationLock(raf, lock);
        } catch (OverlappingFileLockException heldInProcess) {
            raf.close();
            return null;
        } catch (IOException | RuntimeException failure) {
            try {
                raf.close();
            } catch (IOException closeFailure) {
                failure.addSuppressed(closeFailure);
            }
            throw failure;
        }
    }

    static boolean isInitializationLockHeld(File parent) {
        synchronized (INIT_LOCK_PROBE_MUTEX) {
            File lockFile = new File(parent, INITIALIZATION_LOCK_FILE);
            if (!lockFile.isFile()) {
                return false;
            }
            try (RandomAccessFile raf = new RandomAccessFile(lockFile, "rw")) {
                FileLock lock = raf.getChannel().tryLock();
                if (lock == null) {
                    return true;
                }
                try {
                    lock.release();
                } catch (IOException ignored) {
                }
                return false;
            } catch (OverlappingFileLockException heldInProcess) {
                return true;
            } catch (IOException failure) {
                Log.w(TAG, "Unable to probe QNN initialization lock", failure);
                return false;
            }
        }
    }

    @Nullable
    private static Boolean isInitializerProcessRunning(Context context, int savedPid) {
        if (savedPid <= 0) {
            return null;
        }
        try {
            ActivityManager am = (ActivityManager) context.getSystemService(Context.ACTIVITY_SERVICE);
            if (am == null) {
                return null;
            }
            List<ActivityManager.RunningAppProcessInfo> processes = am.getRunningAppProcesses();
            if (processes == null || processes.isEmpty()) {
                return null;
            }
            for (ActivityManager.RunningAppProcessInfo info : processes) {
                if (info != null && info.pid == savedPid
                        && MssProcessGuard.isIsolatedHelperProcessName(info.processName)) {
                    return Boolean.TRUE;
                }
            }
            return Boolean.FALSE;
        } catch (RuntimeException failure) {
            Log.w(TAG, "Unable to inspect running app processes", failure);
            return null;
        }
    }

    public static void recordInitializationProgress(Context context, int progress, String phase)
            throws IOException {
        Context appContext = context.getApplicationContext();
        int pid = Process.myPid();
        long startedAtMs = resolveStartedAtMsForPid(resolveContextRoot(appContext), pid);
        recordInitializationProgress(appContext, progress, phase, pid, startedAtMs);
    }

    public static void recordInitializationProgress(Context context, int progress, String phase,
                                                    int pid, long startedAtMs) throws IOException {
        File parent = resolveContextRoot(context.getApplicationContext());
        long effectiveStart = startedAtMs > 0L ? startedAtMs : System.currentTimeMillis();
        writeInitializationStatus(parent, "initializing",
                Math.max(0, Math.min(100, progress)), phase, null,
                pid, effectiveStart, MssModelEngine::atomicReplaceFile);
    }

    public static void recordInitializationFailure(Context context, String error) throws IOException {
        File parent = resolveContextRoot(context.getApplicationContext());
        writeInitializationStatus(parent, "failed", 0, null, error,
                -1, 0L, MssModelEngine::atomicReplaceFile);
    }

    public static void clearInitializationStatus(Context context) throws IOException {
        File status = initializationStatusFile(context.getApplicationContext());
        if (status.exists() && !status.delete()) {
            throw new IOException("Unable to clear QNN initialization status");
        }
    }

    private static long resolveStartedAtMsForPid(File parent, int pid) {
        try {
            Properties existing = readInitializationStatus(parent);
            if ("initializing".equals(existing.getProperty(PROP_STATE))
                    && parseInt(existing.getProperty(PROP_PID), -1) == pid) {
                long startedAt = parseLong(existing.getProperty(PROP_STARTED_AT_MS), -1L);
                if (startedAt > 0L) {
                    return startedAt;
                }
            }
        } catch (IOException ignored) {
        }
        return System.currentTimeMillis();
    }

    private static boolean modelAssetExists(Context context) {
        try (InputStream ignored = context.getAssets().open(MODEL_ASSET)) {
            return true;
        } catch (IOException missing) {
            return false;
        }
    }

    private static boolean matchesMetadata(Properties metadata, String qnnVersion) {
        return matchesMetadata(metadata, Build.DEVICE, Build.VERSION.SDK_INT, qnnVersion, MODEL_SHA256);
    }

    static boolean matchesMetadata(Properties metadata, String device, int sdk,
                                   String qnnVersion, String modelSha256) {
        return metadata != null
                && device.equals(metadata.getProperty(META_DEVICE))
                && Integer.toString(sdk).equals(metadata.getProperty(META_SDK))
                && qnnVersion.equals(metadata.getProperty(META_QNN))
                && modelSha256.equals(metadata.getProperty(META_MODEL));
    }

    private static boolean isContextUsable(File directory, String qnnVersion) throws IOException {
        return matchesMetadata(readMetadata(directory), qnnVersion) && hasQnnBinary(directory);
    }

    static boolean hasQnnBinary(File directory) {
        File[] files = directory.listFiles((dir, name) ->
                name.startsWith("qnn_binary_") && name.endsWith(".bin"));
        if (files == null) {
            return false;
        }
        for (File file : files) {
            if (file.isFile() && file.length() > 0) {
                return true;
            }
        }
        return false;
    }

    private static int parseProgress(String value) {
        return Math.max(0, Math.min(100, parseInt(value, 0)));
    }

    private static int parseInt(@Nullable String value, int fallback) {
        if (value == null) {
            return fallback;
        }
        try {
            return Integer.parseInt(value.trim());
        } catch (NumberFormatException ignored) {
            return fallback;
        }
    }

    private static long parseLong(@Nullable String value, long fallback) {
        if (value == null) {
            return fallback;
        }
        try {
            return Long.parseLong(value.trim());
        } catch (NumberFormatException ignored) {
            return fallback;
        }
    }

    private static String failureMessage(Throwable failure) {
        String message = failure.getMessage();
        return message != null ? message : failure.getClass().getSimpleName();
    }

    public static void buildColdContext(Context context) throws Exception {
        buildColdContext(context, (progress, phase) -> { });
    }

    public static void buildColdContext(Context context, ProgressListener progressListener) throws Exception {
        Context appContext = context.getApplicationContext();
        progressListener.onProgress(2, phaseString(appContext, R.string.mss_phase_verifying_model, "Verifying model"));
        String actualModelHash = hashAsset(appContext);
        if (!MODEL_SHA256.equals(actualModelHash)) {
            throw new IOException("The local MSS model does not match the approved SHA-256");
        }

        String qnnVersion = qnnVersion();
        File parent = resolveContextRoot(appContext);
        if (!parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Unable to create QNN context directory");
        }
        File destination = contextDirectory(parent, qnnVersion);
        if (isContextUsable(destination, qnnVersion)) {
            clearInitializationStatus(appContext);
            progressListener.onProgress(100, phaseString(appContext, R.string.mss_phase_context_already_ready, "QNN context already ready"));
            return;
        }
        progressListener.onProgress(5, phaseString(appContext, R.string.mss_phase_checking_prebuilt, "Checking matching prebuilt QNN contexts"));
        if (importPrebuiltContext(appContext, parent, destination, qnnVersion)) {
            clearInitializationStatus(appContext);
            progressListener.onProgress(100, phaseString(appContext, R.string.mss_phase_prebuilt_loaded, "Matching prebuilt QNN context loaded"));
            return;
        }

        File staging = new File(parent, destination.getName() + ".building-" + UUID.randomUUID());
        if (!staging.mkdirs()) {
            throw new IOException("Unable to create temporary QNN context directory");
        }

        QnnDelegate qnn = null;
        Interpreter interpreter = null;
        long initializationStartMs = SystemClock.elapsedRealtime();
        try {
            try {
                progressListener.onProgress(8, phaseString(appContext, R.string.mss_phase_preparing_qnn, "Preparing QNN"));
                qnn = createDelegate(appContext, staging, qnnVersion);
                interpreter = new Interpreter(mapModel(appContext),
                        new Interpreter.Options().setNumThreads(4).setUseXNNPACK(true).addDelegate(qnn));
                progressListener.onProgress(25, phaseString(appContext, R.string.mss_phase_allocating_tensors, "Allocating model tensors"));
                interpreter.allocateTensors();
                validateModel(interpreter);
                List<ByteBuffer> inputs = allocateInputs(interpreter);
                Map<Integer, Object> outputs = allocateOutputs(interpreter);
                for (int i = 0; i < WARMUP_RUNS; i++) {
                    progressListener.onProgress(35 + i * 18, phaseString(appContext, R.string.mss_phase_building_context, "Building QNN context"));
                    clearOutputs(outputs);
                    interpreter.runForMultipleInputsOutputs(inputs.toArray(), outputs);
                    carryState(inputs, outputs);
                }
                progressListener.onProgress(92, phaseString(appContext, R.string.mss_phase_saving_context, "Saving QNN context"));
            } finally {
                if (interpreter != null) {
                    try {
                        interpreter.close();
                    } finally {
                        if (qnn != null) {
                            qnn.close();
                        }
                    }
                } else if (qnn != null) {
                    qnn.close();
                }
            }
            writeMetadata(staging, qnnVersion);
            if (destination.exists() && !deleteTree(destination)) {
                throw new IOException("Unable to replace stale QNN context");
            }
            if (!staging.renameTo(destination)) {
                throw new IOException("Unable to publish QNN context atomically");
            }
            Log.i(TAG, "cold_context_ready backend=HTP elapsedMs="
                    + (SystemClock.elapsedRealtime() - initializationStartMs));
            progressListener.onProgress(100, phaseString(appContext, R.string.mss_phase_context_ready, "QNN context ready"));
        } catch (Exception | LinkageError failure) {
            if (staging.exists() && !deleteTree(staging)) {
                failure.addSuppressed(new IOException("Unable to remove incomplete QNN context"));
            }
            throw failure;
        }
    }

    private static boolean importPrebuiltContext(Context context, File parent, File destination,
                                                  String qnnVersion) throws IOException {
        AssetManager assets = context.getAssets();
        String[] candidates = assets.list(PREBUILT_CONTEXTS_ASSET);
        if (candidates == null || candidates.length == 0) {
            Log.i(TAG, "prebuilt_context=missing; using cold QNN initialization");
            return false;
        }
        for (String candidate : candidates) {
            String assetDirectory = PREBUILT_CONTEXTS_ASSET + "/" + candidate;
            Properties metadata;
            try (InputStream input = assets.open(assetDirectory + "/" + METADATA)) {
                metadata = new Properties();
                metadata.load(input);
            } catch (IOException missingMetadata) {
                Log.w(TAG, "Ignoring prebuilt context without metadata: " + assetDirectory);
                continue;
            }
            if (!matchesMetadata(metadata, qnnVersion)) {
                Log.i(TAG, "prebuilt_context=skipped id=" + candidate + " reason=fingerprint_mismatch");
                continue;
            }

            File staging = new File(parent, destination.getName() + ".prebuilt-" + UUID.randomUUID());
            if (!staging.mkdirs()) {
                throw new IOException("Unable to create prebuilt QNN context staging directory");
            }
            try {
                copyAssetTree(assets, assetDirectory, staging);
                if (!isContextUsable(staging, qnnVersion)) {
                    throw new IOException("Prebuilt QNN context metadata changed while copying");
                }
                if (destination.exists() && !deleteTree(destination)) {
                    throw new IOException("Unable to replace stale QNN context with prebuilt cache");
                }
                if (!staging.renameTo(destination)) {
                    throw new IOException("Unable to publish matching prebuilt QNN context");
                }
                Log.i(TAG, "prebuilt_context=loaded id=" + candidate + " backend=HTP");
                return true;
            } catch (IOException failure) {
                if (staging.exists() && !deleteTree(staging)) {
                    failure.addSuppressed(new IOException("Unable to remove incomplete prebuilt context"));
                }
                Log.e(TAG, "Unable to import matching prebuilt context; using cold initialization", failure);
            }
        }
        Log.i(TAG, "prebuilt_context=no_match; using cold QNN initialization");
        return false;
    }

    private static void copyAssetTree(AssetManager assets, String assetPath, File destination)
            throws IOException {
        String[] children = assets.list(assetPath);
        if (children != null && children.length > 0) {
            if (!destination.isDirectory() && !destination.mkdirs()) {
                throw new IOException("Unable to create copied QNN context directory");
            }
            for (String child : children) {
                copyAssetTree(assets, assetPath + "/" + child, new File(destination, child));
            }
            return;
        }

        try (InputStream input = assets.open(assetPath);
             FileOutputStream output = new FileOutputStream(destination)) {
            byte[] buffer = new byte[32 * 1024];
            int count;
            while ((count = input.read(buffer)) != -1) {
                output.write(buffer, 0, count);
            }
            output.getFD().sync();
        }
    }

    static Properties readInitializationStatus(File parent) throws IOException {
        File file = new File(parent, INITIALIZATION_STATUS);
        if (!file.isFile()) {
            return new Properties();
        }
        Properties properties = new Properties();
        try (FileInputStream input = new FileInputStream(file)) {
            properties.load(input);
        }
        return properties;
    }

    private static File initializationStatusFile(Context context) {
        return new File(resolveContextRoot(context), INITIALIZATION_STATUS);
    }

    static void writeInitializationStatus(File parent, String state, int progress,
                                          @Nullable String phase, @Nullable String error,
                                          int pid, long startedAtMs,
                                          AtomicFileMover mover) throws IOException {
        if (!parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Unable to create QNN status directory");
        }
        Properties properties = new Properties();
        properties.setProperty(PROP_STATE, state);
        properties.setProperty(PROP_PROGRESS, Integer.toString(progress));
        if (pid > 0) {
            properties.setProperty(PROP_PID, Integer.toString(pid));
        }
        if (startedAtMs > 0L) {
            properties.setProperty(PROP_STARTED_AT_MS, Long.toString(startedAtMs));
        }
        if (phase != null) {
            properties.setProperty(PROP_PHASE, phase);
        }
        if (error != null) {
            properties.setProperty(PROP_ERROR, error);
        }
        File target = new File(parent, INITIALIZATION_STATUS);
        File temporary = new File(parent, INITIALIZATION_STATUS_TMP_PREFIX + UUID.randomUUID() + ".tmp");
        try {
            try (FileOutputStream output = new FileOutputStream(temporary)) {
                properties.store(output, "MSS QNN initialization status");
                output.getFD().sync();
            }
            if (!mover.move(temporary, target)) {
                throw new IOException("Unable to publish QNN initialization status");
            }
        } finally {
            if (temporary.exists()) {
                //noinspection ResultOfMethodCallIgnored
                temporary.delete();
            }
        }
    }

    static boolean atomicReplaceFile(File source, File target) throws IOException {
        if (source.renameTo(target)) {
            return true;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O || Build.VERSION.SDK_INT == 0) {
            return moveWithNioReplace(source, target);
        }
        return false;
    }

    @SuppressLint("NewApi")
    private static boolean moveWithNioReplace(File source, File target) throws IOException {
        try {
            Files.move(source.toPath(), target.toPath(),
                    StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
            return true;
        } catch (AtomicMoveNotSupportedException fallback) {
            Files.move(source.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING);
            return true;
        }
    }

    public boolean isPrepared() {
        return prepared;
    }

    public boolean hasActiveSessions() {
        return activeSessions > 0;
    }

    public void prepare(Context context) throws Exception {
        inferenceLock.lock();
        try {
            prepareLocked(context);
        } finally {
            inferenceLock.unlock();
        }
    }

    /**
     * Prepares the warm engine if needed and returns an isolated recurrent/WOLA session so offline
     * file cleaning never clobbers live playback state.
     */
    public Session openSession(Context context) throws Exception {
        inferenceLock.lock();
        try {
            prepareLocked(context);
            Session session = new Session(this, inputs.get(0).capacity(), inputs.get(2).capacity());
            activeSessions++;
            return session;
        } finally {
            inferenceLock.unlock();
        }
    }

    private void releaseSession(Session session) {
        inferenceLock.lock();
        try {
            if (!session.closed) {
                session.closed = true;
                activeSessions = Math.max(0, activeSessions - 1);
            }
        } finally {
            inferenceLock.unlock();
        }
    }

    private void prepareLocked(Context context) throws Exception {
        if (interpreter != null) {
            return;
        }
        long prepareStartMs = SystemClock.elapsedRealtime();
        Context appContext = context.getApplicationContext();
        String qnnVersion = qnnVersion();
        File cache = contextDirectory(appContext, qnnVersion);
        if (!isContextUsable(cache, qnnVersion)) {
            throw new IOException("A matching prebuilt QNN context is not available");
        }

        String actualModelHash = hashAsset(appContext);
        if (!MODEL_SHA256.equals(actualModelHash)) {
            throw new IOException("The local MSS model does not match the approved SHA-256");
        }
        modelBuffer = mapModel(appContext);
        delegate = createDelegate(appContext, cache, qnnVersion);
        try {
            interpreter = new Interpreter(modelBuffer,
                    new Interpreter.Options().setNumThreads(4).setUseXNNPACK(true).addDelegate(delegate));
            interpreter.allocateTensors();
            validateModel(interpreter);
            inputs = allocateInputs(interpreter);
            outputs = allocateOutputs(interpreter);
            prepared = true;
            Log.i(TAG, "engine_ready backend=HTP qnnVersion=" + qnnVersion
                    + " elapsedMs=" + (SystemClock.elapsedRealtime() - prepareStartMs));
        } catch (Exception | LinkageError failure) {
            closeLocked();
            throw failure;
        }
    }

    public float[] removeMusic(Session session, float[] analysisBlock) {
        try {
            return removeMusicInternal(null, session, analysisBlock);
        } catch (RuntimeException unchecked) {
            throw unchecked;
        } catch (Exception impossible) {
            throw new IllegalStateException(
                    "Unexpected checked exception in prepared MSS inference", impossible);
        }
    }

    /**
     * Runs inference using an isolated {@link Session}, transparently re-preparing the warm engine
     * if it was released while idle. STFT (forward) and ISTFT (WOLA reconstruction) run OUTSIDE
     * {@code inferenceLock} under per-session mutual exclusion so concurrent playback and offline
     * inference never serialize on CPU DSP around NPU inference.
     */
    public float[] removeMusic(Context context, Session session, float[] analysisBlock)
            throws Exception {
        return removeMusicInternal(context, session, analysisBlock);
    }

    private float[] removeMusicInternal(@Nullable Context context, Session session,
                                        float[] analysisBlock) throws Exception {
        if (analysisBlock == null
                || analysisBlock.length != MssDsp.ANALYSIS_SAMPLES * MssDsp.CHANNELS) {
            throw new IllegalArgumentException("Expected one MSS analysis block");
        }
        if (session == null) {
            throw new IllegalArgumentException("MSS session is null");
        }
        if (session.owner != null && session.owner != this) {
            throw new IllegalArgumentException("MSS session belongs to a different engine");
        }

        // Outer per-session monitor: lock ordering is always session -> inferenceLock,
        // allowing STFT and ISTFT to execute on CPU without holding inferenceLock.
        synchronized (session) {
            if (session.closed) {
                throw new IllegalStateException("MSS session is closed");
            }
            // Phase 1 (OUTSIDE inferenceLock): forward STFT + packed spectrum write into session buffer.
            MssDsp.writeInputSpectrum(analysisBlock, session.inputSpectrum, session.dspScratch);
            if (onAfterStft != null) {
                onAfterStft.run();
            }

            // Phase 2 (INSIDE inferenceLock): NPU inference + state copy + compact stem-2 copy ONLY.
            inferenceLock.lock();
            try {
                if (context != null && (interpreter == null && testRunner == null)) {
                    prepareLocked(context);
                }
                if ((interpreter == null && testRunner == null) || inputs == null || outputs == null) {
                    throw new IllegalStateException("MSS model engine is not prepared");
                }
                if (session.closed) {
                    throw new IllegalStateException("MSS session is closed");
                }
                if (session.state0.capacity() != inputs.get(0).capacity()
                        || session.state2.capacity() != inputs.get(2).capacity()) {
                    throw new IllegalArgumentException("Invalid MSS session state");
                }
                clearOutputs(outputs);
                session.state0.rewind();
                session.inputSpectrum.rewind();
                session.state2.rewind();
                Object[] sessionInputs = new Object[] {
                        session.state0, session.inputSpectrum, session.state2
                };
                long inferenceStartMs = SystemClock.elapsedRealtime();
                if (testRunner != null) {
                    testRunner.run(sessionInputs, outputs);
                } else {
                    interpreter.runForMultipleInputsOutputs(sessionInputs, outputs);
                }
                Log.i(TAG, "inference backend=HTP session=isolated elapsedMs="
                        + (SystemClock.elapsedRealtime() - inferenceStartMs));
                copyState(session.state0, (ByteBuffer) outputs.get(1));
                copyState(session.state2, (ByteBuffer) outputs.get(2));
                copyMusicStemTo((ByteBuffer) outputs.get(0), session.musicSpectrum);
            } finally {
                inferenceLock.unlock();
            }
            if (onAfterInference != null) {
                onAfterInference.run();
            }

            // Phase 3 (OUTSIDE inferenceLock): inverse real-FFT + WOLA reconstruction.
            float[] result = MssDsp.reconstructMusicFromStem(
                    session.musicSpectrum, session.overlap, session.overlapNorm,
                    session.dspScratch);
            if (onAfterIstft != null) {
                onAfterIstft.run();
            }
            return result;
        }
    }

    private static void copyMusicStemTo(ByteBuffer separated, ByteBuffer musicStem) {
        ByteBuffer src = separated.duplicate().order(ByteOrder.nativeOrder());
        int offset = 2 * MssDsp.SIGNAL_BYTES;
        src.position(offset);
        src.limit(offset + MssDsp.SIGNAL_BYTES);
        ByteBuffer dst = musicStem.duplicate().order(ByteOrder.nativeOrder());
        dst.clear();
        dst.put(src);
        dst.rewind();
        musicStem.rewind();
    }

    public static String qnnVersion() {
        ensureQnnNativeLibraryLoaded();
        return Arrays.toString(QnnDelegate.getVersion());
    }

    private static void ensureQnnNativeLibraryLoaded() {
        if (qnnNativeLibraryLoaded) {
            return;
        }
        synchronized (MssModelEngine.class) {
            if (!qnnNativeLibraryLoaded) {
                System.loadLibrary("qnn_delegate_jni");
                qnnNativeLibraryLoaded = true;
                Log.i(TAG, "jni_loaded library=qnn_delegate_jni");
            }
        }
    }

    @Override
    public void close() {
        inferenceLock.lock();
        try {
            closeLocked();
        } finally {
            inferenceLock.unlock();
        }
    }

    /** Releases native QNN/LiteRT resources when no offline cleaning session is active. */
    public void closeIfIdle() {
        inferenceLock.lock();
        try {
            if (activeSessions == 0) {
                closeLocked();
            }
        } finally {
            inferenceLock.unlock();
        }
    }

    private void closeLocked() {
        prepared = false;
        if (interpreter != null) {
            interpreter.close();
            interpreter = null;
        }
        if (delegate != null) {
            delegate.close();
            delegate = null;
        }
        inputs = null;
        outputs = null;
        modelBuffer = null;
    }

    private static String phaseString(Context context, int resId, String fallback) {
        try {
            return context.getString(resId);
        } catch (RuntimeException ignored) {
            return fallback;
        }
    }

    private static QnnDelegate createDelegate(Context context, File cache, String qnnVersion)
            throws IOException {
        File skelDirectory = resolveSkelLibraryDir(context, qnnVersion);
        File[] htpSkeletons = listHtpSkeletons(skelDirectory);
        if (htpSkeletons.length == 0) {
            throw new IllegalStateException("QNN HTP skeleton libraries are unavailable in "
                    + skelDirectory);
        }
        Log.i(TAG, "htp_skeleton_dir=" + skelDirectory.getAbsolutePath()
                + " count=" + htpSkeletons.length);
        QnnDelegate.Options options = new QnnDelegate.Options();
        options.setBackendType(QnnDelegate.Options.BackendType.HTP_BACKEND);
        options.setSkelLibraryDir(skelDirectory.getAbsolutePath());
        options.setLogLevel(QnnDelegate.Options.LogLevel.LOG_LEVEL_INFO);
        options.setCacheDir(cache.getAbsolutePath());
        options.setModelToken(MODEL_ASSET + "-" + MODEL_SHA256 + "-"
                + Build.DEVICE + "-" + Build.VERSION.SDK_INT + "-" + qnnVersion);
        QnnDelegate result = new QnnDelegate(options);
        if (!result.isAvailable()) {
            result.close();
            throw new IllegalStateException("Qualcomm HTP delegate is unavailable");
        }
        Log.i(TAG, "delegate_ready backend=HTP qnnVersion=" + qnnVersion);
        return result;
    }

    interface AssetOpener {
        InputStream open(String path) throws IOException;
    }

    private static File resolveSkelLibraryDir(Context context, String qnnVersion)
            throws IOException {
        AssetManager assets = context.getAssets();
        Map<String, Long> assetSkels = discoverAssetSkelSizes(assets);
        if (!assetSkels.isEmpty()) {
            File baseDir = context.getNoBackupFilesDir();
            if (baseDir == null) {
                baseDir = context.getFilesDir();
            }
            File skelRoot = new File(baseDir, SKEL_EXTRACT_ROOT);
            String versionKey = sanitizePathSegment(qnnVersion);
            File targetDir = new File(skelRoot, versionKey);
            ensureExtractedSkels(assetSkels,
                    name -> assets.open(SKEL_ASSETS_DIR + "/" + name),
                    targetDir);
            pruneStaleSiblingDirectories(skelRoot, versionKey);
            return targetDir;
        }
        File nativeLibraryDirectory = new File(context.getApplicationInfo().nativeLibraryDir);
        if (listHtpSkeletons(nativeLibraryDirectory).length > 0) {
            return nativeLibraryDirectory;
        }
        throw new IllegalStateException("QNN HTP skeleton libraries are unavailable in assets/"
                + SKEL_ASSETS_DIR + " or " + nativeLibraryDirectory);
    }

    private static Map<String, Long> discoverAssetSkelSizes(AssetManager assets) throws IOException {
        Map<String, Long> result = new HashMap<>();
        try (InputStream manifestStream = assets.open(SKEL_ASSETS_DIR + "/" + SKEL_MANIFEST)) {
            Properties manifest = new Properties();
            manifest.load(manifestStream);
            for (String name : manifest.stringPropertyNames()) {
                if (isSafeSkelFileName(name)) {
                    long expectedSize = -1L;
                    try {
                        expectedSize = Long.parseLong(manifest.getProperty(name, "").trim());
                    } catch (NumberFormatException ignored) {
                        expectedSize = -1L;
                    }
                    result.put(name, expectedSize);
                }
            }
            if (!result.isEmpty()) {
                return result;
            }
        } catch (IOException ignored) {
            // Fall through to AssetManager.list when no manifest is present.
        }
        String[] listed = assets.list(SKEL_ASSETS_DIR);
        if (listed != null) {
            for (String name : listed) {
                if (isSafeSkelFileName(name)) {
                    result.put(name, -1L);
                }
            }
        }
        return result;
    }

    static File ensureExtractedSkels(Map<String, Long> expectedFiles, AssetOpener opener,
                                     File targetDir) throws IOException {
        synchronized (SKEL_EXTRACT_LOCK) {
            if (!targetDir.isDirectory() && !targetDir.mkdirs()) {
                throw new IOException("Unable to create QNN skeleton directory: " + targetDir);
            }
            File lockFile = new File(targetDir, SKEL_EXTRACT_LOCK_FILE);
            try (RandomAccessFile lockRaf = new RandomAccessFile(lockFile, "rw");
                 FileLock ignored = lockRaf.getChannel().lock()) {
                for (Map.Entry<String, Long> entry : expectedFiles.entrySet()) {
                    String name = entry.getKey();
                    if (!isSafeSkelFileName(name)) {
                        continue;
                    }
                    long expectedSize = entry.getValue() != null ? entry.getValue() : -1L;
                    File destination = new File(targetDir, name);
                    if (isExtractedSkelValid(destination, expectedSize)) {
                        continue;
                    }
                    File temporary = new File(targetDir, name + "." + UUID.randomUUID() + ".tmp");
                    try {
                        long copiedBytes = 0L;
                        try (InputStream input = opener.open(name);
                             FileOutputStream output = new FileOutputStream(temporary)) {
                            byte[] buffer = new byte[64 * 1024];
                            int count;
                            while ((count = input.read(buffer)) != -1) {
                                output.write(buffer, 0, count);
                                copiedBytes += count;
                            }
                            output.getFD().sync();
                        }
                        if (copiedBytes <= 0 || (expectedSize > 0 && copiedBytes != expectedSize)) {
                            throw new IOException("Unexpected extracted size for " + name
                                    + ": actual=" + copiedBytes + " expected=" + expectedSize);
                        }
                        if (!atomicReplaceFile(temporary, destination)
                                && !isExtractedSkelValid(destination, expectedSize)) {
                            throw new IOException("Unable to publish QNN skeleton library: " + name);
                        }
                    } finally {
                        if (temporary.exists()) {
                            //noinspection ResultOfMethodCallIgnored
                            temporary.delete();
                        }
                    }
                }
            }
            return targetDir;
        }
    }

    private static boolean isExtractedSkelValid(File file, long expectedSize) {
        if (!file.isFile()) {
            return false;
        }
        long actualSize = file.length();
        return expectedSize > 0 ? actualSize == expectedSize : actualSize > 0;
    }

    private static boolean isSafeSkelFileName(String name) {
        return name != null
                && !name.isEmpty()
                && !name.contains("/")
                && !name.contains("\\")
                && !name.contains("..")
                && name.startsWith("libQnn")
                && name.endsWith("Skel.so");
    }

    private static File[] listHtpSkeletons(File directory) {
        if (directory == null || !directory.isDirectory()) {
            return new File[0];
        }
        File[] files = directory.listFiles(
                (dir, name) -> name.startsWith("libQnnHtpV") && name.endsWith("Skel.so"));
        return files != null ? files : new File[0];
    }

    private static void pruneStaleSiblingDirectories(File root, String keepName) {
        File[] siblings = root.listFiles();
        if (siblings == null) {
            return;
        }
        for (File sibling : siblings) {
            if (sibling.isDirectory() && !keepName.equals(sibling.getName())) {
                deleteTree(sibling);
            }
        }
    }

    private static String sanitizePathSegment(String value) {
        String sanitized = value == null ? "unknown" : value.replaceAll("[^A-Za-z0-9._-]", "_");
        return sanitized.isEmpty() ? "unknown" : sanitized;
    }

    private static void validateModel(Interpreter interpreter) {
        if (interpreter.getInputTensorCount() != EXPECTED_INPUTS
                || interpreter.getOutputTensorCount() != EXPECTED_OUTPUTS) {
            throw new IllegalStateException("Unexpected MSS model tensor count");
        }
        for (int i = 0; i < EXPECTED_INPUTS; i++) {
            requireFloatTensor(interpreter.getInputTensor(i));
        }
        for (int i = 0; i < EXPECTED_OUTPUTS; i++) {
            requireFloatTensor(interpreter.getOutputTensor(i));
        }
        int expectedSignalBytes = MssDsp.CHANNELS * MssDsp.FRAMES * MssDsp.BINS
                * MssDsp.COMPLEX * Float.BYTES;
        int expectedSeparatedBytes = MssDsp.MODEL_STEMS * expectedSignalBytes;
        if (interpreter.getInputTensor(1).numBytes() != expectedSignalBytes
                || interpreter.getOutputTensor(0).numBytes() != expectedSeparatedBytes) {
            throw new IllegalStateException("Unexpected MSS v0.23 tensor shape");
        }
    }

    private static void requireFloatTensor(Tensor tensor) {
        if (tensor.dataType() != DataType.FLOAT32) {
            throw new IllegalStateException("Unexpected non-float MSS tensor: " + tensor.name());
        }
    }

    private static List<ByteBuffer> allocateInputs(Interpreter interpreter) {
        List<ByteBuffer> result = new ArrayList<>(EXPECTED_INPUTS);
        for (int i = 0; i < EXPECTED_INPUTS; i++) {
            result.add(ByteBuffer.allocateDirect(interpreter.getInputTensor(i).numBytes())
                    .order(ByteOrder.nativeOrder()));
        }
        return result;
    }

    private static Map<Integer, Object> allocateOutputs(Interpreter interpreter) {
        Map<Integer, Object> result = new HashMap<>(EXPECTED_OUTPUTS);
        for (int i = 0; i < EXPECTED_OUTPUTS; i++) {
            result.put(i, ByteBuffer.allocateDirect(interpreter.getOutputTensor(i).numBytes())
                    .order(ByteOrder.nativeOrder()));
        }
        return result;
    }

    private static void clearOutputs(Map<Integer, Object> outputs) {
        for (Object value : outputs.values()) {
            zeroBuffer((ByteBuffer) value);
        }
    }

    private static void carryState(List<ByteBuffer> inputs, Map<Integer, Object> outputs) {
        copyState(inputs.get(0), (ByteBuffer) outputs.get(1));
        copyState(inputs.get(2), (ByteBuffer) outputs.get(2));
    }

    static void copyState(ByteBuffer input, ByteBuffer output) {
        input.order(ByteOrder.nativeOrder());
        output.order(ByteOrder.nativeOrder());
        input.clear();
        output.rewind();
        FloatBuffer src = output.asFloatBuffer();
        FloatBuffer dst = input.asFloatBuffer();
        int count = Math.min(src.remaining(), dst.remaining());
        float[] chunk = new float[Math.min(count, 4096)];
        int remaining = count;
        while (remaining > 0) {
            int n = Math.min(remaining, chunk.length);
            src.get(chunk, 0, n);
            for (int i = 0; i < n; i++) {
                if (!Float.isFinite(chunk[i])) {
                    chunk[i] = 0f;
                }
            }
            dst.put(chunk, 0, n);
            remaining -= n;
        }
        input.rewind();
        output.rewind();
    }

    private static void zeroBuffer(ByteBuffer buffer) {
        buffer.clear();
        while (buffer.hasRemaining()) {
            buffer.put(ZERO_BYTES, 0, Math.min(buffer.remaining(), ZERO_BYTES.length));
        }
        buffer.rewind();
    }

    private static ByteBuffer mapModel(Context context) throws IOException {
        try (AssetFileDescriptor descriptor = context.getAssets().openFd(MODEL_ASSET);
             FileInputStream stream = new FileInputStream(descriptor.getFileDescriptor())) {
            return stream.getChannel().map(FileChannel.MapMode.READ_ONLY,
                    descriptor.getStartOffset(), descriptor.getDeclaredLength());
        }
    }

    private static String hashAsset(Context context) throws IOException {
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            try (InputStream input = context.getAssets().open(MODEL_ASSET)) {
                byte[] buffer = new byte[32 * 1024];
                int count;
                while ((count = input.read(buffer)) != -1) {
                    digest.update(buffer, 0, count);
                }
            }
            StringBuilder result = new StringBuilder(64);
            for (byte value : digest.digest()) {
                result.append(String.format(Locale.ROOT, "%02x", value & 0xff));
            }
            return result.toString();
        } catch (NoSuchAlgorithmException impossible) {
            throw new IllegalStateException("SHA-256 is unavailable", impossible);
        }
    }

    @NonNull
    static File resolveContextRoot(Context context) {
        Context appContext = context.getApplicationContext() != null
                ? context.getApplicationContext() : context;
        File baseDir = appContext.getNoBackupFilesDir();
        if (baseDir == null) {
            baseDir = appContext.getFilesDir();
        }
        if (baseDir == null) {
            baseDir = appContext.getCacheDir();
        }
        File targetRoot = new File(baseDir, CACHE_ROOT);
        File cacheDir = appContext.getCacheDir();
        File legacyRoot = cacheDir != null ? new File(cacheDir, CACHE_ROOT) : null;
        if (legacyRoot != null && !legacyRoot.equals(targetRoot) && legacyRoot.exists()) {
            try {
                migrateLegacyContextRoot(legacyRoot, targetRoot, File::renameTo);
            } catch (IOException failure) {
                Log.w(TAG, "Unable to migrate legacy QNN context cache", failure);
            }
        }
        return targetRoot;
    }

    static void migrateLegacyContextRoot(File legacyRoot, File targetRoot,
                                         DirectoryMover mover) throws IOException {
        if (legacyRoot == null || targetRoot == null || legacyRoot.equals(targetRoot)
                || !legacyRoot.exists()) {
            return;
        }
        File targetParent = targetRoot.getParentFile();
        if (targetParent == null) {
            throw new IOException("Target QNN context directory has no parent");
        }
        synchronized (CONTEXT_MIGRATION_LOCK) {
            if (!legacyRoot.exists()) {
                return;
            }
            if (!targetParent.isDirectory() && !targetParent.mkdirs()) {
                throw new IOException("Unable to create QNN no-backup parent directory");
            }
            File lockFile = new File(targetParent, CONTEXT_MIGRATE_LOCK_FILE);
            try (RandomAccessFile lockRaf = new RandomAccessFile(lockFile, "rw");
                 FileLock ignored = lockRaf.getChannel().lock()) {
                if (!legacyRoot.exists()) {
                    return;
                }
                if (!targetRoot.exists()) {
                    if (mover.moveDirectory(legacyRoot, targetRoot)) {
                        Log.i(TAG, "Migrated legacy QNN context cache via direct rename");
                        return;
                    }
                    File staging = new File(targetParent,
                            CACHE_ROOT + ".migrating-" + UUID.randomUUID());
                    try {
                        copyTree(legacyRoot, staging);
                        if (!staging.renameTo(targetRoot)) {
                            throw new IOException("Unable to publish migrated QNN context directory");
                        }
                    } catch (IOException | RuntimeException failure) {
                        if (staging.exists()) {
                            deleteTree(staging);
                        }
                        throw failure;
                    }
                    if (!deleteTree(legacyRoot)) {
                        Log.w(TAG, "Unable to delete legacy QNN context cache after copy migration");
                    }
                    Log.i(TAG, "Migrated legacy QNN context cache via staging copy");
                    return;
                }

                File[] children = legacyRoot.listFiles();
                if (children != null) {
                    for (File child : children) {
                        String name = child.getName();
                        if (INITIALIZATION_LOCK_FILE.equals(name) || name.endsWith(".tmp")) {
                            continue;
                        }
                        File dest = new File(targetRoot, name);
                        if (dest.exists()) {
                            continue;
                        }
                        if (mover.moveDirectory(child, dest)) {
                            continue;
                        }
                        File staging = new File(targetRoot,
                                name + ".migrating-" + UUID.randomUUID());
                        try {
                            copyTree(child, staging);
                            if (!staging.renameTo(dest)) {
                                throw new IOException("Unable to publish migrated QNN entry: " + name);
                            }
                        } catch (IOException | RuntimeException failure) {
                            if (staging.exists()) {
                                deleteTree(staging);
                            }
                            throw failure;
                        }
                    }
                }
                if (!deleteTree(legacyRoot)) {
                    Log.w(TAG, "Unable to delete legacy QNN context cache after merge migration");
                }
            }
        }
    }

    private static void copyTree(File source, File destination) throws IOException {
        if (source.isDirectory()) {
            if (!destination.isDirectory() && !destination.mkdirs()) {
                throw new IOException("Unable to create migrated directory: " + destination);
            }
            File[] children = source.listFiles();
            if (children != null) {
                for (File child : children) {
                    copyTree(child, new File(destination, child.getName()));
                }
            }
            return;
        }
        File parent = destination.getParentFile();
        if (parent != null && !parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Unable to create parent for migrated file: " + destination);
        }
        try (FileInputStream input = new FileInputStream(source);
             FileOutputStream output = new FileOutputStream(destination)) {
            byte[] buffer = new byte[64 * 1024];
            int count;
            while ((count = input.read(buffer)) != -1) {
                output.write(buffer, 0, count);
            }
            output.getFD().sync();
        }
    }

    @NonNull
    private static File contextDirectory(Context context, String qnnVersion) {
        return contextDirectory(resolveContextRoot(context), qnnVersion);
    }

    @NonNull
    private static File contextDirectory(File parent, String qnnVersion) {
        String key = (Build.DEVICE + "-" + Build.VERSION.SDK_INT + "-" + qnnVersion + "-" + MODEL_SHA256)
                .replaceAll("[^A-Za-z0-9._-]", "_");
        return new File(parent, key);
    }

    private static Properties readMetadata(File directory) throws IOException {
        File file = new File(directory, METADATA);
        if (!file.isFile()) {
            return null;
        }
        Properties properties = new Properties();
        try (FileInputStream input = new FileInputStream(file)) {
            properties.load(input);
        }
        return properties;
    }

    private static void writeMetadata(File directory, String qnnVersion) throws IOException {
        Properties properties = new Properties();
        properties.setProperty(META_DEVICE, Build.DEVICE);
        properties.setProperty(META_SDK, Integer.toString(Build.VERSION.SDK_INT));
        properties.setProperty(META_QNN, qnnVersion);
        properties.setProperty(META_MODEL, MODEL_SHA256);
        File temporary = new File(directory, METADATA + "." + UUID.randomUUID() + ".tmp");
        try {
            try (FileOutputStream output = new FileOutputStream(temporary)) {
                properties.store(output, "MSS QNN context metadata");
                output.getFD().sync();
            }
            File destination = new File(directory, METADATA);
            if (!atomicReplaceFile(temporary, destination)) {
                throw new IOException("Unable to atomically write QNN context metadata");
            }
        } finally {
            if (temporary.exists()) {
                //noinspection ResultOfMethodCallIgnored
                temporary.delete();
            }
        }
    }

    private static boolean deleteTree(File directory) {
        File[] children = directory.listFiles();
        if (children != null) {
            for (File child : children) {
                if (child.isDirectory() ? !deleteTree(child) : !child.delete()) {
                    return false;
                }
            }
        }
        return directory.delete();
    }
}
