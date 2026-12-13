package com.newtube.mobile.ui.playback;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.app.Application;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.ConscryptMode;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28, manifest = Config.NONE, application = Application.class)
@ConscryptMode(ConscryptMode.Mode.OFF)
public class MusicRemovalSliderViewTest {

    @Test
    public void computeDragProgressMapsRightOnAndLeftOffAndClamps() {
        assertEquals(0.5f, MusicRemovalSliderView.computeDragProgress(0f, 12f, 24f), 0.0001f);
        assertEquals(1f, MusicRemovalSliderView.computeDragProgress(0f, 24f, 24f), 0.0001f);
        assertEquals(1f, MusicRemovalSliderView.computeDragProgress(0f, 80f, 24f), 0.0001f);
        assertEquals(0f, MusicRemovalSliderView.computeDragProgress(1f, -24f, 24f), 0.0001f);
        assertEquals(0f, MusicRemovalSliderView.computeDragProgress(1f, -90f, 24f), 0.0001f);
        assertEquals(0f, MusicRemovalSliderView.computeDragProgress(0.2f, 10f, 0f), 0.0001f);
        assertEquals(1f, MusicRemovalSliderView.computeDragProgress(0.8f, -10f, 0f), 0.0001f);
    }

    @Test
    @Config(qualifiers = "ar-rSA-ldrtl")
    public void staysPhysicallyLtrInArabicRtl() {
        MusicRemovalSliderView slider = new MusicRemovalSliderView(RuntimeEnvironment.getApplication());
        assertEquals(View.LAYOUT_DIRECTION_LTR, slider.getLayoutDirection());
    }

    @Test
    public void tapAndHorizontalSlideToggleRightOnAndLeftOff() {
        MusicRemovalSliderView slider = new MusicRemovalSliderView(RuntimeEnvironment.getApplication());
        slider.measure(View.MeasureSpec.makeMeasureSpec(58, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(48, View.MeasureSpec.EXACTLY));
        slider.layout(0, 0, 58, 48);

        List<Boolean> toggles = new ArrayList<>();
        int[] interactions = {0};
        slider.setListener(new MusicRemovalSliderView.Listener() {
            @Override
            public void onInteraction() {
                interactions[0]++;
            }

            @Override
            public void onToggleRequested(boolean enabled) {
                toggles.add(enabled);
            }
        });

        assertFalse(slider.isChecked());

        // Drag right -> ON
        long now = SystemClock.uptimeMillis();
        slider.onTouchEvent(MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 12f, 24f, 0));
        slider.onTouchEvent(MotionEvent.obtain(now, now + 10, MotionEvent.ACTION_MOVE, 46f, 24f, 0));
        slider.onTouchEvent(MotionEvent.obtain(now, now + 20, MotionEvent.ACTION_UP, 46f, 24f, 0));
        assertTrue(slider.isChecked());
        assertEquals(Collections.singletonList(true), toggles);

        // Drag left -> OFF
        now += 100;
        slider.onTouchEvent(MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 46f, 24f, 0));
        slider.onTouchEvent(MotionEvent.obtain(now, now + 10, MotionEvent.ACTION_MOVE, 10f, 24f, 0));
        slider.onTouchEvent(MotionEvent.obtain(now, now + 20, MotionEvent.ACTION_UP, 10f, 24f, 0));
        assertFalse(slider.isChecked());
        assertEquals(Arrays.asList(true, false), toggles);

        // Tap -> toggles ON
        now += 100;
        slider.onTouchEvent(MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 29f, 24f, 0));
        slider.onTouchEvent(MotionEvent.obtain(now, now + 10, MotionEvent.ACTION_UP, 29f, 24f, 0));
        assertTrue(slider.isChecked());
        assertEquals(Arrays.asList(true, false, true), toggles);
        assertEquals(3, interactions[0]);
    }
}
