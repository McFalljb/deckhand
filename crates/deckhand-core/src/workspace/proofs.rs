//! What this domain holds, seen from outside: by the commands, the view, and the front door that others use.
//!
//! `within` has who gets where, by every way to write a path. `orders` has every short history of a project, and how long a list of
//! many takes. `trees` has what somebody sees of the files. `seen` has two who look while folders
//! become others. `real` has what git itself makes, on this machine's disk.

mod changes;
mod discard;
mod finds;
mod looks;
mod orders;
mod real;
mod review_a;
mod review_b;
mod seen;
pub(crate) mod trees;
mod within;

use std::time::Duration;

use deckhand_protocol::{
    authority::AcceptToken,
    caller::{AgentRole, Caller},
    command::{
        Command,
        desk::{
            ConfirmAccept, FolderProject, NewProject, ProjectAdd, ProjectRename, ProjectRescan, ProjectSelect, SettingSet, WorkspaceForget, WorktreeGit, WorktreeList, WorktreeListReply, WorktreeWork,
        },
        files::FileTreeSetRoot,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, DocId, ProjectId, SessionId, TabId},
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyReach, Reach},
    settings::Setting,
    text::{FileArg, Line, Wall},
    view::{ProjectRow, ViewName},
};

use super::{GitSays, Held, OpenIn, Seen, Used, Workspace, folders, tidy};
use crate::{
    docs::Docs,
    engine::{
        Cx,
        testing::{Desk, Ends, HOME, Heard, Someone, disk::Disk, finished, for_agent, is_on, may, on_disk},
        tokens::Token,
    },
    limits::{CHECKOUTS_MAX, RECENT_FOLDERS_MAX, TREE_ROOTS_MAX},
    model::place::Place,
    views::See,
};

fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
pub(crate) fn files(desk: &Desk) -> Disk {
    desk.there.0.borrow().files.clone()
}
/// Whoever looks at folders just now has finished.
pub(crate) fn looks(desk: &mut Desk) {
    while let Some(job) = ["Looks {", "Opens {"].into_iter().find(|job| desk.is_at_work(job)) {
        desk.works(job);
    }
}
/// What a command came to, once the workers are through. (What is looked at again so soon is put off.)
fn does<C: deckhand_protocol::command::CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, ErrorCode> {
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
pub(crate) fn adds(desk: &mut Desk, who: &mut Someone, folder: &str) -> Result<ProjectId, ErrorCode> {
    let what = NewProject::Folder(FolderProject { folder: FileArg::new(folder).unwrap(), machine: None });
    does(desk, who, ProjectAdd { what }).map(|it| it.project)
}
/// Each folder is there, and is a project that the user added, in a window that is new. (The one before is over then.)
pub(crate) fn projects<const N: usize>(desk: &mut Desk, all: [&str; N]) -> [ProjectId; N] {
    let mut window = desk.window();
    all.map(|folder| {
        files(desk).folder(folder);
        adds(desk, &mut window, folder).unwrap()
    })
}
fn rows(desk: &Desk) -> Vec<ProjectRow> {
    super::projects::rows(&See { model: desk.model(), who: &Caller::UserHere {}, client: None }).0.into_values().collect()
}
fn row(desk: &Desk, id: ProjectId) -> ProjectRow {
    rows(desk).into_iter().find(|row| row.project == id).unwrap_or_else(|| panic!("{id} isn't listed"))
}
fn seen_at(folder: &str, newest: i64) -> Seen {
    Seen { folder: place(folder), newest: Some(Wall::at(newest)), oldest: Some(Wall::at(newest)) }
}
/// The harnesses have conversations here, or in all of these folders and in no others. It is read at once.
fn seen(cx: &mut Cx<'_>, all: Vec<Seen>, whole: bool) -> Result<(), Refusal> {
    let reading = super::reads(cx);
    if whole { super::seen_all(cx, reading, all, Ok(())) } else { super::seen(cx, all) }
}
/// Git says of the checkout that is there now how many files are changed.
fn git_says(cx: &mut Cx<'_>, folder: &str, files: u32) {
    let of = super::one_checkout(cx.model, &place(folder)).expect("it is known");
    super::git_says(cx, &of, GitSays::Work(changed(files)));
}
fn changed(files: u32) -> WorktreeWork {
    WorktreeWork { changed: files.into(), merged: false, upstream: None, ahead: None, behind: None }
}
/// The harnesses have conversations in exactly these folders.
fn talked(desk: &mut Desk, all: &[&str]) {
    let all = all.iter().map(|folder| seen_at(folder, 5)).collect();
    desk.does(|cx| seen(cx, all, true).unwrap());
    looks(desk);
}
fn works(desk: &mut Desk, session: u64, folder: &str, project: Option<ProjectId>) {
    let it = OpenIn { folder: place(folder), project, alone: project.is_none() };
    desk.does(|cx| super::works_in(cx, SessionId::here(session), Some(it)));
    looks(desk);
}
/// What git makes: a repository, and other checkouts of it, each on a branch with its folder's name.
pub(crate) fn repository(disk: &Disk, main: &str, others: &[&str]) {
    disk.put(format!("{main}/.git/HEAD"), "ref: refs/heads/main\n");
    disk.put(format!("{main}/a.txt"), "a");
    for other in others {
        checkout(disk, main, other, other.rsplit('/').next().unwrap());
    }
}
fn checkout(disk: &Disk, main: &str, folder: &str, name: &str) {
    let own = format!("{main}/.git/worktrees/{name}");
    disk.put(format!("{folder}/.git"), format!("gitdir: {own}\n"));
    disk.put(format!("{folder}/a.txt"), "a");
    disk.put(format!("{own}/gitdir"), format!("{folder}/.git\n"));
    disk.put(format!("{own}/commondir"), "../..\n");
    disk.put(format!("{own}/HEAD"), format!("ref: refs/heads/{name}\n"));
}
fn arg(path: &str) -> FileArg {
    FileArg::new(path).unwrap()
}

// ---- adding one

/// v1's `hub_folder` and `add_project_without_sessions`, and the rules of 0.32.3.
#[test]
fn a_folder_becomes_a_project_only_if_it_is_there_and_named_whole() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.folder("/w/site");
    disk.folder(format!("{HOME}/notes"));
    disk.put("/w/file", "text");
    disk.link("/w/link", "/w/site");
    disk.link("/w/nowhere", "/w/gone");
    desk.does(|cx| super::holds(cx, [(Held::Chats, place("/w/chats")), (Held::Account, place("/w/account"))]));
    disk.folder("/w/chats");
    disk.folder("/w/account/sessions");
    disk.folder(format!("{HOME}/.claude/projects"));
    let mut window = desk.window();
    let site = adds(&mut desk, &mut window, "/w/site").unwrap();
    for same in ["/w/site/", "/w//site", "/w/./site", "/w/x/../site", "/w/link"] {
        assert_eq!(adds(&mut desk, &mut window, same), Ok(site), "{same} is the same folder");
    }
    assert_eq!(super::folder_of(desk.model(), site).unwrap(), &place("/w/site"), "the real one: agents run there");
    let notes = adds(&mut desk, &mut window, "~/notes").unwrap();
    assert_eq!(super::project_at(desk.model(), &place(&format!("{HOME}/notes"))), Some(notes));
    assert_eq!(super::selected(desk.model(), &Caller::UserHere {}), Some(notes), "the last one that was added");

    let before = rows(&desk);
    let refused = [
        ("/w/typo", ErrorCode::NotFound),
        ("/w/nowhere", ErrorCode::NotFound),
        ("~/typo", ErrorCode::NotFound),
        ("/w/file", ErrorCode::WrongKind),
        ("site", ErrorCode::BadArguments),
        ("w/site", ErrorCode::BadArguments),
        ("/w/chats", ErrorCode::WrongKind),
        ("/w/account", ErrorCode::NoAccess),
        ("/w/account/sessions", ErrorCode::NoAccess),
        ("~/.claude/projects", ErrorCode::NoAccess),
    ];
    for (folder, why) in refused {
        assert_eq!(adds(&mut desk, &mut window, folder), Err(why), "{folder}");
        assert_eq!(rows(&desk), before, "{folder}: a refused command has changed nothing");
    }
}
/// v1's `hub_folder` is for the user alone: an agent names a folder that it is about to make.
#[test]
fn an_agent_may_name_a_folder_that_it_has_yet_to_make() {
    let mut desk = Desk::new();
    files(&desk).put("/w/file", "text");
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    let mut agent = desk.program(for_agent(1));
    let new = adds(&mut desk, &mut agent, "/w/new").unwrap();
    assert!(row(&desk, new).missing);
    assert_eq!(adds(&mut desk, &mut agent, "/w/file"), Err(ErrorCode::WrongKind));
    let mut window = desk.window();
    assert_eq!(adds(&mut desk, &mut window, "/w/newer"), Err(ErrorCode::NotFound));
    assert_eq!(adds(&mut desk, &mut window, "/w/new"), Ok(new), "it is known by now");
}
/// Whoever isn't at this machine names a folder by its handle, or by its path if they know it, and is told none.
#[test]
fn a_browser_is_told_no_path_of_a_project() {
    let mut desk = Desk::new();
    files(&desk).folder(format!("{HOME}/deep/one/site"));
    files(&desk).folder(format!("{HOME}/deep/two/site"));
    let mut browser = desk.browser();
    adds(&mut desk, &mut browser, &format!("{HOME}/deep/one/site")).unwrap();
    adds(&mut desk, &mut browser, &format!("{HOME}/deep/two/site")).unwrap();
    assert_eq!(adds(&mut desk, &mut browser, "/w/typo"), Err(ErrorCode::NotFound));
    let who = desk.caller(&browser).unwrap();
    let seen = super::projects::rows(&See { model: desk.model(), who: &who, client: None }).0;
    let texts = serde_json::to_string(&seen.values().collect::<Vec<_>>()).unwrap();
    assert!(!texts.contains("/deep") && !texts.contains("ada") && texts.contains("one/site") && texts.contains("two/site"), "{texts}");
    let here: Vec<_> = rows(&desk).into_iter().map(|row| row.name.to_string()).collect();
    assert_eq!(here, ["~/deep/one/site", "~/deep/two/site"]);
}
#[test]
fn a_project_is_called_what_its_folder_is_until_somebody_names_it() {
    let mut desk = Desk::new();
    let [site, _] = projects(&mut desk, ["/w/one/site", "/w/two/notes"]);
    assert_eq!(row(&desk, site).name.as_str(), "site");
    let [other] = projects(&mut desk, ["/w/two/site"]);
    let mut window = desk.window();
    assert_eq!([site, other].map(|id| row(&desk, id).name.to_string()), ["/w/one/site", "/w/two/site"]);
    // v1's `tidy_name_ignores_hidden`: one that isn't shown takes no name from another.
    desk.does(|cx| super::hide(cx, other, true).unwrap());
    assert_eq!(row(&desk, site).name.as_str(), "site");
    // A scan leaves it hidden, and whoever adds it wants to see it.
    talked(&mut desk, &["/w/two/site"]);
    assert!(row(&desk, other).hidden);
    assert_eq!(adds(&mut desk, &mut window, "/w/two/site"), Ok(other));
    assert!(!row(&desk, other).hidden);
    does(&mut desk, &mut window, ProjectRename { project: other, name: Line::new("  Shop ").unwrap() }).unwrap();
    assert_eq!([site, other].map(|id| row(&desk, id).name.to_string()), ["site", "Shop"]);
    does(&mut desk, &mut window, ProjectRename { project: other, name: Line::new(" ").unwrap() }).unwrap();
    assert_eq!(row(&desk, other).name.as_str(), "/w/two/site");
    assert_eq!(does(&mut desk, &mut window, ProjectRename { project: ProjectId::here(99), name: Line::new("x").unwrap() }), Err(ErrorCode::NotFound));
}
/// How far a project is decides whether an agent's settings let it at that one.
#[test]
fn a_project_is_an_agents_own_only_if_that_agent_works_there() {
    let mut desk = Desk::new();
    let [own, other] = projects(&mut desk, ["/w/own", "/w/other"]);
    let reach = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::SameProject });
    let control = PolicyChange::Control(PolicyControl { role: AgentRole::TabAgent, control: Control::Workspace });
    desk.does(|cx| is_on(cx, AgentId::here(1), own, Level::Free, [control, reach]));
    let mut agent = desk.program(for_agent(1));
    let mut names = |project| does(&mut desk, &mut agent, ProjectRename { project, name: Line::new("Shop").unwrap() }).map(drop);
    assert_eq!((names(own), names(other)), (Ok(()), Err(ErrorCode::OutOfReach)));
}
/// Each browser has its own, and one that goes away takes it along.
#[test]
fn each_viewer_chooses_a_project_of_their_own() {
    let mut desk = Desk::new();
    let [site, notes] = projects(&mut desk, ["/w/site", "/w/notes"]);
    let (mut window, mut browser) = (desk.window(), desk.browser());
    does(&mut desk, &mut browser, ProjectSelect { project: site }).unwrap();
    let phone = desk.caller(&browser).unwrap();
    let chosen = |desk: &Desk| [Caller::UserHere {}, phone.clone(), Caller::Script {}].map(|who| super::selected(desk.model(), &who));
    assert_eq!(chosen(&desk), [Some(notes), Some(site), Some(notes)]);
    assert_eq!(does(&mut desk, &mut window, ProjectSelect { project: ProjectId::here(99) }), Err(ErrorCode::NotFound));
    desk.restart(Ends::Killed);
    looks(&mut desk);
    assert_eq!(chosen(&desk), [Some(notes), Some(site), Some(notes)]);
}

