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

    private external fun nativeFtpList(host: String, port: Int, user: String, pass: String, path: String): String
    private external fun nativeFtpDownload(host: String, port: Int, user: String, pass: String, remote: String, dest: String): Boolean
    private external fun nativeFtpUpload(host: String, port: Int, user: String, pass: String, src: String, remote: String): Boolean
    private external fun nativeFtpDelete(host: String, port: Int, user: String, pass: String, path: String): Boolean
    private external fun nativeFtpMkdir(host: String, port: Int, user: String, pass: String, path: String): Boolean
    private external fun nativeFtpRename(host: String, port: Int, user: String, pass: String, from: String, to: String): Boolean

    private external fun nativeWebDavList(baseUrl: String, path: String, user: String, pass: String): String
    private external fun nativeWebDavDownload(baseUrl: String, path: String, user: String, pass: String, dest: String): Boolean
    private external fun nativeWebDavUpload(baseUrl: String, path: String, user: String, pass: String, src: String): Boolean
    private external fun nativeWebDavDelete(baseUrl: String, path: String, user: String, pass: String): Boolean
    private external fun nativeWebDavMkdir(baseUrl: String, path: String, user: String, pass: String): Boolean
    private external fun nativeWebDavMove(baseUrl: String, from: String, to: String, user: String, pass: String): Boolean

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

    fun ftpListJson(host: String, port: Int, user: String, pass: String, path: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeFtpList(host, port, user, pass, path).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun ftpDownload(host: String, port: Int, user: String, pass: String, remote: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpDownload(host, port, user, pass, remote, dest)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpUpload(host: String, port: Int, user: String, pass: String, src: String, remote: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpUpload(host, port, user, pass, src, remote)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpDelete(host: String, port: Int, user: String, pass: String, path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpDelete(host, port, user, pass, path)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpMkdir(host: String, port: Int, user: String, pass: String, path: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpMkdir(host, port, user, pass, path)
        } catch (t: Throwable) {
            false
        }
    }

    fun ftpRename(host: String, port: Int, user: String, pass: String, from: String, to: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeFtpRename(host, port, user, pass, from, to)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavListJson(baseUrl: String, path: String, user: String, pass: String): String? {
        if (!available) return null
        return try {
            hit()
            nativeWebDavList(baseUrl, path, user, pass).takeIf { it.isNotEmpty() }
        } catch (t: Throwable) {
            null
        }
    }

    fun webDavDownload(baseUrl: String, path: String, user: String, pass: String, dest: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavDownload(baseUrl, path, user, pass, dest)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavUpload(baseUrl: String, path: String, user: String, pass: String, src: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavUpload(baseUrl, path, user, pass, src)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavDelete(baseUrl: String, path: String, user: String, pass: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavDelete(baseUrl, path, user, pass)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavMkdir(baseUrl: String, path: String, user: String, pass: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavMkdir(baseUrl, path, user, pass)
        } catch (t: Throwable) {
            false
        }
    }

    fun webDavMove(baseUrl: String, from: String, to: String, user: String, pass: String): Boolean {
        if (!available) return false
        return try {
            hit()
            nativeWebDavMove(baseUrl, from, to, user, pass)
        } catch (t: Throwable) {
            false
        }
    }
}
