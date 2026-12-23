//! `update-sign` from outside: v1's key-file rules (tests/scripts/release-checks.sh) and what it signs.

use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

const SEED: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc="; // [7; 32], as in sign.rs
const PUBLIC: &str = "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";
const CDHASH: &str = "ad1589027963480d4c7730b61be475f05cfd1fbc";
const ZIP: &str = "deckhand-1.2.3-macos-arm64.zip";
const LINUX: &str = "deckhand-core-1.2.3-linux-x86_64.tar.gz";
const MAC: &str = "deckhand-core-1.2.3-macos-arm64.tar.gz";

struct Desk(TempDir);

impl Desk {
    /// A private folder with a key and release files in it.
    fn new() -> Desk {
        let desk = Desk(tempfile::tempdir().expect("a folder"));
        desk.mode(".", 0o700);
        for (name, text) in [("key", format!("{SEED}\n").as_str()), (ZIP, "zip bytes"), (LINUX, "tar bytes"), (MAC, "mac bytes")] {
            fs::write(desk.path(name), text).expect("a file");
        }
        desk.mode("key", 0o600);
        desk
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn mode(&self, name: &str, mode: u32) {
        fs::set_permissions(self.path(name), Permissions::from_mode(mode)).expect("the mode is set");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).expect("a file")
    }

    /// Runs `update-sign` in the folder: its exit code, and everything it said.
    fn run(&self, args: &[&str]) -> (i32, String) {
        run_in(self.0.path(), args)
    }

    fn refuses(&self, args: &[&str], why: &str) {
        let (code, said) = self.run(args);
        assert!(code == 1 && said.contains(why), "{args:?}: {code}: {said}");
        assert!(!said.contains(&SEED[..20]), "it shows the key: {said}");
    }
}

fn run_in(folder: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_update-sign")).args(args).current_dir(folder).env_clear().output().expect("it runs");
    (out.status.code().expect("it ends by itself"), String::from_utf8([out.stdout, out.stderr].concat()).expect("UTF-8"))
}

#[test]
fn signs_and_verifies() {
    let desk = Desk::new();
    for (sign, file, cdhash) in [(&["sign"][..], ZIP, CDHASH), (&["sign", "--v3"], ZIP, &CDHASH.to_uppercase()), (&["sign"], LINUX, "none"), (&["sign", "--v3"], MAC, "none")] {
        let (code, said) = desk.run(&[sign, &["key", "1.2.3", file, cdhash, "sig"]].concat());
        assert_eq!((code, said), (0, format!("update-sign: signed {file} (public key {PUBLIC})\n")));
        assert!(desk.read("sig").starts_with(&format!("deckhand-update-sig v3\ncdhash {}\nsignature ", cdhash.to_lowercase())));
        let path = desk.path(file);
        assert_eq!(desk.run(&["verify", PUBLIC, "1.2.3", path.to_str().expect("UTF-8"), "sig"]), (0, "update-sign: signature ok\n".to_owned()));
        // the file changes
        let before = desk.read(file);
        fs::write(&path, "other").expect("a file");
        desk.refuses(&["verify", PUBLIC, "1.2.3", file, "sig"], "BAD signature");
        fs::write(&path, before).expect("a file");
    }
    // the last .sig is the Mac core's. Up to the limit, more newlines change nothing
    let sig = desk.read("sig");
    fs::write(desk.path("sig"), format!("{sig}{}", "\n".repeat(4096 - sig.len()))).expect("a file");
    assert_eq!(desk.run(&["verify", PUBLIC, "1.2.3", MAC, "sig"]).0, 0);
    fs::write(desk.path("sig"), format!("{sig}{}", "\n".repeat(4097 - sig.len()))).expect("a file");
    desk.refuses(&["verify", PUBLIC, "1.2.3", MAC, "sig"], "longer than 4096 bytes");
    fs::write(desk.path("sig"), sig).expect("a file");
    desk.refuses(&["verify", PUBLIC, "1.2.3", LINUX, "sig"], "BAD signature");
    desk.refuses(&["verify", PUBLIC, "1.2.3", ZIP, "sig"], "not a Deckhand .sig file for");
    desk.refuses(&["verify", PUBLIC, "1.2.4", MAC, "sig"], "is not named");
    desk.refuses(&["verify", PUBLIC, "1.2.3", MAC, "none"], "cannot read");
    desk.refuses(&["verify", "PLACEHOLDER", "1.2.3", MAC, "sig"], "not a public key");
    desk.refuses(&["verify", "GOA6mGP9F5n69SiaRuF4Chbhi7Rm0oPUVLIYSk0mCik=", "1.2.3", MAC, "sig"], "BAD signature");
}

#[test]
fn prints_the_manifest() {
    let (code, said) = Desk::new().run(&["manifest", "1.2.3", ZIP, CDHASH]);
    let sha256 = "5b7a2754b389130e138d57ba83f1eae7f05a41c66becacfa2dd2060143ae66db"; // of "zip bytes"
    assert_eq!((code, said), (0, format!("deckhand update v3\nversion 1.2.3\nfile {ZIP}\nsize 9\nsha256 {sha256}\ncdhash {CDHASH}\n")));
}