// ---- finding them

/// v1's `tidy_hiding`: what the harnesses remember is found once its folder is there, and nothing that somebody decided changes.
#[test]
fn what_is_found_is_listed_only_while_its_folder_is_there() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let [kept] = projects(&mut desk, ["/w/kept"]);
    ["/w/found", "/w/tmp/run", "/w/chats"].iter().for_each(|folder| disk.folder(folder));
    desk.does(|cx| super::holds(cx, [(Held::Chats, place("/w/chats"))]));
    talked(&mut desk, &["/w/found", "/w/kept", "/w/gone", "/w/tmp/run", "/w/chats"]);
    let names = |desk: &Desk| rows(desk).into_iter().map(|row| (row.name.to_string(), row.missing, row.temporary)).collect::<Vec<_>>();
    let has = |name: &str, missing, temporary| (name.to_owned(), missing, temporary);
    assert_eq!(names(&desk), [has("kept", false, false), has("found", false, false), has("run", false, true)]);
    let found = super::project_at(desk.model(), &place("/w/found")).unwrap();
    // Gone: what somebody added stays, and says so. The other isn't listed, and has its id again when it comes back.
    disk.delete("/w/found");
    disk.delete("/w/kept");
    talked(&mut desk, &["/w/found", "/w/kept", "/w/tmp/run"]);
    assert_eq!(names(&desk), [has("kept", true, false), has("run", false, true)]);
    disk.folder("/w/found");
    talked(&mut desk, &["/w/found", "/w/kept", "/w/tmp/run"]);
    assert_eq!(super::project_at(desk.model(), &place("/w/found")), Some(found));
    assert_eq!(names(&desk).len(), 3);
    // Its last conversation is deleted.
    talked(&mut desk, &["/w/tmp/run"]);
    assert_eq!(super::project_at(desk.model(), &place("/w/found")), None);
    assert!(row(&desk, kept).missing);
    // A list that isn't whole says nothing of the others.
    desk.does(|cx| seen(cx, vec![], false).unwrap());
    looks(&mut desk);
    assert_eq!(names(&desk).len(), 2);
}
/// More than the facts that are kept of folders that nobody has: `forget_facts`.
#[test]
fn however_many_are_found_at_once_each_is_a_project() {
    let mut desk = Desk::new();
    let folders: Vec<_> = (0..300).map(|n| format!("/w/{n:03}/p")).collect();
    folders.iter().for_each(|folder| files(&desk).folder(folder));
    let folders: Vec<_> = folders.iter().map(String::as_str).collect();
    talked(&mut desk, &folders);
    assert_eq!(rows(&desk).len(), 300);
    // And what is known of folders that nobody has any more has a bound.
    talked(&mut desk, &[]);
    assert_eq!(rows(&desk).len(), 0);
    for n in 0..20 {
        desk.does(|cx| seen(cx, (0..100).map(|k| seen_at(&format!("/gone/{n}/{k}"), 1)).collect(), true).unwrap());
        looks(&mut desk);
    }
    assert!(desk.model()[Workspace].looked.len() <= 256 + 100, "{}", desk.model()[Workspace].looked.len());
}
/// What the harness wrote down can be a link, or the same folder written twice.
#[test]
fn a_folder_with_two_names_is_one_project() {
    let mut desk = Desk::new();
    files(&desk).folder("/w/site");
    files(&desk).link("/w/link", "/w/site");
    let all = vec![seen_at("/w/link", 9), seen_at("/w/site", 4)];
    desk.does(|cx| seen(cx, all, true).unwrap());
    looks(&mut desk);
    let [row] = &rows(&desk)[..] else { panic!() };
    assert_eq!((row.folder.to_string(), row.used, row.created), ("/w/site".into(), Some(Wall::at(9)), Some(Wall::at(4))));
}
/// The conversations are read and their folders looked at. Before that is over, somebody talks again in one of these, in a project
/// whose last conversation is gone, and in a folder that is none yet.
#[test]
fn a_scan_takes_nothing_away_that_came_meanwhile() {
    let mut desk = Desk::new();
    ["/w/busy", "/w/old", "/w/late"].iter().for_each(|folder| files(&desk).folder(folder));
    talked(&mut desk, &["/w/busy", "/w/old"]);
    let at = |desk: &Desk, folder: &str| super::project_at(desk.model(), &place(folder));
    let [busy, old] = ["/w/busy", "/w/old"].map(|folder| at(&desk, folder).unwrap());
    let only = |desk: &Desk| *desk.there.0.borrow().jobs.keys().next().unwrap();

    desk.later(Duration::from_secs(1));
    desk.does(|cx| seen(cx, vec![seen_at("/w/busy", 6)], true).unwrap());
    let whole = only(&desk);
    desk.later(Duration::from_secs(1));
    desk.does(|cx| seen(cx, ["/w/busy", "/w/old", "/w/late"].map(|folder| seen_at(folder, 7)).into(), false).unwrap());
    let later = *desk.there.0.borrow().jobs.keys().find(|slot| **slot != whole).unwrap();
    desk.works_in(later, false);
    desk.works_in(whole, false);
    let late = at(&desk, "/w/late").expect("it is newer than what was looked for");
    assert_eq!(at(&desk, "/w/old"), Some(old));
    assert_eq!([busy, old, late].map(|id| row(&desk, id).used), [Some(Wall::at(7)); 3]);

    // The next one takes them, since nobody decided anything about them. One that is kept has no conversation any more.
    works(&mut desk, 1, "/w/late", Some(late));
    desk.later(Duration::from_secs(1));
    talked(&mut desk, &[]);
    assert_eq!([at(&desk, "/w/old"), at(&desk, "/w/late")], [None, Some(late)], "somebody works there");
    assert_eq!(row(&desk, late).used, None);
    desk.does(|cx| super::works_in(cx, SessionId::here(1), None));
    talked(&mut desk, &[]);
    assert_eq!(at(&desk, "/w/late"), None);
}
/// Whoever asks for a scan while one runs waits for that one.
#[test]
fn one_scan_runs_at_a_time() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    let (mut window, mut browser) = (desk.window(), desk.browser());
    looks(&mut desk);
    for who in [&mut window, &mut browser] {
        desk.asks(who, ProjectRescan {});
        assert_eq!(desk.answer(who), Heard::Pending);
    }
    assert_eq!(desk.there.0.borrow().jobs.len(), 1);
    desk.works("Looks {");
    assert_eq!([&mut window, &mut browser].map(|who| desk.answer(who)), [finished(Heard::Done), finished(Heard::Done)]);
    // Coming back looks again only after a while. (v1: `RESCAN_ON_ACTIVE`)
    desk.does(super::glance);
    assert!(!desk.is_at_work("Looks {"));
    desk.does(|cx| may(cx, 1, Level::Free, None));
    desk.later(Duration::from_secs(181));
    desk.program(for_agent(1));
    assert!(!desk.is_at_work("Looks {"), "an agent isn't somebody who comes to look");
    desk.browser();
    assert!(desk.is_at_work("Looks {"));
}
/// Who reads the conversations, until W3-B does: it finds one in this folder, if a test says so.
pub(crate) struct FirstReader;
thread_local! {
    static READS: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}
