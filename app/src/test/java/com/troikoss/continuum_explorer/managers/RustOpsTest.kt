package com.troikoss.continuum_explorer.managers

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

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
    fun parseContentHit() {
        val ev = RustOps.parseEvent(
            JSONObject("""{"type":"contentHit","path":"/a.txt","line":3,"snippet":"hello"}""")
        ) as RustOps.OpEvent.ContentHit
        assertEquals(3L, ev.line)
        assertEquals("hello", ev.snippet)
    }
}
