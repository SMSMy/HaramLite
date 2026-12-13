package com.newtube.mobile.ui.playback;

import android.animation.ArgbEvaluator;
import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.drawable.Drawable;
import android.util.AttributeSet;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewParent;
import android.view.animation.DecelerateInterpolator;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;
import androidx.core.content.ContextCompat;

import com.liskovsoft.smartyoutubetv2.tv.R;
import com.newtube.mobile.ui.common.Haptics;

/**
 * Tactile left/right sliding toggle for player music removal (right = ON with slashed music note,
 * left = OFF with plain music note). Always physically LTR so right/left directions stay consistent
 * in both Arabic RTL and English LTR layouts. Supports both horizontal dragging and quick tapping.
 */
public final class MusicRemovalSliderView extends View {
    public interface Listener {
        void onInteraction();
        void onToggleRequested(boolean enabled);
    }

    private static final float TRACK_WIDTH_DP = 52f;
    private static final float TRACK_HEIGHT_DP = 28f;
    private static final float THUMB_DIAMETER_DP = 24f;
    private static final float ICON_SIZE_DP = 16f;
    private static final float BORDER_WIDTH_DP = 1.1f;
    private static final long SNAP_DURATION_MS = 180L;

    private static final int TRACK_OFF_COLOR = 0x7A141413;
    private static final int TRACK_ON_COLOR = 0xE6DA7756; // HaramLite clay accent
    private static final int BORDER_OFF_COLOR = 0x66FFFFFF;
    private static final int BORDER_ON_COLOR = 0xCCFFB59D;
    private static final int THUMB_OFF_COLOR = 0xEBE5E2DD;
    private static final int THUMB_ON_COLOR = 0xFFF5F2ED;
    private static final int THUMB_SHADOW_COLOR = 0x44000000;

    private final Paint mTrackPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint mBorderPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint mThumbPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint mShadowPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final RectF mTrackRect = new RectF();
    private final ArgbEvaluator mColorEval = new ArgbEvaluator();
    private final float mDensity;
    private final int mTouchSlop;

    @Nullable private final Drawable mIconOn;
    @Nullable private final Drawable mIconOff;
    @Nullable private Listener mListener;
    @Nullable private ValueAnimator mAnimator;

    private boolean mChecked;
    private float mProgress; // 0f = left (OFF), 1f = right (ON)
    private boolean mDragging;
    private boolean mCrossedMidpoint;
    private float mDownX;
    private float mDownY;
    private float mStartProgress;

    public MusicRemovalSliderView(@NonNull Context context) {
        this(context, null);
    }

    public MusicRemovalSliderView(@NonNull Context context, @Nullable AttributeSet attrs) {
        this(context, attrs, 0);
    }

    public MusicRemovalSliderView(@NonNull Context context, @Nullable AttributeSet attrs, int defStyleAttr) {
        super(context, attrs, defStyleAttr);
        setLayoutDirection(LAYOUT_DIRECTION_LTR);
        setClickable(true);
        setFocusable(true);
        mDensity = context.getResources().getDisplayMetrics().density;
        mTouchSlop = ViewConfiguration.get(context).getScaledTouchSlop();

        mTrackPaint.setStyle(Paint.Style.FILL);
        mBorderPaint.setStyle(Paint.Style.STROKE);
        mBorderPaint.setStrokeWidth(dp(BORDER_WIDTH_DP));
        mThumbPaint.setStyle(Paint.Style.FILL);
        mShadowPaint.setStyle(Paint.Style.FILL);
        mShadowPaint.setColor(THUMB_SHADOW_COLOR);

        mIconOn = ContextCompat.getDrawable(context, R.drawable.ic_music_removal_on);
        mIconOff = ContextCompat.getDrawable(context, R.drawable.ic_music_removal_off);
        updateContentDescription();
    }

    public void setListener(@Nullable Listener listener) {
        mListener = listener;
    }

    public boolean isChecked() {
        return mChecked;
    }

    public void setChecked(boolean checked, boolean animate) {
        mChecked = checked;
        updateContentDescription();
        float target = checked ? 1f : 0f;
        if (!animate || !isLaidOut()) {
            cancelAnimator();
            mProgress = target;
            invalidate();
            return;
        }
        animateTo(target);
    }

    /** Pure mapping helper exposed for unit tests. */
    static float computeDragProgress(float startProgress, float deltaX, float maxTravelPx) {
        if (maxTravelPx <= 0f) {
            return startProgress >= 0.5f ? 1f : 0f;
        }
        float raw = startProgress + (deltaX / maxTravelPx);
        return Math.max(0f, Math.min(1f, raw));
    }

