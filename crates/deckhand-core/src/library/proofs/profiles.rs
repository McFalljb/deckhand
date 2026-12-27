//! Profiles from commands to the disk and back, and to the start of an agent.

use super::*;
use crate::ledger::testing::{one, rests, undoes};
use deckhand_protocol::{
    command::{desk::ConfirmAccept, library::*},
    text::{Sha256, Text},
    view::Asked,
    which::{OrAll, ThesePlaces},
};

const ALL: ProfileScope = ProfileScope::Everywhere(ProfileEverywhere {});
fn here(project: ProjectId) -> ProfileScope {
    ProfileScope::Project(ProfileInProject { project })
}
fn write<C: CommandArgs>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.hears(who);
    desk.asks(who, command);
    rests(desk);
    answer::<C>(desk, who).expect("the change is over")
}
fn edit(desk: &mut Desk, who: &mut Someone, role: &str) -> ProfileRow {
    asks(desk, who, AgentProfileList { edit: Some(line(role)) }).unwrap().profiles.remove(0)
}
fn set(role: &str, hash: Option<Sha256>) -> AgentProfileSet {
    AgentProfileSet { role: line(role), scope: ALL, fields: None, reset: None, text: None, hash }
}
fn create(role: &str) -> AgentProfileCreate {
    let fields = ProfileFields { harnesses: Some(OrAll::ALL), model: Some(line("mine")), ..ProfileFields::default() };
    AgentProfileCreate { role: line(role), scope: ALL, fields: Some(fields), template: Some(line("security-auditor")), body: None }
}
fn archive(role: &str, archived: bool) -> AgentProfileArchive {
    AgentProfileArchive { role: line(role), scope: ALL, archived, hash: None }
}
fn saved(desk: &Desk, name: &str) -> String {
    String::from_utf8(files(desk).get(profile_file(name)).unwrap()).unwrap()
}

#[test]
fn starting_points_can_be_edited_switched_off_and_set_back() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let all = profiles_of(&mut desk, &mut user);
    assert_eq!(roles(&all), ["worker", "reviewer", "researcher", "simplifier"]);
    assert!(all.profiles.iter().all(|it| it.builtin && !it.customized && it.fields.model == Some(line("inherit")) && it.fields.mcp_servers.is_none()));
    assert_eq!(all.profiles[2].fields.background, Some(true));
    let row = edit(&mut desk, &mut user, "reviewer");
    assert!(row.read_only && row.fields.other_provider == Some(true));
    assert_eq!(row.text, row.default_text);
    let default = row.default_text.unwrap();
    let seed = AgentProfileSet { text: Some(default.clone()), ..set("reviewer", row.hash) };
    let hash = write(&mut desk, &mut user, seed.clone()).unwrap().hash;
    assert_eq!(write(&mut desk, &mut user, seed).unwrap_err().code(), ErrorCode::Stale);
    assert!(!edit(&mut desk, &mut user, "reviewer").customized);
    let fields = ProfileFields { mode: Some(line("writer")), other_provider: Some(false), mcp_servers: Some(vec![]), ..ProfileFields::default() };
    let change = AgentProfileSet { fields: Some(fields), ..set("reviewer", hash) };
    write(&mut desk, &mut user, change.clone()).unwrap();
    assert_eq!(write(&mut desk, &mut user, change).unwrap_err().code(), ErrorCode::Stale);
    let row = edit(&mut desk, &mut user, "reviewer");
    assert!(row.customized && !row.read_only && row.problems.is_empty());
    assert_eq!(row.fields.mcp_servers, Some(vec![]));
    let is_on = |desk: &Desk, name| profile(desk.model(), &harness("pi"), None, None, &line(name)).is_ok();
    write(&mut desk, &mut user, archive("reviewer", true)).unwrap();
    assert!(!is_on(&desk, "reviewer"));
    write(&mut desk, &mut user, archive("reviewer", false)).unwrap();
    assert!(!edit(&mut desk, &mut user, "reviewer").read_only);
    let reset = AgentProfileSet { reset: Some(true), ..set("reviewer", row.hash) };
    write(&mut desk, &mut user, reset).unwrap();
    let again = AgentProfileSet { reset: Some(true), ..set("reviewer", None) };
    assert!(write(&mut desk, &mut user, again).unwrap().change.is_none());
    assert_eq!(edit(&mut desk, &mut user, "reviewer").text, Some(default));
    assert!(files(&desk).get(profile_file("reviewer")).is_none());
    assert!(!is_on(&desk, "explorer"));
    assert!(edit(&mut desk, &mut user, "explorer").default_text.is_some());
    write(&mut desk, &mut user, archive("explorer", false)).unwrap();
    let explorer = edit(&mut desk, &mut user, "explorer");
    assert!(explorer.read_only && is_on(&desk, "explorer"));
    write(&mut desk, &mut user, AgentProfileSet { reset: Some(true), ..set("explorer", explorer.hash) }).unwrap();
    assert!(!is_on(&desk, "explorer"));
}

