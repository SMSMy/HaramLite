package com.newtube.audioengine;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.Arrays;
import java.util.concurrent.ConcurrentHashMap;

/** MSS v0.23's fixed 32 kHz stereo STFT, overlap-add, polyphase FIR resampling and post-processing. */
final class MssDsp {
    static final int FFT_SIZE = 2048;
    static final int HALF_FFT = FFT_SIZE / 2;
    static final int HOP = 1024;
    static final int FRAMES = 62;
    static final int BINS = FFT_SIZE / 2 + 1;
    static final int CHUNK_SAMPLES = FRAMES * HOP;
    static final int ANALYSIS_SAMPLES = CHUNK_SAMPLES + HOP;
    static final int CHANNELS = 2;
    static final int COMPLEX = 2;
    static final int MODEL_STEMS = 4;
    static final int SIGNAL_BYTES = CHANNELS * FRAMES * BINS * COMPLEX * Float.BYTES;
    private static final float INV_HALF_FFT = 1.0f / HALF_FFT;
    private static final float[] WINDOW = new float[FFT_SIZE];
    private static final float[] SYNTHESIS = new float[FFT_SIZE];

    // Precomputed bit-reversal indices, radix-2 twiddles for HALF_FFT = 1024, and split twiddles for FFT_SIZE = 2048.
    private static final int[] BIT_REV = new int[HALF_FFT];
    private static final int[] STAGE_HALF_LEN = new int[11];
    private static final int[] STAGE_OFFSET = new int[11];
    private static final int STAGE_COUNT = 10; // lengths 2, 4, ..., 1024
    private static final float[] SPLIT_COS = new float[HALF_FFT / 2 + 1];
    private static final float[] SPLIT_SIN = new float[HALF_FFT / 2 + 1];
    private static final float[] FFT_STAGE_COS = new float[HALF_FFT];
    private static final float[] FFT_STAGE_SIN = new float[HALF_FFT];

    // Kaiser window table (BETA = 6.5) for polyphase anti-aliasing sinc FIR resampler.
    private static final int FIR_HALF_TAPS = 24;
    private static final int FIR_TAPS = FIR_HALF_TAPS * 2;
    private static final double FIR_BETA = 6.5;
    private static final int KAISER_RES = 1024;
    private static final float[] KAISER_TABLE = new float[KAISER_RES + 1];
    private static final double KAISER_I0_BETA;
    private static final ConcurrentHashMap<Long, PolyphaseKernel> KERNEL_CACHE =
            new ConcurrentHashMap<>();
    private static final PolyphaseKernel KERNEL_48_TO_32;
    private static final PolyphaseKernel KERNEL_32_TO_48;
    private static final PolyphaseKernel KERNEL_441_TO_32;
    private static final PolyphaseKernel KERNEL_32_TO_441;

    // Soft limiter knee (linear below 0.90, C1-smooth tanh knee above).
    private static final float SOFT_KNEE = 0.90f;
    // Lightweight music gate thresholds (RMS in [-1, 1] domain, ~ -55 dBFS .. -48 dBFS).
    static final int GATE_SUBFRAME = 1024;
    private static final float GATE_LOW_RMS = 0.0018f;
    private static final float GATE_HIGH_RMS = 0.0040f;

    static {
        for (int i = 0; i < FFT_SIZE; i++) {
            WINDOW[i] = (float) (0.54 - 0.46 * Math.cos(2.0 * Math.PI * i / FFT_SIZE));
        }
        for (int i = 0; i < FFT_SIZE; i++) {
            float paired = WINDOW[i] * WINDOW[i] + WINDOW[(i + FFT_SIZE / 2) % FFT_SIZE]
                    * WINDOW[(i + FFT_SIZE / 2) % FFT_SIZE];
            SYNTHESIS[i] = WINDOW[i] / paired;
        }

        // Precompute bit-reversal permutation, stage twiddles for HALF_FFT, and split twiddles for FFT_SIZE.
        int bits = Integer.numberOfTrailingZeros(HALF_FFT);
        for (int i = 0; i < HALF_FFT; i++) {
            BIT_REV[i] = Integer.reverse(i) >>> (32 - bits);
        }
        for (int k = 0; k <= HALF_FFT / 2; k++) {
            double ang = -2.0 * Math.PI * k / FFT_SIZE;
            SPLIT_COS[k] = (float) Math.cos(ang);
            SPLIT_SIN[k] = (float) Math.sin(ang);
        }
        int offset = 0;
        int halfLen = 1;
        for (int s = 0; s < STAGE_COUNT; s++) {
            STAGE_HALF_LEN[s] = halfLen;
            STAGE_OFFSET[s] = offset;
            int len = halfLen << 1;
            for (int off = 0; off < halfLen; off++) {
                double ang = -2.0 * Math.PI * off / len;
                FFT_STAGE_COS[offset + off] = (float) Math.cos(ang);
                FFT_STAGE_SIN[offset + off] = (float) Math.sin(ang);
            }
            offset += halfLen;
            halfLen <<= 1;
        }

        // Precompute Kaiser window table and hot resampler polyphase tables.
        KAISER_I0_BETA = besselI0(FIR_BETA);
        for (int j = 0; j <= KAISER_RES; j++) {
            double u = (double) j / KAISER_RES;
            double arg = FIR_BETA * Math.sqrt(Math.max(0.0, 1.0 - u * u));
            KAISER_TABLE[j] = (float) (besselI0(arg) / KAISER_I0_BETA);
        }
        KERNEL_48_TO_32 = kernelFor(48_000, 32_000);
        KERNEL_32_TO_48 = kernelFor(32_000, 48_000);
        KERNEL_441_TO_32 = kernelFor(44_100, 32_000);
        KERNEL_32_TO_441 = kernelFor(32_000, 44_100);
    }

