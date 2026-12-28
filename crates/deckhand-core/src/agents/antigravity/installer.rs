//! Verify Google's exact macOS release and its single executable. Without platform attestation the offer stays manual.
use super::{Antigravity, FLOOR};
use deckhand_protocol::version::Release;
use serde::Deserialize;
use sha2::{Digest, Sha512};
const BASE: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/";
const DOWNLOAD: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli/";
#[derive(Deserialize)]
struct Manifest {
    version: String,
    url: String,
    sha512: String,
}
impl Antigravity {
    /// Before opening a tar reader, check the downloaded bytes, both final addresses and the update floor.
    pub fn verified_download(arch: &str, manifest_url: &str, manifest: &[u8], url: &str, bytes: &[u8], current: Option<Release>) -> Option<Release> {
        let (name, suffix) = match arch {
            "aarch64" => ("darwin_arm64", "/darwin-arm/cli_mac_arm64.tar.gz"),
            "x86_64" => ("darwin_amd64", "/darwin-x64/cli_mac_x64.tar.gz"),
            _ => return None,
        };
        if manifest_url != format!("{BASE}{name}.json") || manifest.len() > 16 << 10 || bytes.is_empty() || bytes.len() > 512 << 20 {
            return None;
        }
        if manifest.iter().copied().find(|c| !c.is_ascii_whitespace()) != Some(b'{') {
            return None;
        }
        let m: Manifest = serde_json::from_slice(manifest).ok()?;
        let version = Release::parse(&m.version)?;
        let build = url.strip_prefix(DOWNLOAD)?.strip_prefix(&m.version)?.strip_prefix('-')?.strip_suffix(suffix)?;
        if version < FLOOR
            || current.is_some_and(|was| version <= was)
            || url != m.url
            || !(1..=32).contains(&build.len())
            || !build.bytes().all(|b| b.is_ascii_digit())
            || m.sha512.len() != 128
            || !m.sha512.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        let digest = Sha512::digest(bytes);
        m.sha512.as_bytes().as_chunks::<2>().0.iter().zip(digest).all(|(pair, byte)| std::str::from_utf8(pair).ok().and_then(|s| u8::from_str_radix(s, 16).ok()) == Some(byte)).then_some(version)
    }
    /// Check the bounded diagnostic output of successful strict Google Developer ID and Gatekeeper assessments.
    /// These strings alone are never permission to clear quarantine or install anything.
    pub fn google_notarized(details: &str, verdict: &str) -> bool {
        if details.len() > 64 << 10 || verdict.len() > 64 << 10 {
            return false;
        }
        let first = details.lines().find_map(|line| line.strip_prefix("Authority="));
        first == Some("Developer ID Application: Google LLC (EQHXZ8M8AV)")
            && details.lines().filter_map(|line| line.strip_prefix("TeamIdentifier=")).eq(["EQHXZ8M8AV"])
            && verdict.lines().next().is_some_and(|line| line.ends_with(": accepted"))
            && verdict.lines().filter_map(|line| line.strip_prefix("source=")).eq(["Notarized Developer ID"])
    }
}

