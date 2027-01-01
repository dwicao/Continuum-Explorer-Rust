//! Fast local audio-tag scan (wave 2).
//!
//! `MusicMetadataManager` reads tags with Android's
//! `MediaMetadataRetriever` sequentially per file. For plain local files
//! this module parses tags directly in Rust with lofty (pure Rust,
//! no Android dependency) in parallel on a bounded pool, returning the
//! same field set the Kotlin extractor reads (`METADATA_KEY_TITLE`,
//! `ARTIST`, `ALBUM`, `DURATION`, `CD_TRACK_NUMBER`, `YEAR`).
//! SAF/network/archive files never reach here — Kotlin keeps the
//! retriever path for them and merges: lofty fields win where present,
//! retriever fills gaps (notably `published` DATE strings and duration
//! for formats lofty cannot size).

use serde::Serialize;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, Serialize)]
pub struct TagFields {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: i64,
    pub track_number: Option<i32>,
    pub published: Option<String>,
}

fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .thread_name(|i| format!("continuum-tags-{i}"))
            .build()
            .expect("tag scan pool")
    })
}

/// Parse one local audio file. Returns None on any parse failure so the
/// Kotlin caller falls back to MediaMetadataRetriever for that file.
pub fn scan_one(path: &str) -> Option<TagFields> {
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::tag::Accessor;
    let tagged = lofty::read_from_path(Path::new(path)).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    let duration_ms = tagged
        .properties()
        .duration()
        .as_millis()
        .min(i64::MAX as u128) as i64;
    Some(TagFields {
        title: tag.title().map(|s| s.to_string()),
        artist: tag.artist().map(|s| s.to_string()),
        album: tag.album().map(|s| s.to_string()),
        duration_ms,
        track_number: tag.track().map(|t| t as i32),
        // lofty 0.26 removed Accessor::year(); the Year item covers both
        // YEAR and DATE-style values, matching the retriever keys we mirror.
        published: tag
            .get(lofty::tag::ItemKey::Year)
            .and_then(|item| item.value().text().map(|s| s.to_string()))
            .filter(|s| !s.is_empty()),
    })
}

/// Parallel batch scan preserving input order (one result per path,
/// None where parsing failed). Intended for whole-library syncs where
/// the sequential retriever loop dominates; bounded to 3 worker threads
/// to stay thermal/package-power friendly on Android.
pub fn scan_many(paths: &[String]) -> Vec<Option<TagFields>> {
    use rayon::prelude::*;
    pool().install(|| paths.par_iter().map(|p| scan_one(p)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_none() {
        assert!(scan_one("/nonexistent/track.mp3").is_none());
        let results = scan_many(&["/nonexistent/a.mp3".to_string()]);
        assert_eq!(results.len(), 1);
        assert!(results[0].is_none());
    }

    #[test]
    fn empty_batch() {
        assert!(scan_many(&[]).is_empty());
    }
}