    private MssDsp() {
    }

    /** Reusable per-session/per-call scratch buffers eliminating per-frame allocations. */
    static final class Scratch {
        final float[] fftTime = new float[FFT_SIZE];
        final float[] halfRe = new float[HALF_FFT];
        final float[] halfIm = new float[HALF_FFT];
        final float[] specRe = new float[BINS];
        final float[] specIm = new float[BINS];
        final float[] wolaAcc = new float[ANALYSIS_SAMPLES * CHANNELS];
        final float[] wolaNorm = new float[ANALYSIS_SAMPLES];
    }

    static void writeInputSpectrum(float[] interleavedPcm, ByteBuffer input) {
        writeInputSpectrum(interleavedPcm, input, new Scratch());
    }

    static void writeInputSpectrum(float[] interleavedPcm, ByteBuffer input, Scratch scratch) {
        if (interleavedPcm.length != ANALYSIS_SAMPLES * CHANNELS) {
            throw new IllegalArgumentException("Expected one MSS analysis block");
        }
        Scratch s = scratch != null ? scratch : new Scratch();
        input.order(ByteOrder.nativeOrder());
        input.clear();
        float[] fftTime = s.fftTime;
        float[] specRe = s.specRe;
        float[] specIm = s.specIm;
        for (int channel = 0; channel < CHANNELS; channel++) {
            for (int frame = 0; frame < FRAMES; frame++) {
                int start = frame * HOP;
                for (int i = 0; i < FFT_SIZE; i++) {
                    float sample = interleavedPcm[(start + i) * CHANNELS + channel];
                    fftTime[i] = Float.isFinite(sample) ? sample * WINDOW[i] : 0f;
                }
                realFftForward(fftTime, specRe, specIm, s.halfRe, s.halfIm);
                for (int bin = 0; bin < BINS; bin++) {
                    float re = specRe[bin];
                    float im = specIm[bin];
                    input.putFloat(Float.isFinite(re) ? re : 0f);
                    input.putFloat(Float.isFinite(im) ? im : 0f);
                }
            }
        }
        input.rewind();
    }

    static float[] reconstructMusic(ByteBuffer output, float[] overlap, float[] overlapNorm) {
        int expectedBytes = MODEL_STEMS * SIGNAL_BYTES;
        if (output.capacity() < expectedBytes) {
            throw new IllegalArgumentException("MSS output tensor is smaller than expected");
        }
        int musicOffsetBytes = 2 * SIGNAL_BYTES;
        ByteBuffer slice = output.duplicate().order(ByteOrder.nativeOrder());
        slice.position(musicOffsetBytes);
        slice.limit(musicOffsetBytes + SIGNAL_BYTES);
        ByteBuffer stemView = slice.slice().order(ByteOrder.nativeOrder());
        return reconstructMusicFromStem(stemView, overlap, overlapNorm, new Scratch());
    }

