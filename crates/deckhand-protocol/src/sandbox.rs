//! What confines a program: a profile that names places ("the project", "the scratch folder"), and what it
//! comes to on this machine, with real paths. Nothing makes a sandbox yet (`docs/plans/rust-core-rewrite.md` §3.12);
//! the types are here so that whoever does needn't change the protocol.
//!
//! A profile with a field, a word or a version that isn't known is refused: read without it, it would confine less
//! than its author meant.

use std::fmt;

use serde::{de::Error as _, ser::SerializeMap};
use sha2::Digest;

use crate::{
    json::{Fields, Object},
    macros::{args, by_fields, choice, names, union},
    text::{GuestPath, HostPath, Sha256},
};

/// More rules than this and nobody can tell any more what one allows.
pub const RULES_MAX: usize = 64;

names! {
    pub enum ProfileVersion { One = "1" }
}
choice! {
    /// In order: a later one allows more.
    pub enum Access { None, Read, Write }
    pub enum Network {
        None,
        /// As the machine has it.
        Host,
    }
}
args! {
    /// What a program may touch. What no rule names, it may not. Of two rules for a file, that of the inner folder
    /// counts.
    pub struct SandboxProfile { version: ProfileVersion, files: Vec<FileRule>, sockets: Vec<SocketPlace>, network: Network }
    /// `guest`: what the program calls it. Without that: as it is called outside.
    pub struct FileRule { place: FilePlace, access: Access ; guest: GuestPath }

    pub struct WholeDisk {}
    pub struct ProjectFolder {}
    pub struct ScratchFolder {}
    pub struct CoreSocket {}
    pub struct AtPath { path: HostPath }
}
union! {
    "kind"
    pub enum FilePlace {
        /// Everything, as far as the user could.
        Disk(WholeDisk) = "disk",
        Project(ProjectFolder) = "project",
        Scratch(ScratchFolder) = "scratch",
        Path(AtPath) = "path",
    }
    "kind"
    /// A Unix socket it may connect to, wherever its files may be read.
    pub enum SocketPlace {
        /// Deckhand's own, so that the `deckhand` command works inside, with the program's own token.
        Core(CoreSocket) = "core",
        Path(AtPath) = "path",
    }
}

/// Where a profile's places are for one program. Links are followed already: a rule for a link would confine
/// something else than what is behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    pub project: HostPath,
    pub scratch: HostPath,
    pub core_socket: HostPath,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadProfile {
    /// `.`, `..` or an empty part.
    Path(HostPath),
    /// Two rules say different things about one folder, or two folders have one name inside.
    Conflict(HostPath),
    TooManyRules,
    /// It wasn't made by `resolve`: not in its order, or with a rule that says nothing.
    NotCanonical,
}
impl fmt::Display for BadProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => write!(f, "{path} isn't a plain path"),
            Self::Conflict(path) => write!(f, "two rules disagree about {path}"),
            Self::TooManyRules => write!(f, "more than {RULES_MAX} rules"),
            Self::NotCanonical => f.write_str("not a resolved profile"),
        }
    }
}
impl std::error::Error for BadProfile {}

/// A profile with real paths, in the one way to write it down: profiles that say the same have the same
/// hash. Whoever starts the program is given this, and the hash says later what confined it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSandbox {
    version: ProfileVersion,
    files: Vec<Mount>,
    sockets: Vec<HostPath>,
    network: Network,
}
args! {
    #[derive(Eq, PartialOrd, Ord)]
    pub struct Mount { host: HostPath, guest: GuestPath, access: Access }
}

/// Whether `inner` is `outer` or lies in it.
fn is_in(inner: &str, outer: &str) -> bool {
    outer == "/" || inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn plain(path: &HostPath) -> Result<(), BadProfile> {
    let path_text = path.as_str();
    let fits = path_text == "/" || path_text[1..].split('/').all(|part| !matches!(part, "" | "." | ".."));
    if fits { Ok(()) } else { Err(BadProfile::Path(path.clone())) }
}

/// The rule that counts for this path: the innermost.
fn rule_for<'a>(files: &'a [Mount], path: &str) -> Option<&'a Mount> {
    files.iter().filter(|mount| is_in(path, mount.host.as_str())).max_by_key(|mount| mount.host.as_str().len())
}

impl SandboxProfile {
    /// Commands that may read everything and write only in the scratch folder, and still reach Deckhand: what
    /// a read-only agent's shell runs in.
    pub fn read_only() -> Self {
        let rule = |place, access| FileRule { place, access, guest: None };
        Self {
            version: ProfileVersion::One,
            files: vec![rule(FilePlace::Disk(WholeDisk {}), Access::Read), rule(FilePlace::Project(ProjectFolder {}), Access::Read), rule(FilePlace::Scratch(ScratchFolder {}), Access::Write)],
            sockets: vec![SocketPlace::Core(CoreSocket {})],
            network: Network::Host,
        }
    }

