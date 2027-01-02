//! Network engines: FTP + WebDAV over plain sockets (std only).
//! Kotlin keeps the `StorageProvider` adapters and streams; this crate owns
//! the wire protocols for listing and whole-file transfer, called from
//! Kotlin IO threads through JNI with coarse-grained requests.
//! FTPS/HTTPS, SFTP and SMB remain on the existing Kotlin libraries.

pub mod ftp;
pub mod lan;
pub mod smb;
pub mod sftp;
pub mod webdav;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub mtime_ms: i64,
    pub mime_type: Option<String>,
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Inverse of `days_from_civil`.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn current_year_utc() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    civil_from_days(secs.div_euclid(86400)).0
}

pub fn month_from_name(name: &str) -> Option<u32> {
    match name.to_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

/// UTC epoch millis for a broken-down date/time (LIST timestamps carry no
/// zone; Kotlin's commons-net parses into the local calendar — the JNI
/// layer treats values as approximate ordering metadata, same as before).
pub fn epoch_ms(y: i64, mon: u32, d: u32, hh: u32, mm: u32) -> i64 {
    (days_from_civil(y, mon, d) * 86400 + hh as i64 * 3600 + mm as i64 * 60) * 1000
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Percent-encode one path segment (RFC 3986 unreserved kept verbatim).
pub fn percent_encode_segment(segment: &str) -> String {
    let mut out = String::new();
    for &b in segment.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Encode a `/`-separated path segment by segment.
pub fn percent_encode_path(path: &str) -> String {
    path.split('/')
        .map(percent_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse an HTTP-date (`Wed, 21 Oct 2015 07:28:00 GMT`) to epoch millis.
pub fn parse_http_date(s: &str) -> i64 {
    // tokens: Wed, 21 Oct 2015 07:28:00 GMT
    let tokens: Vec<&str> = s.split_whitespace().collect();
    if tokens.len() < 4 {
        return 0;
    }
    let day: u32 = tokens[1].parse().unwrap_or(0);
    let Some(mon) = month_from_name(tokens[2]) else {
        return 0;
    };
    let year: i64 = tokens[3].parse().unwrap_or(0);
    let (mut hh, mut mm) = (0u32, 0u32);
    if tokens.len() > 4 {
        let mut it = tokens[4].split(':');
        hh = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        mm = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    }
    epoch_ms(year, mon, day, hh, mm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_and_percent() {
        assert_eq!(base64_encode(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(percent_encode_path("/my files/a&b.txt"), "/my%20files/a%26b.txt");
        assert_eq!(percent_decode("/my%20files/%C3%A9.txt"), "/my files/é.txt");
    }

    #[test]
    fn dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT"), 1445412480000);
    }
}
