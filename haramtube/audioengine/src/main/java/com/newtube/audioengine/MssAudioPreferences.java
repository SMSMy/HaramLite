package com.newtube.audioengine;

import android.content.Context;
import android.content.SharedPreferences;

/** Persistent settings shared by the player and its settings page. */
public final class MssAudioPreferences {
    private static final String PREFERENCES = "mss_audio";
    private static final String AUTO_START = "auto_start";
    private static final String REMOVE_MUSIC_DOWNLOADS = "remove_music_downloads";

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

    private static SharedPreferences preferences(Context context) {
        return context.getApplicationContext().getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
    }
}
