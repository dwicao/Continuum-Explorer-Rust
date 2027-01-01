//! Minimal WebDAV client: plain HTTP/1.1 over std (no TLS stack needed)
//! and HTTPS via a reqwest blocking client (rustls + webpki roots).
//! PROPFIND listing, GET download, PUT upload, DELETE, MKCOL, MOVE.
//! The HTTPS path honors acceptUntrustedCerts via
//! `danger_accept_invalid_certs`, matching the Kotlin dav4jvm setting.

use super::{
    base64_encode, parse_http_date, percent_decode, percent_encode_path, RemoteEntry,
};
use continuum_core::{err, Error, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);

pub struct WebDavClient {
    /// `host:port` authority.
    authority: String,
    /// URL path prefix from the base URL ("" or "/dav/..."), no trailing '/'.
    prefix: String,
    user: String,
    password: String,
    /// Full base URL (used by the reqwest HTTPS path).
    base_url: String,
    https: bool,
    #[allow(dead_code)]
    accept_untrusted: bool,
    client2: Option<reqwest::blocking::Client>,
}

struct ResponseInfo {
    status: u16,
    content_length: Option<u64>,
    chunked: bool,
}

impl WebDavClient {
    /// Parse `scheme://authority[/prefix]` (http + https).
    pub fn new(base_url: &str, user: &str, password: &str) -> Result<Self> {
        Self::new_tls(base_url, user, password, false)
    }

    pub fn new_tls(
        base_url: &str,
        user: &str,
        password: &str,
        #[allow(dead_code)]
    accept_untrusted: bool,
    ) -> Result<Self> {
        let (rest, https) = if let Some(r) = base_url.strip_prefix("https://") {
            (r, true)
        } else if let Some(r) = base_url.strip_prefix("http://") {
            (r, false)
        } else {
            return err("unsupported-scheme");
        };
        let (authority, prefix) = match rest.find('/') {
            Some(i) => (rest[..i].to_string(), rest[i..].trim_end_matches('/').to_string()),
            None => (rest.to_string(), String::new()),
        };
        if authority.is_empty() {
            return err("empty authority");
        }
        let client2 = if https {
            // Auth is applied per-request (with_auth): reqwest 0.12 has no
            // builder-level basic_auth, and the header value is shared
            // with the plain-HTTP std path.
            let store = reqwest::blocking::Client::builder()
                .timeout(TIMEOUT)
                .danger_accept_invalid_certs(accept_untrusted);
            Some(
                store
                    .build()
                    .map_err(|e| Error(format!("reqwest build: {e}")))?,
            )
        } else {
            None
        };
        Ok(Self {
            authority,
            prefix,
            user: user.to_string(),
            password: password.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            https,
            accept_untrusted,
            client2,
        })
    }

    fn url_path(&self, dav_path: &str) -> String {
        let p = if dav_path.starts_with('/') {
            dav_path.to_string()
        } else {
            format!("/{dav_path}")
        };
        format!("{}{}", self.prefix, percent_encode_path(&p))
    }

    fn auth_header(&self) -> Option<String> {
        if self.user.is_empty() {
            None
        } else {
            Some(format!(
                "Basic {}",
                base64_encode(format!("{}:{}", self.user, self.password).as_bytes())
            ))
        }
    }

    fn connect(&self) -> Result<BufReader<TcpStream>> {
        let host_port = if self.authority.contains(':') {
            self.authority.clone()
        } else {
            format!("{}:80", self.authority)
        };
        let addr = host_port
            .to_socket_addrs()
            .map_err(|e| Error(format!("dns: {e}")))?
            .next()
            .ok_or_else(|| Error("cannot resolve".into()))?;
        let stream = TcpStream::connect_timeout(&addr, TIMEOUT)
            .map_err(|e| Error(format!("connect: {e}")))?;
        stream.set_read_timeout(Some(TIMEOUT)).ok();
        stream.set_write_timeout(Some(TIMEOUT)).ok();
        Ok(BufReader::new(stream))
    }

