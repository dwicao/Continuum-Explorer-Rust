//! Blocking FTP client (passive mode) with optional FTPS upgrade — port
//! of the protocol operations `FtpProvider` drives through commons-net:
//! connect/login, LIST, RETR, STOR, DELE, MKD, RMD, RNFR/RNTO, SIZE.
//! FTPS uses explicit AUTH TLS + PBSZ 0 + PROT P over rustls (ring
//! provider, webpki roots). acceptUntrustedCerts connections return an
//! error here so Kotlin keeps its trust-all commons-net path. Active
//! mode is unsupported (JNI yields no-result; Kotlin falls back).

use super::{current_year_utc, epoch_ms, month_from_name, RemoteEntry};
use continuum_core::{err, Error, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// Control/data transport: plain TCP or a rustls TLS stream.
enum DynStream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for DynStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            DynStream::Plain(s) => s.read(buf),
            DynStream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for DynStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            DynStream::Plain(s) => s.write(buf),
            DynStream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            DynStream::Plain(s) => s.flush(),
            DynStream::Tls(s) => s.flush(),
        }
    }
}

fn rustls_client_config() -> Result<Arc<rustls::ClientConfig>> {
    let provider = rustls::crypto::ring::default_provider();
    // rustls 0.23.49: with_root_certificates takes Arc<RootCertStore>.
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| Error(format!("tls versions: {e}")))?
        .with_root_certificates(Arc::new(roots))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn wrap_tls(
    config: &Arc<rustls::ClientConfig>,
    host: &str,
    stream: TcpStream,
) -> Result<DynStream> {
    let server_name: rustls::pki_types::ServerName = host
        .to_string()
        .try_into()
        .map_err(|_| Error(format!("invalid server name: {host}")))?;
    let conn = rustls::ClientConnection::new(config.clone(), server_name)
        .map_err(|e| Error(format!("tls client conn: {e}")))?;
    Ok(DynStream::Tls(Box::new(rustls::StreamOwned::new(conn, stream))))
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const IO_TIMEOUT: Duration = Duration::from_secs(120);

pub struct FtpClient {
    reader: BufReader<DynStream>,
    tls_config: Option<Arc<rustls::ClientConfig>>,
    tls_host: String,
}

struct Response {
    code: u32,
    #[allow(dead_code)]
    text: String,
}

impl FtpClient {
    pub fn connect(
        host: &str,
        port: u16,
        user: &str,
        password: &str,
        use_tls: bool,
        accept_untrusted: bool,
    ) -> Result<Self> {
        if use_tls && accept_untrusted {
            // Trust-all FTPS stays on the Kotlin commons-net path by design.
            return err("unsupported-trust-all");
        }
        let addr = (host, port)
            .to_socket_addrs()
            .map_err(|e| Error(format!("dns: {e}")))?
            .next()
            .ok_or_else(|| Error(format!("cannot resolve {host}:{port}")))?;
        let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .map_err(|e| Error(format!("connect: {e}")))?;
        stream.set_read_timeout(Some(IO_TIMEOUT)).ok();
        stream.set_write_timeout(Some(IO_TIMEOUT)).ok();
        let mut client = FtpClient {
            reader: BufReader::new(DynStream::Plain(stream)),
            tls_config: None,
            tls_host: host.to_string(),
        };
        let greeting = client.read_response()?;
        if !(200..300).contains(&greeting.code) {
            return err(format!("server rejected connection ({})", greeting.code));
        }
        if use_tls {
            client.command_expect("AUTH TLS", 234)?;
            if !client.reader.buffer().is_empty() {
                return err("tls-upgrade-buffered");
            }
            let config = rustls_client_config()?;
            let inner = client.reader.into_inner();
            let plain = match inner {
                DynStream::Plain(s) => s,
                DynStream::Tls(_) => return err("tls-upgrade-twice"),
            };
            client.reader = BufReader::new(wrap_tls(&config, host, plain)?);
            client.tls_config = Some(config);
            client.command_expect("PBSZ 0", 200)?;
            client.command_expect("PROT P", 200)?;
        }
        let user_resp = client.command(&format!(
            "USER {}",
            if user.is_empty() { "anonymous" } else { user }
        ))?;
        if user_resp.code == 331 {
            // Server wants a password.
            let resp = client.command(&format!(
                "PASS {}",
                if user.is_empty() { "anonymous@" } else { password }
            ))?;
            if !(200..300).contains(&resp.code) {
                return err(format!("authentication failed ({})", resp.code));
            }
        } else if !(200..300).contains(&user_resp.code) {
            return err(format!("authentication failed ({})", user_resp.code));
        }
        client.command_expect("TYPE I", 200)?;
        Ok(client)
    }

    fn read_response(&mut self) -> Result<Response> {
        loop {
            let mut line = String::new();
            let n = self.reader.read_line(&mut line)?;
            if n == 0 {
                return err("connection closed");
            }
            let final_line = line.clone();
            let code: u32 = line.get(0..3).and_then(|s| s.parse().ok()).unwrap_or(0);
            // Multiline: "220-..." continues until "220 ..." arrives.
            if line.len() > 3 && line.as_bytes()[3] == b'-' {
                continue;
            }
            return Ok(Response { code, text: final_line });
        }
    }

    fn command(&mut self, cmd: &str) -> Result<Response> {
        let writer = self.reader.get_mut();
        writer.write_all(cmd.as_bytes())?;
        writer.write_all(b"\r\n")?;
        writer.flush()?;
        self.read_response()
    }

    fn command_expect(&mut self, cmd: &str, expect: u32) -> Result<Response> {
        let resp = self.command(cmd)?;
        if resp.code != expect {
            return err(format!("{cmd} -> {} (expected {expect})", resp.code));
        }
        Ok(resp)
    }

    /// Enter passive mode and connect the data socket (TLS-wrapped when
    /// the control connection negotiated FTPS with PROT P).
    fn open_data(&mut self) -> Result<DynStream> {
        let resp = self.command_expect("PASV", 227)?;
        let (host, port) = parse_pasv(&resp.text).ok_or_else(|| Error("bad PASV reply".into()))?;
        let addr: std::net::SocketAddr = format!("{host}:{port}")
            .parse()
            .map_err(|e: std::net::AddrParseError| Error(format!("pasv addr: {e}")))?;
        let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .map_err(|e| Error(format!("data connect: {e}")))?;
        stream.set_read_timeout(Some(IO_TIMEOUT)).ok();
        stream.set_write_timeout(Some(IO_TIMEOUT)).ok();
        match &self.tls_config {
            Some(config) => {
                let config = config.clone();
                let host = self.tls_host.clone();
                wrap_tls(&config, &host, stream)
            }
            None => Ok(DynStream::Plain(stream)),
        }
    }

    pub fn list(&mut self, path: &str) -> Result<Vec<RemoteEntry>> {
        let mut data = self.open_data()?;
        let cmd = if path.is_empty() || path == "/" {
            "LIST".to_string()
        } else {
            format!("LIST {}", escape_arg(path))
        };
        self.command(&cmd)?;
        let mut buf = Vec::new();
        data.read_to_end(&mut buf)?;
        let _ = self.read_response()?; // 226 transfer complete
        let text = String::from_utf8_lossy(&buf);
        let mut out = Vec::new();
        for line in text.lines() {
            if let Some(entry) = parse_list_line(line) {
                if entry.name != "." && entry.name != ".." {
                    out.push(entry);
                }
            }
        }
        Ok(out)
    }

    pub fn download(&mut self, remote: &str, dest: &str) -> Result<()> {
        let mut data = self.open_data()?;
        self.command(&format!("RETR {}", escape_arg(remote)))?;
        let mut file = std::fs::File::create(dest)?;
        std::io::copy(&mut data, &mut file)?;
        drop(data);
        drop(file);
        self.read_response()?;
        Ok(())
    }

    pub fn upload(&mut self, src: &str, remote: &str) -> Result<()> {
        let mut data = self.open_data()?;
        self.command(&format!("STOR {}", escape_arg(remote)))?;
        let mut file = std::fs::File::open(src)?;
        std::io::copy(&mut file, &mut data)?;
        drop(data);
        self.read_response()?;
        Ok(())
    }

    pub fn delete(&mut self, path: &str) -> Result<()> {
        self.command_expect(&format!("DELE {}", escape_arg(path)), 250).map(|_| ())
    }

    pub fn make_dir(&mut self, path: &str) -> Result<()> {
        self.command_expect(&format!("MKD {}", escape_arg(path)), 257).map(|_| ())
    }

    pub fn remove_dir(&mut self, path: &str) -> Result<()> {
        self.command_expect(&format!("RMD {}", escape_arg(path)), 250).map(|_| ())
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.command_expect(&format!("RNFR {}", escape_arg(from)), 350)?;
        self.command_expect(&format!("RNTO {}", escape_arg(to)), 250).map(|_| ())
    }

    pub fn size(&mut self, path: &str) -> Result<i64> {
        let resp = self.command(&format!("SIZE {}", escape_arg(path)))?;
        if resp.code != 213 {
            return err(format!("SIZE -> {}", resp.code));
        }
        let num: String = resp
            .text
            .chars()
            .skip(3)
            .filter(|c| c.is_ascii_digit())
            .collect();
        num.parse::<i64>().map_err(|e| Error(format!("size parse: {e}")))
    }

    pub fn quit(mut self) {
        let _ = self.command("QUIT");
    }
}

/// FTP arguments must be a single CR/LF-free token stream; strip CR/LF.
/// (Spaces inside paths are legal on the wire after the command verb.)
fn escape_arg(arg: &str) -> String {
    arg.replace(['\r', '\n'], "")
}

fn parse_pasv(text: &str) -> Option<(String, u16)> {
    let start = text.find('(')?;
    let end = text.find(')')?;
    let parts: Vec<&str> = text[start + 1..end].split(',').collect();
    if parts.len() != 6 {
        return None;
    }
    let nums: Vec<u16> = parts.iter().map(|p| p.trim().parse().ok()).collect::<Option<Vec<_>>>()?;
    let host = format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3]);
    let port = nums[4] * 256 + nums[5];
    Some((host, port))
}

