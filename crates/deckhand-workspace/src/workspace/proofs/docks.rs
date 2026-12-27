//! What a caller sees after each step of building a dock, a crash or an unsuccessful rollback.

use super::{actions::*, changes::Machine, *};
use DockMethod::*;
use deckhand_protocol::command::{desk::WorktreeRemove, files::*};

fn resource(alias: &str, method: DockMethod, source: &str) -> DockResource {
    DockResource { alias: Line::cleaned(alias), method, source: arg(source), branch: None }
}
fn create(resources: Vec<DockResource>) -> DockCreate {
    DockCreate { name: Some(Line::cleaned("Repair")), resources: Some(resources), recipe: None, open: None }
}
fn list(desk: &mut Desk, who: &mut Someone) -> Vec<DockRow> {
    run(desk, who, DockList { query: None }).unwrap().docks
}
fn remove(row: &DockRow, alias: &str) -> DockRemoveResource {
    DockRemoveResource { dock: row.dock.clone(), alias: Line::cleaned(alias) }
}
#[test]
fn a_live_link_says_so_and_a_recipe_change_needs_another_yes() {
    let (mut desk, mut who, disk) = here();
    disk.put("/w/site/a", "original");
    disk.put("/w/site/b", "replacement");
    let save = |recipe, source| DockRecipeSave { recipe, name: Line::cleaned("Work"), description: None, tools: None, resources: vec![resource("live", Symlink, source)] };
    let recipe = run(&mut desk, &mut who, save(None, "/w/site/a")).unwrap().recipe;
    desk.asks(&mut who, DockCreate { recipe: Some(recipe.clone()), resources: None, name: None, open: None });
    work(&mut desk);
    let (ask, _, token) = desk.question(&mut who).unwrap();
    run(&mut desk, &mut who, save(Some(recipe.clone()), "/w/site/b")).unwrap();
    desk.asks(&mut who, ConfirmAccept { ask, token });
    work(&mut desk);
    assert!(yes(&mut desk, &mut who).contains("original"));
    let dock = end::<DockCreate>(&mut desk, &mut who).unwrap();
    let row = list(&mut desk, &mut who).remove(0);
    let link = &row.resources[0];
    assert!(link.live && link.warning.is_some());
    let linked = format!("{}/live", dock.folder.unwrap());
    assert_eq!(disk.get(&linked).unwrap(), b"replacement");
    run(&mut desk, &mut who, remove(&row, "live")).unwrap();
    assert!(disk.thing(&linked).is_none());
    assert_eq!(disk.get("/w/site/b").unwrap(), b"replacement");
    let add = DockAddResource { dock: dock.dock, resource: resource("copy", Copy, "/w/site") };
    run(&mut desk, &mut who, add).unwrap();
    assert!(!list(&mut desk, &mut who)[0].resources[0].live);
    run(&mut desk, &mut who, DockRecipeDelete { recipe }).unwrap();
    assert!(run(&mut desk, &mut who, DockList { query: None }).unwrap().recipes.is_empty());
}
#[test]
fn the_row_precedes_the_first_act_and_each_kill_leaves_an_account() {
    for method in [Copy, Symlink] {
        for cut in 0..=3 {
            let (mut desk, mut who, disk) = here();
            disk.put("/w/site/a", "original");
            desk.asks(&mut who, create(vec![resource("one", method, "/w/site"), resource("two", method, "/w/site")]));
            desk.works("Resolve");
            if method == Symlink {
                yes(&mut desk, &mut who);
                desk.works("Resolve");
            }
            let mut watcher = desk.browser();
            desk.asks(&mut watcher, DockList { query: None });
            let before = desk.reply::<DockList>(&mut watcher);
            assert!(before.docks[0].unfinished.is_some());
            for _ in 0..cut {
                desk.works("Mount");
            }
            desk.restart(Ends::Killed);
            let mut who = desk.window();
            let row = list(&mut desk, &mut who).remove(0);
            assert_eq!(row.unfinished.is_none(), cut == 3);
            let root = row.folder.as_ref().unwrap();
            for (i, it) in row.resources.iter().enumerate() {
                let at = format!("{root}/{}", it.resource.alias);
                assert_eq!(disk.thing(&at).is_some(), i + 1 < cut);
            }
            assert_eq!(disk.get("/w/site/a").unwrap(), b"original");
        }
    }
}
#[test]
fn rollback_keeps_user_changes_names_them_and_can_be_retried() {
    for change in [false, true] {
        let (mut desk, mut who, disk) = here();
        disk.put("/w/site/a", "original");
        disk.put("/other/b", "source");
        desk.asks(&mut who, create(vec![resource("one", Copy, "/w/site"), resource("two", Copy, "/other")]));
        desk.works("Resolve");
        desk.works("Mount");
        desk.works("Mount");
        let root = desk.model().engine.data().inside("docks/repair").unwrap();
        let mine = root.inside("one/a").unwrap();
        if change {
            disk.put(mine.path(), "user's changes")
        }
        disk.delete("/other");
        assert!(end::<DockCreate>(&mut desk, &mut who).is_err());
        let rows = list(&mut desk, &mut who);
        assert_eq!(rows.len(), usize::from(change));
        if change {
            assert!(rows[0].unfinished.as_ref().unwrap().as_str().contains("one"));
            assert_eq!(disk.get(mine.path()).unwrap(), b"user's changes");
            disk.rename(root.inside("one").unwrap().path(), "/kept");
            desk.asks(&mut who, remove(&rows[0], "one"));
            yes(&mut desk, &mut who);
            end::<DockRemoveResource>(&mut desk, &mut who).unwrap();
            assert_eq!(disk.get("/kept/a").unwrap(), b"user's changes");
        }
        assert!(disk.thing(root.path()).is_none());
    }
}
fn repo() -> Machine {
    Machine::new(|it| {
        it.put("a", "text");
        it.commits("base");
    })
}
fn take(it: &mut Machine, command: WorktreeRemove) -> Result<(), ErrorCode> {
    let mut who = it.desk.window();
    it.desk.watch(&mut who, &[ViewName::Confirmations]);
    it.desk.asks(&mut who, command);
    it.works();
    yes(&mut it.desk, &mut who);
    end::<WorktreeRemove>(&mut it.desk, &mut who).map(drop)
}
#[test]
fn removal_never_forces_a_dirty_or_exclusive_checkout_and_cleanup_needs_a_merge() {
    let mut it = repo();
    it.git("w/site", &["worktree", "add", "-qb", "new", "../new"]);
    it.desk.later(Duration::from_secs(3));
    it.does(WorktreeList { path: Some(it.at("w/site").told().into()) }).unwrap();
    let remove = |clean: bool| WorktreeRemove { path: it.at("w/new").told().into(), unsaved: clean.then(Vec::new) };
    let (normal, clean) = (remove(false), remove(true));
    let path = it.root.join("w/new/a");
    std::fs::write(&path, "mine").unwrap();
    assert_eq!(take(&mut it, normal.clone()).unwrap_err(), ErrorCode::NotNow);
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    it.git("w/new", &["commit", "-qam", "unmerged"]);
    assert_eq!(take(&mut it, clean).unwrap_err(), ErrorCode::NotNow);
    assert!(path.exists());
    take(&mut it, normal).unwrap();
    assert!(!path.exists());
    assert!(it.git("w/site", &["branch", "--list", "new"]).contains("new"));
}

