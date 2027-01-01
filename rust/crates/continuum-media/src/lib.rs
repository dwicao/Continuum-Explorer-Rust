//! Media/library logic.
//! Ported from `MusicMetadataManager` (song/album grouping + ordering),
//! `GalleryManager`/`VideoManager` (folder grouping), and
//! `PlaylistManager` (.m3u/.m3u8/.wpl parsing). Tag *retrieval* stays in
//! Kotlin (`MediaMetadataRetriever`); this crate owns the pure data shaping.

pub mod music;
pub mod playlist;
pub mod tags;

use continuum_domain::FileEntry;
use std::collections::BTreeMap;

/// Group entries by parent folder (gallery/video "albums" semantics):
/// parent id -> entries, parents in natural order.
pub fn group_by_parent(entries: &[FileEntry]) -> BTreeMap<String, Vec<FileEntry>> {
    let mut groups: BTreeMap<String, Vec<FileEntry>> = BTreeMap::new();
    for entry in entries {
        let parent = entry
            .parent_id
            .clone()
            .unwrap_or_else(|| parent_dir(&entry.provider_id));
        groups.entry(parent).or_default().push(entry.clone());
    }
    groups
}

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => path[..i].to_string(),
        None => String::new(),
    }
}

/// Distinct parent folders, natural-sorted (folder list for gallery/video).
pub fn folders_of(entries: &[FileEntry]) -> Vec<String> {
    groups_keys(entries)
}

fn groups_keys(entries: &[FileEntry]) -> Vec<String> {
    let groups = group_by_parent(entries);
    let mut keys: Vec<String> = groups.keys().cloned().collect();
    keys.sort_by(|a, b| continuum_core::sort::natural_cmp(a, b));
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, parent: &str) -> FileEntry {
        let mut e = FileEntry::new(name, false, format!("{parent}/{name}"));
        e.parent_id = Some(parent.to_string());
        e
    }

    #[test]
    fn grouping_by_parent() {
        let entries = vec![
            entry("a.jpg", "/DCIM"),
            entry("b.jpg", "/DCIM"),
            entry("c.mp4", "/Movies"),
        ];
        let groups = group_by_parent(&entries);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups["/DCIM"].len(), 2);
        assert_eq!(folders_of(&entries), vec!["/DCIM".to_string(), "/Movies".to_string()]);
    }
}
