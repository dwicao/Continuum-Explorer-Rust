# Architecture audit & wave-4 design (DeX desktop file manager)

Date: wave 4 (`v10.1-rust4`, versionCode 56). Author: principal-architect pass
over the post-wave-3 codebase (`master` at `265ad38`).

## Fase 1 — Audit findings

### Boundary Kotlin <-> Rust (the bottleneck)

Before wave 4 the FFI surface was 43 **synchronous** JNI calls: every search,
copy, and scan blocked a Kotlin thread to completion. There was no streaming,
no cancellation token crossing the boundary, and no progress events for
anything except the Kotlin-side `FileOperationsManager` queue in
`PopUpManager.kt` (which reported speed but could not pause). Any
"Transfer Center / instant search / analyzer" feature needed a streaming
primitive first, so wave 4 starts with one (see below).

### VFS state

The "VFS" is Kotlin-side: `StorageProvider` implementations (Local, SAF,
Shizuku, Archive, FTP/SFTP/WebDAV networks) behind a single
`UniversalFile` model (`provider` + `providerId` identity, with legacy
accessors `fileRef`/`documentFileRef`). Rust crates receive **plain paths**
for local work only; SAF/Shizuku/network items never enter the Rust engine.
This is the right seam and wave 4 keeps it: new Rust ops only ever see local
absolute paths, and the UI layer decides routing.

### What already existed (no need to rebuild)

- Tabs, multi-window, Details pane/bar, recycle bin, text editor, PDF
  viewer, archive browsing (`.zip`/`.7z` via `ZipUtils` + Rust engines).
- `ShizukuProvider` already reads/writes `/Android/data` via the Shizuku
  user service (see the `MODE_WRITE` fallback comment in
  `ShizukuProvider.kt`) — Pilar-3 item 10 is therefore **already satisfied**
  by the existing provider; wave 4 changes nothing there.
- `DownloadsManager` + system `DownloadManager` queries, `RustBridge`
  optional-engine pattern with verbatim Kotlin fallbacks, FileProvider
  (`${applicationId}.provider`, cache path) for the updater and share flows.
- The sibling GeckoView browser / `misterdownloadmanager` core was searched
  for in the workspace (`/storage/emulated/0/Projects`, incl. Dextop
  checkouts): **no crate or IPC surface with that name exists there**. The
  Download Hub therefore integrates through the two surfaces that do exist:
  Android's `DownloadManager` (system downloads, incl. browser-initiated
  ones) and the public Downloads folder listing. If the Rust download core
  gains an IPC door later, the hub is the single place to plug it in.

### Missing entirely (confirmed by search)

Quick Look, dual-pane, batch rename, command palette, treemap analyzer,
duplicate finder, diff/sync, LAN share server, `.tar.zst` browsing.

## Fase 2 — Foundation: streaming op sessions

Rust keeps the synchronous/coarse JNI rule (no upcalls from Rust threads into
the VM — those are the classic source of Android crashes), so streaming is
**poll-drain**:

- `continuum-fs::ops` — a session registry. Each `open_op(json)` spawns a
  worker thread running one engine kind: `scan`, `copy`, `search`,
  `content`, `dedupe`, `diff`. Engines share `wait_if_paused()` checkpoints
  between items; pause/resume/cancel are atomic flags.
- `nativeOpPoll` drains up to N JSON events; `nativeOpEntries` pages a scan
  session's entries; `nativeOpResult` returns dedupe/diff aggregates.
- Kotlin `RustOps.events(session)` polls on IO inside a `callbackFlow` and
  exposes a cold `Flow<OpEvent>`; cancelling collection cancels + closes the
  Rust session. Backpressure is natural: a slow collector just lets the
  bounded drain lag.

Why not JNI upcalls (Rust -> Kotlin callback)? Cross-thread `AttachCurrentThread`
+ JavaVM method calls from many workers is where subtle deadlocks/crashes
live, and it buys nothing here: poll cadence of ~70 ms is invisible for
transfer/search UIs, and the engine threads never block on the UI.

### Crate choices (Android-target compatible)

| Need | Crate | Why |
|---|---|---|
| Walk + hash | own walker + `rayon` | deterministic order, canonical-cycle guard, no extra dep risk; hash stages parallelised |
| Fuzzy match | own scorer | tiny, allocation-light; substring mode included |
| Content grep | own line scanner | ripgrep-style semantics for text files, binary guard |
| Duplicates | `blake3` (size -> head/tail -> full) | fastest portable hash; 3-stage pipeline avoids full reads |
| LAN share | std `TcpListener` (`continuum-network`) | axum/tokio HTTP stack is heavy for a folder share; std blocking server with thread-per-connection is enough and dependency-free |
| tar / tar.gz / tar.zst | `tar` + `flate2` + `zstd` | `zstd` builds its C library under the NDK in CI; if that ever breaks, `.tar.zst` listing degrades to empty instead of crashing |
| QR (share URL) | ZXing core (Kotlin) | small pure-Java encoder |

Targets: `aarch64-linux-android` (shipped), CI also exercises host tests for
every crate. No new crate breaks the 16 KB page-alignment gate (verified in
CI on the release `.so`).

## Pilar map (what shipped in wave 4)

