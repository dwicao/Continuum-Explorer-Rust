package com.troikoss.continuum_explorer.ui.dex

import android.app.DownloadManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.widget.Toast
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import com.troikoss.continuum_explorer.managers.SearchManager
import com.troikoss.continuum_explorer.managers.SettingsManager
import com.troikoss.continuum_explorer.utils.focusItemInList
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import coil.compose.AsyncImage
import com.troikoss.continuum_explorer.R
import com.troikoss.continuum_explorer.managers.AutoSorter
import com.troikoss.continuum_explorer.managers.RustBridge
import com.troikoss.continuum_explorer.managers.RustOps
import com.troikoss.continuum_explorer.managers.IndexManager
import com.troikoss.continuum_explorer.model.UniversalFile
import com.troikoss.continuum_explorer.utils.FileExplorerState
import com.troikoss.continuum_explorer.utils.navigateTo
import com.troikoss.continuum_explorer.utils.openFile
import com.troikoss.continuum_explorer.utils.toUniversal
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.net.Inet4Address
import java.net.NetworkInterface
import java.text.SimpleDateFormat
import java.util.Locale
import kotlin.math.max

/** Wave-4 DeX desktop features. All heavy work runs in Rust op sessions. */
enum class DexDialog {
    InstantSearch,
    ContentSearch,
    DiskAnalyzer,
    DuplicateFinder,
    TransferCenter,
    QuickLook,
    BatchRename,
    FolderDiff,
    LanShare,
    CommandPalette,
    DownloadHub,
    AutoSorter,
    AddToArchive,
}

class CopyTask(
    val sessionId: Long,
    val label: String,
    val scope: kotlinx.coroutines.CoroutineScope,
) {
    var progress by mutableStateOf(0f)
    var speedBytesPerSec by mutableStateOf(0L)
    var etaSeconds by mutableStateOf<Long?>(null)
    var paused by mutableStateOf(false)
    var status by mutableStateOf("Running")
    val speedHistory = mutableStateListOf<Float>()
    var job: Job? = null

    fun start() {
        job = scope.launch {
            var lastBytes = 0L
            var lastAt = System.currentTimeMillis()
            RustOps.events(sessionId).collect { ev ->
                when (ev) {
                    is RustOps.OpEvent.Progress -> {
                        val total = ev.totalBytes
                        if (total != null && total > 0) {
                            progress = ev.scannedBytes.toFloat() / total.toFloat()
                            val now = System.currentTimeMillis()
                            val dt = (now - lastAt).coerceAtLeast(1)
                            val inst = ((ev.scannedBytes - lastBytes) * 1000 / dt).coerceAtLeast(0)
                            speedBytesPerSec = if (speedBytesPerSec == 0L) inst else (speedBytesPerSec * 4 + inst) / 5
                            val remain = total - ev.scannedBytes
                            etaSeconds = if (speedBytesPerSec > 0 && remain > 0) remain / speedBytesPerSec else null
                            lastBytes = ev.scannedBytes
                            lastAt = now
                            speedHistory.add(speedBytesPerSec.toFloat())
                            if (speedHistory.size > 60) speedHistory.removeAt(0)
                        }
                        status = if (paused) "Paused" else "Running"
                    }
                    is RustOps.OpEvent.Done -> {
                        progress = 1f
                        status = "Done"
                        speedBytesPerSec = 0
                        etaSeconds = null
                        RustOps.close(sessionId)
                    }
                    is RustOps.OpEvent.Error -> {
                        status = "Error: ${ev.message}"
                        RustOps.close(sessionId)
                    }
                    else -> Unit
                }
            }
        }
    }

    fun togglePause() {
        if (status == "Done" || status.startsWith("Error")) return
        paused = if (paused) {
            RustOps.resume(sessionId); false
        } else {
            RustOps.pause(sessionId); true
        }
        status = if (paused) "Paused" else "Running"
    }

    fun cancel() {
        RustOps.cancel(sessionId)
        job?.cancel()
        status = "Cancelled"
    }
}

object TransferCenter {
    val tasks = mutableStateListOf<CopyTask>()

    fun startCopy(scope: kotlinx.coroutines.CoroutineScope, src: String, dstDir: String, conflict: String): CopyTask? {
        val id = RustOps.copy(src, dstDir, conflict)
        if (id == 0L) return null
        val task = CopyTask(id, File(src).name, scope)
        tasks.add(0, task)
        task.start()
        return task
    }
}

/**
 * Activity-level key fallback bus (wave 5): registered by FileExplorer,
 * invoked from MainActivity.dispatchKeyEvent BEFORE Compose sees the
 * event, so Ctrl+P/Ctrl+Shift+P/Ctrl+Shift+V work regardless of which
 * Compose node holds focus (DeX hardware keyboards). Ctrl combos only —
 * Space stays in Compose where text fields can claim it first.
 */
object DexKeyBus {
    var handler: ((android.view.KeyEvent) -> Boolean)? = null

    fun handleCtrlKeys(
        event: android.view.KeyEvent,
        openDialog: (DexDialog) -> Unit,
        toggleDualPane: () -> Unit,
    ): Boolean {
        if (event.action != android.view.KeyEvent.ACTION_DOWN) return false
        val ctrl = event.metaState and android.view.KeyEvent.META_CTRL_MASK != 0
        if (!ctrl) return false
        val shift = event.metaState and android.view.KeyEvent.META_SHIFT_MASK != 0
        return when (event.keyCode) {
            android.view.KeyEvent.KEYCODE_P -> {
                openDialog(if (shift) DexDialog.CommandPalette else DexDialog.InstantSearch)
                true
            }
            android.view.KeyEvent.KEYCODE_V -> {
                if (shift) {
                    toggleDualPane()
                    true
                } else false
            }
            else -> false
        }
    }
}

/** Global DeX keyboard shortcuts, attached to the explorer root. */
fun Modifier.dexShortcuts(
    onDialog: (DexDialog) -> Unit,
    onQuickLook: () -> Unit,
    onToggleDualPane: () -> Unit,
    hasLeadItem: () -> Boolean,
): Modifier = this.onKeyEvent { ev ->
    if (ev.type != KeyEventType.KeyDown) return@onKeyEvent false
    when {
        ev.isCtrlPressed && ev.isShiftPressed && ev.key == Key.P -> {
            onDialog(DexDialog.CommandPalette); true
        }
        ev.isCtrlPressed && ev.isShiftPressed && ev.key == Key.V -> {
            onToggleDualPane(); true
        }
        ev.isCtrlPressed && ev.key == Key.P -> {
            onDialog(DexDialog.InstantSearch); true
        }
        ev.key == Key.Spacebar && hasLeadItem() -> {
            onQuickLook(); true
        }
        else -> false
    }
}

private fun currentRootPath(appState: FileExplorerState): String =
    appState.currentPath?.absolutePath ?: appState.storageRoot.absolutePath

private fun navigateToPath(appState: FileExplorerState, path: String) {
    val f = File(path)
    val dir = if (f.isDirectory) f else f.parentFile
    if (dir != null) appState.navigateTo(dir, null)
}

private fun openPath(context: Context, appState: FileExplorerState, path: String) {
    val f = File(path)
    if (f.isDirectory) {
        navigateToPath(appState, path)
    } else {
        // Navigate to the parent, then open the file itself.
        val parent = f.parentFile
        if (parent != null) {
            appState.navigateTo(parent, null)
            appState.focusItemInList(f, null)
        }
        val uf = appState.selectionManager.allFiles.firstOrNull { it.absolutePath == path }
            ?: if (f.exists()) f.toUniversal() else null
        if (uf != null) openFile(context, uf, siblings = appState.selectionManager.allFiles)
        else Toast.makeText(context, path, Toast.LENGTH_LONG).show()
    }
}

/** Runs a scan to completion on IO and returns entries (paged). */
private suspend fun scanAll(roots: List<String>): List<RustOps.ScanEntry> = withContext(Dispatchers.IO) {
    val id = RustOps.scan(roots)
    if (id == 0L) return@withContext emptyList()
    try {
        RustOps.events(id).first { it is RustOps.OpEvent.Done || it is RustOps.OpEvent.Error }
        val out = mutableListOf<RustOps.ScanEntry>()
        var offset = 0
        while (true) {
            val (total, page) = RustOps.entriesPage(id, offset, 2000)
            out.addAll(page)
            offset += page.size
            if (page.isEmpty() || offset >= total) break
        }
        out
    } finally {
        RustOps.close(id)
    }
}

/**
 * Ranges of [name] matched by the plain-text terms of an Everything-style
 * [query] (case-insensitive), for result highlighting. Function terms
 * (ext:/size:/dm:/path:/type:), negated terms, and wildcard terms do not
 * highlight. Overlapping ranges are merged.
 */
internal fun searchHighlightRanges(name: String, query: String): List<IntRange> {
    if (name.isEmpty() || query.isBlank()) return emptyList()
    val tokens = mutableListOf<String>()
    val cur = StringBuilder()
    var inQuotes = false
    fun flush() {
        val t = cur.toString().trim()
        if (t.isNotEmpty()) tokens += t
        cur.clear()
    }
    for (ch in query) {
        when {
            ch == '"' -> inQuotes = !inQuotes
            ch == '|' && !inQuotes -> flush()
            ch.isWhitespace() && !inQuotes -> flush()
            else -> cur.append(ch)
        }
    }
    flush()

    val lowerName = name.lowercase()
    val ranges = mutableListOf<IntRange>()
    for (token in tokens) {
        if (token.startsWith("!")) continue
        val lower = token.lowercase()
        if (lower.startsWith("ext:") || lower.startsWith("size:") ||
            lower.startsWith("dm:") || lower.startsWith("path:") ||
            lower.startsWith("type:") || lower.contains('*') || lower.contains('?')
        ) continue
        var from = 0
        while (true) {
            val idx = lowerName.indexOf(lower, from)
            if (idx < 0) break
            ranges += idx..(idx + lower.length - 1)
            from = idx + lower.length
        }
    }
    if (ranges.isEmpty()) return emptyList()
    val sorted = ranges.sortedBy { it.first }
    val merged = mutableListOf<IntRange>()
    for (r in sorted) {
        val last = merged.lastOrNull()
        if (last != null && r.first <= last.last + 1) {
            merged[merged.lastIndex] = last.first..maxOf(last.last, r.last)
        } else {
            merged += r
        }
    }
    return merged
}

