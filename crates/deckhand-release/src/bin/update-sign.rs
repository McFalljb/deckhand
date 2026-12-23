//! Makes the release key and signs release files with it, for scripts/release.sh.
//!
//! - `keygen FILE`: a new key pair. The private key goes into FILE, which must not exist yet; only the public
//!   key is printed.
//! - `pubkey KEYFILE`: the public key of the private one.
//! - `sign [--v3] KEYFILE VERSION FILE CDHASH SIG`: writes SIG, the signature of FILE: the app's zip with its
//!   CDHash, or a core archive with `none`. FILE keeps its release name, which is signed too. `--v3` names the
//!   only format there is.
//! - `verify PUBKEY VERSION FILE SIG`: exit 0 if SIG is good for FILE.
//! - `manifest VERSION FILE CDHASH`: prints what would be signed.
//!
//! Exit: 0 done, 1 refused, 2 wrong use. The private key is read only from KEYFILE, never from the environment,
//! and never printed.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::ExitCode;

use deckhand_release::{Asset, Digest, Manifest, PrivateKey, PublicKey, Refused, SIG_FILE_MAX, Version, app_name, parse_core_name};
use rustix::fs::OFlags;

const USAGE: &str = "usage: update-sign keygen FILE | pubkey KEYFILE | sign [--v3] KEYFILE VERSION FILE CDHASH SIG | verify PUBKEY VERSION FILE SIG | manifest VERSION FILE CDHASH";

/// Far above the 45 bytes of a key.
const KEY_FILE_MAX: u64 = 4096;

fn main() -> ExitCode {
    let Ok(args) = std::env::args_os().skip(1).map(|a| a.into_string()).collect::<Result<Vec<_>, _>>() else {
        eprintln!("update-sign: the arguments must be UTF-8");
        return ExitCode::from(2);
    };
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["keygen", file] => keygen(file),
        ["pubkey", key_file] => private_key(key_file).map(|key| println!("{}", key.public())),
        ["sign", "--v3", key_file, version, file, cdhash, sig] | ["sign", key_file, version, file, cdhash, sig] => sign(key_file, version, file, cdhash, sig),
        ["verify", key, version, file, sig] => verify(key, version, file, sig),
        ["manifest", version, file, cdhash] => manifest(version, file, cdhash).map(|m| print!("{m}")),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("update-sign: {why}");
            ExitCode::FAILURE
        }
    }
}

fn keygen(path: &str) -> Result<(), String> {
    let mut seed = [0; 32];
    File::open("/dev/urandom").and_then(|mut random| random.read_exact(&mut seed)).map_err(|e| format!("no random source: {e}"))?;
    let key = PrivateKey::from_seed(seed);
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|e| format!("cannot create {path}: {e}"))?;
    writeln!(file, "{}", key.secret_text()).and_then(|()| file.sync_all()).map_err(|e| format!("cannot write {path}: {e}"))?;
    println!("private key written to {path} (0600; keep it secret, on this Mac only, with an offline backup)");
    println!("public key (RELEASE_KEY in crates/deckhand-release/src/key.rs): {}", key.public());
    Ok(())
}

fn sign(key_file: &str, version: &str, file: &str, cdhash: &str, sig: &str) -> Result<(), String> {
    let key = private_key(key_file)?;
    let manifest = manifest(version, file, cdhash)?;
    fs::write(sig, key.sign(&manifest)).map_err(|e| format!("cannot write {sig}: {e}"))?;
    println!("update-sign: signed {} (public key {})", base_name(file), key.public());
    Ok(())
}

