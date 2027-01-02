package com.troikoss.continuum_explorer.managers

import android.util.Log
import java.util.concurrent.atomic.AtomicInteger

/**
 * JNI bridge to the Rust engine (`rust/`, `libcontinuum_explorer.so`, built
 * by GitHub Actions into `jniLibs`). Rust is always optional: every wrapper
 * here returns a "no result" sentinel (null / -1 / false) when the library
 * is missing or a native call fails, and call sites keep their original
 * Kotlin implementation as the fallback. See `docs/rust-architecture.md`.
 */
object RustBridge {

    private const val TAG = "continuum-rust"

    @Volatile
    var available: Boolean = false
        private set

    private val hits = AtomicInteger(0)

    fun init() {
        if (available) return
        available = try {
            System.loadLibrary("continuum_explorer")
            val ok = nativePing()
            if (ok) {
                Log.d(TAG, "rust: libcontinuum_explorer loaded (${nativeVersion()})")
            }
            ok
        } catch (t: Throwable) {
            Log.d(TAG, "rust: libcontinuum_explorer unavailable (${t.message})")
            false
        }
    }

    fun hitCount(): Int = hits.get()

    private fun hit() {
        hits.incrementAndGet()
    }

    // --- native declarations (implemented in continuum-android) ---

    private external fun nativeVersion(): String
    private external fun nativePing(): Boolean

    private external fun nativeSearchMatches(
        name: String,
        isDir: Boolean,
        mime: String,
        query: String,
    ): Boolean

    private external fun nativeSortIndices(
        names: Array<String>,
        isDirs: BooleanArray,
        lengths: LongArray,
        modified: LongArray,
        column: Int,
        ascending: Boolean,
    ): IntArray

    private external fun nativeListDir(path: String): String
    private external fun nativeTreeSize(path: String): Long
    private external fun nativeIsExternalStoragePath(path: String): Boolean
    private external fun nativeFsTypeForPath(path: String): String

    private external fun nativeZipList(path: String): String
    private external fun nativeZipExtract(archive: String, entry: String, dest: String): Boolean
    private external fun nativeZipCreate(dest: String, itemsJson: String): Boolean
    private external fun nativeZipAppend(dest: String, itemsJson: String): Boolean
    private external fun nativeSevenZipCreate(dest: String, itemsJson: String): Boolean
    private external fun nativeTarZstCreate(dest: String, itemsJson: String): Boolean

    private external fun nativeFtpList(host: String, port: Int, user: String, pass: String, path: String, useTls: Boolean, acceptUntrusted: Boolean): String
    private external fun nativeFtpDownload(host: String, port: Int, user: String, pass: String, remote: String, dest: String, useTls: Boolean, acceptUntrusted: Boolean): Boolean
    private external fun nativeFtpUpload(host: String, port: Int, user: String, pass: String, src: String, remote: String, useTls: Boolean, acceptUntrusted: Boolean): Boolean
    private external fun nativeFtpDelete(host: String, port: Int, user: String, pass: String, path: String, useTls: Boolean, acceptUntrusted: Boolean): Boolean
    private external fun nativeFtpMkdir(host: String, port: Int, user: String, pass: String, path: String, useTls: Boolean, acceptUntrusted: Boolean): Boolean
    private external fun nativeFtpRename(host: String, port: Int, user: String, pass: String, from: String, to: String, useTls: Boolean, acceptUntrusted: Boolean): Boolean

    private external fun nativeWebDavList(baseUrl: String, path: String, user: String, pass: String, acceptUntrusted: Boolean): String
    private external fun nativeWebDavDownload(baseUrl: String, path: String, user: String, pass: String, dest: String, acceptUntrusted: Boolean): Boolean
    private external fun nativeWebDavUpload(baseUrl: String, path: String, user: String, pass: String, src: String, acceptUntrusted: Boolean): Boolean
    private external fun nativeWebDavDelete(baseUrl: String, path: String, user: String, pass: String, acceptUntrusted: Boolean): Boolean
    private external fun nativeWebDavMkdir(baseUrl: String, path: String, user: String, pass: String, acceptUntrusted: Boolean): Boolean
    private external fun nativeWebDavMove(baseUrl: String, from: String, to: String, user: String, pass: String, acceptUntrusted: Boolean): Boolean

    private external fun nativeSearchFilterBatch(names: Array<String>, isDirs: BooleanArray, mimes: Array<String>, query: String): BooleanArray
    private external fun nativeSearchLocal(root: String, query: String, recursive: Boolean): String

    private external fun nativeFsCopy(src: String, dest: String): Boolean
    private external fun nativeFsMove(src: String, dest: String): Boolean
    private external fun nativeFsDelete(path: String): Boolean
    private external fun nativeFsCreateDir(path: String): Boolean
    private external fun nativeFsCreateFile(path: String): Boolean
    private external fun nativeFsRename(path: String, newName: String): Boolean
    private external fun nativeFsSetLastModified(path: String, ms: Long): Boolean