    /**
     * Reconstructs the single-stem music buffer {@code [CHANNELS][FRAMES][BINS][2] f32}
     * starting at offset 0 using reusable scratch buffers and precomputed twiddles.
     */
    static float[] reconstructMusicFromStem(
            ByteBuffer musicStem,
            float[] overlap,
            float[] overlapNorm,
            Scratch scratch) {
        if (musicStem.capacity() < SIGNAL_BYTES) {
            throw new IllegalArgumentException("MSS music stem buffer is smaller than expected");
        }
        if (overlap.length != HOP * CHANNELS || overlapNorm.length != HOP) {
            throw new IllegalArgumentException("Invalid WOLA overlap state");
        }
        Scratch s = scratch != null ? scratch : new Scratch();
        float[] accumulator = s.wolaAcc;
        float[] normalization = s.wolaNorm;
        Arrays.fill(accumulator, 0f);
        Arrays.fill(normalization, 0f);
        for (int i = 0; i < HOP; i++) {
            float prevNorm = overlapNorm[i];
            normalization[i] = Float.isFinite(prevNorm) && prevNorm >= 0f ? prevNorm : 0f;
            for (int channel = 0; channel < CHANNELS; channel++) {
                float prev = overlap[i * CHANNELS + channel];
                accumulator[i * CHANNELS + channel] = Float.isFinite(prev) ? prev : 0f;
            }
        }

        float[] specRe = s.specRe;
        float[] specIm = s.specIm;
        float[] fftTime = s.fftTime;
        float[] halfRe = s.halfRe;
        float[] halfIm = s.halfIm;
        float[] synthesis = SYNTHESIS;
        float[] window = WINDOW;

        for (int channel = 0; channel < CHANNELS; channel++) {
            for (int frame = 0; frame < FRAMES; frame++) {
                int frameStart = frame * HOP;
                int frameByteBase = (channel * FRAMES + frame) * BINS * COMPLEX * Float.BYTES;
                for (int bin = 0; bin < BINS; bin++) {
                    int bytePos = frameByteBase + (bin * COMPLEX) * Float.BYTES;
                    float packedReal = musicStem.getFloat(bytePos);
                    float packedImaginary = musicStem.getFloat(bytePos + Float.BYTES);
                    if (!Float.isFinite(packedReal) || !Float.isFinite(packedImaginary)) {
                        specRe[bin] = 0f;
                        specIm[bin] = 0f;
                    } else {
                        double magnitude = Math.hypot(packedReal, packedImaginary);
                        if (magnitude > 1e-20 && Double.isFinite(magnitude)) {
                            double scale = Math.pow(magnitude, (1.0 / 0.3) - 1.0);
                            float scaledReal = (float) (packedReal * scale);
                            float scaledImaginary = (float) (packedImaginary * scale);
                            if (Double.isFinite(scale)
                                    && Float.isFinite(scaledReal)
                                    && Float.isFinite(scaledImaginary)) {
                                specRe[bin] = scaledReal;
                                specIm[bin] = scaledImaginary;
                            } else {
                                specRe[bin] = 0f;
                                specIm[bin] = 0f;
                            }
                        } else {
                            specRe[bin] = 0f;
                            specIm[bin] = 0f;
                        }
                    }
                }
                // Ensure Hermitian DC/Nyquist real requirements for irfft.
                specRe[0] = Float.isFinite(specRe[0]) ? specRe[0] : 0f;
                specIm[0] = 0f;
                specRe[BINS - 1] = Float.isFinite(specRe[BINS - 1]) ? specRe[BINS - 1] : 0f;
                specIm[BINS - 1] = 0f;
                realFftInverse(specRe, specIm, fftTime, halfRe, halfIm);

                for (int i = 0; i < FFT_SIZE; i++) {
                    int sample = frameStart + i;
                    float synthesisWeight = synthesis[i];
                    float contribution = fftTime[i] * synthesisWeight;
                    if (Float.isFinite(contribution)) {
                        int idx = sample * CHANNELS + channel;
                        float updated = accumulator[idx] + contribution;
                        if (Float.isFinite(updated)) {
                            accumulator[idx] = updated;
                        }
                    }
                    if (channel == 0) {
                        normalization[sample] += window[i] * synthesisWeight;
                    }
                }
            }
        }

        float[] music = new float[CHUNK_SAMPLES * CHANNELS];
        for (int sample = 0; sample < CHUNK_SAMPLES; sample++) {
            float norm = normalization[sample];
            boolean validNorm = Float.isFinite(norm) && norm > 1e-12f;
            for (int channel = 0; channel < CHANNELS; channel++) {
                float value = validNorm ? accumulator[sample * CHANNELS + channel] / norm : 0f;
                music[sample * CHANNELS + channel] = Float.isFinite(value) ? value : 0f;
            }
        }
        for (int i = 0; i < HOP; i++) {
            int sample = CHUNK_SAMPLES + i;
            float tailNorm = normalization[sample];
            overlapNorm[i] = Float.isFinite(tailNorm) && tailNorm >= 0f ? tailNorm : 0f;
            for (int channel = 0; channel < CHANNELS; channel++) {
                float tail = accumulator[sample * CHANNELS + channel];
                overlap[i * CHANNELS + channel] = Float.isFinite(tail) ? tail : 0f;
            }
        }
        return music;
    }

    /** C1-smooth soft limiter: transparent linear identity for |x| <= 0.90, bounded in (-1, 1) above. */
    static float softLimit(float value) {
        if (!Float.isFinite(value)) {
            return 0f;
        }
        if (Math.abs(value) <= SOFT_KNEE) {
            return value;
        }
        float sign = value < 0f ? -1f : 1f;
        float headroom = 0.099f;
        float excess = (Math.abs(value) - SOFT_KNEE) / 0.25f;
        // Continuous value at excess = 0, strictly bounded below 1.0 with gentle saturation.
        return sign * (SOFT_KNEE + headroom * (float) Math.tanh(excess));
    }