    /// Send a request head and read the status/headers.
    /// Returns the buffered reader positioned at the body.
    fn request(
        &self,
        method: &str,
        dav_path: &str,
        extra_headers: &[(String, String)],
        body_len: Option<u64>,
    ) -> Result<(BufReader<TcpStream>, ResponseInfo)> {
        let mut reader = self.send_head(method, dav_path, extra_headers, body_len)?;
        let info = read_response_head(&mut reader)?;
        Ok((reader, info))
    }

    /// Write only the request head (for PUT: body follows before any
    /// response is read, otherwise both sides deadlock).
    fn send_head(
        &self,
        method: &str,
        dav_path: &str,
        extra_headers: &[(String, String)],
        body_len: Option<u64>,
    ) -> Result<BufReader<TcpStream>> {
        let mut reader = self.connect()?;
        let mut head = format!(
            "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
            self.url_path(dav_path),
            self.authority
        );
        if let Some(auth) = self.auth_header() {
            head.push_str(&format!("Authorization: {auth}\r\n"));
        }
        for (k, v) in extra_headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        if method == "PROPFIND" {
            head.push_str("Depth: 1\r\nContent-Type: application/xml\r\nContent-Length: 0\r\n");
        } else if let Some(len) = body_len {
            head.push_str(&format!("Content-Length: {len}\r\n"));
        }
        head.push_str("\r\n");
        reader.get_mut().write_all(head.as_bytes())?;
        Ok(reader)
    }

    pub fn list(&self, dav_path: &str) -> Result<Vec<RemoteEntry>> {
        if self.https {
            return self.list_https(dav_path);
        }
        let (mut reader, info) = self.request("PROPFIND", dav_path, &[], None)?;
        if info.status != 207 {
            return err(format!("PROPFIND -> {}", info.status));
        }
        let mut body = Vec::new();
        read_body(&mut reader, &info, &mut body)?;
        let xml = String::from_utf8_lossy(&body);
        Ok(parse_propfind(&xml, dav_path))
    }

    pub fn download(&self, dav_path: &str, dest: &str) -> Result<()> {
        if self.https {
            return self.download_https(dav_path, dest);
        }
        let (mut reader, info) = self.request("GET", dav_path, &[], None)?;
        if !(200..300).contains(&info.status) {
            return err(format!("GET -> {}", info.status));
        }
        let mut file = std::fs::File::create(dest)?;
        copy_body_to_file(&mut reader, &info, &mut file)
    }

    pub fn upload(&self, src: &str, dav_path: &str) -> Result<()> {
        if self.https {
            return self.upload_https(src, dav_path);
        }
        let len = std::fs::metadata(src)?.len();
        let mut reader = self.send_head("PUT", dav_path, &[], Some(len))?;
        let mut file = std::fs::File::open(src)?;
        // Head is on the wire; stream the file body, then read the response.
        let mut buf = [0u8; 8192];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            reader.get_mut().write_all(&buf[..n])?;
        }
        reader.get_mut().flush()?;
        let info = read_response_head(&mut reader)?;
        if !(200..300).contains(&info.status) {
            return err(format!("PUT -> {}", info.status));
        }
        Ok(())
    }

    pub fn delete(&self, dav_path: &str) -> Result<()> {
        if self.https {
            return self.simple_https("DELETE", dav_path, None);
        }
        let (_r, info) = self.request("DELETE", dav_path, &[], None)?;
        if (200..300).contains(&info.status) {
            Ok(())
        } else {
            err(format!("DELETE -> {}", info.status))
        }
    }

    pub fn make_dir(&self, dav_path: &str) -> Result<()> {
        if self.https {
            return self.simple_https("MKCOL", dav_path, None);
        }
        let (_r, info) = self.request("MKCOL", dav_path, &[], None)?;
        if (200..300).contains(&info.status) {
            Ok(())
        } else {
            err(format!("MKCOL -> {}", info.status))
        }
    }

    pub fn move_path(&self, from: &str, to: &str) -> Result<()> {
        if self.https {
            let destination = format!("{}{}", self.base_url, self.url_path(to));
            return self.simple_https("MOVE", from, Some(&destination));
        }
        let destination = format!("http://{}{}", self.authority, self.url_path(to));
        let headers = vec![("Destination".to_string(), destination)];
        let (_r, info) = self.request("MOVE", from, &headers, None)?;
        if (200..300).contains(&info.status) {
            Ok(())
        } else {
            err(format!("MOVE -> {}", info.status))
        }
    }
}

