package com.troikoss.continuum_explorer.managers

import android.content.Context
import android.os.Environment
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import java.io.File
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * App-lifetime owner of the persistent Rust search index (wave 7).
 *
 * Indexing starts in [MainApplication.onCreate] instead of when the user
 * happens to open Instant Search, so Ctrl+P and the TopBar search answer
 * instantly from the first launch. Sessions are never closed: the Rust
 * inotify watcher lives exactly as long as its index session, and the
 * persisted bincode index in cacheDir makes a ready state appear
 * immediately on later launches.
 *
 * One session per storage root; the primary external-storage root starts
 * automatically, other roots (SD cards, USB) start on demand via [ensure].
 * UI observes [stateFlow] for progress/ready indicators and
 * [sessionFlow] for the live session id.
 *
 * Wave 8 hardening (after on-device reports of endless "indexing" with
 * no results): [ensureSession] waiters block on a latch until the opener
 * returns instead of observing a transient sessionId=0, the event
 * collector reopens the session once if its stream ends without reaching
 * Ready, and every state transition is recorded as a persisted
 * diagnostic line ([diagnostics]) so failures are visible in the UI
 * instead of failing silently.
 */
object IndexManager {

    sealed interface IndexState {
        /** Session requested but the Rust opener has not returned yet. */
        data object Starting : IndexState

        /** First scan (or rescan) is running; [scannedFiles] is live. */
        data class Scanning(val scannedFiles: Long) : IndexState

        /** Index ready; watcher keeps it fresh in the background. */
        data class Ready(val files: Long, val bytes: Long) : IndexState

        /** Rust engine unavailable or the index session errored. */
        data class Failed(val message: String) : IndexState
    }

    private class RootIndex {
        @Volatile
        var sessionId: Long = 0

        @Volatile
        var opened: Boolean = false

        val sessionIdFlow = MutableStateFlow(0L)
        val latch = CountDownLatch(1)
        val state = MutableStateFlow<IndexState>(IndexState.Starting)
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Any()
    private val byRoot = HashMap<String, RootIndex>()

    @Volatile
    private var primaryRoot: String? = null

    @Volatile
    private var appContext: Context? = null

    private val _diagnostics = MutableStateFlow<List<String>>(emptyList())

    /** Recent index lifecycle lines (newest last), persisted across launches. */
    val diagnostics: StateFlow<List<String>> = _diagnostics

    // Test seams (same pattern as RustOps.events): JVM tests substitute a
    // fake opener/event source and drive the state machine without JNI.
    internal var opener: (root: String, file: String) -> Long =
        { root, file -> RustOps.index(root, file) }
    internal var eventSource: (sessionId: Long) -> Flow<RustOps.OpEvent> =
        { RustOps.events(it) }
    internal var indexFileProvider: (Context, String) -> String =
        { context, root -> defaultIndexFile(context, root) }

    /** Primary storage root path (also the auto-indexed root). */
    fun primaryRootPath(): String =
        primaryRoot ?: Environment.getExternalStorageDirectory().absolutePath

    /** Start background indexing for the primary root. Idempotent. */
    fun start(context: Context) {
        appContext = context.applicationContext
        loadPersistedDiagnostics()
        val root = primaryRootPath()
        primaryRoot = root
        ensure(context, root)
    }

    /**
     * Return the live index session id for [root], opening (and starting
     * to collect) its background index session on first use. Concurrent
     * callers wait for the opener instead of receiving a transient 0.
     * Returns 0 only when the Rust engine is unavailable.
     */
    fun ensure(context: Context, root: String): Long {
        appContext = context.applicationContext
        return ensureSession(root, indexFileProvider(context, root))
    }

    /** Context-free core of [ensure]; the seam JVM tests drive. */
    internal fun ensureSession(root: String, file: String): Long {
        val (idx, isOpener) = synchronized(lock) {
            val existing = byRoot[root]
            if (existing != null && existing.opened) {
                existing to false
            } else {
                val created = existing ?: RootIndex().also { byRoot[root] = it }
                created.opened = true
                created to true
            }
        }
        if (!isOpener) {
            runCatching { idx.latch.await(10, TimeUnit.SECONDS) }
            return idx.sessionIdFlow.value
        }
        val sid = try {
            opener(root, file)
        } catch (_: Exception) {
            0L
        }
        idx.sessionId = sid
        idx.sessionIdFlow.value = sid
        if (sid == 0L) {
            idx.state.value = IndexState.Failed("Rust engine unavailable")
            record("unavailable root=$root")
            idx.latch.countDown()
            return 0L
        }
        record("opened root=$root sid=$sid")
        idx.latch.countDown()
        collectIndex(idx, root, file, sid)
        return sid
    }