    pub fn resolve(&self, places: &Places) -> Result<ResolvedSandbox, BadProfile> {
        let mut files = vec![];
        for FileRule { place, access, guest } in &self.files {
            let host = match place {
                FilePlace::Disk(_) => HostPath::new("/").expect("a whole path"),
                FilePlace::Project(_) => places.project.clone(),
                FilePlace::Scratch(_) => places.scratch.clone(),
                FilePlace::Path(at) => at.path.clone(),
            };
            let guest = guest.clone().unwrap_or_else(|| GuestPath::new(host.as_str()).expect("a whole path, too"));
            files.push(Mount { host, guest, access: *access });
        }
        let sockets = self.sockets.iter().map(|place| match place {
            SocketPlace::Core(_) => places.core_socket.clone(),
            SocketPlace::Path(at) => at.path.clone(),
        });
        ResolvedSandbox::new(files, sockets.collect(), self.network)
    }
}

impl ResolvedSandbox {
    fn new(mut files: Vec<Mount>, mut sockets: Vec<HostPath>, network: Network) -> Result<Self, BadProfile> {
        if files.len() + sockets.len() > RULES_MAX {
            return Err(BadProfile::TooManyRules);
        }
        files.iter().map(|mount| &mount.host).chain(&sockets).try_for_each(plain)?;
        files.iter().try_for_each(|mount| plain(&HostPath::new(mount.guest.as_str()).expect("a whole path, too")))?;
        // What isn't there inside isn't called anything there.
        for mount in files.iter_mut().filter(|mount| mount.access == Access::None) {
            mount.guest = GuestPath::new(mount.host.as_str()).expect("a whole path, too");
        }
        files.sort();
        files.dedup();
        for (i, one) in files.iter().enumerate() {
            let one_name = |other: &Mount| other.guest == one.guest && one.access.min(other.access) > Access::None;
            if let Some(other) = files[i + 1..].iter().find(|other| other.host == one.host || one_name(other)) {
                return Err(BadProfile::Conflict(other.host.clone()));
            }
        }
        // A rule that only repeats what the folder around it says is left out. A folder comes before what is in it, so
        // each is held against those that stay.
        let mut kept: Vec<Mount> = vec![];
        for mount in files {
            let as_outside = |mount: &Mount| mount.guest.as_str() == mount.host.as_str();
            let repeats = match rule_for(&kept, mount.host.as_str()) {
                None => mount.access == Access::None,
                Some(outer) => outer.access == mount.access && as_outside(outer) && as_outside(&mount),
            };
            if !repeats {
                kept.push(mount);
            }
        }
        sockets.sort();
        sockets.dedup();
        Ok(Self { version: ProfileVersion::One, files: kept, sockets, network })
    }

    pub fn files(&self) -> &[Mount] {
        &self.files
    }
    pub fn sockets(&self) -> &[HostPath] {
        &self.sockets
    }
    pub fn network(&self) -> Network {
        self.network
    }

    /// What the program may do with this file. Nothing, if the path has a `..` or the like in it.
    ///
    /// Whoever asks has followed every link in the path before, and written it as the disk does: this only compares
    /// texts, and on a Mac `/Tmp/x` is the file `/tmp/x`, too.
    pub fn access(&self, path: &HostPath) -> Access {
        if plain(path).is_err() {
            return Access::None;
        }
        rule_for(&self.files, path.as_str()).map_or(Access::None, |mount| mount.access)
    }

    /// The same for profiles that say the same, on every machine and in every build of this version.
    pub fn hash(&self) -> Sha256 {
        let mut hash = sha2::Sha256::new();
        hash.update(b"deckhand sandbox\0");
        hash.update(serde_json::to_vec(self).expect("it is plain data"));
        Sha256(hash.finalize().into())
    }
}

// (by hand: its fields are nobody else's, so that there is none that `new` didn't make)
impl Object for ResolvedSandbox {
    fn from_fields(mut fields: Fields) -> Result<Self, serde_json::Error> {
        let ProfileVersion::One = fields.needed("version")?;
        let (files, sockets): (Vec<Mount>, Vec<HostPath>) = (fields.needed("files")?, fields.needed("sockets")?);
        let network = fields.needed("network")?;
        fields.no_others(&["version", "files", "sockets", "network"])?;
        let made = Self::new(files.clone(), sockets.clone(), network).map_err(serde_json::Error::custom)?;
        if (&made.files, &made.sockets) == (&files, &sockets) { Ok(made) } else { Err(serde_json::Error::custom(BadProfile::NotCanonical)) }
    }
    fn put_fields<M: SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
        to.serialize_entry("version", &self.version)?;
        to.serialize_entry("files", &self.files)?;
        to.serialize_entry("sockets", &self.sockets)?;
        to.serialize_entry("network", &self.network)
    }
}
by_fields!(ResolvedSandbox);
