//! A preview approves only these physical objects. A refusal leaves both sides alone.
use super::{
    skills::{run, run_with_confirm},
    *,
};
use crate::ledger::testing::{one, rests, undoes};
use deckhand_protocol::{
    command::library::{AgentProfileAdopt, GrantUndoGroup, LedgerList, LibraryAdoptionPurge, LibraryAdoptionRestore, LibraryAdoptions, ProfileEverywhere, ProfileScope, ProposalApprove, SkillAdopt},
    text::FileArg,
    which::{FromSource, OrAll},
};
use std::{fs, os::unix::fs::symlink};

fn all() -> SkillAdopt {
    SkillAdopt { which: OrAll::ALL, scope: OrAll::ALL, digest: None, name: None, archive_source: Some(true), links_too: Some(true), except: None }
}
fn native(name: &str) -> String {
    format!("{HOME}/.claude/skills/{name}")
}

#[test]
fn identity_links_and_all_or_no_admission() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let src = native("lint");
    let marker = format!("{src}/SKILL.md");
    let bytes = a_skill("lint", "");
    disk.put(&marker, bytes.clone());
    let mut cmd = all();
    let before = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert!(!before.done && before.items.len() == 1 && disk.get(&marker).is_some());
    cmd.digest = Some(before.digest);
    disk.rename(&src, "/w/moved");
    disk.folder(&src);
    disk.rename("/w/moved/SKILL.md", &marker);
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap_err().code(), ErrorCode::Stale);
    for path in ["/w/project/.deckhand/skills", main_folder("skills").as_str(), testing::setup().data.path().to_str().unwrap()] {
        let mut folders = the_folders();
        folders.own[0].skills.push(place(path));
        desk.does(|cx| reads_from(cx, folders));
        disk.put(format!("{path}/other/SKILL.md"), a_skill("other", ""));
        let mut foreign = all();
        foreign.which = OrAll::This(FromSource { source: FileArg::new(format!("{path}/other")).unwrap() });
        assert!(run(&mut desk, &mut user, foreign).is_err());
    }
    desk.does(|cx| reads_from(cx, the_folders()));
    disk.link(format!("{}/SKILL.md", native("tainted")), &marker);
    let why = run(&mut desk, &mut user, all()).unwrap();
    assert!(why.items.iter().any(|it| it.failed.is_some()));
    cmd.digest = Some(why.digest);
    assert!(run(&mut desk, &mut user, cmd).is_err());
    assert!(disk.get(&marker).is_some() && disk.get(skill_file("lint")).is_none());
}

#[test]
fn identity_of_deckhands_files_is_never_queried_as_a_harness_root() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    // Even a broken root in the private tree does not get opened or prevent reviewing the other harnesses.
    let private = "/w/other/.deckhand/skills";
    disk.link(private, "/absent");
    let mut folders = the_folders();
    folders.own[0].skills.push(place(private));
    desk.does(|cx| reads_from(cx, folders));
    disk.put(format!("{}/SKILL.md", native("ship")), a_skill("ship", ""));
    let review = run(&mut desk, &mut user, all()).unwrap();
    assert_eq!(review.items.len(), 1);
    assert_eq!(review.items[0].name, line("ship"));
}

