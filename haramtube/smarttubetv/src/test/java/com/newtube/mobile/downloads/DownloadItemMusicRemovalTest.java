package com.newtube.mobile.downloads;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.app.Application;

import com.newtube.audioengine.MssAudioPreferences;

import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.ConscryptMode;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28, manifest = Config.NONE, application = Application.class)
@ConscryptMode(ConscryptMode.Mode.OFF)
public class DownloadItemMusicRemovalTest {

    @Test
    public void downloadItemPersistsMusicRemovalFlags() throws Exception {
        DownloadItem original = new DownloadItem(
                "id-1", "vid-1", "Lecture", "Channel", null,
                DownloadOption.KIND_VIDEO, "1080p", "137", "140", 123456L);
        original.removeMusic = true;
        original.musicRemoved = true;

        JSONObject json = original.toJson();
        DownloadItem restored = DownloadItem.fromJson(json);

        assertTrue(restored.removeMusic);
        assertTrue(restored.musicRemoved);
    }

    @Test
    public void legacyDownloadJsonDefaultsMusicRemovalFlagsToFalse() throws Exception {
        JSONObject legacy = new JSONObject();
        legacy.put("id", "id-old");
        legacy.put("videoId", "vid-old");
        legacy.put("title", "Old video");

        DownloadItem restored = DownloadItem.fromJson(legacy);

        assertFalse(restored.removeMusic);
        assertFalse(restored.musicRemoved);
    }

    @Test
    public void removeMusicFromDownloadsDefaultsToEnabledAndPersistsChanges() {
        Application app = RuntimeEnvironment.getApplication();
        assertTrue(MssAudioPreferences.isRemoveMusicFromDownloadsEnabled(app));

        MssAudioPreferences.setRemoveMusicFromDownloadsEnabled(app, false);
        assertFalse(MssAudioPreferences.isRemoveMusicFromDownloadsEnabled(app));

        MssAudioPreferences.setRemoveMusicFromDownloadsEnabled(app, true);
        assertTrue(MssAudioPreferences.isRemoveMusicFromDownloadsEnabled(app));
    }
}
