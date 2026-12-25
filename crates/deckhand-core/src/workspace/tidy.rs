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
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stands {
    /// Which of the rows it is under.
    pub under: Option<usize>,
    /// The folder of the innermost group that it is in.
    pub group: Option<Place>,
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

/// A folder that a row is of, or one above it.
struct Folder<'a> {
    is: &'a str,
    /// The one that it is in. The home folder and `/` are passed over: nothing is under them.
    above: Option<usize>,
    row: Option<usize>,
    /// How many rows that are shown, and may be in a group, are right in it.
    holds: usize,
}
/// Every folder once, so that nobody goes through the names of one again for each row in it: the list is made anew for each change.
#[derive(Default)]
struct Folders<'a> {
    all: Vec<Folder<'a>>,
    by_name: BTreeMap<&'a str, usize>,
}
impl<'a> Folders<'a> {
    fn at(&mut self, is: &'a str, home: Option<&str>) -> usize {
        if let Some(at) = self.by_name.get(is) {
            return *at;
        }
        let up = |folder: &'a str| folder.rsplit_once('/').map(|(above, _)| above).filter(|above| !above.is_empty());
        let above = up(is).and_then(|above| if Some(above) == home { up(above) } else { Some(above) });
        let above = above.map(|above| self.at(above, home));
        self.all.push(Folder { is, above, row: None, holds: 0 });
        self.by_name.insert(is, self.all.len() - 1);
        self.all.len() - 1
    }
}

pub fn stands(rows: &[Row<'_>], home: Option<&Place>) -> Vec<Stands> {
    let mut folders = Folders::default();
    let at: Vec<usize> = rows.iter().map(|row| folders.at(text(row.folder), home.map(text))).collect();
    let mut all = folders.all;
    at.iter().enumerate().for_each(|(n, at)| all[*at].row = Some(n));
    for (row, at) in rows.iter().zip(&at) {
        if let Some(above) = all[*at].above.filter(|above| !row.top && row.shown && all[*above].row.is_none()) {
            all[above].holds += 1;
        }
    }
    let stands = |at: usize| {
        let mut group = None;
        for folder in std::iter::successors(all[at].above, |at| all[*at].above).map(|at| &all[at]) {
            if let Some(under) = folder.row.filter(|n| rows[*n].shown) {
                return Stands { under: Some(under), group };
            }
            if group.is_none() && folder.holds > 1 {
                group = Some(Place::new(folder.is).expect("it is above one"));
            }
        }
        Stands { under: None, group }
    };
    rows.iter().zip(at).map(|(row, at)| if row.top { Stands::default() } else { stands(at) }).collect()
}
