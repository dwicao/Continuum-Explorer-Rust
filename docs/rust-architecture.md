# Continuum Explorer Rust architecture

The Rust workspace in `rust/` is the app's non-UI engine. It is built
**only by GitHub Actions** (`.github/workflows/android.yml`,
`.github/workflows/release.yml`) with cargo-ndk into
`app/src/main/jniLibs/arm64-v8a/libcontinuum_explorer.so` at API 28
(matching `minSdk 28`). Never build it locally; there is no local
toolchain requirement for contributors. Gradle packages the prebuilt
`.so` from `jniLibs` like any other native library (legacy packaging).

## Crates

| Crate | Responsibility |
| --- | --- |
| `continuum-core` | Typed errors, `CancellationToken`, `/proc/mounts` parsing + filesystem-type naming (port of `FileSystemUtils`), external-storage path rules, restricted-path rules (port of `RestrictedCache`), NAME/DATE/SIZE sort primitives (port of `FileExplorerState.sortFiles` columns 0–2), IEC size formatting. |
| `continuum-domain` | `FileEntry`/`ProviderKind`/`LibraryItem`/`NetworkProtocol` data shapes, the full `SearchManager` query engine (tokenize → left-associative AND/OR/NOT parse → evaluate; `kind:` terms; `*`/`?` globs), extension classification (port of `getFileKind`/`getFileType` lists), and the settings-backup JSON codec (port of `SettingsBackupManager`'s document shape). |
| `continuum-fs` | Plain-path filesystem engine: directory listing, metadata, recursive copy/move/delete (overwrite semantics mirroring `LocalProvider`), tree-size accounting with symlink-loop guards, unique-name allocation. SAF/Shizuku `content://`/restricted paths never enter this crate — Kotlin adapters resolve them first. |
| `continuum-archive` | ZIP entry listing (name/is_dir/size/compressed/mtime), single-entry extraction, ZIP creation via the `zip` crate. Plain files only; Kotlin copies URI archives to cache files first. 7z/RAR reading stays on Kotlin commons-compress in wave 1. |
| `continuum-media` | Music grouping/sorting (albums, artists, track order — port of `MusicMetadataManager`'s shaping half), gallery/video folder grouping, `.m3u`/`.m3u8`/`.wpl` playlist parsing. Tag/MediaStore retrieval stays in Kotlin. |
| `continuum-network` | Blocking std-only FTP client (passive mode, plain FTP: USER/PASS/TYPE I/PASV/LIST/RETR/STOR/DELE/MKD/RMD/RNFR/RNTO/SIZE, Unix + DOS LIST parsing) and a minimal HTTP WebDAV client (PROPFIND/GET/PUT/DELETE/MKCOL/MOVE, Basic auth, chunked-aware streaming). FTPS, HTTPS WebDAV, SFTP (JSch) and SMB (smbj) stay on their Kotlin libraries in wave 1. |
| `continuum-android` | All JNI entry points for `com.troikoss.continuum_explorer.managers.RustBridge` — the `.so`. Every entry point runs under `catch_unwind`; release profiles keep unwind semantics (never `panic = "abort"`). |

## FFI surface

All natives live on `RustBridge` (managers package). Coarse-grained only:
paths/credentials/compact JSON in, small JSON/primitive results out. File
bytes never cross JNI — downloads/uploads stream to local files in Rust.

| Native | Used by (Kotlin call site) |
| --- | --- |
| `nativeVersion` / `nativePing` | `RustBridge.init()` probe from `MainApplication` |
| `nativeSearchMatches` | `SearchManager.matches` (skipped for `kind:` queries) |
| `nativeSortIndices` | `FileExplorerState.sortFiles` (NAME/DATE/SIZE only) |
| `nativeListDir` | `LocalProvider.listChildren` |
| `nativeTreeSize` | `FileOperations.calculateSizeRecursively` (LocalProvider only) |
| `nativeIsExternalStoragePath` / `nativeFsTypeForPath` | `FileSystemUtils` |
| `nativeZipList` / `nativeZipExtract` | `ZipUtils.getZipEntriesFile` (extract bridged, wiring follows list parity) |
| `nativeFtpList/Download/Upload/Delete/Mkdir/Rename` | `FtpProvider` list/delete/mkdir wired; download/upload/rename bridged (streams stay commons-net until parity is device-verified) |
| `nativeWebDavList/Download/Upload/Delete/Mkdir/Move` | `WebDavProvider` list/delete wired; the rest bridged |

## Fallback rules (Kotlin stays authoritative)

Rust is always optional (`RustBridge.available`). Missing `.so`, host unit
tests, FTPS/HTTPS endpoints, `kind:` searches, TYPE/MUSIC_* sort columns,
playlist DATE sorts, restricted SAF/Shizuku paths, and any native failure
all degrade to the pre-Rust Kotlin behavior verbatim. A batch hit counter
(`RustBridge.hitCount()`) feeds logcat verification.

MUST-Kotlin areas (see `PORTING-MAP.md` for the per-file classification):
all Compose UI and Activities, SAF (`DocumentFile`), Shizuku + AIDL user
service (runs in an `app_process` Java process), Media3 playback +
`MediaSessionService`, AndroidX PDF viewer, Coil, notifications,
foreground services, intents/shortcuts/FileProvider sharing, SFTP/SMB
engines, and the Apache FTP Server host service.

## Release profile

Workspace `rust/Cargo.toml`: `opt-level = 3`, `codegen-units = 1`,
thin LTO, `strip = true`, unwind semantics kept so `catch_unwind`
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
6. FTP (plain, passive): browse, create folder, delete file.
   FTPS connection still works via the Kotlin path.
7. WebDAV over http: browse + delete. https connection still works.
8. SMB/SFTP connections still work (unchanged Kotlin engines).
9. Music/gallery/videos libraries populate; playback + media controls.
10. PDF opens; text editor opens/saves; FTP server toggles from settings.
11. Settings backup export → wipe → import round-trip.
