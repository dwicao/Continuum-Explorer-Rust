package com.troikoss.continuum_explorer.managers

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

class IndexManagerTest {

    private val defaultOpener = IndexManager.opener
    private val defaultEvents = IndexManager.eventSource

    @After
    fun restoreSeams() {
        IndexManager.opener = defaultOpener
        IndexManager.eventSource = defaultEvents
    }

    @Test
    fun reduceMapsEventsToStates() {
        val flow = MutableStateFlow<IndexManager.IndexState>(IndexManager.IndexState.Starting)
        IndexManager.reduceInto(
            flow,
            RustOps.OpEvent.Progress(
                scannedFiles = 42,
                scannedBytes = 1000,
                totalFiles = null,
                totalBytes = null,
                skipped = 0,
            ),
        )
        assertEquals(IndexManager.IndexState.Scanning(42), flow.value)
        IndexManager.reduceInto(flow, RustOps.OpEvent.Done(files = 7, bytes = 99))
        assertEquals(IndexManager.IndexState.Ready(7, 99), flow.value)
        // Non-terminal payload events leave the state untouched.
        IndexManager.reduceInto(
            flow,
            RustOps.OpEvent.Hit(path = "/x", name = "x", isDir = false, size = 1, mtimeMs = 1, score = 1f),
        )
        assertEquals(IndexManager.IndexState.Ready(7, 99), flow.value)
        IndexManager.reduceInto(flow, RustOps.OpEvent.Error("boom"))
        assertEquals(IndexManager.IndexState.Failed("boom"), flow.value)
    }

    @Test
    fun ensureOpensSessionOnceAndTracksToReady() = runBlocking {
        val opens = AtomicInteger(0)
        IndexManager.opener = { _, _ ->
            opens.incrementAndGet()
            99L
        }
        IndexManager.eventSource = {
            flowOf(
                RustOps.OpEvent.Progress(
                    scannedFiles = 5,
                    scannedBytes = 50,
                    totalFiles = null,
                    totalBytes = null,
                    skipped = 0,
                ),
                RustOps.OpEvent.Done(files = 123, bytes = 456),
            )
        }
        val root = "/root-test-ensure-once"
        val sid = IndexManager.ensureSession(root, "/tmp/fake.bin")
        assertEquals(99L, sid)
        // Second ensure for the same root must not reopen the session.
        val again = IndexManager.ensureSession(root, "/tmp/fake.bin")
        assertEquals(99L, again)
        assertEquals(1, opens.get())
        assertEquals(99L, IndexManager.sessionId(root))

        val ready = withTimeout(5_000) {
            IndexManager.stateFlow(root).first { it is IndexManager.IndexState.Ready }
        }
        assertEquals(IndexManager.IndexState.Ready(123, 456), ready)
    }

    @Test
    fun ensureReportsEngineUnavailableWhenOpenerReturnsZero() {
        IndexManager.opener = { _, _ -> 0L }
        val root = "/root-test-unavailable"
        assertEquals(0L, IndexManager.ensureSession(root, "/tmp/fake.bin"))
        val state = IndexManager.stateFlow(root).value
        assertTrue(state is IndexManager.IndexState.Failed)
    }
}
