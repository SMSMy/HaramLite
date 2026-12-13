package com.newtube.audioengine;

import android.content.Context;
import android.media.AudioFormat;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMuxer;
import android.os.Build;
import android.util.Log;

import androidx.annotation.Nullable;

import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.concurrent.CancellationException;

/**
 * Strips music from a downloaded audio or muxed video file into a standalone AAC M4A file using
 * Android's native {@link MediaExtractor}/{@link MediaCodec}/{@link MediaMuxer} and an isolated
 * {@link MssModelEngine.Session} on the NPU.
 */
public final class MssAudioFileCleaner {
    private static final String TAG = "MssOfflineCleaner";
    private static final long CODEC_TIMEOUT_US = 10_000L;
    private static final int ENCODER_MAX_INPUT_BYTES = 65_536;

    public interface ProgressListener {
        /**
         * Called periodically while cleaning audio.
         *
         * @return {@code false} to cancel immediately.
         */
        boolean onProgress(long processedUs, long totalUs);
    }

    private MssAudioFileCleaner() {
    }

    /**
     * Decodes the first {@code audio/*} track in {@code sourceFile}, removes music via MSS v0.23,
     * and encodes the result as AAC-LC into {@code outputM4aFile}.
     *
     * @return {@code true} if an audio track was cleaned and written to {@code outputM4aFile};
     *         {@code false} if {@code sourceFile} contains no audio track at all.
     * @throws CancellationException if {@code progressListener} requests cancellation
     */
    public static boolean removeMusic(Context context, File sourceFile, File outputM4aFile,
                                      @Nullable ProgressListener progressListener) throws Exception {
        MediaExtractor extractor = new MediaExtractor();
        MediaCodec decoder = null;
        AacEncoderSink encoderSink = null;
        boolean succeeded = false;

        try {
            extractor.setDataSource(sourceFile.getAbsolutePath());
            int audioTrackIndex = findAudioTrack(extractor);
            if (audioTrackIndex < 0) {
                return false;
            }
            extractor.selectTrack(audioTrackIndex);
            MediaFormat inputFormat = extractor.getTrackFormat(audioTrackIndex);
            String mime = inputFormat.getString(MediaFormat.KEY_MIME);
            if (mime == null) {
                throw new IOException("Audio track missing MIME type");
            }
            long containerDurationUs = inputFormat.containsKey(MediaFormat.KEY_DURATION)
                    ? inputFormat.getLong(MediaFormat.KEY_DURATION) : 0L;
            int containerBitrate = inputFormat.containsKey(MediaFormat.KEY_BIT_RATE)
                    ? inputFormat.getInteger(MediaFormat.KEY_BIT_RATE) : 0;
            int fallbackSampleRate = inputFormat.containsKey(MediaFormat.KEY_SAMPLE_RATE)
                    ? inputFormat.getInteger(MediaFormat.KEY_SAMPLE_RATE) : 44_100;
            int fallbackChannels = inputFormat.containsKey(MediaFormat.KEY_CHANNEL_COUNT)
                    ? inputFormat.getInteger(MediaFormat.KEY_CHANNEL_COUNT) : 2;
            long firstPtsUs = Math.max(0L, extractor.getSampleTime());

            MssModelEngine engine = MssModelEngine.instance();
            MssModelEngine.Session session = engine.openSession(context);

            decoder = MediaCodec.createDecoderByType(mime);
            decoder.configure(inputFormat, null, null, 0);
            decoder.start();

            int decodedSampleRate = fallbackSampleRate;
            int decodedChannels = fallbackChannels;
            int decodedPcmEncoding = AudioFormat.ENCODING_PCM_16BIT;
            MssOfflineStreamProcessor processor = null;
            boolean[] cancelled = {false};

            MssOfflineStreamProcessor.CancellationCheck cancelCheck = () -> {
                if (cancelled[0] || Thread.currentThread().isInterrupted()) {
                    cancelled[0] = true;
                    return true;
                }
                return false;
            };

            MediaCodec.BufferInfo decoderInfo = new MediaCodec.BufferInfo();
            boolean inputDone = false;
            boolean outputDone = false;
            long[] lastProgressUs = {-1L};

            while (!outputDone) {
                if (cancelCheck.isCancelled()) {
                    throw new CancellationException("MSS offline music removal cancelled");
                }

                if (!inputDone) {
                    int inIndex = decoder.dequeueInputBuffer(CODEC_TIMEOUT_US);
                    if (inIndex >= 0) {
                        ByteBuffer inBuffer = decoder.getInputBuffer(inIndex);
                        if (inBuffer == null) {
                            throw new IOException("Decoder returned null input buffer");
                        }
                        inBuffer.clear();
                        int sampleSize = extractor.readSampleData(inBuffer, 0);
                        if (sampleSize < 0) {
                            decoder.queueInputBuffer(inIndex, 0, 0, 0L,
                                    MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                            inputDone = true;
                        } else {
                            long ptsUs = extractor.getSampleTime();
                            decoder.queueInputBuffer(inIndex, 0, sampleSize, Math.max(0L, ptsUs), 0);
                            extractor.advance();
                        }
                    }
                }

                int outIndex = decoder.dequeueOutputBuffer(decoderInfo, CODEC_TIMEOUT_US);
                if (outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    MediaFormat outFormat = decoder.getOutputFormat();
                    if (outFormat.containsKey(MediaFormat.KEY_SAMPLE_RATE)) {
                        decodedSampleRate = outFormat.getInteger(MediaFormat.KEY_SAMPLE_RATE);
                    }
                    if (outFormat.containsKey(MediaFormat.KEY_CHANNEL_COUNT)) {
                        decodedChannels = outFormat.getInteger(MediaFormat.KEY_CHANNEL_COUNT);
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N
                            && outFormat.containsKey(MediaFormat.KEY_PCM_ENCODING)) {
                        decodedPcmEncoding = outFormat.getInteger(MediaFormat.KEY_PCM_ENCODING);
                    }
                    Log.i(TAG, "decoder_format rate=" + decodedSampleRate
                            + " channels=" + decodedChannels
                            + " encoding=" + decodedPcmEncoding);
                } else if (outIndex >= 0) {
                    boolean eos = (decoderInfo.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                    if (decoderInfo.size > 0
                            && (decoderInfo.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                        if (processor == null) {
                            int targetBitrate = resolveTargetBitrate(containerBitrate, decodedChannels);
                            encoderSink = new AacEncoderSink(outputM4aFile, decodedSampleRate,
                                    decodedChannels, targetBitrate, firstPtsUs);
                            final AacEncoderSink sinkRef = encoderSink;
                            final int rateRef = decodedSampleRate;
                            processor = new MssOfflineStreamProcessor(
                                    decodedSampleRate,
                                    decodedChannels,
                                    block -> engine.removeMusic(session, block),
                                    (pcm, sampleCount, totalEmittedFrames) -> {
                                        sinkRef.feedPcm16(pcm, sampleCount);
                                        if (progressListener != null) {
                                            long processedUs = (totalEmittedFrames * 1_000_000L) / rateRef;
                                            if (processedUs - lastProgressUs[0] >= 500_000L
                                                    || lastProgressUs[0] < 0) {
                                                lastProgressUs[0] = processedUs;
                                                if (!progressListener.onProgress(processedUs, containerDurationUs)) {
                                                    cancelled[0] = true;
                                                    throw new CancellationException("Cancelled by listener");
                                                }
                                            }
                                        }
                                    },
                                    cancelCheck);
                        }
                        ByteBuffer outBuffer = decoder.getOutputBuffer(outIndex);
                        if (outBuffer != null) {
                            short[] pcm = extractPcm16(outBuffer, decoderInfo.offset,
                                    decoderInfo.size, decodedPcmEncoding);
                            processor.processPcm16(pcm, pcm.length);
                        }
                    }
                    decoder.releaseOutputBuffer(outIndex, false);
                    if (eos) {
                        outputDone = true;
                    }
                }
            }

            if (processor == null || encoderSink == null) {
                return false;
            }
            processor.finish();
            encoderSink.finish();
            if (progressListener != null) {
                long finalUs = (processor.outputFramesEmitted() * 1_000_000L) / decodedSampleRate;
                progressListener.onProgress(finalUs, Math.max(containerDurationUs, finalUs));
            }
            succeeded = true;
            Log.i(TAG, "offline_clean_done frames=" + processor.outputFramesEmitted()
                    + " rate=" + decodedSampleRate + " channels=" + decodedChannels
                    + " outBytes=" + outputM4aFile.length());
            return true;
        } finally {
            if (decoder != null) {
                try {
                    decoder.stop();
                } catch (RuntimeException ignored) {
                }
                try {
                    decoder.release();
                } catch (RuntimeException ignored) {
                }
            }
            if (encoderSink != null) {
                encoderSink.close();
            }
            try {
                extractor.release();
            } catch (RuntimeException ignored) {
            }
            if (!succeeded && outputM4aFile.exists()) {
                //noinspection ResultOfMethodCallIgnored
                outputM4aFile.delete();
            }
        }
    }

    private static int findAudioTrack(MediaExtractor extractor) {
        for (int i = 0; i < extractor.getTrackCount(); i++) {
            MediaFormat format = extractor.getTrackFormat(i);
            String mime = format.getString(MediaFormat.KEY_MIME);
            if (mime != null && mime.startsWith("audio/")) {
                return i;
            }
        }
        return -1;
    }

    private static int resolveTargetBitrate(int containerBitrate, int channels) {
        if (channels == 1) {
            return containerBitrate > 0
                    ? Math.max(64_000, Math.min(128_000, containerBitrate))
                    : 96_000;
        }
        return containerBitrate > 0
                ? Math.max(96_000, Math.min(192_000, containerBitrate))
                : 128_000;
    }

    private static short[] extractPcm16(ByteBuffer buffer, int offset, int size, int pcmEncoding)
            throws IOException {
        ByteBuffer slice = buffer.duplicate();
        slice.position(offset);
        slice.limit(offset + size);
        slice.order(ByteOrder.LITTLE_ENDIAN);
        if (pcmEncoding == AudioFormat.ENCODING_PCM_FLOAT) {
            int count = size / Float.BYTES;
            short[] pcm = new short[count];
            for (int i = 0; i < count; i++) {
                float value = Math.max(-1f, Math.min(1f, slice.getFloat()));
                pcm[i] = (short) Math.round(value * 32767f);
            }
            return pcm;
        }
        if (pcmEncoding != AudioFormat.ENCODING_PCM_16BIT) {
            throw new IOException("Unsupported decoded PCM encoding: " + pcmEncoding);
        }
        int count = size / Short.BYTES;
        short[] pcm = new short[count];
        slice.asShortBuffer().get(pcm);
        return pcm;
    }

    private static final class AacEncoderSink {
        private final MediaCodec encoder;
        private final MediaMuxer muxer;
        private final MediaCodec.BufferInfo outputInfo = new MediaCodec.BufferInfo();
        private final int sampleRate;
        private final int channels;
        private final long basePtsUs;
        private long encodedFrames;
        private int muxerTrack = -1;
        private boolean muxerStarted;
        private long lastMuxedPtsUs = -1L;

        AacEncoderSink(File outputFile, int sampleRate, int channels, int bitrate, long basePtsUs)
                throws IOException {
            this.sampleRate = sampleRate;
            this.channels = channels;
            this.basePtsUs = basePtsUs;

            MediaFormat format = MediaFormat.createAudioFormat(
                    MediaFormat.MIMETYPE_AUDIO_AAC, sampleRate, channels);
            format.setInteger(MediaFormat.KEY_AAC_PROFILE,
                    MediaCodecInfo.CodecProfileLevel.AACObjectLC);
            format.setInteger(MediaFormat.KEY_BIT_RATE, bitrate);
            format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, ENCODER_MAX_INPUT_BYTES);

            MediaCodec createdEncoder = null;
            MediaMuxer createdMuxer = null;
            try {
                createdEncoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC);
                createdEncoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                createdEncoder.start();
                createdMuxer = new MediaMuxer(outputFile.getAbsolutePath(),
                        MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            } catch (IOException | RuntimeException failure) {
                if (createdEncoder != null) {
                    try {
                        createdEncoder.release();
                    } catch (RuntimeException ignored) {
                    }
                }
                if (createdMuxer != null) {
                    try {
                        createdMuxer.release();
                    } catch (RuntimeException ignored) {
                    }
                }
                throw failure instanceof IOException
                        ? (IOException) failure : new IOException("Failed to initialize AAC encoder", failure);
            }
            this.encoder = createdEncoder;
            this.muxer = createdMuxer;
        }

        void feedPcm16(short[] pcm, int sampleCount) throws IOException {
            int offset = 0;
            while (offset < sampleCount) {
                drain(false);
                int inIndex = encoder.dequeueInputBuffer(CODEC_TIMEOUT_US);
                if (inIndex < 0) {
                    continue;
                }
                ByteBuffer inBuffer = encoder.getInputBuffer(inIndex);
                if (inBuffer == null) {
                    throw new IOException("AAC encoder returned null input buffer");
                }
                inBuffer.clear();
                int maxSamples = (inBuffer.capacity() / Short.BYTES / channels) * channels;
                int count = Math.min(sampleCount - offset, maxSamples);
                inBuffer.order(ByteOrder.LITTLE_ENDIAN);
                inBuffer.asShortBuffer().put(pcm, offset, count);
                int bytes = count * Short.BYTES;
                long ptsUs = basePtsUs + (encodedFrames * 1_000_000L) / sampleRate;
                encoder.queueInputBuffer(inIndex, 0, bytes, ptsUs, 0);
                offset += count;
                encodedFrames += count / channels;
                drain(false);
            }
        }

        void finish() throws IOException {
            while (true) {
                drain(false);
                int inIndex = encoder.dequeueInputBuffer(CODEC_TIMEOUT_US);
                if (inIndex >= 0) {
                    long ptsUs = basePtsUs + (encodedFrames * 1_000_000L) / sampleRate;
                    encoder.queueInputBuffer(inIndex, 0, 0, ptsUs,
                            MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                    break;
                }
            }
            drain(true);
            if (muxerStarted) {
                muxer.stop();
                muxerStarted = false;
            }
        }

        private void drain(boolean untilEos) throws IOException {
            int tryAgainCount = 0;
            while (true) {
                int outIndex = encoder.dequeueOutputBuffer(outputInfo,
                        untilEos ? CODEC_TIMEOUT_US : 0L);
                if (outIndex == MediaCodec.INFO_TRY_AGAIN_LATER) {
                    if (!untilEos) {
                        return;
                    }
                    if (++tryAgainCount > 500) { // >5s without any frame after EOS
                        throw new IOException("AAC encoder timed out waiting for EOS");
                    }
                } else if (outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    tryAgainCount = 0;
                    if (muxerStarted) {
                        throw new IOException("AAC encoder output format changed twice");
                    }
                    muxerTrack = muxer.addTrack(encoder.getOutputFormat());
                    muxer.start();
                    muxerStarted = true;
                } else if (outIndex >= 0) {
                    tryAgainCount = 0;
                    boolean eos = (outputInfo.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                    boolean codecConfig = (outputInfo.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                    if (!codecConfig && outputInfo.size > 0) {
                        if (!muxerStarted) {
                            throw new IOException("AAC encoder emitted data before format");
                        }
                        ByteBuffer encoded = encoder.getOutputBuffer(outIndex);
                        if (encoded != null) {
                            encoded.position(outputInfo.offset);
                            encoded.limit(outputInfo.offset + outputInfo.size);
                            if (lastMuxedPtsUs >= 0 && outputInfo.presentationTimeUs < lastMuxedPtsUs) {
                                outputInfo.presentationTimeUs = lastMuxedPtsUs;
                            }
                            lastMuxedPtsUs = outputInfo.presentationTimeUs;
                            muxer.writeSampleData(muxerTrack, encoded, outputInfo);
                        }
                    }
                    encoder.releaseOutputBuffer(outIndex, false);
                    if (eos) {
                        return;
                    }
                }
            }
        }

        void close() {
            try {
                encoder.stop();
            } catch (RuntimeException ignored) {
            }
            try {
                encoder.release();
            } catch (RuntimeException ignored) {
            }
            if (muxerStarted) {
                try {
                    muxer.stop();
                } catch (RuntimeException ignored) {
                }
                muxerStarted = false;
            }
            try {
                muxer.release();
            } catch (RuntimeException ignored) {
            }
        }
    }
}
