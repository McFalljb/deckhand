//! Core archives: what is refused, that nothing is written then, and what is unpacked otherwise.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use deckhand_release::{Asset, CoreArchive, Digest, Manifest, Offer, PrivateKey, Refused, Target, Version, core_name};
use flate2::Compression;
use flate2::write::GzEncoder;
use proptest::prelude::*;
use proptest::test_runner::TestRunner;
use tar::EntryType;

const TARGET: Target = Target::LinuxX86_64;
const TOP: &str = "deckhand-core-1.2.3-linux-x86_64";
const PROGRAM: &str = "deckhand-core-1.2.3-linux-x86_64/deckhand-core-serve";
const ROOM: u64 = 1 << 20;

fn version(text: &str) -> Version {
    text.parse().expect("a version")
}

#[derive(Clone, Debug)]
struct Item {
    path: String,
    kind: EntryType,
    mode: u32,
    content: Vec<u8>,
}

fn folder(path: &str) -> Item {
    Item { path: path.to_owned(), kind: EntryType::Directory, mode: 0o755, content: Vec::new() }
}

fn file(path: &str, content: &[u8]) -> Item {
    Item { path: path.to_owned(), kind: EntryType::Regular, mode: 0o644, content: content.to_vec() }
}

fn program() -> Item {
    Item { mode: 0o755, ..file(PROGRAM, b"elf") }
}

/// A tar file of these entries, whatever their paths are: `tar::Builder` would refuse the bad ones itself.
fn tar(items: &[Item]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for item in items {
        let mut header = tar::Header::new_gnu();
        let path = item.path.as_bytes();
        if path.len() > 100 {
            let mut long = tar::Header::new_gnu();
            long.as_gnu_mut().expect("a GNU header").name[..13].copy_from_slice(b"././@LongLink");
            long.set_entry_type(EntryType::GNULongName);
            long.set_size(path.len() as u64 + 1);
            long.set_cksum();
            tar.append(&long, &[path, b"\0"].concat()[..]).expect("memory can be written");
        }
        let start = path.len().min(100);
        header.as_gnu_mut().expect("a GNU header").name[..start].copy_from_slice(&path[..start]);
        header.set_entry_type(item.kind);
        header.set_mode(item.mode);
        header.set_size(item.content.len() as u64);
        if matches!(item.kind, EntryType::Symlink | EntryType::Link) {
            header.set_link_name("deckhand-core-serve").expect("a link's target");
        }
        header.set_cksum();
        tar.append(&header, &item.content[..]).expect("memory can be written");
    }
    tar.into_inner().expect("memory can be written")
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(bytes).expect("memory can be written");
    gz.finish().expect("memory can be written")
}

fn key() -> PrivateKey {
    PrivateKey::from_seed([7; 32])
}

fn sign(target: Target, bytes: &[u8]) -> String {
    let digest = Digest::of(bytes).expect("memory can be read");
    key().sign(&Manifest { version: version("1.2.3"), asset: Asset::Core(target), digest })
}

/// Checks a well signed archive of 1.2.3 and unpacks it into `into`.
fn install(archive: &[u8], into: &Path) -> Result<(), Refused> {
    let offer = Offer { name: &core_name(version("1.2.3"), TARGET), bytes: archive, sig: &sign(TARGET, archive) };
    CoreArchive::check(offer, &key().public(), TARGET, None, ROOM).map(|checked| {
        assert_eq!(checked.unpack(into).expect("a checked archive unpacks"), into.join(TOP));
    })
}

/// Why a signed archive of these entries is refused.
fn refusal(items: &[Item]) -> String {
    let into = tempfile::tempdir().expect("a folder");
    match install(&gzip(&tar(items)), into.path()) {
        Err(Refused::Contents(why)) => {
            assert_eq!(files(into.path()), BTreeMap::new(), "nothing is written");
            why
        }
        other => panic!("{other:?} for {items:?}"),
    }
}