#[test]
fn a_new_version_replaces_only_unedited_text() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let old = "---\nmode: writer\n---\nBefore.";
    let hash = crate::ledger::Image::of_text(old.as_bytes()).hash();
    let seeded = old.replace("writer", &format!("writer\ndeckhandBase: {hash}"));
    files(&desk).put(profile_file("worker"), &*seeded);
    let row = edit(&mut desk, &mut user, "worker");
    assert!(!row.customized && row.text == row.default_text);
    let mine = seeded.replace("Before.", "Mine.");
    files(&desk).put(profile_file("worker"), &*mine);
    let row = edit(&mut desk, &mut user, "worker");
    assert!(row.customized && row.problems.iter().any(|it| it.as_str().contains("newer") && it.as_str().contains(" + ")));
    assert_eq!(row.text.unwrap().as_str(), mine);
    assert!(!row.default_text.unwrap().as_str().contains("Mine."));
    assert_eq!(saved(&desk, "worker"), mine);
}

#[test]
fn changing_a_field_keeps_every_other_byte_and_never_repairs_a_mode_to_writer() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let raw = "---\r\n# first\r\nname: 'Art' # stays\r\nfuture: |\r\n  one\r\n  two\r\nmode: writr\r\nmodel: old # same\r\n---\r\nDo it.\r\n";
    files(&desk).put(profile_file("art"), raw);
    let row = edit(&mut desk, &mut user, "art");
    assert_eq!(row.text.unwrap().as_str(), raw);
    assert!(row.read_only && !row.problems.is_empty());
    let change = AgentProfileSet { fields: Some(ProfileFields { model: Some(line("new")), ..ProfileFields::default() }), ..set("art", row.hash) };
    write(&mut desk, &mut user, change).unwrap();
    assert_eq!(saved(&desk, "art"), raw.replace("old", "new"));
    assert_eq!(profile(desk.model(), &harness("pi"), None, None, &line("art")).unwrap().fields.mode, Some(line("read-only")));
    let whole = "---\r\n# keys stay\r\nmode: read-only\r\n---\r\nA\0B";
    let replace = AgentProfileSet { text: Some(Text::new(whole).unwrap()), ..set("art", None) };
    let result = write(&mut desk, &mut user, replace).unwrap();
    assert_eq!(saved(&desk, "art"), whole.replace('\0', ""));
    undoes(&mut desk, &mut user, one(result.change.unwrap())).unwrap();
    assert_eq!(saved(&desk, "art"), raw.replace("old", "new"));
    for mode in ["", "[]", "writer\nmode: writer"] {
        files(&desk).put(profile_file("art"), raw.replace("writr", mode));
        assert!(edit(&mut desk, &mut user, "art").read_only);
    }
}