/** [name] with query matches highlighted, for InstantSearch rows. */
@Composable
private fun highlightedSearchName(name: String, query: String): androidx.compose.ui.text.AnnotatedString {
    val ranges = searchHighlightRanges(name, query)
    if (ranges.isEmpty()) return androidx.compose.ui.text.AnnotatedString(name)
    val highlightColor = MaterialTheme.colorScheme.primary
    return buildAnnotatedString {
        var pos = 0
        for (r in ranges) {
            if (r.first > pos) append(name.substring(pos, r.first))
            withStyle(
                SpanStyle(
                    color = highlightColor,
                    fontWeight = androidx.compose.ui.text.font.FontWeight.Bold,
                )
            ) {
                append(name.substring(r.first, r.last + 1))
            }
            pos = r.last + 1
        }
        if (pos < name.length) append(name.substring(pos))
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun InstantSearchDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<RustOps.OpEvent.Hit>>(emptyList()) }
    var searching by remember { mutableStateOf(false) }
    var matchPath by remember { mutableStateOf(false) }
    var usingFallback by remember { mutableStateOf(false) }
    var selectedIndex by remember { mutableStateOf(0) }
    var lastRowPointerWasTouch by remember { mutableStateOf(false) }
    var scanRefreshTick by remember { mutableStateOf(0) }
    // Everything-style global index: always the storage root, never the
    // current folder (wave 8 — per-folder sessions caused duplicate
    // concurrent walks and endless indexing).
    val root = remember { appState.storageRoot.absolutePath }
    val showHidden = SettingsManager.showHiddenFiles.value
    val listState = rememberLazyListState()
    val focusRequester = remember { FocusRequester() }

    // Index session owned by IndexManager (started at app launch, watcher
    // alive for the app lifetime); ensure() opens one only for roots not
    // yet indexed. Never close it here — that would kill the watcher.
    val indexState by IndexManager.stateFlow(root).collectAsState()
    val scanId by IndexManager.sessionFlow(root).collectAsState()
    val indexDiag by IndexManager.diagnostics.collectAsState()
    val indexing = indexState is IndexManager.IndexState.Scanning ||
        indexState is IndexManager.IndexState.Starting
    val indexFailed = indexState is IndexManager.IndexState.Failed
    LaunchedEffect(root) {
        withContext(Dispatchers.IO) { IndexManager.ensure(context, root) }
    }
    LaunchedEffect(Unit) {
        delay(50)
        runCatching { focusRequester.requestFocus() }
    }

    // Auto-rerun the active query while the first index scan advances
    // (throttled) and once more when it transitions to Ready.
    LaunchedEffect(indexState, query.isNotBlank()) {
        if (query.isBlank()) return@LaunchedEffect
        when (indexState) {
            is IndexManager.IndexState.Ready -> scanRefreshTick++
            is IndexManager.IndexState.Scanning -> {
                delay(500)
                scanRefreshTick++
            }
            else -> Unit
        }
    }

    fun openHit(hit: RustOps.OpEvent.Hit) {
        onDismiss()
        scope.launch { openPath(context, appState, hit.path) }
    }

    // Everything-style live search: every keystroke (40 ms debounce)
    // starts a Rust index query and batches UI updates so 500 hits never
    // trigger O(N^2) list copies. Falls back to SearchManager if the Rust
    // engine/index is unavailable or failed.
    LaunchedEffect(query, scanId, matchPath, showHidden, scanRefreshTick, indexFailed) {
        val q = query
        if (q.isBlank()) {
            hits = emptyList()
            selectedIndex = 0
            searching = false
            usingFallback = false
            return@LaunchedEffect
        }
        delay(40)
        searching = true
        if (scanId == 0L || indexFailed) {
            usingFallback = true
            val found = withContext(Dispatchers.IO) {
                SearchManager.search(
                    context = context,
                    query = q,
                    currentPath = File(root),
                    currentSafUri = null,
                    searchSubfolders = true,
                    archiveCache = null,
                    currentArchivePath = "",
                )
                    .filter { showHidden || !it.name.startsWith(".") }
                    .take(500)
                    .map { uf ->
                        RustOps.OpEvent.Hit(
                            path = uf.providerId,
                            name = uf.name,
                            isDir = uf.isDirectory,
                            size = uf.length,
                            mtimeMs = uf.lastModified,
                            score = 1f,
                        )
                    }
            }
            if (q == query) {
                hits = found
                if (selectedIndex > found.lastIndex) selectedIndex = 0
                searching = false
            }
            return@LaunchedEffect
        }
        usingFallback = false
        val sid = withContext(Dispatchers.IO) {
            RustOps.search(
                scanSession = scanId,
                query = q,
                mode = "everything",
                limit = 500,
                matchPath = matchPath,
                showHidden = showHidden,
                rootPath = root,
            )
        }
        if (sid == 0L) {
            if (q == query) searching = false
            return@LaunchedEffect
        }
        var finished = false
        try {
            val found = mutableListOf<RustOps.OpEvent.Hit>()
            var lastPublishMs = 0L
            RustOps.events(sid).collect { ev ->
                when (ev) {
                    is RustOps.OpEvent.Hit -> {
                        found.add(ev)
                        if (q == query) {
                            val now = System.currentTimeMillis()
                            if (found.size % 64 == 0 || now - lastPublishMs >= 40L) {
                                lastPublishMs = now
                                hits = found.toList()
                                if (selectedIndex > found.lastIndex) selectedIndex = 0
                            }
                        }
                    }
                    is RustOps.OpEvent.Done -> {
                        finished = true
                        if (q == query) {
                            hits = found.toList()
                            if (selectedIndex > found.lastIndex) selectedIndex = 0
                            searching = false
                        }
                    }
                    is RustOps.OpEvent.Error -> {
                        finished = true
                        if (q == query) {
                            hits = found.toList()
                            if (selectedIndex > found.lastIndex) selectedIndex = 0
                            searching = false
                        }
                    }
                    else -> Unit
                }
            }
        } finally {
            RustOps.close(sid)
            if (!finished && q == query) searching = false
        }
    }
    LaunchedEffect(hits.size) {
        if (selectedIndex > hits.lastIndex) selectedIndex = 0
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp)
            .widthIn(max = 640.dp),
        title = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.dex_instant_search), modifier = Modifier.weight(1f))
                IconButton(onClick = {
                    scope.launch(Dispatchers.IO) { IndexManager.rescan(context, root) }
                }) {
                    Icon(Icons.Default.Refresh, contentDescription = stringResource(R.string.dex_rescan))
                }
            }
        },
        text = {
            Column(modifier = Modifier.fillMaxWidth()) {
                Text(root, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                indexDiag.lastOrNull()?.let { line ->
                    Text(
                        line,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = query,
                    onValueChange = {
                        query = it
                        selectedIndex = 0
                    },
                    label = { Text(stringResource(R.string.dex_search_hint)) },
                    trailingIcon = {
                        if (query.isNotEmpty()) {
                            IconButton(onClick = { query = "" }) {
                                Icon(Icons.Default.Close, contentDescription = stringResource(R.string.dex_close))
                            }
                        }
                    },
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusRequester(focusRequester)
                        .onPreviewKeyEvent { ev ->
                            if (ev.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                            when (ev.key) {
                                Key.DirectionDown -> {
                                    if (hits.isNotEmpty()) {
                                        selectedIndex = (selectedIndex + 1).coerceAtMost(hits.lastIndex)
                                        scope.launch { listState.animateScrollToItem(selectedIndex) }
                                    }
                                    true
                                }
                                Key.DirectionUp -> {
                                    if (hits.isNotEmpty()) {
                                        selectedIndex = (selectedIndex - 1).coerceAtLeast(0)
                                        scope.launch { listState.animateScrollToItem(selectedIndex) }
                                    }
                                    true
                                }
                                Key.Enter, Key.NumPadEnter -> {
                                    hits.getOrNull(selectedIndex)?.let { openHit(it) }
                                    true
                                }
                                Key.Escape -> {
                                    if (query.isNotEmpty()) {
                                        query = ""
                                        true
                                    } else {
                                        onDismiss()
                                        true
                                    }
                                }
                                else -> false
                            }
                        },
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(checked = matchPath, onCheckedChange = { matchPath = it })
                    Text(
                        stringResource(R.string.search_match_path),
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.clickable { matchPath = !matchPath },
                    )
                }
                Text(
                    "ext:pdf · folder: · size:large · dm:thisweek · path:folder · !draft · a | b",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(8.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (indexFailed) {
                        Text(
                            (indexState as? IndexManager.IndexState.Failed)?.message ?: "Index unavailable",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.weight(1f),
                        )
                        if (usingFallback && query.isNotBlank()) {
                            Text(
                                " · fallback",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    } else if (indexing) {
                        CircularProgressIndicator(Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        val scanned = (indexState as? IndexManager.IndexState.Scanning)?.scannedFiles ?: 0L
                        Text(
                            buildString {
                                append(stringResource(R.string.dex_indexing))
                                if (scanned > 0) append(" · $scanned")
                                if (query.isNotBlank()) append(" · ${if (hits.size >= 500) "500+" else hits.size} hits")
                            },
                            style = MaterialTheme.typography.bodySmall,
                        )
                    } else if (query.isNotBlank()) {
                        Text(
                            if (hits.size >= 500) "500+ results" else "${hits.size} results",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (searching) {
                            Spacer(Modifier.width(8.dp))
                            CircularProgressIndicator(Modifier.size(12.dp))
                        }
                    }
                }
                LazyColumn(
                    state = listState,
                    modifier = Modifier
                        .height(340.dp)
                        .pointerInput(Unit) {
                            awaitPointerEventScope {
                                while (true) {
                                    val ev = awaitPointerEvent(PointerEventPass.Initial)
                                    lastRowPointerWasTouch = ev.changes.any { it.type == PointerType.Touch }
                                }
                            }
                        },
                ) {
                    itemsIndexed(hits, key = { _, hit -> hit.path }) { index, hit ->
                        val selected = index == selectedIndex
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(
                                    if (selected) MaterialTheme.colorScheme.secondaryContainer
                                    else Color.Transparent
                                )
                                .combinedClickable(
                                    onClick = {
                                        if (lastRowPointerWasTouch) {
                                            openHit(hit)
                                        } else {
                                            selectedIndex = index
                                        }
                                    },
                                    onDoubleClick = { openHit(hit) },
                                )
                                .padding(horizontal = 8.dp, vertical = 6.dp),
                        ) {
                            Text(
                                highlightedSearchName(hit.name, query),
                                fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
                            )
                            Text(hit.path, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                        HorizontalDivider()
                    }
                }
                if (!indexing && !searching && hits.isEmpty() && query.isNotBlank()) {
                    Text(stringResource(R.string.dex_no_results))
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}


@Composable
fun ContentSearchDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var root by remember { mutableStateOf(currentRootPath(appState)) }
    var needle by remember { mutableStateOf("") }
    var results by remember { mutableStateOf<List<RustOps.OpEvent.ContentHit>>(emptyList()) }
    var running by remember { mutableStateOf(false) }
    var searchedFiles by remember { mutableStateOf(0L) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_content_search)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 420.dp, max = 640.dp)) {
                OutlinedTextField(root, { root = it }, label = { Text(stringResource(R.string.dex_root)) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(8.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(needle, { needle = it }, label = { Text(stringResource(R.string.dex_needle)) }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    Button(
                        enabled = !running && needle.isNotBlank(),
                        onClick = {
                            running = true
                            results = emptyList()
                            scope.launch {
                                val sid = withContext(Dispatchers.IO) { RustOps.contentSearch(listOf(root), needle, 500) }
                                if (sid == 0L) {
                                    running = false
                                    return@launch
                                }
                                val acc = mutableListOf<RustOps.OpEvent.ContentHit>()
                                RustOps.events(sid).collect { ev ->
                                    when (ev) {
                                        is RustOps.OpEvent.ContentHit -> {
                                            acc.add(ev)
                                            withContext(Dispatchers.Main) { results = acc.toList() }
                                        }
                                        is RustOps.OpEvent.Done -> {
                                            searchedFiles = ev.files
                                            running = false
                                        }
                                        is RustOps.OpEvent.Error -> running = false
                                        else -> Unit
                                    }
                                }
                                RustOps.close(sid)
                            }
                        },
                    ) { Text(stringResource(R.string.dex_search)) }
                }
                if (running) {
                    Spacer(Modifier.height(8.dp))
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
                Text(
                    stringResource(R.string.dex_content_results, results.size, searchedFiles),
                    style = MaterialTheme.typography.bodySmall,
                )
                LazyColumn(modifier = Modifier.height(320.dp)) {
                    items(results, key = { it.path + ":" + it.line }) { hit ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    onDismiss()
                                    scope.launch { openPath(context, appState, hit.path) }
                                }
                                .padding(vertical = 6.dp)
                        ) {
                            Text("${hit.path}:${hit.line}", style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(hit.snippet, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                        HorizontalDivider()
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

@Composable
fun DiskAnalyzerDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var root by remember { mutableStateOf(currentRootPath(appState)) }
    var loading by remember { mutableStateOf(false) }
    var entries by remember { mutableStateOf<List<RustOps.ScanEntry>>(emptyList()) }
    var drill by remember { mutableStateOf<String?>(null) }
    var runId by remember { mutableStateOf(0) }

    LaunchedEffect(runId) {
        if (runId == 0) return@LaunchedEffect
        loading = true
        entries = scanAll(listOf(root))
        loading = false
        drill = null
    }

    val base = drill ?: root
    val segments = remember(entries, base) {
        val prefix = if (base.endsWith("/")) base else "$base/"
        val map = LinkedHashMap<String, Long>()
        for (e in entries) {
            if (!e.path.startsWith(prefix) || e.path == base) continue
            val rest = e.path.removePrefix(prefix)
            val head = rest.substringBefore('/')
            val key = prefix + head
            map[key] = (map[key] ?: 0L) + max(0L, e.size)
        }
        map.entries.sortedByDescending { it.value }.take(24)
    }
    val total = segments.sumOf { it.value }.coerceAtLeast(1L)
    val palette = remember {
        listOf(
            Color(0xFF4C8DFF), Color(0xFF39C2A5), Color(0xFFFFB84C), Color(0xFFFF6B81),
            Color(0xFF9B7BFF), Color(0xFF4CD1FF), Color(0xFFFF8A4C), Color(0xFF6BFF8A),
            Color(0xFFC24CFF), Color(0xFF4CFFD1), Color(0xFF8D4CFF), Color(0xFFFF4CC8),
        )
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_analyzer)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 480.dp, max = 720.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(root, { root = it }, label = { Text(stringResource(R.string.dex_root)) }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    Button(onClick = { runId++ }, enabled = !loading) { Text(stringResource(R.string.dex_scan)) }
                }
                if (drill != null) {
                    TextButton(onClick = { drill = File(drill!!).parent }) {
                        Text("Up: ${File(drill!!).parent}")
                    }
                }
                Text(base, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(8.dp))
                if (loading) {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                } else {
                    // Simple slice treemap: proportional horizontal strips.
                    Box(modifier = Modifier.fillMaxWidth().height(220.dp)) {
                        Canvas(modifier = Modifier.fillMaxSize()) {
                            var x = 0f
                            val w = size.width
                            val h = size.height
                            segments.forEachIndexed { idx, (_, sizeBytes) ->
                                val frac = sizeBytes.toFloat() / total.toFloat()
                                val segW = (w * frac).coerceAtLeast(2f)
                                val col = palette[idx % palette.size]
                                drawRect(col, topLeft = Offset(x, 0f), size = Size(segW, h))
                                x += segW
                                if (x >= w) return@forEachIndexed
                            }
                        }
                        Row(modifier = Modifier.fillMaxSize()) {
                            segments.forEachIndexed { idx, (_, sizeBytes) ->
                                val frac = sizeBytes.toFloat() / total.toFloat()
                                Box(
                                    modifier = Modifier
                                        .weight(max(0.01f, frac))
                                        .fillMaxSize()
                                        .clickable {
                                            val seg = segments[idx].key
                                            if (File(seg).isDirectory) drill = seg
                                        },
                                )
                            }
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                LazyColumn(modifier = Modifier.height(240.dp)) {
                    items(segments, key = { it.key }) { (path, sizeBytes) ->
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            val idx = segments.indexOfFirst { it.key == path }
                            Box(Modifier.size(12.dp).background(palette[idx % palette.size]))
                            Spacer(Modifier.width(8.dp))
                            Column(
                                modifier = Modifier.weight(1f).clickable {
                                    if (File(path).isDirectory) drill = path
                                },
                            ) {
                                Text(File(path).name.ifEmpty { path }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text("${(sizeBytes * 100 / total)}% - ${appState.formatSize(sizeBytes)}", style = MaterialTheme.typography.bodySmall)
                            }
                            TextButton(
                                onClick = {
                                    scope.launch {
                                        withContext(Dispatchers.IO) {
                                            File(path).deleteRecursively()
                                        }
                                        runId++
                                    }
                                },
                            ) { Text(stringResource(R.string.dex_delete)) }
                        }
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

@Composable
fun DuplicateFinderDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var root by remember { mutableStateOf(currentRootPath(appState)) }
    var running by remember { mutableStateOf(false) }
    var groups by remember { mutableStateOf<List<RustOps.OpEvent.Group>>(emptyList()) }
    var wasted by remember { mutableStateOf(0L) }
    val selectedLosers = remember { mutableStateMapOf<String, Boolean>() }
    var confirmDelete by remember { mutableStateOf(false) }
    var keepRule by remember { mutableStateOf("first") }
    var preferredFolder by remember { mutableStateOf("") }
    var ruleMenuOpen by remember { mutableStateOf(false) }

    fun applyKeepRule(rule: String = keepRule, folder: String = preferredFolder) {
        val snapshot = groups
        if (snapshot.isEmpty()) return
        scope.launch {
            val mtimes = withContext(Dispatchers.IO) {
                snapshot.flatMap { it.files }.associateWith { path ->
                    runCatching { File(path).lastModified() }.getOrDefault(0L)
                }
            }
            selectedLosers.clear()
            for (group in snapshot) {
                val keeper = when (rule) {
                    "newest" -> group.files.maxByOrNull { mtimes[it] ?: 0L }
                    "oldest" -> group.files.minByOrNull { mtimes[it] ?: 0L }
                    "shortest" -> group.files.minByOrNull { it.length }
                    "longest" -> group.files.maxByOrNull { it.length }
                    "folder" -> group.files.firstOrNull { it.contains(folder, ignoreCase = true) }
                    else -> group.files.firstOrNull()
                } ?: group.files.firstOrNull()
                for (f in group.files) selectedLosers[f] = f != keeper
            }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_dedupe)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 480.dp, max = 700.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(root, { root = it }, label = { Text(stringResource(R.string.dex_root)) }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    Button(
                        enabled = !running,
                        onClick = {
                            running = true
                            groups = emptyList()
                            selectedLosers.clear()
                            scope.launch {
                                val scanId = withContext(Dispatchers.IO) { RustOps.scan(listOf(root)) }
                                if (scanId != 0L) {
                                    RustOps.events(scanId).collect { ev ->
                                        if (ev is RustOps.OpEvent.Done || ev is RustOps.OpEvent.Error) return@collect
                                    }
                                    val did = withContext(Dispatchers.IO) { RustOps.dedupe(scanId, emptyList()) }
                                    if (did != 0L) {
                                        val found = mutableListOf<RustOps.OpEvent.Group>()
                                        RustOps.events(did).collect { ev ->
                                            when (ev) {
                                                is RustOps.OpEvent.Group -> found.add(ev)
                                                is RustOps.OpEvent.Done, is RustOps.OpEvent.Error -> Unit
                                                else -> Unit
                                            }
                                            if (ev is RustOps.OpEvent.Done || ev is RustOps.OpEvent.Error) {
                                                withContext(Dispatchers.Main) {
                                                    groups = found
                                                    wasted = found.sumOf { it.size * (it.files.size - 1).coerceAtLeast(0) }
                                                    found.forEach { g ->
                                                        g.files.drop(1).forEach { selectedLosers[it] = true }
                                                        g.files.firstOrNull()?.let { selectedLosers[it] = false }
                                                    }
                                                }
                                            }
                                        }
                                        RustOps.close(did)
                                    }
                                    RustOps.close(scanId)
                                }
                                running = false
                            }
                        },
                    ) { Text(stringResource(R.string.dex_find_dupes)) }
                }
                if (running) {
                    Spacer(Modifier.height(8.dp))
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
                Text(
                    stringResource(R.string.dex_dupes_summary, groups.size, appState.formatSize(wasted)),
                    style = MaterialTheme.typography.bodySmall,
                )
                if (groups.isNotEmpty()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(R.string.dex_keep_rule), style = MaterialTheme.typography.bodySmall)
                        Spacer(Modifier.width(8.dp))
                        Box {
                            OutlinedButton(onClick = { ruleMenuOpen = true }) { Text(keepRule) }
                            DropdownMenu(expanded = ruleMenuOpen, onDismissRequest = { ruleMenuOpen = false }) {
                                listOf("first", "newest", "oldest", "shortest", "longest", "folder").forEach { rule ->
                                    DropdownMenuItem(text = { Text(rule) }, onClick = {
                                        keepRule = rule
                                        ruleMenuOpen = false
                                    })
                                }
                            }
                        }
                        if (keepRule == "folder") {
                            Spacer(Modifier.width(8.dp))
                            OutlinedTextField(
                                preferredFolder, { preferredFolder = it },
                                label = { Text(stringResource(R.string.dex_preferred_folder)) },
                                singleLine = true, modifier = Modifier.weight(1f),
                            )
                        }
                        Spacer(Modifier.width(8.dp))
                        OutlinedButton(onClick = { applyKeepRule() }) {
                            Text(stringResource(R.string.dex_apply_rule))
                        }
                    }
                }
                LazyColumn(modifier = Modifier.height(300.dp)) {
                    items(groups, key = { it.files.first() }) { group ->
                        Column(modifier = Modifier.padding(vertical = 6.dp)) {
                            Text(
                                "${group.files.size} x ${appState.formatSize(group.size)}",
                                fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
                            )
                            group.files.forEach { path ->
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Checkbox(
                                        checked = selectedLosers[path] == true,
                                        onCheckedChange = { selectedLosers[path] = it },
                                    )
                                    Text(path, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            }
                        }
                        HorizontalDivider()
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = selectedLosers.values.any { it },
                onClick = { confirmDelete = true },
            ) { Text(stringResource(R.string.dex_delete_selected)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )

    if (confirmDelete) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text(stringResource(R.string.dex_delete_selected)) },
            text = { Text(stringResource(R.string.dex_dedupe_confirm)) },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    val targets = selectedLosers.filterValues { it }.keys.toList()
                    scope.launch {
                        withContext(Dispatchers.IO) {
                            targets.forEach { runCatching { File(it).delete() } }
                        }
                        groups = emptyList()
                        selectedLosers.clear()
                    }
                }) { Text(stringResource(R.string.dex_delete)) }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text(stringResource(R.string.dex_cancel)) } },
        )
    }
}

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun TransferCenterDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var src by remember {
        mutableStateOf(
            appState.selectionManager.leadItem?.absolutePath ?: currentRootPath(appState)
        )
    }
    var dst by remember { mutableStateOf(currentRootPath(appState)) }
    var conflict by remember { mutableStateOf("skip") }
    var menuOpen by remember { mutableStateOf(false) }
    val tasks = TransferCenter.tasks

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_transfers)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 480.dp, max = 720.dp)) {
                OutlinedTextField(src, { src = it }, label = { Text(stringResource(R.string.dex_source)) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(8.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(dst, { dst = it }, label = { Text(stringResource(R.string.dex_destination)) }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    ExposedDropdownMenuBox(expanded = menuOpen, onExpandedChange = { menuOpen = it }) {
                        OutlinedTextField(
                            value = conflict,
                            onValueChange = {},
                            readOnly = true,
                            label = { Text(stringResource(R.string.dex_conflict)) },
                            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = menuOpen) },
                            modifier = Modifier.menuAnchor(MenuAnchorType.PrimaryNotEditable).width(150.dp),
                        )
                        ExposedDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                            listOf("skip", "overwrite", "unique").forEach { opt ->
                                DropdownMenuItem(
                                    text = { Text(opt) },
                                    onClick = {
                                        conflict = opt
                                        menuOpen = false
                                    },
                                )
                            }
                        }
                    }
                    Spacer(Modifier.width(8.dp))
                    Button(onClick = { TransferCenter.startCopy(scope, src, dst, conflict) }) {
                        Text(stringResource(R.string.dex_start_copy))
                    }
                }
                Spacer(Modifier.height(12.dp))
                HorizontalDivider()
                LazyColumn(modifier = Modifier.height(300.dp)) {
                    items(tasks, key = { it.sessionId }) { task ->
                        Column(modifier = Modifier.padding(vertical = 8.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(task.label, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(task.status, style = MaterialTheme.typography.bodySmall)
                            }
                            LinearProgressIndicator(
                                progress = { task.progress.coerceIn(0f, 1f) },
                                modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
                            )
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    "${(task.progress * 100).toInt()}% - ${appState.formatSize(task.speedBytesPerSec)}/s" +
                                        (task.etaSeconds?.let { " - ETA ${it}s" } ?: ""),
                                    style = MaterialTheme.typography.bodySmall,
                                    modifier = Modifier.weight(1f),
                                )
                                TextButton(onClick = { task.togglePause() }) {
                                    Text(if (task.paused) stringResource(R.string.dex_resume) else stringResource(R.string.dex_pause))
                                }
                                TextButton(onClick = { task.cancel() }) {
                                    Text(stringResource(R.string.dex_cancel))
                                }
                            }
                            // Speed sparkline of recent samples.
                            if (task.speedHistory.size >= 2) {
                                val maxSpeed = task.speedHistory.maxOrNull()?.coerceAtLeast(1f) ?: 1f
                                Canvas(modifier = Modifier.fillMaxWidth().height(36.dp)) {
                                    var x = 0f
                                    val step = size.width / 59f
                                    task.speedHistory.forEach { v ->
                                        val h = size.height * (v / maxSpeed)
                                        drawRect(
                                            color = Color(0xFF4C8DFF),
                                            topLeft = Offset(x, size.height - h),
                                            size = Size(step.coerceAtLeast(1f), h),
                                        )
                                        x += step
                                    }
                                }
                            }
                        }
                        HorizontalDivider()
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

internal fun apkPackageInfo(context: Context, file: File): PackageInfo? = try {
    val pm = context.packageManager
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        pm.getPackageArchiveInfo(file.absolutePath, PackageManager.PackageInfoFlags.of(0L))
    } else {
        @Suppress("DEPRECATION")
        pm.getPackageArchiveInfo(file.absolutePath, 0)
    }
} catch (_: Exception) {
    null
}

@Composable
fun ApkInspectorSection(file: File) {
    val context = LocalContext.current
    var info by remember(file) { mutableStateOf<PackageInfo?>(null) }
    LaunchedEffect(file) {
        info = withContext(Dispatchers.IO) { apkPackageInfo(context, file) }
    }
    val pi = info ?: return
    val appInfo = pi.applicationInfo
    Column {
        Text(stringResource(R.string.dex_apk_package, pi.packageName), style = MaterialTheme.typography.bodySmall)
        Text(stringResource(R.string.dex_apk_version, pi.versionName ?: "?", pi.longVersionCode), style = MaterialTheme.typography.bodySmall)
        pi.requestedPermissions?.let { perms ->
            Text(stringResource(R.string.dex_apk_permissions, perms.size), style = MaterialTheme.typography.bodySmall, maxLines = 3, overflow = TextOverflow.Ellipsis)
        }
        appInfo?.let {
            Text(
                stringResource(
                    R.string.dex_apk_abi,
                    (it.nativeLibraryDir?.let { d -> File(d).list()?.joinToString(", ") } ?: "-"),
                ),
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

private fun isTextPreview(name: String): Boolean {
    val ext = name.substringAfterLast('.', "").lowercase()
    return ext in setOf("txt", "md", "json", "log", "xml", "kt", "java", "rs", "py", "js", "ts", "html", "css", "csv", "yaml", "yml", "toml", "sh", "c", "h", "cpp", "go")
}

private fun isImageName(name: String): Boolean =
    name.substringAfterLast('.', "").lowercase() in setOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif")

@Composable
fun InstalledAppActions(file: UniversalFile) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var app by remember(file) {
        mutableStateOf<com.troikoss.continuum_explorer.managers.InstalledAppsManager.InstalledApp?>(null)
    }
    LaunchedEffect(file) {
        app = withContext(Dispatchers.IO) {
            com.troikoss.continuum_explorer.managers.InstalledAppsManager.resolveApp(context, file)
        }
    }
    val resolved = app ?: return
    Column {
        Text(
            stringResource(R.string.dex_apk_version, resolved.versionName, resolved.versionCode),
            style = MaterialTheme.typography.bodySmall,
        )
        Text(
            stringResource(R.string.dex_apk_package, resolved.packageName),
            style = MaterialTheme.typography.bodySmall,
        )
        Spacer(Modifier.height(6.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = {
                scope.launch {
                    val destDir = File(
                        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                        "ExtractedApps",
                    )
                    val extracted = withContext(Dispatchers.IO) {
                        com.troikoss.continuum_explorer.managers.InstalledAppsManager.extractApk(
                            context, resolved.packageName, destDir,
                        )
                    }
                    Toast.makeText(
                        context,
                        if (extracted != null) {
                            context.getString(R.string.dex_apk_extracted, extracted)
                        } else {
                            context.getString(R.string.dex_apk_extract_failed)
                        },
                        Toast.LENGTH_LONG,
                    ).show()
                }
            }) { Text(stringResource(R.string.dex_extract_apk)) }
            OutlinedButton(onClick = {
                val intent = context.packageManager.getLaunchIntentForPackage(resolved.packageName)
                if (intent != null) {
                    runCatching { context.startActivity(intent) }
                }
            }) { Text(stringResource(R.string.dex_open_app)) }
            OutlinedButton(onClick = {
                runCatching {
                    context.startActivity(
                        Intent(Intent.ACTION_DELETE, Uri.parse("package:${resolved.packageName}")).apply {
                            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        }
                    )
                }
            }) { Text(stringResource(R.string.dex_uninstall_app)) }
        }
    }
}

@Composable
fun AddToArchiveDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var archivePath by remember {
        mutableStateOf(File(currentRootPath(appState), "archive.zip").absolutePath)
    }
    var status by remember { mutableStateOf("") }
    val targets = remember {
        appState.selectionManager.selectedItems.mapNotNull { it.fileRef }.filter { it.isFile }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_add_to_archive)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 420.dp, max = 600.dp)) {
                Text(
                    targets.joinToString("\n") { it.name },
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = 6,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    archivePath, { archivePath = it },
                    label = { Text(stringResource(R.string.dex_archive_path)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(
                    stringResource(R.string.dex_archive_path_hint),
                    style = MaterialTheme.typography.bodySmall,
                )
                if (status.isNotBlank()) {
                    Spacer(Modifier.height(8.dp))
                    Text(status, style = MaterialTheme.typography.bodySmall)
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = targets.isNotEmpty(),
                onClick = {
                    scope.launch {
                        status = "Adding..."
                        val ok = withContext(Dispatchers.IO) {
                            com.troikoss.continuum_explorer.utils.ZipUtils.addToArchive(
                                context, File(archivePath), targets,
                            )
                        }
                        status = if (ok) "Done: $archivePath" else "Failed to update archive"
                        if (ok) {
                            Toast.makeText(context, status, Toast.LENGTH_LONG).show()
                            onDismiss()
                        }
                    }
                },
            ) { Text(stringResource(R.string.dex_add_to_archive)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

@Composable
fun QuickLookDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val files = appState.selectionManager.allFiles
    var index by remember {
        mutableStateOf(
            files.indexOfFirst { it.absolutePath == appState.selectionManager.leadItem?.absolutePath }
                .coerceAtLeast(0)
        )
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    // Clamp for display if the listing changed underneath us.
    val safeIndex = if (files.isEmpty()) 0 else index.coerceIn(0, files.lastIndex)
    val current: UniversalFile? = files.getOrNull(safeIndex)
    var textPreview by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(current?.absolutePath) {
        textPreview = null
        val f = current?.fileRef ?: return@LaunchedEffect
        if (!current.isDirectory && isTextPreview(current.name)) {
            textPreview = withContext(Dispatchers.IO) {
                runCatching {
                    val bytes = f.readBytes().take(64 * 1024).toByteArray()
                    String(bytes)
                }.getOrNull()
            }
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth(0.82f)
                .height(520.dp)
                .background(MaterialTheme.colorScheme.surface)
                .focusRequester(focus)
                .focusable()
                .onKeyEvent { ev ->
                    if (ev.type != KeyEventType.KeyDown) return@onKeyEvent false
                    when (ev.key) {
                        Key.DirectionDown, Key.PageDown -> {
                            if (files.isNotEmpty()) index = (index + 1) % files.size
                            true
                        }
                        Key.DirectionUp, Key.PageUp -> {
                            if (files.isNotEmpty()) index = (index - 1 + files.size) % files.size
                            true
                        }
                        Key.Escape -> {
                            onDismiss(); true
                        }
                        else -> false
                    }
                }
                .padding(16.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    current?.name ?: stringResource(R.string.dex_no_selection),
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                IconButton(onClick = {
                    if (files.isNotEmpty()) index = (index - 1 + files.size) % files.size
                }) { Icon(Icons.Default.KeyboardArrowUp, contentDescription = stringResource(R.string.dex_previous)) }
                IconButton(onClick = {
                    if (files.isNotEmpty()) index = (index + 1) % files.size
                }) { Icon(Icons.Default.KeyboardArrowDown, contentDescription = stringResource(R.string.dex_next)) }
                IconButton(onClick = onDismiss) {
                    Icon(Icons.Default.Close, contentDescription = stringResource(R.string.dex_close))
                }
            }
            HorizontalDivider()
            if (current == null) {
                Text(stringResource(R.string.dex_no_selection))
            } else {
                val f = current.fileRef
                Column(
                    modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()),
                ) {
                    when {
                        !current.isDirectory && f != null && isImageName(current.name) -> {
                            AsyncImage(
                                model = f,
                                contentDescription = current.name,
                                modifier = Modifier.fillMaxWidth().height(340.dp),
                            )
                        }
                        !current.isDirectory && textPreview != null -> {
                            Text(
                                textPreview!!,
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodySmall,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        else -> {
                            if (f != null) {
                                AsyncImage(
                                    model = f,
                                    contentDescription = current.name,
                                    modifier = Modifier.size(220.dp),
                                )
                            }
                        }
                    }
                    Spacer(Modifier.height(8.dp))
                    if (current.name.lowercase().endsWith(".apk") && f != null) {
                        ApkInspectorSection(f)
                    }
                    Text(current.absolutePath, style = MaterialTheme.typography.bodySmall)
                    if (!current.isDirectory) {
                        Text("${appState.formatSize(current.length)} - ${appState.formatDate(current.lastModified)}", style = MaterialTheme.typography.bodySmall)
                    }
                }
                Row(horizontalArrangement = Arrangement.End, modifier = Modifier.fillMaxWidth()) {
                    TextButton(onClick = {
                        onDismiss()
                        scope.launch { openPath(context, appState, current.absolutePath) }
                    }) { Text(stringResource(R.string.dex_open)) }
                    TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) }
                }
            }
        }
    }
}

@Composable
fun BatchRenameDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val targets = remember {
        val sel = appState.selectionManager.selectedItems.toList()
        if (sel.isNotEmpty()) sel else listOfNotNull(appState.selectionManager.leadItem)
    }
    var mode by remember { mutableStateOf(0) } // 0 find/replace, 1 regex, 2 numbering
    var find by remember { mutableStateOf("") }
    var replace by remember { mutableStateOf("") }
    var prefix by remember { mutableStateOf("") }
    var startNum by remember { mutableStateOf("1") }
    var padding by remember { mutableStateOf("2") }
    var lastBatch by remember { mutableStateOf<List<Pair<String, String>>>(emptyList()) }
    var status by remember { mutableStateOf("") }

    fun previewName(item: UniversalFile, position: Int): String {
        val ext = item.name.substringAfterLast('.', "")
        val stem = if (ext.isEmpty()) item.name else item.name.dropLast(ext.length + 1)
        return when (mode) {
            0 -> item.name.replace(find, replace)
            1 -> {
                if (find.isBlank()) item.name else runCatching {
                    Regex(find).replace(item.name, replace)
                }.getOrDefault(item.name)
            }
            else -> {
                val n = (startNum.toIntOrNull() ?: 1) + position
                val w = padding.toIntOrNull()?.coerceIn(1, 6) ?: 2
                val num = n.toString().padStart(w, '0')
                val exifDate = item.fileRef?.let { f ->
                    runCatching {
                        ExifInterface(f.absolutePath)
                            .getAttribute(ExifInterface.TAG_DATETIME_ORIGINAL)
                    }.getOrNull()
                }
                val stamp = SimpleDateFormat("yyyyMMdd", Locale.US).format(
                    exifDate?.let {
                        runCatching {
                            SimpleDateFormat("yyyy:MM:dd HH:mm:ss", Locale.US).parse(it)?.time
                        }.getOrNull()
                    } ?: item.lastModified
                )
                var result = prefix
                    .replace("{n}", num)
                    .replace("{name}", stem)
                    .replace("{ext}", ext)
                    .replace("{date}", stamp)
                if (ext.isNotEmpty()) result = "$result.$ext"
                result
            }
        }
    }

    val rows = targets.mapIndexed { i, item -> item to previewName(item, i) }
    val hasChanges = rows.any { (item, newName) -> newName != item.name && newName.isNotBlank() }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_batch_rename)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 480.dp, max = 700.dp)) {
                Row {
                    listOf(
                        R.string.dex_mode_find_replace to 0,
                        R.string.dex_mode_regex to 1,
                        R.string.dex_mode_numbering to 2,
                    ).forEach { (label, value) ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(selected = mode == value, onClick = { mode = value })
                            Text(stringResource(label))
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                when (mode) {
                    0 -> Row {
                        OutlinedTextField(find, { find = it }, label = { Text(stringResource(R.string.dex_find)) }, singleLine = true, modifier = Modifier.weight(1f))
                        Spacer(Modifier.width(8.dp))
                        OutlinedTextField(replace, { replace = it }, label = { Text(stringResource(R.string.dex_replace)) }, singleLine = true, modifier = Modifier.weight(1f))
                    }
                    1 -> Row {
                        OutlinedTextField(find, { find = it }, label = { Text(stringResource(R.string.dex_regex)) }, singleLine = true, modifier = Modifier.weight(1f))
                        Spacer(Modifier.width(8.dp))
                        OutlinedTextField(replace, { replace = it }, label = { Text(stringResource(R.string.dex_replace)) }, singleLine = true, modifier = Modifier.weight(1f))
                    }
                    else -> Column {
                        Text(stringResource(R.string.dex_numbering_tokens), style = MaterialTheme.typography.bodySmall)
                        Row {
                            OutlinedTextField(prefix, { prefix = it }, label = { Text(stringResource(R.string.dex_prefix)) }, singleLine = true, modifier = Modifier.weight(1f))
                            Spacer(Modifier.width(8.dp))
                            OutlinedTextField(startNum, { startNum = it }, label = { Text("Start") }, singleLine = true, modifier = Modifier.width(90.dp))
                            Spacer(Modifier.width(8.dp))
                            OutlinedTextField(padding, { padding = it }, label = { Text(stringResource(R.string.dex_padding)) }, singleLine = true, modifier = Modifier.width(90.dp))
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                if (status.isNotBlank()) Text(status, style = MaterialTheme.typography.bodySmall)
                LazyColumn(modifier = Modifier.height(260.dp)) {
                    items(rows, key = { it.first.absolutePath }) { (item, newName) ->
                        Row(modifier = Modifier.padding(vertical = 4.dp)) {
                            Text(item.name, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(" -> ", style = MaterialTheme.typography.bodySmall)
                            Text(
                                newName,
                                modifier = Modifier.weight(1f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                color = if (newName == item.name) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
                            )
                        }
                        HorizontalDivider()
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = hasChanges,
                onClick = {
                    scope.launch {
                        val results = withContext(Dispatchers.IO) {
                            val done = mutableListOf<Pair<String, String>>()
                            var failures = 0
                            for ((item, newName) in rows) {
                                if (newName == item.name || newName.isBlank()) continue
                                val file = item.fileRef ?: run { failures++; continue }
                                val dest = File(file.parentFile, newName)
                                if (dest.exists() || !file.renameTo(dest)) failures++ else done.add(file.absolutePath to dest.absolutePath)
                            }
                            done to failures
                        }
                        lastBatch = results.first
                        status = "Renamed ${results.first.size}, failed ${results.second}"
                        if (results.first.isNotEmpty()) {
                            Toast.makeText(context, status, Toast.LENGTH_LONG).show()
                        }
                    }
                },
            ) { Text(stringResource(R.string.dex_apply_rename)) }
        },
        dismissButton = {
            Row {
                if (lastBatch.isNotEmpty()) {
                    TextButton(onClick = {
                        val batch = lastBatch
                        scope.launch {
                            withContext(Dispatchers.IO) {
                                batch.asReversed().forEach { (oldPath, newPath) ->
                                    runCatching { File(newPath).renameTo(File(oldPath)) }
                                }
                            }
                            lastBatch = emptyList()
                            status = "Undone"
                        }
                    }) { Text(stringResource(R.string.dex_undo)) }
                }
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) }
            }
        },
    )
}

@Composable
fun FolderDiffDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var left by remember { mutableStateOf(currentRootPath(appState)) }
    var right by remember { mutableStateOf(File(left).parent ?: left) }
    var useHash by remember { mutableStateOf(false) }
    var running by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<org.json.JSONObject?>(null) }
    var status by remember { mutableStateOf("") }
    var sizes by remember { mutableStateOf<Map<String, Long>>(emptyMap()) }

    fun relList(key: String): List<String> {
        val arr = result?.optJSONArray(key) ?: return emptyList()
        return List(arr.length()) { arr.optString(it) }
    }

    // Side-by-side rows: union of every relative path, with its status.
    data class DiffRow(val rel: String, val kind: String, val leftSize: Long, val rightSize: Long)
    val rows = remember(result, sizes) {
        val res = result
        if (res == null) {
            emptyList()
        } else {
            fun arr(key: String): List<String> {
                val a = res.optJSONArray(key) ?: return emptyList()
                return List(a.length()) { a.optString(it) }
            }
            val byRel = sortedMapOf<String, String>()
            arr("same").forEach { byRel[it] = "same" }
            arr("modified").forEach { byRel[it] = "modified" }
            arr("new").forEach { byRel[it] = "new" }
            arr("missing").forEach { byRel[it] = "missing" }
            byRel.entries.map { (rel, kind) ->
                DiffRow(
                    rel = rel,
                    kind = kind,
                    leftSize = sizes["L:$rel"] ?: -1L,
                    rightSize = sizes["R:$rel"] ?: -1L,
                )
            }
        }
    }

    LaunchedEffect(result) {
        val res = result ?: return@LaunchedEffect
        val allRels = listOf("same", "modified", "new", "missing").flatMap { key ->
            val a = res.optJSONArray(key) ?: return@flatMap emptyList()
            List(a.length()) { a.optString(it) }
        }
        if (allRels.isEmpty()) return@LaunchedEffect
        sizes = withContext(Dispatchers.IO) {
            val map = HashMap<String, Long>()
            for (rel in allRels) {
                map["L:$rel"] = File(left, rel).let { if (it.isFile) it.length() else -1L }
                map["R:$rel"] = File(right, rel).let { if (it.isFile) it.length() else -1L }
            }
            map
        }
    }

    fun copyChain(files: List<String>, srcRoot: String, dstRoot: String, done: () -> Unit) {
        var i = 0
        fun next() {
            if (i >= files.size) {
                done()
                return
            }
            val rel = files[i++]
            val srcFile = File(srcRoot, rel)
            val dstDir = File(dstRoot, srcFile.parentFile?.let { it.relativeTo(File(srcRoot)) }?.path ?: "")
            val sid = RustOps.copy(srcFile.absolutePath, dstDir.absolutePath, "overwrite")
            if (sid == 0L) {
                next()
                return
            }
            scope.launch {
                RustOps.events(sid).collect { ev ->
                    if (ev is RustOps.OpEvent.Done || ev is RustOps.OpEvent.Error) {
                        RustOps.close(sid)
                        next()
                    }
                }
            }
        }
        next()
    }

    fun existingFiles(rels: List<String>, root: String): List<String> =
        rels.filter { File(root, it).isFile }

    fun mirror(fromLeft: Boolean) {
        // left->right copies files only in left ("missing") + modified;
        // right->left copies files only in right ("new") + modified.
        val rels = if (fromLeft) relList("missing") + relList("modified") else relList("new") + relList("modified")
        val srcRoot = if (fromLeft) left else right
        val dstRoot = if (fromLeft) right else left
        val files = existingFiles(rels, srcRoot)
        status = "Mirroring ${files.size} files..."
        copyChain(files, srcRoot, dstRoot) {
            status = "Mirrored ${files.size} files"
        }
    }

    fun twoWaySync() {
        val toRight = existingFiles(relList("missing") + relList("modified"), left)
        val toLeft = existingFiles(relList("new") + relList("modified"), right)
        status = "Two-way sync: ${toRight.size + toLeft.size} files..."
        copyChain(toRight, left, right) {
            copyChain(toLeft, right, left) {
                status = "Two-way sync complete (${toRight.size} -> right, ${toLeft.size} -> left)"
            }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_diff)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 480.dp, max = 720.dp)) {
                OutlinedTextField(left, { left = it }, label = { Text(stringResource(R.string.dex_left)) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(right, { right = it }, label = { Text(stringResource(R.string.dex_right)) }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(useHash, { useHash = it })
                    Text(stringResource(R.string.dex_use_hash))
                    Spacer(Modifier.width(12.dp))
                    Button(
                        enabled = !running,
                        onClick = {
                            running = true
                            status = ""
                            scope.launch {
                                val sid = withContext(Dispatchers.IO) { RustOps.diff(left, right, useHash) }
                                if (sid == 0L) {
                                    running = false
                                    return@launch
                                }
                                RustOps.events(sid).collect { ev ->
                                    if (ev is RustOps.OpEvent.Done || ev is RustOps.OpEvent.Error) {
                                        result = withContext(Dispatchers.IO) { RustOps.resultJson(sid) }
                                        running = false
                                    }
                                }
                                RustOps.close(sid)
                            }
                        },
                    ) { Text(stringResource(R.string.dex_compare)) }
                }
                if (running) LinearProgressIndicator(Modifier.fillMaxWidth())
                if (status.isNotBlank()) Text(status, style = MaterialTheme.typography.bodySmall)
                Row(modifier = Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    Text(stringResource(R.string.dex_diff_left_col), modifier = Modifier.weight(1f), fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold)
                    Text("  ", style = MaterialTheme.typography.bodySmall)
                    Text(stringResource(R.string.dex_diff_right_col), modifier = Modifier.weight(1f), fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold)
                }
                LazyColumn(modifier = Modifier.height(280.dp)) {
                    items(rows, key = { it.rel }) { row ->
                        Row(modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(File(row.rel).name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    if (row.leftSize >= 0) appState.formatSize(row.leftSize) else "-",
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                            Text(
                                when (row.kind) {
                                    "same" -> "="
                                    "modified" -> "~"
                                    "new" -> "R"
                                    else -> "L"
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.primary,
                            )
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    if (row.kind == "missing") "-" else File(row.rel).name,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    if (row.rightSize >= 0) appState.formatSize(row.rightSize) else "-",
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                        }
                        HorizontalDivider()
                    }
                }
                if (result != null) {
                    Text(
                        stringResource(
                            R.string.dex_diff_summary,
                            relList("same").size,
                            relList("modified").size,
                            relList("new").size,
                            relList("missing").size,
                        ),
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        },
        confirmButton = {
            Row {
                TextButton(enabled = result != null, onClick = { mirror(true) }) { Text(stringResource(R.string.dex_mirror_right)) }
                TextButton(enabled = result != null, onClick = { mirror(false) }) { Text(stringResource(R.string.dex_mirror_left)) }
                TextButton(enabled = result != null, onClick = { twoWaySync() }) { Text(stringResource(R.string.dex_diff_two_way)) }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

private fun localIpv4(): String? = runCatching {
    val ifaces = NetworkInterface.getNetworkInterfaces().toList()
    var fallback: String? = null
    for (iface in ifaces) {
        if (!iface.isUp || iface.isLoopback) continue
        for (addr in iface.inetAddresses.toList()) {
            if (addr is Inet4Address && !addr.isLoopbackAddress) {
                val host = addr.hostAddress ?: continue
                if (iface.name.startsWith("wlan") || iface.name.startsWith("eth")) return host
                if (fallback == null) fallback = host
            }
        }
    }
    fallback
}.getOrNull()

private fun qrBitmap(text: String, sizePx: Int = 512): Bitmap? = try {
    val matrix = com.google.zxing.qrcode.QRCodeWriter().encode(text, com.google.zxing.BarcodeFormat.QR_CODE, sizePx, sizePx)
    val bmp = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.RGB_565)
    for (x in 0 until sizePx) {
        for (y in 0 until sizePx) {
            bmp.setPixel(x, y, if (matrix[x, y]) android.graphics.Color.BLACK else android.graphics.Color.WHITE)
        }
    }
    bmp
} catch (_: Exception) {
    null
}

@Composable
fun LanShareDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var running by remember { mutableStateOf(false) }
    var url by remember { mutableStateOf("") }
    var qr by remember { mutableStateOf<Bitmap?>(null) }
    val root = remember { currentRootPath(appState) }

    fun stop() {
        scope.launch(Dispatchers.IO) { RustBridge.lanStop() }
        running = false
        url = ""
        qr = null
    }

    DisposableEffect(Unit) {
        onDispose { if (running) RustBridge.lanStop() }
    }

    AlertDialog(
        onDismissRequest = { if (running) stop(); onDismiss() },
        title = { Text(stringResource(R.string.dex_lan_share)) },
        text = {
            Column {
                Text(root, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(8.dp))
                if (!running) {
                    Text(stringResource(R.string.dex_lan_hint))
                } else {
                    Text(url, style = MaterialTheme.typography.titleMedium)
                    Spacer(Modifier.height(8.dp))
                    qr?.let { bmp ->
                        androidx.compose.foundation.Image(
                            bitmap = bmp.asImageBitmap(),
                            contentDescription = stringResource(R.string.dex_lan_share),
                            modifier = Modifier.size(220.dp),
                        )
                    }
                    Spacer(Modifier.height(8.dp))
                    OutlinedButton(onClick = {
                        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                        clipboard.setPrimaryClip(android.content.ClipData.newPlainText("Continuum Share", url))
                        Toast.makeText(context, R.string.dex_lan_copied, Toast.LENGTH_SHORT).show()
                    }) { Text(stringResource(R.string.dex_copy_url)) }
                }
            }
        },
        confirmButton = {
            if (running) {
                TextButton(onClick = { stop() }) { Text(stringResource(R.string.dex_stop_share)) }
            } else {
                TextButton(onClick = {
                    scope.launch {
                        val port = withContext(Dispatchers.IO) { RustBridge.lanStart(root, 0) }
                        if (port > 0) {
                            val ip = withContext(Dispatchers.IO) { localIpv4() } ?: "this-device"
                            url = "http://$ip:$port/"
                            qr = withContext(Dispatchers.Default) { qrBitmap(url) }
                            running = true
                        } else {
                            Toast.makeText(context, R.string.dex_lan_failed, Toast.LENGTH_LONG).show()
                        }
                    }
                }) { Text(stringResource(R.string.dex_start_share)) }
            }
        },
        dismissButton = { TextButton(onClick = { if (running) stop(); onDismiss() }) { Text(stringResource(R.string.dex_close)) } },
    )
}

data class DexCommand(val title: String, val shortcut: String, val action: () -> Unit)

@Composable
fun CommandPaletteDialog(
    appState: FileExplorerState,
    onDialog: (DexDialog) -> Unit,
    onToggleDualPane: () -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    var query by remember { mutableStateOf("") }
    val commands = remember(appState) {
        listOf(
            DexCommand("Instant Search", "Ctrl+P") { onDialog(DexDialog.InstantSearch) },
            DexCommand("Content Search", "") { onDialog(DexDialog.ContentSearch) },
            DexCommand("Disk Usage Analyzer", "") { onDialog(DexDialog.DiskAnalyzer) },
            DexCommand("Duplicate Finder", "") { onDialog(DexDialog.DuplicateFinder) },
            DexCommand("Transfer Center (copy queue)", "") { onDialog(DexDialog.TransferCenter) },
            DexCommand("Quick Look preview", "Space") { onDialog(DexDialog.QuickLook) },
            DexCommand("Batch Rename", "") { onDialog(DexDialog.BatchRename) },
            DexCommand("Folder Diff and Sync", "") { onDialog(DexDialog.FolderDiff) },
            DexCommand("Share over Wi-Fi (LAN)", "") { onDialog(DexDialog.LanShare) },
            DexCommand("Toggle Dual Pane", "Ctrl+Shift+V") { onToggleDualPane() },
            DexCommand("Download Hub", "") { onDialog(DexDialog.DownloadHub) },
            DexCommand("Auto-Sorter Rules", "") { onDialog(DexDialog.AutoSorter) },
            DexCommand("Add selected to archive", "") { onDialog(DexDialog.AddToArchive) },
            DexCommand("Installed apps", "") { appState.navigateTo(null, null, libraryItem = com.troikoss.continuum_explorer.model.LibraryItem.InstalledApps) },
            DexCommand("Go to Downloads", "") {
                val dir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
                if (!dir.exists()) dir.mkdirs()
                appState.navigateTo(dir, null, newRoot = Environment.getExternalStorageDirectory())
            },
            DexCommand("Go to Home", "") {
                appState.navigateTo(null, null, libraryItem = com.troikoss.continuum_explorer.model.LibraryItem.Home)
            },
        )
    }
    val filtered = commands.filter {
        query.isBlank() || it.title.contains(query, ignoreCase = true)
    }
    val listState = rememberLazyListState()
    var highlighted by remember { mutableStateOf(0) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    Dialog(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .widthIn(min = 440.dp, max = 620.dp)
                .background(MaterialTheme.colorScheme.surface)
                .focusRequester(focus)
                .focusable()
                .onKeyEvent { ev ->
                    if (ev.type != KeyEventType.KeyDown) return@onKeyEvent false
                    when (ev.key) {
                        Key.DirectionDown -> {
                            if (filtered.isNotEmpty()) highlighted = (highlighted + 1) % filtered.size
                            true
                        }
                        Key.DirectionUp -> {
                            if (filtered.isNotEmpty()) highlighted = (highlighted - 1 + filtered.size) % filtered.size
                            true
                        }
                        Key.Enter -> {
                            filtered.getOrNull(highlighted)?.let { cmd ->
                                onDismiss()
                                cmd.action()
                            }
                            true
                        }
                        Key.Escape -> {
                            onDismiss(); true
                        }
                        else -> false
                    }
                }
                .padding(16.dp),
        ) {
            OutlinedTextField(
                value = query,
                onValueChange = {
                    query = it
                    highlighted = 0
                },
                singleLine = true,
                label = { Text(stringResource(R.string.dex_palette_hint)) },
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(8.dp))
            LazyColumn(state = listState, modifier = Modifier.height(340.dp)) {
                items(filtered.size) { idx ->
                    val cmd = filtered[idx]
                    val active = idx == highlighted
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(if (active) MaterialTheme.colorScheme.primaryContainer else Color.Transparent)
                            .clickable {
                                onDismiss()
                                cmd.action()
                            }
                            .padding(horizontal = 8.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(cmd.title, modifier = Modifier.weight(1f))
                        if (cmd.shortcut.isNotBlank()) {
                            Text(cmd.shortcut, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
            }
            Text(
                stringResource(R.string.dex_palette_hint2),
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

@Composable
fun DownloadHubDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var entries by remember { mutableStateOf<List<Triple<String, String, String>>>(emptyList()) }
    var remoteJobs by remember { mutableStateOf<List<com.troikoss.continuum_explorer.managers.DownloadIpc.RemoteJob>>(emptyList()) }
    var origins by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var localFiles by remember { mutableStateOf<List<UniversalFile>>(emptyList()) }

    // Live browser jobs (IPC client): poll while the hub is open; an
    // absent provider simply yields an empty list.
    LaunchedEffect(Unit) {
        while (true) {
            val jobs = withContext(Dispatchers.IO) {
                com.troikoss.continuum_explorer.managers.DownloadIpc.queryJobs(context)
            }
            remoteJobs = jobs
            origins = jobs.associate { it.filename to it.originUrl }
            delay(1500)
        }
    }

    LaunchedEffect(Unit) {
        entries = withContext(Dispatchers.IO) {
            val out = mutableListOf<Triple<String, String, String>>()
            try {
                val dm = context.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
                val query = DownloadManager.Query()
                dm.query(query)?.use { cursor ->
                    val tIdx = cursor.getColumnIndex(DownloadManager.COLUMN_TITLE)
                    val uIdx = cursor.getColumnIndex(DownloadManager.COLUMN_URI)
                    val sIdx = cursor.getColumnIndex(DownloadManager.COLUMN_STATUS)
                    val bIdx = cursor.getColumnIndex(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR)
                    val tbIdx = cursor.getColumnIndex(DownloadManager.COLUMN_TOTAL_SIZE_BYTES)
                    while (cursor.moveToNext()) {
                        val title = if (tIdx >= 0) cursor.getString(tIdx) ?: "?" else "?"
                        val uri = if (uIdx >= 0) cursor.getString(uIdx) ?: "" else ""
                        val st = if (sIdx >= 0) cursor.getInt(sIdx) else -1
                        val status = when (st) {
                            DownloadManager.STATUS_SUCCESSFUL -> "Done"
                            DownloadManager.STATUS_RUNNING -> "Running"
                            DownloadManager.STATUS_PAUSED -> "Paused"
                            DownloadManager.STATUS_PENDING -> "Pending"
                            DownloadManager.STATUS_FAILED -> "Failed"
                            else -> "?"
                        }
                        val got = if (bIdx >= 0) cursor.getLong(bIdx) else 0L
                        val total = if (tbIdx >= 0) cursor.getLong(tbIdx) else -1L
                        out.add(Triple(title, uri, "$status - $got/$total"))
                    }
                }
            } catch (_: Exception) {
            }
            out
        }
        localFiles = withContext(Dispatchers.IO) {
            com.troikoss.continuum_explorer.managers.DownloadsManager.getDownloadsFiles(context)
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_download_hub)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 440.dp, max = 640.dp)) {
                Text(stringResource(R.string.dex_download_hub_hint), style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.height(8.dp))
                LazyColumn(modifier = Modifier.height(360.dp)) {
                    if (remoteJobs.isNotEmpty()) {
                        item {
                            Text(
                                stringResource(R.string.dex_browser_downloads),
                                fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
                            )
                        }
                        items(remoteJobs, key = { "job-" + it.id }) { job ->
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable {
                                        if (job.originUrl.isNotBlank()) {
                                            com.troikoss.continuum_explorer.managers.DownloadIpc.openSourcePage(context, job.originUrl)
                                        }
                                    }
                                    .padding(vertical = 6.dp),
                            ) {
                                Text(job.filename.ifBlank { job.originUrl }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    "${job.state} - ${(job.progress * 100).toInt()}% - ${appState.formatSize(job.speedBytesPerSec)}/s",
                                    style = MaterialTheme.typography.bodySmall,
                                )
                                LinearProgressIndicator(
                                    progress = { job.progress.coerceIn(0f, 1f) },
                                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                                )
                            }
                            HorizontalDivider()
                        }
                    }
                    items(entries, key = { it.second }) { (title, uri, status) ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    if (uri.isNotBlank()) {
                                        runCatching {
                                            context.startActivity(
                                                Intent(Intent.ACTION_VIEW).apply {
                                                    setDataAndType(Uri.parse(uri), "*/*")
                                                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                                                }
                                            )
                                        }
                                    }
                                }
                                .padding(vertical = 6.dp),
                        ) {
                            Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(status, style = MaterialTheme.typography.bodySmall)
                        }
                        HorizontalDivider()
                    }
                    if (localFiles.isNotEmpty()) {
                        item { Spacer(Modifier.height(8.dp)); Text(stringResource(R.string.dex_downloads_folder), fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold) }
                        items(localFiles, key = { "local-" + it.absolutePath }) { file ->
                            Column(modifier = Modifier.padding(vertical = 2.dp)) {
                                Text(
                                    file.name,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            onDismiss()
                                            openFile(context, file, siblings = localFiles)
                                        }
                                        .padding(vertical = 4.dp),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                val origin = origins[file.name]
                                if (origin != null) {
                                    val host = com.troikoss.continuum_explorer.managers.DownloadIpc.hostOf(origin)
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Text(
                                            stringResource(R.string.dex_downloaded_from, host ?: origin),
                                            style = MaterialTheme.typography.bodySmall,
                                            modifier = Modifier.weight(1f),
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        TextButton(onClick = {
                                            com.troikoss.continuum_explorer.managers.DownloadIpc.openSourcePage(context, origin)
                                        }) { Text(stringResource(R.string.dex_open_source_page)) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

@Composable
fun AutoSorterDialog(appState: FileExplorerState, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var enabled by remember { mutableStateOf(AutoSorter.isEnabled(context)) }
    var rules by remember { mutableStateOf(AutoSorter.load(context)) }
    var newPattern by remember { mutableStateOf("") }
    var newFolder by remember { mutableStateOf("") }
    var newKind by remember { mutableStateOf("ext") }
    var kindMenu by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf("") }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.dex_autosorter)) },
        text = {
            Column(modifier = Modifier.widthIn(min = 440.dp, max = 640.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Switch(checked = enabled, onCheckedChange = {
                        enabled = it
                        AutoSorter.setEnabled(context, it)
                    })
                    Spacer(Modifier.width(8.dp))
                    Text(stringResource(R.string.dex_autosorter_enable))
                }
                Text(stringResource(R.string.dex_autosorter_hint), style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.height(8.dp))
                LazyColumn(modifier = Modifier.height(180.dp)) {
                    items(rules, key = { it.pattern + it.folder }) { rule ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("${rule.kind}: ${rule.pattern} -> ${rule.folder}", modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                            TextButton(onClick = {
                                rules = rules.filterNot { it == rule }
                                AutoSorter.save(context, rules)
                            }) { Text(stringResource(R.string.dex_delete)) }
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(newPattern, { newPattern = it }, label = { Text(stringResource(R.string.dex_rule_pattern)) }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    OutlinedTextField(newFolder, { newFolder = it }, label = { Text(stringResource(R.string.dex_rule_folder)) }, singleLine = true, modifier = Modifier.weight(1f))
                    Spacer(Modifier.width(8.dp))
                    Box {
                        OutlinedButton(onClick = { kindMenu = true }) { Text(newKind) }
                        DropdownMenu(expanded = kindMenu, onDismissRequest = { kindMenu = false }) {
                            listOf("ext", "keyword", "domain").forEach { k ->
                                DropdownMenuItem(text = { Text(k) }, onClick = {
                                    newKind = k
                                    kindMenu = false
                                })
                            }
                        }
                    }
                }
                TextButton(onClick = {
                    if (newPattern.isNotBlank() && newFolder.isNotBlank()) {
                        rules = rules + AutoSorter.Rule(newKind, newPattern.trim(), newFolder.trim())
                        AutoSorter.save(context, rules)
                        newPattern = ""
                    }
                }) { Text(stringResource(R.string.dex_add_rule)) }
                if (status.isNotBlank()) Text(status, style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            TextButton(onClick = {
                scope.launch {
                    val moved = withContext(Dispatchers.IO) { AutoSorter.applyNow(context) }
                    status = "Moved $moved files"
                    Toast.makeText(context, status, Toast.LENGTH_LONG).show()
                }
            }) { Text(stringResource(R.string.dex_apply_now)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.dex_close)) } },
    )
}

/** Renders the currently open DeX dialog, if any. */
@Composable
fun DeXDialogHost(
    dialog: DexDialog?,
    appState: FileExplorerState,
    onDialog: (DexDialog?) -> Unit,
    onToggleDualPane: () -> Unit,
) {
    when (dialog) {
        DexDialog.InstantSearch -> InstantSearchDialog(appState) { onDialog(null) }
        DexDialog.ContentSearch -> ContentSearchDialog(appState) { onDialog(null) }
        DexDialog.DiskAnalyzer -> DiskAnalyzerDialog(appState) { onDialog(null) }
        DexDialog.DuplicateFinder -> DuplicateFinderDialog(appState) { onDialog(null) }
        DexDialog.TransferCenter -> TransferCenterDialog(appState) { onDialog(null) }
        DexDialog.QuickLook -> QuickLookDialog(appState) { onDialog(null) }
        DexDialog.BatchRename -> BatchRenameDialog(appState) { onDialog(null) }
        DexDialog.FolderDiff -> FolderDiffDialog(appState) { onDialog(null) }
        DexDialog.LanShare -> LanShareDialog(appState) { onDialog(null) }
        DexDialog.CommandPalette -> CommandPaletteDialog(appState, onDialog = { onDialog(it) }, onToggleDualPane = onToggleDualPane) { onDialog(null) }
        DexDialog.DownloadHub -> DownloadHubDialog(appState) { onDialog(null) }
        DexDialog.AutoSorter -> AutoSorterDialog(appState) { onDialog(null) }
        DexDialog.AddToArchive -> AddToArchiveDialog(appState) { onDialog(null) }
        null -> Unit
    }
}
