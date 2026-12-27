//! Signatures, against what v1's own `update-sign` (0.32.0) wrote and accepted. The keys are made here.

use std::io::{self, Read};

use deckhand_release::{Asset, BadCdHash, BadVersion, CdHash, Digest, Manifest, PrivateKey, PublicKey, Refused, Target, Version, app_name, core_name, parse_core_name};

/// What v1's tool made of the seed `[7; 32]`, version 1.2.3 and these files.
const PUBLIC: &str = "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";
const CDHASH: &str = "ad1589027963480d4c7730b61be475f05cfd1fbc";
const ZIP: &[u8] = b"zip bytes";
const ZIP_MANIFEST: &str = "deckhand update v3\nversion 1.2.3\nfile deckhand-1.2.3-macos-arm64.zip\nsize 9\n\
    sha256 5b7a2754b389130e138d57ba83f1eae7f05a41c66becacfa2dd2060143ae66db\ncdhash ad1589027963480d4c7730b61be475f05cfd1fbc\n";
const ZIP_SIG: &str = "deckhand-update-sig v3\ncdhash ad1589027963480d4c7730b61be475f05cfd1fbc\n\
    signature uHr6D7hsXsP5VFdYS9QN6owdAsahyXwhbVxHMRBEAsApMj1SWiB1wvauqjkOMkxYw9oQx21h06fjPzndd9lGBw==\n";
const TAR: &[u8] = b"tar bytes";
const TAR_SIG: &str = "deckhand-update-sig v3\ncdhash none\n\
    signature 4iHBXh8aFwC9LRA2Fhw5vfxaPXDTRHkQQndC7BG+MBfq0ZDW9AZlQuvy01I3HeNhFc93L0DXs3DibmbxDD/NAQ==\n";

fn version(text: &str) -> Version {
    text.parse().expect("a version")
}

fn digest(bytes: &[u8]) -> Digest {
    Digest::of(bytes).expect("memory can be read")
}

fn cdhash() -> CdHash {
    CDHASH.parse().expect("a CDHash")
}

fn key() -> PrivateKey {
    PrivateKey::from_seed([7; 32])
}

fn check_zip(sig: &str) -> Result<CdHash, Refused> {
    key().public().check_app(version("1.2.3"), &digest(ZIP), sig)
}

/// Ed25519 signs without chance, so the same bytes mean that installed apps take what this signs.
#[test]
fn signs_what_v1_signs_byte_for_byte() {
    assert_eq!(key().public().to_string(), PUBLIC);
    let zip = Manifest { version: version("1.2.3"), asset: Asset::App(cdhash()), digest: digest(ZIP) };
    assert_eq!(zip.to_string(), ZIP_MANIFEST);
    assert_eq!(key().sign(&zip), ZIP_SIG);
    let tar = Manifest { version: version("1.2.3"), asset: Asset::Core(Target::LinuxX86_64), digest: digest(TAR) };
    assert_eq!(key().sign(&tar), TAR_SIG);
    let ten = Manifest { digest: digest(b"ten bytes!"), ..tar };
    assert!(ten.to_string().contains("\nsize 10\nsha256 "), "{ten}");
}

#[test]
fn takes_what_v1_signed() {
    let key: PublicKey = PUBLIC.parse().expect("a key");
    assert_eq!(key.check_app(version("1.2.3"), &digest(ZIP), ZIP_SIG), Ok(cdhash()));
    for sig in [TAR_SIG, &TAR_SIG.replace("none", "NONE")] {
        assert_eq!(key.check_core(version("1.2.3"), Target::LinuxX86_64, &digest(TAR), sig), Ok(()));
    }
}

#[test]
fn a_changed_bit_in_the_zip_is_refused() {
    for bit in 0..ZIP.len() * 8 {
        let mut zip = ZIP.to_vec();
        zip[bit / 8] ^= 1 << (bit % 8);
        assert_eq!(key().public().check_app(version("1.2.3"), &digest(&zip), ZIP_SIG), Err(Refused::Signature), "bit {bit}");
    }
    for other in [&ZIP[1..], &ZIP[..8], b"", b"zip bytes\0"] {
        assert_eq!(key().public().check_app(version("1.2.3"), &digest(other), ZIP_SIG), Err(Refused::Signature));
    }
}

