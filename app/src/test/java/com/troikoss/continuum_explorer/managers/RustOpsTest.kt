package com.troikoss.continuum_explorer.managers

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

class RustOpsTest {

    @Test
    fun parseProgress() {
        val ev = RustOps.parseEvent(
            JSONObject(
                """{"type":"progress","scannedFiles":3,"scannedBytes":100,"totalFiles":4,"totalBytes":200,"skipped":1}"""
            )
        )
        assertTrue(ev is RustOps.OpEvent.Progress)
        ev as RustOps.OpEvent.Progress
        assertEquals(3L, ev.scannedFiles)
        assertEquals(100L, ev.scannedBytes)
        assertEquals(4L, ev.totalFiles)
        assertEquals(200L, ev.totalBytes)
        assertEquals(1L, ev.skipped)
    }

    @Test
    fun parseProgressNullTotals() {
        val ev = RustOps.parseEvent(
            JSONObject(
                """{"type":"progress","scannedFiles":1,"scannedBytes":2,"totalFiles":null,"totalBytes":null,"skipped":0}"""
            )
        ) as RustOps.OpEvent.Progress
        assertEquals(null, ev.totalFiles)
        assertEquals(null, ev.totalBytes)
    }

    @Test
    fun parseHitGroupDiffDoneError() {
        val hit = RustOps.parseEvent(
            JSONObject("""{"type":"hit","path":"/a/b.txt","name":"b.txt","isDir":false,"size":12,"mtimeMs":34,"score":0.5}""")
        ) as RustOps.OpEvent.Hit
        assertEquals("/a/b.txt", hit.path)
        assertEquals(12L, hit.size)
        assertEquals(0.5f, hit.score, 0.001f)

        val group = RustOps.parseEvent(
            JSONObject("""{"type":"group","size":99,"files":["/x","/y"]}""")
        ) as RustOps.OpEvent.Group
        assertEquals(99L, group.size)
        assertEquals(listOf("/x", "/y"), group.files)

        val diff = RustOps.parseEvent(
            JSONObject("""{"type":"diff","path":"sub/f","kind":"modified"}""")
        ) as RustOps.OpEvent.DiffEntry
        assertEquals("modified", diff.kind)

        val done = RustOps.parseEvent(
            JSONObject("""{"type":"done","files":7,"bytes":70}""")
        ) as RustOps.OpEvent.Done
        assertEquals(7L, done.files)

        val err = RustOps.parseEvent(
            JSONObject("""{"type":"error","message":"cancelled"}""")
        ) as RustOps.OpEvent.Error
        assertEquals("cancelled", err.message)

        val unknown = RustOps.parseEvent(JSONObject("""{"type":"weird","message":"m"}"""))
        assertTrue(unknown is RustOps.OpEvent.Error)
    }

    @Test
    fun eventsDoesNotCancelSessionAfterDone() = runBlocking {
        val cancelCalls = AtomicInteger(0)
        val polls = AtomicInteger(0)
        val flow = RustOps.events(
            sessionId = 42L,
            poller = { _, _ ->
                when (polls.incrementAndGet()) {
                    1 -> """[{"type":"progress","scannedFiles":1,"scannedBytes":2,"totalFiles":null,"totalBytes":null,"skipped":0}]"""
                    else -> """[{"type":"done","files":1,"bytes":2}]"""
                }
            },
            cancelOp = { cancelCalls.incrementAndGet(); true },
        )
        val events = flow.toList()
        assertEquals(2, events.size)
        assertTrue(events[1] is RustOps.OpEvent.Done)
        // Terminal completion must NOT cancel the Rust session: scan
        // sessions stay alive for later search/dedupe reads (wave-5 bug).
        assertEquals(0, cancelCalls.get())
    }

    @Test
    fun eventsCancelsSessionOnEarlyCollectionCancel() = runBlocking {
        val cancelled = AtomicBoolean(false)
        val flow = RustOps.events(
            sessionId = 7L,
            poller = { _, _ -> "[]" },
            cancelOp = { cancelled.set(true); true },
        )
        val collecting = async { flow.toList() }
        delay(250)
        collecting.cancel()
        withTimeout(3_000) {
            runCatching { collecting.await() }
        }
        assertTrue("early cancel must cancel the Rust op", cancelled.get())
    }

    @Test
    fun parseContentHit() {
        val ev = RustOps.parseEvent(
            JSONObject("""{"type":"contentHit","path":"/a.txt","line":3,"snippet":"hello"}""")
        ) as RustOps.OpEvent.ContentHit
        assertEquals(3L, ev.line)
        assertEquals("hello", ev.snippet)
    }

    @Test
    fun eventsDoesNotDropLargeBatchesOverChannelBuffer() = runBlocking {
        // Channel.BUFFERED defaults to 64; a 300-hit + Done batch must deliver
        // every single event without dropping hits or the terminal Done.
        val batch = buildString {
            append('[')
            for (i in 0 until 300) {
                append("""{"type":"hit","path":"/f$i.txt","name":"f$i.txt","isDir":false,"size":1,"mtimeMs":1,"score":1.0},""")
            }
            append("""{"type":"done","files":300,"bytes":0}""")
            append(']')
        }
        val flow = RustOps.events(
            sessionId = 99L,
            poller = { _, _ -> batch },
            cancelOp = { false },
        )
        val events = withTimeout(5_000) { flow.toList() }
        assertEquals(301, events.size)
        assertEquals(300, events.count { it is RustOps.OpEvent.Hit })
        assertTrue(events.last() is RustOps.OpEvent.Done)
    }
}