    /**
     * Collect one index session's events into [RootIndex.state]; if the
     * stream ends without reaching Ready, reopen the session exactly
     * once instead of leaving the UI stuck on an endless spinner.
     */
    private fun collectIndex(idx: RootIndex, root: String, file: String, firstSid: Long) {
        scope.launch {
            var sid = firstSid
            var attempt = 0
            while (true) {
                attempt++
                var terminalReady = false
                try {
                    eventSource(sid).collect { ev ->
                        if (ev is RustOps.OpEvent.Done) terminalReady = true
                        reduceInto(idx.state, ev)
                        when (ev) {
                            is RustOps.OpEvent.Done ->
                                record("ready root=$root files=${ev.files} sid=$sid")
                            is RustOps.OpEvent.Error ->
                                record("error root=$root sid=$sid msg=${ev.message}")
                            else -> Unit
                        }
                    }
                } catch (_: Exception) {
                    // Treated like a stream that ended early: retry/fail below.
                }
                if (terminalReady) return@launch
                if (attempt >= 2) {
                    if (idx.state.value !is IndexState.Ready) {
                        idx.state.value = IndexState.Failed("index stream ended")
                        record("failed root=$root sid=$sid stream-ended")
                    }
                    return@launch
                }
                record("reopening root=$root after stream end sid=$sid attempt=$attempt")
                runCatching { RustOps.close(sid) }
                val nextSid = try {
                    opener(root, file)
                } catch (_: Exception) {
                    0L
                }
                if (nextSid == 0L) {
                    idx.state.value = IndexState.Failed("Rust engine unavailable")
                    record("failed root=$root unavailable")
                    return@launch
                }
                sid = nextSid
                idx.sessionId = nextSid
                idx.sessionIdFlow.value = nextSid
            }
        }
    }

    /** Live index session id for [root], or 0 when not opened yet. */
    fun sessionId(root: String): Long = synchronized(lock) { byRoot[root]?.sessionId ?: 0L }

    fun sessionId(): Long = sessionId(primaryRootPath())

    /** Observable session id for [root]; emits 0 until the opener returns. */
    fun sessionFlow(root: String): StateFlow<Long> = synchronized(lock) {
        (byRoot[root] ?: RootIndex().also { byRoot[root] = it }).sessionIdFlow
    }

    fun sessionFlow(): StateFlow<Long> = sessionFlow(primaryRootPath())

    /** Observable indexing state for [root] (Starting until first ensure). */
    fun stateFlow(root: String): StateFlow<IndexState> = synchronized(lock) {
        (byRoot[root] ?: RootIndex().also { byRoot[root] = it }).state
    }

    fun stateFlow(): StateFlow<IndexState> = stateFlow(primaryRootPath())

    /** cacheDir file holding the persisted index for [root]. */
    fun indexFileFor(context: Context, root: String): String =
        indexFileProvider(context, root)

    fun defaultIndexFile(context: Context, root: String): String {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(root.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }
            .take(16)
        return File(context.cacheDir, "dex-index-$digest.bin").absolutePath
    }

    /** Fold one Rust op event into the indexing state. */
    internal fun reduceInto(flow: MutableStateFlow<IndexState>, ev: RustOps.OpEvent) {
        flow.value = when (ev) {
            is RustOps.OpEvent.Progress -> IndexState.Scanning(ev.scannedFiles)
            is RustOps.OpEvent.Done -> IndexState.Ready(ev.files, ev.bytes)
            is RustOps.OpEvent.Error -> IndexState.Failed(ev.message)
            else -> flow.value
        }
    }

    private fun record(message: String) {
        val stamp = SimpleDateFormat("HH:mm:ss", Locale.US).format(Date())
        val line = "$stamp $message"
        val updated = (_diagnostics.value + line).takeLast(20)
        _diagnostics.value = updated
        runCatching { Log.d("IndexManager", message) }
        runCatching {
            appContext?.getSharedPreferences("dex_index", Context.MODE_PRIVATE)
                ?.edit()?.putString("diagnostics", updated.joinToString("\n"))?.apply()
        }
    }

    private fun loadPersistedDiagnostics() {
        if (_diagnostics.value.isNotEmpty()) return
        runCatching {
            val stored = appContext?.getSharedPreferences("dex_index", Context.MODE_PRIVATE)
                ?.getString("diagnostics", null)
            if (!stored.isNullOrBlank()) {
                _diagnostics.value = stored.lines().filter { it.isNotBlank() }.takeLast(20)
            }
        }
    }
}