/// Everything under a folder: its path, and its content and whether its owner can run it, or `None` for a folder.
fn files(root: &Path) -> BTreeMap<String, Option<(Vec<u8>, u32)>> {
    let (mut found, mut left) = (BTreeMap::new(), vec![root.to_owned()]);
    while let Some(folder) = left.pop() {
        for entry in fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("it can be read").path();
            let its = fs::symlink_metadata(&path).expect("it is there");
            assert!(its.is_dir() || its.is_file(), "{path:?} is something else");
            let name = path.strip_prefix(root).expect("it is inside").to_str().expect("UTF-8").to_owned();
            found.insert(name, its.is_file().then(|| (fs::read(&path).expect("a file"), its.permissions().mode() & 0o100)));
            if its.is_dir() {
                left.push(path);
            }
        }
    }
    found
}

#[test]
fn a_good_archive_is_unpacked_as_it_is() {
    let into = tempfile::tempdir().expect("a folder");
    let long = format!("{TOP}/pi/{}", "long".repeat(40));
    let items = [folder(&format!("{TOP}/")), program(), folder(&format!("{TOP}/pi/")), file(&format!("{TOP}/pi/..x.js"), b"js"), file(&long, b"")];
    assert_eq!(install(&gzip(&tar(&items)), into.path()), Ok(()));
    let mut want = BTreeMap::from([(TOP.to_owned(), None), (format!("{TOP}/pi"), None)]);
    want.insert(PROGRAM.to_owned(), Some((b"elf".to_vec(), 0o100)));
    want.insert(format!("{TOP}/pi/..x.js"), Some((b"js".to_vec(), 0)));
    want.insert(long, Some((Vec::new(), 0)));
    assert_eq!(files(into.path()), want);
}

#[test]
fn a_mac_archive_holds_the_core_app() {
    let top = "deckhand-core-1.2.3-macos-arm64";
    let mut items = vec![folder(top)];
    for part in ["Deckhand Core.app", "Deckhand Core.app/Contents", "Deckhand Core.app/Contents/MacOS"] {
        items.push(folder(&format!("{top}/{part}")));
    }
    let check = |items: &[Item]| {
        let archive = gzip(&tar(items));
        let offer = Offer { name: &format!("{top}.tar.gz"), bytes: &archive, sig: &sign(Target::MacosArm64, &archive) };
        CoreArchive::check(offer, &key().public(), Target::MacosArm64, None, ROOM).map(drop)
    };
    assert!(matches!(check(&items), Err(Refused::Contents(_))), "the program is missing");
    items.push(file(&format!("{top}/Deckhand Core.app/Contents/MacOS/deckhand-core-serve"), b"mach-o"));
    assert_eq!(check(&items), Ok(()));
}

#[test]
fn links_and_devices_are_refused() {
    for kind in [EntryType::Symlink, EntryType::Link] {
        let link = Item { kind, mode: 0o777, ..file(&format!("{TOP}/l"), b"") };
        assert!(refusal(&[folder(TOP), program(), link]).contains("is a link"));
    }
    let target = Item { kind: EntryType::GNULongLink, ..file("././@LongLink", b"deckhand-core-serve\0") };
    assert!(refusal(&[folder(TOP), program(), target, file(&format!("{TOP}/l"), b"")]).contains("is a link"), "a file with a link's long target");
    for kind in [EntryType::Fifo, EntryType::Char, EntryType::Block, EntryType::Continuous, EntryType::XGlobalHeader, EntryType::new(b'V')] {
        let why = refusal(&[folder(TOP), program(), Item { kind, ..file(&format!("{TOP}/x"), b"") }]);
        assert!(why.contains("is not a file or folder"), "{kind:?}: {why}");
    }
    // the tar reader itself refuses this one, for want of a map of its holes
    refusal(&[folder(TOP), program(), Item { kind: EntryType::GNUSparse, ..file(&format!("{TOP}/x"), b"") }]);
    assert!(refusal(&[Item { kind: EntryType::Symlink, ..folder(TOP) }, program()]).contains("is a link"), "the top itself");
}

