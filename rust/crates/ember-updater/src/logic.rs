//! Pure updater logic — port of `Core/Sources/Update/UpdateLogic.swift` and `UpdateModels.swift`.
//! No networking; fully unit-tested (tests ported from `Tests/UpdateLogicTests.swift`).

use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use fancy_regex::{Regex, RegexBuilder};
use serde::Deserialize;

/// A release available on GitHub (parsed from the Releases API). `UpdateModels.swift:4-25`.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateRelease {
    pub version: String,
    pub notes: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub sha256_asset_url: Option<String>,
    pub size_bytes: i64,
    pub published_at: Option<SystemTime>,
    pub is_prerelease: bool,
}

/// Download progress. `UpdateModels.swift:28-38`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpdateProgress {
    pub received: i64,
    pub total: i64,
}

impl UpdateProgress {
    pub fn fraction(&self) -> f64 {
        if self.total > 0 { (self.received as f64 / self.total as f64).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// Updater UI phase (Settings → Updates, Home pill). `UpdateModels.swift:46-55`.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdaterPhase {
    Idle,
    Checking,
    UpToDate(SystemTime),
    Available(UpdateRelease),
    Downloading(f64),
    ReadyToInstall(UpdateRelease),
    Installing,
    Failed(String),
}

/// Update channel. Only `Stable` is ever used by the app (`UpdaterService.swift:131`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChannel {
    Stable,
    Beta,
}

/// Typed updater errors (localized by [`crate::UpdaterService`]). `UpdateModels.swift:61-67`.
/// `Network`/`Io`/`Decode` all map to `update.err.network` like Swift's `default` branch.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("bad response")]
    BadResponse,
    #[error("checksum mismatch")]
    ChecksumMismatch,
    #[error("missing checksum")]
    MissingChecksum,
    #[error("no app in archive")]
    NoAppInArchive,
    #[error("install failed: {0}")]
    InstallFailed(String),
    #[error("network: {0}")]
    Network(String),
    #[error("cancelled")]
    Cancelled,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("decode: {0}")]
    Decode(#[from] serde_json::Error),
}

/// trim(.whitespaces) → drop one leading v/V → part before the first `-`.
fn base(s: &str) -> &str {
    let t = s.trim_matches(|c: char| c == ' ' || c == '\t' || (c.is_whitespace() && c != '\n' && c != '\r' && !matches!(c, '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')));
    let no_v = t.strip_prefix(['v', 'V']).unwrap_or(t);
    // Swift `split(separator:"-", maxSplits:1).first ?? noV`: empty pieces are skipped, so the
    // first non-empty piece wins ("--1.2-3" → "1.2", "-1.7-2" → "1.7"; "" / "-" → noV).
    no_v.split('-').find(|p| !p.is_empty()).unwrap_or(no_v)
}

fn core(s: &str) -> Vec<i64> {
    // Swift `split(separator:".")` omits empty parts; `Int(filter(isNumber)) ?? 0`.
    base(s)
        .split('.')
        .filter(|p| !p.is_empty())
        .map(|p| p.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse::<i64>().unwrap_or(0))
        .collect()
}

pub struct UpdateLogic;

impl UpdateLogic {
    /// Numeric semver comparison → -1/0/1; the prerelease suffix is ignored. `UpdateLogic.swift:8-22`.
    pub fn compare_versions(a: &str, b: &str) -> i32 {
        let (x, y) = (core(a), core(b));
        for i in 0..x.len().max(y.len()) {
            let l = x.get(i).copied().unwrap_or(0);
            let r = y.get(i).copied().unwrap_or(0);
            if l != r {
                return if l < r { -1 } else { 1 };
            }
        }
        0
    }

    /// Is `candidate` strictly newer than `current`?
    pub fn is_newer(candidate: &str, current: &str) -> bool {
        Self::compare_versions(candidate, current) > 0
    }

    /// Base segment contains a digit. `UpdateLogic.swift:32-37`.
    pub fn is_parseable_version(s: &str) -> bool {
        base(s).chars().any(|c| c.is_numeric())
    }