impl WebDavClient {
    fn with_auth(
        &self,
        req: reqwest::blocking::RequestBuilder,
    ) -> reqwest::blocking::RequestBuilder {
        match self.auth_header() {
            Some(h) => req.header("Authorization", h),
            None => req,
        }
    }

    fn https_url(&self, dav_path: &str) -> String {
        format!("{}{}", self.base_url, self.url_path(dav_path))
    }

    fn client2(&self) -> Result<&reqwest::blocking::Client> {
        self.client2
            .as_ref()
            .ok_or_else(|| Error("https client missing".to_string()))
    }

    fn list_https(&self, dav_path: &str) -> Result<Vec<RemoteEntry>> {
        let resp = self.with_auth(
            self.client2()?
                .request(reqwest::Method::from_bytes(b"PROPFIND").unwrap(), self.https_url(dav_path))
                .header("Depth", "1"),
        )
            .send()
            .map_err(|e| Error(format!("PROPFIND https: {e}")))?;
        if resp.status().as_u16() != 207 {
            return err(format!("PROPFIND https -> {}", resp.status()));
        }
        let xml = resp.text().map_err(|e| Error(format!("body: {e}")))?;
        Ok(parse_propfind(&xml, dav_path))
    }

    fn download_https(&self, dav_path: &str, dest: &str) -> Result<()> {
        let mut resp = self.with_auth(self.client2()?.get(self.https_url(dav_path)))
            .send()
            .map_err(|e| Error(format!("GET https: {e}")))?;
        if !resp.status().is_success() {
            return err(format!("GET https -> {}", resp.status()));
        }
        let mut file = std::fs::File::create(dest)?;
        std::io::copy(&mut resp, &mut file)
            .map_err(|e| Error(format!("download write: {e}")))?;
        Ok(())
    }

    fn upload_https(&self, src: &str, dav_path: &str) -> Result<()> {
        let bytes = std::fs::read(src)?;
        let resp = self.with_auth(self.client2()?.put(self.https_url(dav_path)))
            .body(bytes)
            .send()
            .map_err(|e| Error(format!("PUT https: {e}")))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            err(format!("PUT https -> {}", resp.status()))
        }
    }

    fn simple_https(
        &self,
        method: &str,
        dav_path: &str,
        destination: Option<&str>,
    ) -> Result<()> {
        let m = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| Error(format!("bad method {method}")))?;
        let mut req = self.with_auth(self.client2()?.request(m, self.https_url(dav_path)));
        if let Some(d) = destination {
            req = req.header("Destination", d);
        }
        let resp = req
            .send()
            .map_err(|e| Error(format!("{method} https: {e}")))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            err(format!("{method} https -> {}", resp.status()))
        }
    }
}

fn read_response_head(reader: &mut BufReader<TcpStream>) -> Result<ResponseInfo> {
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut info = ResponseInfo { status, content_length: None, chunked: false };
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        let lower = line.to_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            info.content_length = v.trim().parse().ok();
        } else if lower.contains("transfer-encoding:") && lower.contains("chunked") {
            info.chunked = true;
        }
    }
    Ok(info)
}

/// Drain a response body into `out` (chunked-aware). For downloads the
/// caller uses `copy_body_to_file` instead to stream.
fn read_body(reader: &mut BufReader<TcpStream>, info: &ResponseInfo, out: &mut Vec<u8>) -> Result<()> {
    if info.chunked {
        loop {
            let mut size_line = String::new();
            reader.read_line(&mut size_line)?;
            let size_str = size_line.trim().split(';').next().unwrap_or("");
            let size = usize::from_str_radix(size_str, 16).unwrap_or(0);
            if size == 0 {
                // consume trailers until blank line
                loop {
                    let mut trailer = String::new();
                    let n = reader.read_line(&mut trailer)?;
                    if n == 0 || trailer == "\r\n" || trailer == "\n" {
                        break;
                    }
                }
                break;
            }
            let mut chunk = vec![0u8; size];
            reader.read_exact(&mut chunk)?;
            out.extend_from_slice(&chunk);
            // trailing CRLF after chunk data
            let mut crlf = [0u8; 2];
            let _ = reader.read(&mut crlf);
        }
        Ok(())
    } else if let Some(len) = info.content_length {
        let mut remaining = len as usize;
        let mut buf = [0u8; 8192];
        while remaining > 0 {
            let to_read = remaining.min(buf.len());
            let n = reader.read(&mut buf[..to_read])?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            remaining -= n;
        }
        Ok(())
    } else {
        reader.read_to_end(out)?;
        Ok(())
    }
}