/// GNU tar 1.35 made these, in each way it has to write a file with holes:
///
/// ```sh
/// tar -cz --sparse --format=gnu ...
/// tar -cz --sparse --format=posix --sparse-version=1.0 --pax-option=delete=atime,delete=ctime,delete=mtime ...
/// ```
///
/// Read without knowing about holes, `holes` would be a file of other content.
#[test]
fn sparse_files_are_refused() {
    let (gnu, others) = (include_bytes!("../sparse/gnu.tar.gz"), [&include_bytes!("../sparse/0.0.tar.gz")[..], include_bytes!("../sparse/0.1.tar.gz"), include_bytes!("../sparse/1.0.tar.gz")]);
    let into = tempfile::tempdir().expect("a folder");
    let why = install(gnu, into.path()).expect_err("holes").to_string();
    assert!(why.contains("not a file or folder"), "{why}");
    for archive in others {
        let why = install(archive, into.path()).expect_err("holes").to_string();
        assert!(why.contains("GNU.sparse."), "{why}");
    }
    assert_eq!(files(into.path()), BTreeMap::new(), "nothing is written");
}

/// macOS's tar writes `path` for a long or accented name and `mtime` for parts of a second.
#[test]
fn only_known_extended_headers_are_read() {
    let archive = |extended: &[(&str, &[u8])]| {
        let mut pax = tar::Builder::new(Vec::new());
        pax.append_pax_extensions(extended.iter().copied()).expect("memory can be written");
        let pax = pax.into_inner().expect("memory can be written");
        let start = tar(&[folder(TOP), program()]);
        gzip(&[&start[..start.len() - 1024], &pax[..pax.len() - 1024], &tar(&[file(&format!("{TOP}/short"), b"x")])].concat())
    };
    let into = tempfile::tempdir().expect("a folder");
    let name = format!("{TOP}/\u{e9}{}", "long".repeat(40));
    assert_eq!(install(&archive(&[("mtime", b"1.5"), ("path", name.as_bytes())]), into.path()), Ok(()));
    assert_eq!(files(into.path()).get(&name), Some(&Some((b"x".to_vec(), 0))), "the long name counts");

    let into = tempfile::tempdir().expect("a folder");
    for key in ["comment", "size", "uid", "linkpath", "hdrcharset", "SCHILY.xattr.user.x", "GNU.sparse.major", "Path", ""] {
        let why = install(&archive(&[("mtime", b"1.5"), (key, b"1")]), into.path()).expect_err(key).to_string();
        assert!(why.contains(&format!("an extended header {key:?}")), "{key}: {why}");
    }
    let why = install(&archive(&[("path", format!("{TOP}/../x").as_bytes())]), into.path()).expect_err("..").to_string();
    assert!(why.contains("not plain"), "{why}");
    assert_eq!(files(into.path()), BTreeMap::new(), "nothing is written");
}

#[test]
fn paths_that_lead_elsewhere_are_refused() {
    let outside = [
        format!("{TOP}/../x"),
        format!("{TOP}/.."),
        "../x".to_owned(),
        "/etc/x".to_owned(),
        format!("/{TOP}/x"),
        format!("{TOP}//x"),
        format!("{TOP}/./x"),
        format!("./{TOP}/x"),
        format!("{TOP}/x/"),
        format!("{TOP}/a\nb"),
        String::new(),
        format!("{TOP}/{}/../../../x", "long".repeat(40)),
    ];
    for path in outside {
        assert!(refusal(&[folder(TOP), program(), file(&path, b"x")]).contains("not plain"), "{path:?}");
        if !path.ends_with('/') {
            assert!(refusal(&[folder(TOP), program(), folder(&path)]).contains("not plain"), "{path:?}");
        }
    }
    let misplaced = ["other", "other/x", &format!("{TOP}x/x"), &format!("{TOP}/none/x"), &format!("{PROGRAM}/x")];
    for path in misplaced {
        assert!(refusal(&[folder(TOP), program(), file(path, b"x")]).contains("listed before it"), "{path:?}");
    }
    assert!(refusal(&[program(), folder(TOP)]).contains("listed before it"), "a folder after its file");
    assert!(refusal(&[folder(TOP), folder("other"), program()]).contains("listed before it"), "a second top");
    assert!(refusal(&[file(TOP, b"")]).contains("listed before it"), "a file as the top");
    for twice in [program(), folder(TOP), folder(PROGRAM)] {
        assert!(refusal(&[folder(TOP), program(), twice]).contains("twice"));
    }
}