#[test]
fn group_undo_and_committed_prefix() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    for name in ["a", "b", "c"] {
        disk.put(format!("{}/SKILL.md", native(name)), a_skill(name, ""));
    }
    let mut cmd = all();
    cmd.digest = Some(run(&mut desk, &mut user, cmd.clone()).unwrap().digest);
    desk.asks(&mut user, cmd);
    desk.works("Inspect");
    disk.put(skill_file("b"), "somebody else");
    rests(&mut desk);
    let prefix = answer::<SkillAdopt>(&mut desk, &mut user).unwrap().unwrap();
    assert!(!prefix.done && prefix.items[0].archived && prefix.items[1].failed.is_some() && !prefix.items[2].archived);
    assert_eq!(disk.get(skill_file("b")).unwrap(), b"somebody else");
    assert!(disk.thing(native("b")).is_some() && disk.thing(native("c")).is_some());
    undoes(&mut desk, &mut user, one(prefix.change.unwrap())).unwrap();
    let mut cmd = all();
    cmd.digest = Some(run(&mut desk, &mut user, cmd.clone()).unwrap().digest);
    let ok = run(&mut desk, &mut user, cmd).unwrap();
    assert!(ok.done && ok.items[1].skipped.is_some());
    let group = ok.change.unwrap();
    let changes = run(&mut desk, &mut user, LedgerList { kind: None, limit: None, after: None }).unwrap();
    assert_eq!(changes.changes.iter().filter(|it| it.group == Some(group)).count(), 2);
    let back = run(&mut desk, &mut user, GrantUndoGroup { group }).unwrap();
    assert_eq!(back.undone.len(), 2);
    assert!(disk.thing(native("a")).is_some() && disk.thing(native("c")).is_some());
}

#[test]
fn real_skill_restore_conflict_and_confirmed_purge() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join(&HOME[1..]);
    let mut desk = Desk::on_this_machine(&root);
    let mut user = desk.window();
    let src = home.join("native/skills/ship");
    let link = home.join("native/skills/other");
    let copy = home.join("Deckhand/skills/ship");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("SKILL.md"), a_skill("ship", "")).unwrap();
    fs::write(src.join("guide"), "notes").unwrap();
    symlink("ship", &link).unwrap();
    let mut folders = the_folders();
    folders.skills = Some(place(copy.parent().unwrap().to_str().unwrap()));
    folders.own = vec![Own { skills: vec![place(src.parent().unwrap().to_str().unwrap())], profiles: vec![], ..own("pi", None, "native") }];
    desk.does(|cx| reads_from(cx, folders));
    let adopt = |desk: &mut Desk, user: &mut Someone| {
        let mut cmd = all();
        cmd.which = OrAll::This(FromSource { source: FileArg::new(src.to_str().unwrap()).unwrap() });
        let preview = run(desk, user, cmd.clone()).unwrap();
        assert_eq!(preview.items[0].links_removed.as_ref().unwrap().len(), 1);
        cmd.digest = Some(preview.digest);
        let reply = run(desk, user, cmd).unwrap();
        assert!(reply.done && reply.items[0].archived);
        assert!(!src.exists() && !link.is_symlink());
        assert_eq!(fs::read(copy.join("guide")).unwrap(), b"notes");
        reply.items[0].backup.clone().unwrap()
    };
    let backup = adopt(&mut desk, &mut user);
    let listed = run(&mut desk, &mut user, LibraryAdoptions {}).unwrap();
    assert_eq!(listed.backups[0].backup, backup);
    assert!(listed.backups[0].archived);
    let back = LibraryAdoptionRestore { backup, remove_copy: Some(true), overwrite: Some(true) };
    fs::write(&link, "someone else").unwrap();
    assert!(run(&mut desk, &mut user, back.clone()).is_err());
    assert!(copy.exists() && !src.exists());
    assert_eq!(fs::read(&link).unwrap(), b"someone else");
    fs::remove_file(&link).unwrap();
    fs::create_dir(&src).unwrap();
    assert!(run(&mut desk, &mut user, back.clone()).is_err());
    fs::remove_dir(&src).unwrap();
    let marker = copy.join("SKILL.md");
    let saved = fs::read(&marker).unwrap();
    for changed in [a_skill("ship", "locked: true\n"), "---\nname: unfinished".into(), a_skill("ship", "version: 2\n")] {
        fs::write(&marker, &changed).unwrap();
        assert!(run(&mut desk, &mut user, back.clone()).is_err());
        assert_eq!(fs::read(&marker).unwrap(), changed.as_bytes());
        assert!(!src.exists() && !link.is_symlink());
    }
    fs::write(marker, saved).unwrap();
    run(&mut desk, &mut user, back).unwrap();
    assert!(src.exists() && link.is_symlink() && !copy.exists());
    // Even an unchanged installed copy is the user's to keep if it arrived locked.
    fs::write(src.join("SKILL.md"), a_skill("ship", "locked: true\n")).unwrap();
    let backup = adopt(&mut desk, &mut user);
    let locked = LibraryAdoptionRestore { backup: backup.clone(), remove_copy: Some(true), overwrite: Some(true) };
    assert_eq!(run(&mut desk, &mut user, locked).unwrap_err().code(), ErrorCode::Stale);
    assert!(copy.exists() && !src.exists());
    let kept = home.join(".local/share/deckhand/v2/adoptions").join(backup.to_string());
    assert!(kept.join("SKILL.md").is_file());
    let purge = LibraryAdoptionPurge { backup: backup.clone() };
    desk.asks(&mut user, purge.clone());
    let (ask, _, _) = desk.question(&mut user).unwrap();
    desk.asks(&mut user, deckhand_protocol::command::desk::ConfirmCancel { ask });
    rests(&mut desk);
    assert!(kept.join("guide").is_file());
    let (warning, answer) = run_with_confirm(&mut desk, &mut user, purge, true);
    assert!(warning.unwrap().contains("undone"));
    answer.unwrap();
    assert!(copy.exists() && !home.join(".local/share/deckhand/v2/adoptions").join(backup.to_string()).exists());
    assert!(!run(&mut desk, &mut user, LibraryAdoptions {}).unwrap().backups.iter().any(|it| it.backup == backup));
    assert!(run(&mut desk, &mut user, LibraryAdoptionRestore { backup, remove_copy: None, overwrite: None }).is_err());
}

