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
use std::path::{Path, PathBuf};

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

// ---------------------------------------------------------------------------
// TAR family: .tar, .tar.gz/.tgz (flate2), .tar.zst (zstd).
// Entry names/mtimes mirror the ZIP info shape above.
// ---------------------------------------------------------------------------

enum TarKind {
    Plain,
    Gzip,
    Zstd,
}

fn tar_kind(path: &str) -> TarKind {
    let lower = path.to_lowercase();
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        TarKind::Gzip
    } else if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") {
        TarKind::Zstd
    } else {
        TarKind::Plain
    }
}

fn open_tar(path: &str) -> Result<Box<dyn std::io::Read>> {
    let file = File::open(path)?;
    Ok(match tar_kind(path) {
        TarKind::Plain => Box::new(file),
        TarKind::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
        TarKind::Zstd => Box::new(zstd::stream::read::Decoder::new(file)?),
    })
}

/// True when `path` looks like a supported tar archive name.
pub fn is_tar_name(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tzst")
}

pub fn list_tar(path: &str) -> Result<Vec<ZipEntryInfo>> {
    let reader = open_tar(path)?;
    let mut archive = tar::Archive::new(reader);
    let mut out = Vec::new();
    for entry in archive.entries()? {
        let entry = entry?;
        let header = entry.header();
        let is_dir = header.entry_type().is_dir();
        let name = entry.path()?.to_string_lossy().into_owned();
        let mtime_ms = header.mtime().map(|t| (t * 1000) as i64).unwrap_or(0);
        out.push(entry_info(
            &name,
            is_dir,
            header.size().unwrap_or(0),
            0,
            mtime_ms,
        ));
    }
    Ok(out)
}

pub fn extract_tar_entry(archive_path: &str, entry_name: &str, dest_path: &str) -> Result<()> {
    let reader = open_tar(archive_path)?;
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        if name == entry_name {
            if let Some(parent) = Path::new(dest_path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            let mut out = File::create(dest_path)?;
            io::copy(&mut entry, &mut out).map_err(continuum_core::Error::from)?;
            return Ok(());
        }
    }
    Err(continuum_core::Error(format!("tar entry missing: {entry_name}")))
}

#[cfg(test)]
mod tar_tests {
    use super::*;

