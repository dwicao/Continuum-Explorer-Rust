//! SFTP client over russh + russh-sftp with JSch-compatible host-key
//! pinning — port of the `SftpProvider` operations (list, download,
//! upload, delete file/dir, mkdir, rename).
//!
//! Each call opens a fresh SSH connection (password auth). Private-key
//! auth stays on the Kotlin/JSch path (JNI yields no-result for it).
//!
//! Host-key protocol (TOFU parity with the Kotlin JSch flow):
//! - the caller passes the pinned key as `algo:base64(blob)` (empty = none);
//! - the handler computes the observed pin + `SHA256:...` fingerprint;
//! - an empty expected pin accepts-and-reports (Kotlin prompts/persists),
//!   a non-empty pin accepts only on an exact match.
//! The observed key is returned alongside every successful operation so
//! the JNI layer can surface it via the header protocol.

use super::{base64_encode, RemoteEntry};
use continuum_core::{Error, Result};
use russh_sftp::client::SftpSession;
use sha2::Digest;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const OP_TIMEOUT: Duration = Duration::from_secs(300);

/// Observed server host key: JSch-style `algo:base64` pin + OpenSSH
/// `SHA256:...` fingerprint (unpadded base64).
#[derive(Clone, Debug, Default)]
pub struct SftpHostKey {
    pub pin: String,
    pub fingerprint: String,
}

#[derive(Clone)]
struct HostKeyHandler {
    expected_pin: String,
    observed: Arc<Mutex<Option<SftpHostKey>>>,
}

fn pin_and_fingerprint(key: &russh::keys::PublicKey) -> Option<SftpHostKey> {
    let blob = key.to_bytes().ok()?;
    let mut buf = vec![0u8; 4096];
    let line = key.encode_openssh(&mut buf).ok()?;
    let alg = line.split_whitespace().next()?;
    let pin = format!("{alg}:{}", base64_encode(&blob));
    let digest = sha2::Sha256::digest(&blob);
    let fingerprint = format!(
        "SHA256:{}",
        base64_encode(&digest).trim_end_matches('=')
    );
    Some(SftpHostKey { pin, fingerprint })
}

impl russh::client::Handler for HostKeyHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let pk = server_public_key.public_key();
        let observed_key = pin_and_fingerprint(&pk);
        let matched = matches!(&observed_key, Some(hk) if hk.pin == self.expected_pin);
        if let Ok(mut slot) = self.observed.lock() {
            *slot = observed_key;
        }
        if self.expected_pin.is_empty() {
            Ok(true)
        } else {
            Ok(matched)
        }
    }
}

struct Conn {
    sftp: SftpSession,
    observed: Arc<Mutex<Option<SftpHostKey>>>,
}

fn host_key_of(observed: &Arc<Mutex<Option<SftpHostKey>>>) -> SftpHostKey {
    observed
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default()
}

async fn connect(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    expected_pin: &str,
) -> std::result::Result<Conn, Error> {
    let observed = Arc::new(Mutex::new(None));
    let handler = HostKeyHandler {
        expected_pin: expected_pin.to_string(),
        observed: observed.clone(),
    };
    let config = Arc::new(russh::client::Config::default());
    let mut session = russh::client::connect(config, (host, port), handler)
        .await
        .map_err(|e| Error(format!("ssh connect: {e}")))?;
    let auth = session
        .authenticate_password(user, password)
        .await
        .map_err(|e| Error(format!("ssh auth: {e}")))?;
    if !auth.success() {
        return Err(Error(
            "sftp authentication failed (unsupported-auth)".to_string(),
        ));
    }
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|e| Error(format!("channel open: {e}")))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| Error(format!("sftp subsystem: {e}")))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| Error(format!("sftp init: {e}")))?;
    Ok(Conn { sftp, observed })
}

fn run<T, F>(fut: F) -> Result<T>
where
    F: std::future::Future<Output = std::result::Result<T, Error>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error(format!("tokio runtime: {e}")))?;
    rt.block_on(async move {
        match tokio::time::timeout(OP_TIMEOUT, fut).await {
            Ok(r) => r,
            Err(_) => Err(Error("sftp operation timed out".to_string())),
        }
    })
}