#[test]
fn profile_tools_and_no_redirect_on_restore() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let folder = format!("{HOME}/.claude/agents");
    let src = format!("{folder}/scribe.md");
    let original = "---\nname: scribe\ndescription: notes\ntools: Read, Grep\n# keep\ndisallowedTools: \"Write, Edit\"\neffort: high # a comment\n---\nWrite notes.\n";
    disk.put(&src, original);
    disk.put(format!("{folder}/tutor.md"), original.replace("\"Write, Edit\"", "[Write, Edit]"));
    disk.put(format!("{folder}/writer.md"), original.replace("\"Write, Edit\"", "\"Write\", \"Edit\""));
    let mut cmd = AgentProfileAdopt { which: OrAll::ALL, scope: ProfileScope::Everywhere(ProfileEverywhere {}), role: None, archive_source: Some(true), digest: None };
    cmd.digest = Some(run(&mut desk, &mut user, cmd.clone()).unwrap().digest);
    let installed = run(&mut desk, &mut user, cmd).unwrap();
    let backup = installed.items[0].backup.clone().unwrap();
    let copy = String::from_utf8(disk.get(profile_file("scribe")).unwrap()).unwrap();
    assert!(copy.contains("tools: Read, Grep\n# keep"));
    let profiles = profiles_of(&mut desk, &mut user).profiles;
    for name in ["scribe", "tutor", "writer"] {
        let profile = profiles.iter().find(|p| p.role.as_str() == name).unwrap().clone();
        assert!(matches!(profile.fields.tools,Some(OrAll::This(t)) if t.tools.as_slice()==[line("Read"),line("Grep")]));
        assert_eq!(profile.fields.without_tools.unwrap(), [line("Write"), line("Edit")]);
        assert_eq!(profile.fields.thinking, Some(line("high")));
    }
    let restore = LibraryAdoptionRestore { backup, remove_copy: None, overwrite: None };
    desk.asks(&mut user, restore.clone());
    desk.works("InspectBackup");
    disk.rename(&folder, "/w/else");
    disk.link(&folder, "/w/else");
    rests(&mut desk);
    assert!(answer::<LibraryAdoptionRestore>(&mut desk, &mut user).unwrap().is_err());
    assert!(disk.get("/w/else/scribe.md").is_none());
    disk.delete(&folder);
    run(&mut desk, &mut user, restore).unwrap();
    assert_eq!(disk.get(&src).unwrap(), original.as_bytes());
    assert!(disk.get(profile_file("scribe")).is_some());
}