    /// Newest release of the channel strictly newer than `current`. Swift `max(by:)` keeps the
    /// first of equal maxima. `UpdateLogic.swift:41-48`.
    pub fn pick_update(releases: &[UpdateRelease], current: &str, channel: UpdateChannel) -> Option<UpdateRelease> {
        let mut best: Option<&UpdateRelease> = None;
        for r in releases
            .iter()
            .filter(|r| channel == UpdateChannel::Beta || !r.is_prerelease)
            .filter(|r| Self::is_parseable_version(&r.version))
            .filter(|r| Self::is_newer(&r.version, current))
        {
            match best {
                Some(b) if Self::compare_versions(&b.version, &r.version) >= 0 => {}
                _ => best = Some(r),
            }
        }
        best.cloned()
    }

    /// Exactly-64-hex SHA-256 from text (labelled form first, then a standalone token).
    /// `UpdateLogic.swift:53-64`.
    pub fn sha256_from_notes(notes: &str) -> Option<String> {
        static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
            RegexBuilder::new(r"sha-?256[^a-fA-F0-9\n]{0,8}([a-fA-F0-9]{64})(?![a-fA-F0-9])")
                .case_insensitive(true)
                .build()
                .expect("labelled sha regex")
        });
        static BARE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?<![a-fA-F0-9])[a-fA-F0-9]{64}(?![a-fA-F0-9])").expect("bare sha regex"));
        if let Ok(Some(c)) = LABELLED.captures(notes)
            && let Some(g) = c.get(1)
        {
            return Some(g.as_str().to_lowercase());
        }
        if let Ok(Some(m)) = BARE.find(notes) {
            return Some(m.as_str().to_lowercase());
        }
        None
    }

    /// GitHub `/releases` JSON → releases (first `.zip` asset + first `.sha256` sidecar).
    /// `UpdateLogic.swift:67-90`.
    pub fn decode_github_releases(data: &[u8]) -> Result<Vec<UpdateRelease>, UpdateError> {
        let raw: Vec<GhRelease> = serde_json::from_slice(data)?;
        Ok(raw
            .into_iter()
            .filter_map(|r| {
                let zip = r.assets.iter().find(|a| a.name.to_lowercase().ends_with(".zip"))?;
                if !is_valid_url(&zip.browser_download_url) {
                    return None;
                }
                let sha_asset = r.assets.iter().find(|a| a.name.to_lowercase().ends_with(".sha256"));
                let body = r.body.clone().unwrap_or_default();
                let sha_from_notes = Self::sha256_from_notes(&body);
                let sha_url = sha_asset
                    .map(|a| a.browser_download_url.clone())
                    .filter(|u| is_valid_url(u));
                if sha_from_notes.is_none() && sha_url.is_none() {
                    return None;
                }
                let version = r.tag_name.strip_prefix(['v', 'V']).unwrap_or(&r.tag_name).to_string();
                Some(UpdateRelease {
                    version,
                    notes: body,
                    download_url: zip.browser_download_url.clone(),
                    sha256: sha_from_notes,
                    sha256_asset_url: sha_url,
                    size_bytes: zip.size,
                    published_at: r.published_at.as_deref().and_then(parse_iso8601),
                    is_prerelease: r.prerelease,
                })
            })
            .collect())
    }

    /// Throttle: should a background check run? `UpdateLogic.swift:93-96`.
    pub fn should_check(last: Option<SystemTime>, interval: Duration, now: SystemTime) -> bool {
        let Some(last) = last else { return true };
        // now.timeIntervalSince(last) >= interval, with negative intervals (clock skew) → false.
        match now.duration_since(last) {
            Ok(d) => d >= interval,
            Err(e) => interval.is_zero() && e.duration().is_zero(),
        }
    }

    /// One-time "What's new" decision at launch (`UpdaterService.swift:67-88` + the 2.0 showcase).
    /// Fresh installs (not onboarded) only record the version; a launch whose version was already
    /// announced shows nothing; the first launch of 2.x after any 1.x (or an onboarded user with no
    /// record, i.e. a pre-1.3 history) gets the built-in 2.0 showcase; anything else fetches the
    /// release body like 1.7.1.
    pub fn whats_new_plan(onboarded: bool, last_announced: Option<&str>, current: &str) -> WhatsNewPlan {
        if !onboarded {
            return WhatsNewPlan::MarkAnnounced;
        }
        if last_announced == Some(current) {
            return WhatsNewPlan::Nothing;
        }
        let major = |v: &str| core(v).first().copied().unwrap_or(0);
        if major(current) == SHOWCASE_MAJOR && last_announced.is_none_or(|l| major(l) < SHOWCASE_MAJOR) {
            return WhatsNewPlan::Showcase;
        }
        WhatsNewPlan::FetchNotes
    }
}