    @Override
    protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
        int desiredW = Math.round(dp(58f)) + getPaddingLeft() + getPaddingRight();
        int desiredH = Math.round(dp(48f)) + getPaddingTop() + getPaddingBottom();
        setMeasuredDimension(
                resolveSize(desiredW, widthMeasureSpec),
                resolveSize(desiredH, heightMeasureSpec));
    }

    @Override
    protected void onDraw(@NonNull Canvas canvas) {
        super.onDraw(canvas);
        float w = getWidth();
        float h = getHeight();
        float trackW = Math.min(dp(TRACK_WIDTH_DP), w - dp(4f));
        float trackH = Math.min(dp(TRACK_HEIGHT_DP), h - dp(4f));
        float left = (w - trackW) * 0.5f;
        float top = (h - trackH) * 0.5f;
        float radius = trackH * 0.5f;

        mTrackRect.set(left, top, left + trackW, top + trackH);
        mTrackPaint.setColor((Integer) mColorEval.evaluate(mProgress, TRACK_OFF_COLOR, TRACK_ON_COLOR));
        canvas.drawRoundRect(mTrackRect, radius, radius, mTrackPaint);

        float borderInset = mBorderPaint.getStrokeWidth() * 0.5f;
        mTrackRect.inset(borderInset, borderInset);
        mBorderPaint.setColor((Integer) mColorEval.evaluate(mProgress, BORDER_OFF_COLOR, BORDER_ON_COLOR));
        canvas.drawRoundRect(mTrackRect, radius, radius, mBorderPaint);

        float thumbD = Math.min(dp(THUMB_DIAMETER_DP), trackH - dp(4f));
        float thumbR = thumbD * 0.5f;
        float margin = (trackH - thumbD) * 0.5f;
        float travel = Math.max(0f, trackW - thumbD - margin * 2f);
        float thumbCx = left + margin + thumbR + travel * mProgress;
        float thumbCy = top + trackH * 0.5f;

        // Subtle drop shadow under thumb
        canvas.drawCircle(thumbCx, thumbCy + dp(1f), thumbR + dp(0.4f), mShadowPaint);

        mThumbPaint.setColor((Integer) mColorEval.evaluate(mProgress, THUMB_OFF_COLOR, THUMB_ON_COLOR));
        canvas.drawCircle(thumbCx, thumbCy, thumbR, mThumbPaint);

        Drawable icon = mProgress >= 0.5f ? mIconOn : mIconOff;
        if (icon != null) {
            int halfIcon = Math.round(dp(ICON_SIZE_DP) * 0.5f);
            int cx = Math.round(thumbCx);
            int cy = Math.round(thumbCy);
            icon.setBounds(cx - halfIcon, cy - halfIcon, cx + halfIcon, cy + halfIcon);
            icon.draw(canvas);
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (!isEnabled()) {
            return false;
        }
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                cancelAnimator();
                mDownX = event.getX();
                mDownY = event.getY();
                mStartProgress = mProgress;
                mDragging = false;
                mCrossedMidpoint = mProgress >= 0.5f;
                requestParentDisallow(true);
                if (mListener != null) {
                    mListener.onInteraction();
                }
                return true;

            case MotionEvent.ACTION_MOVE: {
                float dx = event.getX() - mDownX;
                float dy = event.getY() - mDownY;
                if (!mDragging && Math.abs(dx) > mTouchSlop * 0.45f && Math.abs(dx) >= Math.abs(dy)) {
                    mDragging = true;
                }
                if (mDragging) {
                    mProgress = computeDragProgress(mStartProgress, dx, maxTravelPx());
                    boolean nowOn = mProgress >= 0.5f;
                    if (nowOn != mCrossedMidpoint) {
                        mCrossedMidpoint = nowOn;
                        Haptics.threshold(this, true);
                    }
                    invalidate();
                }
                return true;
            }

            case MotionEvent.ACTION_UP: {
                requestParentDisallow(false);
                boolean target;
                if (mDragging) {
                    target = mProgress >= 0.5f;
                } else {
                    target = !mChecked;
                    Haptics.threshold(this, true);
                    performClick();
                }
                mDragging = false;
                if (target != mChecked) {
                    mChecked = target;
                    updateContentDescription();
                    animateTo(target ? 1f : 0f);
                    if (mListener != null) {
                        mListener.onToggleRequested(target);
                    }
                } else {
                    animateTo(mChecked ? 1f : 0f);
                }
                return true;
            }

            case MotionEvent.ACTION_CANCEL:
                requestParentDisallow(false);
                mDragging = false;
                animateTo(mChecked ? 1f : 0f);
                return true;

            default:
                return super.onTouchEvent(event);
        }
    }

    @Override
    public boolean performClick() {
        return super.performClick();
    }

    @Override
    protected void onDetachedFromWindow() {
        cancelAnimator();
        super.onDetachedFromWindow();
    }

    private float maxTravelPx() {
        float trackW = Math.min(dp(TRACK_WIDTH_DP), Math.max(dp(TRACK_WIDTH_DP), getWidth() - dp(4f)));
        float trackH = dp(TRACK_HEIGHT_DP);
        float thumbD = Math.min(dp(THUMB_DIAMETER_DP), trackH - dp(4f));
        float margin = (trackH - thumbD) * 0.5f;
        return Math.max(1f, trackW - thumbD - margin * 2f);
    }

    private void animateTo(float target) {
        cancelAnimator();
        if (Math.abs(mProgress - target) < 0.001f) {
            mProgress = target;
            invalidate();
            return;
        }
        mAnimator = ValueAnimator.ofFloat(mProgress, target);
        mAnimator.setDuration(SNAP_DURATION_MS);
        mAnimator.setInterpolator(new DecelerateInterpolator());
        mAnimator.addUpdateListener(anim -> {
            mProgress = (float) anim.getAnimatedValue();
            invalidate();
        });
        mAnimator.start();
    }

    private void cancelAnimator() {
        if (mAnimator != null) {
            mAnimator.cancel();
            mAnimator = null;
        }
    }

    private void requestParentDisallow(boolean disallow) {
        ViewParent parent = getParent();
        if (parent != null) {
            parent.requestDisallowInterceptTouchEvent(disallow);
        }
    }

    private void updateContentDescription() {
        setContentDescription(getContext().getString(
                mChecked ? R.string.mobile_player_music_removal_on_desc
                        : R.string.mobile_player_music_removal_off_desc));
    }

    private float dp(float value) {
        return value * mDensity;
    }
}
