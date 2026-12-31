//! Music metadata shaping — port of the grouping/ordering halves of
//! `MusicMetadataManager` (`MusicSongMetadata` / `MusicAlbumMetadata`).
//! Field extraction (`MediaMetadataRetriever`) stays in Kotlin; this crate
//! receives already-extracted fields.

use continuum_core::sort::natural_cmp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongMeta {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub file_path: String,
    pub duration_ms: i64,
    pub track_number: Option<i32>,
    pub last_sync: i64,
    #[serde(default)]
    pub provider_kind: Option<String>,
    #[serde(default)]
    pub connection_id: Option<String>,
    #[serde(default)]
    pub file_size: i64,
    #[serde(default)]
    pub file_last_modified: i64,
    #[serde(default)]
    pub published: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumMeta {
    pub album_name: String,
    pub artist_name: String,
    pub folder_path: String,
    pub track_count: usize,
    pub last_sync: i64,
    pub cover_path: Option<String>,
}

fn folder_of(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => path[..i].to_string(),
        None => String::new(),
    }
}

/// In-place ordering the Kotlin song list uses for display:
/// artist, then album, then disc/track, then title (all natural, case-insensitive).
pub fn sort_songs(songs: &mut [SongMeta]) {
    songs.sort_by(|a, b| {
        let ord = natural_cmp(a.artist.as_deref().unwrap_or(""), b.artist.as_deref().unwrap_or(""));
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        let ord = natural_cmp(a.album.as_deref().unwrap_or(""), b.album.as_deref().unwrap_or(""));
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        let ord = a
            .track_number
            .unwrap_or(i32::MAX)
            .cmp(&b.track_number.unwrap_or(i32::MAX));
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        natural_cmp(&a.title, &b.title)
    });
}

/// Group songs into albums keyed by (album, artist), mirroring
/// `MusicAlbumMetadata` construction: folder = folder of the first track,
/// cover = first track's file when no explicit cover (Kotlin refines the
/// cover path during sync; the grouping itself lives here).
pub fn group_albums(songs: &[SongMeta]) -> Vec<AlbumMeta> {
    let mut groups: BTreeMap<(String, String), Vec<&SongMeta>> = BTreeMap::new();
    for song in songs {
        let key = (
            song.album.clone().unwrap_or_default(),
            song.artist.clone().unwrap_or_default(),
        );
        groups.entry(key).or_default().push(song);
    }
    let mut albums: Vec<AlbumMeta> = groups
        .into_iter()
        .map(|((album_name, artist_name), tracks)| {
            let first = tracks[0];
            AlbumMeta {
                album_name,
                artist_name,
                folder_path: folder_of(&first.file_path),
                track_count: tracks.len(),
                last_sync: tracks.iter().map(|t| t.last_sync).max().unwrap_or(0),
                cover_path: Some(first.file_path.clone()),
            }
        })
        .collect();
    albums.sort_by(|a, b| {
        natural_cmp(&a.artist_name, &b.artist_name).then_with(|| natural_cmp(&a.album_name, &b.album_name))
    });
    albums
}

/// Distinct artists with track counts, natural-sorted.
pub fn group_artists(songs: &[SongMeta]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for song in songs {
        *counts.entry(song.artist.clone().unwrap_or_default()).or_insert(0) += 1;
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str, album: &str, track: i32, path: &str) -> SongMeta {
        SongMeta {
            title: title.to_string(),
            artist: Some(artist.to_string()),
            album: Some(album.to_string()),
            file_path: path.to_string(),
            duration_ms: 1000,
            track_number: Some(track),
            last_sync: 7,
            provider_kind: None,
            connection_id: None,
            file_size: 0,
            file_last_modified: 0,
            published: None,
        }
    }

    #[test]
    fn sort_and_group() {
        let mut songs = vec![
            song("Second", "B", "Alb", 2, "/m/b/2.mp3"),
            song("First", "B", "Alb", 1, "/m/b/1.mp3"),
            song("Solo", "A", "One", 1, "/m/a/1.mp3"),
        ];
        sort_songs(&mut songs);
        assert_eq!(songs[0].title, "Solo");
        assert_eq!(songs[1].title, "First");
        assert_eq!(songs[2].title, "Second");

        let albums = group_albums(&songs);
        assert_eq!(albums.len(), 2);
        assert_eq!(albums[1].album_name, "Alb");
        assert_eq!(albums[1].track_count, 2);
        assert_eq!(albums[1].folder_path, "/m/b");

        assert_eq!(group_artists(&songs), vec![("A".to_string(), 1), ("B".to_string(), 2)]);
    }
}