fn verify(key: &str, version: &str, file: &str, sig: &str) -> Result<(), String> {
    let key: PublicKey = key.parse().map_err(|_| "PUBKEY is not a public key (32 bytes in base64)")?;
    let text = File::open(sig).map_err(|e| format!("cannot read {sig}: {e}")).and_then(|file| read_small(file, sig, SIG_FILE_MAX))?;
    let version = version_of(version)?;
    let checked = match kind_of(file, version)? {
        Kind::App => key.check_app(version, &digest(file)?, &text).map(drop),
        Kind::Core(target) => key.check_core(version, target, &digest(file)?, &text),
    };
    checked.map_err(|why| match why {
        Refused::Signature => "BAD signature".to_owned(),
        _ => format!("{sig} is not a Deckhand .sig file for {}", base_name(file)),
    })?;
    println!("update-sign: signature ok");
    Ok(())
}

fn manifest(version: &str, file: &str, cdhash: &str) -> Result<Manifest, String> {
    let version = version_of(version)?;
    let asset = match kind_of(file, version)? {
        Kind::App => Asset::App(cdhash.parse().map_err(|_| "CDHASH must be the app's CDHash (40 or 64 hex digits, codesign -dvvv)")?),
        Kind::Core(target) if cdhash == "none" => Asset::Core(target),
        Kind::Core(_) => return Err("a core archive is signed with CDHASH none".to_owned()),
    };
    Ok(Manifest { version, asset, digest: digest(file)? })
}

enum Kind {
    App,
    Core(deckhand_release::Target),
}

/// What the file is, by its name, which must be the one it has in the release of this version.
fn kind_of(file: &str, version: Version) -> Result<Kind, String> {
    let name = base_name(file);
    match parse_core_name(name) {
        Some((its_version, target)) if its_version == version => Ok(Kind::Core(target)),
        _ if name == app_name(version) => Ok(Kind::App),
        _ => Err(format!("{file} is not named {} or deckhand-core-{version}-SYSTEM.tar.gz", app_name(version))),
    }
}

fn version_of(text: &str) -> Result<Version, String> {
    text.parse().map_err(|_| "VERSION must be X.Y.Z (releases with a suffix are not offered as updates)".to_owned())
}

fn digest(file: &str) -> Result<Digest, String> {
    File::open(file).and_then(Digest::of).map_err(|e| format!("cannot read {file}: {e}"))
}

fn base_name(file: &str) -> &str {
    Path::new(file).file_name().and_then(OsStr::to_str).unwrap_or(file)
}

/// The whole text, or a refusal once it is longer than `max`: it is never cut off, and never read further.
fn read_small(file: File, path: &str, max: u64) -> Result<String, String> {
    let mut text = String::new();
    file.take(max + 1).read_to_string(&mut text).map_err(|e| format!("cannot read {path}: {e}"))?;
    if text.len() as u64 > max { Err(format!("{path} is longer than {max} bytes")) } else { Ok(text) }
}

/// The key in a file that only its owner can read. The file is opened once, never through a link, and what is
/// checked is the open file. Its folder must not be writable by others, who could swap the file.
fn private_key(path: &str) -> Result<PrivateKey, String> {
    let folder = Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mode = fs::metadata(folder).map_err(|e| format!("cannot read the key file's folder: {e}"))?.mode();
    if mode & 0o022 != 0 {
        return Err(format!("the key file's folder {} is writable by others: chmod 700 it first", folder.display()));
    }
    // NONBLOCK: a pipe in the key's place is refused below instead of waited for
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32;
    let file = OpenOptions::new().read(true).custom_flags(flags).open(path).map_err(|e| format!("cannot open the key file (missing, or a link): {path}: {e}"))?;
    let its = file.metadata().map_err(|e| format!("cannot read the key file: {e}"))?;
    if !its.is_file() {
        return Err(format!("the key file is not a regular file: {path}"));
    }
    if its.uid() != rustix::process::getuid().as_raw() {
        return Err(format!("the key file is not yours: {path}"));
    }
    if its.mode() & 0o077 != 0 {
        return Err(format!("{path} is readable by others: chmod 600 it first"));
    }
    let text = read_small(file, path, KEY_FILE_MAX)?;
    text.parse().map_err(|_| "the private key is not a base64 Ed25519 seed (32 bytes)".to_owned())
}
