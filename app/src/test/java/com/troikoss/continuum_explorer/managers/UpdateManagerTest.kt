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

/**
 * Wave-5 fetch-strategy tests (JDK HttpServer on loopback; the Kotlin
 * fallback parser path runs because no native lib exists on the JVM).
 */
class UpdateFetchStrategyTest {

    private val manifest57 = """
        {
          "versionName": "10.1",
          "versionCode": 57,
          "tag": "v10.1-rust5",
          "apkUrl": "https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v10.1-rust5/continuum-explorer-10.1-arm64-v8a-aosp-testkey-signed.apk",
          "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "size": 1000,
          "releaseNotes": "wave5",
          "publishedAt": "2027-01-02",
          "minVersionCode": 0
        }
    """.trimIndent()

    private fun httpGet(url: String): UpdateManager.FetchResult = try {
        val conn = (java.net.URL(url).openConnection() as java.net.HttpURLConnection).apply {
            connectTimeout = 5_000
            readTimeout = 5_000
            instanceFollowRedirects = true
            setRequestProperty("User-Agent", "test")
        }
        val code = conn.responseCode
        if (code in 200..299) {
            UpdateManager.FetchResult(code, conn.inputStream.readBytes().toString(Charsets.UTF_8), null)
        } else {
            conn.errorStream?.close()
            UpdateManager.FetchResult(code, null, null)
        }
    } catch (e: Exception) {
        UpdateManager.FetchResult(null, null, e.javaClass.simpleName)
    }

    private fun serve(): Triple<com.sun.net.httpserver.HttpServer, Int, String> {
        val server = com.sun.net.httpserver.HttpServer.create(java.net.InetSocketAddress("127.0.0.1", 0), 0)
        fun reply(path: String, code: Int, body: String, redirectTo: String? = null) {
            server.createContext(path) { ex ->
                try {
                    if (redirectTo != null) {
                        ex.responseHeaders.set("Location", redirectTo)
                        ex.sendResponseHeaders(302, -1)
                    } else {
                        val bytes = body.toByteArray(Charsets.UTF_8)
                        ex.sendResponseHeaders(code, bytes.size.toLong())
                        ex.responseBody.use { it.write(bytes) }
                    }
                } finally {
                    ex.close()
                }
            }
        }
        reply("/manifest", 200, manifest57)
        reply("/redirect", 302, "", "/manifest")
        reply("/missing", 404, "nope")
        server.start()
        val port = server.address.port
        return Triple(server, port, "http://127.0.0.1:$port")
    }

    @org.junit.Test
    fun manifestViaRedirectIsFetchedAndParsed() = kotlinx.coroutines.runBlocking {
        val (server, _, base) = serve()
        try {
            val remote = UpdateManager.fetchRemoteVersionInternal(
                context = null,
                manifestUrls = listOf("$base/redirect"),
                apiUrl = "$base/unused-api",
                currentCode = 56,
                currentName = "10.1",
                httpGet = ::httpGet,
            )
            assertNotNull(remote)
            assertEquals(57L, remote!!.versionCode)
            assertTrue(UpdateManager.lastDiagnostics.any { it.second.contains("200") })
        } finally {
            server.stop(0)
        }
    }

    @org.junit.Test
    fun apiGuidedAssetDiscoveryWhenManifestUrls404() = kotlinx.coroutines.runBlocking {
        val (server, port, base) = serve()
        try {
            val apiJson = """
                {"tag_name":"v10.1-rust5","draft":false,"assets":[
                  {"name":"version.json","browser_download_url":"$base/manifest"},
                  {"name":"x.apk","browser_download_url":"$base/manifest"}
                ]}
            """.trimIndent()
            server.createContext("/api") { ex ->
                val bytes = apiJson.toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(200, bytes.size.toLong())
                ex.responseBody.use { it.write(bytes) }
                ex.close()
            }
            val remote = UpdateManager.fetchRemoteVersionInternal(
                context = null,
                manifestUrls = listOf("$base/missing"),
                apiUrl = "$base/api",
                currentCode = 56,
                currentName = "10.1",
                httpGet = ::httpGet,
                // Local HttpServer URLs are http://127.0.0.1 — production
                // trust (https + allowlisted host) is covered separately.
                trustCheck = { true },
            )
            assertNotNull(remote)
            assertEquals(57L, remote!!.versionCode)
            assertEquals("v10.1-rust5", remote.tag)
        } finally {
            server.stop(0)
        }
    }

    @org.junit.Test
    fun allSourcesDownReturnsNullAndRecordsDiagnostics() = kotlinx.coroutines.runBlocking {
        val (server, _, base) = serve()
        try {
            val remote = UpdateManager.fetchRemoteVersionInternal(
                context = null,
                manifestUrls = listOf("$base/missing"),
                apiUrl = "$base/missing",
                currentCode = 56,
                currentName = "10.1",
                httpGet = ::httpGet,
            )
            assertNull(remote)
            assertTrue(UpdateManager.lastDiagnostics.isNotEmpty())
            assertTrue(UpdateManager.lastDiagnostics.all { it.second.contains("404") })
        } finally {
            server.stop(0)
        }
    }

    @org.junit.Test
    fun findManifestAssetUrlFiltersUntrusted() {
        val api = """
            {"assets":[
              {"name":"version.json","browser_download_url":"https://evil.example.com/version.json"},
              {"name":"version.json","browser_download_url":"https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v10.1-rust5/version.json"}
            ]}
        """.trimIndent()
        assertEquals(
            "https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v10.1-rust5/version.json",
            UpdateManager.findManifestAssetUrl(api),
        )
        assertNull(UpdateManager.findManifestAssetUrl("{}"))
    }
}
