//! Tiny blocking HTTP/1.1 LAN share server ("Share over Wi-Fi").
//!
//! Deliberately dependency-light (std only): the Kotlin dialog starts it on
//! a folder, shows the URL/QR, and stops it when dismissed. Supports
//! listing (HTML), file download with single-range requests, PUT upload,
//! MKCOL and DELETE. Path traversal is rejected by canonical containment.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

static STATE: Mutex<Option<ServerState>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);

struct ServerState {
    root: PathBuf,
    port: u16,
    stop_flag: std::sync::Arc<AtomicBool>,
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve a URL path under `root`, rejecting `..` / absolute escapes.
fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = url_decode(url_path.trim_start_matches('/'));
    if decoded.split('/').any(|seg| seg == ".." || seg == ".") {
        return None;
    }
    let joined = root.join(&decoded);
    let canon_root = root.canonicalize().ok()?;
    match joined.canonicalize() {
        Ok(canon) => {
            if canon.starts_with(&canon_root) {
                Some(canon)
            } else {
                None
            }
        }
        Err(_) => {
            // Not existing yet (PUT/MKCOL target): check the parent chain.
            let mut cur: &Path = &joined;
            loop {
                if let Ok(canon) = cur.canonicalize() {
                    if !canon.starts_with(&canon_root) {
                        return None;
                    }
                    let rest = joined.strip_prefix(cur).ok()?;
                    let mut p = canon;
                    for seg in rest.components() {
                        p.push(seg.as_os_str());
                    }
                    return Some(p);
                }
                cur = cur.parent()?;
            }
        }
    }
}

fn mime_for(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, String)], body: &[u8]) {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn listing_html(root: &Path, dir: &Path) -> String {
    let rel = dir
        .strip_prefix(root)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut rows = String::new();
    if let Ok(read) = fs::read_dir(dir) {
        let mut entries: Vec<_> = read.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = e.path().is_dir();
            let href = if rel.is_empty() {
                url_encode(&name)
            } else {
                format!("{}/{}", url_encode(&rel), url_encode(&name))
            };
            let label = html_escape(&name);
            if is_dir {
                rows.push_str(&format!("<li><a href=\"/{}\"><b>{}/</b></a></li>\n", html_escape(&href), label));
            } else {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                rows.push_str(&format!("<li><a href=\"/{}\">{}</a> <small>({} bytes)</small></li>\n", html_escape(&href), label, size));
            }
        }
    }
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Continuum Share</title></head><body><h1>Continuum Share</h1><p><code>/{}</code></p><ul>\n{}</ul><form method=\"post\" action=\"upload?\" enctype=\"multipart/form-data\"><p>Upload (browser): <input type=\"file\" name=\"file\"><input type=\"submit\" value=\"Upload\"></p></form><p><small>Hint: <code>curl -T file.txt http://HOST:PORT/path</code> also works.</small></p></body></html>",
        html_escape(&rel),
        rows
    )
}

