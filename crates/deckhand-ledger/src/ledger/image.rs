//! What is at a place, by what is in it: the one value by which the ledger knows whether something is still as it was.

use std::collections::BTreeMap;

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Sha256,
};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::{
    engine::io::files::{Files, Found, Inside, Kind, Last, New, NewFolder, Over, Reach, Thing},
    limits::{FOLDER_BYTES_MAX, FOLDER_DEPTH_MAX, FOLDER_ENTRIES_MAX, HASHED_FILE_BYTES_MAX},
    model::place::{Place, Way},
};

/// Whoever wants something changed says with it what they saw there. A change since shows, however small.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Image {
    Nothing,
    /// The SHA-256 of its text.
    File(Sha256),
    /// Of everything in it: names, texts, where links lead, empty folders, and which files can be run.
    Folder(Sha256),
    /// Of where it says that it leads.
    Link(Sha256),
}
impl Image {
    pub fn of_text(text: &[u8]) -> Self {
        Self::File(hash(text))
    }
    /// For whoever is told of one number. Something that isn't there has only zeros, as in v1.
    pub fn hash(self) -> Sha256 {
        match self {
            Self::Nothing => Sha256([0; 32]),
            Self::File(hash) | Self::Folder(hash) | Self::Link(hash) => hash,
        }
    }
    /// Of something that isn't made yet.
    pub fn of_new(new: &New) -> Self {
        match new {
            New::File(file) => Self::of_text(&file.text),
            New::Link(to) => Self::Link(hash(to.told().as_bytes())),
            New::Folder(NewFolder { files, .. }) => {
                let mut all = BTreeMap::new();
                for (way, file) in files {
                    let folders = way.path().ancestors().skip(1).filter_map(Way::new);
                    all.extend(folders.map(|folder| (folder, Held::Folder)));
                    all.insert(way.clone(), Held::File { runs: runs(file.mode), hash: hash(&file.text) });
                }
                Self::Folder(digest(&all))
            }
        }
    }
}

pub(super) fn hash(bytes: &[u8]) -> Sha256 {
    Sha256(sha2::Sha256::digest(bytes).into())
}
/// Whether its owner can run it. (All else of a mode is narrowed by the user's own mask.)
fn runs(mode: u32) -> bool {
    mode & 0o100 != 0
}

/// One thing in a folder.
enum Held {
    Folder,
    File { runs: bool, hash: Sha256 },
    Link(Sha256),
}
fn digest(all: &BTreeMap<Way, Held>) -> Sha256 {
    let mut of = sha2::Sha256::new();
    of.update(b"deckhand-folder-v2\0");
    for (way, held) in all {
        let way = way.path().as_os_str().as_encoded_bytes();
        of.update((way.len() as u64).to_be_bytes());
        of.update(way);
        let (kind, hash) = match held {
            Held::Folder => (0, [0; 32]),
            Held::File { runs, hash } => (1 + u8::from(*runs), hash.0),
            Held::Link(hash) => (3, hash.0),
        };
        of.update([kind]);
        of.update(hash);
    }
    Sha256(of.finalize().into())
}

/// Something at a place, as a worker found it.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// Where that really is.
    pub at: Place,
    pub is: Option<Thing>,
    pub image: Image,
    /// Of a file.
    pub text: Option<Vec<u8>>,
}