    #[test]
    fn tar_gzip_and_zstd_roundtrip() {
        let dir = std::env::temp_dir().join(format!("continuum-tar-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Plain tar.
        let plain = dir.join("a.tar");
        {
            let file = File::create(&plain).unwrap();
            let mut builder = tar::Builder::new(file);
            let data = b"plain-data";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            builder.append_data(&mut h, "inside/hello.txt", &data[..]).unwrap();
            builder.finish().unwrap();
        }
        let list = list_tar(&plain.to_string_lossy()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "inside/hello.txt");
        assert_eq!(list[0].size, 10);
        let out = dir.join("out-plain.txt");
        extract_tar_entry(&plain.to_string_lossy(), "inside/hello.txt", &out.to_string_lossy()).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"plain-data");

        // tar.gz
        let gz = dir.join("a.tar.gz");
        {
            let file = File::create(&gz).unwrap();
            let enc = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(enc);
            let data = b"gzipped-data";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            builder.append_data(&mut h, "g.txt", &data[..]).unwrap();
            builder.finish().unwrap();
            let _ = builder.into_inner().map(|mut e| {
                use std::io::Write as _;
                let _ = e.flush();
                e
            });
        }
        let list = list_tar(&gz.to_string_lossy()).unwrap();
        assert_eq!(list[0].name, "g.txt");
        let out = dir.join("out-gz.txt");
        extract_tar_entry(&gz.to_string_lossy(), "g.txt", &out.to_string_lossy()).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"gzipped-data");

        // tar.zst
        let zst = dir.join("a.tar.zst");
        {
            let file = File::create(&zst).unwrap();
            let enc = zstd::stream::write::Encoder::new(file, 3).unwrap();
            let mut builder = tar::Builder::new(enc);
            let data = b"zstd-data";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            builder.append_data(&mut h, "z.txt", &data[..]).unwrap();
            builder.finish().unwrap();
            builder
                .into_inner()
                .and_then(|enc| enc.finish())
                .unwrap();
        }
        let list = list_tar(&zst.to_string_lossy()).unwrap();
        assert_eq!(list[0].name, "z.txt");
        let out = dir.join("out-zst.txt");
        extract_tar_entry(&zst.to_string_lossy(), "z.txt", &out.to_string_lossy()).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"zstd-data");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// Archive creation / append (wave 5): zip create (above), zip append via
// repack-copy, 7z create via staging + compress_to_path, tar.zst create.
// Entry items are (entry_name, source_path) pairs; a name ending in '/'
// denotes a directory entry.
// ---------------------------------------------------------------------------

fn stage_items(
    items: &[(String, String)],
) -> std::result::Result<PathBuf, continuum_core::Error> {
    use std::path::PathBuf as PBuf;
    let stage = std::env::temp_dir().join(format!(
        "continuum-stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&stage)?;
    for (name, src) in items {
        // Sanitize: keep only Normal components (no `..`/absolute escapes).
        let mut rel = PBuf::new();
        for comp in Path::new(name).components() {
            if let std::path::Component::Normal(os) = comp {
                rel.push(os);
            }
        }
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dest = stage.join(&rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if name.ends_with('/') || Path::new(src).is_dir() {
            std::fs::create_dir_all(&dest)?;
        } else if std::fs::hard_link(src, &dest).is_err() {
            std::fs::copy(src, &dest)?;
        }
    }
    Ok(stage)
}

/// Append entries to an existing ZIP by repacking: copy every existing
/// entry into a fresh archive, then the new items; the temp archive
/// replaces the original atomically (rename).
pub fn append_zip(archive_path: &str, items: &[(String, String)]) -> Result<()> {
    let tmp_path = format!("{archive_path}.append-tmp");
    {
        let existing = File::open(archive_path)?;
        let mut reader = zip::ZipArchive::new(existing)
            .map_err(|e| continuum_core::Error(format!("zip open: {e}")))?;
        let out_file = File::create(&tmp_path)?;
        let mut writer = zip::ZipWriter::new(out_file);
        let options: zip::write::SimpleFileOptions =
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
        for i in 0..reader.len() {
            let mut entry = reader
                .by_index(i)
                .map_err(|e| continuum_core::Error(format!("zip entry: {e}")))?;
            let name = entry.name().to_string();
            if entry.is_dir() {
                writer
                    .add_directory(&name, options)
                    .map_err(|e| continuum_core::Error(format!("zip dir: {e}")))?;
            } else {
                writer
                    .start_file(&name, options)
                    .map_err(|e| continuum_core::Error(format!("zip start: {e}")))?;
                io::copy(&mut entry, &mut writer)
                    .map_err(continuum_core::Error::from)?;
            }
        }
        for (name, src) in items {
            if name.ends_with('/') {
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
        writer
            .finish()
            .map_err(|e| continuum_core::Error(format!("zip finish: {e}")))?;
    }
    std::fs::rename(&tmp_path, archive_path)?;
    Ok(())
}

/// Create a .7z archive from (entry_name, source_path) pairs by staging
/// the tree and compressing it with sevenz-rust.
pub fn create_7z(dest_path: &str, items: &[(String, String)]) -> Result<()> {
    let stage = stage_items(items)?;
    let result = sevenz_rust::compress_to_path(&stage, Path::new(dest_path))
        .map_err(|e| continuum_core::Error(format!("7z create: {e}")));
    let _ = std::fs::remove_dir_all(&stage);
    result
}

/// Create a .tar.zst archive from (entry_name, source_path) pairs.
pub fn create_tar_zst(dest_path: &str, items: &[(String, String)]) -> Result<()> {
    let file = File::create(dest_path)?;
    let encoder = zstd::stream::write::Encoder::new(file, 3)
        .map_err(|e| continuum_core::Error(format!("zstd encoder: {e}")))?;
    let mut builder = tar::Builder::new(encoder);
    for (name, src) in items {
        if name.ends_with('/') || Path::new(src).is_dir() {
            let trimmed = name.trim_end_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Directory);
            header.set_mode(0o755);
            builder
                .append_data(&mut header, trimmed, io::empty())
                .map_err(|e| continuum_core::Error(format!("tar dir: {e}")))?;
            continue;
        }
        let data = std::fs::read(src)?;
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, name.as_str(), &data[..])
            .map_err(|e| continuum_core::Error(format!("tar entry: {e}")))?;
    }
    builder
        .finish()
        .map_err(|e| continuum_core::Error(format!("tar finish: {e}")))?;
    let encoder = builder
        .into_inner()
        .map_err(|e| continuum_core::Error(format!("tar inner: {e}")))?;
    encoder
        .finish()
        .map_err(|e| continuum_core::Error(format!("zstd finish: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod create_tests {
    use super::*;

    #[test]
    fn zip_create_then_append_roundtrip() {
        let dir = std::env::temp_dir().join(format!("continuum-zipcreate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, b"alpha").unwrap();
        std::fs::write(&b, b"beta-content").unwrap();
        let archive = dir.join("out.zip");
        create_zip(
            &archive.to_string_lossy(),
            &[("a.txt".to_string(), a.to_string_lossy().into_owned())],
        )
        .unwrap();
        append_zip(
            &archive.to_string_lossy(),
            &[("sub/b.txt".to_string(), b.to_string_lossy().into_owned())],
        )
        .unwrap();
        let entries = list_entries(&archive.to_string_lossy()).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["a.txt", "sub/b.txt"], "{entries:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sevenz_and_tarzst_create_roundtrip() {
        let dir = std::env::temp_dir().join(format!("continuum-archcreate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("hello.txt");
        std::fs::write(&src, b"hello sevenz").unwrap();
        let items = vec![("hello.txt".to_string(), src.to_string_lossy().into_owned())];

        let z7 = dir.join("out.7z");
        create_7z(&z7.to_string_lossy(), &items).unwrap();
        let listed = list_7z_entries(&z7.to_string_lossy()).unwrap();
        assert!(
            listed.iter().any(|e| e.name.ends_with("hello.txt")),
            "{listed:?}"
        );

        let tz = dir.join("out.tar.zst");
        create_tar_zst(&tz.to_string_lossy(), &items).unwrap();
        let listed = list_tar(&tz.to_string_lossy()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "hello.txt");
        let out = dir.join("extracted.txt");
        extract_tar_entry(
            &tz.to_string_lossy(),
            "hello.txt",
            &out.to_string_lossy(),
        )
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"hello sevenz");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

