//! What is within reach: which file or folder somebody gets at, and for what. No other domain has an opinion of its own.
//!
//! **It is asked twice.** [`reach`] goes by the path alone, as it is written, over the real folders that somebody works in: so
//! `about` can ask it, and a view. Then [`Bounds`] goes to the worker, which looks where that path really leads. What leads to another
//! place than it says isn't done.
//!
//! Which places count for whom and for what is one table, [`places`]. The lines are v1's, in `src/core/` of 0.32.3.

use deckhand_protocol::{
    caller::{AgentRole, Caller},
    error::{ErrorCode, Refusal},
    id::{DeviceId, ProjectId},
    policy::Reach,
};

use super::{Held, Workspace, git};
use crate::{
    engine::io::files::{Files, Found, Kind, Last, SignIn},
    model::{Model, place::Place},
    policy,
};

/// What somebody wants to do with a file or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// To see that it is there: in a list, a tree, what was found, and in git's changes.
    List,
    /// To read it as a document.
    Read,
    /// To change a document's text, and to save it.
    Write,
    /// To keep a document's unsaved text in the crash journal.
    Journal,
    /// To make, move, rename or delete it, or to copy something there.
    Change,
    /// To show it in the system's own file manager.
    Reveal,
    /// To copy it from here into a project.
    TakeIn,
}
impl For {
    #[cfg(test)]
    pub const ALL: [Self; 7] = [Self::List, Self::Read, Self::Write, Self::Journal, Self::Change, Self::Reveal, Self::TakeIn];
    /// Whether a link at the end is meant itself: it is what gets another name, or goes into the Trash.
    fn last(self) -> Last {
        if matches!(self, Self::Change | Self::TakeIn) { Last::Itself } else { Last::Followed }
    }
    /// Whether it tells or keeps what a file says.
    fn is_about_text(self) -> bool {
        matches!(self, Self::Read | Self::Write | Self::Journal)
    }
}

/// Places that count together. Each is a bit of [`places`].
type Places = u8;
/// The folders of projects and of open sessions, and the checkout that somebody's Files tree shows instead.
const WORK: Places = 1;
/// The other checkouts of a project's repository, as the last list has them.
const LISTED: Places = 2;
/// The main folder that the user has chosen.
const MAIN: Places = 4;
/// Atlas's folder.
const ATLAS: Places = 8;
/// A folder that was opened by itself.
const ALONE: Places = 16;
/// Whatever is in none of these.
const ELSE: Places = 32;

const HERE: Places = WORK | MAIN | ATLAS | ALONE;
const ALL: Places = HERE | LISTED | ELSE;

/// Where each may do what. Each line is a caller, and each of its cells has the line of v1 that says it.
#[rustfmt::skip]
fn places(who: &Caller, what: For) -> Places {
    use Caller as C;
    match (who, what) {
        // fs_read:28 (fs_check_read) over fs_model:228 (fs_roots_for)
        (C::UserHere {}, For::List) => HERE | LISTED,
        // doc_service:1231: the user opens and saves whatever they name. (A sign-in is refused where it is read)
        (C::UserHere {}, For::Read | For::Write | For::Journal) => ALL,
        // fs_model:379 (fs_check_write), files_batch_test:356
        (C::UserHere {}, For::Change) => HERE,
        // fs_model:1309 (fs_reveal_path, wt_known_checkout)
        (C::UserHere {}, For::Reveal) => HERE | LISTED,
        // fs_copy:113 (fs_copy_outside_source): dropped on the tree
        (C::UserHere {}, For::TakeIn) => HERE | ELSE,

        // fs_read:28 with allow_home_read, fs_model:240
        (C::UserInBrowser { .. }, For::List) => WORK | LISTED | MAIN | ATLAS,
        // doc_service:1234
        (C::UserInBrowser { .. }, For::Read) => WORK | LISTED | MAIN | ATLAS,
        // fs_read:20 (writes keep fs_check), fs_model:240 (only a main folder that was chosen)
        (C::UserInBrowser { .. }, For::Write | For::Journal | For::Change | For::TakeIn) => WORK | MAIN,
        // fs_model:1309, without allow_home_read
        (C::UserInBrowser { .. }, For::Reveal) => WORK | LISTED | MAIN,

        // fs_read:28 (every caller but a Pi tab's bridge), fs_model:226 (never the main folder)
        (C::UserElsewhere { .. } | C::Script {} | C::Plugin { .. }, For::List) => WORK | LISTED,
        // doc_service:1235, fs_model:379, fs_copy:86
        (C::UserElsewhere { .. } | C::Script {} | C::Plugin { .. }, For::Read | For::Write | For::Journal | For::Change | For::TakeIn) => WORK,
        // fs_model:1311
        (C::UserElsewhere { .. } | C::Script {} | C::Plugin { .. }, For::Reveal) => WORK | LISTED,

        // fs_read:15 (a Pi tab's bridge gets no other checkout), doc_service:1235, fs_model:379. How far an agent gets among the
        // projects is the policy's, by `Reached::at` (v1: fs_model:414, only its own)
        (C::Agent { .. }, _) => WORK,

        // (what the core does itself, it decides itself)
        (C::Core {}, _) => ALL,
        // window_sock: none of them has a command about files
        (C::Sandboxed { .. } | C::App { .. } | C::TabHost { .. }, _) => 0,
    }
}