/// Every single flipped bit of the `.sig` file: refused, but for the 16 that v1 takes too, which change how it
/// is written and not what it says.
#[test]
fn a_changed_bit_in_the_sig_file_is_refused() {
    changed_bits_are_refused(11);
}
#[test]
#[ignore = "the same for long: each bit"]
fn each_changed_bit_in_the_sig_file_is_refused() {
    changed_bits_are_refused(1);
}
fn changed_bits_are_refused(one_in: usize) {
    let letters = ZIP_SIG.char_indices().skip(30).take(40).filter(|(_, c)| c.is_ascii_alphabetic());
    let mut harmless: Vec<_> = letters.map(|(at, _)| (at, 5)).collect(); // the CDHash in upper case
    harmless.push((166, 6)); // bits of the last digit that no byte uses
    harmless.push((169, 0)); // another space at the very end
    let mut taken = Vec::new();
    harmless.retain(|(at, bit)| (at * 8 + bit) % one_in == 0);
    for bit in (0..ZIP_SIG.len() * 8).step_by(one_in) {
        let mut sig = ZIP_SIG.as_bytes().to_vec();
        sig[bit / 8] ^= 1 << (bit % 8);
        let Ok(sig) = String::from_utf8(sig) else { continue };
        if let Ok(signed) = check_zip(&sig) {
            assert_eq!(signed, cdhash(), "bit {bit}");
            taken.push((bit / 8, bit % 8));
        }
    }
    assert_eq!(taken, harmless);
}

/// Each case and its answer is v1's.
#[test]
fn reads_sig_files_as_v1_does() {
    let lines: Vec<_> = ZIP_SIG.lines().collect();
    let [head, cd, sig] = lines[..] else { panic!("three lines") };
    let b64 = sig.strip_prefix("signature ").expect("the signature's line");
    let taken = [
        format!("{head}\n{cd}\n{sig}"),
        format!("{ZIP_SIG}\n\n"),
        format!("{head}\r\n{cd}\r\n{sig}\r\n"),
        format!("{head}\n{cd}\n{sig}\r"),
        format!("{head}\ncdhash {}\n{sig}\n", CDHASH.to_uppercase()),
        format!("{head}\n{cd}\nsignature {}\n", b64.trim_end_matches('=')),
        format!("{head}\n{cd}\nsignature {}\n", &b64[..b64.len() - 1]),
        format!("{head}\n{cd}\nsignature   {b64}  \n"),
        format!("{ZIP_SIG}{}", "\n".repeat(4096 - ZIP_SIG.len())),
    ];
    for text in taken {
        assert_eq!(check_zip(&text), Ok(cdhash()), "{text:?}");
    }
    let refused = [
        String::new(),
        format!("\n{ZIP_SIG}"),
        format!("{ZIP_SIG}x\n"),
        format!("{ZIP_SIG} \n"),
        format!("{head}\n\n{cd}\n{sig}\n"),
        format!("{head}\n{sig}\n{cd}\n"),
        format!("{head}\n{cd} \n{sig}\n"),
        format!("{head}\n{cd}\nsignature \n"),
        format!("{head}\n{cd}\nsignature\t{b64}\n"),
        format!("{head}\n{cd}\nsignature {b64}=\n"),
        format!("{head}\ncdhash none\n{sig}\n"),
        ZIP_SIG.replace("v3", "v1"),
        format!("{ZIP_SIG}{}", "\n".repeat(4097 - ZIP_SIG.len())),
    ];
    for text in refused {
        assert_eq!(check_zip(&text), Err(Refused::SigFile), "{text:?}");
    }
}

/// Each case and its answer is v1's (`decode_exact`).
#[test]
fn reads_base64_keys_as_v1_does() {
    let text = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA="; // the bytes 1 to 32
    let seed = |text: &str| text.parse::<PrivateKey>().ok().map(|key| key.secret_text());
    let bare = &text[..43];
    for same in [
        text.to_owned(),
        bare.to_owned(),
        format!("{}B=", &text[..42]),
        format!("{}B", &text[..42]),
        format!("{text}\n"),
        format!("{text}\r\n"),
        format!(" {text}"),
        format!("\u{b}{text}"),
        format!("\u{85}{text}"),
        format!("\u{a0}{text}"),
        format!("{text}\u{3000}"),
    ] {
        assert_eq!(seed(&same).as_deref(), Some(text), "{same:?}");
    }
    for bad in [
        String::new(),
        "PLACEHOLDER-x".to_owned(),
        format!("{}\n{}", &text[..20], &text[20..]),
        format!("{text}="),
        format!("-{}", &text[1..]),
        format!("{}={}", &text[..20], &text[21..]),
        format!("\u{200b}{text}"),
        format!("\u{1c}{text}"),
        "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHw==".to_owned(), // 31 bytes
        "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyB4".to_owned(), // 33
    ] {
        assert_eq!(seed(&bad), None, "{bad:?}");
        assert!(bad.parse::<PublicKey>().is_err(), "{bad:?}");
    }
}