pub fn list(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    path: &str,
    expected_pin: &str,
) -> Result<(Vec<RemoteEntry>, SftpHostKey)> {
    let (host, port, user, password, path, expected_pin) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
        path.to_string(),
        expected_pin.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, &expected_pin).await?;
        let entries = conn
            .sftp
            .read_dir(path)
            .await
            .map_err(|e| Error(format!("sftp readdir: {e}")))?;
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.file_name().to_string();
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let md = entry.metadata();
            out.push(RemoteEntry {
                name,
                is_dir: md.is_dir(),
                size: md.size.unwrap_or(0) as i64,
                mtime_ms: md.mtime.map(|s| s as i64 * 1000).unwrap_or(0),
                mime_type: None,
            });
        }
        Ok((out, host_key_of(&conn.observed)))
    })
}

pub fn download(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    remote: &str,
    dest: &str,
    expected_pin: &str,
) -> Result<SftpHostKey> {
    let (host, port, user, password, remote, dest, expected_pin) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
        remote.to_string(),
        dest.to_string(),
        expected_pin.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, &expected_pin).await?;
        let mut file = conn
            .sftp
            .open(remote)
            .await
            .map_err(|e| Error(format!("sftp open: {e}")))?;
        let mut local = tokio::fs::File::create(&dest)
            .await
            .map_err(|e| Error(format!("local create: {e}")))?;
        tokio::io::copy(&mut file, &mut local)
            .await
            .map_err(|e| Error(format!("sftp download: {e}")))?;
        let _ = file.close().await;
        Ok(host_key_of(&conn.observed))
    })
}

pub fn upload(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    src: &str,
    remote: &str,
    expected_pin: &str,
) -> Result<SftpHostKey> {
    let (host, port, user, password, src, remote, expected_pin) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
        src.to_string(),
        remote.to_string(),
        expected_pin.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, &expected_pin).await?;
        let mut local = tokio::fs::File::open(&src)
            .await
            .map_err(|e| Error(format!("local open: {e}")))?;
        let mut file = conn
            .sftp
            .create(remote)
            .await
            .map_err(|e| Error(format!("sftp create: {e}")))?;
        tokio::io::copy(&mut local, &mut file)
            .await
            .map_err(|e| Error(format!("sftp upload: {e}")))?;
        let _ = file.close().await;
        Ok(host_key_of(&conn.observed))
    })
}

pub fn remove(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    path: &str,
    is_dir: bool,
    expected_pin: &str,
) -> Result<SftpHostKey> {
    let (host, port, user, password, path, expected_pin) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
        path.to_string(),
        expected_pin.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, &expected_pin).await?;
        if is_dir {
            conn.sftp
                .remove_dir(path)
                .await
                .map_err(|e| Error(format!("sftp rmdir: {e}")))?;
        } else {
            conn.sftp
                .remove_file(path)
                .await
                .map_err(|e| Error(format!("sftp remove: {e}")))?;
        }
        Ok(host_key_of(&conn.observed))
    })
}

pub fn make_dir(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    path: &str,
    expected_pin: &str,
) -> Result<SftpHostKey> {
    let (host, port, user, password, path, expected_pin) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
        path.to_string(),
        expected_pin.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, &expected_pin).await?;
        conn.sftp
            .create_dir(path)
            .await
            .map_err(|e| Error(format!("sftp mkdir: {e}")))?;
        Ok(host_key_of(&conn.observed))
    })
}

pub fn rename(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    from: &str,
    to: &str,
    expected_pin: &str,
) -> Result<SftpHostKey> {
    let (host, port, user, password, from, to, expected_pin) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
        from.to_string(),
        to.to_string(),
        expected_pin.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, &expected_pin).await?;
        conn.sftp
            .rename(from, to)
            .await
            .map_err(|e| Error(format!("sftp rename: {e}")))?;
        Ok(host_key_of(&conn.observed))
    })
}

/// Connect-only host-key probe (TOFU first contact): establishes the SSH
/// connection with no expected pin, observes the server key, and drops
/// the connection without running any operation. Kotlin prompts the user
/// and persists the pin; subsequent operations pass it as `expected_pin`.
pub fn probe(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
) -> Result<SftpHostKey> {
    let (host, port, user, password) = (
        host.to_string(),
        port,
        user.to_string(),
        password.to_string(),
    );
    run(async move {
        let conn = connect(&host, port, &user, &password, "").await?;
        Ok(host_key_of(&conn.observed))
    })
}
