//! Extension/kind classification.
//! Ports the category lists in `SearchManager.getFileKind` and
//! `UniversalFileExtensions.getFileType` (zip/rar/7z/tar/gz archives;
//! jpg/bmp/png/gif/webp images; mp4/mkv/avi/mov/webm video;
//! mp3/wav/ogg/m4a/flac audio; txt/doc/docx/odt/pdf documents).

/// Broad kind of a file by extension, mirroring `getFileType`'s when-branches
/// plus the `getFileKind` document/archive extension lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Folder,
    Archive,
    Image,
    Video,
    Audio,
    Document,
    Unknown,
}

impl FileKind {
    /// Lowercase kind word used by the search `kind:` term.
    pub fn as_str(&self) -> &'static str {
        match self {
            FileKind::Folder => "folder",
            FileKind::Archive => "archive",
            FileKind::Image => "image",
            FileKind::Video => "video",
            FileKind::Audio => "audio",
            FileKind::Document => "document",
            FileKind::Unknown => "unknown",
        }
    }
}

pub fn kind_for_extension(ext: &str) -> FileKind {
    match ext.to_lowercase().as_str() {
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" => FileKind::Archive,
        "jpg" | "jpeg" | "bmp" | "png" | "gif" | "webp" => FileKind::Image,
        "mp4" | "mkv" | "avi" | "mov" | "webm" => FileKind::Video,
        "mp3" | "wav" | "ogg" | "m4a" | "flac" => FileKind::Audio,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "odt" => FileKind::Document,
        _ => FileKind::Unknown,
    }
}

/// Port of `SearchManager.getFileKind`. `mime_from_ext` is the result of the
/// platform MIME lookup (Android `MimeTypeMap` in Kotlin; the caller supplies
/// the top-level type or None). Returns the lowercase kind word.
pub fn file_kind(
    name: &str,
    is_directory: bool,
    mime_type: Option<&str>,
    mime_from_ext: Option<&str>,
) -> String {
    if is_directory {
        return "folder".to_string();
    }
    if let Some(mime) = mime_type {
        let lower = mime.to_lowercase();
        let top = lower.split('/').next().unwrap_or("");
        if ["audio", "video", "image", "text"].contains(&top) {
            return top.to_string();
        }
        if lower == "application/pdf" || lower.contains("msword") || lower.contains("officedocument") {
            return "document".to_string();
        }
        if lower == "application/zip" || lower.contains("archive") || lower.contains("compressed") {
            return "archive".to_string();
        }
    }
    let ext = match name.rfind('.') {
        Some(i) => &name[i + 1..],
        None => "",
    };
    let kind = kind_for_extension(ext);
    if kind != FileKind::Unknown {
        return kind.as_str().to_string();
    }
    match mime_from_ext {
        Some(top) => top.split('/').next().unwrap_or("unknown").to_lowercase(),
        None => "unknown".to_string(),
    }
}

/// True for archive extensions the app browses (mirrors `ZipUtils` name checks:
/// zip/jar/apk/7z/rar listed; tar/gz recognized as archives by kind but not
/// entered by the archive viewer).
pub fn is_archive_extension(ext: &str) -> bool {
    matches!(ext.to_lowercase().as_str(), "zip" | "jar" | "apk" | "7z" | "rar")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_lists_match_kotlin() {
        assert_eq!(kind_for_extension("ZIP"), FileKind::Archive);
        assert_eq!(kind_for_extension("png"), FileKind::Image);
        assert_eq!(kind_for_extension("mkv"), FileKind::Video);
        assert_eq!(kind_for_extension("flac"), FileKind::Audio);
        assert_eq!(kind_for_extension("docx"), FileKind::Document);
        assert_eq!(kind_for_extension("xyz"), FileKind::Unknown);
    }

    #[test]
    fn file_kind_priority() {
        assert_eq!(file_kind("x", true, None, None), "folder");
        assert_eq!(file_kind("a.mp3", false, Some("audio/mpeg"), None), "audio");
        assert_eq!(file_kind("a.pdf", false, Some("application/pdf"), None), "document");
        assert_eq!(file_kind("a.zip", false, None, None), "archive");
        assert_eq!(file_kind("a.bin", false, None, Some("application/octet-stream")), "application");
        assert_eq!(file_kind("a.bin", false, None, None), "unknown");
    }
}
