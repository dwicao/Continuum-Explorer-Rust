package com.troikoss.continuum_explorer.utils

import com.troikoss.continuum_explorer.managers.RustOps
import com.troikoss.continuum_explorer.providers.LocalProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LiveSearchQueryTest {

    @Test
    fun plainAndQuotedTermsPassThrough() {
        assertEquals("invoice 2026", toEverythingQuery("invoice 2026"))
        assertEquals("\"quarterly report\" final", toEverythingQuery("\"quarterly report\" final"))
        assertEquals("*.zip", toEverythingQuery("*.zip"))
    }

    @Test
    fun legacyOperatorsTranslate() {
        assertEquals("invoice 2026", toEverythingQuery("invoice AND 2026"))
        assertEquals("invoice | receipt", toEverythingQuery("invoice OR receipt"))
        assertEquals("invoice !draft", toEverythingQuery("invoice NOT draft"))
        assertEquals("invoice 2026 | receipt", toEverythingQuery("invoice 2026 OR receipt"))
        assertEquals("!draft", toEverythingQuery("NOT draft"))
    }

    @Test
    fun danglingOperatorsDoNotEmitBrokenSyntax() {
        assertEquals("invoice", toEverythingQuery("invoice OR"))
        assertEquals("invoice", toEverythingQuery("invoice AND"))
        assertEquals("invoice", toEverythingQuery("invoice NOT"))
        assertEquals("", toEverythingQuery("OR"))
        assertEquals("", toEverythingQuery(""))
        assertEquals("", toEverythingQuery("   "))
    }

    @Test
    fun kindTermsTranslateCaseInsensitively() {
        assertEquals("type:folder", toEverythingQuery("kind:folder"))
        assertEquals("type:folder", toEverythingQuery("kind:FOLDER"))
        assertEquals("ext:zip,rar,7z,tar,gz,bz2", toEverythingQuery("kind:archive"))
        assertEquals(
            "ext:pdf,doc,docx,xls,xlsx,ppt,pptx,txt",
            toEverythingQuery("kind:document"),
        )
        assertEquals("kind:banana", toEverythingQuery("kind:banana"))
        assertEquals("movie !type:folder", toEverythingQuery("movie NOT kind:folder"))
    }

    @Test
    fun liveQueryScopesSeparatelyFromQueryText() {
        // Query string itself is never mutated with path:"..." (so OR
        // precedence and sibling prefixes stay exact in Rust).
        assertEquals(
            "invoice",
            buildLiveSearchQuery("invoice", subfolders = true, folderPath = "/sdcard/DCIM"),
        )
        assertEquals(
            "invoice | receipt",
            buildLiveSearchQuery("invoice OR receipt", subfolders = false, folderPath = "/sdcard/DCIM"),
        )
        assertEquals(
            "ext:pdf,doc,docx,xls,xlsx,ppt,pptx,txt",
            buildLiveSearchQuery("kind:document", subfolders = false, folderPath = "/sdcard/My Docs"),
        )
        assertEquals("", buildLiveSearchQuery("  ", subfolders = false, folderPath = "/sdcard"))

        // Scope resolution returns (null, true) for global/Home, (folder, false) for folder-only.
        assertEquals(null to true, resolveLiveSearchScope(subfolders = true, folderPath = "/sdcard/DCIM"))
        assertEquals("/sdcard/DCIM" to false, resolveLiveSearchScope(subfolders = false, folderPath = "/sdcard/DCIM"))
        assertEquals(null to true, resolveLiveSearchScope(subfolders = false, folderPath = "/sdcard/DCIM", isHome = true))
        assertEquals(null to true, resolveLiveSearchScope(subfolders = false, folderPath = null))
    }

    @Test
    fun hitMapsToLocalUniversalFile() {
        val hit = RustOps.OpEvent.Hit(
            path = "/sdcard/DCIM/photo1.jpg",
            name = "photo1.jpg",
            isDir = false,
            size = 12345L,
            mtimeMs = 1700000000000L,
            score = 1.0f,
        )
        val item = hitToUniversalFile(hit)
        assertEquals("photo1.jpg", item.name)
        assertEquals(false, item.isDirectory)
        assertEquals(12345L, item.length)
        assertEquals(1700000000000L, item.lastModified)
        assertEquals("/sdcard/DCIM/photo1.jpg", item.providerId)
        assertTrue(item.provider is LocalProvider)
        assertEquals("/sdcard/DCIM/photo1.jpg", item.fileRef?.path)
    }
}