/// A file or a folder that somebody may get at.
#[derive(Debug, Clone, PartialEq)]
pub struct Reached {
    /// How far from them it is, for the policy.
    pub at: Reach,
    /// Nobody changes it here: it is Deckhand's own, or a harness's.
    pub readonly: bool,
    /// The folder that it is in, of those that somebody works in: the deepest. `None`: it is in none, and they get at it anyway.
    pub root: Option<Root>,
}
/// A folder in which somebody works.
#[derive(Debug, Clone, PartialEq)]
pub struct Root {
    pub folder: Place,
    pub project: Option<ProjectId>,
    is: Places,
    /// Of another checkout: its repository. The worker looks whether it still is one.
    checkout_of: Option<Place>,
}

/// Whose choices of a checkout and a project count: a browser has its own, and everybody else sees those of this machine's window.
pub fn viewer(who: &Caller) -> Option<DeviceId> {
    if let Caller::UserInBrowser { device } = who { Some(device.clone()) } else { None }
}
fn is_here(who: &Caller) -> bool {
    matches!(who, Caller::UserHere {} | Caller::Core {})
}
/// `.git` in any case: a disk that ignores it opens `.GIT` as `.git`.
fn is_in_git(way: &str) -> bool {
    way.split('/').any(|part| part.eq_ignore_ascii_case(".git"))
}

impl Workspace {
    /// Every folder that counts for this caller and this act.
    fn roots(&self, home: Option<&Place>, who: &Caller, what: For) -> Vec<Root> {
        let places = places(who, what);
        let root = |folder: &Place, project, is| Root { folder: folder.clone(), project, is, checkout_of: None };
        let projects = self.projects.iter().filter(|(_, it)| !it.forgotten && self.is_there(&it.folder) != Some(false));
        let mut all: Vec<_> = projects.map(|(id, it)| root(&it.folder, Some(*id), WORK)).collect();
        all.extend(self.open.iter().map(|(_, it)| root(&it.folder, it.project, if it.alone { ALONE } else { WORK })));
        let bases = all.iter().filter(|root| root.is == WORK).cloned().collect::<Vec<_>>();
        for base in &bases {
            let shown = self.tree_root(viewer(who), &base.folder);
            all.extend(self.others_of(home, &base.folder).filter(|it| is_here(who) || !it.guarded).map(|it| Root {
                folder: it.folder.clone(),
                project: base.project,
                is: if Some(&it.folder) == shown { WORK } else { LISTED },
                checkout_of: self.looked(&base.folder).and_then(|it| it.repository.clone()),
            }));
        }
        let own = |of: Held, is| self.own.iter().filter(move |((it, _), ())| *it == of).map(move |((_, folder), ())| root(folder, None, is));
        all.extend(own(Held::Main, MAIN).chain(own(Held::Atlas, ATLAS)));
        all.retain(|root| root.is & places != 0);
        all
    }
    /// The other checkouts that this project's or session's folder may show: **only if it is the top of its repository itself**, so
    /// that a package in a large repository, or a folder in a home folder that is one, gives nothing away of the rest. Never one at
    /// or above the home folder.
    pub(super) fn others_of<'a>(&'a self, home: Option<&'a Place>, base: &'a Place) -> impl Iterator<Item = &'a git::Checkout> {
        let is_above_home = move |folder: &Place| home.is_none_or(|home| folder.way_to(home).is_some());
        let repository = self.looked(base).filter(|it| it.top.as_ref() == Some(base) && !is_above_home(base)).and_then(|it| it.repository.as_ref());
        let checkouts = repository.and_then(|common| self.repositories.get(common)).map_or(&[][..], |it| &it.checkouts);
        checkouts.iter().filter(move |it| it.folder != *base && !it.missing && !is_above_home(&it.folder))
    }
    fn is_kept(&self, of: Held, place: &Place) -> bool {
        self.own.iter().any(|((it, folder), ())| *it == of && folder.way_to(place).is_some())
    }
}

