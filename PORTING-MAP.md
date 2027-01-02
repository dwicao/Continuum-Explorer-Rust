# Porting map — Kotlin → Rust

Status meanings:

- **RUST-WIRED** — the Rust engine is called from Kotlin today (via
  `RustBridge`), with the original Kotlin implementation retained as the
  fallback when the `.so` is missing or a native call fails.
- **RUST-CORE** — the pure logic is ported into Rust crates with host-side
  unit tests; the Kotlin file remains (Android APIs, Compose state, or
  fallback) and call-site migration continues per module.
- **MUST-KOTLIN** — bound to Android/JVM APIs that have no idiomatic Rust
  replacement (Compose UI, Activities/Services, SAF, Shizuku AIDL user
  service, Media3, AndroidX PDF, Coil, notifications/intents).
- **BRIDGE** — JNI surface between the shell and the engine.

Wave-1 scope is deliberately honest: every portable unit is ported into
Rust crates; the call sites listed as RUST-WIRED are live. Remaining
RUST-CORE modules migrate call-site-by-call-site after on-device parity
checks (there were no pre-existing tests in this repo).

Wave 2 (maximum Rust coverage + performance) wired the batch paths and
the remaining network engines: batch search filter + single-call
recursive local search (query parsed once per search, not per file),
Rust local fs mutations, ZIP/7z extraction, FTPS (rustls AUTH TLS
upgrade in the own FTP client), HTTPS WebDAV (reqwest blocking), SFTP
(russh/russh-sftp with JSch-parity TOFU host-key pinning), lofty batch
audio-tag scans, and duration formatting. Sort keys are cached once per
sort (no per-compare allocations). The engine is built with NDK r28 and
the release `.so` is verified 16 KB-aligned in CI (Play requirement
from Feb 2027). Wave 4 (DeX desktop roadmap) added streaming Rust op sessions
(scan/copy/search/content/dedupe/diff) in `continuum-fs::ops` with a
poll-drain JNI surface (`nativeOpOpen/Poll/Pause/Resume/Cancel/Entries/
Result/Close`) consumed as Kotlin Flows via `RustOps`; TAR-family archives
(`tar`+`flate2`+`zstd`) in `continuum-archive`; and a dependency-free LAN
share HTTP server in `continuum-network::lan`. Kotlin additions are the
DeX UI (`ui/dex/DeXDialogs.kt`), the `AutoSorter` rules manager, and the
APK inspector section — all presentation/Android-API bound (MUST-KOTLIN),
with every heavy operation delegated to the Rust sessions.
Wave 5 (fixes + breadth) repaired the RustOps session lifecycle (terminal
completion no longer closes sessions — the wave-4 instant-search bug),
added the in-app updater diagnostics surface + sibling-proven API-guided
asset discovery, a persistent bincode search index with an inotify watcher
(`continuum-fs::ops` `index` kind), SMB in Rust (`continuum-network::smb`
over the `smb` crate, smbj fallback retained), archive creation
(zip create/append, 7z create, tar.zst create in `continuum-archive`),
installed-apps library + APK extraction, and the file-manager side of the
download IPC contract (`docs/download-ipc-contract.md`, `DownloadIpc`).
Wave 3 added the in-app updater: `version.json` decision logic (parse,
URL allowlist, version comparison) in `continuum-core::updater` with a
Kotlin fallback parser; fetch/download/verify/install and all UI stay
Kotlin (`UpdateManager`, `AppUpdateHost`). The manifest is served from
the GitHub release asset + raw branch file — never the rate-limited
REST API on the hot path (60 req/hr/IP unauthenticated → 403 on shared
NAT IPs, the failure mode of earlier apps); `release.yml` generates
`version.json` + `.sha256` assets per tag. Still Kotlin by design: SMB (smbj — no maintained pure
Rust SMB client; libsmbclient is C), RAR (unrar is C + licensed),
private-key SFTP auth and FTP-server shell (Apache FTP Server), trust-all
FTPS (commons-net), WebDAV watchdog/streaming paths (dav4jvm), Media3,
SAF/Shizuku, and all Compose UI. Rust totals ~4,900 lines across 7
crates; Kotlin totals ~43,500 lines across 104 files (the shell).

