//! Files of a published v1 release, as they are on GitHub: the app's zip, the Linux core archive and the `.sig` of
//! each, in the folder that `DECKHAND_V1_PUBLISHED` names. They are far too big for the repository, so these tests
//! run only when asked to, and then fail without the files:
//!
//! ```sh
//! DECKHAND_V1_PUBLISHED=FOLDER cargo nextest run -p deckhand-release --run-ignored all
//! ```

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use deckhand_release::{CoreArchive, Digest, Offer, PublicKey, Refused, Target, Version, app_name, core_name};

/// The folder, and the version of the core archive in it.
fn published() -> (PathBuf, Version) {
    let folder = PathBuf::from(std::env::var_os("DECKHAND_V1_PUBLISHED").expect("DECKHAND_V1_PUBLISHED names the folder of the release files"));
    let names = fs::read_dir(&folder).expect("DECKHAND_V1_PUBLISHED is a folder").map(|e| e.expect("it can be read").file_name().into_string().expect("a plain name"));
    let versions: Vec<_> = names.filter_map(|name| deckhand_release::parse_core_name(&name)).collect();
    let [(version, Target::LinuxX86_64)] = versions[..] else { panic!("not one Linux core archive in {}", folder.display()) };
    (folder, version)
}

fn sig(folder: &Path, name: &str) -> String {
    fs::read_to_string(folder.join(format!("{name}.sig"))).expect("the .sig file")
}

#[test]
#[ignore = "needs: a published v1 release, see the top of this file"]
fn a_published_app_verifies() {
    let (folder, version) = published();
    let (key, name) = (PublicKey::of_releases(), app_name(version));
    let (zip, sig) = (Digest::of(File::open(folder.join(&name)).expect("the zip")).expect("it can be read"), sig(&folder, &name));
    let cdhash = key.check_app(version, &zip, &sig).expect("the published signature is good");
    let other = if cdhash.to_string().starts_with('0') { "1" } else { "0" };
    let changed = sig.replace(&format!("cdhash {}", &cdhash.to_string()[..1]), &format!("cdhash {other}"));
    assert_eq!(key.check_app(version, &zip, &changed), Err(Refused::Signature));
}

#[test]
#[ignore = "needs: a published v1 release, see the top of this file"]
fn a_published_core_archive_verifies_and_unpacks() {
    let (folder, version) = published();
    let (key, name) = (PublicKey::of_releases(), core_name(version, Target::LinuxX86_64));
    let (mut bytes, sig) = (fs::read(folder.join(&name)).expect("the archive"), sig(&folder, &name));
    let check = |bytes: &[u8], newer_than| {
        let offer = Offer { name: &name, bytes, sig: &sig };
        let into = tempfile::tempdir().expect("a folder");
        let top = CoreArchive::check(offer, &key, Target::LinuxX86_64, newer_than, 1 << 30)?.unpack(into.path()).expect("it unpacks");
        assert!(fs::metadata(top.join(Target::LinuxX86_64.program())).expect("the core").len() > 1 << 20);
        Ok(())
    };
    assert_eq!(check(&bytes, None), Ok(()));
    assert_eq!(check(&bytes, Some(version)), Err(Refused::NotNewer(version)));
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    assert_eq!(check(&bytes, None), Err(Refused::Signature));
}
