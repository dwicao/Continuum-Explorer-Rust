//! Local filesystem engine over plain paths.
//! Ports `LocalProvider`'s non-restricted, non-SAF operations and the
//! recursive helpers in `FileOperations`. Restricted paths (`/Android/data`,
//! app-private roots) are the Kotlin shell's business (Shizuku/SAF); this
//! crate refuses nothing itself — callers decide routing before calling.

pub mod ops;

use continuum_core::{CancellationToken, Result};
use continuum_domain::FileEntry;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn entry_from_path(path: &Path) -> Option<FileEntry> {
    let meta = fs::metadata(path).ok()?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    Some(FileEntry {
        name,
        is_directory: meta.is_dir(),
        last_modified: modified_ms(&meta),
        length: if meta.is_dir() { 0 } else { meta.len() as i64 },
        provider_id: path.to_string_lossy().into_owned(),
        parent_id: path
            .parent()
            .map(|p| p.to_string_lossy().into_owned()),
        mime_type: None,
    })
}

/// `LocalProvider.listChildren` for a readable plain directory.
/// The Kotlin `/Android` → data/obb/media injection stays in Kotlin and is
/// applied by the caller after this returns.
pub fn list_dir(path: &str) -> Result<Vec<FileEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if let Some(fe) = entry_from_path(&entry.path()) {
            out.push(fe);
        }
    }
    Ok(out)
}

/// Metadata for one path (Kotlin `FileMetadata` equivalent).
pub fn metadata(path: &str) -> Result<FileEntry> {
    entry_from_path(Path::new(path)).ok_or_else(|| continuum_core::Error(format!("not found: {path}")))
}

pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

/// Parent path or None at the root (Kotlin `parentId`).
pub fn parent_of(path: &str) -> Option<String> {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
}

/// Display name (Kotlin `displayName`): file name, or the path itself at root.
pub fn display_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

fn copy_recursive(src: &Path, dst: &Path, token: &CancellationToken) -> Result<()> {
    token.check()?;
    let meta = fs::metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()), token)?;
        }
        Ok(())
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        Ok(())
    }
}

/// Copy with overwrite (Kotlin `copyRecursively(dest, overwrite = true)` /
/// `copyTo(dest, overwrite = true)`).
pub fn copy_path(src: &str, dst: &str) -> Result<FileEntry> {
    copy_recursive(Path::new(src), Path::new(dst), &CancellationToken::new())?;
    metadata(dst)
}

/// Move: rename first, fall back to copy+delete across filesystems.
pub fn move_path(src: &str, dst: &str) -> Result<FileEntry> {
    let (s, d) = (Path::new(src), Path::new(dst));
    if fs::rename(s, d).is_err() {
        copy_recursive(s, d, &CancellationToken::new())?;
        delete_path(src)?;
    }
    metadata(dst)
}

pub fn delete_path(path: &str) -> Result<bool> {
    let p = Path::new(path);
    if p.is_dir() && !p.is_symlink() {
        fs::remove_dir_all(p)?;
    } else {
        fs::remove_file(p)?;
    }
    Ok(true)
}

pub fn create_dir(path: &str) -> Result<FileEntry> {
    fs::create_dir_all(path)?;
    metadata(path)
}

pub fn create_file(path: &str) -> Result<FileEntry> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent)?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    metadata(path)
}

pub fn rename_to(path: &str, new_name: &str) -> Result<FileEntry> {
    let src = Path::new(path);
    let dest: PathBuf = src.with_file_name(new_name);
    fs::rename(src, &dest)?;
    metadata(&dest.to_string_lossy())
}

pub fn set_last_modified_ms(path: &str, ms: i64) -> Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = std::ffi::CString::new(std::path::Path::new(path).as_os_str().as_bytes()) else {
            return Ok(false);
        };
        let secs = ms.div_euclid(1000);
        let nanos = (ms.rem_euclid(1000) * 1_000_000) as i64;
        // atime left untouched (UTIME_OMIT); only mtime is set, mirroring
        // java.io.File.setLastModified semantics.
        let times = [
            libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_OMIT as _ },
            libc::timespec { tv_sec: secs as _, tv_nsec: nanos as _ },
        ];
        let rc = unsafe { libc::utimensat(libc::AT_FDCWD, c_path.as_ptr(), times.as_ptr(), 0) };
        Ok(rc == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, ms);
        Ok(false)
    }
}

