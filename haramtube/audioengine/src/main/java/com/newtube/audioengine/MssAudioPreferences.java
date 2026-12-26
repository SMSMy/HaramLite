package com.newtube.audioengine;

import android.content.Context;
import android.content.SharedPreferences;

import androidx.annotation.Nullable;

import java.util.Locale;

/** Persistent settings shared by the player and its settings page. */
public final class MssAudioPreferences {
    private static final String PREFERENCES = "mss_audio";
    private static final String AUTO_START = "auto_start";
    private static final String REMOVE_MUSIC_DOWNLOADS = "remove_music_downloads";
    private static final String ENTRY_PROMPT_DECLINED = "entry_prompt_declined";
    private static final String HTP_UNSUPPORTED = "htp_unsupported";

    private MssAudioPreferences() {
    }

    /** Enabled by default so music removal activates automatically whenever the engine is ready. */
    public static boolean isAutoStartEnabled(Context context) {
        return preferences(context).getBoolean(AUTO_START, true);
    }

    public static void setAutoStartEnabled(Context context, boolean enabled) {
        preferences(context).edit().putBoolean(AUTO_START, enabled).apply();
    }

    /** Enabled by default so downloaded videos/audio strip music whenever the engine is ready. */
    public static boolean isRemoveMusicFromDownloadsEnabled(Context context) {
        return preferences(context).getBoolean(REMOVE_MUSIC_DOWNLOADS, true);
    }

    public static void setRemoveMusicFromDownloadsEnabled(Context context, boolean enabled) {
        preferences(context).edit().putBoolean(REMOVE_MUSIC_DOWNLOADS, enabled).apply();
    }

    /** True after the user declines the entry setup prompt so we stop nagging on subsequent launches. */
    public static boolean isEntryPromptDeclined(Context context) {
        return preferences(context).getBoolean(ENTRY_PROMPT_DECLINED, false);
    }

    public static void setEntryPromptDeclined(Context context, boolean declined) {
        preferences(context).edit().putBoolean(ENTRY_PROMPT_DECLINED, declined).apply();
    }

    /** True once Qualcomm HTP initialization fails due to missing hardware/runtime support. */
    public static boolean isHtpUnsupported(Context context) {
        return preferences(context).getBoolean(HTP_UNSUPPORTED, false);
    }

    public static void setHtpUnsupported(Context context, boolean unsupported) {
        preferences(context).edit().putBoolean(HTP_UNSUPPORTED, unsupported).apply();
    }

    /**
     * Returns {@code true} when an initialization failure indicates this device lacks Qualcomm HTP
     * hardware/runtime support rather than a transient error.
     */
    public static boolean isHtpUnsupportedError(@Nullable String error) {
        if (error == null) {
            return false;
        }
        String normalized = error.toLowerCase(Locale.US);
        return normalized.contains("htp delegate is unavailable")
                || normalized.contains("htp skeleton libraries are unavailable")
                || normalized.contains("qnn_delegate_jni")
                || (normalized.contains("htp") && (normalized.contains("unavailable")
                        || normalized.contains("unsupported")
                        || normalized.contains("not supported")));
    }

    private static SharedPreferences preferences(Context context) {
        return context.getApplicationContext().getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
    }
}
