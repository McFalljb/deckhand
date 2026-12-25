//! Where each project stands in the list. It only moves rows: nothing on a disk changes, and no session leaves its folder.
//!
//! | A project | stands |
//! |---|---|
//! | that is a repository, a checkout, added by hand, or pinned | at the top |
//! | whose folder is in a folder with two or more shown ones like it, and that folder is no project | in a group named for it |
//! | in the folder of another one that is shown | under that one, the deepest there is |
//!
//! A group stands under a project by the same rule. The home folder and `/` have nothing under them. (v1: `project_tidy.odin`)

use std::collections::BTreeMap;

use crate::model::place::Place;

pub struct Row<'a> {
    pub folder: &'a Place,
    /// It stands at the top, whatever is around it.
    pub top: bool,
    /// It isn't hidden, by the user or by the rules.
    pub shown: bool,
}
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stands<'a> {
    /// Which of the rows it is under.
    pub under: Option<usize>,
    /// The folder of the innermost group that it is in. All of a group are under the same row.
    pub group: Option<&'a str>,
}

/// The system's own folders for what is thrown away. `more`: this user's.
pub fn is_temporary(folder: &Place, more: &[Place]) -> bool {
    const TEMPORARY: [&str; 4] = ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"];
    let is_in = |root: &str| text(folder).strip_prefix(root).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    TEMPORARY.into_iter().any(is_in) || more.iter().any(|root| root.way_to(folder).is_some())
}
fn text(folder: &Place) -> &str {
    folder.path().to_str().expect("a place is text")
}

/// A folder that a row is in, near or far.
struct Folder<'a> {
    is: &'a str,
    /// The one that it is in. The home folder and `/` are passed over: nothing is under them.
    above: Option<usize>,
    /// The one that it is the folder of.
    row: Option<usize>,
    /// How many rows that are shown, and may be in a group, are right in it.
    holds: usize,
}
/// The folder that this one is in. `/` is nobody's: nothing is under it.
fn up(folder: &str) -> Option<&str> {
    folder.rsplit_once('/').map(|(above, _)| above).filter(|above| !above.is_empty())
}
/// Only the folders above the rows, each once: they are few, and the list is made anew for each change.
struct Folders<'a, 'h> {
    home: Option<&'h str>,
    all: Vec<Folder<'a>>,
    by_name: BTreeMap<&'a str, usize>,
}
impl<'a> Folders<'a, '_> {
    fn above(&mut self, folder: &'a str) -> Option<usize> {
        let is = up(folder).and_then(|above| if Some(above) == self.home { up(above) } else { Some(above) })?;
        if let Some(at) = self.by_name.get(is) {
            return Some(*at);
        }
        let above = self.above(is);
        self.all.push(Folder { is, above, row: None, holds: 0 });
        self.by_name.insert(is, self.all.len() - 1);
        Some(self.all.len() - 1)
    }
}

pub fn stands<'a>(rows: &[Row<'a>], home: Option<&Place>) -> Vec<Stands<'a>> {
    let mut folders = Folders { home: home.map(text), all: vec![], by_name: BTreeMap::new() };
    let above: Vec<_> = rows.iter().map(|row| if row.top { None } else { folders.above(text(row.folder)) }).collect();
    let Folders { mut all, by_name, .. } = folders;
    for (n, row) in rows.iter().enumerate() {
        if let Some(at) = by_name.get(text(row.folder)) {
            all[*at].row = Some(n);
        }
    }
    for (row, above) in rows.iter().zip(&above).filter(|(row, _)| row.shown) {
        // (what is right in the home folder isn't right in the one that it was passed over for)
        let is_in = |folder: &Folder<'_>| folder.row.is_none() && Some(folder.is) == up(text(row.folder));
        if let Some(above) = above.filter(|above| is_in(&all[*above])) {
            all[above].holds += 1;
        }
    }
    let stands = |above: Option<usize>| {
        let mut group = None;
        for folder in std::iter::successors(above, |at| all[*at].above).map(|at| &all[at]) {
            if let Some(under) = folder.row.filter(|n| rows[*n].shown) {
                return Stands { under: Some(under), group };
            }
            if group.is_none() && folder.holds > 1 {
                group = Some(folder.is);
            }
        }
        Stands { under: None, group }
    };
    above.into_iter().map(stands).collect()
}
