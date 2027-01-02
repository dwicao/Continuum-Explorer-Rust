# Download IPC contract — Dextop (browser) <-> Continuum Explorer (file manager)

Version 1 (wave 5). The file-manager side is implemented; the provider side
is the companion change planned for Dextop-rust.

## Why

The browser's Rust download engine (`dextop-core::downloader`, in Dextop-rust)
keeps a live job registry: `Job { id, url, final_url, expected_filename,
part_path, meta_path, state, total_bytes, ... }` with a JSON `status()` view
(state, downloadedBytes, totalBytes, speedBytesPerSec, connections,
supportsRange, contentType, finalUrl, etag, error, errorKind). The file
manager cannot link that crate (separate app/process), so the contract is a
read-only ContentProvider.

## Provider spec (Dextop-rust side, to implement)

- Authority: `com.dextop.rust.provider.downloads`
- URI: `content://com.dextop.rust.provider.downloads/jobs`
- `exported=true`, guarded by a custom `readPermission`
  (`com.dextop.rust.permission.READ_DOWNLOADS`, protectionLevel `normal` —
  or `signature` if both apps ship under one key; the file manager requests
  the permission when querying and tolerates denial silently).
- Columns (all nullable except id/state):

  | column | type | source |
  |---|---|---|
  | `_id` | LONG | `Job.id` |
  | `url` | TEXT | `Job.url` (original request URL) |
  | `final_url` | TEXT | `Job.finalUrl` (after redirects) |
  | `filename` | TEXT | `Job.expected_filename` |
  | `path` | TEXT | final local path (part_path resolved) |
  | `state` | TEXT | `state.name()` (Running/Paused/Done/Failed/...) |
  | `downloaded_bytes` | LONG | `status.downloadedBytes` |
  | `total_bytes` | LONG | `status.totalBytes` (-1 unknown) |
  | `speed_bytes_per_sec` | LONG | `status.speedBytesPerSec` |
  | `error` | TEXT | `status.error` ("" when none) |

- Query semantics: no selection required; optional `selection` may filter by
  `state`. Sort: newest first. Live jobs come from the in-memory registry;
  completed jobs should remain queryable while retained (the engine prunes
  terminal jobs beyond a cap — the provider may additionally surface the
  per-job `meta_path` sidecars so origins survive pruning; v1 of the file
  manager only needs the live+retained set).
- The file manager polls while its Download Hub is open (1.5 s cadence) and
  treats *any* failure (provider absent, permission denied, parse error) as
  "no jobs" — never an error surface.

## File-manager client (implemented, wave 5)

`DownloadIpc` (`managers/DownloadIpc.kt`):
- `queryJobs(context)` — reads the provider, returns `RemoteJob`s or empty.
- `originByFilename(context)` — filename -> finalUrl map for origin tags and
  AutoSorter domain rules.
- Download Hub shows live jobs (state/progress/speed); Downloads-folder
  files with a known origin show "from <host>" and an
  "Open source page in Browser" action (`ACTION_VIEW` on the URL).
- AutoSorter gains a `domain` rule kind matched against the origin host.

## Versioning

`CONTRACT_VERSION = 1` on both sides. Additive columns are safe; renames or
type changes require a version bump and a URI suffix (`/jobs/v2`).
