//! What is signed about a release file, and how release files are called.

use std::fmt;
use std::io::{self, Read};
use std::str::FromStr;

use sha2::{Digest as _, Sha256};

/// A release's version: `X.Y.Z` and nothing else. A build with a suffix is never offered as an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

/// Not `X.Y.Z`: three numbers of at most nine digits, without leading zeros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadVersion;

impl FromStr for Version {
    type Err = BadVersion;

    fn from_str(text: &str) -> Result<Self, BadVersion> {
        let number = |part: Option<&str>| {
            let part = part.filter(|p| matches!(p.len(), 1..=9) && p.bytes().all(|b| b.is_ascii_digit()) && (*p == "0" || !p.starts_with('0')));
            part.and_then(|p| p.parse().ok()).ok_or(BadVersion)
        };
        let mut parts = text.split('.');
        let version = Version { major: number(parts.next())?, minor: number(parts.next())?, patch: number(parts.next())? };
        if parts.next().is_some() { Err(BadVersion) } else { Ok(version) }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// A system and processor that a core is released for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    LinuxX86_64,
    MacosArm64,
    MacosX86_64,
}

impl Target {
    pub const ALL: [Target; 3] = [Target::LinuxX86_64, Target::MacosArm64, Target::MacosX86_64];

    /// What this program was built for; `None` where no core is released for it.
    pub const HERE: Option<Target> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(Target::LinuxX86_64)
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(Target::MacosArm64)
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some(Target::MacosX86_64)
    } else {
        None
    };

    /// The core's program inside the archive's one folder.
    pub fn program(self) -> &'static str {
        match self {
            Target::LinuxX86_64 => "deckhand-core-serve",
            Target::MacosArm64 | Target::MacosX86_64 => "Deckhand Core.app/Contents/MacOS/deckhand-core-serve",
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Target::LinuxX86_64 => "linux-x86_64",
            Target::MacosArm64 => "macos-arm64",
            Target::MacosX86_64 => "macos-x86_64",
        })
    }
}

/// The app's file in a release.
pub fn app_name(version: Version) -> String {
    format!("deckhand-{version}-macos-arm64.zip")
}

/// A core archive's file in a release.
pub fn core_name(version: Version, target: Target) -> String {
    format!("deckhand-core-{version}-{target}.tar.gz")
}

/// How many files and folders a core archive may hold, its top folder included. A real one has about a hundred.
pub(crate) const MAX_ENTRIES: usize = 200_000;
/// How many folders deep it may go below its top folder.
pub(crate) const MAX_DEPTH: usize = 64;

/// The version and target that a core archive's name gives; `None` for any other name.
pub fn parse_core_name(name: &str) -> Option<(Version, Target)> {
    let (version, target) = name.strip_prefix("deckhand-core-")?.strip_suffix(".tar.gz")?.split_once('-')?;
    Some((version.parse().ok()?, Target::ALL.into_iter().find(|t| t.to_string() == target)?))
}

/// An app's CDHash: what macOS's code signature makes of the whole bundle, as `codesign -dvvv` prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CdHash(String);

/// Not a CDHash: 40 or 64 hex digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadCdHash;

impl FromStr for CdHash {
    type Err = BadCdHash;

    fn from_str(text: &str) -> Result<Self, BadCdHash> {
        let good = matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit());
        if good { Ok(CdHash(text.to_ascii_lowercase())) } else { Err(BadCdHash) }
    }
}

impl fmt::Display for CdHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A file's size and SHA-256. Only reading the file makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    size: u64,
    sha256: String,
}

impl Digest {
    /// Reads to the end, in pieces.
    pub fn of(mut file: impl Read) -> io::Result<Digest> {
        let (mut hash, mut size, mut piece) = (Sha256::new(), 0, vec![0; 1 << 16]);
        loop {
            match file.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => {
                    hash.update(&piece[..n]);
                    size += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Digest { size, sha256: hash.finalize().iter().map(|b| format!("{b:02x}")).collect() })
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// Lower-case hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// A kind of release file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asset {
    /// The app's zip. Its CDHash is signed too, so the unpacked app can be checked again right before it is installed.
    App(CdHash),
    /// A core archive. It has no CDHash, on a Mac either: it is checked and unpacked in one go.
    Core(Target),
}

/// What is signed about a release file. Its text is the signed message, byte for byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: Version,
    pub asset: Asset,
    pub digest: Digest,
}

impl fmt::Display for Manifest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, cdhash) = match &self.asset {
            Asset::App(cdhash) => (app_name(self.version), cdhash.0.as_str()),
            Asset::Core(target) => (core_name(self.version, *target), crate::key::NO_CDHASH),
        };
        let Digest { size, sha256 } = &self.digest;
        write!(f, "deckhand update v3\nversion {}\nfile {name}\nsize {size}\nsha256 {sha256}\ncdhash {cdhash}\n", self.version)
    }
}