impl super::Above for FirstReader {
    fn reads_again(&self, cx: &mut Cx<'_>, reading: super::Reading) -> bool {
        let Some(folder) = READS.get() else { return false };
        super::seen_all(cx, reading, vec![seen_at(folder, 5)], Ok(())).unwrap();
        true
    }
}
/// First discovery must call the reader.
#[test]
fn attaching_to_an_empty_desk_discovers_the_first_external_conversation() {
    READS.set(Some("/w/external"));
    let mut desk = Desk::new();
    looks(&mut desk);
    assert!(rows(&desk).is_empty());

    files(&desk).folder("/w/external");
    desk.later(Duration::from_secs(181));
    desk.browser();
    looks(&mut desk);

    let [only] = &rows(&desk)[..] else { panic!("the reader must find the external conversation") };
    assert_eq!(only.folder.as_str(), "/w/external");
    assert_eq!(only.used, Some(Wall::at(5)));
}
#[test]
fn nobody_is_sent_to_look_at_nothing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    assert!(desk.there.0.borrow().jobs.is_empty(), "a client that comes takes no worker's place");
    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Heard::Done);
    assert!(desk.there.0.borrow().jobs.is_empty());
}
/// Two look at one folder, and the first to be sent comes back last.
#[test]
fn an_older_look_never_takes_the_place_of_a_newer_one() {
    let mut desk = Desk::new();
    let [site] = projects(&mut desk, ["/w/site"]);
    desk.later(Duration::from_secs(1));
    desk.does(|cx| seen(cx, vec![seen_at("/w/site", 5)], true).unwrap());
    let first = *desk.there.0.borrow().jobs.keys().next().unwrap();
    desk.later(Duration::from_secs(1));
    let it = OpenIn { folder: place("/w/site"), project: Some(site), alone: false };
    desk.does(|cx| super::works_in(cx, SessionId::here(1), Some(it)));
    let second = *desk.there.0.borrow().jobs.keys().find(|slot| **slot != first).unwrap();
    desk.works_in(second, false);
    files(&desk).delete("/w/site");
    desk.works_in(first, false);
    assert!(!row(&desk, site).missing);
    talked(&mut desk, &[]);
    assert!(row(&desk, site).missing, "the next one says it");
}
/// v1's `tidy_forget_available` and the forgetting: none that is pinned or open, and it comes back by itself or by hand only.
#[test]
fn only_what_is_gone_and_wanted_by_nobody_is_forgotten() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let folders = ["/w/gone", "/w/pinned", "/w/open", "/w/waits", "/w/there"];
    let ids = projects(&mut desk, folders);
    let [gone, pinned, open, waits, there] = ids;
    desk.does(|cx| {
        super::uses(cx, pinned, Used { pinned: Some(0), waits: false });
        super::uses(cx, waits, Used { pinned: None, waits: true });
        super::uses(cx, ProjectId::here(99), Used { pinned: Some(1), waits: true });
    });
    works(&mut desk, 1, "/w/open", Some(open));
    folders[..4].iter().for_each(|folder| disk.delete(folder));
    let mut window = desk.window();
    does(&mut desk, &mut window, ProjectRescan {}).unwrap();
    let forgets = |desk: &mut Desk, which: Option<&[ProjectId]>| {
        let mut done = vec![];
        desk.does(|cx| done = super::forget_missing(cx, which));
        done
    };
    assert_eq!(forgets(&mut desk, Some(&[there])), [], "its folder is there");
    assert_eq!(forgets(&mut desk, None), [gone]);
    assert_eq!(rows(&desk).into_iter().map(|row| row.project).collect::<Vec<_>>(), [pinned, open, waits, there]);
    // Neither a scan nor a conversation brings it back, nor a file with its name. Its folder does, with its id.
    talked(&mut desk, &folders);
    disk.put("/w/gone", "a file");
    talked(&mut desk, &folders);
    assert!(rows(&desk).iter().all(|row| row.project != gone));
    assert_eq!(forgets(&mut desk, None), [], "once is enough");
    disk.delete("/w/gone");
    disk.folder("/w/gone");
    talked(&mut desk, &folders);
    assert!(!row(&desk, gone).missing);
    // So does the user.
    disk.delete("/w/gone");
    talked(&mut desk, &folders);
    assert_eq!(forgets(&mut desk, None), [gone]);
    assert_eq!(adds(&mut desk, &mut window, "/w/gone"), Err(ErrorCode::NotFound), "it isn't in the list");
    disk.folder("/w/gone");
    assert_eq!(adds(&mut desk, &mut window, "/w/gone"), Ok(gone));
    assert!(!row(&desk, gone).missing);
}

// ---- where they stand

