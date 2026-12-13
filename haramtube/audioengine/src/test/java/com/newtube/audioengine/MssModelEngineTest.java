package com.newtube.audioengine;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.Properties;
import java.util.concurrent.atomic.AtomicInteger;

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
}
