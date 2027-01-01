package com.troikoss.continuum_explorer.managers

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

/**
 * In-app self-update engine (wave 3).
 *
 * The update manifest is `version.json` published with each GitHub
 * release. It is fetched from the release asset (primary) and from
 * `raw.githubusercontent.com` on the default branch (fallback) —
 * neither is subject to the REST API's unauthenticated 60 req/hr/IP
 * rate limit, which is what produced 403 errors in earlier apps.
 * `api.github.com/repos/.../releases/latest` is only a last-resort
 * fallback when no valid `version.json` could be read (e.g. it lags a
 * just-published tag); its result is used only when it also yields a
 * SHA-256 asset, and any failure there is silent.
 *
 * Manifest parsing/validation/decision lives in Rust
 * (`continuum-core::updater`, via [RustBridge.updateDecisionJson]) with
 * an equivalent Kotlin fallback parser below. Downloads are size- and
 * SHA-256-verified before install is offered; a manifest without a
 * valid checksum is refused outright.
 */
object UpdateManager {

    data class RemoteVersion(
        val versionName: String,
        val versionCode: Long,
        val tag: String,
        val apkUrl: String,
        val sha256: String,
        val size: Long,
        val releaseNotes: String,
        val publishedAt: String,
        val minVersionCode: Long,
    )

    enum class InstallOutcome { LAUNCHED, NEEDS_PERMISSION }

    private const val REPO = "dwicao/Continuum-Explorer-Rust"
    private const val RELEASE_MANIFEST_URL =
        "https://github.com/$REPO/releases/latest/download/version.json"
    private const val RAW_MANIFEST_URL =
        "https://raw.githubusercontent.com/$REPO/master/version.json"
    private const val LATEST_RELEASE_API =
        "https://api.github.com/repos/$REPO/releases/latest"

    private val MANIFEST_URLS = listOf(RELEASE_MANIFEST_URL, RAW_MANIFEST_URL)

    private const val PREFS_NAME = "updater_prefs"
    private const val KEY_LAST_CHECK_MS = "last_check_ms"
    private const val KEY_SKIPPED_VERSION_CODE = "skipped_version_code"
    private const val CHECK_INTERVAL_MS = 12L * 60L * 60L * 1000L

    private val ALLOWED_HOSTS = setOf(
        "github.com",
        "raw.githubusercontent.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
    )
    private val REPO_SCOPED_HOSTS = setOf("github.com", "raw.githubusercontent.com")
    private const val REPO_PATH_PREFIX = "/dwicao/Continuum-Explorer-Rust/"

    private val httpClient: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .writeTimeout(10, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(true)
            .build()
    }

    // --- current version ---------------------------------------------------

    fun currentVersionCode(context: Context): Long = try {
        context.packageManager.getPackageInfo(context.packageName, 0).longVersionCode
    } catch (_: Exception) {
        0L
    }

    fun currentVersionName(context: Context): String = try {
        context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty()
    } catch (_: Exception) {
        ""
    }

    // --- throttle / skip state (plain prefs: nothing secret here) ----------

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    /** Pure throttle rule (unit-tested): due when [nowMs]-[lastMs] >= interval. */
    fun shouldRunPeriodicCheck(lastMs: Long, nowMs: Long): Boolean =
        nowMs - lastMs >= CHECK_INTERVAL_MS

    fun shouldRunPeriodicCheck(context: Context, nowMs: Long = System.currentTimeMillis()): Boolean =
        shouldRunPeriodicCheck(prefs(context).getLong(KEY_LAST_CHECK_MS, 0L), nowMs)

    fun markChecked(context: Context, nowMs: Long = System.currentTimeMillis()) {
        prefs(context).edit().putLong(KEY_LAST_CHECK_MS, nowMs).apply()
    }

    fun skippedVersionCode(context: Context): Long =
        prefs(context).getLong(KEY_SKIPPED_VERSION_CODE, 0L)

    fun setSkippedVersion(context: Context, versionCode: Long) {
        prefs(context).edit().putLong(KEY_SKIPPED_VERSION_CODE, versionCode).apply()
    }

    // --- trust rules (mirror continuum-core::updater) ----------------------