/// Where each folder stands, by v1's rules: `folder < the row above it [the group]`.
fn stand(all: &[(&str, bool, bool)], home: &str) -> Vec<String> {
    let places: Vec<_> = all.iter().map(|(folder, ..)| place(folder)).collect();
    let rows: Vec<_> = all.iter().zip(&places).map(|((_, top, shown), folder)| tidy::Row { folder, top: *top, shown: *shown }).collect();
    let stands = tidy::stands(&rows, Some(&place(home)));
    let line = |((folder, ..), it): (&(&str, bool, bool), &tidy::Stands)| {
        let under = it.under.map_or("", |n| all[n].0);
        format!("{folder} < {under} [{}]", it.group.unwrap_or_default())
    };
    all.iter().zip(&stands).map(line).collect()
}
/// v1's `tidy_tree` and `tidy_tree_review2`.
#[test]
fn projects_are_nested_as_v1_does_it() {
    let (plain, top, hidden) = ((false, true), (true, true), (false, false));
    let row = |folder, (top, shown)| (folder, top, shown);
    let all = [
        row("/h/gh", plain),
        row("/h/gh/one", top),
        row("/h/gh/notes", plain),
        row("/h/gh/notes/yak", plain),
        row("/h/ws", plain),
        row("/h/ws/_s/ev-1", plain),
        row("/h/ws/_s/ev-2", plain),
        row("/h/ws/_s/ev-2/zulu", plain),
        row("/h/ws/_s/run/gpt", plain),
        row("/h", plain),
        row("/h/scratch", plain),
        row("/h/notes2", plain),
    ];
    let says = [
        "/h/gh <  []",
        "/h/gh/one <  []",
        "/h/gh/notes < /h/gh []",
        "/h/gh/notes/yak < /h/gh/notes []",
        "/h/ws <  []",
        "/h/ws/_s/ev-1 < /h/ws [/h/ws/_s]",
        "/h/ws/_s/ev-2 < /h/ws [/h/ws/_s]",
        "/h/ws/_s/ev-2/zulu < /h/ws/_s/ev-2 []",
        "/h/ws/_s/run/gpt < /h/ws [/h/ws/_s]",
        "/h <  []",
        "/h/scratch <  []",
        "/h/notes2 <  []",
    ];
    assert_eq!(stand(&all, "/h"), says);
    // (what the home folder is in is a folder like any other)
    let all = [row("/u", plain), row("/u/h", plain), row("/u/h/a", plain), row("/u/h/b", plain)];
    assert_eq!(stand(&all, "/u/h"), ["/u <  []", "/u/h < /u []", "/u/h/a < /u []", "/u/h/b < /u []"]);
    // A group in a group, past a row that is hidden, and a hidden one joins a group that is there without it.
    let all = [
        row("/w", plain),
        row("/w/s/a", plain),
        row("/w/s/b", plain),
        row("/w/s/c", hidden),
        row("/w/s/run/gpt", plain),
        row("/w/s/run/claude", plain),
        row("/w/h", hidden),
        row("/w/h/single", plain),
        row("/w/h/grp/x", plain),
        row("/w/h/grp/y", plain),
        row("/x/lone/a", plain),
        row("/x/lone/b", hidden),
    ];
    let says = [
        "/w <  []",
        "/w/s/a < /w [/w/s]",
        "/w/s/b < /w [/w/s]",
        "/w/s/c < /w [/w/s]",
        "/w/s/run/gpt < /w [/w/s/run]",
        "/w/s/run/claude < /w [/w/s/run]",
        "/w/h < /w []",
        "/w/h/single < /w []",
        "/w/h/grp/x < /w [/w/h/grp]",
        "/w/h/grp/y < /w [/w/h/grp]",
        "/x/lone/a <  []",
        "/x/lone/b <  []",
    ];
    assert_eq!(stand(&all, "/h"), says);
}
/// v1's `projects_tidy`, step by step and with nothing but the list: first the groups, then what is above each row, and above each group.
fn as_v1_nests(rows: &[(&str, bool, bool)], home: &str) -> Vec<String> {
    let parent = |path: &str| path.rsplit_once('/').unwrap().0.to_owned();
    let never = |folder: &str| folder.is_empty() || folder == home;
    let is_in = |path: &str, folder: &str| path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'));
    let beside = |folder: &str| rows.iter().filter(|(it, top, shown)| !top && *shown && parent(it) == folder).count();
    let mut groups: Vec<String> = rows.iter().filter(|(_, top, _)| !top).map(|(it, ..)| parent(it)).collect();
    groups.retain(|folder| !never(folder) && rows.iter().all(|(it, ..)| it != folder) && beside(folder) > 1);
    // (the project, or the group, whichever is deeper)
    let above = |path: &str| {
        let project = rows.iter().filter(|(it, _, shown)| *shown && !never(it) && is_in(path, it)).map(|(it, ..)| it.to_string()).max_by_key(String::len);
        let group = groups.iter().filter(|group| is_in(path, group)).max_by_key(|it| it.len()).cloned();
        if group.as_ref().map(String::len) > project.as_ref().map(String::len) { (None, group) } else { (project, None) }
    };
    let line = |(folder, top, _): &(&str, bool, bool)| {
        let (mut under, group) = if *top { (None, None) } else { above(folder) };
        let mut next = group.clone();
        while let Some(group) = next {
            (under, next) = above(&group);
        }
        format!("{folder} < {} [{}]", under.unwrap_or_default(), group.unwrap_or_default())
    };
    rows.iter().map(line).collect()
}
/// Seven folders, each of them no project, one that is plain or at the top, and shown or hidden.
#[test]
fn however_projects_lie_they_are_nested_as_v1_does_it() {
    const ALL: [&str; 7] = ["/u", "/u/h/a", "/u/h/f", "/u/h/a/b", "/u/h/a/c", "/u/h/a/c/d", "/u/h/a/c/e"];
    let (mut in_a_group, mut of_a_project) = (0, 0);
    for n in 0..5_usize.pow(ALL.len() as u32) {
        let is = |(place, folder): (usize, &&'static str)| match n / 5_usize.pow(place as u32) % 5 {
            0 => None,
            is => Some((*folder, is > 2, is % 2 == 1)),
        };
        let rows: Vec<_> = ALL.iter().enumerate().filter_map(is).collect();
        let stands = stand(&rows, "/u/h");
        assert_eq!(stands, as_v1_nests(&rows, "/u/h"), "{rows:?}");
        in_a_group += usize::from(stands.iter().any(|it| it.ends_with("[/u/h/a/c]")));
        of_a_project += usize::from(stands.iter().any(|it| it.ends_with("< /u/h/a [/u/h/a/c]")));
    }
    assert!(in_a_group > of_a_project && of_a_project > 0, "{in_a_group} and {of_a_project}");
}
/// v1's `tidy_paths`.
#[test]
fn temporary_folders_are_told_by_whole_names() {
    let own = [place("/run/user/tmp")];
    for folder in ["/tmp", "/tmp/x", "/private/tmp/y", "/var/folders/ab/cd/T/z", "/private/var/folders/ab", "/run/user/tmp/x"] {
        assert!(tidy::is_temporary(&place(folder), &own), "{folder}");
    }
    for folder in ["/tmpx", "/h/tmp", "/var/foldersx/a", "/private/var/db", "/run/user/tmpx"] {
        assert!(!tidy::is_temporary(&place(folder), &own), "{folder}");
    }
}
/// v1's `tidy_tree_follows_open`, in the view: a row nests only under one that is shown, and one that is in use is shown.
#[test]
fn a_row_stands_under_one_that_is_shown() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    ["/w/tmp/run", "/w/tmp/run/sub"].iter().for_each(|folder| disk.folder(folder));
    talked(&mut desk, &["/w/tmp/run", "/w/tmp/run/sub"]);
    let [run, sub] = ["/w/tmp/run", "/w/tmp/run/sub"].map(|folder| super::project_at(desk.model(), &place(folder)).unwrap());
    works(&mut desk, 1, "/w/tmp/run/sub", Some(sub));
    assert_eq!(row(&desk, sub).parent, None);
    works(&mut desk, 2, "/w/tmp/run", Some(run));
    assert_eq!(row(&desk, sub).parent, Some(run));
    desk.does(|cx| super::works_in(cx, SessionId::here(2), None));
    assert_eq!(row(&desk, sub).parent, None);
    desk.does(|cx| super::uses(cx, run, Used { pinned: None, waits: true }));
    assert_eq!(row(&desk, sub).parent, Some(run), "work that waits is never out of sight");
    desk.does(|cx| super::uses(cx, sub, Used { pinned: Some(3), waits: false }));
    assert_eq!((row(&desk, sub).parent, row(&desk, sub).pinned), (None, Some(3)), "what is pinned stands at the top");
}
/// v1's `tidy_hiding`, its end. Only what the user has hidden stays so, and each row is a line of its own. The view moves with the
/// setting.
#[test]
fn a_list_that_isnt_tidied_shows_what_was_found() {
    let mut desk = Desk::new();
    let all = ["/w/site", "/w/site/docs", "/w/many/a", "/w/many/b", "/w/tmp/run", "/w/gone", "/w/hidden"];
    all.iter().for_each(|folder| files(&desk).folder(folder));
    projects(&mut desk, ["/w/gone"]);
    files(&desk).delete("/w/gone");
    talked(&mut desk, &all);
    let hidden = super::project_at(desk.model(), &place("/w/hidden")).unwrap();
    desk.does(|cx| super::hide(cx, hidden, true).unwrap());
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Projects]);
    // (what is said of a row beside its folder)
    let mut listed = |desk: &mut Desk, tidy: bool| {
        does(desk, &mut window, SettingSet { setting: Setting::TidyProjects(tidy) }).unwrap();
        let rows = &window.views.views().projects.as_ref().unwrap().0;
        let of = |folder: &str| rows.values().find(|row| row.folder.as_str() == folder).unwrap_or_else(|| panic!("{folder} isn't listed"));
        all.map(|folder| {
            let row = of(folder);
            let says = [("temporary", row.temporary), ("missing", row.missing), ("hidden", row.hidden), ("under another", row.parent.is_some()), ("in a group", row.group.is_some())];
            says.into_iter().filter_map(|(what, is)| is.then_some(what)).collect::<Vec<_>>().join(", ")
        })
    };
    let tidy = ["", "under another", "in a group", "in a group", "temporary", "missing", "hidden"];
    assert_eq!(listed(&mut desk, true), tidy);
    assert_eq!(listed(&mut desk, false), ["", "", "", "", "", "missing", "hidden"]);
    assert_eq!(listed(&mut desk, true), tidy);
}