#[test]
fn modes_that_give_others_a_hand_are_refused() {
    for mode in [0o4755, 0o2755, 0o1755, 0o775, 0o757, 0o666] {
        for item in [folder(&format!("{TOP}/x")), file(&format!("{TOP}/x"), b"x")] {
            assert!(refusal(&[folder(TOP), program(), Item { mode, ..item }]).contains("writable by others"), "{mode:o}");
        }
    }
    let into = tempfile::tempdir().expect("a folder");
    let typed = Item { mode: 0o100644, ..file(&format!("{TOP}/x"), b"x") };
    assert_eq!(install(&gzip(&tar(&[folder(TOP), program(), typed])), into.path()), Ok(()), "some packers write the type there too");
}

#[test]
fn an_archive_without_the_core_is_refused() {
    assert!(refusal(&[]).contains("has no deckhand-core-serve"));
    assert!(refusal(&[folder(TOP)]).contains("has no deckhand-core-serve"));
    assert!(refusal(&[folder(TOP), folder(PROGRAM)]).contains("has no deckhand-core-serve"));
}

/// Signed, but broken before it was signed.
#[test]
fn a_broken_archive_is_refused() {
    let tar = tar(&[folder(TOP), program(), file(&format!("{TOP}/x"), &[7; 5000])]);
    let whole = gzip(&tar);
    let into = tempfile::tempdir().expect("a folder");
    let mut wrong_sum = whole.clone();
    let sum = wrong_sum.len() - 8;
    wrong_sum[sum] ^= 1;
    let broken = [
        &whole[..whole.len() - 1],
        &whole[..whole.len() / 2],
        b"",
        b"no gzip",
        &wrong_sum,
        &gzip(&tar[..4000]),
        &gzip(b"no tar file, but longer than the 512 bytes of a header".repeat(12).as_slice()),
    ];
    for (n, bytes) in broken.into_iter().enumerate() {
        assert!(matches!(install(bytes, into.path()), Err(Refused::Contents(_))), "case {n}");
    }
    assert_eq!(files(into.path()), BTreeMap::new(), "nothing is written");
    assert_eq!(install(&whole, into.path()), Ok(()));
}

/// What a reader that goes on would find there is something that this check never saw.
#[test]
fn nothing_follows_the_end() {
    let into = tempfile::tempdir().expect("a folder");
    let good = tar(&[folder(TOP), program()]);
    let hidden = tar(&[file(&format!("{TOP}/hidden"), b"x")]);
    for after in [gzip(&hidden), gzip(b""), b"x".to_vec(), vec![0; 512]] {
        let why = install(&[gzip(&good), after].concat(), into.path());
        assert_eq!(why, Err(Refused::Contents("the archive goes on after its gzip data ends".to_owned())));
    }
    let entries = &good[..good.len() - 1024];
    let zeros = |n| vec![0; n];
    for end in [zeros(0), zeros(1), zeros(512), zeros(1023), zeros(1025), zeros(20_000), [zeros(1024), hidden].concat(), [zeros(20_480), b"x".to_vec()].concat()] {
        let why = install(&gzip(&[entries, &end].concat()), into.path());
        assert!(matches!(why, Err(Refused::Contents(_))), "{why:?}, {} bytes after the entries", end.len());
    }
    assert_eq!(files(into.path()), BTreeMap::new(), "nothing is written");
    // two blocks end a tar, and GNU tar fills up to 20 with more of them
    for end in [1024, 1536, 10_240] {
        let into = tempfile::tempdir().expect("a folder");
        assert_eq!(install(&gzip(&[entries, &zeros(end)].concat()), into.path()), Ok(()), "{end} zeros");
    }
}