#[test]
fn a_signature_holds_for_one_version_system_and_key() {
    let (ours, other) = (key().public(), PrivateKey::from_seed([8; 32]).public());
    assert_eq!(ours.check_app(version("1.2.4"), &digest(ZIP), ZIP_SIG), Err(Refused::Signature));
    assert_eq!(ours.check_core(version("1.2.4"), Target::LinuxX86_64, &digest(TAR), TAR_SIG), Err(Refused::Signature));
    assert_eq!(ours.check_core(version("1.2.3"), Target::MacosArm64, &digest(TAR), TAR_SIG), Err(Refused::Signature));
    for wrong in [other, PublicKey::of_releases()] {
        assert_eq!(wrong.check_app(version("1.2.3"), &digest(ZIP), ZIP_SIG), Err(Refused::Signature));
        assert_eq!(wrong.check_core(version("1.2.3"), Target::LinuxX86_64, &digest(TAR), TAR_SIG), Err(Refused::Signature));
    }
    // a signature of one kind of file is never one of the other
    assert_eq!(ours.check_app(version("1.2.3"), &digest(TAR), TAR_SIG), Err(Refused::SigFile));
    assert_eq!(ours.check_core(version("1.2.3"), Target::LinuxX86_64, &digest(ZIP), ZIP_SIG), Err(Refused::SigFile));
}

/// Each case is one of v1's (`update_semver`, `valid_version`), without the suffixes that updates never have.
#[test]
fn versions_are_three_plain_numbers() {
    for good in ["0.0.0", "1.2.3", "0.10.0", "999999999.0.1"] {
        assert_eq!(version(good).to_string(), good);
    }
    for bad in ["", "1.2", "1.2.3.4", "01.2.3", "1.2.x", "1..3", "v", "v1.2.3", "1.2.3-", "1.2.3+", "1.2.3-beta.1", "1234567890.0.0", " 1.2.3", "1.2.3 ", "+1.2.3", "1.2.٣"] {
        assert_eq!(bad.parse::<Version>(), Err(BadVersion), "{bad:?}");
    }
    let rising = ["0.1.0", "0.1.1", "0.2.0", "0.9.0", "0.10.0", "1.0.0"].map(version);
    assert!(rising.is_sorted_by(|a, b| a < b), "numbers, not text");
}

#[test]
fn cdhashes_are_40_or_64_hex_digits() {
    assert_eq!(CDHASH.to_uppercase().parse(), Ok(cdhash()));
    assert!("ab".repeat(32).parse::<CdHash>().is_ok());
    for bad in ["", "none", &CDHASH[1..], &"ab".repeat(33), &CDHASH.replace('a', "g"), &format!("{CDHASH} ")] {
        assert_eq!(bad.parse::<CdHash>(), Err(BadCdHash), "{bad:?}");
    }
}

#[test]
fn names_say_version_and_system() {
    let v = version("1.2.3");
    assert_eq!(app_name(v), "deckhand-1.2.3-macos-arm64.zip");
    assert_eq!(core_name(v, Target::LinuxX86_64), "deckhand-core-1.2.3-linux-x86_64.tar.gz");
    assert_eq!(core_name(v, Target::MacosArm64), "deckhand-core-1.2.3-macos-arm64.tar.gz");
    for target in Target::ALL {
        assert_eq!(parse_core_name(&core_name(v, target)), Some((v, target)));
    }
    for bad in [
        "",
        "deckhand-1.2.3-macos-arm64.zip",
        "deckhand-core-1.2.3-linux-riscv64.tar.gz",
        "deckhand-core-1.2.3-linux-x86_64.tar",
        "deckhand-core-1.2-linux-x86_64.tar.gz",
        "deckhand-core-1.2.3-rc.1-linux-x86_64.tar.gz",
        "x/deckhand-core-1.2.3-linux-x86_64.tar.gz",
        "deckhand-core-1.2.3-linux-x86_64.tar.gz.sig",
    ] {
        assert_eq!(parse_core_name(bad), None, "{bad:?}");
    }
}

#[test]
fn this_program_knows_what_it_was_built_for() {
    let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { std::env::consts::ARCH };
    let here = format!("{}-{arch}", std::env::consts::OS);
    assert_eq!(Target::HERE, Target::ALL.into_iter().find(|t| t.to_string() == here));
}

/// Gives a few bytes at a time and is interrupted in between, as a pipe or a slow disk may.
struct Slow<'a>(&'a [u8], bool);

impl Read for Slow<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.1 = !self.1;
        if self.1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = into.len().min(1000);
        self.0.read(&mut into[..n])
    }
}

#[test]
fn a_digest_does_not_depend_on_how_the_file_is_read() {
    let abc = digest(b"abc");
    assert_eq!((abc.size(), abc.sha256()), (3, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    let long: Vec<u8> = (0..200_000u32).map(|n| n as u8).collect();
    assert_eq!(Digest::of(Slow(&long, false)).expect("it can be read"), digest(&long));
    assert_eq!(digest(&long).size(), 200_000);

    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("a bad disk"))
        }
    }
    assert!(Digest::of(Broken).is_err(), "never the digest of the part that could be read");
}