#[test]
fn proposal_and_review_bind_asset_modes_and_keep_links() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let mut agent = an_agent(&mut desk, 7, Some(site), &PI);
    skills::set_level(&mut desk, deckhand_protocol::policy::Level::Balanced);
    let disk = files(&desk);
    let src = format!("{HOME}/.pi/agent/skills/ship");
    let link = format!("{HOME}/.pi/agent/skills/alias");
    disk.put(format!("{src}/SKILL.md"), a_skill("ship", ""));
    disk.put(format!("{src}/run"), "asset");
    disk.link(&link, &src);
    let mut cmd = SkillAdopt { which: OrAll::This(FromSource { source: FileArg::new(&src).unwrap() }), links_too: None, ..all() };
    let shown = run(&mut desk, &mut agent, cmd.clone()).unwrap();
    assert_eq!(shown.items[0].links_kept.as_ref().unwrap().len(), 1);
    cmd.digest = Some(shown.digest);
    let approved = run(&mut desk, &mut agent, cmd).unwrap();
    let proposal = approved.proposal.expect("an agent asks by proposal");
    assert!(disk.get(skill_file("ship")).is_none());
    disk.mode(format!("{src}/run"), 0o700);
    let yes = ProposalApprove { proposal, scope: None };
    assert!(run(&mut desk, &mut user, yes.clone()).is_err());
    assert!(disk.get(skill_file("ship")).is_none());
    disk.mode(format!("{src}/run"), 0o644);
    run(&mut desk, &mut user, yes).unwrap();
    assert!(disk.itself(&link).is_some() && disk.thing(&src).is_none());
    assert_eq!(disk.get(main_folder("skills/ship/run")).unwrap(), b"asset");
    assert!(skills_of(&mut desk, &mut user).skills.into_iter().any(|it| it.skill.local.as_str() == "ship" && it.files.trusted));
}

#[test]
fn approval_changes_only_the_reviewed_scope() {
    use deckhand_protocol::{activity::NonEmpty, command::library::ToolScope};
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let mut agent = an_agent(&mut desk, 7, Some(site), &PI);
    skills::set_level(&mut desk, deckhand_protocol::policy::Level::Balanced);
    let disk = files(&desk);
    let marker = format!("{HOME}/.pi/agent/skills/ship/SKILL.md");
    let text = a_skill("ship", "");
    disk.put(&marker, text.clone());
    let mut cmd = SkillAdopt { scope: OrAll::This(ToolScope { projects: NonEmpty::new(vec![site]), folders: None, models: None, harnesses: None }), ..all() };
    cmd.digest = Some(run(&mut desk, &mut agent, cmd.clone()).unwrap().digest);
    let proposal = run(&mut desk, &mut agent, cmd.clone()).unwrap().proposal.unwrap();
    cmd.scope = OrAll::ALL;
    assert_eq!(run(&mut desk, &mut agent, cmd).unwrap_err().code(), ErrorCode::Stale);
    let approve = ProposalApprove { proposal, scope: Some(OrAll::ALL) };
    disk.put(&marker, a_skill("ship", "scope_projects: /elsewhere\n"));
    assert_eq!(run(&mut desk, &mut user, approve.clone()).unwrap_err().code(), ErrorCode::Stale);
    disk.put(&marker, text);
    let other = format!("{HOME}/.pi/agent/skills/other");
    disk.put(format!("{other}/SKILL.md"), a_skill("other", ""));
    assert_eq!(run(&mut desk, &mut user, approve.clone()).unwrap_err().code(), ErrorCode::Stale);
    assert!(disk.get(&marker).is_some() && disk.get(skill_file("other")).is_none());
    disk.rename(&other, "/w/extra");
    run(&mut desk, &mut user, approve).unwrap();
    assert!(!String::from_utf8(disk.get(skill_file("ship")).unwrap()).unwrap().contains("scope_projects"));
}

