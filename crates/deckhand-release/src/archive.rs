//! A signed core archive, checked as a whole before any of it is unpacked.

use std::collections::HashMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use flate2::bufread::GzDecoder;
use tar::EntryType;

use crate::manifest::{MAX_DEPTH, MAX_ENTRIES};
use crate::{Digest, PublicKey, Refused, Target, Version, parse_core_name};

/// The extended headers that may come with an entry. GNU tar's own format, which the Linux archive has, needs none; macOS's
/// tar writes these for a long or accented name and for a time's parts of a second.
const PAX_KEYS: [&[u8]; 2] = [b"path", b"mtime"];

/// A core archive as it came from somewhere, with nothing about it believed yet.
#[derive(Clone, Copy)]
pub struct Offer<'a> {
    /// Its file name in the release.
    pub name: &'a str,
    /// The whole file. It stays in memory from the check to the unpacking, so nobody can change it in between.
    pub bytes: &'a [u8],
    /// The text of its `.sig` file.
    pub sig: &'a str,
}

/// A core archive that passed every check. There is no other way to unpack one.
#[derive(Debug)]
pub struct CoreArchive<'a> {
    bytes: &'a [u8],
    top: &'a str,
    version: Version,
}

impl<'a> CoreArchive<'a> {
    /// Checks name, system, version, signature and everything inside, and writes nothing. `newer_than` is the
    /// version here, or `None` where any will do. `max_unpacked` bounds the archive's size once decompressed.
    pub fn check(offer: Offer<'a>, key: &PublicKey, target: Target, newer_than: Option<Version>, max_unpacked: u64) -> Result<Self, Refused> {
        let (version, its_target) = parse_core_name(offer.name).ok_or(Refused::Name)?;
        if its_target != target {
            return Err(Refused::Target(its_target));
        }
        if newer_than.is_some_and(|here| version <= here) {
            return Err(Refused::NotNewer(version));
        }
        let digest = Digest::of(offer.bytes).expect("memory can be read");
        key.check_core(version, target, &digest, offer.sig)?;

        let top = offer.name.strip_suffix(".tar.gz").expect("the name was parsed");
        let archive = CoreArchive { bytes: offer.bytes, top, version };
        archive.check_contents(target, max_unpacked).map_err(|e| Refused::Contents(e.to_string()))?;
        Ok(archive)
    }

    pub fn version(&self) -> Version {
        self.version
    }

    /// Unpacks it as a new folder in `into`, named like the archive, and returns that folder. After an error
    /// nothing is left. `into` must be a folder that only this user can write to. Nothing is synced to the disk.
    ///
    /// On a Mac the app inside must then still meet Deckhand's code requirement.
    pub fn unpack(&self, into: &Path) -> io::Result<PathBuf> {
        let top = into.join(self.top);
        let folder = |path: &Path| DirBuilder::new().mode(0o755).create(path);
        folder(&top)?; // must be new, so what is removed below is ours
        let unpacked = self.walk(|entry, content| match entry.kind {
            Kind::Folder if entry.path == self.top => Ok(()),
            Kind::Folder => folder(&into.join(entry.path)),
            Kind::File { mode } => {
                let mut file = OpenOptions::new().write(true).create_new(true).mode(mode).open(into.join(entry.path))?;
                io::copy(content, &mut file).map(drop)
            }
        });
        if let Err(e) = unpacked {
            let _ = fs::remove_dir_all(&top); // the first error is the one to tell
            return Err(e);
        }
        Ok(top)
    }

    fn check_contents(&self, target: Target, max_unpacked: u64) -> io::Result<()> {
        // to the end, for gzip's own checksum too: a file cut short before it was signed ends here
        let mut gz = GzDecoder::new(self.bytes);
        let unpacked = io::copy(&mut (&mut gz).take(max_unpacked.saturating_add(1)), &mut io::sink())?;
        if unpacked > max_unpacked {
            return Err(refuse(format!("the archive unpacks to more than {max_unpacked} bytes")));
        }
        if !gz.get_ref().is_empty() {
            return Err(refuse("the archive goes on after its gzip data ends".to_owned()));
        }
        let seen = self.walk(|_, _| Ok(()))?;
        match seen.get(&format!("{}/{}", self.top, target.program())) {
            Some(Kind::File { .. }) => Ok(()),
            _ => Err(refuse(format!("the archive has no {}", target.program()))),
        }
    }

