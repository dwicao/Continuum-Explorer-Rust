package com.troikoss.continuum_explorer.managers

import android.content.Context
import android.os.Environment
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import java.io.File
import java.security.MessageDigest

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
 * UI observes [stateFlow] for progress/ready indicators.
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

        val state = MutableStateFlow<IndexState>(IndexState.Starting)
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Any()
    private val byRoot = HashMap<String, RootIndex>()

    @Volatile
    private var primaryRoot: String? = null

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
        val root = primaryRootPath()
        primaryRoot = root
        ensure(context, root)
    }

    /**
     * Return the live index session id for [root], opening (and starting
     * to collect) its background index session on first use. Returns 0
     * only when the Rust engine is unavailable.
     */
    fun ensure(context: Context, root: String): Long =
        ensureSession(root, indexFileProvider(context, root))

    /** Context-free core of [ensure]; the seam JVM tests drive. */
    internal fun ensureSession(root: String, file: String): Long {
        val idx = synchronized(lock) {
            val existing = byRoot[root]
            if (existing != null && existing.opened) {
                return existing.sessionId
            }
            val created = existing ?: RootIndex().also { byRoot[root] = it }
            created.opened = true
            created
        }
        val sid = try {
            opener(root, file)
        } catch (_: Exception) {
            0L
        }
        idx.sessionId = sid
        if (sid == 0L) {
            idx.state.value = IndexState.Failed("Rust engine unavailable")
            return 0L
        }
        scope.launch {
            try {
                eventSource(sid).collect { ev ->
                    reduceInto(idx.state, ev)
                }
            } catch (_: Exception) {
                val cur = idx.state.value
                if (cur !is IndexState.Ready) {
                    idx.state.value = IndexState.Failed("index stream ended")
                }
            }
        }
        return sid
    }

    /** Live index session id for [root], or 0 when not opened yet. */
    fun sessionId(root: String): Long = synchronized(lock) { byRoot[root]?.sessionId ?: 0L }

    fun sessionId(): Long = sessionId(primaryRootPath())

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
}
