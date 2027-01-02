//! SMB2/3 client backend (wave 5) over the pure-Rust `smb` crate.
//!
//! The crate is used in its blocking (`single_threaded`) mode: every
//! public function here is synchronous, matching the JNI contract used
//! by the SFTP/WebDAV backends. Kotlin's `SmbProvider` calls these
//! first and falls back to the existing smbj implementation on any
//! failure sentinel, so a Rust-side miss never breaks the mount.

use continuum_core::{Error, Result};
use serde_json::json;
use std::io::{Read, Write};
use std::str::FromStr;
use std::sync::Arc;

fn config_for_port(port: u16) -> smb::ClientConfig {
    if port == 445 || port == 0 {
        smb::ClientConfig::default()
    } else {
        smb::ClientConfig {
            connection: smb::ConnectionConfig {
                port: Some(port),
                ..smb::ConnectionConfig::default()
            },
            ..smb::ClientConfig::default()
        }
    }
}

fn unc(host: &str, share: &str, remote: &str) -> std::result::Result<smb::UncPath, String> {
    let mut full = format!(r"\\{host}\{share}");
    let rel = remote.trim_matches('/');
    if !rel.is_empty() {
        full.push('\\');
        full.push_str(&rel.replace('/', "\\"));
    }
    smb::UncPath::from_str(&full).map_err(|e| format!("unc: {e}"))
}

fn connect(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    share: &str,
) -> Result<smb::Client> {
    let client = smb::Client::new(config_for_port(port));
    let target = unc(host, share, "").map_err(Error)?;
    client
        .share_connect(&target, user, pass.to_string())
        .map_err(|e| Error(format!("smb connect: {e}")))?;
    Ok(client)
}

/// Probe: connect to the share. Returns the JSON shape the SFTP probe
/// uses (`{"ok":true,...}` / `{"ok":false,"error":...}`).
pub fn probe(host: &str, port: u16, user: &str, pass: &str, share: &str) -> String {
    match connect(host, port, user, pass, share) {
        Ok(client) => {
            let _ = client.close();
            json!({"ok": true}).to_string()
        }
        Err(e) => json!({"ok": false, "error": e.0}).to_string(),
    }
}

fn entry_from_info(
    info: &smb::FileIdBothDirectoryInformation,
) -> serde_json::Value {
    let mtime_ms = info
        .last_write_time
        .date_time()
        .assume_utc()
        .unix_timestamp()
        .max(0)
        * 1000;
    json!({
        "name": info.file_name.to_string(),
        "is_dir": info.file_attributes.directory(),
        "size": if info.file_attributes.directory() { 0 } else { info.end_of_file as i64 },
        "mtime_ms": mtime_ms,
    })
}

/// List one directory level as JSON array (SFTP-list shape).
pub fn list(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    share: &str,
    remote: &str,
) -> Result<String> {
    let client = connect(host, port, user, pass, share)?;
    let target = unc(host, share, remote).map_err(Error)?;
    let resource = client
        .create_file(&target, &smb::FileCreateArgs::make_list_dir())
        .map_err(|e| Error(format!("smb open dir: {e}")))?;
    let dir = Arc::new(resource.unwrap_dir());
    let stream = smb::Directory::query(&dir, "*")
        .map_err(|e| Error(format!("smb query: {e}")))?;
    let mut out = Vec::new();
    for entry in stream {
        let entry: smb::FileIdBothDirectoryInformation =
            entry.map_err(|e| Error(format!("smb entry: {e}")))?;
        let entry_name = entry.file_name.to_string();
        if entry_name == "." || entry_name == ".." {
            continue;
        }
        out.push(entry_from_info(&entry));
    }
    let _ = client.close();
    Ok(serde_json::Value::Array(out).to_string())
}

