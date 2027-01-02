package com.troikoss.continuum_explorer.managers

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.flowOn
import org.json.JSONArray
import org.json.JSONObject

/**
 * Kotlin side of the wave-4 streaming op sessions.
 *
 * Rust owns worker threads; Kotlin polls via [RustBridge.opPoll] on IO and
 * surfaces a cold [Flow] — cancelling collection cancels the Rust session and
 * closes it. All event payloads arrive as JSON from the JNI layer.
 */
object RustOps {

    sealed interface OpEvent {
        data class Progress(
            val scannedFiles: Long,
            val scannedBytes: Long,
            val totalFiles: Long?,
            val totalBytes: Long?,
            val skipped: Long,
        ) : OpEvent

        data class Hit(
            val path: String,
            val name: String,
            val isDir: Boolean,
            val size: Long,
            val mtimeMs: Long,
            val score: Float,
        ) : OpEvent

        data class ContentHit(val path: String, val line: Long, val snippet: String) : OpEvent
        data class Group(val size: Long, val files: List<String>) : OpEvent
        data class DiffEntry(val path: String, val kind: String) : OpEvent
        data class Done(val files: Long, val bytes: Long) : OpEvent
        data class Error(val message: String) : OpEvent
    }

    data class ScanEntry(
        val path: String,
        val name: String,
        val isDir: Boolean,
        val size: Long,
        val mtimeMs: Long,
    )

    internal fun parseEvent(o: JSONObject): OpEvent = when (o.optString("type")) {
        "progress" -> OpEvent.Progress(
            scannedFiles = o.optLong("scannedFiles"),
            scannedBytes = o.optLong("scannedBytes"),
            totalFiles = if (o.isNull("totalFiles")) null else o.optLong("totalFiles"),
            totalBytes = if (o.isNull("totalBytes")) null else o.optLong("totalBytes"),
            skipped = o.optLong("skipped"),
        )
        "hit" -> OpEvent.Hit(
            path = o.optString("path"),
            name = o.optString("name"),
            isDir = o.optBoolean("isDir"),
            size = o.optLong("size"),
            mtimeMs = o.optLong("mtimeMs"),
            score = o.optDouble("score", 0.0).toFloat(),
        )
        "contentHit" -> OpEvent.ContentHit(
            path = o.optString("path"),
            line = o.optLong("line"),
            snippet = o.optString("snippet"),
        )
        "group" -> {
            val arr = o.optJSONArray("files") ?: JSONArray()
            OpEvent.Group(
                size = o.optLong("size"),
                files = List(arr.length()) { arr.optString(it) },
            )
        }
        "diff" -> OpEvent.DiffEntry(path = o.optString("path"), kind = o.optString("kind"))
        "done" -> OpEvent.Done(files = o.optLong("files"), bytes = o.optLong("bytes"))
        else -> OpEvent.Error(o.optString("message", "unknown error"))
    }

    fun open(config: JSONObject): Long = RustBridge.opOpen(config.toString())

    fun events(sessionId: Long): Flow<OpEvent> =
        events(
            sessionId,
            poller = { id, max -> RustBridge.opPoll(id, max) },
            cancelOp = { RustBridge.opCancel(it) },
        )

    /**
     * Session event stream with injectable transport (unit-testable).
     *
     * Lifecycle contract (wave-5 fix): reaching a terminal event
     * (Done/Error) NEVER cancels or closes the Rust session — scan
     * sessions must stay alive for later search/dedupe/analyzer reads.
     * Cancelling collection before a terminal event cancels the Rust
     * operation (but still does not close it: the caller owns close).
     */
    internal fun events(
        sessionId: Long,
        poller: (sessionId: Long, maxEvents: Int) -> String,
        cancelOp: (sessionId: Long) -> Boolean,
    ): Flow<OpEvent> = callbackFlow {
        if (sessionId == 0L) {
            trySend(OpEvent.Error("Rust engine unavailable"))
            close()
            return@callbackFlow
        }
        var terminal = false
        var pollDelayMs = 5L
        try {
            while (!terminal) {
                val raw = poller(sessionId, 256)
                var gotEvents = false
                try {
                    val arr = JSONArray(raw)
                    gotEvents = arr.length() > 0
                    for (i in 0 until arr.length()) {
                        val ev = parseEvent(arr.getJSONObject(i))
                        // Use suspending send() instead of trySend() so batches > 64
                        // never silently drop hits or terminal Done/Error events.
                        send(ev)
                        if (ev is OpEvent.Done || ev is OpEvent.Error) terminal = true
                    }
                } catch (_: Exception) {
                    // keep polling; a malformed batch must not kill the stream
                }
                if (!terminal) {
                    if (gotEvents) {
                        pollDelayMs = 5L
                    } else {
                        delay(pollDelayMs)
                        pollDelayMs = (pollDelayMs * 2).coerceAtMost(70L)
                    }
                }
            }
        } catch (ce: kotlinx.coroutines.CancellationException) {
            // Early collection cancel: stop the Rust op (session itself
            // stays caller-owned; terminal paths never reach here).
            if (!terminal) runCatching { cancelOp(sessionId) }
            throw ce
        }
        close()
    }.flowOn(Dispatchers.IO)

