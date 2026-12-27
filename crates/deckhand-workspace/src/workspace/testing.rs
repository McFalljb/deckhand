//! Folders and projects, for the tests of this package and of those above it.

use std::time::Duration;

use deckhand_engine::engine::testing::{Desk, Someone, disk::Disk};
use deckhand_protocol::{
    command::{
        Command,
        desk::{FolderProject, NewProject, ProjectAdd},
    },
    error::ErrorCode,
    id::{ProjectId, SessionId},
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    text::FileArg,
};

use super::{Held, Workspace, projects::Project};
use crate::model::place::Place;

pub fn files(desk: &Desk) -> Disk {
    desk.there.0.borrow().files.clone()
}
/// Whoever looks at folders just now has finished.
pub fn looks(desk: &mut Desk) {
    while let Some(job) = ["Discover(", "ReadChats(", "Looks {", "Opens {"].into_iter().find(|job| desk.is_at_work(job)) {
        desk.works(job);
    }
}
/// What a command came to, once the workers are through. (What is looked at again so soon is put off.)
pub fn does<C: deckhand_protocol::command::CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, ErrorCode> {
    desk.hears(who);
    desk.asks(who, command);
    let mut answers: Vec<Final> = vec![];
    for _ in 0..3 {
        looks(desk);
        answers.extend(desk.hears(who).into_iter().filter_map(|message| match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
            _ => None,
        }));
        if !answers.is_empty() {
            break;
        }
        desk.later(Duration::from_secs(2));
    }
    let [answer] = &answers[..] else { panic!("no answer, or two: {answers:?}") };
    answer.clone().read::<C>().map_err(|why| why.code())
}
pub fn adds(desk: &mut Desk, who: &mut Someone, folder: &str) -> Result<ProjectId, ErrorCode> {
    let what = NewProject::Folder(FolderProject { folder: FileArg::new(folder).unwrap(), machine: None });
    does(desk, who, ProjectAdd { what }).map(|it| it.project)
}
/// Each folder is there, and is a project that the user added, in a window that is new. (The one before is over then.)
pub fn projects<const N: usize>(desk: &mut Desk, all: [&str; N]) -> [ProjectId; N] {
    let mut window = desk.window();
    all.map(|folder| {
        files(desk).folder(folder);
        adds(desk, &mut window, folder).unwrap()
    })
}
/// What git makes: a repository, and other checkouts of it, each on a branch with its folder's name.
pub fn repository(disk: &Disk, main: &str, others: &[&str]) {
    disk.put(format!("{main}/.git/HEAD"), "ref: refs/heads/main\n");
    disk.put(format!("{main}/a.txt"), "a");
    for other in others {
        checkout(disk, main, other, other.rsplit('/').next().unwrap());
    }
}
pub fn checkout(disk: &Disk, main: &str, folder: &str, name: &str) {
    let own = format!("{main}/.git/worktrees/{name}");
    disk.put(format!("{folder}/.git"), format!("gitdir: {own}\n"));
    disk.put(format!("{folder}/a.txt"), "a");
    disk.put(format!("{own}/gitdir"), format!("{folder}/.git\n"));
    disk.put(format!("{own}/commondir"), "../..\n");
    disk.put(format!("{own}/HEAD"), format!("ref: refs/heads/{name}\n"));
}

/// Projects as a test has them.
impl Workspace {
    /// This folder is one, or isn't for `others` than the user who sits here. `readonly`: nobody changes anything there.
    pub fn allow(&mut self, folder: Place, others: bool, readonly: bool) {
        self.forbid(&folder);
        if others {
            let next = self.projects.iter().last().map_or(1_000, |(id, _)| id.local.get() + 1);
            self.projects.insert(ProjectId::here(next), Project::at(folder.clone()));
        }
        if readonly {
            self.own.insert((Held::ReadOnly, folder), ());
        }
    }
    pub fn knows_session(&self, session: SessionId) -> bool {
        self.open.get(&session).is_some()
    }
    /// As if its project had been removed.
    pub fn forbid(&mut self, folder: &Place) {
        self.projects.remove_each(|_, it| it.folder == *folder);
        self.own.remove(&(Held::ReadOnly, folder.clone()));
    }
}