    private external fun nativeSevenZipList(path: String): String
    private external fun nativeTarList(path: String): String
    private external fun nativeTarExtract(archive: String, entry: String, dest: String): Boolean
    private external fun nativeSevenZipExtract(archive: String, entry: String, dest: String): Boolean

    private external fun nativeFormatDurationMs(ms: Long): String
    private external fun nativeScanAudioTags(paths: Array<String>): String

    private external fun nativeOpOpen(configJson: String): Long
    private external fun nativeOpPoll(sessionId: Long, maxEvents: Int): String
    private external fun nativeOpPause(sessionId: Long): Boolean
    private external fun nativeOpResume(sessionId: Long): Boolean
    private external fun nativeOpCancel(sessionId: Long): Boolean
    private external fun nativeOpEntries(sessionId: Long, offset: Int, limit: Int): String
    private external fun nativeOpResult(sessionId: Long): String
    private external fun nativeOpClose(sessionId: Long)
    private external fun nativeLanStart(root: String, port: Int): Int
    private external fun nativeLanStop()
    private external fun nativeUpdateDecision(manifestJson: String, currentCode: Long, currentName: String): String

    private external fun nativeSftpProbe(host: String, port: Int, user: String, pass: String): String
    private external fun nativeSftpList(host: String, port: Int, user: String, pass: String, path: String, expectedPin: String): String
    private external fun nativeSftpDownload(host: String, port: Int, user: String, pass: String, remote: String, dest: String, expectedPin: String): String
    private external fun nativeSftpUpload(host: String, port: Int, user: String, pass: String, src: String, remote: String, expectedPin: String): String
    private external fun nativeSftpRemove(host: String, port: Int, user: String, pass: String, path: String, isDir: Boolean, expectedPin: String): String
    private external fun nativeSftpMkdir(host: String, port: Int, user: String, pass: String, path: String, expectedPin: String): String
    private external fun nativeSftpRename(host: String, port: Int, user: String, pass: String, from: String, to: String, expectedPin: String): String
    private external fun nativeSmbProbe(host: String, port: Int, user: String, pass: String, share: String): String
    private external fun nativeSmbList(host: String, port: Int, user: String, pass: String, share: String, path: String): String
    private external fun nativeSmbDownload(host: String, port: Int, user: String, pass: String, share: String, remote: String, dest: String): Boolean
    private external fun nativeSmbUpload(host: String, port: Int, user: String, pass: String, share: String, src: String, remote: String): Boolean
    private external fun nativeSmbRemove(host: String, port: Int, user: String, pass: String, share: String, path: String, isDir: Boolean): Boolean
    private external fun nativeSmbMkdir(host: String, port: Int, user: String, pass: String, share: String, path: String): Boolean

    // --- safe wrappers: null / -1 / false means "use the Kotlin path" ---

    fun searchMatches(name: String, isDir: Boolean, mime: String?, query: String): Boolean? {
        if (!available) return null
        return try {
            hit()
            nativeSearchMatches(name, isDir, mime.orEmpty(), query)
        } catch (t: Throwable) {
            null
        }
    }

    /** Returns a permutation of indices, or null to sort in Kotlin. */
    fun sortIndices(
        names: Array<String>,
        isDirs: BooleanArray,
        lengths: LongArray,
        modified: LongArray,
        column: Int,
        ascending: Boolean,
    ): IntArray? {
        if (!available) return null
        return try {
            hit()
            nativeSortIndices(names, isDirs, lengths, modified, column, ascending).takeIf { it.size == names.size }
        } catch (t: Throwable) {
            null
        }
    }

