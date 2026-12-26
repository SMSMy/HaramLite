package com.newtube.audioengine;

import android.app.Application;
import android.os.Build;

import androidx.annotation.Nullable;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

/**
 * API 24+ process identity helper for guarding isolated helper processes such as {@code :audio_init}.
 */
public final class MssProcessGuard {
    public static final String ISOLATED_PROCESS_SUFFIX = ":audio_init";

    private MssProcessGuard() {
    }

    /** Returns {@code true} when {@code processName} refers to the isolated {@code :audio_init} process. */
    public static boolean isIsolatedHelperProcessName(@Nullable String processName) {
        return processName != null && processName.endsWith(ISOLATED_PROCESS_SUFFIX);
    }

    /**
     * Resolves the current Android process name on API 24+. Uses {@link Application#getProcessName()}
     * on API 28+ and falls back to {@code /proc/self/cmdline} on API 24-27.
     */
    @Nullable
    public static String resolveProcessName() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            return Application.getProcessName();
        }
        return readProcessNameFromCmdline(new File("/proc/self/cmdline"));
    }

    /** Returns {@code true} when the current process is the isolated {@code :audio_init} helper. */
    public static boolean isIsolatedHelperProcess() {
        return isIsolatedHelperProcessName(resolveProcessName());
    }

    @Nullable
    static String readProcessNameFromCmdline(File cmdlineFile) {
        try (FileInputStream in = new FileInputStream(cmdlineFile)) {
            byte[] buffer = new byte[512];
            int total = 0;
            int read;
            while (total < buffer.length
                    && (read = in.read(buffer, total, buffer.length - total)) != -1) {
                total += read;
                for (int i = total - read; i < total; i++) {
                    if (buffer[i] == 0) {
                        String name = new String(buffer, 0, i, StandardCharsets.UTF_8).trim();
                        return name.isEmpty() ? null : name;
                    }
                }
            }
            if (total <= 0) {
                return null;
            }
            String name = new String(buffer, 0, total, StandardCharsets.UTF_8).trim();
            return name.isEmpty() ? null : name;
        } catch (IOException ignored) {
            return null;
        }
    }
}