    /// Calls `each` for every entry, in order, once the entry is known to be harmless. Returns them all.
    fn walk(&self, mut each: impl FnMut(Entry, &mut dyn Read) -> io::Result<()>) -> io::Result<HashMap<String, Kind>> {
        let mut seen = HashMap::new();
        let mut archive = tar::Archive::new(GzDecoder::new(self.bytes));
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path_bytes().into_owned();
            let kind = kind_of(&mut entry, &String::from_utf8_lossy(&path))?;
            let path = self.place(path, kind, &seen)?;
            each(Entry { path: &path, kind }, &mut entry)?;
            seen.insert(path, kind);
        }
        // the reader stopped at the first block of zeros. Two or more end a tar, and nothing follows them
        let (mut rest, mut piece, mut zeros) = (archive.into_inner(), [0; 8192], 0);
        let ends_as_a_tar = loop {
            match rest.read(&mut piece)? {
                0 => break zeros > 0 && zeros % 512 == 0,
                n if piece[..n].iter().all(|b| *b == 0) => zeros += n,
                _ => break false,
            }
        };
        if ends_as_a_tar { Ok(seen) } else { Err(refuse("the archive's entries are not followed by whole blocks of zeros, at least two, and nothing else".to_owned())) }
    }

    /// The entry's path, without a folder's last slash. Every folder comes before what is in it and nothing
    /// comes twice, so a path that passes is below the archive's one folder, and nothing is there yet.
    fn place(&self, path: Vec<u8>, kind: Kind, seen: &HashMap<String, Kind>) -> io::Result<String> {
        let mut path = String::from_utf8(path).map_err(|_| refuse("the archive has a name that is not UTF-8".to_owned()))?;
        if matches!(kind, Kind::Folder) && path.ends_with('/') {
            path.pop();
        }
        if path.contains(char::is_control) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return Err(refuse(format!("the archive has a path that is not plain: {path:?}")));
        }
        let placed = match path.rsplit_once('/') {
            None => path == self.top && matches!(kind, Kind::Folder),
            Some((parent, _)) => matches!(seen.get(parent), Some(Kind::Folder)),
        };
        if !placed {
            return Err(refuse(format!("{path:?} in the archive is not in a folder of {}/ listed before it", self.top)));
        }
        if seen.contains_key(&path) {
            return Err(refuse(format!("{path:?} is in the archive twice")));
        }
        if seen.len() >= MAX_ENTRIES {
            return Err(refuse(format!("{path:?} in the archive is one entry more than the {MAX_ENTRIES} allowed")));
        }
        if matches!(kind, Kind::Folder) && path.matches('/').count() > MAX_DEPTH {
            return Err(refuse(format!("{path:?} in the archive is more than {MAX_DEPTH} folders deep")));
        }
        Ok(path)
    }
}

struct Entry<'a> {
    path: &'a str,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Folder,
    File { mode: u32 },
}

/// Plain files and folders, as release archives have them. Whatever else tar can say about an entry is refused, since
/// it would be unpacked as something other than what was packed: a file with holes, say, as its parts in a row.
fn kind_of(entry: &mut tar::Entry<impl Read>, path: &str) -> io::Result<Kind> {
    for extended in entry.pax_extensions()?.into_iter().flatten() {
        let extended = extended?;
        if !PAX_KEYS.contains(&extended.key_bytes()) {
            return Err(refuse(format!("{path:?} in the archive has an extended header {:?}", String::from_utf8_lossy(extended.key_bytes()))));
        }
    }
    if entry.link_name_bytes().is_some() {
        return Err(refuse(format!("{path:?} in the archive is a link")));
    }
    let mode = entry.header().mode()? & 0o7777; // some packers put the file's type above these bits
    let kind = match entry.header().entry_type() {
        EntryType::Directory => Kind::Folder,
        EntryType::Regular => Kind::File { mode: if mode & 0o100 != 0 { 0o755 } else { 0o644 } },
        _ => return Err(refuse(format!("{path:?} in the archive is not a file or folder"))),
    };
    if mode & !0o755 != 0 {
        return Err(refuse(format!("{path:?} in the archive is setuid, or writable by others")));
    }
    Ok(kind)
}

fn refuse(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limit itself, with as much as nobody packs in a test of every day. (`entries_are_bounded` does, for long.)
    #[test]
    fn one_entry_more_than_allowed_is_refused() {
        let archive = CoreArchive { bytes: &[], top: "top", version: "1.2.3".parse().expect("a version") };
        let mut seen: HashMap<_, _> = (2..MAX_ENTRIES).map(|n| (format!("top/{n}"), Kind::File { mode: 0o644 })).collect();
        seen.insert("top".to_owned(), Kind::Folder);
        let mut place = |path: &str, kind| archive.place(path.into(), kind, &seen).map(|path| _ = seen.insert(path, kind)).map_err(|e| e.to_string());
        assert_eq!(place("top/last", Kind::File { mode: 0o644 }), Ok(()));
        for kind in [Kind::Folder, Kind::File { mode: 0o644 }] {
            assert_eq!(place("top/more", kind), Err("\"top/more\" in the archive is one entry more than the 200000 allowed".to_owned()));
        }
    }
}