/// As `Files::at`. The ledger remembers what files say, so it leaves alone what holds a secret: it doesn't even look.
pub(super) fn at(files: &mut dyn Files, place: &Place, last: Last) -> Result<Found, Refusal> {
    let found = files.at(place, last)?;
    if files.is_secret(place) || files.is_secret(&found.real) { Err(secret(place)) } else { Ok(found) }
}
fn secret(at: &Place) -> Refusal {
    Refusal::new(ErrorCode::CredentialsFile, format!("Deckhand leaves {} alone: it can hold a secret.", at.name()))
}
/// Looks at all of what is at a place. An error if that can't be told: then nobody may take it for gone.
pub fn look(files: &mut dyn Files, place: &Place, last: Last) -> Result<Seen, Refusal> {
    let Found { real: at, is } = at(files, place, last)?;
    let Some(is) = is else { return Ok(Seen { at, is: None, image: Image::Nothing, text: None }) };
    let (image, text) = match is.kind {
        Kind::File => {
            let text = read(files, &at, HASHED_FILE_BYTES_MAX)?;
            (Image::of_text(&text), Some(text))
        }
        Kind::Link => (Image::Link(leads(&is)), None),
        Kind::Folder => folder(files, &at, None)?,
        Kind::Other => return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is neither a file nor a folder.", at.name()))),
    };
    Ok(Seen { at, is: Some(is), image, text })
}
pub(super) fn read(files: &mut dyn Files, at: &Place, most: usize) -> Result<Vec<u8>, Refusal> {
    Ok(files.read(at, most, Over::Refuse)?.bytes)
}
fn leads(is: &Thing) -> Sha256 {
    hash(is.link.as_ref().map_or(&[], |to| to.as_encoded_bytes()))
}
/// Fingerprint a real folder and return the exact bytes hashed for a required regular file in it.
/// A caller deciding whether to remove the folder must not base that decision on a separate read.
pub fn look_folder_with_file(files: &mut dyn Files, at: &Place, name: &str, most: usize) -> Result<(Image, Vec<u8>), Refusal> {
    if files.is_secret(at) {
        return Err(secret(at));
    }
    let (image, text) = folder(files, at, Some((name, most)))?;
    let text = text.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no regular {name} in {}.", at.name())))?;
    Ok((image, text))
}
fn folder(files: &mut dyn Files, at: &Place, capture: Option<(&str, usize)>) -> Result<(Image, Option<Vec<u8>>), Refusal> {
    let list = files.list(at, &Reach { entries: FOLDER_ENTRIES_MAX, depth: FOLDER_DEPTH_MAX, enters: &|_| true })?;
    let too_much = || Refusal::new(ErrorCode::TooLarge, format!("There is more in {} than Deckhand can keep.", at.name()));
    let unread = || Refusal::new(ErrorCode::NotReadable, format!("Something in {} can't be read.", at.name()));
    let whole = |inside: Inside| match inside {
        Inside::All => Ok(()),
        Inside::More | Inside::Passed => Err(too_much()),
        Inside::Unreadable => Err(unread()),
    };
    if capture.is_some() && list.item.at != *at {
        return Err(Refusal::new(ErrorCode::Stale, format!("{} changed while being read.", at.name())));
    }
    whole(list.inside)?;
    let mut captured = None;
    let (mut all, mut bytes) = (BTreeMap::new(), 0);
    for entry in list.entries {
        entry.inside.map_or(Ok(()), whole)?;
        let selected = capture.filter(|(name, _)| entry.way.text() == Some(*name));
        if let Some((name, _)) = selected
            && entry.is.kind != Kind::File
        {
            return Err(Refusal::new(ErrorCode::NotReadable, format!("{name} isn't a regular file.")));
        }
        let held = match entry.is.kind {
            Kind::Folder => Held::Folder,
            Kind::Link => Held::Link(leads(&entry.is)),
            Kind::File => {
                bytes += entry.is.size as usize;
                if bytes > FOLDER_BYTES_MAX {
                    return Err(too_much());
                }
                let file = entry.way.from(at).ok_or_else(unread)?;
                if files.is_secret(&file) {
                    return Err(secret(&file));
                }
                let hash = if let Some((_, most)) = selected {
                    let text = files.read_to_remember(&file, Some(at), most.min(HASHED_FILE_BYTES_MAX))?.bytes;
                    let hash = hash(&text);
                    captured = Some(text);
                    hash
                } else {
                    hash(&read(files, &file, HASHED_FILE_BYTES_MAX)?)
                };
                Held::File { runs: runs(entry.is.mode), hash }
            }
            Kind::Other => return Err(unread()),
        };
        all.insert(entry.way, held);
    }
    Ok((Image::Folder(digest(&all)), captured))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::engine::testing::disk::Disk;

    type Makes<'a> = Vec<&'a dyn Fn(&Disk)>;
    /// No two folders that differ in anything are taken for the same, however their names and texts are cut.
    #[test]
    fn everything_in_a_folder_counts() {
        let image = |makes: &[&dyn Fn(&Disk)]| {
            let disk = Disk::default();
            disk.folder("/w/s");
            makes.iter().for_each(|make| make(&disk));
            look(&mut disk.files(), &Place::new("/w/s").unwrap(), Last::Itself).unwrap().image
        };
        let file = |way: &'static str, text: &'static str| move |disk: &Disk| disk.put(format!("/w/s/{way}"), text);
        let link = |to: &'static str| move |disk: &Disk| disk.link("/w/s/a", to);
        let mode = |mode| move |disk: &Disk| disk.mode("/w/s/a", mode);
        let all: Vec<Makes<'_>> = vec![vec![], vec![&|disk| disk.folder("/w/s/a")], vec![&|disk| disk.folder("/w/s/b")], vec![&|disk| disk.folder("/w/s/a/b")]];
        let (empty, x, b, ab, a_b, nul, run) = (file("a", ""), file("a", "x"), file("b", ""), file("ab", ""), file("a/b", ""), file("a", "\0b\0"), mode(0o755));
        let (to_x, to_y) = (link("x"), link("y"));
        let more: Vec<Makes<'_>> = vec![vec![&empty], vec![&x], vec![&x, &run], vec![&b], vec![&empty, &b], vec![&ab], vec![&a_b], vec![&nul], vec![&to_x], vec![&to_y]];
        let images: Vec<_> = all.iter().chain(&more).map(|makes| image(makes)).collect();
        assert_eq!(images.iter().map(|image| image.hash()).collect::<BTreeSet<_>>().len(), images.len());
        // Which of its permissions it has, but for that one, is nobody's change.
        let private = mode(0o600);
        assert_eq!(image(&[&x, &private]), image(&[&x]));
    }
}
