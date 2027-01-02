package com.troikoss.continuum_explorer.ui.dex

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SearchHighlightTest {

    @Test
    fun plainTermHighlightsCaseInsensitively() {
        assertEquals(
            listOf(0..6),
            searchHighlightRanges("Invoice 2026.pdf", "invoice"),
        )
    }

    @Test
    fun multipleTermsHighlightEach() {
        assertEquals(
            listOf(0..6, 8..11),
            searchHighlightRanges("Invoice 2026.pdf", "invoice 2026"),
        )
    }

    @Test
    fun quotedPhraseHighlightsAsOneRange() {
        assertEquals(
            listOf(0..11),
            searchHighlightRanges("Invoice 2026.pdf", "\"invoice 2026\""),
        )
    }

    @Test
    fun functionAndNegatedAndWildcardTermsDoNotHighlight() {
        assertEquals(
            listOf(0..6),
            searchHighlightRanges("invoice draft.pdf", "ext:pdf invoice !draft"),
        )
        assertTrue(searchHighlightRanges("photo1.jpg", "ph*.jpg").isEmpty())
        assertTrue(searchHighlightRanges("photo1.jpg", "*.jpg").isEmpty())
        assertTrue(searchHighlightRanges("photo1.jpg", "size:>1mb dm:today path:dcim").isEmpty())
    }

    @Test
    fun repeatedOccurrencesAndMerging() {
        assertEquals(
            listOf(0..5, 7..12),
            searchHighlightRanges("report-report.txt", "report"),
        )
        // "inv" (0..2) merges into "invoice" (0..6).
        assertEquals(
            listOf(0..6),
            searchHighlightRanges("invoice.pdf", "inv invoice"),
        )
    }

    @Test
    fun noMatchOrBlankQueryIsEmpty() {
        assertTrue(searchHighlightRanges("photo1.jpg", "video").isEmpty())
        assertTrue(searchHighlightRanges("photo1.jpg", "").isEmpty())
        assertTrue(searchHighlightRanges("photo1.jpg", "   ").isEmpty())
        assertTrue(searchHighlightRanges("", "photo").isEmpty())
    }

    @Test
    fun orGroupsHighlightTermsFromEveryGroup() {
        assertEquals(
            listOf(0..6),
            searchHighlightRanges("invoice.pdf", "receipt | invoice"),
        )
    }
}
