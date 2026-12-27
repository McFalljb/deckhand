//! Two people look at one tree, each at their own, while its folders go, come back and become links, and what workers saw comes in any
//! order. Once all is quiet, each sees what is there now, and only what is for them.
//!
//! The judge knows nothing of listings, hints and jobs: it reads the made-up disk itself.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    command::files::{FileSearch, FileTreeExpand, FileTreeFilter},
    text::Text,
};
use proptest::{collection::vec, prelude::*, test_runner::TestRunner};

use super::{
    looks::{Looked, comes, runs},
    trees::{a_window, rows, view},
    *,
};
use crate::engine::{
    Event,
    io::{Where, files::Kind},
};
use crate::workspace::Workspace;

const SITE: &str = "/w/site";
const FOLDERS: [&str; 4] = ["a", "a/b", "c", "c/d"];
/// `true`: the window. The other one is the browser.
type Who = bool;

#[derive(Debug, Clone, Copy)]
enum Does {
    Opens(Who, usize),
    Closes(Who, usize),
    /// What is there gets another name, somewhere else.
    GoesAway(usize),
    ComesBack(usize),
    /// A link to a folder outside is there, if nothing is.
    Links(usize),
    /// A file comes, or goes.
    File(usize),
    Filters(Who, bool),
    Searches(Who, bool),
    /// This client goes, or comes.
    Client(Who),
    /// What changed so far is told, or that nobody knows.
    Hint,
    Lost,
    Runs(usize),
    Comes(usize),
}
fn a_step() -> impl Strategy<Value = Does> {
    let (who, n) = (any::<bool>, || 0..FOLDERS.len());
    prop_oneof![
        6 => (who(), n()).prop_map(|(who, n)| Does::Opens(who, n)),
        2 => (who(), n()).prop_map(|(who, n)| Does::Closes(who, n)),
        4 => n().prop_map(Does::GoesAway),
        3 => n().prop_map(Does::ComesBack),
        4 => n().prop_map(Does::Links),
        3 => n().prop_map(Does::File),
        2 => (who(), any::<bool>()).prop_map(|(who, is)| Does::Filters(who, is)),
        1 => (who(), any::<bool>()).prop_map(|(who, is)| Does::Searches(who, is)),
        1 => who().prop_map(Does::Client),
        4 => Just(Does::Hint),
        1 => Just(Does::Lost),
        6 => (0..8_usize).prop_map(Does::Runs),
        6 => (0..8_usize).prop_map(Does::Comes),
    ]
}
/// Which very folder each watched name is.
type Named = BTreeMap<Place, Option<(std::path::PathBuf, crate::engine::io::files::Id)>>;

