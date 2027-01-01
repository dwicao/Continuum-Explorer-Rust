//! In-app updater decision logic: parse + validate the GitHub-hosted
//! `version.json` and decide whether an update is available.
//!
//! Rules mirror the proven sibling implementations (Dextop
//! `UpdateChecker`, WBoard's Rust updater core, testtube
//! `UpdateManager`): the manifest is fetched from the release asset /
//! raw URLs (never the rate-limited REST API on the hot path), URLs are
//! pinned to this repo's GitHub download paths, and a valid SHA-256 is
//! mandatory — an update without one is refused outright. All HTTP IO,
//! download and install steps stay in Kotlin (`UpdateManager`); this
//! module is pure and host-tested.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Repository path every repo-scoped download URL must live under.
pub const REPO_PATH_PREFIX: &str = "/dwicao/Continuum-Explorer-Rust/";

const TRUSTED_HOSTS: [&str; 4] = [
    "github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Hosts whose paths are repo-scoped release/raw downloads. CDN hosts
/// (`objects.*`, `release-assets.*`) serve opaque signed paths and are
/// trusted by host alone.
const REPO_SCOPED_HOSTS: [&str; 2] = ["github.com", "raw.githubusercontent.com"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateManifest {
    pub version_name: String,
    pub version_code: i64,
    #[serde(default)]
    pub tag: String,
    pub apk_url: String,
    /// Lowercase hex SHA-256 of the signed APK. Mandatory: a manifest
    /// without a valid checksum is rejected (no unverified installs).
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub release_notes: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub min_version_code: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDecision {
    pub update_available: bool,
    #[serde(flatten)]
    pub manifest: UpdateManifest,
}

fn host_and_path(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://").or_else(|| {
        // Scheme match is case-insensitive per RFC, but nothing else is:
        // only literal https (any case) is accepted.
        url.get(..8)
            .filter(|s| s.eq_ignore_ascii_case("https://"))
            .map(|_| &url[8..])
    })?;
    if rest.contains('\\') {
        return None;
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // Reject userinfo tricks (https://trusted@evil/…).
    if authority.contains('@') {
        return None;
    }
    let host = authority.split(':').next().unwrap_or("").to_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((host, path.to_string()))
}

fn trusted_host_kind(host: &str) -> Option<bool> {
    // Returns Some(repo_scoped) when the host is trusted.
    for allowed in TRUSTED_HOSTS {
        if host == allowed || host.ends_with(&format!(".{allowed}")) {
            let scoped = REPO_SCOPED_HOSTS
                .iter()
                .any(|h| host == *h || host.ends_with(&format!(".{h}")));
            return Some(scoped);
        }
    }
    None
}

/// HTTPS-only allowlist check for update download URLs.
pub fn is_trusted_update_url(url: &str) -> bool {
    let url = url.trim();
    let Some((host, path)) = host_and_path(url) else {
        return false;
    };
    let Some(repo_scoped) = trusted_host_kind(&host) else {
        return false;
    };
    if repo_scoped && !path.starts_with(REPO_PATH_PREFIX) {
        return false;
    }
    true
}

fn path_ends_with_apk(url: &str) -> bool {
    let Some((_, path)) = host_and_path(url.trim()) else {
        return false;
    };
    let bare = path.split(['?', '#']).next().unwrap_or("");
    bare.to_lowercase().ends_with(".apk")
}

fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parse and validate a `version.json` document. `None` means invalid
/// or untrusted — callers treat it as "no update information".
pub fn parse_manifest(json: &str) -> Option<UpdateManifest> {
    let mut manifest: UpdateManifest = serde_json::from_str(json.trim()).ok()?;
    manifest.version_name = manifest.version_name.trim().to_string();
    manifest.tag = manifest.tag.trim().to_string();
    manifest.apk_url = manifest.apk_url.trim().to_string();
    manifest.sha256 = manifest.sha256.trim().to_lowercase();
    manifest.release_notes = manifest.release_notes.trim().to_string();
    manifest.published_at = manifest.published_at.trim().to_string();
    if manifest.version_name.is_empty() || manifest.version_code <= 0 {
        return None;
    }
    if !is_valid_sha256(&manifest.sha256) {
        return None;
    }
    if !is_trusted_update_url(&manifest.apk_url) || !path_ends_with_apk(&manifest.apk_url) {
        return None;
    }
    if manifest.size < 0 {
        return None;
    }
    Some(manifest)
}

/// Numeric dotted-version comparison (`1.0.80` > `1.0.9`), ignoring a
/// leading `v` and any `-suffix` per component.
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| -> Vec<i64> {
        s.trim()
            .strip_prefix('v')
            .unwrap_or(s.trim())
            .split('.')
            .map(|p| p.split('-').next().unwrap_or("").parse::<i64>().unwrap_or(0))
            .collect()
    };
    let pa = parts(a);
    let pb = parts(b);
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let va = pa.get(i).copied().unwrap_or(0);
        let vb = pb.get(i).copied().unwrap_or(0);
        match va.cmp(&vb) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// Version-code-first comparison (Dextop `isUpdateAvailable`): when
/// both codes are known they decide alone; semver breaks ties / covers
/// the code-less API-fallback manifests.
pub fn is_update_available(manifest: &UpdateManifest, current_code: i64, current_name: &str) -> bool {
    if manifest.version_code > 0 && current_code > 0 {
        if manifest.version_code != current_code {
            return manifest.version_code > current_code;
        }
    }
    compare_semver(&manifest.version_name, current_name) == Ordering::Greater
}

/// Full decision for one manifest document: `None` when invalid or
/// untrusted, otherwise the parsed manifest plus the update verdict.
pub fn decide_update(
    manifest_json: &str,
    current_code: i64,
    current_name: &str,
) -> Option<UpdateDecision> {
    let manifest = parse_manifest(manifest_json)?;
    let update_available = is_update_available(&manifest, current_code, current_name);
    Some(UpdateDecision {
        update_available,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{
      "versionName": "10.1",
      "versionCode": 55,
      "tag": "v10.1-rust3",
      "apkUrl": "https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v10.1-rust3/continuum-explorer-10.1-arm64-v8a-aosp-testkey-signed.apk",
      "sha256": "18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485",
      "size": 17986322,
      "releaseNotes": "notes",
      "publishedAt": "2027-01-02",
      "minVersionCode": 0
    }"#;

    #[test]
    fn valid_manifest_parses_and_decides() {
        let d = decide_update(GOOD, 54, "10.1").expect("valid manifest");
        assert!(d.update_available);
        assert_eq!(d.manifest.version_code, 55);
        assert_eq!(d.manifest.size, 17986322);
    }

    #[test]
    fn equal_version_is_not_an_update() {
        let d = decide_update(GOOD, 55, "10.1").expect("valid manifest");
        assert!(!d.update_available);
    }

    #[test]
    fn older_code_is_not_an_update_even_with_newer_name() {
        let newer_name = GOOD.replace("\"versionName\": \"10.1\"", "\"versionName\": \"99.0\"");
        let d = decide_update(&newer_name, 56, "10.1").expect("valid manifest");
        assert!(!d.update_available);
    }

    #[test]
    fn same_code_falls_through_to_semver() {
        let newer = GOOD.replace("\"versionName\": \"10.1\"", "\"versionName\": \"10.2\"");
        let d = decide_update(&newer, 55, "10.1").expect("valid manifest");
        assert!(d.update_available);
    }

    #[test]
    fn tampered_hosts_are_rejected() {
        for bad in [
            GOOD.replace("github.com/dwicao", "evil.example.com/dwicao"),
            GOOD.replace("https://github.com", "http://github.com"),
            GOOD.replace(
                "/dwicao/Continuum-Explorer-Rust/",
                "/dwicao/some-other-repo/",
            ),
            GOOD.replace("https://github.com", "https://github.com@evil.example.com"),
        ] {
            assert!(parse_manifest(&bad).is_none(), "must reject: {bad}");
        }
    }

    #[test]
    fn cdn_host_is_trusted_by_host_alone() {
        let cdn = GOOD.replace(
            "https://github.com/dwicao/Continuum-Explorer-Rust/releases/download/v10.1-rust3/continuum-explorer-10.1-arm64-v8a-aosp-testkey-signed.apk",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123?sig=abc",
        );
        // CDN URL has no .apk path, so manifest validation rejects it as
        // an APK URL — but the generic trust check accepts the host.
        assert!(is_trusted_update_url(
            "https://release-assets.githubusercontent.com/x/y.apk"
        ));
        assert!(parse_manifest(&cdn).is_none());
    }

    #[test]
    fn missing_or_bad_sha256_is_refused() {
        let no_sha = GOOD.replace(
            "\"sha256\": \"18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485\",\n      ",
            "",
        );
        assert!(parse_manifest(&no_sha).is_none());
        let short_sha = GOOD.replace(
            "18903bb7a2e621e057686574be539dc1dae96ec1f503d70321679aba13c9d485",
            "abcd",
        );
        assert!(parse_manifest(&short_sha).is_none());
    }

    #[test]
    fn non_apk_url_is_rejected() {
        let zip_url = GOOD.replace(".apk\"", ".zip\"");
        assert!(parse_manifest(&zip_url).is_none());
    }

    #[test]
    fn semver_compare_is_numeric() {
        assert_eq!(compare_semver("1.0.80", "1.0.9"), Ordering::Greater);
        assert_eq!(compare_semver("v10.1", "10.1"), Ordering::Equal);
        assert_eq!(compare_semver("10.1.1-beta", "10.1.1"), Ordering::Equal);
        assert_eq!(compare_semver("10.1", "10.1.0"), Ordering::Equal);
        assert_eq!(compare_semver("9.9", "10.0"), Ordering::Less);
    }
}
