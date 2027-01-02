package com.troikoss.continuum_explorer.managers

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.emptyFlow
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
    @Test
    fun concurrentEnsureWaitsForOpenerInsteadOfZero() {
        val opens = AtomicInteger(0)
        IndexManager.opener = { _, _ ->
            opens.incrementAndGet()
            Thread.sleep(300)
            55L
        }
        IndexManager.eventSource = { flowOf(RustOps.OpEvent.Done(files = 1, bytes = 1)) }
        val root = "/root-test-race"
        val results = java.util.concurrent.CopyOnWriteArrayList<Long>()
        val threads = (1..2).map {
            Thread { results.add(IndexManager.ensureSession(root, "/tmp/fake.bin")) }
        }
        threads.forEach { it.start() }
        threads.forEach { it.join(10_000) }
        assertEquals(1, opens.get())
        assertEquals(listOf(55L, 55L), results.sorted())
        assertEquals(55L, IndexManager.sessionFlow(root).value)
    }

    @Test
    fun streamEndingWithoutReadyReopensOnce() = runBlocking {
        val opens = AtomicInteger(0)
        IndexManager.opener = { _, _ -> 100L + opens.incrementAndGet() }
        IndexManager.eventSource = { sid ->
            if (sid == 101L) {
                emptyFlow()
            } else {
                flowOf(RustOps.OpEvent.Done(files = 3, bytes = 30))
            }
        }
        val root = "/root-test-reopen"
        val sid = IndexManager.ensureSession(root, "/tmp/fake.bin")
        assertEquals(101L, sid)
        val ready = withTimeout(5_000) {
            IndexManager.stateFlow(root).first { it is IndexManager.IndexState.Ready }
        }
        assertEquals(IndexManager.IndexState.Ready(3, 30), ready)
        assertEquals(2, opens.get())
        assertEquals(102L, IndexManager.sessionFlow(root).value)
    }

    @Test
    fun alwaysEmptyStreamFailsAfterSingleReopen() = runBlocking {
        val opens = AtomicInteger(0)
        IndexManager.opener = { _, _ -> 200L + opens.incrementAndGet() }
        IndexManager.eventSource = { emptyFlow() }
        val root = "/root-test-dry"
        IndexManager.ensureSession(root, "/tmp/fake.bin")
        val failed = withTimeout(5_000) {
            IndexManager.stateFlow(root).first { it is IndexManager.IndexState.Failed }
        }
        assertTrue(failed is IndexManager.IndexState.Failed)
        assertEquals(2, opens.get())
    }

}