/// Major version whose first launch shows the built-in showcase instead of the release body.
pub const SHOWCASE_MAJOR: i64 = 2;

/// What the launch-time "What's new" does ([`UpdateLogic::whats_new_plan`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhatsNewPlan {
    /// Fresh install: record the current version as announced, show nothing.
    MarkAnnounced,
    /// Already announced.
    Nothing,
    /// Built-in "Ember 2.0" showcase (no network).
    Showcase,
    /// Load the GitHub release body of the current version.
    FetchNotes,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    body: Option<String>,
    prerelease: bool,
    published_at: Option<String>,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: i64,
}

/// Approximation of `URL(string:)` failing: empty strings and strings with characters
/// Foundation rejects (spaces, controls, non-ASCII before macOS 14 encoding) are dropped.
fn is_valid_url(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}'))
}

/// `ISO8601DateFormatter()` default options: `yyyy-MM-ddTHH:mm:ss` + `Z` or `±HH:MM`/`±HHMM`
/// (no fractional seconds).
pub(crate) fn parse_iso8601(s: &str) -> Option<SystemTime> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        if t.bytes().all(|c| c.is_ascii_digit()) { t.parse().ok() } else { None }
    };
    let (y, mo, d, h, mi, se) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let tz = &s[19..];
    let offset = match tz {
        "Z" | "z" => 0,
        _ => {
            let sign = match tz.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let rest = tz[1..].replace(':', "");
            if rest.len() != 4 || !rest.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            sign * (rest[0..2].parse::<i64>().ok()? * 3600 + rest[2..4].parse::<i64>().ok()? * 60)
        }
    };
    // days from civil (Howard Hinnant)
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + se - offset;
    if secs >= 0 {
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs as u64))
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs((-secs) as u64))
    }
}

#[cfg(test)]
mod tests {
    //! Port of `native/Tests/UpdateLogicTests.swift` (same cases, same expectations).
    use super::*;

    fn release(v: &str, prerelease: bool) -> UpdateRelease {
        UpdateRelease {
            version: v.into(),
            notes: String::new(),
            download_url: format!("https://x/{v}.zip"),
            sha256: None,
            sha256_asset_url: None,
            size_bytes: 1,
            published_at: None,
            is_prerelease: prerelease,
        }
    }

    #[test]
    fn test_compare_versions() {
        assert_eq!(UpdateLogic::compare_versions("1.0.0", "1.5.0"), -1);
        assert_eq!(UpdateLogic::compare_versions("1.5.0", "1.5.0"), 0);
        assert_eq!(UpdateLogic::compare_versions("v2.0", "1.9.9"), 1);
        assert_eq!(UpdateLogic::compare_versions("1.10.0", "1.9.0"), 1);
        assert_eq!(UpdateLogic::compare_versions("1.5.0-beta.1", "1.5.0"), 0);
        assert!(UpdateLogic::is_newer("1.3.0", "1.2.1"));
        assert!(!UpdateLogic::is_newer("1.0.0", "1.0.0"));
    }

    #[test]
    fn test_pick_update_stable_channel() {
        let releases = [release("1.0.0", false), release("1.2.0", false), release("1.3.0-rc", true)];
        assert_eq!(UpdateLogic::pick_update(&releases, "1.0.0", UpdateChannel::Stable).unwrap().version, "1.2.0");
        assert!(UpdateLogic::pick_update(&releases, "1.2.0", UpdateChannel::Stable).is_none());
    }

    #[test]
    fn test_pick_update_beta_channel() {
        let releases = [release("1.2.0", false), release("1.3.0-rc", true)];
        assert_eq!(UpdateLogic::pick_update(&releases, "1.2.0", UpdateChannel::Beta).unwrap().version, "1.3.0-rc");
    }

