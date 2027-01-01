# Continuum Explorer Rust architecture

The Rust workspace in `rust/` is the app's non-UI engine. It is built
**only by GitHub Actions** (`.github/workflows/android.yml`,
`.github/workflows/release.yml`) with cargo-ndk and **NDK r28**
(16 KB page-size alignment by default; CI verifies every LOAD segment
of the `.so` is at least 16 KB-aligned, ahead of Play's Feb 2027
requirement) into `app/src/main/jniLibs/arm64-v8a/libcontinuum_explorer.so`
at API 28 (matching `minSdk 28`). Never build it locally; there is no local
toolchain requirement for contributors. Gradle packages the prebuilt
`.so` from `jniLibs` like any other native library (legacy packaging).

## Crates

| Crate | Responsibility |
| --- | --- |
| `continuum-core` | Typed errors, `CancellationToken`, `/proc/mounts` parsing + filesystem-type naming (port of `FileSystemUtils`), external-storage path rules, restricted-path rules (port of `RestrictedCache`), NAME/DATE/SIZE sort primitives (port of `FileExplorerState.sortFiles` columns 0–2), IEC size formatting, and the in-app updater rules (version.json parse/validation, repo-scoped HTTPS allowlist, versionCode/semver decision). |
| `continuum-domain` | `FileEntry`/`ProviderKind`/`LibraryItem`/`NetworkProtocol` data shapes, the full `SearchManager` query engine (tokenize → left-associative AND/OR/NOT parse → evaluate; `kind:` terms; `*`/`?` globs), extension classification (port of `getFileKind`/`getFileType` lists), and the settings-backup JSON codec (port of `SettingsBackupManager`'s document shape). |
| `continuum-fs` | Plain-path filesystem engine: directory listing, metadata, recursive copy/move/delete (overwrite semantics mirroring `LocalProvider`), tree-size accounting with symlink-loop guards, unique-name allocation. SAF/Shizuku `content://`/restricted paths never enter this crate — Kotlin adapters resolve them first. |
| `continuum-archive` | ZIP entry listing (name/is_dir/size/compressed/mtime), single-entry extraction, ZIP creation via the `zip` crate; 7z listing/extraction via `sevenz-rust`. Plain files only; Kotlin copies URI archives to cache files first. RAR stays on Kotlin (unrar is C + licensed). |
| `continuum-media` | Music grouping/sorting (albums, artists, track order — port of `MusicMetadataManager`'s shaping half), gallery/video folder grouping, `.m3u`/`.m3u8`/`.wpl` playlist parsing, and batch audio-tag scanning via `lofty` (bounded 3-thread pool; Kotlin merges `MediaMetadataRetriever` per file when lofty finds nothing). MediaStore queries stay in Kotlin. |
| `continuum-network` | Blocking FTP client (passive mode; plain FTP plus FTPS via rustls `AUTH TLS` + PBSZ 0 + PROT P upgrade, webpki roots; trust-all FTPS errors back to Kotlin commons-net), WebDAV client (plain HTTP over std; HTTPS via reqwest blocking + rustls, honoring accept-untrusted-certs), and SFTP over russh/russh-sftp (password auth; JSch-compatible `type:base64` host-key pinning with silent TOFU, per-operation connections). SMB stays on smbj/Kotlin. |
| `continuum-android` | All JNI entry points for `com.troikoss.continuum_explorer.managers.RustBridge` — the `.so`. Every entry point runs under `catch_unwind`; release profiles keep unwind semantics (never `panic = "abort"`). |

## FFI surface

All natives live on `RustBridge` (managers package). Coarse-grained only:
paths/credentials/compact JSON in, small JSON/primitive results out. File
bytes never cross JNI — downloads/uploads stream to local files in Rust.

| Native | Used by (Kotlin call site) |
| --- | --- |
| `nativeVersion` / `nativePing` | `RustBridge.init()` probe from `MainApplication` |
| `nativeSearchMatches` / `nativeSearchFilterBatch` | `SearchManager.matches` and batch list filtering (query parsed once per list; skipped for `kind:` queries) |
| `nativeSearchLocal` | `SearchManager.searchDirectory` single-call recursive search (`continuum-fs::search_local`) |
| `nativeSortIndices` | `FileExplorerState.sortFiles` (NAME/DATE/SIZE only) |
| `nativeListDir` | `LocalProvider.listChildren` |
| `nativeTreeSize` | `FileOperations.calculateSizeRecursively` (LocalProvider only) |
| `nativeIsExternalStoragePath` / `nativeFsTypeForPath` | `FileSystemUtils` |
| `nativeZipList` / `nativeZipExtract` / `nativeSevenZipList` / `nativeSevenZipExtract` | `ZipUtils` listing + per-entry extraction (plain files) |
| `nativeFsCopy/Move/Delete/CreateDir/CreateFile/Rename/SetLastModified` | `LocalProvider` mutations (recursive ops in Rust) |
| `nativeFormatDurationMs` | `PopUpActivity.formatDurationMs`, `VideoPlayerActivity.formatTime` |
| `nativeScanAudioTags` | `MusicMetadataManager.scanLocalFolder` (batch lofty scan) |
| `nativeUpdateDecision` | `UpdateManager` manifest validation + update decision (Kotlin fallback parser mirrors it) |
| `nativeFtpList/Download/Upload/Delete/Mkdir/Rename` (+TLS flags) | `FtpProvider` list/delete/mkdir/move/rename/copyFrom (passive; FTPS included) |
| `nativeWebDavList/Download/Upload/Delete/Mkdir/Move` (+accept-untrusted) | `WebDavProvider` list/delete/mkdir/move/rename |
| `nativeSftpProbe/List/Download/Upload/Remove/Mkdir/Rename` | `SftpProvider` (password auth; header JSON carries the observed host-key pin/fingerprint for the shared SecurePrefs TOFU store) |

## Fallback rules (Kotlin stays authoritative)

Rust is always optional (`RustBridge.available`). Missing `.so`, host unit
tests, private-key SFTP auth, trust-all FTPS, active-mode FTP, `kind:`
searches, TYPE/MUSIC_* sort columns, playlist DATE sorts, restricted
SAF/Shizuku paths, and any native failure all degrade to the pre-Rust
Kotlin behavior verbatim. A batch hit counter (`RustBridge.hitCount()`)
feeds logcat verification. Performance work (wave 2): the search query is
parsed once per batch/recursive search instead of per file; sort lowercases
names once per sort instead of per comparison; tag scans run on a bounded
3-thread pool; copy paths stream through temp files instead of whole-file
buffers. Criterion baselines live in `continuum-core`/`continuum-domain`
benches (advisory CI job).

MUST-Kotlin areas (see `PORTING-MAP.md` for the per-file classification):
all Compose UI and Activities, SAF (`DocumentFile`), Shizuku + AIDL user
service (runs in an `app_process` Java process), Media3 playback +
`MediaSessionService`, AndroidX PDF viewer, Coil, notifications,
foreground services, intents/shortcuts/FileProvider sharing, the SMB
engine (smbj; no maintained pure-Rust SMB client), private-key SFTP auth
(JSch), RAR reading, and the Apache FTP Server host service.

## Release profile

Workspace `rust/Cargo.toml`: `opt-level = 3`, `codegen-units = 1`,
fat LTO, `strip = true`, unwind semantics kept so `catch_unwind`
protects the JVM. R8 keeps `RustBridge` members via explicit rules in
`app/proguard-rules.pro`.

## Releases

Pushing a `v*` tag runs `.github/workflows/release.yml`: Rust host tests,
cargo-ndk `.so` build, `:app:assembleRelease`, then the APK is re-signed
with the public AOSP test key (fetched fresh from AOSP googlesource —
never committed) and uploaded to the GitHub Release for the tag.

## Manual on-device verification (CI cannot do this)

```bash
adb logcat -s continuum-rust:D '*:S'   # expect "rust: libcontinuum_explorer loaded"
```

Checklist:

1. Local browse + copy/move/undo/recycle-bin behave as before.
2. SAF tree browse/write; Shizuku restricted `/Android/data` access.
3. ZIP browse/extract (plain + in-archive navigation); 7z still opens.
4. Search: plain text, quoted phrases, `AND/OR/NOT`, globs, `kind:`.
5. Sort by name/date/size ascending and descending (folders first).
6. FTP (plain + FTPS, passive): browse, create folder, delete, rename,
   copy between folders. Active mode still works via commons-net.
7. WebDAV over http and https: browse, create folder, delete, move/rename.
8. SFTP (password auth): browse, create folder, delete, rename, copy.
   First connect persists the host key (TOFU); a changed key must fail
   with the fingerprint error. Key-auth and SMB still use Kotlin engines.
9. Music/gallery/videos libraries populate; playback + media controls.
10. PDF opens; text editor opens/saves; FTP server toggles from settings.
11. Settings backup export → wipe → import round-trip.
12. Self-update: with a newer `version.json` published, the startup
    prompt (or Settings → Check for updates) offers the update; download
    verifies SHA-256, the system installer opens, and a 403/offline
    check fails silently with no dialog.
