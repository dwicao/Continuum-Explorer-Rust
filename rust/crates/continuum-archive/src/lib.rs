//! ZIP listing / extraction / creation for plain-file archives.
//! Port of the `java.util.zip`-based halves of `ZipUtils`
//! (`getZipEntriesFile`, single-entry extraction, ZIP writing via zip4j).
//! URI-backed archives are copied to a cache file by Kotlin first
//! (existing `copyToCache` flow), so this crate only sees real paths.
//! 7z entries stay on Kotlin's commons-compress `SevenZFile` path.

use continuum_core::Result;
use serde::Serialize;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct ZipEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub compressed_size: i64,
    pub mtime_ms: i64,
}

fn entry_info(name: &str, is_dir: bool, size: u64, compressed_size: u64, mtime_ms: i64) -> ZipEntryInfo {
    ZipEntryInfo {
        name: name.to_string(),
        is_dir,
        size: size as i64,
        compressed_size: compressed_size as i64,
        mtime_ms,
    }
}

/// List all entries of a ZIP/JAR/APK file (mirrors `getZipEntriesFile`:
/// `java.util.zip.ZipFile` first — here the `zip` crate's central directory,
/// which also reads AES-encrypted headers the Kotlin code fell back to zip4j for).
#[allow(deprecated)] // zip 2.6 DateTime::to_time (returns Result); migrated handling above
pub fn list_entries(path: &str) -> Result<Vec<ZipEntryInfo>> {
    let file = File::open(path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| continuum_core::Error(format!("zip: {e}")))?;
    let mut out = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let entry = zip
            .by_index(i)
            .map_err(|e| continuum_core::Error(format!("zip entry: {e}")))?;
        let mtime_ms = entry
            .last_modified()
            .map(|t| t.to_time().ok().map(|odt| odt.unix_timestamp() * 1000).unwrap_or(0))
            .unwrap_or(0);
        out.push(entry_info(
            entry.name(),
            entry.is_dir(),
            entry.size(),
            entry.compressed_size(),
            mtime_ms,
        ));
    }
    Ok(out)
}

/// Extract one entry to `dest_path` (creating parent directories).
/// Used to replace ZipUtils' temp-stream dance for single 7z-style lookups;
/// for ZIP entries this streams straight from the archive file.
pub fn extract_entry(archive_path: &str, entry_name: &str, dest_path: &str) -> Result<()> {
    let file = File::open(archive_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| continuum_core::Error(format!("zip: {e}")))?;
    let mut entry = zip
        .by_name(entry_name)
        .map_err(|e| continuum_core::Error(format!("zip entry missing: {e}")))?;
    if let Some(parent) = Path::new(dest_path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut out = File::create(dest_path)?;
    io::copy(&mut entry, &mut out).map_err(continuum_core::Error::from)?;
    Ok(())
}

/// Create/truncate a ZIP at `dest_path` from `(entry_name, source_path)` pairs,
/// Deflate-compressed (mirrors the zip4j write path in `ZipUtils`).
pub fn create_zip(dest_path: &str, items: &[(String, String)]) -> Result<()> {
    let file = File::create(dest_path)?;
    let mut writer = zip::ZipWriter::new(file);
    let options: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, src) in items {
        if name.ends_with('/') {
            // Directory entry: no payload.
            writer
                .add_directory(name, options)
                .map_err(|e| continuum_core::Error(format!("zip dir: {e}")))?;
            continue;
        }
        writer
            .start_file(name, options)
            .map_err(|e| continuum_core::Error(format!("zip start: {e}")))?;
        let data = std::fs::read(src)?;
        writer.write_all(&data)?;
    }
    writer.finish().map_err(|e| continuum_core::Error(format!("zip finish: {e}")))?;
    Ok(())
}

/// List 7z entries (wave 2): pure-Rust sevenz-rust reader, replacing the
/// Kotlin commons-compress SevenZFile listing for plain-file archives.
/// `mtime_ms` is 0 (the entry timestamp type is not surfaced by
/// sevenz-rust 0.6's public fields used here); Kotlin files keep their
/// timestamp via the fallback path when this returns no result.
pub fn list_7z_entries(path: &str) -> Result<Vec<ZipEntryInfo>> {
    use sevenz_rust::{Password, SevenZReader};
    let mut reader = SevenZReader::open(path, Password::empty())
        .map_err(|e| continuum_core::Error(format!("7z open: {e}")))?;
    let mut out = Vec::new();
    reader
        .for_each_entries(|entry, _entry_reader| {
            out.push(ZipEntryInfo {
                name: entry.name.clone(),
                is_dir: entry.is_directory,
                size: entry.size as i64,
                compressed_size: entry.compressed_size as i64,
                mtime_ms: 0,
            });
            Ok(true)
        })
        .map_err(|e| continuum_core::Error(format!("7z list: {e}")))?;
    Ok(out)
}

/// Extract one 7z entry to `dest_path` (streaming through the sevenz
/// reader; parent directories are created).
pub fn extract_7z_entry(archive_path: &str, entry_name: &str, dest_path: &str) -> Result<()> {
    use sevenz_rust::{Password, SevenZReader};
    let mut reader = SevenZReader::open(archive_path, Password::empty())
        .map_err(|e| continuum_core::Error(format!("7z open: {e}")))?;
    let mut found = false;
    let mut io_error: Option<std::io::Error> = None;
    reader
        .for_each_entries(|entry, entry_reader| {
            if entry.name == entry_name && !entry.is_directory {
                if let Some(parent) = Path::new(dest_path).parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                }
                match File::create(dest_path) {
                    Ok(mut out) => match io::copy(entry_reader, &mut out) {
                        Ok(_) => found = true,
                        Err(io) => io_error = Some(io),
                    },
                    Err(io) => io_error = Some(io),
                }
            }
            Ok(true)
        })
        .map_err(|e| continuum_core::Error(format!("7z extract: {e}")))?;
    if let Some(io) = io_error {
        return Err(continuum_core::Error::from(io));
    }
    if found {
        Ok(())
    } else {
        Err(continuum_core::Error(format!("7z entry missing: {entry_name}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> std::path::PathBuf {
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("continuum-archive-test-{tag}-{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_list_extract_roundtrip() {
        let root = scratch("zip");
        let src = root.join("hello.txt");
        std::fs::write(&src, b"hello continuum").unwrap();
        let zip_path = root.join("test.zip");

        create_zip(
            zip_path.to_str().unwrap(),
            &[
                ("dir/hello.txt".to_string(), src.to_str().unwrap().to_string()),
                ("empty/".to_string(), "".to_string()),
            ],
        )
        .unwrap();

        let entries = list_entries(zip_path.to_str().unwrap()).unwrap();
        assert_eq!(entries.len(), 2);
        let file_entry = entries.iter().find(|e| e.name == "dir/hello.txt").expect("entry");
        assert!(!file_entry.is_dir);
        assert_eq!(file_entry.size, 15);

        let out = root.join("out.txt");
        extract_entry(zip_path.to_str().unwrap(), "dir/hello.txt", out.to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"hello continuum");

        let _ = std::fs::remove_dir_all(&root);
    }
}