// ---- recent folders

/// v1's `recent_folders_reach_owned_views` and its bound.
#[test]
pub(crate) fn the_first_recent_folder_goes_when_there_are_too_many() {
    let mut desk = Desk::new();
    let folder = |n: usize| format!("/w/alone/{n:02}");
    for n in 0..=RECENT_FOLDERS_MAX {
        files(&desk).folder(folder(n));
        desk.does(|cx| super::opened_alone(cx, &place(&folder(n))));
    }
    looks(&mut desk);
    let recent = |desk: &Desk| folders::recent(&See { model: desk.model(), who: &Caller::UserHere {}, client: None }).into_iter().map(|it| it.name.to_string()).collect::<Vec<_>>();
    let newest_first: Vec<_> = (1..=RECENT_FOLDERS_MAX).rev().map(|n| format!("{n:02}")).collect();
    assert_eq!(recent(&desk), newest_first);
    // Opened again it is the first, and there once.
    desk.does(|cx| super::opened_alone(cx, &place(&folder(1))));
    assert_eq!((recent(&desk)[0].as_str(), recent(&desk).len()), ("01", RECENT_FOLDERS_MAX));
    // A project takes those in it, and none of its own is opened by itself.
    let [all] = projects(&mut desk, ["/w/alone"]);
    assert_eq!(recent(&desk), [""; 0]);
    desk.does(|cx| super::opened_alone(cx, &place(&folder(2))));
    assert_eq!(recent(&desk), [""; 0]);
    assert_eq!(super::project_at(desk.model(), &place("/w/alone")), Some(all));
}
#[test]
fn a_recent_folder_is_forgotten_and_its_unsaved_text_is_named_first() {
    let mut desk = Desk::new();
    files(&desk).put("/w/alone/a.md", "text");
    desk.does(|cx| super::opened_alone(cx, &place("/w/alone")));
    looks(&mut desk);
    let mut window = desk.window();
    let (doc, tab) = (DocId::here(7), TabId::here(1));
    desk.does(|cx| cx.model[Docs].put(doc, place("/w/alone/a.md"), "mine", 3, on_disk(None), tab));
    desk.hears(&mut window);
    desk.asks(&mut window, WorkspaceForget { path: arg("/w/alone") });
    let [Heard::Asks(ask, says, Some(token))] = &desk.heard(&mut window)[..] else { panic!("it asks") };
    assert!(says.contains("a.md has changes that aren't saved"), "{says}");
    let (ask, token): (_, AcceptToken) = (*ask, token.clone());
    assert!(desk.model()[Workspace].recent.get(&place("/w/alone")).is_some());
    desk.asks(&mut window, ConfirmAccept { ask, token });
    desk.hears(&mut window);
    assert!(desk.model()[Workspace].recent.get(&place("/w/alone")).is_none() && desk.model()[Docs].lost_with(tab) == [doc], "the text is still open");
    // Without any it goes at once, and one that isn't there is forgotten already.
    for _ in 0..2 {
        assert!(does(&mut desk, &mut window, WorkspaceForget { path: arg("/w/alone") }).is_ok());
    }
}