    #[test]
    fn test_pick_update_tie_keeps_first() {
        let mut a = release("1.2.0", false);
        a.notes = "first".into();
        let mut b = release("v1.2", false);
        b.notes = "second".into();
        assert_eq!(UpdateLogic::pick_update(&[a, b], "1.0", UpdateChannel::Stable).unwrap().notes, "first");
    }

    #[test]
    fn test_sha256_from_notes() {
        let hash = "a".repeat(64);
        assert_eq!(UpdateLogic::sha256_from_notes(&format!("Release\nSHA256: {hash}\nbye")), Some(hash));
        assert_eq!(UpdateLogic::sha256_from_notes("no hash here"), None);
    }

    #[test]
    fn test_sha256_rejects_longer_hex_run() {
        assert_eq!(UpdateLogic::sha256_from_notes(&"c".repeat(65)), None);
    }

    #[test]
    fn test_sha256_reads_bare_sidecar_token() {
        let hash = "d".repeat(64);
        assert_eq!(UpdateLogic::sha256_from_notes(&format!("{hash}\n")), Some(hash));
    }

    #[test]
    fn test_sha256_historical_note_forms() {
        let hash = "0123456789abcdef".repeat(4);
        let upper = hash.to_uppercase();
        assert_eq!(UpdateLogic::sha256_from_notes(&format!("SHA256 (Ember-1.3.2.zip): `{upper}`")), Some(hash.clone()));
        assert_eq!(UpdateLogic::sha256_from_notes(&format!("SHA-256 `Ember-1.3.0.zip`: `{hash}`")), Some(hash.clone()));
        assert_eq!(UpdateLogic::sha256_from_notes(&format!("---\nsha-256: {hash}")), Some(hash));
    }

    #[test]
    fn test_is_parseable_version() {
        assert!(UpdateLogic::is_parseable_version("1.3.0"));
        assert!(UpdateLogic::is_parseable_version("v2"));
        assert!(!UpdateLogic::is_parseable_version("latest"));
        assert!(!UpdateLogic::is_parseable_version(""));
    }

    #[test]
    fn test_pick_update_ignores_garbage_tag() {
        let releases = [release("1.2.0", false), release("latest", false)];
        assert_eq!(UpdateLogic::pick_update(&releases, "1.0.0", UpdateChannel::Stable).unwrap().version, "1.2.0");
    }

