//! What there is to update to, and when to look for it.

use std::time::Duration;

use deckhand_protocol::{text::Wall, version::Release};
use deckhand_release::{SIG_FILE_MAX, app_name};
use serde::{Deserialize, Serialize};

const REPOSITORY: &str = "https://github.com/McFalljb/deckhand";
/// The newest one that is neither a draft nor a pre-release.
pub(super) const LATEST: &str = "https://api.github.com/repos/McFalljb/deckhand/releases/latest";
/// What GitHub says of it, with its notes.
pub(super) const JSON_MAX: u64 = 1 << 20;
/// The signature, and the checksum.
pub(super) const SMALL_MAX: u64 = SIG_FILE_MAX;
/// No release comes near it.
const ZIP_MAX: u64 = 1 << 30;

/// The first look after a window came, so that a start has little to do.
pub(super) const FIRST: Duration = Duration::from_secs(60);
/// Whether it is time is asked so often.
pub(super) const TICK: Duration = Duration::from_secs(30 * 60);
const AFTER_A_GOOD_ONE: i64 = 24 * 60 * 60 * 1000;
const AFTER_ANY: i64 = 60 * 60 * 1000;

/// A release that Deckhand can be updated to. **It is no leave to install:** that is its signature, over the file in hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Offer {
    pub version: Release,
    /// Of the app's zip, in bytes.
    pub size: u64,
    /// There is a `.sig` beside it. Without one it is offered, and can't be installed.
    pub is_signed: bool,
    /// There is a `.sha256` beside it.
    pub has_sum: bool,
}
impl Offer {
    /// The file with this ending, in the release. `""`: the zip itself.
    ///
    /// All addresses are made from the version. What GitHub's answer says of addresses nobody reads.
    pub fn address(&self, ending: &str) -> String {
        format!("{REPOSITORY}/releases/download/v{}/{}{ending}", dotted(self.version), zip_name(self.version))
    }
}
pub(super) fn notes(version: Release) -> String {
    format!("{REPOSITORY}/releases/tag/v{}", dotted(version))
}
pub(super) fn dotted(Release { major, minor, patch }: Release) -> String {
    format!("{major}.{minor}.{patch}")
}
/// The same, for whoever checks what is signed.
pub(super) fn of_release(version: Release) -> deckhand_release::Version {
    dotted(version).parse().expect("both have three plain numbers")
}
pub(super) fn zip_name(version: Release) -> String {
    app_name(of_release(version))
}

/// Only these fields are read.
#[derive(Deserialize)]
struct Said {
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: i64,
}

/// GitHub's answer. An error says why it is none to offer.
pub(super) fn read(answer: &[u8]) -> Result<Offer, &'static str> {
    if answer.len() as u64 > JSON_MAX {
        return Err("GitHub's answer is too large");
    }
    let Said { draft, prerelease, tag_name, assets } = serde_json::from_slice(answer).map_err(|_| "GitHub's answer isn't that of a release")?;
    if draft || prerelease {
        return Err("the newest release isn't out yet");
    }
    let version = tag_name.strip_prefix('v').and_then(Release::parse).ok_or("the newest release has no version like v1.2.3")?;
    let name = zip_name(version);
    let size = |ending: &str| assets.iter().find(|asset| asset.name.strip_prefix(&*name) == Some(ending)).map(|asset| u64::try_from(asset.size).unwrap_or(0));
    let is_small = |ending: &str| size(ending).is_some_and(|size| (1..=SMALL_MAX).contains(&size));
    match size("").ok_or("the newest release has no app for a Mac with Apple silicon")? {
        0 => Err("the newest release's app has no size"),
        size if size > ZIP_MAX => Err("the newest release's app is over 1 GB"),
        size => Ok(Offer { version, size, is_signed: is_small(".sig"), has_sum: is_small(".sha256") }),
    }
}

/// The checksum in a `.sha256` file, in lower case, if that is of this file.
pub(super) fn sum_of<'a>(text: &'a str, name: &str) -> Option<String> {
    let line: &'a str = text.trim().lines().next()?;
    let (sum, of) = line.split_at_checked(64)?;
    let is_sum = sum.bytes().all(|digit| digit.is_ascii_hexdigit()) && of.starts_with([' ', '\t']);
    (is_sum && of.trim_start_matches([' ', '\t', '*']) == name).then(|| sum.to_ascii_lowercase())
}