#[cfg(test)]
mod proofs {
    use super::*;
    use crate::{
        engine::{
            io::files::{Files, Item, Kind, Last, Thing},
            testing::disk::Disk,
        },
        model::place::Place,
    };
    use serde_json::json;
    const MANIFEST: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/darwin_arm64.json";
    const URL: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.18-42/darwin-arm/cli_mac_arm64.tar.gz";
    const FILE: &str = "/private/stage/antigravity";
    const TARGET: &str = "/private/bin/agy";
    const INFO: &str = "Authority=Developer ID Application: Google LLC (EQHXZ8M8AV)\nTeamIdentifier=EQHXZ8M8AV";
    const VERDICT: &str = "antigravity: accepted\nsource=Notarized Developer ID";
    const BYTES: &[u8] = b"synthetic archive";
    fn manifest(url: &str) -> Vec<u8> {
        let hex: String = Sha512::digest(BYTES).iter().map(|b| format!("{b:02x}")).collect();
        serde_json::to_vec(&json!({"url":url,"sha512":hex,"version":"1.5.18"})).unwrap()
    }
    #[test]
    fn exact_platform_version_and_digest_before_unpacking() {
        let verify = |url: &str, blob: &[u8], old| Antigravity::verified_download("aarch64", MANIFEST, &manifest(url), url, blob, old);
        let version = verify(URL, BYTES, None).unwrap();
        assert_eq!(Some(version), Release::parse("1.5.18"));
        assert_eq!(verify(URL, BYTES, Some(version)), None);
        for url in [URL.replace("https:", "http:"), URL.replace("42/", "42/../"), URL.replace("42/", "/"), URL.replace("arm64", "x64"), URL.replace("18-", "19-"), format!("{URL}?x")] {
            assert!(verify(&url, BYTES, None).is_none(), "{url}");
        }
        assert_eq!(verify(URL, b"different", None), None);
        for digits in [32, 33] {
            assert_eq!(verify(&URL.replace("42/", &format!("{}/", "9".repeat(digits))), BYTES, None).is_some(), digits == 32);
        }
        assert!(Antigravity::verified_download("x86_64", MANIFEST, &manifest(URL), URL, BYTES, None).is_none());
        assert!(Antigravity::verified_download("aarch64", MANIFEST, &manifest(URL), &URL.replace("42/", "43/"), BYTES, None).is_none());
    }
    // A synthetic unpacker and attester. No live installation accepts supplied evidence.
    fn place(files: &mut dyn Files, was: Option<&Thing>, members: &[&str], assess: impl FnOnce(&Item) -> bool, clear: impl FnOnce(&Item)) -> Option<Item> {
        Antigravity::verified_download("aarch64", MANIFEST, &manifest(URL), URL, BYTES, None)?;
        if members != ["antigravity"] {
            return None;
        }
        let at = Place::new(FILE).unwrap();
        let found = files.at(&at, Last::Itself).ok()?;
        let item = Item { at, is: found.is? };
        if found.real != item.at || item.is.kind != Kind::File || item.is.names != 1 || !(1..=768 << 20).contains(&item.is.size) || !assess(&item) {
            return None;
        }
        let target = Place::new(TARGET).unwrap();
        let got = files.at(&target, Last::Itself).ok()?;
        if got.real != target || got.is.as_ref() != was || was.is_some_and(|it| it.kind != Kind::File || it.names != 1) || files.at(&item.at, Last::Itself).ok()?.is.as_ref() != Some(&item.is) {
            return None;
        }
        clear(&item);
        match was {
            None => files.move_to(&item, &target).ok(),
            Some(old) => files.exchange(&item, &Item { at: target, is: old.clone() }).ok().map(|(new, _)| new),
        }
    }
    #[test]
    fn only_an_attested_single_regular_member_can_replace_the_exact_approved_target() {
        let disk = Disk::default();
        disk.folder("/private/bin");
        disk.put(FILE, "made up executable");
        let member = ["antigravity"];
        let mut files = disk.files();
        assert!(place(&mut files, None, &member, |_| false, |_| panic!("quarantine")).is_none());
        for names in [&["../antigravity"][..], &["antigravity", "extra"]] {
            assert!(place(&mut files, None, names, |_| panic!("untrusted member"), |_| panic!("quarantine")).is_none());
        }
        for (info, verdict) in [(INFO, "antigravity: rejected\nsource=Notarized Developer ID"), (INFO, "antigravity: accepted"), ("Authority=Other\nTeamIdentifier=EQHXZ8M8AV", VERDICT)] {
            assert!(!Antigravity::google_notarized(info, verdict));
        }
        let signed = |_: &Item| Antigravity::google_notarized(INFO, VERDICT);
        assert!(place(&mut files, None, &member, signed, |_| {}).is_some());
        assert_eq!(disk.get(TARGET).unwrap(), b"made up executable");
        disk.put(FILE, "update");
        let old = disk.thing(TARGET).unwrap();
        assert!(place(&mut files, None, &member, signed, |_| panic!()).is_none());
        disk.put_anew(TARGET, "theirs");
        assert!(place(&mut files, Some(&old), &member, signed, |_| panic!()).is_none());
        assert_eq!(disk.get(TARGET).unwrap(), b"theirs");
        let old = disk.thing(TARGET).unwrap();
        assert!(place(&mut files, Some(&old), &member, signed, |_| {}).is_some());
        assert_eq!(disk.get(TARGET).unwrap(), b"update");
    }
}