    #[test]
    fn test_decode_skips_releases_without_checksum() {
        let json = br#"[{"tag_name":"v1.3.0","body":"just notes, no hash","prerelease":false,"published_at":null,
          "assets":[{"name":"Ember-1.3.0.zip","browser_download_url":"https://x/Ember-1.3.0.zip","size":1}]}]"#;
        assert_eq!(UpdateLogic::decode_github_releases(json).unwrap().len(), 0);
    }

    #[test]
    fn test_decode_github_releases() {
        let json = format!(
            r#"[{{"tag_name":"v1.3.0","body":"notes SHA256: {}","prerelease":false,
          "published_at":"2026-06-25T10:30:00Z",
          "assets":[{{"name":"Ember-1.3.0.zip","browser_download_url":"https://x/Ember-1.3.0.zip","size":50331648}},
                    {{"name":"Ember-1.3.0.zip.sha256","browser_download_url":"https://x/Ember-1.3.0.zip.sha256","size":65}}]}}]"#,
            "b".repeat(64)
        );
        let releases = UpdateLogic::decode_github_releases(json.as_bytes()).unwrap();
        assert_eq!(releases.len(), 1);
        let r = &releases[0];
        assert_eq!(r.version, "1.3.0");
        assert_eq!(r.size_bytes, 50_331_648);
        assert_eq!(r.sha256.as_deref(), Some("b".repeat(64).as_str()));
        assert!(r.sha256_asset_url.is_some());
        assert!(!r.is_prerelease);
        assert!(r.published_at.is_some());
        assert_eq!(r.published_at, Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_782_383_400)));
    }

    #[test]
    fn test_decode_skips_releases_without_zip() {
        let json = br#"[{"tag_name":"v1.3.0","body":"","prerelease":false,"published_at":null,
          "assets":[{"name":"Ember_1.3.0_aarch64.dmg","browser_download_url":"https://x/E.dmg","size":1}]}]"#;
        assert_eq!(UpdateLogic::decode_github_releases(json).unwrap().len(), 0);
    }

    #[test]
    fn test_should_check_throttle() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let h = Duration::from_secs(3600);
        assert!(UpdateLogic::should_check(None, h, now));
        assert!(!UpdateLogic::should_check(Some(now - Duration::from_secs(1800)), h, now));
        assert!(UpdateLogic::should_check(Some(now - Duration::from_secs(7200)), h, now));
    }

    #[test]
    fn test_should_check_clock_skew_and_zero_interval() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(!UpdateLogic::should_check(Some(now + Duration::from_secs(3600)), Duration::from_secs(3600), now));
        assert!(UpdateLogic::should_check(Some(now), Duration::ZERO, now));
    }

    #[test]
    fn test_leading_dash_tags() {
        assert_eq!(UpdateLogic::compare_versions("--1.2-3", "1.2"), 0);
        assert_eq!(UpdateLogic::compare_versions("-1.7-2", "1.7"), 0);
        assert!(UpdateLogic::is_parseable_version("--1.2-3"));
        assert!(!UpdateLogic::is_parseable_version("-"));
    }

    #[test]
    fn test_compare_versions_edge_cases() {
        assert_eq!(UpdateLogic::compare_versions("1.0", "1.0.0"), 0);
        assert_eq!(UpdateLogic::compare_versions("2", "1.9.9"), 1);
        assert_eq!(UpdateLogic::compare_versions("V1.5", "1.5"), 0);
        assert_eq!(UpdateLogic::compare_versions("", ""), 0);
        assert_eq!(UpdateLogic::compare_versions("1.a.0", "1.0.0"), 0);
    }

    #[test]
    fn test_decode_throws_on_invalid_json() {
        assert!(UpdateLogic::decode_github_releases(b"not json at all").is_err());
    }

    #[test]
    fn test_decode_accepts_sidecar_only_checksum() {
        let json = br#"[{"tag_name":"v1.3.0","body":"no hash in the body","prerelease":false,"published_at":null,
          "assets":[{"name":"Ember.zip","browser_download_url":"https://x/Ember.zip","size":10},
                    {"name":"Ember.zip.sha256","browser_download_url":"https://x/Ember.zip.sha256","size":65}]}]"#;
        let releases = UpdateLogic::decode_github_releases(json).unwrap();
        assert_eq!(releases.len(), 1);
        assert!(releases[0].sha256.is_none());
        assert!(releases[0].sha256_asset_url.is_some());
    }

    #[test]
    fn test_progress_fraction() {
        assert_eq!(UpdateProgress { received: 5, total: 0 }.fraction(), 0.0);
        assert_eq!(UpdateProgress { received: 5, total: 10 }.fraction(), 0.5);
        assert_eq!(UpdateProgress { received: 20, total: 10 }.fraction(), 1.0);
    }

    #[test]
    fn test_whats_new_plan() {
        use WhatsNewPlan::*;
        // 1.7.1 → 2.0.0: the showcase, once.
        assert_eq!(UpdateLogic::whats_new_plan(true, Some("1.7.1"), "2.0.0"), Showcase);
        assert_eq!(UpdateLogic::whats_new_plan(true, Some("2.0.0"), "2.0.0"), Nothing);
        // skipped versions and pre-1.3 histories still get it
        assert_eq!(UpdateLogic::whats_new_plan(true, Some("1.3.0"), "2.0.2"), Showcase);
        assert_eq!(UpdateLogic::whats_new_plan(true, None, "2.0.0"), Showcase);
        // fresh install: onboarding instead
        assert_eq!(UpdateLogic::whats_new_plan(false, None, "2.0.0"), MarkAnnounced);
        assert_eq!(UpdateLogic::whats_new_plan(false, Some("1.7.1"), "2.0.0"), MarkAnnounced);
        // 2.x patch releases and 1.x keep the 1.7.1 release-notes card
        assert_eq!(UpdateLogic::whats_new_plan(true, Some("2.0.0"), "2.0.1"), FetchNotes);
        assert_eq!(UpdateLogic::whats_new_plan(true, Some("1.7.0"), "1.7.1"), FetchNotes);
        assert_eq!(UpdateLogic::whats_new_plan(true, Some("2.1.0"), "3.0.0"), FetchNotes);
    }
}
