package com.troikoss.continuum_explorer.ui.activities

import androidx.media3.ui.SubtitleView
import com.troikoss.continuum_explorer.model.SubtitleFontSize
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SubtitleSizeTest {

    @Test
    fun fractionScalesMonotonicallyWithEnumOrder() {
        val fractions = SubtitleFontSize.entries
            .sortedBy { it.scale }
            .map { subtitleTextFraction(it) }
        assertTrue(
            fractions.zipWithNext().all { (smaller, larger) -> larger > smaller },
        )
    }

    @Test
    fun mediumEqualsDefaultFraction() {
        assertEquals(
            SubtitleView.DEFAULT_TEXT_SIZE_FRACTION,
            subtitleTextFraction(SubtitleFontSize.MEDIUM),
            0.0001f,
        )
    }

    @Test
    fun extremesScaleAgainstDefault() {
        assertEquals(
            SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * 1.5f,
            subtitleTextFraction(SubtitleFontSize.EXTRA_BIG),
            0.0001f,
        )
        assertEquals(
            SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * 0.5f,
            subtitleTextFraction(SubtitleFontSize.EXTRA_SMALL),
            0.0001f,
        )
    }
}
