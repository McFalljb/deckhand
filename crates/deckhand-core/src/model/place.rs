//! Where something is on this machine, as the core keeps it. A browser, another machine and a sentence aren't told that
//! by accident: a `Place` can't be printed, and only `views::See`, which knows who reads, makes a path of the protocol
//! from it. The same goes for `Words`, in which somebody else can have named one.

use std::{
    ffi::OsString,
    fmt,
    os::unix::ffi::OsStringExt,
    path::{Component, Path},
    sync::Arc,
};

use deckhand_protocol::text::{BadText, HostPath};
use serde::{Deserialize, Serialize};

/// A whole path, without `.`, `..`, or a slash at its end.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Place(Arc<str>);

impl Place {
    pub fn new(path: &str) -> Result<Self, BadText> {
        HostPath::new(path)?;
        Ok(Self("/".into()).inside(path).expect("nothing is above the root"))
    }
    /// What `path` names in this folder. `None` if it leads out of it, or isn't one.
    pub fn inside(&self, path: &str) -> Option<Self> {
        let mut parts = vec![];
        for part in path.split('/') {
            match part {
                "" | "." => {}
                // (above the root is the root)
                ".." => drop(parts.pop().or((&*self.0 == "/").then_some(""))?),
                part => parts.push(part),
            }
        }
        let root = self.0.trim_end_matches('/');
        let all = parts.iter().fold(String::from(root), |all, part| all + "/" + part);
        let all = if all.is_empty() { "/".into() } else { all };
        HostPath::new(&*all).ok().map(|_| Self(all.into()))
    }
    /// For whoever reads or writes there. Never for a message.
    pub fn path(&self) -> &Path {
        Path::new(&*self.0)
    }
    /// The path from this folder to `other`, or `None` if that isn't in it.
    pub fn way_to<'a>(&self, other: &'a Self) -> Option<&'a str> {
        let rest = other.0.strip_prefix(self.0.trim_end_matches('/'))?;
        if rest.is_empty() { Some("") } else { rest.strip_prefix('/') }
    }
    /// The folder that it is in. The root is in none.
    pub fn folder(&self) -> Option<Self> {
        self.path().parent()?.to_str().map(|folder| Self(folder.into()))
    }
    /// Its last part.
    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }
    pub(crate) fn told(&self) -> HostPath {
        HostPath::new(&*self.0).expect("a whole path")
    }
}
impl TryFrom<String> for Place {
    type Error = BadText;
    fn try_from(path: String) -> Result<Self, BadText> {
        Self::new(&path)
    }
}
impl From<Place> for String {
    fn from(place: Place) -> Self {
        (*place.0).into()
    }
}
/// (its name alone: this ends in logs and in messages about mistakes)
impl AsRef<Path> for Place {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}
impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Place(…/{})", self.name())
    }
}

/// The way from a folder to something in it, as a disk has it: it may not be text, which every [`Place`] is.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "StoredWay", into = "StoredWay")]
pub struct Way(Box<Path>);
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredWay {
    Text(String),
    Bytes(Vec<u8>),
}
impl From<Way> for StoredWay {
    fn from(way: Way) -> Self {
        way.0.into_path_buf().into_os_string().into_string().map_or_else(|way| Self::Bytes(way.into_vec()), Self::Text)
    }
}
impl TryFrom<StoredWay> for Way {
    type Error = &'static str;
    fn try_from(stored: StoredWay) -> Result<Self, Self::Error> {
        let way = match stored {
            StoredWay::Text(way) => way.into(),
            StoredWay::Bytes(way) => OsString::from_vec(way),
        };
        Self::new(way).ok_or("no way to something in a folder")
    }
}
impl AsRef<Path> for Way {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
impl Way {
    /// `None` if it leads out of the folder, or is the folder itself.
    pub fn new(way: impl AsRef<Path>) -> Option<Self> {
        let way = way.as_ref();
        let is_one = way.components().next().is_some() && way.components().all(|part| matches!(part, Component::Normal(_)));
        is_one.then(|| Self(way.into()))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn text(&self) -> Option<&str> {
        self.0.to_str()
    }
    /// What it leads to from this folder.
    pub fn from(&self, folder: &Place) -> Option<Place> {
        folder.inside(self.text()?)
    }
}
/// (its name alone, as for a `Place`)
impl fmt::Debug for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Way(…/{})", self.0.file_name().unwrap_or_default().to_string_lossy())
    }
}

/// What a program, an agent or the system said: a notice's title, a question, an error. There can be paths in it, so it
/// can't be printed either, and only `See` makes a text for somebody from it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Words(Box<str>);
impl Words {
    pub fn new(text: &str) -> Self {
        Self(text.into())
    }
    pub(crate) fn told(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Words({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_one_path_however_it_was_written() {
        let place = |path: &str| Place::new(path).unwrap();
        for same in ["/w/a.md", "/w//a.md", "/w/./a.md/", "/x/../w/a.md", "/../w/a.md"] {
            assert_eq!(place(same).path(), Path::new("/w/a.md"), "{same}");
        }
        assert!(Place::new("w/a.md").is_err() && Place::new("").is_err());
        assert_eq!(place("/").path(), Path::new("/"));
    }

    #[test]
    fn nothing_leads_out_of_a_folder() {
        let folder = Place::new("/w/site").unwrap();
        assert_eq!(folder.inside("src/../a.md").unwrap().path(), Path::new("/w/site/a.md"));
        assert_eq!(folder.inside("").unwrap(), folder);
        assert!(folder.inside("../other/a.md").is_none() && folder.inside("src/../../b").is_none());
        assert!(folder.inside("a\0b").is_none() && folder.inside(&"x".repeat(5000)).is_none(), "no path at all");
        let way = |to: &str| folder.way_to(&Place::new(to).unwrap()).map(String::from);
        assert_eq!((way("/w/site/a/b"), way("/w/site"), way("/w/site-2/a"), way("/w")), (Some("a/b".into()), Some("".into()), None, None));
        assert_eq!(Place::new("/").unwrap().way_to(&folder), Some("w/site"));
        let above: Vec<_> = std::iter::successors(folder.folder(), Place::folder).map(String::from).collect();
        assert_eq!(above, ["/w", "/"]);
    }

    #[test]
    fn it_isnt_printed() {
        assert_eq!(format!("{:?}", Place::new("/home/ada/secret/a.md").unwrap()), "Place(…/a.md)");
        assert_eq!(format!("{:?}", Words::new("/home/ada")), "Words(9 bytes)");
    }
}