fn checked(items: &[Item]) -> Result<(), Refused> {
    let archive = gzip(&tar(items));
    let offer = Offer { name: &core_name(version("1.2.3"), TARGET), bytes: &archive, sig: &sign(TARGET, &archive) };
    CoreArchive::check(offer, &key().public(), TARGET, None, 1 << 30).map(drop)
}
/// The limit is v1's, as is that of the depth.
#[test]
#[ignore = "the same for long: that nothing else has so many entries, no test by day says"]
fn entries_are_bounded() {
    // the one that is named shows that all before it were taken
    let mut items = vec![folder(TOP), program()];
    items.extend((3..=200_002).map(|n| file(&format!("{TOP}/{n}"), b"")));
    let why = format!("\"{TOP}/200001\" in the archive is one entry more than the 200000 allowed");
    assert_eq!(checked(&items), Err(Refused::Contents(why)));
}
#[test]
fn depth_is_bounded() {
    let deep = |folders: usize| {
        let path = |n| format!("{TOP}{}", "/a".repeat(n));
        let mut items: Vec<_> = (0..=folders).map(|n| folder(&path(n))).collect();
        items.extend([program(), file(&format!("{}/x", path(folders)), b"x")]);
        checked(&items)
    };
    assert_eq!(deep(64), Ok(()));
    let Err(Refused::Contents(why)) = deep(65) else { panic!("65 folders deep") };
    assert!(why.contains("more than 64 folders deep"), "{why}");
}

#[test]
fn the_unpacked_size_is_bounded() {
    let tar = tar(&[folder(TOP), program(), file(&format!("{TOP}/zeros"), &[0; 100_000])]);
    let archive = gzip(&tar);
    assert!(archive.len() < 2000, "it unpacks to far more than it is");
    let check = |max| {
        let offer = Offer { name: &core_name(version("1.2.3"), TARGET), bytes: &archive, sig: &sign(TARGET, &archive) };
        CoreArchive::check(offer, &key().public(), TARGET, None, max).map(drop)
    };
    let size = tar.len() as u64;
    assert_eq!(check(size), Ok(()));
    assert_eq!(check(u64::MAX), Ok(()));
    for max in [size - 1, 0] {
        assert_eq!(check(max), Err(Refused::Contents(format!("the archive unpacks to more than {max} bytes"))));
    }
}

#[test]
fn a_wrong_name_system_version_or_signature_is_refused() {
    let archive = gzip(&tar(&[folder(TOP), program()]));
    let (name, sig) = (core_name(version("1.2.3"), TARGET), sign(TARGET, &archive));
    let check = |name: &str, bytes: &[u8], sig: &str, target, newer_than: Option<&str>| {
        CoreArchive::check(Offer { name, bytes, sig }, &key().public(), target, newer_than.map(version), ROOM).map(|checked| checked.version())
    };
    for older in [None, Some("1.2.2"), Some("0.32.0")] {
        assert_eq!(check(&name, &archive, &sig, TARGET, older), Ok(version("1.2.3")));
    }
    for same_or_newer in ["1.2.3", "1.2.4", "1.10.0", "2.0.0"] {
        assert_eq!(check(&name, &archive, &sig, TARGET, Some(same_or_newer)), Err(Refused::NotNewer(version("1.2.3"))));
    }
    for here in [Target::MacosArm64, Target::MacosX86_64] {
        assert_eq!(check(&name, &archive, &sig, here, None), Err(Refused::Target(TARGET)));
    }
    let intel = core_name(version("1.2.3"), Target::MacosX86_64);
    assert_eq!(check(&intel, &archive, &sign(Target::MacosX86_64, &archive), Target::MacosArm64, None), Err(Refused::Target(Target::MacosX86_64)));

    // an old archive under a newer name, or one for another system under this one's
    assert_eq!(check(&core_name(version("1.2.4"), TARGET), &archive, &sig, TARGET, None), Err(Refused::Signature));
    assert_eq!(check(&name, &archive, &sign(Target::MacosArm64, &archive), TARGET, None), Err(Refused::Signature));
    assert_eq!(check("core.tar.gz", &archive, &sig, TARGET, None), Err(Refused::Name));
    assert_eq!(check(&name, &archive, "", TARGET, None), Err(Refused::SigFile));
    // (each byte alike: which one it is means nothing to a sum over all of them)
    for at in (0..archive.len()).step_by(17).chain([archive.len() - 1]) {
        let mut changed = archive.clone();
        changed[at] ^= 0x10;
        assert_eq!(check(&name, &changed, &sig, TARGET, None), Err(Refused::Signature), "byte {at}");
    }
}