#[test]
fn detached_history_is_not_lost_and_only_cleanup_takes_a_merged_branch() {
    let mut it = repo();
    it.git("w/site", &["worktree", "add", "-q", "--detach", "../detached"]);
    it.git("w/site", &["worktree", "add", "-qb", "merged", "../merged"]);
    it.desk.later(Duration::from_secs(3));
    it.does(WorktreeList { path: Some(it.at("w/site").told().into()) }).unwrap();
    let path = it.root.join("w/detached/a");
    std::fs::write(&path, "exclusive").unwrap();
    it.git("w/detached", &["commit", "-qam", "exclusive"]);
    let normal = WorktreeRemove { path: it.at("w/detached").told().into(), unsaved: None };
    assert_eq!(take(&mut it, normal.clone()).unwrap_err(), ErrorCode::NotNow);
    assert_eq!(std::fs::read(&path).unwrap(), b"exclusive");
    it.git("w/detached", &["tag", "kept"]);
    take(&mut it, normal).unwrap();
    let command = WorktreeRemove { path: it.at("w/merged").told().into(), unsaved: Some(vec![]) };
    take(&mut it, command).unwrap();
    assert!(it.git("w/site", &["branch", "--list", "merged"]).trim().is_empty());
}
#[test]
fn git_mounts_are_recorded_and_undo_removes_only_a_branch_it_made() {
    for (method, existing) in [(Clone, false), (Worktree, false), (Worktree, true)] {
        let mut it = repo();
        let mut who = it.desk.window();
        it.desk.watch(&mut who, &[ViewName::Confirmations]);
        let mut spec = resource("git", method, it.at("w/site").told().as_str());
        if method == Worktree {
            spec.branch = Some(Line::cleaned("made"));
            if existing {
                it.git("w/site", &["branch", "made"]);
            }
        } else {
            // A submodule with no repository: a recursive clone would fail.
            it.put(".gitmodules", "[submodule \"dep\"]\npath = dep\nurl = ../absent\n");
            let head = it.git("w/site", &["rev-parse", "HEAD"]);
            it.git("w/site", &["add", ".gitmodules"]);
            it.git("w/site", &["update-index", "--add", "--cacheinfo", &format!("160000,{},dep", head.trim())]);
            it.git("w/site", &["commit", "-qm", "submodule"]);
        }
        let other = it.at("w/other");
        std::fs::create_dir(other.path()).unwrap();
        it.desk.asks(&mut who, create(vec![spec, resource("last", Copy, other.told().as_str())]));
        it.desk.works("Resolve");
        if method == Worktree {
            yes(&mut it.desk, &mut who);
            it.desk.works("Resolve");
        }
        it.desk.works("Mount");
        it.desk.works("Mount");
        let root = it.desk.model().engine.data().inside("docks/repair").unwrap();
        assert_eq!(std::fs::read(root.inside("git/a").unwrap().path()).unwrap(), b"text");
        std::fs::remove_dir(other.path()).unwrap();
        assert!(end::<DockCreate>(&mut it.desk, &mut who).is_err());
        assert!(list(&mut it.desk, &mut who).is_empty());
        assert!(!root.path().exists());
        assert_eq!(it.git("w/site", &["branch", "--list", "made"]).contains("made"), existing);
    }
}