/// Download one remote file to a local path.
pub fn download(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    share: &str,
    remote: &str,
    dest: &str,
) -> Result<()> {
    let client = connect(host, port, user, pass, share)?;
    let target = unc(host, share, remote).map_err(Error)?;
    let args = smb::FileCreateArgs::make_open_existing(
        smb::FileAccessMask::new().with_generic_read(true),
    );
    let resource = client
        .create_file(&target, &args)
        .map_err(|e| Error(format!("smb open: {e}")))?;
    let file = resource.unwrap_file();
    if let Some(parent) = std::path::Path::new(dest).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut out = std::fs::File::create(dest)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut pos: u64 = 0;
    loop {
        let n = file
            .read_block(&mut buf, pos, None, false)
            .map_err(|e| Error(format!("smb read: {e}")))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        pos += n as u64;
    }
    let _ = client.close();
    Ok(())
}

/// Upload one local file, overwriting the remote target.
pub fn upload(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    share: &str,
    src: &str,
    remote: &str,
) -> Result<()> {
    let client = connect(host, port, user, pass, share)?;
    let target = unc(host, share, remote).map_err(Error)?;
    let args = smb::FileCreateArgs::make_overwrite(
        smb::FileAttributes::new(),
        Default::default(),
    )
    .with_desired_access(
        smb::FileAccessMask::new()
            .with_generic_write(true)
            .with_generic_read(true),
    );
    let resource = client
        .create_file(&target, &args)
        .map_err(|e| Error(format!("smb create: {e}")))?;
    let file = resource.unwrap_file();
    let mut input = std::fs::File::open(src)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut pos: u64 = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_block(&buf[..n], pos, None)
            .map_err(|e| Error(format!("smb write: {e}")))?;
        pos += n as u64;
    }
    let _ = file.flush();
    let _ = client.close();
    Ok(())
}

/// Delete a file or empty directory (mark-for-deletion on the handle).
pub fn remove(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    share: &str,
    remote: &str,
    is_dir: bool,
) -> Result<()> {
    let client = connect(host, port, user, pass, share)?;
    let target = unc(host, share, remote).map_err(Error)?;
    let args = if is_dir {
        smb::FileCreateArgs::make_list_dir()
            .with_desired_access(smb::FileAccessMask::new().with_delete(true))
    } else {
        smb::FileCreateArgs::make_open_existing(
            smb::FileAccessMask::new().with_delete(true),
        )
    };
    let resource = client
        .create_file(&target, &args)
        .map_err(|e| Error(format!("smb open for delete: {e}")))?;
    match resource {
        smb::Resource::File(f) => f
            .mark_for_deletion()
            .map_err(|e| Error(format!("smb delete: {e}")))?,
        smb::Resource::Directory(d) => d
            .mark_for_deletion()
            .map_err(|e| Error(format!("smb delete: {e}")))?,
        smb::Resource::Pipe(_) => return Err(Error("smb delete: pipe".into())),
    }
    let _ = client.close();
    Ok(())
}

/// Create a directory. Best-effort: on any failure the Kotlin provider
/// falls back to smbj.
pub fn mkdir(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    share: &str,
    remote: &str,
) -> Result<()> {
    let client = connect(host, port, user, pass, share)?;
    let target = unc(host, share, remote).map_err(Error)?;
    let mut attrs = smb::FileAttributes::new();
    attrs.set_directory(true);
    let args = smb::FileCreateArgs::make_create_new(attrs, Default::default())
        .with_desired_access(smb::FileAccessMask::new().with_generic_write(true));
    let resource = client
        .create_file(&target, &args)
        .map_err(|e| Error(format!("smb mkdir: {e}")))?;
    drop(resource);
    let _ = client.close();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_paths_are_well_formed() {
        let root = unc("nas.local", "media", "").unwrap();
        assert_eq!(root.to_string(), r"\\nas.local\media");
        let nested = unc("nas.local", "media", "Films/2026/movie.mkv").unwrap();
        assert_eq!(nested.to_string(), r"\\nas.local\media\Films\2026\movie.mkv");
        let trimmed = unc("10.0.0.5", "share", "/already/slashed/").unwrap();
        assert_eq!(trimmed.to_string(), r"\\10.0.0.5\share\already\slashed");
    }


    #[test]
    fn probe_without_server_fails_cleanly() {
        // 127.0.0.1:44599 has nothing listening: probe must return the
        // failure JSON shape, never panic.
        let out = probe("127.0.0.1", 44599, "u", "p", "share");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], false);
    }
}
