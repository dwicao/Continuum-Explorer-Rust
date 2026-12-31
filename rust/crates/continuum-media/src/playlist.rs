//! Playlist parsing — port of the `.m3u` / `.m3u8` / `.wpl` readers in
//! `PlaylistManager`. Returns the ordered entry paths exactly as listed
//! (resolution against the playlist folder stays with the Kotlin caller,
//! which owns provider semantics).

/// Parse an M3U/M3U8 document: `#` directives (incl. `#EXTM3U`,
/// `#EXTINF:...` metadata lines) are skipped; blank lines are skipped;
/// every other line is an entry, trimmed of trailing CR.
pub fn parse_m3u(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in content.lines() {
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        out.push(line.trim().to_string());
    }
    out
}

/// Parse a Windows Media Player `.wpl` (XML playlist): collect every
/// `<media src="..."/>` attribute in document order. Attribute values are
/// XML-escaped in the file; `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`
/// are unescaped.
pub fn parse_wpl(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    for segment in content.split("<media").skip(1) {
        // attributes live until the closing '>' of this tag
        let tag_end = segment.find('>').unwrap_or(segment.len());
        let tag = &segment[..tag_end];
        if let Some(pos) = tag.find("src=\"") {
            let rest = &tag[pos + 5..];
            if let Some(end) = rest.find('"') {
                out.push(xml_unescape(&rest[..end]));
                continue;
            }
        }
        if let Some(pos) = tag.find("src='") {
            let rest = &tag[pos + 5..];
            if let Some(end) = rest.find('\'') {
                out.push(xml_unescape(&rest[..end]));
            }
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Dispatch by playlist extension (case-insensitive), mirroring the
/// `.m3u` / `.m3u8` / `.wpl` checks in the Kotlin shell.
pub fn parse_playlist(name: &str, content: &str) -> Vec<String> {
    let lower = name.to_lowercase();
    if lower.ends_with(".wpl") {
        parse_wpl(content)
    } else {
        parse_m3u(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m3u_skips_directives() {
        let doc = "#EXTM3U\n#EXTINF:123,Artist - Title\n/music/a.mp3\r\n\n/music/b.mp3\n";
        assert_eq!(parse_m3u(doc), vec!["/music/a.mp3", "/music/b.mp3"]);
    }

    #[test]
    fn wpl_collects_media_src() {
        let doc = "<smil><body><seq><media src=\"C:\\music\\a &amp; b.mp3\"/><media src='x.mp3'/></seq></body></smil>";
        assert_eq!(parse_wpl(doc), vec!["C:\\music\\a & b.mp3", "x.mp3"]);
    }

    #[test]
    fn dispatch_by_extension() {
        assert_eq!(parse_playlist("PL.WPL", "<media src=\"a\"/>"), vec!["a"]);
        assert_eq!(parse_playlist("pl.m3u8", "#EXTM3U\nb.mp3"), vec!["b.mp3"]);
    }
}