#[test]
fn approval_is_limited_to_the_proposers_inventory_even_after_restart() {
    let (mut desk, [site, ..]) = a_desk();
    let mut agent = an_agent(&mut desk, 7, Some(site), &PI);
    skills::set_level(&mut desk, deckhand_protocol::policy::Level::Balanced);
    let disk = files(&desk);
    let src = format!("{HOME}/.pi/agent/skills/ship");
    disk.put(format!("{src}/SKILL.md"), a_skill("ship", ""));
    disk.put(format!("{}/SKILL.md", native("lint")), a_skill("lint", ""));
    disk.link(native("alias"), &src);
    disk.put(format!("{HOME}/.pi/agent/skills/review/SKILL.md"), a_skill("review", ""));
    let mut cmd = all();
    let preview = run(&mut desk, &mut agent, cmd.clone()).unwrap();
    assert_eq!(preview.items.len(), 2);
    assert!(preview.items.iter().all(|it| it.links_removed.is_none() && it.links_kept.is_none()));
    cmd.digest = Some(preview.digest);
    let proposal = run(&mut desk, &mut agent, cmd).unwrap().proposal.unwrap();
    desk.restart(testing::Ends::Killed);
    desk.does(|cx| reads_from(cx, the_folders()));
    let mut user = desk.window();
    run(&mut desk, &mut user, ProposalApprove { proposal, scope: None }).unwrap();
    assert!(disk.get(skill_file("ship")).is_some() && disk.thing(&src).is_none() && disk.get(skill_file("review")).is_some());
    assert!(disk.itself(native("alias")).is_some() && disk.thing(native("lint")).is_some() && disk.get(skill_file("lint")).is_none());
}

#[test]
fn another_harness_under_a_link_is_not_an_adoption_source() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(format!("{}/SKILL.md", native("lint")), a_skill("lint", ""));
    disk.put("/w/other/skills/ship/SKILL.md", a_skill("ship", ""));
    disk.link(format!("{HOME}/.codex"), "/w/other");
    let one = |source: String| SkillAdopt { which: OrAll::This(FromSource { source: FileArg::new(source).unwrap() }), ..all() };
    assert!(run(&mut desk, &mut user, one(format!("{HOME}/.codex/skills/ship"))).is_err());
    assert_eq!(run(&mut desk, &mut user, one(native("lint"))).unwrap().items.len(), 1);
    let mut cmd = all();
    let review = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert_eq!(review.items.len(), 1);
    cmd.digest = Some(review.digest);
    assert!(run(&mut desk, &mut user, cmd).unwrap().done);
    assert!(disk.get("/w/other/skills/ship/SKILL.md").is_some() && disk.get(skill_file("ship")).is_none());
}

#[test]
fn disappearance_before_the_move_rolls_back_and_releases_the_source() {
    for replacement in [false, true] {
        let (mut desk, _) = a_desk();
        let mut user = desk.window();
        let disk = files(&desk);
        let src = native("lint");
        let marker = format!("{src}/SKILL.md");
        disk.put(&marker, a_skill("lint", ""));
        let mut cmd = all();
        cmd.digest = Some(run(&mut desk, &mut user, cmd.clone()).unwrap().digest);
        desk.asks(&mut user, cmd.clone());
        for job in ["Inspect", "Prepare(", "Act("] {
            desk.works(job);
        }
        assert!(disk.get(skill_file("lint")).is_some());
        disk.rename(&src, "/w/untouched");
        if replacement {
            disk.put(&marker, a_skill("lint", ""));
        }
        rests(&mut desk);
        let failure = answer::<SkillAdopt>(&mut desk, &mut user).unwrap().unwrap_err();
        assert_eq!(failure.code(), ErrorCode::Stale);
        assert!(disk.get(skill_file("lint")).is_none());
        assert!(run(&mut desk, &mut user, LibraryAdoptions {}).unwrap().backups.is_empty());
        if replacement {
            assert_eq!(disk.get(&marker).unwrap(), a_skill("lint", "").as_bytes());
            disk.rename(&src, "/w/left-alone");
        }
        disk.rename("/w/untouched", &src);
        assert!(run(&mut desk, &mut user, cmd).unwrap().done);
    }
}
