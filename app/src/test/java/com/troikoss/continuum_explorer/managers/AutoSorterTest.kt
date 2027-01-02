package com.troikoss.continuum_explorer.managers

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class AutoSorterTest {

    @Test
    fun domainRuleMatchesOriginHost() {
        val file = File("/tmp/movie.mkv")
        val origins = mapOf("movie.mkv" to "https://cdn.example.com/movie.mkv?token=1")
        assertTrue(AutoSorter.matches(file, AutoSorter.Rule("domain", "example.com", "/tmp/out"), origins))
        assertFalse(AutoSorter.matches(file, AutoSorter.Rule("domain", "other.org", "/tmp/out"), origins))
    }

    @Test
    fun domainRuleNeedsOrigin() {
        val file = File("/tmp/movie.mkv")
        assertFalse(AutoSorter.matches(file, AutoSorter.Rule("domain", "example.com", "/tmp/out"), emptyMap()))
    }

    @Test
    fun extAndKeywordStillWork() {
        val file = File("/tmp/Photo.JPG")
        assertTrue(AutoSorter.matches(file, AutoSorter.Rule("ext", ".jpg", "/tmp/out")))
        assertTrue(AutoSorter.matches(file, AutoSorter.Rule("keyword", "photo", "/tmp/out")))
        assertFalse(AutoSorter.matches(file, AutoSorter.Rule("ext", ".png", "/tmp/out")))
    }
}