    /**
     * Lightweight music gate over {@code validFrames} stereo frames in 1024-frame
     * sub-windows: completely silences the noise floor (RMS <= 0.0018) with a smoothstep
     * transition up to RMS >= 0.0040 so real music stems pass untouched without clicks.
     */
    static float[] applyMusicGate(float[] music, int validFrames) {
        int count = Math.max(0, validFrames) * CHANNELS;
        if (music == null || music.length < count) {
            throw new IllegalArgumentException("Music buffer shorter than validFrames");
        }
        float[] out = new float[count];
        for (int start = 0; start < count; start += GATE_SUBFRAME * CHANNELS) {
            int end = Math.min(start + GATE_SUBFRAME * CHANNELS, count);
            double sumSq = 0.0;
            int samples = end - start;
            for (int i = start; i < end; i++) {
                float v = music[i];
                if (Float.isFinite(v)) {
                    sumSq += (double) v * (double) v;
                }
            }
            float rms = (float) Math.sqrt(sumSq / Math.max(1, samples));
            float gain;
            if (rms <= GATE_LOW_RMS) {
                gain = 0f;
            } else if (rms >= GATE_HIGH_RMS) {
                gain = 1f;
            } else {
                float t = (rms - GATE_LOW_RMS) / (GATE_HIGH_RMS - GATE_LOW_RMS);
                gain = t * t * (3f - 2f * t);
            }
            for (int i = start; i < end; i++) {
                float v = music[i];
                out[i] = (Float.isFinite(v) && gain > 0f) ? v * gain : 0f;
            }
        }
        return out;
    }

    static float[] mixMinusMusic(float[] mixture, float[] music, int frames) {
        if (mixture.length < frames * CHANNELS || music.length < frames * CHANNELS) {
            throw new IllegalArgumentException("Not enough samples for MSS subtraction");
        }
        float[] result = new float[frames * CHANNELS];
        for (int i = 0; i < result.length; i++) {
            float mix = Float.isFinite(mixture[i]) ? mixture[i] : 0f;
            float mus = Float.isFinite(music[i]) ? music[i] : 0f;
            result[i] = softLimit(mix - mus);
        }
        return result;
    }

    static float[] resample(float[] interleaved, int inputRate, int outputRate) {
        if (inputRate <= 0 || outputRate <= 0 || interleaved.length % CHANNELS != 0) {
            throw new IllegalArgumentException("Invalid resampler input");
        }
        int inputFrames = interleaved.length / CHANNELS;
        int outputFrames = (int) Math.round((double) inputFrames * outputRate / inputRate);
        float[] output = new float[outputFrames * CHANNELS];
        if (inputFrames == 0) {
            return output;
        }
        if (inputRate == outputRate) {
            System.arraycopy(interleaved, 0, output, 0, outputFrames * CHANNELS);
            return output;
        }
        PolyphaseKernel kernel = kernelFor(inputRate, outputRate);
        long stepNum = kernel.down;
        long stepDen = kernel.up;
        int maxIdx = inputFrames - 1;
        float[] coeffScratch = kernel.phases == null ? new float[FIR_TAPS] : null;
        for (int frame = 0; frame < outputFrames; frame++) {
            long num = (long) frame * stepNum;
            long floorPos = num / stepDen;
            long rem = num - floorPos * stepDen;
            kernel.applyStreaming(
                    interleaved, maxIdx, floorPos, rem, coeffScratch,
                    output, frame * CHANNELS);
        }
        return output;
    }

    private static PolyphaseKernel kernelFor(int inputRate, int outputRate) {
        if (inputRate == 48_000 && outputRate == 32_000) {
            return KERNEL_48_TO_32 != null ? KERNEL_48_TO_32 : computeKernel(inputRate, outputRate);
        }
        if (inputRate == 32_000 && outputRate == 48_000) {
            return KERNEL_32_TO_48 != null ? KERNEL_32_TO_48 : computeKernel(inputRate, outputRate);
        }
        if (inputRate == 44_100 && outputRate == 32_000) {
            return KERNEL_441_TO_32 != null ? KERNEL_441_TO_32 : computeKernel(inputRate, outputRate);
        }
        if (inputRate == 32_000 && outputRate == 44_100) {
            return KERNEL_32_TO_441 != null ? KERNEL_32_TO_441 : computeKernel(inputRate, outputRate);
        }
        long key = ((long) inputRate << 32) | (outputRate & 0xffffffffL);
        PolyphaseKernel cached = KERNEL_CACHE.get(key);
        if (cached != null) {
            return cached;
        }
        PolyphaseKernel built = computeKernel(inputRate, outputRate);
        if (KERNEL_CACHE.size() < 32) {
            KERNEL_CACHE.putIfAbsent(key, built);
        }
        return built;
    }

    private static PolyphaseKernel computeKernel(int inputRate, int outputRate) {
        int g = gcd(inputRate, outputRate);
        int up = outputRate / g;
        int down = inputRate / g;
        float cutoff = outputRate < inputRate
                ? 0.44f * outputRate / (float) inputRate
                : 0.45f;
        return new PolyphaseKernel(up, down, cutoff);
    }

    private static int gcd(int a, int b) {
        while (b != 0) {
            int t = a % b;
            a = b;
            b = t;
        }
        return a;
    }

    private static double besselI0(double x) {
        double sum = 1.0;
        double term = 1.0;
        double halfX = x * 0.5;
        for (int k = 1; k <= 24; k++) {
            double f = halfX / k;
            term *= f * f;
            sum += term;
            if (term < 1e-14 * sum) {
                break;
            }
        }
        return sum;
    }

    private static double sinc(double x) {
        if (Math.abs(x) < 1e-8) {
            return 1.0;
        }
        double px = Math.PI * x;
        return Math.sin(px) / px;
    }