// ---- checkouts

fn lists(desk: &mut Desk, who: &mut Someone, path: Option<&str>) -> Result<WorktreeListReply, ErrorCode> {
    does(desk, who, WorktreeList { path: path.map(arg) })
}
fn shows(desk: &mut Desk, who: &mut Someone, base: &str, path: Option<&str>) -> Result<(), ErrorCode> {
    does(desk, who, FileTreeSetRoot { base: Some(arg(base)), path: path.map(arg) }).map(drop)
}
/// v1's `wt_scan_lists_checkouts_and_branches`, as far as git's own files say it: which there are. Everything else git says itself, and
/// nobody says that there is nothing before it did.
#[test]
fn the_checkouts_of_a_repository_are_what_its_files_say() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix", "/w/gone"]);
    disk.delete("/w/gone");
    let [site, _] = projects(&mut desk, ["/w/site", "/w/plain"]);
    let mut window = desk.window();
    let reply = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    let said: Vec<_> = reply.worktrees.iter().map(|it| (it.path.as_str(), it.main)).collect();
    assert_eq!(said, [("/w/site", true), ("/w/fix", false), ("/w/gone", false)]);
    assert_eq!((reply.root.as_str(), reply.base.as_ref().map(|it| it.as_str()), reply.problem), ("/w/site", Some("/w/site"), None));
    assert!(reply.worktrees.iter().all(|it| !it.can_remove && it.git.is_none() && it.work.is_none()));
    assert!(reply.branches.is_empty() && reply.default_branch.is_none());
    assert_eq!((row(&desk, site).branch, row(&desk, site).repository), (None, true));
    // Once it is told, it is there, for as long as the checkout is.
    let on = |branch: &str| WorktreeGit { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: Line::new(branch).ok(), commit: Line::new("a1".repeat(20)).ok() };
    desk.does(|cx| {
        git_says(cx, "/w/fix", 2);
        for (folder, branch) in [("/w/site", "main"), ("/w/fix", "topic")] {
            let of = super::one_checkout(cx.model, &place(folder)).unwrap();
            super::git_says(cx, &of, GitSays::Git(on(branch)));
        }
        assert_eq!(super::one_checkout(cx.model, &place("/w/plain")), None);
    });
    assert_eq!(row(&desk, site).branch.unwrap().as_str(), "main");
    let fix = |desk: &mut Desk, window: &mut Someone| {
        desk.later(Duration::from_secs(3));
        lists(desk, window, Some("/w/site")).unwrap().worktrees.into_iter().find(|it| it.path.as_str() == "/w/fix")
    };
    let is = fix(&mut desk, &mut window).unwrap();
    assert_eq!((is.git, is.work), (Some(on("topic")), Some(changed(2))), "a new list doesn't take it away");
    let before = super::one_checkout(desk.model(), &place("/w/fix")).unwrap();
    disk.delete("/w/site/.git/worktrees/fix");
    assert_eq!(fix(&mut desk, &mut window), None);
    // Another one has its place, and its name: nobody has said anything of that. What git said of the first comes late.
    disk.delete("/w/fix");
    checkout(&disk, "/w/site", "/w/fix", "fix");
    assert!(fix(&mut desk, &mut window).is_some());
    desk.does(|cx| super::git_says(cx, &before, GitSays::Work(changed(9))));
    let is = fix(&mut desk, &mut window).unwrap();
    assert_eq!((is.git, is.work), (None, None));
    assert_eq!(lists(&mut desk, &mut window, Some("/w/plain")), Err(ErrorCode::NotFound), "it is in no repository");
}
/// `worktree-list-that-went-stale-is-shown`. A repository is read once at a time, and not again right away.
#[test]
fn a_list_is_read_again_only_when_somebody_asks_and_something_changed() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(60));
    lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    let asks = |desk: &mut Desk, who: &mut Someone| {
        desk.hears(who);
        desk.asks(who, WorktreeList { path: Some(arg("/w/site")) });
        (desk.is_at_work("Looks {"), desk.heard(who))
    };
    assert_eq!(asks(&mut desk, &mut window), (false, vec![Heard::Done]), "right away");
    checkout(&disk, "/w/site", "/w/new", "new");
    assert_eq!(asks(&mut desk, &mut window), (false, vec![Heard::Done]), "nobody said that anything changed");
    desk.does(|cx| super::changed(cx, &place("/w/elsewhere/a.txt")));
    assert_eq!(asks(&mut desk, &mut window), (false, vec![Heard::Done]));
    // Something in it changed. Nobody looks until somebody asks, and what was known is shown meanwhile.
    desk.does(|cx| super::changed(cx, &place("/w/fix/a.txt")));
    assert!(!desk.is_at_work("Looks {"));
    let known = |desk: &Desk| desk.model()[Workspace].repositories.iter().map(|(_, it)| it.checkouts.len()).collect::<Vec<_>>();
    assert_eq!(known(&desk), [2]);
    let mut browser = desk.browser();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    assert!(!desk.is_at_work("Looks {"));
    assert_eq!(asks(&mut desk, &mut window), (true, vec![Heard::Pending]));
    desk.does(|cx| cx.show_folder(&place("/w/site")));
    let handle = desk.model().engine.handle(&place("/w/site")).unwrap();
    desk.asks(&mut browser, WorktreeList { path: Some(arg(&handle)) });
    assert_eq!(desk.heard(&mut browser), [Heard::Pending]);
    assert_eq!(desk.there.0.borrow().jobs.len(), 1, "it waits for the same look");
    desk.works("Looks {");
    assert_eq!([&mut window, &mut browser].map(|who| desk.answer(who)), [finished(Heard::Done), finished(Heard::Done)]);
    assert_eq!(known(&desk), [3]);
    // It can't be read again: what was known is shown, and that it is old.
    disk.mode("/w", 0);
    desk.later(Duration::from_secs(3));
    desk.does(|cx| super::changed(cx, &place("/w/fix/a.txt")));
    let reply = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert!(reply.worktrees.len() == 3 && reply.problem.unwrap().as_str().contains("out of date"));
    disk.mode("/w", 0o755);
    assert_eq!(lists(&mut desk, &mut window, Some("/w/site")).unwrap().problem, None, "after two seconds");
}
/// v1's `wt_list_from_a_pi_tab_is_its_own_project`, and what everybody else's is.
#[test]
fn without_a_path_it_is_the_folder_of_whoever_asks() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &[]);
    repository(&disk, "/w/other", &[]);
    let mut window = desk.window();
    assert_eq!(lists(&mut desk, &mut window, None), Err(ErrorCode::BadArguments), "nothing is chosen");
    let [site, other] = projects(&mut desk, ["/w/site", "/w/other"]);
    let mut window = desk.window();
    assert_eq!(lists(&mut desk, &mut window, None).unwrap().root.as_str(), "/w/other", "the last that was chosen");
    does(&mut desk, &mut window, ProjectSelect { project: site }).unwrap();
    assert_eq!(lists(&mut desk, &mut window, None).unwrap().root.as_str(), "/w/site");
    assert_eq!(lists(&mut desk, &mut window, Some("/w/other")).unwrap().root.as_str(), "/w/other");
    // An agent's is its session's, whatever is chosen on the screen.
    works(&mut desk, 1, "/w/site", Some(site));
    does(&mut desk, &mut window, ProjectSelect { project: other }).unwrap();
    desk.does(|cx| is_on(cx, AgentId::here(1), site, Level::Free, []));
    let mut agent = desk.program(Token { session: Some(SessionId::here(1)), ..for_agent(1) });
    assert_eq!(lists(&mut desk, &mut agent, None).unwrap().root.as_str(), "/w/site");
    assert!(lists(&mut desk, &mut agent, Some("/w/other")).is_err(), "not another project");
}
/// v1's `wt_files_set_root` and `files_set_root_only_from_a_repository_top`, for whoever sees it.
#[test]
fn a_tree_shows_only_another_checkout_of_its_own_repository() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    repository(&disk, "/w/mono", &["/w/mono-fix"]);
    repository(&disk, HOME, &["/w/dots"]);
    disk.put("/w/mono/pkg/a.txt", "a");
    projects(&mut desk, ["/w/site", "/w/mono/pkg", "/w/dots", &format!("{HOME}/code")]);
    let mut window = desk.window();
    let root = |desk: &Desk, who: &Caller, base: &str| super::tree_root(desk.model(), who, &place(base)).clone();
    for (base, path, why) in [
        ("/w/site", "/w/mono-fix", ErrorCode::NotFound),
        ("/w/site", "/w/nowhere", ErrorCode::NotFound),
        ("/w/site", "/w/site/src", ErrorCode::NotFound),
        ("/w/mono/pkg", "/w/mono", ErrorCode::NotFound),
        ("/w/mono/pkg", "/w/mono-fix", ErrorCode::NotFound),
        ("/w/dots", HOME, ErrorCode::NotFound),
        ("/w/site/src", "/w/fix", ErrorCode::BadArguments),
    ] {
        assert_eq!(shows(&mut desk, &mut window, base, Some(path)), Err(why), "{base} shows {path}");
    }
    let home = format!("{HOME}/code");
    assert_eq!(shows(&mut desk, &mut window, &home, Some(HOME)), Err(ErrorCode::NotFound));
    assert!(desk.model()[Workspace].trees.is_empty());

    assert_eq!(shows(&mut desk, &mut window, "/w/site", Some("/w/fix")), Ok(()));
    let phone = desk.browser();
    let phone = desk.caller(&phone).unwrap();
    assert_eq!([Caller::UserHere {}, phone].map(|who| root(&desk, &who, "/w/site")), [place("/w/fix"), place("/w/site")], "each viewer has their own");
    // It is kept, and goes with the checkout.
    desk.restart(Ends::Killed);
    looks(&mut desk);
    assert_eq!(root(&desk, &Caller::UserHere {}, "/w/site"), place("/w/fix"));
    let mut window = desk.window();
    disk.delete("/w/site/.git/worktrees/fix");
    looks(&mut desk);
    does(&mut desk, &mut window, ProjectRescan {}).unwrap();
    // (its repository was read a moment ago)
    desk.later(Duration::from_secs(2));
    looks(&mut desk);
    assert_eq!(root(&desk, &Caller::UserHere {}, "/w/site"), place("/w/site"));
    // Its own folder, or none, takes the choice back.
    checkout(&disk, "/w/site", "/w/fix", "fix");
    for back in [Some("/w/site"), None] {
        assert_eq!(shows(&mut desk, &mut window, "/w/site", Some("/w/fix")), Ok(()));
        assert_eq!(shows(&mut desk, &mut window, "/w/site", back), Ok(()));
        assert!(desk.model()[Workspace].trees.is_empty());
    }
}
#[test]
pub(crate) fn of_too_many_trees_the_first_shows_its_own_folder_again() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let mut window = desk.window();
    let site = |n: usize| (format!("/w/{n:02}/site"), format!("/w/{n:02}/fix"));
    for n in 0..=TREE_ROOTS_MAX {
        let (site, fix) = site(n);
        repository(&disk, &site, &[&fix]);
        adds(&mut desk, &mut window, &site).unwrap();
        assert_eq!(shows(&mut desk, &mut window, &site, Some(&fix)), Ok(()));
    }
    assert_eq!(desk.model()[Workspace].trees.len(), TREE_ROOTS_MAX);
    let root = |n: usize| super::tree_root(desk.model(), &Caller::UserHere {}, &place(&site(n).0)).clone();
    assert_eq!([root(0), root(1)], [place(&site(0).0), place(&site(1).1)]);
}
#[test]
pub(crate) fn of_a_repository_only_so_many_checkouts_are_known() {
    let mut desk = Desk::new();
    let others: Vec<_> = (0..CHECKOUTS_MAX + 5).map(|n| format!("/w/fix-{n:02}")).collect();
    repository(&files(&desk), "/w/site", &others.iter().map(String::as_str).collect::<Vec<_>>());
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    let reply = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert_eq!((reply.worktrees.len(), reply.worktrees[0].main), (CHECKOUTS_MAX, true), "the main one is always there");
    assert!(reply.problem.unwrap().as_str().contains("more checkouts than are shown"));
}
