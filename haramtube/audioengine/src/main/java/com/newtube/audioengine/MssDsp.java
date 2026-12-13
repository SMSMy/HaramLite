package com.newtube.audioengine;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.Arrays;

/** MSS v0.23's fixed 32 kHz stereo STFT and overlap-add path. */
final class MssDsp {
    static final int FFT_SIZE = 2048;
    static final int HOP = 1024;
    static final int FRAMES = 62;
    static final int BINS = FFT_SIZE / 2 + 1;
    static final int CHUNK_SAMPLES = FRAMES * HOP;
    static final int ANALYSIS_SAMPLES = CHUNK_SAMPLES + HOP;
    static final int CHANNELS = 2;
    static final int COMPLEX = 2;
    static final int MODEL_STEMS = 4;
    private static final float[] WINDOW = new float[FFT_SIZE];
    private static final float[] SYNTHESIS = new float[FFT_SIZE];

    static {
        for (int i = 0; i < FFT_SIZE; i++) {
            WINDOW[i] = (float) (0.54 - 0.46 * Math.cos(2.0 * Math.PI * i / FFT_SIZE));
        }
        for (int i = 0; i < FFT_SIZE; i++) {
            float paired = WINDOW[i] * WINDOW[i] + WINDOW[(i + FFT_SIZE / 2) % FFT_SIZE]
                    * WINDOW[(i + FFT_SIZE / 2) % FFT_SIZE];
            SYNTHESIS[i] = WINDOW[i] / paired;
        }
    }

    private MssDsp() {
    }

    static void writeInputSpectrum(float[] interleavedPcm, ByteBuffer input) {
        if (interleavedPcm.length != ANALYSIS_SAMPLES * CHANNELS) {
            throw new IllegalArgumentException("Expected one MSS analysis block");
        }
        input.order(ByteOrder.nativeOrder());
        input.clear();
        float[] real = new float[FFT_SIZE];
        float[] imaginary = new float[FFT_SIZE];
        for (int channel = 0; channel < CHANNELS; channel++) {
            for (int frame = 0; frame < FRAMES; frame++) {
                int start = frame * HOP;
                for (int i = 0; i < FFT_SIZE; i++) {
                    real[i] = interleavedPcm[(start + i) * CHANNELS + channel] * WINDOW[i];
                    imaginary[i] = 0f;
                }
                fft(real, imaginary, false);
                for (int bin = 0; bin < BINS; bin++) {
                    input.putFloat(real[bin]);
                    input.putFloat(imaginary[bin]);
                }
            }
        }
        input.rewind();
    }

    static float[] reconstructMusic(ByteBuffer output, float[] overlap, float[] overlapNorm) {
        int expectedBytes = MODEL_STEMS * CHANNELS * FRAMES * BINS * COMPLEX * Float.BYTES;
        if (output.capacity() < expectedBytes) {
            throw new IllegalArgumentException("MSS output tensor is smaller than expected");
        }
        if (overlap.length != HOP * CHANNELS || overlapNorm.length != HOP) {
            throw new IllegalArgumentException("Invalid WOLA overlap state");
        }

        float[] accumulator = new float[ANALYSIS_SAMPLES * CHANNELS];
        float[] normalization = new float[ANALYSIS_SAMPLES];
        for (int i = 0; i < HOP; i++) {
            normalization[i] = overlapNorm[i];
            for (int channel = 0; channel < CHANNELS; channel++) {
                accumulator[i * CHANNELS + channel] = overlap[i * CHANNELS + channel];
            }
        }

        ByteBuffer data = output.duplicate().order(ByteOrder.nativeOrder());
        data.clear();
        int musicOffset = 2 * CHANNELS * FRAMES * BINS * COMPLEX;
        float[] real = new float[FFT_SIZE];
        float[] imaginary = new float[FFT_SIZE];
        for (int channel = 0; channel < CHANNELS; channel++) {
            for (int frame = 0; frame < FRAMES; frame++) {
                int frameStart = frame * HOP;
                for (int bin = 0; bin < BINS; bin++) {
                    int index = musicOffset
                            + (((channel * FRAMES + frame) * BINS + bin) * COMPLEX);
                    float packedReal = data.getFloat(index * Float.BYTES);
                    float packedImaginary = data.getFloat((index + 1) * Float.BYTES);
                    float magnitude = (float) Math.hypot(packedReal, packedImaginary);
                    float scale = magnitude > 1e-20f
                            ? (float) Math.pow(magnitude, (1.0 / 0.3) - 1.0) : 0f;
                    real[bin] = packedReal * scale;
                    imaginary[bin] = packedImaginary * scale;
                }
                for (int bin = BINS; bin < FFT_SIZE; bin++) {
                    real[bin] = real[FFT_SIZE - bin];
                    imaginary[bin] = -imaginary[FFT_SIZE - bin];
                }
                fft(real, imaginary, true);
                for (int i = 0; i < FFT_SIZE; i++) {
                    int sample = frameStart + i;
                    float synthesis = SYNTHESIS[i];
                    accumulator[sample * CHANNELS + channel] += real[i] * synthesis;
                    if (channel == 0) {
                        normalization[sample] += WINDOW[i] * synthesis;
                    }
                }
            }
        }

        float[] music = new float[CHUNK_SAMPLES * CHANNELS];
        for (int sample = 0; sample < CHUNK_SAMPLES; sample++) {
            float norm = normalization[sample];
            for (int channel = 0; channel < CHANNELS; channel++) {
                music[sample * CHANNELS + channel] = norm > 1e-12f
                        ? accumulator[sample * CHANNELS + channel] / norm : 0f;
            }
        }
        for (int i = 0; i < HOP; i++) {
            int sample = CHUNK_SAMPLES + i;
            overlapNorm[i] = normalization[sample];
            for (int channel = 0; channel < CHANNELS; channel++) {
                overlap[i * CHANNELS + channel] = accumulator[sample * CHANNELS + channel];
            }
        }
        return music;
    }