/// What the user has chosen about looking for updates, and when that was done last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Checks {
    /// Deckhand doesn't look by itself.
    #[serde(default)]
    pub are_off: bool,
    /// The last one, whatever came of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tried: Option<Wall>,
    /// The last one that GitHub answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked: Option<Wall>,
    /// The user doesn't want this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skips: Option<Release>,
}
impl Checks {
    /// Whether it is time to look by itself. A clock that was set back makes it so: else nobody would look until it has caught up.
    pub fn are_due(&self, now: Wall) -> bool {
        let since = |then: Option<Wall>| then.map(|then| now.ms() - then.ms());
        let (tried, worked) = (since(self.tried), since(self.worked));
        let went_back = tried.is_some_and(|it| it < 0) || worked.is_some_and(|it| it < 0);
        !self.are_off && (went_back || tried.is_none_or(|it| it >= AFTER_ANY) && worked.is_none_or(|it| it >= AFTER_A_GOOD_ONE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    const V: Release = Release { major: 2, minor: 5, patch: 1 };
    fn answer(tag: &str, assets: &[(&str, i64)]) -> serde_json::Value {
        let assets: Vec<_> = assets.iter().map(|(name, size)| json!({ "name": name, "size": size, "browser_download_url": "https://evil.example/x" })).collect();
        json!({ "tag_name": tag, "draft": false, "prerelease": false, "html_url": "https://evil.example", "body": "notes", "assets": assets })
    }
    const ZIP: &str = "deckhand-2.5.1-macos-arm64.zip";

    #[test]
    fn a_release_is_offered_by_its_version_alone() {
        let all = [(ZIP, 300), ("deckhand-2.5.1-macos-arm64.zip.sig", 200), ("deckhand-2.5.1-macos-arm64.zip.sha256", 97), ("deckhand-2.5.1-macos-x86_64.zip", 9)];
        let offer = read(answer("v2.5.1", &all).to_string().as_bytes()).unwrap();
        assert_eq!(offer, Offer { version: V, size: 300, is_signed: true, has_sum: true });
        for (address, is) in [(offer.address(""), ZIP), (offer.address(".sig"), &format!("{ZIP}.sig"))] {
            assert_eq!(address, format!("https://github.com/McFalljb/deckhand/releases/download/v2.5.1/{is}"));
        }
        assert_eq!(notes(V), "https://github.com/McFalljb/deckhand/releases/tag/v2.5.1");
        // without a signature, or with one that can't be one, it is offered all the same
        for sig in [vec![], vec![("deckhand-2.5.1-macos-arm64.zip.sig", 0)], vec![("deckhand-2.5.1-macos-arm64.zip.sig", 4097)]] {
            let offer = read(answer("v2.5.1", &[vec![(ZIP, 300)], sig].concat()).to_string().as_bytes()).unwrap();
            assert!(!offer.is_signed && !offer.has_sum);
        }
    }
    #[test]
    fn what_is_no_release_isnt_offered() {
        let good = answer("v2.5.1", &[(ZIP, 300)]);
        let with = |name: &str, is: serde_json::Value| {
            let mut answer = good.clone();
            answer[name] = is;
            answer.to_string()
        };
        assert!(read(good.to_string().as_bytes()).is_ok());
        for tag in ["2.5.1", "v2.5", "v2.5.1-rc.1", "v2.5.1+a", "v02.5.1", "V2.5.1", "v2.5.1 ", "v2.5.1/../x", ""] {
            assert!(read(with("tag_name", tag.into()).as_bytes()).is_err(), "{tag}");
        }
        for (name, is) in [("draft", json!(true)), ("prerelease", json!(true)), ("assets", json!([])), ("assets", json!(null)), ("tag_name", json!(3))] {
            assert!(read(with(name, is).as_bytes()).is_err(), "{name}");
        }
        for (size, is_offered) in [(-1, false), (0, false), (1, true), (1 << 30, true), ((1 << 30) + 1, false)] {
            assert_eq!(read(answer("v2.5.1", &[(ZIP, size)]).to_string().as_bytes()).is_ok(), is_offered, "{size}");
        }
        // another version's file, or another machine's, isn't this one's
        for name in ["deckhand-2.5.0-macos-arm64.zip", "deckhand-2.5.1-macos-x86_64.zip", "deckhand-2.5.1-macos-arm64.zip.old"] {
            assert!(read(answer("v2.5.1", &[(name, 300)]).to_string().as_bytes()).is_err(), "{name}");
        }
        assert!(read(b"<html>").is_err() && read(b"[]").is_err());
        let large = answer("v2.5.1", &[(ZIP, 300), (&"x".repeat(JSON_MAX as usize), 1)]).to_string();
        assert_eq!(read(large.as_bytes()), Err("GitHub's answer is too large"));
    }
    #[test]
    fn a_checksum_is_of_one_file() {
        let sum = "0123456789ABCDEF".repeat(4);
        for text in [format!("{sum}  {ZIP}\n"), format!("{sum} *{ZIP}"), format!("{sum}\t{ZIP}\nmore")] {
            assert_eq!(sum_of(&text, ZIP), Some(sum.to_lowercase()), "{text}");
        }
        for text in ["", &sum, &format!("{sum}  other.zip"), &format!("{sum}{ZIP}"), &format!("{}  {ZIP}", &sum[1..]), &format!("g{}  {ZIP}", &sum[1..])] {
            assert_eq!(sum_of(text, ZIP), None, "{text}");
        }
    }
    proptest! {
        #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
        /// Never within an hour of the last one, always a day after a good one, and whatever the clock says it is due again some time.
        #[test]
        fn it_is_time_again_after_a_day_or_an_hour(tried in 0..200_000_000_i64, worked in 0..200_000_000_i64, now in 0..400_000_000_i64) {
            let checks = Checks { tried: Some(Wall::at(tried)), worked: Some(Wall::at(worked)), ..Checks::default() };
            let is_due = checks.are_due(Wall::at(now));
            prop_assert_eq!(is_due, now < tried.max(worked) || now - tried >= 3_600_000 && now - worked >= 86_400_000);
            let off = Checks { are_off: true, ..checks.clone() };
            prop_assert!(!off.are_due(Wall::at(now)));
            prop_assert!(checks.are_due(Wall::at(tried.max(worked) + 86_400_000)) && checks.are_due(Wall::at(-1)));
        }
    }
}
