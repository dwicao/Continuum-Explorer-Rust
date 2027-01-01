//! Shared core: errors, cancellation, mounts parsing, sort/format helpers.
//! Ported from the Kotlin shell's pure logic (`FileSystemUtils`,
//! `FileExplorerState.sortFiles` name/date/size columns, `RestrictedCache`
//! restricted-path rules). No Android dependencies; host-testable.

pub mod mounts;
pub mod sort;
pub mod updater;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// Minimal typed error carried across crate boundaries. The JNI layer maps
/// it to "" / -1 so Kotlin falls back to its own implementation.
#[derive(Debug, Clone)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(format!("io: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

/// Cooperative cancellation flag (port of `FileOperationsManager.isCancelled`
/// checks between recursive steps).
#[derive(Debug, Default)]
pub struct CancellationToken {
    cancelled: AtomicBool,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            err("cancelled")
        } else {
            Ok(())
        }
    }
}

/// Restricted-path rules, ported verbatim from `RestrictedCache.isRestrictedPath`:
/// only `/Android/data`-style and app-private data roots are restricted.
pub fn is_restricted_path(path: &str) -> bool {
    let p = path.replace("//", "/").to_lowercase();
    const PATTERNS: [&str; 5] = [
        "/android/data",
        "/android/obb",
        "/android/obj",
        "/data/user/",
        "/data/data/",
    ];
    PATTERNS.iter().any(|pat| p.contains(pat))
}

/// Path-only subset of `FileSystemUtils.isExternalStoragePath`.
/// The StorageManager-volume branch stays in Kotlin (needs Android APIs);
/// the Kotlin caller ORs this result with its volume check.
pub fn is_external_storage_path(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    if path.contains("com.android.externalstorage.documents")
        && !path.contains("primary%3A")
        && !path.contains("primary:")
    {
        return true;
    }
    if path.starts_with("/storage/")
        && !path.starts_with("/storage/emulated")
        && !path.starts_with("/storage/self")
    {
        let rest = path.strip_prefix("/storage/").unwrap_or("");
        let first = rest.split('/').next().unwrap_or("");
        if !first.is_empty() && first != "emulated" && first != "self" {
            return true;
        }
    }
    if path.starts_with("/mnt/media_rw/") {
        return true;
    }
    false
}

/// Deterministic IEC size formatting for internal/log use. The UI keeps
/// Android's locale-aware `Formatter.formatFileSize`.
pub fn format_size_iec(bytes: i64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 0 {
        return "0 B".to_string();
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value.fract() == 0.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Duration formatting ported from the duplicated Kotlin helpers
/// (`PopUpActivity.formatDurationMs`, `VideoPlayerActivity.formatTime`,
/// `AudioPlayerBar.formatTime`): `m:ss` under an hour, `h:mm:ss` above.
/// Negative values clamp to 0.
pub fn format_duration_ms(ms: i64) -> String {
    let total_secs = (ms.max(0) / 1000) as u64;
    let secs = total_secs % 60;
    let total_mins = total_secs / 60;
    // Matches the Kotlin "%02d:%02d" / "%d:%02d:%02d" formats exactly.
    if total_mins < 60 {
        format!("{total_mins:02}:{secs:02}")
    } else {
        format!("{}:{:02}:{secs:02}", total_mins / 60, total_mins % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricted_paths_match_kotlin() {
        assert!(is_restricted_path("/storage/emulated/0/Android/data/com.x"));
        assert!(is_restricted_path("/storage/emulated/0/Android/obb"));
        assert!(is_restricted_path("/data/user/0/com.x"));
        assert!(!is_restricted_path("/storage/emulated/0/Android/media"));
        assert!(!is_restricted_path("/storage/emulated/0/DCIM"));
    }

    #[test]
    fn external_storage_path_rules() {
        assert!(is_external_storage_path("/storage/1234-5678/DCIM"));
        assert!(is_external_storage_path("/mnt/media_rw/ABCD/file"));
        assert!(!is_external_storage_path("/storage/emulated/0/DCIM"));
        assert!(!is_external_storage_path("/data/media/0/DCIM"));
    }

    #[test]
    fn duration_formatting() {
        assert_eq!(format_duration_ms(0), "00:00");
        assert_eq!(format_duration_ms(61_000), "01:01");
        assert_eq!(format_duration_ms(3_661_000), "1:01:01");
        assert_eq!(format_duration_ms(-5), "00:00");
    }

    #[test]
    fn size_formatting() {
        assert_eq!(format_size_iec(512), "512 B");
        assert_eq!(format_size_iec(1024), "1 KiB");
        assert_eq!(format_size_iec(1536), "1.5 KiB");
    }
}