/// Stream a response body to a file (chunked-aware, constant memory).
fn copy_body_to_file(
    reader: &mut BufReader<TcpStream>,
    info: &ResponseInfo,
    file: &mut std::fs::File,
) -> Result<()> {
    if info.chunked {
        loop {
            let mut size_line = String::new();
            reader.read_line(&mut size_line)?;
            let size_str = size_line.trim().split(';').next().unwrap_or("");
            let mut remaining = usize::from_str_radix(size_str, 16).unwrap_or(0);
            if remaining == 0 {
                loop {
                    let mut trailer = String::new();
                    let n = reader.read_line(&mut trailer)?;
                    if n == 0 || trailer == "\r\n" || trailer == "\n" {
                        break;
                    }
                }
                break;
            }
            let mut buf = [0u8; 8192];
            while remaining > 0 {
                let to_read = remaining.min(buf.len());
                let n = reader.read(&mut buf[..to_read])?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                remaining -= n;
            }
            // chunk-terminating CRLF
            let mut crlf = String::new();
            let _ = reader.read_line(&mut crlf);
        }
        Ok(())
    } else if let Some(len) = info.content_length {
        let mut limited = reader.by_ref().take(len);
        std::io::copy(&mut limited, file)?;
        Ok(())
    } else {
        std::io::copy(reader, file)?;
        Ok(())
    }
}

/// Parse a PROPFIND multistatus body into entries, skipping the self entry.
/// `dav_path` is the requested collection path (decoded, "/"-rooted style
/// the server echoes back in hrefs).
pub fn parse_propfind(xml: &str, dav_path: &str) -> Vec<RemoteEntry> {
    let self_path = normalize_dav_path(dav_path);
    let mut out = Vec::new();
    for block in split_responses(xml) {
        let Some(href_raw) = tag_text(&block, "href") else {
            continue;
        };
        let href = percent_decode(href_raw.trim());
        if normalize_dav_path(&href) == self_path {
            continue; // SELF relation
        }
        let is_dir = block_contains_tag(&block, "collection") || href.ends_with('/');
        let display = tag_text(&block, "displayname").map(|s| decode_entities(s.trim()));
        let name = display.unwrap_or_else(|| {
            href.trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string()
        });
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let size: i64 = tag_text(&block, "getcontentlength")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let mtime_ms = tag_text(&block, "getlastmodified")
            .map(|s| parse_http_date(s.trim()))
            .unwrap_or(0);
        let mime = tag_text(&block, "getcontenttype").map(|s| s.trim().to_string());
        out.push(RemoteEntry {
            name,
            is_dir,
            size: if is_dir { 0 } else { size },
            mtime_ms,
            mime_type: mime,
        });
    }
    out
}