#[test]
fn recipes_can_wait_for_sources_and_a_committed_dock_survives_a_failed_open() {
    use deckhand_protocol::command::library::{Inherited, ToolChoice};
    let (mut desk, mut who, disk) = here();
    let template = DockRecipeSave {
        name: Line::cleaned("Future"),
        description: None,
        recipe: None,
        tools: Some(vec![ToolChoice { tool: Line::cleaned("missing"), set: Inherited::On }]),
        resources: vec![resource("one", Copy, "/later")],
    };
    for alias in ["..", "a/b", ".git", "--bad", "bad name", "ONE"] {
        let mut wrong = template.clone();
        wrong.resources.push(resource(alias, Copy, "/another"));
        assert_eq!(run(&mut desk, &mut who, wrong).unwrap_err(), ErrorCode::BadArguments);
    }
    let recipe = run(&mut desk, &mut who, template).unwrap().recipe;
    let create = DockCreate { name: None, recipe: Some(recipe), resources: None, open: Some(true) };
    assert_eq!(run(&mut desk, &mut who, create.clone()).unwrap_err(), ErrorCode::NotFound);
    disk.put("/later/yes", "source");
    disk.put("/later/.env", "private");
    desk.asks(&mut who, create);
    for job in ["Resolve", "Mount", "Mount"] {
        desk.works(job)
    }
    let at = desk.model().engine.data().inside("docks/future").unwrap();
    assert!(disk.get(at.inside("one/.env").unwrap().path()).is_none());
    disk.rename(at.path(), "/moved");
    let got = end::<DockCreate>(&mut desk, &mut who).unwrap();
    assert!(got.project.is_none());
    assert_eq!(got.missing.unwrap(), [Line::cleaned("missing")]);
    assert_eq!(disk.get("/moved/one/yes").unwrap(), b"source");
    assert!(list(&mut desk, &mut who)[0].unfinished.is_none());
}

#[test]
fn every_kind_of_mount_is_named_across_failure_and_restart() {
    for method in [Clone, Worktree, Copy, Symlink] {
        let mut it = repo();
        let mut who = it.desk.window();
        it.desk.watch(&mut who, &[ViewName::Confirmations]);
        let source = it.at("w/site");
        let request = create(vec![resource("mounted", method, source.told().as_str()), resource("tail", Copy, source.told().as_str())]);
        it.desk.asks(&mut who, request);
        it.desk.works("Resolve");
        if matches!(method, Worktree | Symlink) {
            yes(&mut it.desk, &mut who);
            it.desk.works("Resolve");
        }
        it.desk.works("Mount");
        it.desk.works("Mount");
        it.desk.restart(Ends::Killed);
        it.is_there_again();
        let mut who = it.desk.window();
        let row = list(&mut it.desk, &mut who).remove(0);
        assert!(row.unfinished.is_some());
        let mount = &row.resources[0];
        assert_eq!(mount.live, matches!(method, Worktree | Symlink));
        assert_eq!(mount.warning.is_some(), mount.live);
        let at = Place::new(mount.at.as_ref().unwrap().as_str()).unwrap();
        assert_eq!(std::fs::read(at.inside("a").unwrap().path()).unwrap(), b"text");
        it.desk.asks(&mut who, remove(&row, "mounted"));
        yes(&mut it.desk, &mut who);
        end::<DockRemoveResource>(&mut it.desk, &mut who).unwrap();
        assert!(!at.path().exists());
        assert_eq!(std::fs::read(source.inside("a").unwrap().path()).unwrap(), b"text");
    }
}

