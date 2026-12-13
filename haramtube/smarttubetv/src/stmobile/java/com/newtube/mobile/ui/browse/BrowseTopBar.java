package com.newtube.mobile.ui.browse;

import android.app.Activity;
import android.content.Context;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.style.ForegroundColorSpan;
import android.util.TypedValue;
import android.view.View;
import android.widget.TextView;

import androidx.annotation.Nullable;

import com.liskovsoft.smartyoutubetv2.tv.R;
import com.newtube.mobile.ui.common.ThemeMode;

/**
 * NEWTUBE(you-subscreen): Browse's top bar. On a bottom-nav tab it shows the HaramTube logo,
 * wordmark and tagline; a section opened from a You row (Sports, Playlists, ...) is a sub-screen
 * of You, so it shows a back arrow and the section's name instead.
 */
final class BrowseTopBar {
    private static final float WORDMARK_SP = 21f;
    private static final float SUBSCREEN_TITLE_SP = 20f;

    private final View mTitleGroup;
    private final TextView mTitle;
    @Nullable private final TextView mTagline;
    private final View mBack;
    @Nullable private final View mBrandIcon;
    private final int mWordmarkInset;
    private final int mBesideBackInset;

    BrowseTopBar(Activity activity, Runnable onBack) {
        mTitleGroup = activity.findViewById(R.id.mobile_title_group);
        mTitle = activity.findViewById(R.id.mobile_title_bar);
        mTagline = activity.findViewById(R.id.mobile_brand_tagline);
        mBack = activity.findViewById(R.id.mobile_title_back);
        mBrandIcon = activity.findViewById(R.id.mobile_brand_icon);
        mBack.setOnClickListener(v -> onBack.run());
        View padded = mTitleGroup != null ? mTitleGroup : mTitle;
        mWordmarkInset = padded.getPaddingStart();
        mBesideBackInset = activity.getResources()
                .getDimensionPixelSize(R.dimen.mobile_dialog_title_inset_with_back);
        if (mTagline != null) {
            mTagline.setText(buildTagline(activity));
        }
    }

    private static CharSequence buildTagline(Context context) {
        String pre = context.getString(R.string.mobile_brand_tagline_pre);
        String highlight = context.getString(R.string.mobile_brand_tagline_highlight);
        SpannableStringBuilder sb = new SpannableStringBuilder(pre);
        sb.append(' ');
        int start = sb.length();
        sb.append(highlight);
        int end = sb.length();
        sb.append('.');
        int accent = ThemeMode.color(context, R.attr.newtubeColorAccent);
        sb.setSpan(new ForegroundColorSpan(accent), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        return sb;
    }

    /**
     * A tab shows the wordmark and tagline; a sub-screen shows the back arrow and {@code title}
     * (the wordmark text if the section came without one - the arrow is what matters).
     */
    void show(boolean subScreen, CharSequence title) {
        mBack.setVisibility(subScreen ? View.VISIBLE : View.GONE);
        if (mBrandIcon != null) {
            mBrandIcon.setVisibility(subScreen ? View.GONE : View.VISIBLE);
        }
        if (mTagline != null) {
            mTagline.setVisibility(subScreen ? View.GONE : View.VISIBLE);
        }
        mTitle.setText(subScreen && title != null && title.length() > 0
                ? title : mTitle.getContext().getString(R.string.app_name));
        mTitle.setTextSize(TypedValue.COMPLEX_UNIT_SP, subScreen ? SUBSCREEN_TITLE_SP : WORDMARK_SP);
        View padded = mTitleGroup != null ? mTitleGroup : mTitle;
        padded.setPaddingRelative(subScreen ? mBesideBackInset : mWordmarkInset,
                padded.getPaddingTop(), padded.getPaddingEnd(), padded.getPaddingBottom());
    }
}