fn normalize_dav_path(p: &str) -> String {
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn tag_local_name(lower_tag_inner: &str) -> &str {
    let name = lower_tag_inner.trim_start_matches('/').split_whitespace().next().unwrap_or("");
    name.rsplit(':').next().unwrap_or(name)
}

/// Split a multistatus document into `<response>...</response>` blocks,
/// matching by local tag name so `D:` (or any) namespace prefixes work.
fn split_responses(xml: &str) -> Vec<String> {
    let lower = xml.to_lowercase();
    let mut tags: Vec<(usize, usize, bool, bool)> = Vec::new(); // start, end(>), closing, self_closing
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find('<') {
        let lt = search_from + rel;
        let Some(gt_rel) = lower[lt..].find('>') else { break };
        let gt = lt + gt_rel;
        let inner = &lower[lt + 1..gt];
        if inner.starts_with('?') || inner.starts_with('!') {
            search_from = gt + 1;
            continue;
        }
        let closing = inner.starts_with('/');
        let self_closing = inner.ends_with('/');
        tags.push((lt, gt + 1, closing, self_closing));
        search_from = gt + 1;
        if search_from >= lower.len() {
            break;
        }
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < tags.len() {
        let (start, _end, closing, self_closing) = tags[i];
        let local = tag_local_name(&lower[tags[i].0 + 1..tags[i].1 - 1]);
        if !closing && local == "response" {
            if self_closing {
                out.push(xml[start..tags[i].1].to_string());
                i += 1;
                continue;
            }
            // find matching close at depth 1 (responses do not nest in DAV)
            let mut j = i + 1;
            let mut found_end: Option<usize> = None;
            while j < tags.len() {
                let (ts, te, tclosing, _tsc) = tags[j];
                let tlocal = tag_local_name(&lower[ts + 1..te - 1]);
                if tclosing && tlocal == "response" {
                    found_end = Some(te);
                    break;
                }
                j += 1;
            }
            match found_end {
                Some(end) => {
                    out.push(xml[start..end].to_string());
                    i = j + 1;
                    continue;
                }
                None => break,
            }
        }
        i += 1;
    }
    out
}

/// Text content of the first `<prefix:local>...</prefix:local>` (or
/// `<local>...`) element in `block`.
fn tag_text(block: &str, local: &str) -> Option<String> {
    let lower = block.to_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find('<') {
        let lt = search_from + rel;
        let gt = lower[lt..].find('>').map(|g| lt + g)?;
        let tag_inner = &lower[lt + 1..gt];
        let tag_name = tag_inner.split_whitespace().next().unwrap_or("");
        let local_part = tag_name.rsplit(':').next().unwrap_or(tag_name);
        if local_part == local && !tag_inner.ends_with('/') {
            let content_start = gt + 1;
            if let Some(close_rel) = lower[content_start..].find("</") {
                return Some(block[content_start..content_start + close_rel].to_string());
            }
            return None;
        }
        search_from = gt + 1;
        if search_from >= lower.len() {
            break;
        }
    }
    None
}

fn block_contains_tag(block: &str, local: &str) -> bool {
    let lower = block.to_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find('<') {
        let lt = search_from + rel;
        let gt = match lower[lt..].find('>') {
            Some(g) => lt + g,
            None => break,
        };
        let tag_inner = &lower[lt + 1..gt];
        let tag_name = tag_inner.split_whitespace().next().unwrap_or("");
        if tag_name.rsplit(':').next().unwrap_or(tag_name) == local {
            return true;
        }
        search_from = gt + 1;
        if search_from >= lower.len() {
            break;
        }
    }
    false
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn propfind_parsing() {
        let xml = r#"<?xml version="1.0"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response><D:href>/dav/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>
          <D:response><D:href>/dav/my%20file.txt</D:href><D:propstat><D:prop><D:displayname>my file.txt</D:displayname><D:getcontentlength>42</D:getcontentlength><D:getlastmodified>Wed, 21 Oct 2015 07:28:00 GMT</D:getlastmodified><D:getcontenttype>text/plain</D:getcontenttype><D:resourcetype/></D:prop></D:propstat></D:response>
          <D:response><D:href>/dav/sub/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>
        </D:multistatus>"#;
        let entries = parse_propfind(xml, "/dav");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "my file.txt");
        assert_eq!(entries[0].size, 42);
        assert_eq!(entries[0].mtime_ms, 1445412480000);
        assert!(entries[1].is_dir);
        assert_eq!(entries[1].name, "sub");
    }

    #[test]
    fn base_parsing() {
        // Wave 2: https is supported via reqwest; only unknown schemes fail.
        assert!(WebDavClient::new("https://example.com/dav", "u", "p").is_ok());
        assert!(WebDavClient::new("ftp://example.com/dav", "u", "p").is_err());
        let c = WebDavClient::new("http://example.com:8080/dav", "u", "p").unwrap();
        assert_eq!(c.url_path("/a b/c.txt"), "/dav/a%20b/c.txt");
    }
}