1. **Instant search** — `InstantSearchDialog` (Ctrl+P): Everything-style live
   search over the persisted Rust index (wave 6): results stream in per
   keystroke (50 ms debounce, stale hits stay visible, superseded sessions
   closed), with the voidtools query syntax — space=AND, `|`=OR, `!`=NOT,
   wildcards, quoted phrases, `ext:`/`size:`/`dm:`/`path:`/`type:` — parsed
   and matched in Rust (`mode="everything"` in `continuum-fs::ops`), matched
   substrings highlighted in the UI, result count in the status line, and
   ↑/↓+Enter keyboard navigation. The main TopBar search box re-runs live
   (300 ms debounce) once a search has been submitted. Substring/fuzzy modes
   remain for other callers.
   Wave 7: indexing is app-lifetime — `IndexManager` starts the primary-root
   session from `MainApplication.onCreate` (persisted index loads instantly,
   first scan streams `Progress`, inotify watcher stays alive because the
   dialog no longer closes the session) and surfaces state to a TopBar chip.
   The TopBar search box is live from the first keystroke against the same
   index in plain local folders (legacy AND/OR/NOT/`kind:` syntax translated
   to Everything syntax, subfolders toggle becomes the `path:` scope), with
   the `SearchManager` walk as fallback for archives/SAF/network/virtual.
   Wave 8 (on-device "indexing forever, no results" reports): first-scan slot
   writes are batched (flush every 1024 entries), the dialog always indexes
   the storage root via `IndexManager.sessionFlow` (no per-folder duplicate
   walks, no one-shot sessionId=0 race — `ensureSession` waiters block on a
   latch), a stream ending without Ready reopens once, and lifecycle
   diagnostics persist in prefs (`dex_index`, surfaced in the dialog header
   and logcat `IndexManager`).
   scan. **Content search** — line grep with snippets (`ContentSearchDialog`).
2. **Disk analyzer** — scan + slice-treemap canvas with drill-down and
   delete-from-graph (`DiskAnalyzerDialog`).
3. **Duplicate finder** — 3-stage blake3 pipeline, keep-first default
   selection (`DuplicateFinderDialog`).
4. **Copy queue** — Rust copy sessions in the Transfer Center: progress,
   speed sparkline, ETA, pause/resume/cancel, conflict modes
   skip/overwrite/unique (`TransferCenterDialog`).
5. **Archives** — `.tar`, `.tar.gz`/`.tgz`, `.tar.zst`/`.tzst` browse +
   single-entry preview reads via Rust (`continuum-archive` + `ZipUtils`).
6. **Quick Look** — Spacebar floating preview with Up/Down paging through the
   current listing (`QuickLookDialog`).
7. **Batch rename** — find/replace, regex, numbering with `{n}/{name}/{ext}/
   {date}` (EXIF date for photos), live preview, undo (`BatchRenameDialog`).
8. **Dual pane + palette** — second `FileExplorerState` side-by-side
   (Ctrl+Shift+V); `Ctrl+Shift+P` command palette (`CommandPaletteDialog`).
9. **Folder diff/sync** — Rust diff (size/mtime or full-hash) + one-click
   mirror either direction through copy sessions (`FolderDiffDialog`).
10. **Shizuku** — already satisfied pre-wave-4 (see audit).
11. **LAN share** — Rust std HTTP server (list/download with ranges,
    PUT/POST upload, MKCOL, DELETE, traversal-guarded), QR + URL dialog
    (`LanShareDialog`).
12. **APK inspector** — package/version/permissions/native-libs in Quick Look
    and the Details pane (`ApkInspectorSection`).
13. **USB sidebar + eject** — volumes already render with capacity bars;
    wave 4 adds an eject button (reflection `StorageManager.unmount` where
    the platform allows it, graceful fallback to system Settings).
14. **Download Hub** — system `DownloadManager` downloads + Downloads folder
    (`DownloadHubDialog`); the `misterdownloadmanager` IPC surface does not
    exist in the workspace (see audit), so this is the integration ceiling
    today.
15. **Auto-sorter** — extension/keyword rules over Downloads with a 30 s
    polling loop, never overwriting (`AutoSorter` + dialog).

## Wave 5 addendum (fixes + breadth)

- **Instant-search bug (fixed):** `RustOps.events()` closed the Rust
  session in `awaitClose` on *normal* completion, killing the scan session
  the moment indexing finished. Search/dedupe/analyzer reads then hit dead
  sessions. Lifecycle contract now: terminal events never close; early
  cancel cancels the op; callers own close. Ctrl+P also gained an
  activity-level `dispatchKeyEvent` fallback (focus-independent on DeX).
- **Updater (hardened):** URLs were already repo-correct; every failure was
  silent. Fetch now records per-source diagnostics (shown in Settings) and
  adds sibling-proven API-guided exact-asset discovery (API locates asset
  URLs only — the 403-proof property is preserved).
- **Persistent index:** `index` op kind loads a bincode index file when the
  root matches, else scans+saves; a `notify` inotify watcher maintains the
  session entries and re-persists debounced. Ctrl+P is instant on launch.
- **SMB:** Rust `smb` crate (blocking single-threaded feature) behind the
  existing `SmbProvider` contract; smbj remains the per-operation fallback.
  Domain-authenticated shares: enter `DOMAIN\user` as the username.
- **IPC:** contract v1 specified in `docs/download-ipc-contract.md`; the
  file-manager client (live jobs, origin tags, domain AutoSorter rules) is
  implemented and degrades silently until Dextop-rust ships its provider.