#[test]
fn a_failed_unpacking_leaves_nothing_and_takes_nothing_away() {
    // a name that the check can't know to be too long for this disk
    let archive = gzip(&tar(&[folder(TOP), program(), file(&format!("{TOP}/{}", "n".repeat(300)), b"x")]));
    let offer = Offer { name: &core_name(version("1.2.3"), TARGET), bytes: &archive, sig: &sign(TARGET, &archive) };
    let checked = CoreArchive::check(offer, &key().public(), TARGET, None, ROOM).expect("a good archive");
    let into = tempfile::tempdir().expect("a folder");
    assert!(checked.unpack(into.path()).is_err());
    assert_eq!(files(into.path()), BTreeMap::new());

    // somebody's folder, or a link, where the new one would go
    fs::create_dir(into.path().join(TOP)).expect("a folder");
    fs::write(into.path().join(TOP).join("mine"), "mine").expect("a file");
    let before = files(into.path());
    assert!(checked.unpack(into.path()).is_err());
    assert_eq!(files(into.path()), before);
    let linked = tempfile::tempdir().expect("a folder");
    std::os::unix::fs::symlink(into.path(), linked.path().join(TOP)).expect("a link");
    assert!(checked.unpack(linked.path()).is_err());
    assert_eq!(files(into.path()), before);
}

/// Entries near what a packer would write, and near what somebody would try.
fn items() -> impl Strategy<Value = Vec<Item>> {
    let part = prop::sample::select(vec!["a", "a", "b", "b", "c", "..", ".", "", "/"]);
    let kind = prop::sample::select(vec![EntryType::Regular, EntryType::Regular, EntryType::Directory, EntryType::Directory, EntryType::Directory, EntryType::Symlink]);
    let item = (prop::collection::vec(part, 1..4), kind, any::<bool>(), prop::collection::vec(any::<u8>(), 0..600)).prop_map(|(parts, kind, exec, content)| Item {
        path: format!("{TOP}/{}", parts.join("/")),
        kind,
        mode: if exec || kind == EntryType::Directory { 0o755 } else { 0o644 },
        content: if kind == EntryType::Regular { content } else { Vec::new() },
    });
    prop::collection::vec(item, 0..5)
}

/// Either all of it is unpacked, as listed and nowhere else, or nothing is written.
#[test]
fn all_or_nothing() {
    let (unpacked, refused) = (Cell::new(0), Cell::new(0));
    let config = ProptestConfig { cases: 60, failure_persistence: None, ..ProptestConfig::default() };
    let property = |more: Vec<Item>| {
        let world = tempfile::tempdir().expect("a folder");
        let into = world.path().join("into");
        fs::create_dir(&into).expect("a folder");
        let all: Vec<_> = [folder(TOP), program()].into_iter().chain(more).collect();
        let mut want = BTreeMap::from([("into".to_owned(), None)]);
        if install(&gzip(&tar(&all)), &into).is_ok() {
            unpacked.set(unpacked.get() + 1);
            for item in &all {
                let its = (item.kind == EntryType::Regular).then(|| (item.content.clone(), item.mode & 0o100));
                prop_assert!(want.insert(format!("into/{}", item.path.trim_end_matches('/')), its).is_none(), "{} twice", item.path);
            }
        } else {
            refused.set(refused.get() + 1);
        }
        prop_assert_eq!(files(world.path()), want);
        Ok(())
    };
    TestRunner::new(config).run(&items(), property).expect("all or nothing");
    assert!(unpacked.get() >= 5 && refused.get() >= 5, "{} unpacked, {} refused", unpacked.get(), refused.get());
}
