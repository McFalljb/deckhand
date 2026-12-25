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
    TEMPORARY.iter().any(|root| folder.path().starts_with(root)) || more.iter().any(|root| root.way_to(folder).is_some())
}

pub fn stands(rows: &[Row<'_>], home: Option<&Place>) -> Vec<Stands> {
    let is_free = |folder: &Place| folder.folder().is_some() && Some(folder) != home;
    let by_folder: BTreeMap<&Place, usize> = rows.iter().enumerate().map(|(n, row)| (row.folder, n)).collect();
    let mut inside: BTreeMap<Place, usize> = BTreeMap::new();
    for row in rows.iter().filter(|row| !row.top && row.shown) {
        if let Some(folder) = row.folder.folder().filter(|it| is_free(it) && !by_folder.contains_key(it)) {
            *inside.entry(folder).or_default() += 1;
        }
    }
    let above = |folder: &Place| std::iter::successors(folder.folder(), Place::folder).filter(|it| is_free(it));
    let stands = |row: &Row<'_>| {
        let mut group = None;
        for folder in above(row.folder) {
            if let Some(under) = by_folder.get(&folder).copied().filter(|n| rows[*n].shown) {
                return Stands { under: Some(under), group };
            }
            if group.is_none() && inside.get(&folder).is_some_and(|there| *there > 1) {
                group = Some(folder);
            }
        }
        Stands { under: None, group }
    };
    rows.iter().map(|row| if row.top { Stands::default() } else { stands(row) }).collect()
}