| File | Status | Notes |
| --- | --- | --- |
| `MainApplication.kt` | BRIDGE | loads libcontinuum_explorer via RustBridge.init(); Coil factory stays Kotlin |
| `managers/ApksManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/ArchivesManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/AudioManager.kt` | MUST-KOTLIN | Media3 ExoPlayer control - MUST-KOTLIN |
| `managers/CleanupManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/DocumentsManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/DownloadsManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/GalleryCacheManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/GalleryManager.kt` | RUST-CORE | folder grouping ported (continuum-media); MediaStore queries stay Kotlin (Android APIs) |
| `managers/GameSavesManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/MusicManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/MusicMetadataManager.kt` | RUST-WIRED (local tag scan) | continuum-media lofty batch scan for local folders (RustBridge.scanAudioTagsJson); MediaMetadataRetriever stays as per-file fallback for untagged/unsupported files and for all remote/SAF scans; grouping/sorting in continuum-media |
| `managers/PlaylistManager.kt` | RUST-CORE | m3u/wpl parsing ported (continuum-media playlist); playback queue stays Kotlin/Media3 |
| `managers/PopUpManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/RecentFilesManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `managers/RustBridge.kt` | BRIDGE (new) | JNI surface + safe fallbacks + hit counter |
| `managers/SearchManager.kt` | RUST-WIRED | continuum-domain via RustBridge: batch filter (parse once over lists), single-call recursive local search (continuum-fs search_local), per-file searchMatches fallback; kind: terms stay Kotlin (MimeTypeMap) |
| `managers/SelectionManager.kt` | MUST-KOTLIN | selection state is Compose/UI state - MUST-KOTLIN (core set logic mirrored by sort/search helpers) |
| `managers/SettingsBackupManager.kt` | RUST-CORE | settings.json document codec ported; zip streaming + prefs IO stay Kotlin |
| `managers/SettingsManager.kt` | RUST-CORE | data model + backup JSON codec ported (continuum-domain settings_backup); SharedPreferences/Compose state + icon-alias switching stay Kotlin |
| `managers/ShizukuManager.kt` | MUST-KOTLIN | Shizuku API (JVM) - MUST-KOTLIN |
| `managers/ThemePackManager.kt` | RUST-CORE | theme-pack zip install uses continuum-archive primitives; Compose theme application stays Kotlin |
| `managers/UndoManager.kt` | RUST-CORE | operation journal ported in spirit by continuum-fs copy/move semantics; UI undo stack stays Kotlin |
| `managers/UpdateManager.kt` | RUST-WIRED (decision) | continuum-core updater validates version.json (repo-scoped HTTPS allowlist, mandatory SHA-256) and decides availability; HTTP fetch/download/verify/install + 12h throttle stay Kotlin with a mirrored fallback parser |
| `managers/VideoManager.kt` | RUST-CORE | folder grouping ported; MediaStore queries stay Kotlin |
| `managers/WindowManager.kt` | RUST-CORE | enumeration/grouping/sorting logic has a Rust counterpart in continuum-fs/continuum-media/continuum-domain (host-tested); Android-facing enumeration (MediaStore/files) stays Kotlin |
| `model/FileModels.kt` | RUST-CORE (data) | data shapes mirrored in continuum-domain (FileEntry/ProviderKind/LibraryItem/NetworkProtocol); Android-typed fields (Uri/DocumentFile/Dp) keep the Kotlin model |
| `model/ShizukuFileInfo.kt` | RUST-CORE (data) | data shapes mirrored in continuum-domain (FileEntry/ProviderKind/LibraryItem/NetworkProtocol); Android-typed fields (Uri/DocumentFile/Dp) keep the Kotlin model |
| `model/StorageProvider.kt` | RUST-CORE (data) | data shapes mirrored in continuum-domain (FileEntry/ProviderKind/LibraryItem/NetworkProtocol); Android-typed fields (Uri/DocumentFile/Dp) keep the Kotlin model |
| `providers/ArchiveProvider.kt` | MUST-KOTLIN | entry-model logic ported to continuum-archive; provider identity/Uri handling stays Kotlin |
| `providers/FtpProvider.kt` | RUST-WIRED (list/delete/mkdir/move/rename/copy) | continuum-network FTP passive incl. FTPS (rustls AUTH TLS + PBSZ/PROT P); active mode, trust-all FTPS and live streams stay commons-net Kotlin |
| `providers/LocalProvider.kt` | RUST-WIRED (list + fs ops) | continuum-fs list_dir, copy/move/delete (recursive), create dir/file, rename, setLastModified via RustBridge; restricted/SAF/Shizuku routing + /Android injection stay Kotlin |
| `providers/ProviderDataSource.kt` | MUST-KOTLIN | Media3 BaseDataSource (JVM) |
| `providers/SafProvider.kt` | MUST-KOTLIN | SAF DocumentFile/ContentResolver are JVM-only APIs |
| `providers/SftpProvider.kt` | RUST-WIRED (list/delete/mkdir/move/rename/copy) | continuum-network SFTP (russh + russh-sftp) for password auth with JSch-parity TOFU pinning (same SecurePrefs `type:base64` store); private-key auth, exists/metadata/findChild and live streams stay JSch Kotlin |
| `providers/ShizukuProvider.kt` | MUST-KOTLIN | talks to the Shizuku AIDL user service (JVM) |
| `providers/SmbProvider.kt` | MUST-KOTLIN | smbj stays Kotlin: no maintained Rust SMB client wired in wave 1 (spike-gated) |
| `providers/StorageProviders.kt` | MUST-KOTLIN | provider factory wiring (Android types) |
| `providers/UniversalFileFetcher.kt` | MUST-KOTLIN | Coil fetcher (JVM) |
| `providers/WebDavProvider.kt` | RUST-WIRED (list/delete/mkdir/move) | continuum-network WebDAV over plain HTTP (std) and HTTPS (reqwest + rustls, incl. acceptUntrustedCerts); live streams + timeout watchdog stay dav4jvm/OkHttp Kotlin |
| `services/FtpServerService.kt` | MUST-KOTLIN (shell) | Android Service hosting Apache FTP Server; a Rust FTP server engine is a later spike |
| `services/PlaybackService.kt` | MUST-KOTLIN | Media3 MediaSessionService |
| `services/ShizukuFileService.kt` | MUST-KOTLIN | Shizuku user-service AIDL Stub runs in an app_process Java process |
| `services/ShizukuFileSystem.kt` | MUST-KOTLIN | Shizuku user-service filesystem (JVM process); File logic mirrors continuum-fs |
| `ui/FileContent.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/FileContentRO.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/FileContentSQ.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/FileExplorer.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/FileExplorerRO.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/FileExplorerSQ.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/FileView.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/HomeView.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/ArchiveViewerActivity.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/FullscreenActivity.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/ImageViewerActivity.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/MainActivity.kt` | MUST-KOTLIN (update host) | Compose UI surface stays Kotlin; hosts AppUpdateHost (throttled startup update check) next to CrashDialog |
| `ui/activities/NewWindowActivity.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/PdfViewerActivity.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/PopUpActivity.kt` | MUST-KOTLIN (duration delegated) | Compose UI surface stays Kotlin; formatDurationMs delegates to continuum-core when Rust is present |
| `ui/activities/SettingsActivity.kt` | MUST-KOTLIN (update row) | Compose UI surface stays Kotlin; 'Check for updates' row (manual UpdateManager check) sits above About |
| `ui/activities/TextEditorActivity.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/activities/VideoPlayerActivity.kt` | MUST-KOTLIN (duration delegated) | Compose/Media3 UI surface stays Kotlin; formatTime delegates to continuum-core when Rust is present |
| `ui/components/AnimatedFileContent.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/AppUpdateHost.kt` | MUST-KOTLIN (shell) | Compose host + shared update dialog (download progress, install-permission hint); engine calls delegate to UpdateManager/RustBridge |
| `ui/components/AudioPlayerBar.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/BlurUtils.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/ClipboardIndicator.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/CommandBar.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/ContextMenus.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/Details.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/DetailsHeader.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/MusicHeader.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/NavigationPane.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/PdfViewerScreen.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/ScrollbarUtils.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/TabBar.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/components/TopBar.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/theme/Color.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/theme/Theme.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `ui/theme/Type.kt` | MUST-KOTLIN | Jetpack Compose UI / Activity / AndroidX PDF / Media3 UI surface |
| `utils/ClipboardUtils.kt` | MUST-KOTLIN | Android clipboard (JVM) - MUST-KOTLIN |
| `utils/Configurations.kt` | RUST-CORE | pure config data mirrored in continuum-domain; persisting AppConfigurations stays Kotlin |
| `utils/ExplorerGestures.kt` | MUST-KOTLIN | Compose gesture handling - MUST-KOTLIN |
| `utils/FileExplorerActions.kt` | MUST-KOTLIN | UI action wiring - MUST-KOTLIN (engine calls delegate to providers/RustBridge) |
| `utils/FileExplorerNavigation.kt` | MUST-KOTLIN | Compose navigation state - MUST-KOTLIN |
| `utils/FileExplorerState.kt` | RUST-WIRED (sort) | NAME/DATE/SIZE batch sort via continuum-core; TYPE/MUSIC_* + playlist DATE stay Kotlin |
| `utils/FileIntentUtils.kt` | MUST-KOTLIN | Intent/PackageManager (JVM) - MUST-KOTLIN |
| `utils/FileOperationService.kt` | MUST-KOTLIN | foreground Service (JVM) - MUST-KOTLIN |
| `utils/FileOperations.kt` | RUST-WIRED (tree size) | continuum-fs tree_size for LocalProvider; provider-recursing operations stay Kotlin |
| `utils/FileSystemUtils.kt` | RUST-WIRED | continuum-core mounts/fs-type + external-storage path rules; StorageManager volumes + format-via-Shizuku stay Kotlin |
| `utils/GlobalEvents.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/IconHelper.kt` | RUST-CORE | extension->kind/icon tables ported (continuum-domain classify); drawable/resource resolution stays Kotlin |
| `utils/Marquee.kt` | MUST-KOTLIN | Compose drawing - MUST-KOTLIN |
| `utils/MediaUtils.kt` | MUST-KOTLIN | MediaStore/thumbnail Android APIs - MUST-KOTLIN; grouping logic in continuum-media |
| `utils/NetworkProviderException.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/NotificationHelper.kt` | MUST-KOTLIN | Android notifications (JVM) - MUST-KOTLIN |
| `utils/RecycleBinUtils.kt` | RUST-CORE | path/metadata logic mirrored by continuum-fs; Android storage roots stay Kotlin |
| `utils/RemoteCache.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/RestrictedAccessException.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/RestrictedCache.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/SafUtils.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/SecurePrefs.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/ShizukuTranslator.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/ShortcutHelper.kt` | MUST-KOTLIN | launcher shortcuts (JVM) - MUST-KOTLIN |
| `utils/UniversalFileExtensions.kt` | RUST-CORE | pure helpers have a counterpart in continuum-core/continuum-domain (host-tested); Android-facing parts stay Kotlin |
| `utils/ZipUtils.kt` | RUST-WIRED (zip+7z list/extract) | continuum-archive (zip crate + sevenz-rust) lists and per-entry extraction for plain files (incl. 7z stream via temp file); URI caching, encrypted-zip password flow (zip4j), RAR and progress/collision UI stay Kotlin |

Total Kotlin files classified: 104.