    fun listDirJson(path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeListDir(path).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun treeSize(path: String): Long {
        if (!available) return -1L
        return try {
            hit()
            nativeTreeSize(path)
        } catch (t: Throwable) {
            -1L
        }
    }

    fun isExternalStoragePath(path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeIsExternalStoragePath(path)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsTypeForPath(path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeFsTypeForPath(path).takeIf { it.isNotEmpty() && it != "Unknown" }
        } catch (t: Throwable) {
            null
        }
    }

    fun zipListJson(path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeZipList(path).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun zipExtract(archive: String, entry: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeZipExtract(archive, entry, dest)
        } catch (t: Throwable) {
            false
        }
    }

    private fun itemsToJson(items: List<Pair<String, String>>): String {
        val arr = org.json.JSONArray()
        for ((name, src) in items) {
            arr.put(org.json.JSONArray().put(name).put(src))
        }
        return arr.toString()
    }

    fun zipCreate(dest: String, items: List<Pair<String, String>>): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeZipCreate(dest, itemsToJson(items))
        } catch (t: Throwable) {
            false
        }
    }

    fun zipAppend(dest: String, items: List<Pair<String, String>>): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeZipAppend(dest, itemsToJson(items))
        } catch (t: Throwable) {
            false
        }
    }

    fun sevenZipCreate(dest: String, items: List<Pair<String, String>>): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeSevenZipCreate(dest, itemsToJson(items))
        } catch (t: Throwable) {
            false
        }
    }

    fun tarZstCreate(dest: String, items: List<Pair<String, String>>): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeTarZstCreate(dest, itemsToJson(items))
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpListJson(host: String, port: Int, user: String, pass: String, path: String, useTls: Boolean = false, acceptUntrusted: Boolean = false): String? {
        if (!available) return null
        return try {
            hit()
            nativeFtpList(host, port, user, pass, path, useTls, acceptUntrusted).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun ftpDownload(host: String, port: Int, user: String, pass: String, remote: String, dest: String, useTls: Boolean = false, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpDownload(host, port, user, pass, remote, dest, useTls, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpUpload(host: String, port: Int, user: String, pass: String, src: String, remote: String, useTls: Boolean = false, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpUpload(host, port, user, pass, src, remote, useTls, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpDelete(host: String, port: Int, user: String, pass: String, path: String, useTls: Boolean = false, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpDelete(host, port, user, pass, path, useTls, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpMkdir(host: String, port: Int, user: String, pass: String, path: String, useTls: Boolean = false, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpMkdir(host, port, user, pass, path, useTls, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpRename(host: String, port: Int, user: String, pass: String, from: String, to: String, useTls: Boolean = false, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpRename(host, port, user, pass, from, to, useTls, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavListJson(baseUrl: String, path: String, user: String, pass: String, acceptUntrusted: Boolean = false): String? {
        if (!available) return null
        return try {
            hit()
            nativeWebDavList(baseUrl, path, user, pass, acceptUntrusted).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun webDavDownload(baseUrl: String, path: String, user: String, pass: String, dest: String, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavDownload(baseUrl, path, user, pass, dest, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavUpload(baseUrl: String, path: String, user: String, pass: String, src: String, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavUpload(baseUrl, path, user, pass, src, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavDelete(baseUrl: String, path: String, user: String, pass: String, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavDelete(baseUrl, path, user, pass, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavMkdir(baseUrl: String, path: String, user: String, pass: String, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavMkdir(baseUrl, path, user, pass, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavMove(baseUrl: String, from: String, to: String, user: String, pass: String, acceptUntrusted: Boolean = false): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavMove(baseUrl, from, to, user, pass, acceptUntrusted)
        } catch (t: Throwable) {
            false
        }
    }

    // --- wave 2: batch search, recursive search, fs ops, 7z, tags, SFTP ---

    /** Per-entry match flags for [query] (one Rust parse), or null to use the Kotlin loop. */
    fun searchFilterBatch(
        names: Array<String>,
        isDirs: BooleanArray,
        mimes: Array<String>,
        query: String,
    ): BooleanArray? {
        if (!available) return null
        return try {
            hit()
            nativeSearchFilterBatch(names, isDirs, mimes, query).takeIf { it.size == names.size }
        } catch (t: Throwable) {
            null
        }
    }

    /** Single-call recursive local search JSON (matches only), or null to walk in Kotlin. */
    fun searchLocalJson(root: String, query: String, recursive: Boolean): String? {
        if (!available) return null
        return try {
            hit()
            nativeSearchLocal(root, query, recursive).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun fsCopy(src: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsCopy(src, dest)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsMove(src: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsMove(src, dest)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsDelete(path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsDelete(path)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsCreateDir(path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsCreateDir(path)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsCreateFile(path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsCreateFile(path)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsRename(path: String, newName: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsRename(path, newName)
        } catch (t: Throwable) {
            false
        }
    }

    fun fsSetLastModified(path: String, ms: Long): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFsSetLastModified(path, ms)
        } catch (t: Throwable) {
            false
        }
    }

    fun sevenZipListJson(path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSevenZipList(path).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sevenZipExtract(archive: String, entry: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeSevenZipExtract(archive, entry, dest)
        } catch (t: Throwable) {
            false
        }
    }

    fun tarListJson(path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeTarList(path).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun tarExtract(archive: String, entry: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeTarExtract(archive, entry, dest)
        } catch (t: Throwable) {
            false
        }
    }

    // --- Streaming op sessions (wave 4) ---

    fun opOpen(configJson: String): Long {
        if (!available) return 0L
        return try {
            hit()
            nativeOpOpen(configJson)
        } catch (t: Throwable) {
            0L
        }
    }

    fun opPoll(sessionId: Long, maxEvents: Int): String {
        if (!available || sessionId == 0L) return "[]"
        return try {
            nativeOpPoll(sessionId, maxEvents)
        } catch (t: Throwable) {
            "[]"
        }
    }

    fun opPause(sessionId: Long): Boolean {
        if (!available) return false
        return try { nativeOpPause(sessionId) } catch (t: Throwable) { false }
    }

    fun opResume(sessionId: Long): Boolean {
        if (!available) return false
        return try { nativeOpResume(sessionId) } catch (t: Throwable) { false }
    }

    fun opCancel(sessionId: Long): Boolean {
        if (!available) return false
        return try { nativeOpCancel(sessionId) } catch (t: Throwable) { false }
    }

    fun opEntriesJson(sessionId: Long, offset: Int, limit: Int): String? {
        if (!available || sessionId == 0L) return null
        return try {
            nativeOpEntries(sessionId, offset, limit).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun opResultJson(sessionId: Long): String? {
        if (!available || sessionId == 0L) return null
        return try {
            nativeOpResult(sessionId).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun opClose(sessionId: Long) {
        if (!available || sessionId == 0L) return
        try { nativeOpClose(sessionId) } catch (_: Throwable) {}
    }

    fun lanStart(root: String, port: Int = 0): Int {
        if (!available) return -1
        return try {
            hit()
            nativeLanStart(root, port)
        } catch (t: Throwable) {
            -1
        }
    }

    fun lanStop() {
        if (!available) return
        try { nativeLanStop() } catch (_: Throwable) {}
    }

    /** Kotlin-exact `%02d:%02d` / `%d:%02d:%02d` formatting, or null to format in Kotlin. */
    fun formatDurationMs(ms: Long): String? {
        if (!available) return null
        return try {
            hit()
            nativeFormatDurationMs(ms).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    /** Batch lofty tag scan JSON (array aligned with [paths], null = parse failed), or null. */
    fun scanAudioTagsJson(paths: Array<String>): String? {
        if (!available) return null
        return try {
            hit()
            nativeScanAudioTags(paths).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    // --- SFTP (russh). Header JSON on success ("pin"/"fingerprint",
    // list adds "entries"); null = no result, Kotlin/JSch takes over.
    // Password auth only: private-key connections never reach here. ---

    fun sftpProbeJson(host: String, port: Int, user: String, pass: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpProbe(host, port, user, pass).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sftpListJson(host: String, port: Int, user: String, pass: String, path: String, expectedPin: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpList(host, port, user, pass, path, expectedPin).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sftpDownloadJson(host: String, port: Int, user: String, pass: String, remote: String, dest: String, expectedPin: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpDownload(host, port, user, pass, remote, dest, expectedPin).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sftpUploadJson(host: String, port: Int, user: String, pass: String, src: String, remote: String, expectedPin: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpUpload(host, port, user, pass, src, remote, expectedPin).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sftpRemoveJson(host: String, port: Int, user: String, pass: String, path: String, isDir: Boolean, expectedPin: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpRemove(host, port, user, pass, path, isDir, expectedPin).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sftpMkdirJson(host: String, port: Int, user: String, pass: String, path: String, expectedPin: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpMkdir(host, port, user, pass, path, expectedPin).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun sftpRenameJson(host: String, port: Int, user: String, pass: String, from: String, to: String, expectedPin: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSftpRename(host, port, user, pass, from, to, expectedPin).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun smbProbeJson(host: String, port: Int, user: String, pass: String, share: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSmbProbe(host, port, user, pass, share).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun smbListJson(host: String, port: Int, user: String, pass: String, share: String, path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeSmbList(host, port, user, pass, share, path).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun smbDownload(host: String, port: Int, user: String, pass: String, share: String, remote: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeSmbDownload(host, port, user, pass, share, remote, dest)
        } catch (t: Throwable) {
            false
        }
    }

    fun smbUpload(host: String, port: Int, user: String, pass: String, share: String, src: String, remote: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeSmbUpload(host, port, user, pass, share, src, remote)
        } catch (t: Throwable) {
            false
        }
    }

    fun smbRemove(host: String, port: Int, user: String, pass: String, share: String, path: String, isDir: Boolean): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeSmbRemove(host, port, user, pass, share, path, isDir)
        } catch (t: Throwable) {
            false
        }
    }

    fun smbMkdir(host: String, port: Int, user: String, pass: String, share: String, path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeSmbMkdir(host, port, user, pass, share, path)
        } catch (t: Throwable) {
            false
        }
    }

    // --- wave 3: in-app updater decision (manifest parse/validate in Rust;
    // "" = invalid/untrusted or no Rust, Kotlin fallback parser applies) ---

    fun updateDecisionJson(manifestJson: String, currentCode: Long, currentName: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeUpdateDecision(manifestJson, currentCode, currentName).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }
}