struct World {
    desk: Desk,
    disk: Disk,
    clients: [Option<Someone>; 2],
    /// What each has open, and whether they filter and search.
    open: [BTreeSet<&'static str>; 2],
    asks: [[bool; 2]; 2],
    looked: Looked,
    named: Named,
    hints: BTreeSet<Place>,
}
impl World {
    fn new() -> Self {
        let mut desk = Desk::new();
        let disk = files(&desk);
        for folder in FOLDERS {
            disk.put(format!("{SITE}/{folder}/one"), "needle");
            disk.put(format!("/w/out/{folder}/outside"), "needle");
        }
        let window = a_window(&mut desk, SITE);
        let mut it = Self { desk, disk, clients: [None, Some(window)], open: Default::default(), asks: Default::default(), looked: vec![], named: Named::new(), hints: BTreeSet::new() };
        it.does(Does::Client(false));
        it
    }
    fn names(&self) -> Named {
        let is = |at: &Place| Some((self.disk.real(at)?, self.disk.thing(self.disk.real(at)?)?.id));
        self.desk.there.0.borrow().watched.iter().map(|at| (at.clone(), is(at))).collect()
    }
    /// As the watch hears it: something changed right in this folder, and each name can be another folder now.
    fn changes(&mut self, at: &str, change: impl FnOnce(&Disk)) {
        let folder = self.disk.real(place(at).folder().unwrap());
        change(&self.disk);
        let there = self.named.iter().filter(|(_, is)| is.as_ref().is_some_and(|(real, _)| Some(real) == folder.as_ref()));
        self.hints.extend(there.map(|(at, _)| at.clone()));
    }
    /// The same for a name that somebody shows only since now.
    fn hears(&mut self) {
        let now = self.names();
        self.hints.extend(now.iter().filter(|(at, is)| self.named.get(*at) != Some(is)).map(|(at, _)| at.clone()));
        self.named = now;
    }
    fn does(&mut self, step: Does) {
        let at = |n: usize| format!("{SITE}/{}", FOLDERS[n]);
        let away = |n: usize| format!("/w/away/{n}");
        match step {
            Does::Opens(who, n) | Does::Closes(who, n) => {
                let expanded = matches!(step, Does::Opens(..));
                let Some(client) = &mut self.clients[usize::from(who)] else { return };
                let root = if who { SITE.into() } else { view(&mut self.desk, client).root.to_string() };
                let path = arg(&format!("{root}/{}", FOLDERS[n]));
                if does(&mut self.desk, client, FileTreeExpand { path, expanded }).is_ok() {
                    let open = &mut self.open[usize::from(who)];
                    if expanded {
                        open.insert(FOLDERS[n])
                    } else {
                        open.remove(FOLDERS[n])
                    };
                }
            }
            Does::GoesAway(n) if self.is_ours(n) && self.disk.thing(at(n)).is_some() && self.disk.thing(away(n)).is_none() => {
                self.disk.folder("/w/away");
                self.changes(&at(n), |disk| disk.rename(at(n), away(n)));
            }
            Does::ComesBack(n) if self.can_be_there(n) && self.disk.thing(away(n)).is_some() => self.changes(&at(n), |disk| disk.rename(away(n), at(n))),
            Does::Links(n) if self.can_be_there(n) => self.changes(&at(n), |disk| disk.link(at(n), format!("/w/out/{}", FOLDERS[n]))),
            Does::File(n) if self.disk.real(at(n)).is_some() => {
                let file = format!("{}/two", at(n));
                self.changes(&file, |disk| if disk.thing(&file).is_some() { disk.delete(&file) } else { disk.put(&file, "needle") });
            }
            Does::GoesAway(_) | Does::ComesBack(_) | Does::Links(_) | Does::File(_) => {}
            Does::Filters(who, is) | Does::Searches(who, is) => {
                let Some(client) = &mut self.clients[usize::from(who)] else { return };
                let text = if is { "o" } else { "" };
                let is_filter = matches!(step, Does::Filters(..));
                if is_filter {
                    does(&mut self.desk, client, FileTreeFilter { text: Line::new(text).unwrap() }).unwrap();
                } else {
                    does(&mut self.desk, client, FileSearch { text: Text::new(text).unwrap() }).unwrap();
                }
                self.asks[usize::from(who)][usize::from(is_filter)] = is;
            }
            Does::Client(who) => {
                if let Some(client) = self.clients[usize::from(who)].take() {
                    self.desk.hangs_up(&client);
                    self.asks[usize::from(who)] = [false; 2];
                } else {
                    let mut client = if who { self.desk.window() } else { self.desk.browser() };
                    self.desk.watch(&mut client, &[ViewName::FileTree]);
                    self.clients[usize::from(who)] = Some(client);
                }
            }
            Does::Hint => {
                let hints = std::mem::take(&mut self.hints);
                if !hints.is_empty() {
                    self.desk.turn(Event::OnDisk(Where::In(hints)));
                }
            }
            Does::Lost => {
                self.hints.clear();
                self.desk.turn(Event::OnDisk(Where::Anywhere));
            }
            Does::Runs(which) => runs(&self.desk, &self.disk, &mut self.looked, which),
            Does::Comes(which) => comes(&mut self.desk, &mut self.looked, which),
        }
        self.hears();
    }
    fn can_be_there(&self, n: usize) -> bool {
        let at = place(&format!("{SITE}/{}", FOLDERS[n]));
        self.is_ours(n) && self.disk.thing(&at).is_none()
    }
    /// (nobody hears of what comes and goes behind a link that leads nowhere)
    fn is_ours(&self, n: usize) -> bool {
        let folder = place(&format!("{SITE}/{}", FOLDERS[n])).folder().unwrap();
        self.disk.real(&folder).as_deref() == Some(folder.path())
    }
    fn is_busy(&self) -> bool {
        !(self.looked.is_empty() && self.hints.is_empty() && self.desk.there.0.borrow().jobs.is_empty())
    }
    /// The rows that somebody sees, as `trees::rows` writes them.
    fn there(&self, who: Who, folder: &str, way: &str, depth: usize) -> Vec<String> {
        let real = self.disk.real(folder).unwrap();
        let mut its: Vec<_> = self.disk.all().into_iter().filter(|(at, ..)| at.parent() == Some(&real)).map(|(at, is, _)| (at.file_name().unwrap().to_str().unwrap().to_owned(), is.kind)).collect();
        its.sort_by_key(|(name, kind)| (*kind == Kind::File, name.clone()));
        let row = |(name, kind): (String, Kind)| {
            let (at, way) = (format!("{folder}/{name}"), format!("{way}{name}"));
            let goes_on = kind != Kind::File && self.open[usize::from(who)].contains(&*way) && (who || self.disk.real(&at).unwrap() == std::path::Path::new(&at));
            let row = format!("{}{name}{}", "  ".repeat(depth), if goes_on { "/" } else { "" });
            [vec![row], if goes_on { self.there(who, &at, &format!("{way}/"), depth + 1) } else { vec![] }].concat()
        };
        its.into_iter().flat_map(row).collect()
    }
    /// The files that are found, whoever looks: nothing behind a link.
    fn found(&self) -> BTreeSet<String> {
        let all = self.disk.all().into_iter().filter(|(_, is, _)| is.kind == Kind::File);
        all.filter_map(|(at, ..)| Some(at.strip_prefix(SITE).ok()?.to_str().unwrap().to_owned())).collect()
    }
    fn check(&mut self) {
        while self.is_busy() {
            self.does(Does::Hint);
            self.does(Does::Runs(0));
            self.does(Does::Comes(0));
        }
        for who in [false, true] {
            let Some(mut client) = self.clients[usize::from(who)].take() else { continue };
            let [searches, filters] = self.asks[usize::from(who)];
            // (files in a folder that nobody shows come and go unheard: so the filter is asked anew)
            if filters {
                let seen = view(&mut self.desk, &mut client);
                assert!(!seen.tree.loading && seen.tree.rows.iter().all(|row| !row.name.contains("outside")), "{who}");
                self.desk.does(|cx| super::super::find::again(cx, |_| true));
                while !self.desk.there.0.borrow().jobs.is_empty() {
                    runs(&self.desk, &self.disk, &mut self.looked, 0);
                    comes(&mut self.desk, &mut self.looked, 0);
                }
                let names: Vec<_> = view(&mut self.desk, &mut client).tree.rows.into_iter().map(|row| row.name).collect();
                let links = names.iter().filter(|name| self.disk.thing(format!("{SITE}/{name}")).is_some_and(|it| it.kind == Kind::Link)).count();
                assert_eq!(names.iter().cloned().collect::<BTreeSet<_>>().intersection(&self.found()).count(), names.len() - links, "{who}");
                assert_eq!(names.len() - links, self.found().len(), "{who}");
            } else {
                assert_eq!(rows(&mut self.desk, &mut client), self.there(who, SITE, "", 0), "{who}");
            }
            let seen = view(&mut self.desk, &mut client);
            assert!(!seen.tree.loading);
            assert_eq!((seen.search.is_some(), seen.search.is_some_and(|it| it.loading)), (searches, false), "{who}");
            assert!(who || !seen.expanded.iter().any(|path| self.is_away(&seen.root, path)), "nobody else is told of what is behind a link");
            self.clients[usize::from(who)] = Some(client);
        }
        assert!(super::super::tree::next(&self.desk.model()[Workspace]).is_none(), "nothing waits that nobody brings");
    }
    fn is_away(&self, root: &FileArg, path: &FileArg) -> bool {
        let at = path.as_str().replacen(root.as_str(), SITE, 1);
        self.disk.real(&at) != Some(at.into())
    }
}

#[test]
fn whatever_happens_each_sees_in_the_end_what_is_there_for_them() {
    in_the_end(40);
}
#[test]
#[ignore = "the same for long: many more of them"]
fn whatever_happens_each_sees_in_the_end_what_is_there_for_long() {
    in_the_end(1_500);
}
fn in_the_end(cases: u32) {
    let mut runner = TestRunner::new(ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() });
    runner
        .run(&vec(vec(a_step(), 1..25), 1..4), |parts| {
            let mut world = World::new();
            for part in parts {
                part.into_iter().for_each(|step| world.does(step));
                world.check();
            }
            Ok(())
        })
        .unwrap();
}