    fun isTrustedUpdateUrl(rawUrl: String?): Boolean {
        if (rawUrl.isNullOrBlank()) return false
        val url = rawUrl.trim()
        return try {
            val uri = java.net.URI(url)
            if (!uri.scheme.equals("https", ignoreCase = true)) return false
            if (uri.rawUserInfo != null) return false
            val host = uri.host?.lowercase() ?: return false
            val allowed = ALLOWED_HOSTS.firstOrNull { host == it || host.endsWith(".$it") }
                ?: return false
            if (allowed in REPO_SCOPED_HOSTS && !uri.rawPath.orEmpty().startsWith(REPO_PATH_PREFIX)) {
                return false
            }
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun pathEndsWithApk(url: String): Boolean = try {
        java.net.URI(url.trim()).rawPath.orEmpty().lowercase().endsWith(".apk")
    } catch (_: Exception) {
        false
    }

    fun compareSemver(a: String, b: String): Int {
        fun parts(s: String): List<Long> = s.trim().removePrefix("v")
            .split('.')
            .map { it.substringBefore('-').toLongOrNull() ?: 0L }
        val pa = parts(a)
        val pb = parts(b)
        val n = maxOf(pa.size, pb.size)
        for (i in 0 until n) {
            val va = pa.getOrElse(i) { 0L }
            val vb = pb.getOrElse(i) { 0L }
            if (va != vb) return va.compareTo(vb)
        }
        return 0
    }

    /** Version-code-first availability (mirrors continuum-core::updater). */
    fun isUpdateAvailable(
        remoteCode: Long,
        remoteName: String,
        currentCode: Long,
        currentName: String,
    ): Boolean {
        if (remoteCode > 0 && currentCode > 0 && remoteCode != currentCode) {
            return remoteCode > currentCode
        }
        return compareSemver(remoteName, currentName) > 0
    }

    fun parseExpectedSha256(rawText: String): String? =
        Regex("\\b([a-fA-F0-9]{64})\\b").find(rawText)?.groupValues?.get(1)?.lowercase()

    // --- manifest parsing ----------------------------------------------------

    private fun JSONObject.optStringOrEmpty(key: String): String =
        if (isNull(key)) "" else optString(key).trim()

    /** Kotlin fallback parser: same validation contract as the Rust core. */
    fun parseManifestFallback(jsonText: String): RemoteVersion? {
        val obj = runCatching { JSONObject(jsonText) }.getOrNull() ?: return null
        val versionName = obj.optStringOrEmpty("versionName")
        val versionCode = obj.optLong("versionCode", -1L)
        val apkUrl = obj.optStringOrEmpty("apkUrl")
        val sha256 = obj.optStringOrEmpty("sha256").lowercase()
        val size = obj.optLong("size", 0L)
        if (versionName.isEmpty() || versionCode <= 0) return null
        if (sha256.length != 64 || !sha256.all { it in '0'..'9' || it in 'a'..'f' }) return null
        if (!isTrustedUpdateUrl(apkUrl) || !pathEndsWithApk(apkUrl)) return null
        if (size < 0) return null
        return RemoteVersion(
            versionName = versionName,
            versionCode = versionCode,
            tag = obj.optStringOrEmpty("tag"),
            apkUrl = apkUrl,
            sha256 = sha256,
            size = size,
            releaseNotes = obj.optStringOrEmpty("releaseNotes"),
            publishedAt = obj.optStringOrEmpty("publishedAt"),
            minVersionCode = obj.optLong("minVersionCode", 0L),
        )
    }

    /** Parses the Rust decision JSON (flattened manifest + updateAvailable). */
    private fun parseRustDecision(jsonText: String): RemoteVersion? {
        val obj = runCatching { JSONObject(jsonText) }.getOrNull() ?: return null
        val remote = RemoteVersion(
            versionName = obj.optStringOrEmpty("versionName"),
            versionCode = obj.optLong("versionCode", -1L),
            tag = obj.optStringOrEmpty("tag"),
            apkUrl = obj.optStringOrEmpty("apkUrl"),
            sha256 = obj.optStringOrEmpty("sha256"),
            size = obj.optLong("size", 0L),
            releaseNotes = obj.optStringOrEmpty("releaseNotes"),
            publishedAt = obj.optStringOrEmpty("publishedAt"),
            minVersionCode = obj.optLong("minVersionCode", 0L),
        )
        // Re-validate on this side too: never trust the payload blindly.
        if (remote.versionName.isEmpty() || remote.versionCode <= 0) return null
        if (remote.sha256.length != 64) return null
        if (!isTrustedUpdateUrl(remote.apkUrl) || !pathEndsWithApk(remote.apkUrl)) return null
        return remote
    }

    private fun decideFromManifestText(
        text: String,
        currentCode: Long,
        currentName: String,
    ): RemoteVersion? {
        RustBridge.updateDecisionJson(text, currentCode, currentName)?.let { decision ->
            parseRustDecision(decision)?.let { return it }
        }
        return parseManifestFallback(text)
    }

    /** Parses `/repos/{owner}/{repo}/releases/latest` (fallback source only).
     *  Returns the candidate (sha256 still blank) plus its `.sha256` asset URL. */
    private fun parseGitHubReleaseApi(jsonText: String): Pair<RemoteVersion, String>? {
        val obj = runCatching { JSONObject(jsonText) }.getOrNull() ?: return null
        if (obj.optBoolean("draft", false)) return null
        val tag = obj.optStringOrEmpty("tag_name")
        if (tag.isEmpty()) return null
        val assets = obj.optJSONArray("assets") ?: return null
        var apkUrl = ""
        var apkSize = 0L
        var sha256Url = ""
        for (i in 0 until assets.length()) {
            val asset = assets.optJSONObject(i) ?: continue
            val name = asset.optStringOrEmpty("name")
            val url = asset.optStringOrEmpty("browser_download_url")
            if (!isTrustedUpdateUrl(url)) continue
            when {
                name.endsWith(".apk", ignoreCase = true) && apkUrl.isEmpty() -> {
                    apkUrl = url
                    apkSize = asset.optLong("size", 0L)
                }
                name.endsWith(".sha256", ignoreCase = true) && sha256Url.isEmpty() ->
                    sha256Url = url
            }
        }
        if (apkUrl.isEmpty()) return null
        val versionName = tag.removePrefix("v").replace(Regex("-rust\\d+$"), "")
        val remote = RemoteVersion(
            versionName = versionName,
            versionCode = 0L, // semver decides for API-sourced candidates
            tag = tag,
            apkUrl = apkUrl,
            sha256 = "", // filled from the .sha256 asset by the caller; mandatory there
            size = apkSize,
            releaseNotes = obj.optStringOrEmpty("body"),
            publishedAt = obj.optStringOrEmpty("published_at").take(10),
            minVersionCode = 0L,
        )
        return remote to sha256Url
    }

    // --- fetching ------------------------------------------------------------

    private fun fetchText(url: String, userAgent: String): String? = runCatching {
        val request = Request.Builder()
            .url(url)
            .header("User-Agent", userAgent)
            .header("Accept", "application/vnd.github+json,application/json,text/plain,*/*")
            .header("Cache-Control", "no-cache")
            .get()
            .build()
        httpClient.newCall(request).execute().use { resp ->
            if (!resp.isSuccessful) null else resp.body?.string()
        }
    }.getOrNull()

    /**
     * Fetches all manifest sources in parallel and returns the newest
     * valid candidate, or null when nothing usable arrived (offline,
     * 403, malformed). The API source is consulted only when no
     * version.json candidate parsed — keeping the rate-limited API off
     * the normal path entirely.
     */
    suspend fun fetchRemoteVersion(context: Context): RemoteVersion? = withContext(Dispatchers.IO) {
        val userAgent = "Continuum-Updater/${currentVersionName(context)}"
        val currentCode = currentVersionCode(context)
        val currentName = currentVersionName(context)

        val fetched = kotlinx.coroutines.coroutineScope {
            MANIFEST_URLS.map { url ->
                async { url to fetchText(url, userAgent) }
            }.awaitAll()
        }
        val candidates = fetched.mapNotNull { (_, text) ->
            text?.let { decideFromManifestText(it, currentCode, currentName) }
        }
        if (candidates.isNotEmpty()) {
            return@withContext pickNewest(candidates)
        }

        // Last-resort API fallback (version.json lagging a fresh tag).
        val apiText = fetchText(LATEST_RELEASE_API, userAgent) ?: return@withContext null
        val (apiCandidate, shaUrl) = parseGitHubReleaseApi(apiText) ?: return@withContext null
        if (shaUrl.isBlank()) return@withContext null // no checksum asset: refuse
        val shaText = fetchText(shaUrl, userAgent) ?: return@withContext null
        val expected = parseExpectedSha256(shaText) ?: return@withContext null
        apiCandidate.copy(sha256 = expected)
    }

    private fun pickNewest(candidates: List<RemoteVersion>): RemoteVersion? =
        candidates.maxWithOrNull { a, b ->
            val byCode = a.versionCode.compareTo(b.versionCode)
            if (byCode != 0 && a.versionCode > 0 && b.versionCode > 0) byCode
            else compareSemver(a.versionName, b.versionName)
        }

    sealed interface CheckOutcome {
        data class Available(val remote: RemoteVersion) : CheckOutcome
        data object UpToDate : CheckOutcome
        data object Failed : CheckOutcome
        data object Throttled : CheckOutcome
        data object Skipped : CheckOutcome
    }

    /**
     * Full check: throttle (unless [manual]), fetch, availability,
     * skip-this-version. Marks the throttle timestamp only after a
     * source actually answered, so an offline launch retries next time.
     */
    suspend fun checkDetailed(context: Context, manual: Boolean): CheckOutcome {
        if (!manual && !shouldRunPeriodicCheck(context)) return CheckOutcome.Throttled
        val remote = fetchRemoteVersion(context) ?: return CheckOutcome.Failed
        markChecked(context)
        if (!manual && remote.versionCode > 0 &&
            remote.versionCode == skippedVersionCode(context)
        ) {
            return CheckOutcome.Skipped
        }
        val available = isUpdateAvailable(
            remote.versionCode, remote.versionName,
            currentVersionCode(context), currentVersionName(context),
        )
        return if (available) CheckOutcome.Available(remote) else CheckOutcome.UpToDate
    }

    suspend fun checkForUpdate(context: Context, manual: Boolean): RemoteVersion? =
        (checkDetailed(context, manual) as? CheckOutcome.Available)?.remote

    // --- download + verify ---------------------------------------------------

    fun computeFileSha256(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        FileInputStream(file).use { input ->
            val buf = ByteArray(32 * 1024)
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                digest.update(buf, 0, read)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }

    private fun isValidCachedApk(file: File, remote: RemoteVersion): Boolean {
        if (!file.isFile || file.length() == 0L) return false
        if (remote.size > 0 && file.length() != remote.size) return false
        return runCatching {
            computeFileSha256(file).equals(remote.sha256, ignoreCase = true)
        }.getOrDefault(false)
    }

    /**
     * Streams the APK to `cacheDir/updates` with progress, verifies
     * size (when known) and SHA-256 (mandatory), then finalizes.
     * Throws IOException on any verification failure.
     */
    suspend fun downloadApk(
        context: Context,
        remote: RemoteVersion,
        onProgress: (done: Long, total: Long) -> Unit,
    ): File = withContext(Dispatchers.IO) {
        require(isTrustedUpdateUrl(remote.apkUrl) && pathEndsWithApk(remote.apkUrl)) {
            "Untrusted APK download URL"
        }
        require(remote.sha256.length == 64) { "Update manifest without SHA-256 refused" }
        val dir = File(context.applicationContext.cacheDir, "updates").apply { mkdirs() }
        val target = File(dir, "continuum-${remote.versionName}-${remote.versionCode}.apk")
        if (isValidCachedApk(target, remote)) {
            onProgress(target.length(), target.length())
            return@withContext target
        }
        val part = File(dir, "${target.name}.part").apply { delete() }
        val userAgent = "Continuum-Updater/${currentVersionName(context)}"
        val request = Request.Builder()
            .url(remote.apkUrl)
            .header("User-Agent", userAgent)
            .get()
            .build()
        var total = remote.size
        httpClient.newCall(request).execute().use { resp ->
            if (!resp.isSuccessful) throw IOException("APK download failed: HTTP ${resp.code}")
            val body = resp.body ?: throw IOException("APK download failed: empty body")
            if (body.contentLength() > 0) total = body.contentLength()
            body.byteStream().use { input ->
                part.outputStream().use { out ->
                    val buf = ByteArray(32 * 1024)
                    var done = 0L
                    var lastReport = 0L
                    while (true) {
                        currentCoroutineContext().ensureActive()
                        val read = input.read(buf)
                        if (read <= 0) break
                        out.write(buf, 0, read)
                        done += read
                        val now = System.currentTimeMillis()
                        if (now - lastReport >= 120 || done == total) {
                            lastReport = now
                            withContext(Dispatchers.Main) { onProgress(done, total) }
                        }
                    }
                }
            }
        }
        if (total > 0 && part.length() != total) {
            part.delete()
            throw IOException("Download incomplete (${part.length()} / $total bytes)")
        }
        val actual = runCatching { computeFileSha256(part) }.getOrNull()
        if (actual == null || !actual.equals(remote.sha256, ignoreCase = true)) {
            part.delete()
            throw IOException("SHA-256 verification failed")
        }
        if (target.exists()) target.delete()
        if (!part.renameTo(target)) {
            throw IOException("Failed to finalize downloaded APK")
        }
        target
    }

    // --- install ---------------------------------------------------------------

    fun canRequestPackageInstalls(context: Context): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            runCatching { context.packageManager.canRequestPackageInstalls() }.getOrDefault(true)
        } else {
            true
        }

    /**
     * Opens the system installer for [apkFile]. When the unknown-apps
     * permission is missing, opens its settings page instead and
     * returns [InstallOutcome.NEEDS_PERMISSION].
     */
    fun installApk(context: Context, apkFile: File): InstallOutcome {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !canRequestPackageInstalls(context)) {
            val intent = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES).apply {
                data = Uri.parse("package:${context.packageName}")
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            runCatching { context.startActivity(intent) }
            return InstallOutcome.NEEDS_PERMISSION
        }
        val uri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.provider",
            apkFile,
        )
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(intent)
        return InstallOutcome.LAUNCHED
    }
}