/// Parse one LIST line. Handles Unix `ls -l` style (what commons-net's
/// forced UNIX parser produced) and DOS/Windows style.
pub fn parse_list_line(line: &str) -> Option<RemoteEntry> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    // DOS: MM-DD-YY HH:MM(AM|PM) <DIR>|size name...
    if tokens[0].contains('-') && tokens.len() >= 4 && (tokens[2].eq_ignore_ascii_case("<DIR>") || tokens[2].chars().all(|c| c.is_ascii_digit())) {
        let name = tokens[3..].join(" ");
        let is_dir = tokens[2].eq_ignore_ascii_case("<DIR>");
        let size = if is_dir { 0 } else { tokens[2].parse().unwrap_or(0) };
        return Some(RemoteEntry { name, is_dir, size, mtime_ms: 0, mime_type: None });
    }
    // Unix: perms links owner group size Mon day year|time name...
    if tokens.len() < 9 {
        return None;
    }
    let perms = tokens[0];
    if perms.is_empty() || !(perms.starts_with('-') || perms.starts_with('d') || perms.starts_with('l')) {
        return None;
    }
    let is_dir = perms.starts_with('d');
    let size: i64 = tokens[4].parse().unwrap_or(0);
    let mon = month_from_name(tokens[5])?;
    let day: u32 = tokens[6].parse().ok()?;
    let (hh, mm, year) = if tokens[7].contains(':') {
        let mut it = tokens[7].split(':');
        (
            it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            current_year_utc(),
        )
    } else {
        (0, 0, tokens[7].parse().ok()?)
    };
    let mut name = tokens[8..].join(" ");
    if perms.starts_with('l') {
        if let Some(idx) = name.find(" -> ") {
            name.truncate(idx);
        }
    }
    Some(RemoteEntry {
        name,
        is_dir,
        size: if is_dir { 0 } else { size },
        mtime_ms: epoch_ms(year, mon, day, hh, mm),
        mime_type: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasv_parsing() {
        assert_eq!(
            parse_pasv("227 Entering Passive Mode (192,168,1,20,19,136)."),
            Some(("192.168.1.20".to_string(), 5000))
        );
    }

    #[test]
    fn unix_list_lines() {
        let dir = parse_list_line("drwxr-xr-x  2 owner group 4096 Jan  2  2024 My Docs").unwrap();
        assert!(dir.is_dir);
        assert_eq!(dir.name, "My Docs");
        assert_eq!(dir.mtime_ms, epoch_ms(2024, 1, 2, 0, 0));

        let file = parse_list_line("-rw-r--r--  1 owner group  123 Dec 31 23:59 a b.txt").unwrap();
        assert!(!file.is_dir);
        assert_eq!(file.size, 123);
        assert_eq!(file.name, "a b.txt");

        let link = parse_list_line("lrwxrwxrwx  1 owner group    4 Mar  3 12:00 link -> target").unwrap();
        assert_eq!(link.name, "link");

        assert!(parse_list_line("total 42").is_none());
    }

    #[test]
    fn dos_list_lines() {
        let e = parse_list_line("01-02-24  10:00AM       <DIR>          Folder").unwrap();
        assert!(e.is_dir);
        assert_eq!(e.name, "Folder");
    }
}