    private static float kaiserAt(double dx) {
        double u = Math.abs(dx) / FIR_HALF_TAPS;
        if (u > 1.0) {
            return 0.0f;
        }
        if (u == 1.0) {
            return KAISER_TABLE[KAISER_RES];
        }
        double pos = u * KAISER_RES;
        int idx = (int) pos;
        double frac = pos - idx;
        return (float) (KAISER_TABLE[idx] * (1.0 - frac) + KAISER_TABLE[idx + 1] * frac);
    }

    private static final class PolyphaseKernel {
        final int up;
        final int down;
        final float cutoff;
        // Exact precomputed phase table if up <= 512, null for general on-the-fly evaluation.
        final float[][] phases;

        PolyphaseKernel(int up, int down, float cutoff) {
            this.up = up;
            this.down = down;
            this.cutoff = cutoff;
            if (up <= 512) {
                this.phases = new float[up][FIR_TAPS];
                for (int p = 0; p < up; p++) {
                    computeCoeffs((float) p / (float) up, phases[p]);
                }
            } else {
                this.phases = null;
            }
        }

        private void computeCoeffs(float frac, float[] coeffs) {
            double twoFc = 2.0 * cutoff;
            double sum = 0.0;
            for (int k = 0; k < FIR_TAPS; k++) {
                double dx = (k - (FIR_HALF_TAPS - 1)) - frac;
                double h = twoFc * sinc(twoFc * dx) * kaiserAt(dx);
                coeffs[k] = (float) h;
                sum += h;
            }
            float inv = sum != 0.0 ? (float) (1.0 / sum) : 1f;
            for (int k = 0; k < FIR_TAPS; k++) {
                coeffs[k] *= inv;
            }
        }

        float[] getCoeffs(long rem, float[] scratch) {
            if (phases != null) {
                return phases[(int) rem];
            }
            computeCoeffs((float) ((double) rem / (double) up), scratch);
            return scratch;
        }

        void applyStreaming(
                float[] interleaved,
                int maxIdx,
                long floorPos,
                long rem,
                float[] coeffScratch,
                float[] out,
                int outOffset) {
            float[] h = getCoeffs(rem, coeffScratch);
            int baseIdx = (int) floorPos - (FIR_HALF_TAPS - 1);
            float lSum = 0f;
            float rSum = 0f;
            for (int k = 0; k < FIR_TAPS; k++) {
                int idx = baseIdx + k;
                if (idx < 0) {
                    idx = 0;
                } else if (idx > maxIdx) {
                    idx = maxIdx;
                }
                int s = idx * CHANNELS;
                float w = h[k];
                lSum += interleaved[s] * w;
                rSum += interleaved[s + 1] * w;
            }
            out[outOffset] = lSum;
            out[outOffset + 1] = rSum;
        }
    }

    static final class StreamingResampler {
        private final int inputRate;
        private final int outputRate;
        private final boolean identity;
        private final PolyphaseKernel kernel;
        private final float[] coeffScratch;
        private float[] samples = new float[CHANNELS * 4096];
        private int startFrame;
        private int bufferedFrames;
        private long bufferStartAbs; // absolute input frame index corresponding to `startFrame`
        private long totalInputFrames;
        private long nextOutputFrame;
        private boolean finished;

        StreamingResampler(int inputRate, int outputRate) {
            if (inputRate <= 0 || outputRate <= 0) {
                throw new IllegalArgumentException("Invalid sample rate");
            }
            this.inputRate = inputRate;
            this.outputRate = outputRate;
            this.identity = inputRate == outputRate;
            if (identity) {
                this.kernel = null;
                this.coeffScratch = null;
            } else {
                this.kernel = kernelFor(inputRate, outputRate);
                this.coeffScratch = new float[FIR_TAPS];
            }
        }

        void append(float[] interleaved) {
            if (finished || interleaved.length % CHANNELS != 0) {
                throw new IllegalStateException("Invalid resampler input");
            }
            int frames = interleaved.length / CHANNELS;
            if (frames == 0) {
                return;
            }
            ensureCapacity(bufferedFrames + frames);
            System.arraycopy(
                    interleaved, 0, samples, (startFrame + bufferedFrames) * CHANNELS,
                    interleaved.length);
            bufferedFrames += frames;
            totalInputFrames += frames;
        }

        float[] drain() {
            return drain(false);
        }

        float[] finish() {
            if (finished) {
                return new float[0];
            }
            finished = true;
            return drain(true);
        }