#[test]
fn templates_clone_and_a_projects_own_are_visible_only_where_they_belong() {
    let (mut desk, [site, _, other]) = a_desk();
    let mut user = desk.window();
    let all = profiles_of(&mut desk, &mut user);
    assert!(all.templates.iter().any(|it| it.template.as_str() == "security-auditor"));
    for role in ["worker", "-bad", "a/b", &"z".repeat(65)] {
        assert!(write(&mut desk, &mut user, create(role)).is_err());
    }
    let made = write(&mut desk, &mut user, create("audit")).unwrap();
    assert!(write(&mut desk, &mut user, create("audit")).is_err());
    let row = edit(&mut desk, &mut user, "audit");
    assert!(row.read_only && row.fields.model == Some(line("mine")) && row.hash == made.hash);
    let copy = AgentProfileClone { role: line("audit"), scope: here(site), from: line("worker"), from_scope: ALL };
    for wrong in [AgentProfileClone { role: line("explorer"), ..copy.clone() }, AgentProfileClone { scope: here(ProjectId::here(999)), ..copy.clone() }] {
        assert!(write(&mut desk, &mut user, wrong).is_err());
    }
    let made = write(&mut desk, &mut user, copy).unwrap();
    assert!(String::from_utf8(files(&desk).get(format!("{SITE}/.deckhand/agents/audit.md")).unwrap()).unwrap().contains("name: audit"));
    let mut a = an_agent(&mut desk, 1, Some(site), &PI);
    let mut b = an_agent(&mut desk, 2, Some(other), &PI);
    assert!(!edit(&mut desk, &mut a, "audit").read_only && edit(&mut desk, &mut b, "audit").read_only);
    let fields = ProfileFields { projects: Some(OrAll::This(ThesePlaces { projects: Some(vec![site].try_into().unwrap()), folders: None })), ..ProfileFields::default() };
    let change = AgentProfileSet { scope: here(site), fields: Some(fields), ..set("audit", made.hash) };
    let new = write(&mut desk, &mut user, change).unwrap();
    let remove = AgentProfileRemove { scope: here(site), role: line("audit"), hash: made.hash };
    assert_eq!(write(&mut desk, &mut user, remove.clone()).unwrap_err().code(), ErrorCode::Stale);
    write(&mut desk, &mut user, AgentProfileRemove { hash: new.hash, ..remove }).unwrap();
    assert!(edit(&mut desk, &mut a, "audit").read_only);
}

#[test]
fn archiving_holds_delivery_and_undo_leaves_both_copies() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    files(&desk).put(profile_file("art"), "Mine.");
    let mut agent = an_agent(&mut desk, 1, None, &PI);
    assert!(roles(&profiles_of(&mut desk, &mut agent)).contains(&"art"));
    desk.asks(&mut user, archive("art", true));
    reads(&mut desk);
    assert!(desk.is_at_work("Prepare"));
    assert!(profile(desk.model(), &harness("pi"), None, None, &line("art")).is_err());
    rests(&mut desk);
    let id = answer::<AgentProfileArchive>(&mut desk, &mut user).unwrap().unwrap().change.unwrap();
    assert!(edit(&mut desk, &mut user, "art").archived.is_some());
    assert!(!roles(&profiles_of(&mut desk, &mut agent)).contains(&"art"));
    undoes(&mut desk, &mut user, one(id)).unwrap();
    assert!(profile(desk.model(), &harness("pi"), None, None, &line("art")).is_ok());
    assert_eq!(saved(&desk, "art"), "Mine.");
    assert_eq!(saved(&desk, ".archived/art"), "Mine.");
    assert!(write(&mut desk, &mut user, archive("art", false)).is_err());
    assert_eq!(saved(&desk, ".archived/art"), "Mine.");
}

#[test]
fn purge_is_only_of_the_archive_the_user_approved() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Confirmations]);
    let disk = files(&desk);
    disk.put(profile_file("art"), "First.");
    disk.has_room(Some(0));
    assert!(write(&mut desk, &mut user, archive("art", true)).is_err());
    assert_eq!(saved(&desk, "art"), "First.");
    assert!(disk.get(profile_file(".archived/art")).is_none());
    disk.has_room(None);
    write(&mut desk, &mut user, archive("art", true)).unwrap();
    for stale in [true, false] {
        let _ = edit(&mut desk, &mut user, "art");
        desk.asks(&mut user, AgentProfilePurge { role: line("art"), scope: ALL });
        desk.hears(&mut user);
        let (&ask, question) = user.views.views().confirmations.as_ref().unwrap().0.iter().next().unwrap();
        let Asked::Confirm(it) = &question.asked else { panic!() };
        assert!(it.summary.as_str().contains("undo"));
        let accept = ConfirmAccept { ask, token: it.token.clone().unwrap() };
        if stale {
            disk.put(profile_file(".archived/art"), "Changed.");
        }
        desk.asks(&mut user, accept);
        rests(&mut desk);
        assert_eq!(disk.get(profile_file(".archived/art")).is_some(), stale);
        if stale {
            assert_eq!(saved(&desk, ".archived/art"), "Changed.");
        }
    }
}