fn handle(stream: &mut TcpStream, root: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    // Read headers first.
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > 64 * 1024 {
                    respond(stream, "431 Request Header Fields Too Large", &[], b"");
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        respond(stream, "400 Bad Request", &[], b"bad request");
        return;
    }
    let method = parts[0].to_uppercase();
    let raw_target = parts[1].to_string();
    let url_path = raw_target.split('?').next().unwrap_or("/").to_string();

    let mut content_length: usize = 0;
    let mut range: Option<String> = None;
    let mut content_type: String = String::new();
    for line in lines {
        let lower = line.to_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = lower.strip_prefix("range:") {
            range = Some(v.trim().to_string());
        } else if let Some(v) = lower.strip_prefix("content-type:") {
            content_type = v.trim().to_string();
        }
    }
    let already = buf.len().saturating_sub(header_end);
    let mut body: Vec<u8> = Vec::with_capacity(content_length);
    body.extend_from_slice(&buf[header_end..]);
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let _ = already;

    // Multipart upload via the simple form: save as ?name= or first part.
    let Some(target) = resolve(root, &url_path) else {
        respond(stream, "403 Forbidden", &[], b"path escapes share root");
        return;
    };

    match method.as_str() {
        "GET" | "HEAD" => {
            if !target.exists() {
                respond(stream, "404 Not Found", &[], b"not found");
                return;
            }
            if target.is_dir() {
                let html = listing_html(root, &target);
                respond(
                    stream,
                    "200 OK",
                    &[("Content-Type", "text/html; charset=utf-8".into()), ("Content-Length", html.len().to_string())],
                    if method == "HEAD" { b"" } else { html.as_bytes() },
                );
                return;
            }
            let data = match fs::read(&target) {
                Ok(d) => d,
                Err(_) => {
                    respond(stream, "500 Internal Server Error", &[], b"read failed");
                    return;
                }
            };
            let mime = mime_for(&target).to_string();
            if let Some(range) = range {
                if let Some((a, b)) = range.strip_prefix("bytes=").and_then(|r| r.split_once('-')) {
                    let start: u64 = a.trim().parse().unwrap_or(0);
                    let end_req: u64 = if b.trim().is_empty() { data.len() as u64 - 1 } else { b.trim().parse().unwrap_or(0) };
                    let end = end_req.min((data.len() as u64).saturating_sub(1));
                    if start <= end && (start as usize) < data.len() {
                        let slice = &data[start as usize..=end as usize];
                        respond(
                            stream,
                            "206 Partial Content",
                            &[
                                ("Content-Type", mime),
                                ("Content-Length", slice.len().to_string()),
                                ("Content-Range", format!("bytes {}-{}/{}", start, end, data.len())),
                                ("Accept-Ranges", "bytes".into()),
                            ],
                            if method == "HEAD" { b"" } else { slice },
                        );
                        return;
                    }
                }
            }
            respond(
                stream,
                "200 OK",
                &[("Content-Type", mime), ("Content-Length", data.len().to_string()), ("Accept-Ranges", "bytes".into())],
                if method == "HEAD" { b"" } else { &data },
            );
        }
        "PUT" => {
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&target, &body) {
                Ok(()) => respond(stream, "201 Created", &[("Content-Length", "0".into())], b""),
                Err(_) => respond(stream, "500 Internal Server Error", &[], b"write failed"),
            }
        }
        "POST" => {
            // Multipart form upload: find filename= and its part body.
            let text = String::from_utf8_lossy(&body).into_owned();
            let saved = extract_multipart(&text, &body, &content_type, &target);
            match saved {
                Some(_) => {
                    let html = format!("<p>Uploaded. <a href=\"/{}\">Back</a></p>", html_escape(&url_path.trim_start_matches('/')));
                    respond(stream, "200 OK", &[("Content-Type", "text/html; charset=utf-8".into()), ("Content-Length", html.len().to_string())], html.as_bytes());
                }
                None => respond(stream, "400 Bad Request", &[], b"no file part"),
            }
        }
        "MKCOL" => match fs::create_dir_all(&target) {
            Ok(()) => respond(stream, "201 Created", &[("Content-Length", "0".into())], b""),
            Err(_) => respond(stream, "500 Internal Server Error", &[], b"mkdir failed"),
        },
        "DELETE" => {
            let ok = if target.is_dir() { fs::remove_dir_all(&target).is_ok() } else { fs::remove_file(&target).is_ok() };
            if ok {
                respond(stream, "204 No Content", &[("Content-Length", "0".into())], b"")
            } else {
                respond(stream, "500 Internal Server Error", &[], b"delete failed")
            }
        }
        _ => respond(stream, "405 Method Not Allowed", &[], b"method not allowed"),
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() || from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn extract_multipart(_text: &str, body: &[u8], content_type: &str, target: &Path) -> Option<PathBuf> {
    let boundary = content_type.split("boundary=").nth(1)?.trim().trim_matches('"');
    let marker = format!("--{boundary}").into_bytes();
    let name_marker = b"filename=\"";
    let name_at = find_bytes(body, name_marker, 0)?;
    let name_start = name_at + name_marker.len();
    let name_end = find_bytes(body, b"\"", name_start)?;
    let filename = String::from_utf8_lossy(&body[name_start..name_end]).into_owned();
    let safe_name = Path::new(&filename)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "upload.bin".into());
    let part_start = find_bytes(body, &marker, 0)?;
    let header_end_rel = find_bytes(body, b"\r\n\r\n", part_start)?;
    let header_end = header_end_rel + 4;
    let end_marker = {
        let mut m = b"\r\n".to_vec();
        m.extend_from_slice(&marker);
        m
    };
    let part_end = find_bytes(body, &end_marker, header_end).unwrap_or(body.len());
    let dir = if target.is_dir() {
        target.to_path_buf()
    } else {
        target.parent().unwrap_or(target).to_path_buf()
    };
    let dest = if dir.is_dir() { dir.join(&safe_name) } else { dir };
    fs::write(&dest, &body[header_end..part_end]).ok()?;
    Some(dest)
}