#[test]
fn checkout_consent_is_not_transferable_to_another_branch() {
    let mut it = repo();
    it.git("w/site", &["worktree", "add", "-qb", "before", "../new"]);
    it.desk.later(Duration::from_secs(3));
    it.does(WorktreeList { path: Some(it.at("w/site").told().into()) }).unwrap();
    let mut who = it.desk.window();
    let command = WorktreeRemove { path: it.at("w/new").told().into(), unsaved: Some(vec![]) };
    it.desk.asks(&mut who, command);
    it.works();
    it.git("w/new", &["checkout", "-qb", "after"]);
    assert!(yes(&mut it.desk, &mut who).contains("before"));
    it.works();
    assert!(it.root.join("w/new").exists());
    assert!(yes(&mut it.desk, &mut who).contains("after"));
    end::<WorktreeRemove>(&mut it.desk, &mut who).unwrap();
    assert!(it.git("w/site", &["branch", "--list", "before"]).contains("before"));
}

#[test]
fn reveal_is_only_for_the_exact_dock_and_the_list_hides_paths_elsewhere() {
    use crate::workspace::{For, bounds};
    let (mut desk, mut who, disk) = here();
    disk.put("/w/site/a", "mine");
    let done = run(&mut desk, &mut who, create(vec![resource("one", Copy, "/w/site")])).unwrap();
    let root = place(done.folder.unwrap().as_str());
    let look = |at: &Place| bounds(desk.model(), &Caller::UserHere {}, at, For::Reveal)?.look(&mut disk.files());
    assert!(look(&root).is_ok());
    assert!(look(&root.inside("one").unwrap()).is_err());
    disk.rename(root.path(), "/away");
    disk.link(root.path(), "/w/site");
    assert!(look(&root).is_err());
    let mut browser = desk.browser();
    let row = list(&mut desk, &mut browser).remove(0);
    assert!(row.folder.is_none() && row.resources[0].at.is_none());
    assert!(!row.resources[0].resource.source.as_str().starts_with('/'));
}
#[test]
fn the_shared_deadline_keeps_time_for_undo() {
    let (mut desk, mut who, disk) = here();
    disk.put("/w/site/a", "mine");
    desk.asks(&mut who, create(vec![resource("one", Copy, "/w/site"), resource("two", Copy, "/w/site")]));
    desk.works("Resolve");
    desk.works("Mount");
    desk.later(Duration::from_secs(111));
    desk.works("Mount");
    assert!(end::<DockCreate>(&mut desk, &mut who).is_err());
    assert!(list(&mut desk, &mut who).is_empty());
    assert_eq!(disk.get("/w/site/a").unwrap(), b"mine");
}

#[test]
fn a_failed_receipt_commit_never_authorizes_removing_an_unknown_item() {
    let (mut desk, mut who, disk) = here();
    disk.put("/w/site/a", "original");
    desk.asks(&mut who, create(vec![resource("one", Copy, "/w/site")]));
    desk.works("Resolve");
    desk.works("Mount");
    let world = desk.there.clone();
    disk.meanwhile(0, move |_| world.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "No room for the receipt.")));
    desk.works("Mount");
    desk.there.0.borrow_mut().trouble = None;
    desk.restart(Ends::Killed);
    let mut who = desk.window();
    let row = list(&mut desk, &mut who).remove(0);
    assert!(row.unfinished.is_some());
    let file = format!("{}/one/a", row.folder.as_ref().unwrap());
    assert_eq!(disk.get(&file).unwrap(), b"original");
    disk.put(&file, "mine");
    desk.asks(&mut who, remove(&row, "one"));
    yes(&mut desk, &mut who);
    assert_eq!(end::<DockRemoveResource>(&mut desk, &mut who).unwrap_err(), ErrorCode::Interrupted);
    assert_eq!(disk.get(&file).unwrap(), b"mine");
    assert!(list(&mut desk, &mut who)[0].unfinished.is_some());
}