    fun pause(sessionId: Long): Boolean = RustBridge.opPause(sessionId)
    fun resume(sessionId: Long): Boolean = RustBridge.opResume(sessionId)
    fun cancel(sessionId: Long): Boolean = RustBridge.opCancel(sessionId)
    fun close(sessionId: Long) = RustBridge.opClose(sessionId)

    /** One page of a scan session's entries plus the total count. */
    fun entriesPage(sessionId: Long, offset: Int, limit: Int): Pair<Long, List<ScanEntry>> {
        val raw = RustBridge.opEntriesJson(sessionId, offset, limit) ?: return 0L to emptyList()
        return try {
            val o = JSONObject(raw)
            val arr = o.optJSONArray("entries") ?: JSONArray()
            val list = List(arr.length()) { i ->
                val e = arr.getJSONObject(i)
                ScanEntry(
                    path = e.optString("path"),
                    name = e.optString("name"),
                    isDir = e.optBoolean("isDir"),
                    size = e.optLong("size"),
                    mtimeMs = e.optLong("mtimeMs"),
                )
            }
            o.optLong("total") to list
        } catch (_: Exception) {
            0L to emptyList()
        }
    }

    fun resultJson(sessionId: Long): JSONObject? {
        val raw = RustBridge.opResultJson(sessionId) ?: return null
        return try {
            JSONObject(raw)
        } catch (_: Exception) {
            null
        }
    }

    // --- Typed session starters ---

    fun scan(roots: List<String>): Long =
        open(JSONObject().put("kind", "scan").put("roots", JSONArray(roots)))

    /** Persistent index session: loads the bincode index when present
     *  (same root), otherwise scans and saves; a watcher keeps the
     *  session entries fresh while it stays open. */
    fun index(root: String, file: String): Long =
        open(
            JSONObject()
                .put("kind", "index")
                .put("root", root)
                .put("file", file)
        )

    fun search(
        scanSession: Long,
        query: String,
        mode: String = "fuzzy",
        limit: Int = 500,
        scopePath: String? = null,
        scopeRecursive: Boolean = true,
        matchPath: Boolean = false,
        showHidden: Boolean = true,
        rootPath: String? = null,
    ): Long =
        open(
            JSONObject()
                .put("kind", "search")
                .put("scanSession", scanSession)
                .put("query", query)
                .put("mode", mode)
                .put("limit", limit)
                .put("scopeRecursive", scopeRecursive)
                .put("matchPath", matchPath)
                .put("showHidden", showHidden)
                .apply {
                    if (!scopePath.isNullOrBlank()) put("scopePath", scopePath)
                    if (!rootPath.isNullOrBlank()) put("rootPath", rootPath)
                }
        )

    fun contentSearch(roots: List<String>, needle: String, limit: Int = 500): Long =
        open(
            JSONObject()
                .put("kind", "content")
                .put("roots", JSONArray(roots))
                .put("needle", needle)
                .put("limit", limit)
        )

    fun copy(src: String, dstDir: String, conflict: String = "skip"): Long =
        open(
            JSONObject()
                .put("kind", "copy")
                .put("src", src)
                .put("dstDir", dstDir)
                .put("conflict", conflict)
        )

    fun dedupe(scanSession: Long = 0, roots: List<String> = emptyList()): Long =
        open(
            JSONObject()
                .put("kind", "dedupe")
                .put("scanSession", scanSession)
                .put("roots", JSONArray(roots))
        )

    fun diff(left: String, right: String, hash: Boolean = false): Long =
        open(
            JSONObject()
                .put("kind", "diff")
                .put("left", left)
                .put("right", right)
                .put("hash", hash)
        )
}