        private float[] drain(boolean endOfInput) {
            if (totalInputFrames == 0) {
                return new float[0];
            }
            long outputLimit;
            if (identity) {
                outputLimit = totalInputFrames;
            } else if (endOfInput) {
                outputLimit = Math.round((double) totalInputFrames * outputRate / inputRate);
            } else {
                long maxFloorPlus1 = totalInputFrames - FIR_HALF_TAPS;
                if (maxFloorPlus1 <= 0L) {
                    return new float[0];
                }
                outputLimit = ((maxFloorPlus1 * kernel.up - 1L) / kernel.down) + 1L;
            }
            int available = Math.toIntExact(Math.max(0L, outputLimit - nextOutputFrame));
            float[] output = new float[available * CHANNELS];
            if (available == 0) {
                return output;
            }
            if (identity) {
                for (int i = 0; i < available; i++) {
                    long abs = nextOutputFrame + i;
                    long rel = abs - bufferStartAbs;
                    if (rel < 0) {
                        rel = 0;
                    } else if (rel >= bufferedFrames) {
                        rel = bufferedFrames - 1;
                    }
                    int src = (startFrame + (int) rel) * CHANNELS;
                    output[i * CHANNELS] = samples[src];
                    output[i * CHANNELS + 1] = samples[src + 1];
                }
                nextOutputFrame += available;
                discardConsumed();
                return output;
            }
            long stepNum = kernel.down;
            long stepDen = kernel.up;
            int produced = 0;
            for (int i = 0; i < available; i++) {
                long m = nextOutputFrame;
                long num = m * stepNum;
                long floorPos = num / stepDen;
                long rem = num - floorPos * stepDen;
                if (!endOfInput && floorPos + FIR_HALF_TAPS >= totalInputFrames) {
                    break;
                }
                int centerRel = (int) (floorPos - bufferStartAbs);
                int baseRel = centerRel - (FIR_HALF_TAPS - 1);
                float[] h = kernel.getCoeffs(rem, coeffScratch);
                float lSum = 0f;
                float rSum = 0f;
                int lastBuf = bufferedFrames - 1;
                for (int k = 0; k < FIR_TAPS; k++) {
                    int relIdx = baseRel + k;
                    if (relIdx < 0) {
                        relIdx = 0;
                    } else if (relIdx > lastBuf) {
                        relIdx = lastBuf;
                    }
                    int s = (startFrame + relIdx) * CHANNELS;
                    float w = h[k];
                    lSum += samples[s] * w;
                    rSum += samples[s + 1] * w;
                }
                output[produced * CHANNELS] = lSum;
                output[produced * CHANNELS + 1] = rSum;
                produced++;
                nextOutputFrame++;
            }
            if (produced < available) {
                output = Arrays.copyOf(output, produced * CHANNELS);
            }
            discardConsumed();
            return output;
        }

        private void discardConsumed() {
            if (totalInputFrames == 0) {
                return;
            }
            long nextSourceFrame = identity
                    ? nextOutputFrame
                    : (nextOutputFrame * kernel.down) / kernel.up;
            // Retain FIR_HALF_TAPS history samples behind nextSourceFrame for anti-aliasing kernel.
            long keepFromAbs = Math.max(0L, nextSourceFrame - FIR_HALF_TAPS);
            int discardFrames = (int) Math.max(0L, Math.min(
                    bufferedFrames, keepFromAbs - bufferStartAbs));
            if (discardFrames == 0) {
                return;
            }
            bufferStartAbs += discardFrames;
            startFrame += discardFrames;
            bufferedFrames -= discardFrames;
            if (bufferedFrames == 0) {
                startFrame = 0;
            } else if (startFrame > samples.length / CHANNELS / 2) {
                System.arraycopy(
                        samples, startFrame * CHANNELS, samples, 0, bufferedFrames * CHANNELS);
                startFrame = 0;
            }
        }

        private void ensureCapacity(int requiredFrames) {
            int capacityFrames = samples.length / CHANNELS;
            if (startFrame + requiredFrames <= capacityFrames) {
                if (startFrame > capacityFrames / 2) {
                    System.arraycopy(
                            samples, startFrame * CHANNELS, samples, 0, bufferedFrames * CHANNELS);
                    startFrame = 0;
                }
                return;
            }
            int newCapacity = Math.max(requiredFrames, capacityFrames * 2);
            float[] replacement = new float[newCapacity * CHANNELS];
            System.arraycopy(
                    samples, startFrame * CHANNELS, replacement, 0, bufferedFrames * CHANNELS);
            samples = replacement;
            startFrame = 0;
        }
    }

    static final class FloatFrameQueue {
        private float[] samples = new float[CHANNELS * 8192];
        private int startFrame;
        private int sizeFrames;

        int sizeFrames() {
            return sizeFrames;
        }

        void append(float[] interleaved) {
            if (interleaved.length % CHANNELS != 0) {
                throw new IllegalArgumentException("Input is not stereo PCM");
            }
            int frames = interleaved.length / CHANNELS;
            if (frames == 0) {
                return;
            }
            ensureCapacity(sizeFrames + frames);
            System.arraycopy(
                    interleaved, 0, samples, (startFrame + sizeFrames) * CHANNELS,
                    interleaved.length);
            sizeFrames += frames;
        }

        /** Removes and returns exactly {@code frames} stereo frames from the head. */
        float[] pop(int frames) {
            if (frames < 0 || frames > sizeFrames) {
                throw new IllegalArgumentException("Requested frames are unavailable");
            }
            float[] result = new float[frames * CHANNELS];
            System.arraycopy(samples, startFrame * CHANNELS, result, 0, frames * CHANNELS);
            discard(frames);
            return result;
        }

