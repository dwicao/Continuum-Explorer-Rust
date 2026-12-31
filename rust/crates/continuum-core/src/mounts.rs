//! `/proc/mounts` parsing and filesystem-type naming.
//! Port of `FileSystemUtils.parseProcMounts`, `getFilesystemTypeForPath`
//! (the mount-matching part) and `formatFsName`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountEntry {
    pub device: String,
    pub mount_point: String,
    pub fs_type: String,
    pub options: String,
}

/// Parse `/proc/mounts` content. Lines with fewer than 4 fields are skipped,
/// `\040` in mount points becomes a space (mirrors the Kotlin parser).
pub fn parse_proc_mounts(content: &str) -> Vec<MountEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let (Some(device), Some(mount_point), Some(fs_type), Some(options)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        entries.push(MountEntry {
            device: device.to_string(),
            mount_point: mount_point.replace("\\040", " "),
            fs_type: fs_type.to_string(),
            options: options.to_string(),
        });
    }
    entries
}

/// Read and parse the host `/proc/mounts`; empty when unreadable
/// (mirrors the Kotlin `canRead` guard).
pub fn read_proc_mounts() -> Vec<MountEntry> {
    match std::fs::read_to_string("/proc/mounts") {
        Ok(content) => parse_proc_mounts(&content),
        Err(_) => Vec::new(),
    }
}

/// Port of `formatFsName`.
pub fn format_fs_name(raw: &str) -> String {
    match raw.to_lowercase().as_str() {
        "vfat" | "fat32" | "fat" | "msdos" => "FAT32".to_string(),
        "exfat" | "sdfat" | "texfat" => "exFAT".to_string(),
        "f2fs" => "F2FS".to_string(),
        "ext4" => "ext4".to_string(),
        "ext3" => "ext3".to_string(),
        "ext2" => "ext2".to_string(),
        "ntfs" | "ntfs3" => "NTFS".to_string(),
        "apfs" => "APFS".to_string(),
        "hfsplus" | "hfs" => "HFS+".to_string(),
        "tmpfs" => "tmpfs".to_string(),
        "iso9660" | "udf" => "ISO / UDF".to_string(),
        "unknown" => "Unknown".to_string(),
        other => other.to_uppercase(),
    }
}

/// Best-match filesystem type for `normalized_path` against parsed mounts,
/// including the Kotlin fuse/sdcardfs refinement via `/mnt/media_rw/*`
/// or the `/data` mount. Returns "Unknown" when nothing matches.
pub fn fs_type_for_path(mounts: &[MountEntry], normalized_path: &str) -> String {
    if normalized_path.is_empty() || mounts.is_empty() {
        return "Unknown".to_string();
    }
    let mut best: Option<&MountEntry> = None;
    for entry in mounts {
        let mp = entry.mount_point.as_str();
        if normalized_path == mp || normalized_path.starts_with(&format!("{mp}/")) {
            if best.map_or(true, |b| mp.len() > b.mount_point.len()) {
                best = Some(entry);
            }
        }
    }
    let mut raw = best
        .map(|b| b.fs_type.to_lowercase())
        .unwrap_or_else(|| "unknown".to_string());

    if raw == "fuse" || raw == "sdcardfs" || best.map_or(false, |b| b.mount_point == "/storage/emulated") {
        let media_rw = mounts.iter().find(|m| {
            m.mount_point.starts_with("/mnt/media_rw/")
                && (normalized_path.contains(m.mount_point.strip_prefix("/mnt/media_rw/").unwrap_or(""))
                    || best.map_or(false, |b| {
                        b.device.contains(m.mount_point.strip_prefix("/mnt/media_rw/").unwrap_or(""))
                    }))
        });
        if let Some(m) = media_rw {
            raw = m.fs_type.to_lowercase();
        } else if let Some(data) = mounts.iter().find(|m| m.mount_point == "/data") {
            raw = data.fs_type.to_lowercase();
        }
    }
    format_fs_name(&raw)
}

/// Convenience used by JNI: canonicalize when possible (mirrors the Kotlin
/// `File(path).canonicalPath` attempt), then match mounts.
pub fn fs_type_for_path_str(path: &str) -> String {
    if path.is_empty() {
        return "Unknown".to_string();
    }
    let normalized = std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string());
    let mounts = read_proc_mounts();
    fs_type_for_path(&mounts, &normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "/dev/block/dm-1 /data f2fs rw,seclabel 0 0\n\
        /dev/fuse /storage/emulated fuse rw 0 0\n\
        /dev/block/vold/public:179,1 /mnt/media_rw/AB12-BC34 exfat rw 0 0\n";

    #[test]
    fn parses_and_formats() {
        let mounts = parse_proc_mounts(SAMPLE);
        assert_eq!(mounts.len(), 3);
        assert_eq!(mounts[1].mount_point, "/storage/emulated");
        assert_eq!(format_fs_name("NTFS3"), "NTFS");
        assert_eq!(format_fs_name("weirdfs"), "WEIRDFS");
    }

    #[test]
    fn best_match_wins() {
        let mounts = parse_proc_mounts(SAMPLE);
        assert_eq!(fs_type_for_path(&mounts, "/data/user/0/x"), "F2FS");
        // fuse under /storage/emulated refines via /mnt/media_rw/<uuid> in device
        let ext = "/dev/fuse /storage/emulated fuse rw 0 0\n\
            /dev/block/vold/public:179,1 /mnt/media_rw/AB12-BC34 exfat rw 0 0\n";
        let m2 = parse_proc_mounts(ext);
        // normalized path contains the volume id -> exfat refinement
        assert_eq!(fs_type_for_path(&m2, "/storage/emulated/0"), "FUSE");
        assert_eq!(fs_type_for_path(&m2, "/nope"), "Unknown");
    }
}