    static float[] mixMinusMusic(float[] mixture, float[] music, int frames) {
        if (mixture.length < frames * CHANNELS || music.length < frames * CHANNELS) {
            throw new IllegalArgumentException("Not enough samples for MSS subtraction");
        }
        float[] result = new float[frames * CHANNELS];
        for (int i = 0; i < result.length; i++) {
            result[i] = clamp(mixture[i] - music[i]);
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
        for (int frame = 0; frame < outputFrames; frame++) {
            double sourcePosition = (double) frame * inputRate / outputRate;
            int first = Math.min((int) sourcePosition, inputFrames - 1);
            int second = Math.min(first + 1, inputFrames - 1);
            float fraction = (float) (sourcePosition - first);
            for (int channel = 0; channel < CHANNELS; channel++) {
                float a = interleaved[first * CHANNELS + channel];
                float b = interleaved[second * CHANNELS + channel];
                output[frame * CHANNELS + channel] = a + (b - a) * fraction;
            }
        }
        return output;
    }

    static final class StreamingResampler {
            private final int inputRate;
            private final int outputRate;
            private float[] samples = new float[CHANNELS * 4096];
            private int startFrame;
            private int bufferedFrames;
            private long totalInputFrames;
            private long nextOutputFrame;
            private boolean finished;

            StreamingResampler(int inputRate, int outputRate) {
                if (inputRate <= 0 || outputRate <= 0) {
                    throw new IllegalArgumentException("Invalid sample rate");
                }
                this.inputRate = inputRate;
                this.outputRate = outputRate;
            }

            void append(float[] interleaved) {
                if (finished || interleaved.length % CHANNELS != 0) {
                    throw new IllegalStateException("Invalid resampler input");
                }
                int frames = interleaved.length / CHANNELS;
                ensureCapacity(bufferedFrames + frames);
                System.arraycopy(interleaved, 0, samples, (startFrame + bufferedFrames) * CHANNELS,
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
                long outputLimit = endOfInput
                        ? Math.round((double) totalInputFrames * outputRate / inputRate)
                        : Long.MAX_VALUE;
                int available = 0;
                long cursor = nextOutputFrame;
                while (cursor < outputLimit) {
                    double sourcePosition = (double) cursor * inputRate / outputRate;
                    long firstFrame = (long) sourcePosition;
                    if (!endOfInput && firstFrame + 1 >= totalInputFrames) {
                        break;
                    }
                    available++;
                    cursor++;
                }
                float[] output = new float[available * CHANNELS];
                for (int i = 0; i < available; i++) {
                    double sourcePosition = (double) nextOutputFrame * inputRate / outputRate;
                    long firstAbsolute = (long) sourcePosition;
                    long secondAbsolute = Math.min(firstAbsolute + 1, totalInputFrames - 1);
                    int first = Math.toIntExact(firstAbsolute - totalInputFrames + bufferedFrames);
                    int second = Math.toIntExact(secondAbsolute - totalInputFrames + bufferedFrames);
                    float fraction = (float) (sourcePosition - firstAbsolute);
                    for (int channel = 0; channel < CHANNELS; channel++) {
                        float a = samples[(startFrame + first) * CHANNELS + channel];
                        float b = samples[(startFrame + second) * CHANNELS + channel];
                        output[i * CHANNELS + channel] = a + (b - a) * fraction;
                    }
                    nextOutputFrame++;
                }
                discardConsumed();
                return output;
            }

            private void discardConsumed() {
                long nextSourceFrame = (long) ((double) nextOutputFrame * inputRate / outputRate);
                int discardFrames = (int) Math.max(0,
                        Math.min(bufferedFrames, nextSourceFrame - totalInputFrames + bufferedFrames - 1));
                if (discardFrames == 0) {
                    return;
                }
                startFrame += discardFrames;
                bufferedFrames -= discardFrames;
                if (bufferedFrames == 0) {
                    startFrame = 0;
                } else if (startFrame > samples.length / CHANNELS / 2) {
                    System.arraycopy(samples, startFrame * CHANNELS, samples, 0,
                            bufferedFrames * CHANNELS);
                    startFrame = 0;
                }
            }

            private void ensureCapacity(int requiredFrames) {
                if (startFrame + requiredFrames <= samples.length / CHANNELS) {
                    if (startFrame > samples.length / CHANNELS / 2) {
                        System.arraycopy(samples, startFrame * CHANNELS, samples, 0,
                                bufferedFrames * CHANNELS);
                        startFrame = 0;
                    }
                    return;
                }
                int capacityFrames = samples.length / CHANNELS;
                int newCapacity = Math.max(requiredFrames, capacityFrames * 2);
                float[] replacement = new float[newCapacity * CHANNELS];
                System.arraycopy(samples, startFrame * CHANNELS, replacement, 0,
                        bufferedFrames * CHANNELS);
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
                ensureCapacity(sizeFrames + frames);
                System.arraycopy(interleaved, 0, samples, (startFrame + sizeFrames) * CHANNELS,
                        interleaved.length);
                sizeFrames += frames;
            }

            float[] copy(int frames) {
                if (frames < 0 || frames > sizeFrames) {
                    throw new IllegalArgumentException("Requested frames are unavailable");
                }
                return Arrays.copyOfRange(samples, startFrame * CHANNELS,
                        (startFrame + frames) * CHANNELS);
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
                int reflectionLength = Math.max(available - 1, 1);
                for (int frame = available; frame < frames; frame++) {
                    int reflected = available - 1 - ((frame - available) % reflectionLength);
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
                    System.arraycopy(samples, startFrame * CHANNELS, samples, 0,
                            sizeFrames * CHANNELS);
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
                    System.arraycopy(samples, startFrame * CHANNELS, samples, 0,
                            sizeFrames * CHANNELS);
                    startFrame = 0;
                    return;
                }
                float[] replacement = new float[Math.max(requiredFrames, capacityFrames * 2) * CHANNELS];
                System.arraycopy(samples, startFrame * CHANNELS, replacement, 0,
                        sizeFrames * CHANNELS);
                samples = replacement;
                startFrame = 0;
            }
    }

    static float[] stftIdentityWola(float[] input) {
        if (input.length != ANALYSIS_SAMPLES * CHANNELS) {
            throw new IllegalArgumentException("Expected one MSS analysis block");
        }
        float[] accumulator = new float[input.length];
        float[] normalization = new float[ANALYSIS_SAMPLES];
        float[] real = new float[FFT_SIZE];
        float[] imaginary = new float[FFT_SIZE];
        for (int channel = 0; channel < CHANNELS; channel++) {
            for (int frame = 0; frame < FRAMES; frame++) {
                int start = frame * HOP;
                for (int i = 0; i < FFT_SIZE; i++) {
                    real[i] = input[(start + i) * CHANNELS + channel] * WINDOW[i];
                    imaginary[i] = 0f;
                }
                fft(real, imaginary, false);
                fft(real, imaginary, true);
                for (int i = 0; i < FFT_SIZE; i++) {
                    int sample = start + i;
                    float synthesis = SYNTHESIS[i];
                    accumulator[sample * CHANNELS + channel] += real[i] * synthesis;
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

    private static float clamp(float value) {
        return Math.max(-1f, Math.min(1f, value));
    }

    private static void fft(float[] real, float[] imaginary, boolean inverse) {
        int n = real.length;
        for (int i = 1, j = 0; i < n; i++) {
            int bit = n >> 1;
            for (; (j & bit) != 0; bit >>= 1) {
                j ^= bit;
            }
            j ^= bit;
            if (i < j) {
                float value = real[i];
                real[i] = real[j];
                real[j] = value;
                value = imaginary[i];
                imaginary[i] = imaginary[j];
                imaginary[j] = value;
            }
        }

        for (int length = 2; length <= n; length <<= 1) {
            double angle = 2.0 * Math.PI / length * (inverse ? 1 : -1);
            float stepReal = (float) Math.cos(angle);
            float stepImaginary = (float) Math.sin(angle);
            for (int start = 0; start < n; start += length) {
                float twiddleReal = 1f;
                float twiddleImaginary = 0f;
                for (int offset = 0; offset < length / 2; offset++) {
                    int even = start + offset;
                    int odd = even + length / 2;
                    float oddReal = real[odd] * twiddleReal - imaginary[odd] * twiddleImaginary;
                    float oddImaginary = real[odd] * twiddleImaginary + imaginary[odd] * twiddleReal;
                    float evenReal = real[even];
                    float evenImaginary = imaginary[even];
                    real[even] = evenReal + oddReal;
                    imaginary[even] = evenImaginary + oddImaginary;
                    real[odd] = evenReal - oddReal;
                    imaginary[odd] = evenImaginary - oddImaginary;
                    float nextReal = twiddleReal * stepReal - twiddleImaginary * stepImaginary;
                    twiddleImaginary = twiddleReal * stepImaginary + twiddleImaginary * stepReal;
                    twiddleReal = nextReal;
                }
            }
        }
        if (inverse) {
            for (int i = 0; i < n; i++) {
                real[i] /= n;
                imaginary[i] /= n;
            }
        }
    }
}
