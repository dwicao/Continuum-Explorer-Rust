//! Domain model + search engine, ported from Kotlin
//! (`model/FileModels.kt`, `model/StorageProvider.kt`,
//! `managers/SearchManager.kt`, `utils/UniversalFileExtensions.kt` kind lists).
//! The search port is behavior-faithful, including left-associative
//! AND/OR/NOT parsing with implicit AND and the `kind:` term prefix.

pub mod classify;
pub mod search;
pub mod settings_backup;

use serde::{Deserialize, Serialize};

/// Wire mirror of Kotlin `UniversalFile` (provider object itself stays in
/// Kotlin; the JNI layer maps entries back to the originating provider).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub is_directory: bool,
    pub last_modified: i64,
    pub length: i64,
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

impl FileEntry {
    pub fn new(name: impl Into<String>, is_directory: bool, provider_id: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            is_directory,
            last_modified: 0,
            length: 0,
            provider_id: provider_id.into(),
            parent_id: None,
            mime_type: None,
        }
    }

    /// Extension without the dot, lowercased (Kotlin `substringAfterLast('.', "")`).
    pub fn extension(&self) -> String {
        match self.name.rfind('.') {
            Some(i) => self.name[i + 1..].to_lowercase(),
            None => String::new(),
        }
    }
}

/// Provider kinds, mirroring Kotlin `ProviderKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Local,
    Saf,
    Archive,
    Shizuku,
    NetworkFtp,
    NetworkSftp,
    NetworkWebDav,
    NetworkSmb,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderKind::Local => "LOCAL",
            ProviderKind::Saf => "SAF",
            ProviderKind::Archive => "ARCHIVE",
            ProviderKind::Shizuku => "SHIZUKU",
            ProviderKind::NetworkFtp => "NETWORK_FTP",
            ProviderKind::NetworkSftp => "NETWORK_SFTP",
            ProviderKind::NetworkWebDav => "NETWORK_WEBDAV",
            ProviderKind::NetworkSmb => "NETWORK_SMB",
        }
    }
}

/// Library destinations, mirroring Kotlin `LibraryItem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryItem {
    None,
    Home,
    Recent,
    Gallery,
    Videos,
    Music,
    Downloads,
    Documents,
    Archives,
    Apks,
    RecycleBin,
    Games,
    InternalStorage,
    NetworkStorages,
}

/// Network protocols with the same default ports as Kotlin `NetworkProtocol`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkProtocol {
    Ftp,
    Sftp,
    WebDav,
    Smb,
}

impl NetworkProtocol {
    pub fn default_port(&self) -> u16 {
        match self {
            NetworkProtocol::Ftp => 21,
            NetworkProtocol::Sftp => 22,
            NetworkProtocol::WebDav => 443,
            NetworkProtocol::Smb => 445,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_extraction() {
        assert_eq!(FileEntry::new("Photo.JPG", false, "/x").extension(), "jpg");
        assert_eq!(FileEntry::new("noext", false, "/x").extension(), "");
        assert_eq!(FileEntry::new(".hidden", false, "/x").extension(), "hidden");
    }

    #[test]
    fn entry_json_roundtrip() {
        let e = FileEntry::new("a.txt", false, "/a.txt");
        let json = serde_json::to_string(&e).unwrap();
        let back: FileEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }
}