fn outside() -> Refusal {
    Refusal::new(ErrorCode::OutsideProject, "This isn't in a project that is open here.")
}

/// Whether this caller gets at a place at all, for this, by its path alone. `place` is a real one, or one that a worker has yet to look
/// at with [`bounds`].
pub fn reach(model: &Model, who: &Caller, place: &Place, what: For) -> Result<Reached, Refusal> {
    let (it, home) = (&model.workspace, model.engine.home());
    let place = it.real_name(place);
    let roots = it.roots(home, who, what);
    let own = own_project(model, who);
    let is_own = |root: &Root| own.is_some() && root.project == own;
    judge(&roots, places(who, what) & ELSE != 0, is_here(who), &place, what).and_then(|root| {
        // (a project in its own one is its own, too)
        let is_near = roots.iter().any(|root| is_own(root) && root.folder.way_to(&place).is_some());
        let changes = matches!(what, For::Write | For::Change);
        if changes && !is_here(who) && it.is_kept(Held::UsersAlone, &place) {
            // fs_model:253 (atlas_home_write_allowed, review_prompt_write_allowed)
            return Err(Refusal::new(ErrorCode::NoAccess, "Only the user changes this, at this machine."));
        }
        if changes && matches!(who, Caller::Agent { role: AgentRole::Job, .. }) && it.is_kept(Held::Jobs, &place) {
            // jobs_control (job_caller_write_allowed)
            return Err(Refusal::new(ErrorCode::NoAccess, "A job changes no job."));
        }
        let at = if is_near { Reach::SameProject } else { Reach::AllLocal };
        Ok(Reached { at, readonly: it.is_kept(Held::ReadOnly, &place), root })
    })
}
/// What somebody opened at a place, for as long as others can ask for it: its name says neither.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub real: Place,
    /// Only whoever sits here sees what it says, and it is kept nowhere else.
    pub private: bool,
}
/// The same as [`reach`], for what is open already: by the place that was named, and by the one that this led to.
pub fn reach_opened(model: &Model, who: &Caller, named: &Place, opened: &Opened, what: For) -> Result<Reached, Refusal> {
    let by_name = reach(model, who, named, what)?;
    if opened.private && what.is_about_text() && (!is_here(who) || what == For::Journal) {
        return Err(secret(named));
    }
    if opened.real == *named {
        return Ok(by_name);
    }
    let it = reach(model, who, &opened.real, what)?;
    Ok(Reached { at: it.at.max(by_name.at), readonly: it.readonly || by_name.readonly, root: it.root })
}
fn secret(place: &Place) -> Refusal {
    Refusal::new(ErrorCode::CredentialsFile, format!("{} can hold a key or a password.", place.name()))
}
fn own_project(model: &Model, who: &Caller) -> Option<ProjectId> {
    if let Caller::Agent { agent, .. } = who { policy::project_of(model, agent) } else { None }
}

/// The rule itself: for a path as it is written, and again for the place where that leads.
fn judge(roots: &[Root], everywhere: bool, here: bool, place: &Place, what: For) -> Result<Option<Root>, Refusal> {
    let holds = |root: &&Root| root.folder.way_to(place).is_some();
    let is_one = roots.iter().any(|root| root.folder == *place);
    let is_inside = |root: &&Root| holds(root) && root.folder != *place;
    if matches!(what, For::Change | For::TakeIn) && is_one && !(here && roots.iter().any(|root| is_inside(&root))) {
        // fs_model:398 (a project in another one is a folder like any other for the user here: a session once ran there)
        return Err(Refusal::new(ErrorCode::NotNow, "This is a project's own folder. Take the project off the list instead."));
    }
    let deepest = |roots: &mut dyn Iterator<Item = &Root>| roots.max_by_key(|root| root.folder.path().as_os_str().len()).cloned();
    let root = if matches!(what, For::Change | For::TakeIn) { deepest(&mut roots.iter().filter(is_inside)) } else { deepest(&mut roots.iter().filter(holds)) };
    // (`.git` in the way from any root: the deepest can be a project that lies in there)
    let is_git = roots.iter().filter(holds).any(|root| is_in_git(root.folder.way_to(place).unwrap_or_default()));
    if is_git && !(everywhere && what.is_about_text()) || what == For::TakeIn && is_in_git(place.path().to_str().unwrap_or_default()) {
        return Err(Refusal::new(ErrorCode::OutsideProject, "What is in .git is git's own."));
    }
    if root.is_some() || everywhere { Ok(root) } else { Err(outside()) }
}