        float[] copy(int frames) {
            if (frames < 0 || frames > sizeFrames) {
                throw new IllegalArgumentException("Requested frames are unavailable");
            }
            return Arrays.copyOfRange(
                    samples, startFrame * CHANNELS, (startFrame + frames) * CHANNELS);
        }

        float[] copyPadded(int frames) {
            if (frames < 0 || frames < sizeFrames) {
                throw new IllegalArgumentException("Invalid padded frame count");
            }
            float[] result = new float[frames * CHANNELS];
            int available = Math.min(frames, sizeFrames);
            System.arraycopy(samples, startFrame * CHANNELS, result, 0, available * CHANNELS);
            if (available == 0) {
                return result;
            }
            if (available == 1) {
                float left = result[0];
                float right = result[1];
                for (int frame = 1; frame < frames; frame++) {
                    result[frame * CHANNELS] = left;
                    result[frame * CHANNELS + 1] = right;
                }
                return result;
            }
            int period = 2 * (available - 1);
            for (int frame = available; frame < frames; frame++) {
                int phase = frame % period;
                int reflected = phase < available ? phase : period - phase;
                result[frame * CHANNELS] = result[reflected * CHANNELS];
                result[frame * CHANNELS + 1] = result[reflected * CHANNELS + 1];
            }
            return result;
        }

        void discard(int frames) {
            if (frames < 0 || frames > sizeFrames) {
                throw new IllegalArgumentException("Invalid discard count");
            }
            startFrame += frames;
            sizeFrames -= frames;
            if (sizeFrames == 0) {
                startFrame = 0;
            } else if (startFrame > samples.length / CHANNELS / 2) {
                System.arraycopy(
                        samples, startFrame * CHANNELS, samples, 0, sizeFrames * CHANNELS);
                startFrame = 0;
            }
        }

        void clear() {
            startFrame = 0;
            sizeFrames = 0;
        }

        private void ensureCapacity(int requiredFrames) {
            int capacityFrames = samples.length / CHANNELS;
            if (startFrame + requiredFrames <= capacityFrames) {
                return;
            }
            if (requiredFrames <= capacityFrames) {
                System.arraycopy(
                        samples, startFrame * CHANNELS, samples, 0, sizeFrames * CHANNELS);
                startFrame = 0;
                return;
            }
            float[] replacement =
                    new float[Math.max(requiredFrames, capacityFrames * 2) * CHANNELS];
            System.arraycopy(
                    samples, startFrame * CHANNELS, replacement, 0, sizeFrames * CHANNELS);
            samples = replacement;
            startFrame = 0;
        }
    }

    static float[] stftIdentityWola(float[] input) {
        if (input.length != ANALYSIS_SAMPLES * CHANNELS) {
            throw new IllegalArgumentException("Expected one MSS analysis block");
        }
        Scratch scratch = new Scratch();
        float[] accumulator = scratch.wolaAcc;
        float[] normalization = scratch.wolaNorm;
        Arrays.fill(accumulator, 0f);
        Arrays.fill(normalization, 0f);
        float[] fftTime = scratch.fftTime;
        float[] specRe = scratch.specRe;
        float[] specIm = scratch.specIm;
        float[] halfRe = scratch.halfRe;
        float[] halfIm = scratch.halfIm;
        for (int channel = 0; channel < CHANNELS; channel++) {
            for (int frame = 0; frame < FRAMES; frame++) {
                int start = frame * HOP;
                for (int i = 0; i < FFT_SIZE; i++) {
                    fftTime[i] = input[(start + i) * CHANNELS + channel] * WINDOW[i];
                }
                realFftForward(fftTime, specRe, specIm, halfRe, halfIm);
                specIm[0] = 0f;
                specIm[BINS - 1] = 0f;
                realFftInverse(specRe, specIm, fftTime, halfRe, halfIm);
                for (int i = 0; i < FFT_SIZE; i++) {
                    int sample = start + i;
                    float synthesis = SYNTHESIS[i];
                    accumulator[sample * CHANNELS + channel] += fftTime[i] * synthesis;
                    if (channel == 0) {
                        normalization[sample] += WINDOW[i] * synthesis;
                    }
                }
            }
        }
        for (int sample = 0; sample < ANALYSIS_SAMPLES; sample++) {
            float norm = normalization[sample];
            if (norm > 1e-12f) {
                accumulator[sample * CHANNELS] /= norm;
                accumulator[sample * CHANNELS + 1] /= norm;
            }
        }
        return accumulator;
    }