fn serve_loop(listener: TcpListener, root: PathBuf, stop: std::sync::Arc<AtomicBool>) {
    for stream in listener.incoming() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(mut stream) = stream else { continue };
        let r = root.clone();
        std::thread::spawn(move || handle(&mut stream, &r));
    }
}

/// Start the share server rooted at `root`. `port = 0` picks freely.
/// Returns the actual bound port, or -1 via Err on failure. Only one
/// server runs at a time; starting a new one stops the previous.
pub fn start_server(root: &str, port: u16) -> std::result::Result<u16, String> {
    stop_server();
    let root_path = PathBuf::from(root);
    if !root_path.is_dir() {
        return Err(format!("share root is not a folder: {root}"));
    }
    let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| format!("bind: {e}"))?;
    let actual = listener.local_addr().map_err(|e| e.to_string())?.port();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    RUNNING.store(true, Ordering::Relaxed);
    {
        let mut guard = STATE.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(ServerState {
            root: root_path.clone(),
            port: actual,
            stop_flag: stop.clone(),
        });
    }
    std::thread::spawn(move || serve_loop(listener, root_path, stop));
    Ok(actual)
}

pub fn stop_server() {
    let state = {
        let mut guard = STATE.lock().unwrap_or_else(|p| p.into_inner());
        guard.take()
    };
    if let Some(s) = state {
        s.stop_flag.store(true, Ordering::Relaxed);
        // Wake the accept loop with a dummy connection.
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", s.port)) {
            let _ = stream.write_all(b"GET / HTTP/1.1\r\n\r\n");
            let _ = stream.flush();
        }
    }
    RUNNING.store(false, Ordering::Relaxed);
}

pub fn is_running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

pub fn current_port() -> u16 {
    STATE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| s.port))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    fn raw_request(port: u16, req: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn put_get_listing_and_traversal_guard() {
        let dir = std::env::temp_dir().join(format!("continuum-lan-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("hello.txt"), b"hello lan").unwrap();
        let port = start_server(&dir.to_string_lossy(), 0).expect("start");
        assert!(port > 0);
        assert!(is_running());
        assert_eq!(current_port(), port);

        let resp = raw_request(port, "GET /hello.txt HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(resp.contains("200 OK"), "{resp}");
        assert!(resp.contains("hello lan"), "{resp}");

        let resp = raw_request(port, "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n");
        assert!(resp.contains("200") || resp.contains("400"), "{resp}");

        let resp = raw_request(port, "PUT /up.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nabcde");
        assert!(resp.contains("201"), "{resp}");
        assert_eq!(fs::read(dir.join("up.txt")).unwrap(), b"abcde");

        let listing = raw_request(port, "GET / HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(listing.contains("hello.txt"), "{listing}");
        assert!(listing.contains("up.txt"), "{listing}");

        let evil = raw_request(port, "GET /../etc-secret HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(evil.contains("403"), "{evil}");

        let ranged = raw_request(port, "GET /hello.txt HTTP/1.1\r\nHost: x\r\nRange: bytes=0-4\r\n\r\n");
        assert!(ranged.contains("206"), "{ranged}");
        assert!(ranged.contains("hello"), "{ranged}");

        stop_server();
        assert!(!is_running());
        let _ = fs::remove_dir_all(&dir);
    }
}