/// What a worker needs to look where a path really leads, and whether its caller gets at that. It goes with the work.
#[derive(Debug, Clone, PartialEq)]
pub struct Bounds {
    place: Place,
    what: For,
    roots: Vec<Root>,
    everywhere: bool,
    here: bool,
    /// The project of an agent, which has to ask for more.
    own: Option<ProjectId>,
    at: Reach,
}
/// The same as [`reach`], and for the worker.
pub fn bounds(model: &Model, who: &Caller, place: &Place, what: For) -> Result<Bounds, Refusal> {
    let at = reach(model, who, place, what)?.at;
    let roots = model.workspace.roots(model.engine.home(), who, what);
    Ok(Bounds { place: place.clone(), what, roots, everywhere: places(who, what) & ELSE != 0, here: is_here(who), own: own_project(model, who), at })
}
impl Bounds {
    /// Looks where the path leads. Refused, and nothing of what is there was read. Whoever acts then names `Found`: its real place,
    /// and the very thing.
    pub fn look(&self, files: &mut dyn Files) -> Result<Found, Refusal> {
        let found = files.at(&self.place, self.what.last())?;
        self.judge(files, &found)?;
        Ok(found)
    }
    /// The same for what was just opened there. Something else can have been put in its place since.
    pub fn judge(&self, files: &mut dyn Files, found: &Found) -> Result<(), Refusal> {
        let real = self.root_at(files, found).unwrap_or(&found.real);
        let root = judge(&self.roots, self.everywhere, self.here, real, self.what)?;
        // fs_copy:134 (nothing is taken from outside through a project's link)
        if self.what == For::TakeIn && root.is_none() && self.roots.iter().any(|root| root.folder.way_to(&self.place).is_some()) {
            return Err(outside());
        }
        let sign_in = found.is.as_ref().map_or(SignIn::No, |is| is.sign_in);
        let is_file = found.is.as_ref().is_some_and(|is| is.kind != Kind::Folder);
        // fs_read:41 (fs_credential_place), doc_service:1238 (doc_journal_sensitive)
        let is_listed_elsewhere = !self.here && root.as_ref().is_some_and(|root| root.is == LISTED);
        let is_secret = match sign_in {
            SignIn::Is => is_file && self.what != For::List || is_listed_elsewhere,
            SignIn::Private => self.what.is_about_text() && (!self.here || self.what == For::Journal) || is_listed_elsewhere,
            SignIn::Holds => is_listed_elsewhere,
            SignIn::No => false,
        };
        if is_secret {
            return Err(secret(&self.place));
        }
        if let Some(Root { folder, checkout_of: Some(common), .. }) = &root
            && git::checkout_of(files, folder).as_ref() != Some(common)
        {
            return Err(outside());
        }
        // An agent named something near, and it leads farther away: the policy hasn't decided about that.
        let is_near = self.own.is_some() && self.roots.iter().any(|root| root.project == self.own && root.folder.way_to(real).is_some());
        if self.at < Reach::AllLocal && !is_near {
            return Err(Refusal::new(ErrorCode::OutsideProject, format!("{} leads to another project. Name it by its own path.", self.place.name())));
        }
        Ok(())
    }
    /// The folder where somebody works that this very thing is, if it was named in another way: a disk that ignores case takes `SITE` for
    /// `site`. (v1: fs_model:423, `fs_root_at`)
    fn root_at(&self, files: &mut dyn Files, found: &Found) -> Option<&Place> {
        let is = found.is.as_ref().filter(|is| is.kind == Kind::Folder)?;
        let is_alike = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase() || !a.is_ascii() && !b.is_ascii();
        let alike = self.roots.iter().map(|root| &root.folder).filter(|root| root.folder() == found.real.folder() && is_alike(root.name(), found.real.name()));
        let mut alike = alike.filter(|root| **root != found.real);
        alike.find(|root| files.at(root, Last::Itself).is_ok_and(|root| root.is.is_some_and(|root| root.id == is.id)))
    }
}
