package com.newtube.audioengine;

import android.content.Context;
import android.content.res.AssetFileDescriptor;
import android.content.res.AssetManager;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;

import androidx.annotation.NonNull;

import com.qualcomm.qti.QnnDelegate;

import org.tensorflow.lite.DataType;
import org.tensorflow.lite.Interpreter;
import org.tensorflow.lite.Tensor;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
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
    }

    public static final class Session {
        final ByteBuffer state0;
        final ByteBuffer state2;
        final float[] overlap = new float[MssDsp.HOP * MssDsp.CHANNELS];
        final float[] overlapNorm = new float[MssDsp.HOP];

        Session(int state0Bytes, int state2Bytes) {
            state0 = ByteBuffer.allocateDirect(state0Bytes).order(ByteOrder.nativeOrder());
            state2 = ByteBuffer.allocateDirect(state2Bytes).order(ByteOrder.nativeOrder());
            reset();
        }

        public void reset() {
            zeroBuffer(state0);
            zeroBuffer(state2);
            Arrays.fill(overlap, 0f);
            Arrays.fill(overlapNorm, 0f);
        }
    }

    public static final String MODEL_ASSET = "mss_v0.23.0_VMWO_2_fp32.tflite";
    public static final String MODEL_SHA256 =
            "13da95d6d4a594242c166153a202b2023079b5519ee604a62a80080b46cfa182";
    private static final String CACHE_ROOT = "mss-qnn-context";
    private static final String PREBUILT_CONTEXTS_ASSET = "qnn-contexts";
    private static final String SKEL_ASSETS_DIR = "qnn-skel";
    private static final String SKEL_MANIFEST = "manifest.properties";
    private static final String SKEL_EXTRACT_ROOT = "mss-qnn-skel";
    private static final String METADATA = "metadata.properties";
    private static final String INITIALIZATION_STATUS = "initialization.properties";
    private static final String META_DEVICE = "device";
    private static final String META_SDK = "sdk";
    private static final String META_QNN = "qnn_version";
    private static final String META_MODEL = "model_sha256";
    private static final Object SKEL_EXTRACT_LOCK = new Object();
    private static volatile boolean qnnNativeLibraryLoaded;
    private static final int WARMUP_RUNS = 3;
    private static final int EXPECTED_INPUTS = 3;
    private static final int EXPECTED_OUTPUTS = 3;
    private static final byte[] ZERO_BYTES = new byte[65536];
    private static final MssModelEngine INSTANCE = new MssModelEngine();

    private final ReentrantLock inferenceLock = new ReentrantLock(true);
    private QnnDelegate delegate;
    private Interpreter interpreter;
    private ByteBuffer modelBuffer;
    private List<ByteBuffer> inputs;
    private Map<Integer, Object> outputs;
    private int generation = -1;
    private final float[] overlap = new float[MssDsp.HOP * MssDsp.CHANNELS];
    private final float[] overlapNorm = new float[MssDsp.HOP];

    private MssModelEngine() {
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
            File parent = new File(appContext.getCacheDir(), CACHE_ROOT);
            if (isContextUsable(contextDirectory(appContext, qnnVersion), qnnVersion)) {
                return new EngineStatus(EngineState.READY, 100, null);
            }

            Properties initialization = readInitializationStatus(parent);
            String state = initialization.getProperty("state");
            if ("initializing".equals(state)) {
                return new EngineStatus(EngineState.INITIALIZING,
                        parseProgress(initialization.getProperty("progress")),
                        initialization.getProperty("phase"));
            }
            if ("failed".equals(state)) {
                return new EngineStatus(EngineState.FAILED, 0,
                        initialization.getProperty("error", "QNN initialization failed"));
            }
            return new EngineStatus(EngineState.NOT_INITIALIZED, 0, null);
        } catch (IOException | LinkageError | RuntimeException failure) {
            Log.e(TAG, "Unable to inspect QNN engine status", failure);
            return new EngineStatus(EngineState.FAILED, 0, failureMessage(failure));
        }
    }

    public static void recordInitializationProgress(Context context, int progress, String phase)
            throws IOException {
        writeInitializationStatus(context.getApplicationContext(), "initializing",
                Math.max(0, Math.min(100, progress)), phase, null);
    }

    public static void recordInitializationFailure(Context context, String error) throws IOException {
        writeInitializationStatus(context.getApplicationContext(), "failed", 0, null, error);
    }

    public static void clearInitializationStatus(Context context) throws IOException {
        File status = initializationStatusFile(context.getApplicationContext());
        if (status.exists() && !status.delete()) {
            throw new IOException("Unable to clear QNN initialization status");
        }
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
        try {
            return Math.max(0, Math.min(100, Integer.parseInt(value)));
        } catch (NumberFormatException ignored) {
            return 0;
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
        File parent = new File(appContext.getCacheDir(), CACHE_ROOT);
        if (!parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Unable to create QNN context directory");
        }
        File destination = contextDirectory(appContext, qnnVersion);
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

    private static Properties readInitializationStatus(File parent) throws IOException {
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
        return new File(new File(context.getCacheDir(), CACHE_ROOT), INITIALIZATION_STATUS);
    }

    private static void writeInitializationStatus(Context context, String state, int progress,
                                                  String phase, String error) throws IOException {
        File parent = new File(context.getCacheDir(), CACHE_ROOT);
        if (!parent.isDirectory() && !parent.mkdirs()) {
            throw new IOException("Unable to create QNN status directory");
        }
        Properties properties = new Properties();
        properties.setProperty("state", state);
        properties.setProperty("progress", Integer.toString(progress));
        if (phase != null) {
            properties.setProperty("phase", phase);
        }
        if (error != null) {
            properties.setProperty("error", error);
        }
        File target = initializationStatusFile(context);
        File temporary = new File(parent, INITIALIZATION_STATUS + ".tmp");
        try (FileOutputStream output = new FileOutputStream(temporary)) {
            properties.store(output, "MSS QNN initialization status");
            output.getFD().sync();
        }
        if (target.exists() && !target.delete()) {
            temporary.delete();
            throw new IOException("Unable to replace QNN initialization status");
        }
        if (!temporary.renameTo(target)) {
            throw new IOException("Unable to publish QNN initialization status");
        }
    }

    public boolean isPrepared() {
        inferenceLock.lock();
        try {
            return interpreter != null;
        } finally {
            inferenceLock.unlock();
        }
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
            return new Session(inputs.get(0).capacity(), inputs.get(2).capacity());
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
            Log.i(TAG, "engine_ready backend=HTP qnnVersion=" + qnnVersion
                    + " elapsedMs=" + (SystemClock.elapsedRealtime() - prepareStartMs));
        } catch (Exception | LinkageError failure) {
            closeLocked();
            throw failure;
        }
    }

    public float[] removeMusic(float[] analysisBlock, int streamGeneration) {
        inferenceLock.lock();
        try {
            if (interpreter == null || inputs == null || outputs == null) {
                throw new IllegalStateException("MSS model engine is not prepared");
            }
            if (generation != streamGeneration) {
                clearState(inputs.get(0));
                clearState(inputs.get(2));
                Arrays.fill(overlap, 0f);
                Arrays.fill(overlapNorm, 0f);
                generation = streamGeneration;
            }
            MssDsp.writeInputSpectrum(analysisBlock, inputs.get(1));
            clearOutputs(outputs);
            long inferenceStartMs = SystemClock.elapsedRealtime();
            interpreter.runForMultipleInputsOutputs(inputs.toArray(), outputs);
            Log.i(TAG, "inference backend=HTP generation=" + streamGeneration
                    + " elapsedMs=" + (SystemClock.elapsedRealtime() - inferenceStartMs));
            carryState(inputs, outputs);
            return MssDsp.reconstructMusic((ByteBuffer) outputs.get(0), overlap, overlapNorm);
        } finally {
            inferenceLock.unlock();
        }
    }

    public float[] removeMusic(Session session, float[] analysisBlock) {
        inferenceLock.lock();
        try {
            if (interpreter == null || inputs == null || outputs == null) {
                throw new IllegalStateException("MSS model engine is not prepared");
            }
            if (session == null
                    || session.state0.capacity() != inputs.get(0).capacity()
                    || session.state2.capacity() != inputs.get(2).capacity()) {
                throw new IllegalArgumentException("Invalid MSS session state");
            }
            MssDsp.writeInputSpectrum(analysisBlock, inputs.get(1));
            clearOutputs(outputs);
            Object[] sessionInputs = new Object[] {session.state0, inputs.get(1), session.state2};
            long inferenceStartMs = SystemClock.elapsedRealtime();
            interpreter.runForMultipleInputsOutputs(sessionInputs, outputs);
            Log.i(TAG, "inference backend=HTP session=offline elapsedMs="
                    + (SystemClock.elapsedRealtime() - inferenceStartMs));
            copyState(session.state0, (ByteBuffer) outputs.get(1));
            copyState(session.state2, (ByteBuffer) outputs.get(2));
            return MssDsp.reconstructMusic((ByteBuffer) outputs.get(0),
                    session.overlap, session.overlapNorm);
        } finally {
            inferenceLock.unlock();
        }
    }

    public void resetState(int streamGeneration) {
        inferenceLock.lock();
        try {
            if (inputs != null && inputs.size() == EXPECTED_INPUTS) {
                clearState(inputs.get(0));
                clearState(inputs.get(2));
            }
            Arrays.fill(overlap, 0f);
            Arrays.fill(overlapNorm, 0f);
            generation = streamGeneration;
        } finally {
            inferenceLock.unlock();
        }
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

    private void closeLocked() {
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
        generation = -1;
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
                boolean published = false;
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
                    if (temporary.renameTo(destination)) {
                        published = true;
                    } else if (isExtractedSkelValid(destination, expectedSize)) {
                        published = true;
                    } else if (destination.exists() && destination.delete()
                            && temporary.renameTo(destination)) {
                        published = true;
                    } else {
                        throw new IOException("Unable to publish QNN skeleton library: " + name);
                    }
                } finally {
                    if (temporary.exists()) {
                        //noinspection ResultOfMethodCallIgnored
                        temporary.delete();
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
            if (!keepName.equals(sibling.getName())) {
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

    private static void copyState(ByteBuffer input, ByteBuffer output) {
        input.clear();
        output.rewind();
        input.put(output);
        input.rewind();
    }

    private static void clearState(ByteBuffer state) {
        zeroBuffer(state);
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
    private static File contextDirectory(Context context, String qnnVersion) {
        String key = (Build.DEVICE + "-" + Build.VERSION.SDK_INT + "-" + qnnVersion + "-" + MODEL_SHA256)
                .replaceAll("[^A-Za-z0-9._-]", "_");
        return new File(new File(context.getCacheDir(), CACHE_ROOT), key);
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
        File temporary = new File(directory, METADATA + ".tmp");
        try (FileOutputStream output = new FileOutputStream(temporary)) {
            properties.store(output, "MSS QNN context metadata");
            output.getFD().sync();
        }
        File destination = new File(directory, METADATA);
        if (!temporary.renameTo(destination)) {
            throw new IOException("Unable to atomically write QNN context metadata");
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