    /**
     * Forward real-to-complex FFT of {@code FFT_SIZE = 2048} real samples via a
     * {@code HALF_FFT = 1024}-point complex FFT + precomputed split twiddles.
     */
    static void realFftForward(
            float[] timeIn,
            float[] outRe,
            float[] outIm,
            float[] halfRe,
            float[] halfIm) {
        int half = HALF_FFT;
        for (int i = 0; i < half; i++) {
            halfRe[i] = timeIn[i * 2];
            halfIm[i] = timeIn[i * 2 + 1];
        }
        complexFft1024(halfRe, halfIm, false);

        float z0r = halfRe[0];
        float z0i = halfIm[0];
        outRe[0] = z0r + z0i;
        outIm[0] = 0f;
        outRe[half] = z0r - z0i;
        outIm[half] = 0f;

        int halfPairs = half >>> 1;
        for (int k = 1; k < halfPairs; k++) {
            int km = half - k;
            float ar = halfRe[k];
            float ai = halfIm[k];
            float br = halfRe[km];
            float bi = -halfIm[km]; // conj(Z[M-k])
            float eRe = 0.5f * (ar + br);
            float eIm = 0.5f * (ai + bi);
            float oRe = 0.5f * (ai - bi);
            float oIm = 0.5f * (br - ar);
            float c = SPLIT_COS[k];
            float s = SPLIT_SIN[k];
            // W_N^k = c + i*s (since SPLIT_SIN[k] = -sin(2pi*k/N) < 0 for forward).
            float tRe = c * oRe - s * oIm;
            float tIm = c * oIm + s * oRe;
            outRe[k] = eRe + tRe;
            outIm[k] = eIm + tIm;
            outRe[km] = eRe - tRe;
            outIm[km] = -(eIm - tIm);
        }
        // Self-paired middle bin k = HALF_FFT / 2.
        int mid = halfPairs;
        outRe[mid] = halfRe[mid];
        outIm[mid] = -halfIm[mid];
    }

    /**
     * Inverse complex-to-real FFT of {@code HALF_FFT + 1 = 1025} Hermitian bins into
     * {@code FFT_SIZE = 2048} real samples (normalized by {@code 1 / FFT_SIZE}).
     */
    static void realFftInverse(
            float[] inRe,
            float[] inIm,
            float[] timeOut,
            float[] halfRe,
            float[] halfIm) {
        int half = HALF_FFT;
        float dc = inRe[0];
        float nyquist = inRe[half];
        halfRe[0] = 0.5f * (dc + nyquist);
        halfIm[0] = 0.5f * (dc - nyquist);

        int halfPairs = half >>> 1;
        for (int k = 1; k < halfPairs; k++) {
            int km = half - k;
            float ar = inRe[k];
            float ai = inIm[k];
            float br = inRe[km];
            float bi = -inIm[km]; // conj(X[M-k])
            float eRe = 0.5f * (ar + br);
            float eIm = 0.5f * (ai + bi);
            float tRe = 0.5f * (ar - br);
            float tIm = 0.5f * (ai - bi);
            float c = SPLIT_COS[k];
            float s = -SPLIT_SIN[k]; // conj(W_N^k) = c + i*(-s_fwd)
            float oRe = c * tRe - s * tIm;
            float oIm = c * tIm + s * tRe;
            // Z[k] = E + i*O; Z[M-k] = conj(E - i*O).
            halfRe[k] = eRe - oIm;
            halfIm[k] = eIm + oRe;
            halfRe[km] = eRe + oIm;
            halfIm[km] = -(eIm - oRe);
        }
        int mid = halfPairs;
        halfRe[mid] = inRe[mid];
        halfIm[mid] = -inIm[mid];

        complexFft1024(halfRe, halfIm, true);

        for (int m = 0; m < half; m++) {
            timeOut[m * 2] = halfRe[m];
            timeOut[m * 2 + 1] = halfIm[m];
        }
    }

    /** Radix-2 complex FFT of fixed length HALF_FFT = 1024 using precomputed twiddles. */
    private static void complexFft1024(float[] re, float[] im, boolean inverse) {
        int n = HALF_FFT;
        for (int i = 0; i < n; i++) {
            int j = BIT_REV[i];
            if (i < j) {
                float tr = re[i];
                re[i] = re[j];
                re[j] = tr;
                float ti = im[i];
                im[i] = im[j];
                im[j] = ti;
            }
        }
        float sign = inverse ? -1f : 1f;
        for (int stage = 0; stage < STAGE_COUNT; stage++) {
            int halfLen = STAGE_HALF_LEN[stage];
            int offset = STAGE_OFFSET[stage];
            int len = halfLen << 1;
            for (int start = 0; start < n; start += len) {
                for (int off = 0; off < halfLen; off++) {
                    float wr = FFT_STAGE_COS[offset + off];
                    float wi = FFT_STAGE_SIN[offset + off] * sign;
                    int even = start + off;
                    int odd = even + halfLen;
                    float or = re[odd] * wr - im[odd] * wi;
                    float oi = re[odd] * wi + im[odd] * wr;
                    float er = re[even];
                    float ei = im[even];
                    re[even] = er + or;
                    im[even] = ei + oi;
                    re[odd] = er - or;
                    im[odd] = ei - oi;
                }
            }
        }
        if (inverse) {
            for (int i = 0; i < n; i++) {
                re[i] *= INV_HALF_FFT;
                im[i] *= INV_HALF_FFT;
            }
        }
    }

    static float clamp(float value) {
        if (!Float.isFinite(value)) {
            return 0f;
        }
        return Math.max(-1f, Math.min(1f, value));
    }
}