/// Single-call recursive local search (wave-2 perf): walks the tree in
/// Rust, parses the query once, and returns matching entries only — no
/// per-directory JNI round-trips and no Kotlin objects for non-matches.
/// Mirrors `SearchManager.searchDirectory`: `.metadata` entries are
/// skipped; symlinked directories are visited at most once (canonical
/// visited set) to avoid loops.
pub fn search_local(root: &str, query: &str, recursive: bool) -> Vec<FileEntry> {
    use continuum_domain::search;
    let expr = search::parse_query(query);
    let mut out = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![PathBuf::from(root)];
    while let Some(dir) = stack.pop() {
        if let Ok(canon) = fs::canonicalize(&dir) {
            if !visited.insert(canon) {
                continue;
            }
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
        children.sort();
        // Push subdirectories in reverse so traversal order is stable.
        let mut subdirs: Vec<PathBuf> = Vec::new();
        for child in children {
            let Some(entry) = entry_from_path(&child) else {
                continue;
            };
            if entry.name == ".metadata" {
                continue;
            }
            let mime = entry.mime_type.clone();
            if search::evaluate(&expr, &entry.name, entry.is_directory, mime.as_deref(), None) {
                out.push(entry.clone());
            }
            if entry.is_directory {
                subdirs.push(child);
            }
        }
        if recursive {
            for sub in subdirs.into_iter().rev() {
                stack.push(sub);
            }
        }
    }
    out
}

/// Recursive total size (port of `calculateSizeRecursively` for plain paths).
/// Symlinked directories are not descended into (loop safety); a visited set
/// of canonical directory paths guards the rest. Returns -1 via the JNI
/// layer on any error so Kotlin can fall back.
pub fn tree_size(path: &str) -> Result<i64> {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    tree_size_inner(Path::new(path), &mut visited, &CancellationToken::new())
}

fn tree_size_inner(path: &Path, visited: &mut HashSet<PathBuf>, token: &CancellationToken) -> Result<i64> {
    token.check()?;
    let link_meta = fs::symlink_metadata(path)?;
    if link_meta.file_type().is_symlink() {
        // Count the target file's length when it points at a file; never recurse.
        return Ok(fs::metadata(path).map(|m| if m.is_dir() { 0 } else { m.len() as i64 }).unwrap_or(0));
    }
    if link_meta.is_dir() {
        if let Ok(canon) = fs::canonicalize(path) {
            if !visited.insert(canon) {
                return Ok(0);
            }
        }
        let mut total = 0i64;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            total += tree_size_inner(&entry.path(), visited, token)?;
        }
        Ok(total)
    } else {
        Ok(link_meta.len() as i64)
    }
}

/// Allocate a collision-free sibling name: `name`, `name (1).ext`, …
/// (used by copy/move collision handling; `existing` is the set of names
/// already taken in destination — pure string logic, host-tested).
pub fn unique_name(name: &str, existing: &HashSet<&str>) -> String {
    if !existing.contains(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1.. {
        let candidate = format!("{stem} ({n}){ext}");
        if !existing.contains(candidate.as_str()) {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    fn scratch(tag: &str) -> PathBuf {
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("continuum-fs-test-{tag}-{n}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn list_copy_move_delete_tree_size() {
        let root = scratch("basic");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.txt"), b"12345").unwrap();
        fs::write(root.join("b.txt"), b"123").unwrap();

        let entries = list_dir(root.to_str().unwrap()).unwrap();
        assert_eq!(entries.len(), 2);

        assert_eq!(tree_size(root.to_str().unwrap()).unwrap(), 8);

        let dst_parent = root.join("dest");
        fs::create_dir_all(&dst_parent).unwrap();
        let copied = copy_path(sub.join("a.txt").to_str().unwrap(), dst_parent.join("a.txt").to_str().unwrap()).unwrap();
        assert_eq!(copied.length, 5);

        let moved = move_path(
            root.join("b.txt").to_str().unwrap(),
            dst_parent.join("b2.txt").to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(moved.name, "b2.txt");

        assert!(delete_path(dst_parent.join("a.txt").to_str().unwrap()).unwrap());
        let _ = continuum_core::err::<()>("unused");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unique_names() {
        let existing: HashSet<&str> = ["a.txt", "a (1).txt"].into_iter().collect();
        assert_eq!(unique_name("a.txt", &existing), "a (2).txt");
        assert_eq!(unique_name("free.txt", &existing), "free.txt");
        let existing2: HashSet<&str> = ["README"].into_iter().collect();
        assert_eq!(unique_name("README", &existing2), "README (1)");
    }

    #[test]
    fn parent_and_display() {
        assert_eq!(parent_of("/a/b/c.txt").as_deref(), Some("/a/b"));
        assert_eq!(parent_of("/"), None);
        assert_eq!(display_name("/a/b.txt"), "b.txt");
        assert_eq!(display_name("/"), "/");
    }
}