#[test]
fn no_link_below_the_main_folder_or_late_edit_can_redirect_a_save() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.rename(main_folder(""), "/real/notes");
    disk.link(main_folder(""), "/real/notes");
    let change = AgentProfileSet { text: Some(Text::new("Review.").unwrap()), ..set("worker", None) };
    write(&mut desk, &mut user, change.clone()).unwrap();
    let at = "/real/notes/instructions/agents/worker.md";
    let before = disk.get(at).unwrap();
    for raw in ["Not the text.".into(), "a".repeat(65537)] {
        let save = AgentProfileSet { text: Some(Text::new(raw).unwrap()), ..change.clone() };
        desk.asks(&mut user, save);
        reads(&mut desk);
        if desk.is_at_work("Prepare") {
            disk.put(at, "Elsewhere.");
        }
        rests(&mut desk);
        assert!(answer::<AgentProfileSet>(&mut desk, &mut user).unwrap().is_err());
        assert_eq!(disk.get(at).unwrap(), b"Elsewhere.");
    }
    disk.put("/w/outside", before.clone());
    disk.delete(at);
    disk.link(at, "/w/outside");
    for command in [change, AgentProfileSet { reset: Some(true), ..set("worker", None) }] {
        assert!(write(&mut desk, &mut user, command).is_err());
    }
    assert_eq!(disk.get("/w/outside").unwrap(), before);
}

#[test]
fn archived_problem_restores_cold_purge_scans_and_archive_undo_keeps_ledger_consistent() {
    use deckhand_protocol::command::library::LedgerCheck;
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Confirmations]);
    let disk = files(&desk);
    // 1. A profile with a pre-existing tolerated frontmatter problem can be archived and restored.
    disk.put(profile_file("quirky"), "---\nmode: writr\n---\nKeep me.\n");
    write(&mut desk, &mut user, archive("quirky", true)).unwrap();
    write(&mut desk, &mut user, archive("quirky", false)).unwrap();
    assert_eq!(saved(&desk, "quirky"), "---\nmode: writr\n---\nKeep me.\n");
    // 2. Archive -> restore -> archive -> undo archive keeps prior restore covered (no false LedgerCheck external change).
    disk.put(profile_file("art"), "Mine.");
    let c1 = write(&mut desk, &mut user, archive("art", true)).unwrap().change.unwrap();
    let c2 = write(&mut desk, &mut user, archive("art", false)).unwrap().change.unwrap();
    let c3 = write(&mut desk, &mut user, archive("art", true)).unwrap().change.unwrap();
    assert_ne!(c1, c3);
    undoes(&mut desk, &mut user, one(c3)).unwrap();
    assert_eq!(saved(&desk, "art"), "Mine.");
    assert_eq!(saved(&desk, ".archived/art"), "Mine.");
    desk.asks(&mut user, LedgerCheck { kind: None, path: None });
    rests(&mut desk);
    let checked = answer::<LedgerCheck>(&mut desk, &mut user).unwrap().unwrap();
    assert!(checked.changed_outside.is_empty(), "retained archive must not look externally modified: {:?}", checked.changed_outside);
    assert!(undoes(&mut desk, &mut user, one(c2)).is_err(), "earlier restore must remain covered by undo of second archive");
    // 3. Cold AgentProfilePurge before any list triggers a scan so the next attempt warns and purges.
    let (mut cold, _) = a_desk();
    let mut u2 = cold.window();
    cold.watch(&mut u2, &[ViewName::Confirmations]);
    files(&cold).put(profile_file(".archived/gone"), "Old.");
    cold.asks(&mut u2, AgentProfilePurge { role: line("gone"), scope: ALL });
    rests(&mut cold);
    assert_eq!(answer::<AgentProfilePurge>(&mut cold, &mut u2).unwrap().unwrap_err().code(), ErrorCode::Stale);
    cold.asks(&mut u2, AgentProfilePurge { role: line("gone"), scope: ALL });
    cold.hears(&mut u2);
    let (&ask, question) = u2.views.views().confirmations.as_ref().unwrap().0.iter().next().unwrap();
    let Asked::Confirm(it) = &question.asked else { panic!() };
    let accept = ConfirmAccept { ask, token: it.token.clone().unwrap() };
    cold.asks(&mut u2, accept);
    rests(&mut cold);
    assert!(files(&cold).get(profile_file(".archived/gone")).is_none());
}
