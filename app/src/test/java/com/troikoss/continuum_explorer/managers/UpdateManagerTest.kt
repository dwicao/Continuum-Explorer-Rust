package com.troikoss.continuum_explorer.managers

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM unit tests for the updater's pure rules (Kotlin fallback side;
 * the Rust core has the mirrored suite in continuum-core::updater).
 * No Android framework types are touched here.
 */
class UpdateManagerTest {

    private val goodManifest = """
        {
          "versionName": "10.1",
          "versionCode": 56,
          "tag": "v10.1-rust4",
          "apkUrl": "https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v10.1-rust4/continuum-explorer-10.1-arm64-v8a-aosp-testkey-signed.apk",
          "sha256": "18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485",
          "size": 17986322,
          "releaseNotes": "notes",
          "publishedAt": "2027-01-03",
          "minVersionCode": 0
        }
    """.trimIndent()

    // --- URL trust -----------------------------------------------------------

    @Test
    fun trustedUrlsPass() {
        assertTrue(
            UpdateManager.isTrustedUpdateUrl(
                "https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v1/app.apk"
            )
        )
        assertTrue(
            UpdateManager.isTrustedUpdateUrl(
                "https://raw.githubusercontent.com/dwicao/Continuum-Explorer-Rust/master/version.json"
            )
        )
        assertTrue(
            UpdateManager.isTrustedUpdateUrl(
                "https://objects.githubusercontent.com/github-production-release-asset/123?sig=x"
            )
        )
    }

    @Test
    fun untrustedUrlsFailClosed() {
        assertFalse(UpdateManager.isTrustedUpdateUrl(null))
        assertFalse(UpdateManager.isTrustedUpdateUrl(""))
        assertFalse(
            UpdateManager.isTrustedUpdateUrl(
                "http://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v1/app.apk"
            )
        )
        assertFalse(
            UpdateManager.isTrustedUpdateUrl(
                "https://github.com/dwicao/other-repo/releases/download/v1/app.apk"
            )
        )
        assertFalse(
            UpdateManager.isTrustedUpdateUrl(
                "https://evil.example.com/dwicao/Continuum-Explorer-Rust/app.apk"
            )
        )
        assertFalse(
            UpdateManager.isTrustedUpdateUrl(
                "https://github.com@evil.example.com/dwicao/Continuum-Explorer-Rust/app.apk"
            )
        )
    }

    // --- fallback manifest parsing --------------------------------------------

    @Test
    fun fallbackParsesValidManifest() {
        val parsed = UpdateManager.parseManifestFallback(goodManifest)
        assertNotNull(parsed)
        assertEquals(56L, parsed!!.versionCode)
        assertEquals(17986322L, parsed.size)
        assertEquals("v10.1-rust4", parsed.tag)
    }

    @Test
    fun fallbackRejectsMissingSha256() {
        val noSha = goodManifest.replace(
            "\"sha256\": \"18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485\",",
            ""
        )
        assertNull(UpdateManager.parseManifestFallback(noSha))
    }

    @Test
    fun fallbackRejectsTamperedHostAndNonApk() {
        assertNull(
            UpdateManager.parseManifestFallback(
                goodManifest.replace("github.com/dwicao", "evil.example.com/dwicao")
            )
        )
        assertNull(
            UpdateManager.parseManifestFallback(goodManifest.replace(".apk\"", ".zip\""))
        )
        assertNull(UpdateManager.parseManifestFallback("not json"))
        assertNull(UpdateManager.parseManifestFallback("{}"))
    }

    // --- version decision -------------------------------------------------------

    @Test
    fun updateAvailabilityRules() {
        // Newer code wins outright.
        assertTrue(UpdateManager.isUpdateAvailable(56, "10.1", 55, "10.1"))
        // Older code never updates, even with a newer-looking name.
        assertFalse(UpdateManager.isUpdateAvailable(54, "99.0", 55, "10.1"))
        // Equal code falls through to semver.
        assertTrue(UpdateManager.isUpdateAvailable(55, "10.2", 55, "10.1"))
        assertFalse(UpdateManager.isUpdateAvailable(55, "10.1", 55, "10.1"))
        // Code-less candidates (API fallback) decide by semver alone.
        assertTrue(UpdateManager.isUpdateAvailable(0, "10.2", 55, "10.1"))
        assertFalse(UpdateManager.isUpdateAvailable(0, "10.0", 55, "10.1"))
    }

    @Test
    fun semverComparisonIsNumeric() {
        assertTrue(UpdateManager.compareSemver("1.0.80", "1.0.9") > 0)
        assertEquals(0, UpdateManager.compareSemver("v10.1", "10.1"))
        assertEquals(0, UpdateManager.compareSemver("10.1.1-beta", "10.1.1"))
        assertEquals(0, UpdateManager.compareSemver("10.1", "10.1.0"))
        assertTrue(UpdateManager.compareSemver("9.9", "10.0") < 0)
    }

    // --- throttle + sha256 text parsing ----------------------------------------

    @Test
    fun periodicCheckThrottleBoundary() {
        val interval = 12L * 60L * 60L * 1000L
        assertTrue(UpdateManager.shouldRunPeriodicCheck(0L, interval))
        assertFalse(UpdateManager.shouldRunPeriodicCheck(0L, interval - 1))
        assertTrue(UpdateManager.shouldRunPeriodicCheck(1_000L, 1_000L + interval))
        assertFalse(UpdateManager.shouldRunPeriodicCheck(1_000L, 1_000L + interval - 1))
    }

    @Test
    fun expectedSha256Extraction() {
        val text = "18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485  app.apk"
        assertEquals(
            "18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485",
            UpdateManager.parseExpectedSha256(text)
        )
        assertNull(UpdateManager.parseExpectedSha256("no hash here"))
        assertNull(UpdateManager.parseExpectedSha256("abcd1234"))
    }
}