#[test]
fn signs_only_release_files_under_their_names() {
    let desk = Desk::new();
    fs::write(desk.path("app.zip"), "zip bytes").expect("a file");
    fs::remove_file(desk.path(MAC)).expect("it was there");
    for (version, file, cdhash, why) in [
        ("1.2.3-rc.1", ZIP, CDHASH, "VERSION must be X.Y.Z"),
        ("v1.2.3", ZIP, CDHASH, "VERSION must be X.Y.Z"),
        ("1.2.4", ZIP, CDHASH, "is not named deckhand-1.2.4-macos-arm64.zip"),
        ("1.2.4", LINUX, "none", "is not named"),
        ("1.2.3", "app.zip", CDHASH, "is not named"),
        ("1.2.3", ZIP, "none", "CDHASH must be the app's"),
        ("1.2.3", ZIP, "ad15", "CDHASH must be the app's"),
        ("1.2.3", LINUX, CDHASH, "with CDHASH none"),
        ("1.2.3", MAC, "none", "cannot read"),
    ] {
        desk.refuses(&["sign", "key", version, file, cdhash, "sig"], why);
        desk.refuses(&["manifest", version, file, cdhash], why);
    }
    assert!(!desk.path("sig").exists(), "a refusal writes nothing");
    desk.refuses(&["sign", "key", "1.2.3", ZIP, CDHASH, "none/sig"], "cannot write");
}

#[test]
fn a_new_key_is_private_and_never_replaces_one() {
    let desk = Desk::new();
    let (code, said) = desk.run(&["keygen", "new"]);
    let secret = desk.read("new");
    assert_eq!((code, fs::metadata(desk.path("new")).expect("the key").mode() & 0o777), (0, 0o600));
    assert!(!said.contains(secret.trim()), "only the public key is shown");
    let (code, public) = desk.run(&["pubkey", "new"]);
    assert!(code == 0 && said.contains(public.trim()), "{said}");

    desk.refuses(&["keygen", "new"], "cannot create new");
    assert_eq!(desk.read("new"), secret);
    assert_eq!(desk.run(&["keygen", "newer"]).0, 0);
    assert_ne!(desk.read("newer"), secret, "every key is another");
}

#[test]
fn the_key_file_must_be_the_users_alone() {
    let desk = Desk::new();
    let good = |desk: &Desk| assert_eq!(desk.run(&["pubkey", "key"]), (0, format!("{PUBLIC}\n")));
    good(&desk);
    for mode in [0o640, 0o620, 0o610, 0o604, 0o602, 0o601] {
        desk.mode("key", mode);
        desk.refuses(&["pubkey", "key"], "chmod 600 it first");
        desk.refuses(&["sign", "key", "1.2.3", ZIP, CDHASH, "sig"], "chmod 600 it first");
    }
    desk.mode("key", 0o400);
    good(&desk);
    for mode in [0o770, 0o707, 0o1777] {
        desk.mode(".", mode);
        desk.refuses(&["pubkey", "key"], "is writable by others");
        desk.refuses(&["pubkey", desk.path("key").to_str().expect("UTF-8")], "is writable by others");
    }
    desk.mode(".", 0o755);
    good(&desk);

    symlink("key", desk.path("link")).expect("a link");
    desk.refuses(&["pubkey", "link"], "missing, or a link");
    desk.refuses(&["pubkey", "none"], "missing, or a link");
    desk.refuses(&["pubkey", "none/key"], "cannot read the key file's folder");
    fs::create_dir(desk.path("folder")).expect("a folder");
    desk.refuses(&["pubkey", "folder"], "not a regular file");
    assert!(Command::new("mkfifo").args(["-m", "600"]).arg(desk.path("pipe")).status().expect("mkfifo runs").success());
    desk.refuses(&["pubkey", "pipe"], "not a regular file");

    desk.mode("key", 0o600);
    // a good key, then only spaces: up to the limit it is one, and one more is not cut off but refused
    fs::write(desk.path("key"), format!("{SEED:4096}")).expect("a file");
    good(&desk);
    fs::write(desk.path("key"), format!("{SEED:4097}")).expect("a file");
    desk.refuses(&["pubkey", "key"], "longer than 4096 bytes");
    for text in ["", "\n", "c2hvcnQ=", &"A".repeat(4096)] {
        fs::write(desk.path("key"), text).expect("a file");
        desk.refuses(&["pubkey", "key"], "not a base64 Ed25519 seed");
    }
}

#[test]
fn somebody_elses_file_is_no_key() {
    let desk = Desk::new();
    assert_ne!(fs::metadata(desk.path("key")).expect("the key").uid(), 0, "don't run the tests as root");
    desk.refuses(&["pubkey", "/etc/passwd"], "is not yours");
}

#[test]
fn wrong_use_is_said() {
    let desk = Desk::new();
    let long = ["sign", "--v2", "key", "1.2.3", ZIP, CDHASH, "sig"];
    for args in [&[][..], &["help"], &["keygen"], &["pubkey"], &["pubkey", "key", "x"], &["sign", "key"], &["verify", PUBLIC], &["manifest", "1.2.3", ZIP], &long] {
        let (code, said) = desk.run(args);
        assert!(code == 2 && said.starts_with("usage: update-sign "), "{args:?}: {code}: {said}");
    }
    assert!(!desk.path("sig").exists());
}
