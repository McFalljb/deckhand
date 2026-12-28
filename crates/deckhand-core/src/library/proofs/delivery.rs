//! Library commands across the worker and ledger boundaries.
use super::*;
use crate::ledger::testing::{one, rests, undoes};
use deckhand_protocol::{
    command::{desk::ProjectRescan, library::*},
    text::{FileArg, Text},
    which::{ForOneHarness, OrAll, Place as Where, TemplatePlace, ToolPlace, Yes},
};

fn run<C: CommandArgs>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.hears(who);
    desk.asks(who, command);
    rests(desk);
    answer::<C>(desk, who).expect("the command is over")
}
fn pi() -> ForOneHarness {
    ForOneHarness { harness: harness("pi") }
}
fn set(text: &str) -> LibraryInstructionsSet {
    LibraryInstructionsSet { harness: InstructionTarget::Harness(pi()), text: Some(Text::new(text).unwrap()), mode: None, hash: None }
}
fn plan() -> LibraryInstructionPlan {
    LibraryInstructionPlan { project: None, harness: Some(harness("pi")) }
}
#[test]
fn edits_round_trip_but_delivery_is_private_fair_and_bounded() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let shared = main_folder("instructions/AGENTS.md");
    let global = |text| LibraryInstructionsSet { harness: InstructionTarget::Everyone(ForEveryHarness {}), ..set(text) };
    let first = run(&mut desk, &mut user, global("one")).unwrap().change.unwrap();
    let second = run(&mut desk, &mut user, global("two")).unwrap().change.unwrap();
    assert_ne!(first, second);
    undoes(&mut desk, &mut user, one(second)).unwrap();
    assert_eq!(disk.get(&shared).unwrap(), b"one");
    let modes = main_folder("instructions/overrides.json");
    let original = r#"{ "future": {"keep":true} }"#;
    disk.put(&modes, original);
    let text = format!("- Contact dev@example.com\r\n{}", "🦀".repeat(5000));
    disk.put(&shared, format!("owner@example.com\n{}", "山".repeat(7000)));
    let blank = run(&mut desk, &mut user, LibraryInstructions {}).unwrap();
    assert!(blank.files.iter().any(|f| f.target == set("").harness && f.hash.is_none() && f.mode == InstructionMode::Inherit));
    let saved = run(&mut desk, &mut user, set(&text)).unwrap();
    assert_eq!(saved.mode, Some(InstructionMode::Append));
    let read = run(&mut desk, &mut user, LibraryInstructions {}).unwrap();
    let row = read.files.iter().find(|r| r.target == set("").harness).unwrap();
    assert_eq!(row.text.as_str(), text);
    assert_eq!(row.hash, saved.hash);
    assert!(row.warnings.contains(&InstructionWarning::CutOff));
    let delivery = run(&mut desk, &mut user, plan()).unwrap().plans.remove(0).text;
    assert!(delivery.as_str().len() <= 16384 && !delivery.as_str().contains('@'));
    assert!(delivery.as_str().matches('🦀').count() > 2000 && delivery.as_str().matches('山').count() > 2600);
    let mode = LibraryInstructionsSet { mode: Some(InstructionMode::Replace), hash: row.hash, ..set("replacement") };
    let changed = run(&mut desk, &mut user, mode.clone()).unwrap();
    assert_eq!(run(&mut desk, &mut user, mode).unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(run(&mut desk, &mut user, plan()).unwrap().plans[0].text.as_str(), "replacement");
    assert!(String::from_utf8(disk.get(&modes).unwrap()).unwrap().contains("future"));
    undoes(&mut desk, &mut user, one(changed.change.unwrap())).unwrap();
    assert_eq!(disk.get(&modes).unwrap(), original.as_bytes());
    assert_eq!(disk.get(main_folder("instructions/pi.md")).unwrap(), text.as_bytes());
    let fake = format!(concat!("api_key", "=sk-{}"), "x".repeat(40));
    assert!(run(&mut desk, &mut user, set(&fake)).is_err());
    disk.put(&shared, fake);
    assert!(!run(&mut desk, &mut user, plan()).unwrap().plans[0].text.as_str().contains("xxxxxxxxxx"));
}
#[test]
fn apply_rechecks_absence_and_reports_each_harness_separately() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(main_folder("instructions/AGENTS.md"), "same");
    let additions = [("claude", "CLAUDE.md"), ("codex", "codex.md"), ("antigravity", "agy.md"), ("copilot", "copilot.md")];
    for (name, path) in additions {
        disk.put(main_folder(&format!("instructions/{path}")), name);
    }
    let preview = LibraryInstructionPlan { harness: None, ..plan() };
    let all = run(&mut desk, &mut user, preview.clone()).unwrap().plans;
    assert!(all.len() >= 2 && all.iter().all(|r| !r.up_to_date && disk.get(r.to.as_ref().unwrap().as_str()).is_none()));
    for (name, _) in additions {
        assert_eq!(all.iter().find(|r| r.harness == harness(name)).unwrap().text.as_str(), format!("same\n{name}"));
    }
    disk.put(format!("{HOME}/.pi/agent/AGENTS.md"), "same");
    let apply = LibraryInstructionApply { which: OrAll::ALL, place: Where::Default(Yes) };
    let rows = run(&mut desk, &mut user, apply).unwrap().plans;
    assert!(rows.iter().any(|r| r.harness == harness("pi") && r.failed.is_some() && r.change.is_none()));
    let other = rows.iter().find(|r| r.harness == harness("claude")).unwrap();
    assert_eq!(disk.get(other.to.as_ref().unwrap().as_str()).unwrap(), b"same\nclaude");
    let again = run(&mut desk, &mut user, preview).unwrap().plans;
    assert!(again.iter().any(|r| r.harness == harness("claude") && r.up_to_date));
    let pi = again.iter().find(|r| r.harness == harness("pi")).unwrap();
    assert!(pi.text.as_str().is_empty() && !pi.conflicts.is_empty());
    undoes(&mut desk, &mut user, one(other.change.unwrap())).unwrap();
    assert!(disk.get(other.to.as_ref().unwrap().as_str()).is_none());
}
#[test]
fn adopting_binds_the_source_and_undo_restores_it() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let source = format!("{HOME}/.pi/agent/AGENTS.md");
    disk.put(&source, "native");
    let mut cmd =
        LibraryInstructionsAdopt { source: FileArg::new(&source).unwrap(), harness: set("").harness, mode: Some(InstructionMode::Append), archive_source: Some(true), links_too: None, digest: None };
    let preview = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert!(!preview.done);
    cmd.digest = Some(preview.digest);
    disk.put(&source, "changed");
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap_err().code(), ErrorCode::Stale);
    disk.put(&source, "native");
    // An edit of a different harness holds the shared mode file. It must block even the first adoption part.
    let override_only = LibraryInstructionsSet { harness: InstructionTarget::Harness(ForOneHarness { harness: harness("claude") }), mode: Some(InstructionMode::Append), text: None, hash: None };
    desk.asks(&mut user, override_only);
    desk.works("Read(");
    desk.works("Prepare");
    desk.asks(&mut user, cmd.clone());
    desk.works("Read(");
    assert_eq!(answer::<LibraryInstructionsAdopt>(&mut desk, &mut user).unwrap().unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(disk.get(&source).unwrap(), b"native");
    rests(&mut desk);
    let edit = answer::<LibraryInstructionsSet>(&mut desk, &mut user).unwrap().unwrap().change.unwrap();
    undoes(&mut desk, &mut user, one(edit)).unwrap();
    let adopted = run(&mut desk, &mut user, cmd).unwrap();
    assert!(adopted.done && disk.get(&source).is_none());
    assert_eq!(run(&mut desk, &mut user, plan()).unwrap().plans[0].text.as_str(), "native");
    undoes(&mut desk, &mut user, one(adopted.change.unwrap())).unwrap();
    assert_eq!(disk.get(&source).unwrap(), b"native");
    assert!(disk.get(main_folder("instructions/pi.md")).is_none());
}
fn tools(place: ToolPlace) -> LibraryTools {
    LibraryTools { place: Some(place), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None }
}
fn activate(place: ToolPlace, tool: &str, set: Inherited) -> LibraryToolActivate {
    LibraryToolActivate { choices: vec![PlacedChoice { place, tool: line(tool), set }].try_into().unwrap() }
}
fn tool(desk: &mut Desk, user: &mut Someone, project: ProjectId, id: &str) -> ToolRow {
    run(desk, user, tools(ToolPlace::Project(project))).unwrap().tools.into_iter().find(|r| r.tool.as_str() == id).unwrap()
}
#[test]
fn project_prompt_falls_back_but_global_copy_replaces_everywhere() {
    let (mut desk, [here, _, other]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let mut cmd = LibraryPromptCreate { harness: harness("pi"), name: line("review"), scope: ProfileScope::Project(ProfileInProject { project: here }), from: None };
    let made = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert_eq!(made.path.as_str(), format!("{SITE}/.deckhand/prompts/review.md"));
    assert!(!tool(&mut desk, &mut user, here, "prompt:pi:review").on);
    assert!(tool(&mut desk, &mut user, other, "prompt:pi:review").on);
    run(&mut desk, &mut user, activate(ToolPlace::Project(here), "prompt:review", Inherited::Off)).unwrap();
    assert!(tool(&mut desk, &mut user, here, "prompt:pi:review").on);
    cmd.scope = ProfileScope::Everywhere(ProfileEverywhere {});
    cmd.from = Some(line("prompt:pi:review"));
    let atlas = main_folder("prompts/review.md");
    disk.put(&atlas, "protected");
    let mut browser = desk.browser();
    assert!(run(&mut desk, &mut browser, cmd.clone()).is_err());
    for source in ["skill:review", "prompt:pi:other", "prompt:claude:review"] {
        assert!(run(&mut desk, &mut user, LibraryPromptCreate { from: Some(line(source)), ..cmd.clone() }).is_err());
    }
    let copy = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert_eq!(disk.get(&atlas).unwrap(), b"protected");
    assert!(disk.get(format!("{HOME}/.pi/agent/prompts/review.md")).is_none());
    assert_eq!(copy.path.as_str(), main_folder("instructions/prompts/review.md"));
    assert_eq!(disk.get(copy.path.as_str()).unwrap(), include_bytes!("../../../../../schema/v2/agent/pi/prompts/review.md"));
    for project in [here, other] {
        assert!(!run(&mut desk, &mut user, tools(ToolPlace::Project(project))).unwrap().tools.iter().any(|r| r.tool.as_str() == "prompt:pi:review"));
    }
    assert!(run(&mut desk, &mut user, cmd.clone()).is_err());
    cmd.from = None;
    cmd.name = line("../outside");
    assert!(run(&mut desk, &mut user, cmd.clone()).is_err());
    disk.link(format!("{OTHER}/.deckhand"), SITE);
    cmd.name = line("outside");
    cmd.scope = ProfileScope::Project(ProfileInProject { project: other });
    assert!(run(&mut desk, &mut user, cmd).is_err());
    assert!(disk.get(format!("{SITE}/prompts/outside.md")).is_none());
}

#[test]
fn catalog_filters_before_trace_and_comparison_and_uses_the_tab_identity() {
    let (mut desk, [site, _, other]) = a_desk();
    let disk = files(&desk);
    disk.put(skill_file("deploy"), a_skill("deploy", "scope_projects: /w/mono/site, /w/other\nscope_harnesses: agy\nscope_models: gemini\n"));
    disk.put(skill_file("other"), a_skill("other", "scope_projects: /w/other\n"));
    disk.put(format!("{OTHER}/.deckhand/prompts/review.md"), "private");
    disk.put(format!("{HOME}/accounts/work/skills/hidden/SKILL.md"), a_skill("hidden", ""));
    let mut who = an_agent(&mut desk, 1, Some(site), &Is { model: Some("gemini-3-pro"), provider: Some("antigravity-work"), ..PI });
    let ask = LibraryTools { trace: Some(line("skill:deploy")), compare: Some(true), ..tools(ToolPlace::Project(site)) };
    let got = run(&mut desk, &mut who, ask.clone()).unwrap();
    let deploy = got.tools.iter().find(|r| r.tool.as_str() == "skill:deploy").unwrap();
    assert!(deploy.on);
    assert_eq!(got, run(&mut desk, &mut who, LibraryTools { place: None, ..ask.clone() }).unwrap());
    assert!(deploy.steps.as_ref().unwrap().iter().any(|s| s.outcome.as_str().contains("1 other")));
    let trace = got.trace.as_ref().unwrap();
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0].place, ToolPlace::Project(site));
    let encoded = serde_json::to_string(&got).unwrap();
    for word in ["skill:other", "hidden", "private", &other.to_string()] {
        assert!(!encoded.contains(word), "{word}");
    }
    assert_eq!(run(&mut desk, &mut who, tools(ToolPlace::Project(other))).unwrap_err().code(), ErrorCode::UserOnly);
    let mut plain = an_agent(&mut desk, 2, Some(site), &Is { model: Some("google/gemini-3-pro"), ..PI });
    let got = run(&mut desk, &mut plain, ask).unwrap();
    assert!(got.trace.unwrap().is_empty());
    assert!(!got.tools.iter().any(|r| r.tool.as_str() == "skill:deploy"));
}
const REVIEW: &str = "prompt:pi:review";
#[test]
fn batches_measure_against_new_defaults_and_undo_whole() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let local = ToolPlace::Project(site);
    let batch = |name: &str| LibraryToolActivate {
        choices: vec![PlacedChoice { place: local.clone(), tool: line(REVIEW), set: Inherited::Off }, PlacedChoice { place: ToolPlace::Default(Yes), tool: line(name), set: Inherited::Off }]
            .try_into()
            .unwrap(),
    };
    assert!(run(&mut desk, &mut user, batch("missing")).is_err());
    assert!(tool(&mut desk, &mut user, site, REVIEW).on);
    let change = run(&mut desk, &mut user, batch(REVIEW)).unwrap().change.unwrap();
    let row = tool(&mut desk, &mut user, site, REVIEW);
    assert!(!row.on);
    assert_eq!(row.here, Inherited::Inherit);
    undoes(&mut desk, &mut user, one(change)).unwrap();
    assert!(tool(&mut desk, &mut user, site, REVIEW).on);
    files(&desk).put(skill_file("guarded"), a_skill("guarded", "locked: true\n"));
    assert_eq!(run(&mut desk, &mut user, activate(local, "skill:guarded", Inherited::Off)).unwrap_err().code(), ErrorCode::Locked);
    assert!(tool(&mut desk, &mut user, site, "skill:guarded").on);
}
#[test]
fn explicit_policy_survives_default_flips_until_inherited_or_undone() {
    let (mut desk, [site, other, ..]) = a_desk();
    let mut user = desk.window();
    let mut browser = desk.browser();
    let policy = |place, managed_only| LibraryToolPolicy { managed_only, place };
    let default = |set| policy(Where::Default(Yes), set);
    let at = |p| tools(ToolPlace::Project(p));
    assert!(run(&mut desk, &mut browser, default(Inherited::On)).is_err());
    run(&mut desk, &mut user, policy(Where::Project(site), Inherited::Off)).unwrap();
    run(&mut desk, &mut user, policy(Where::Project(other), Inherited::On)).unwrap();
    let change = run(&mut desk, &mut user, default(Inherited::On)).unwrap().change.unwrap();
    assert_eq!(run(&mut desk, &mut user, at(site)).unwrap().managed_only, ManagedOnly { on: false, everywhere: true, here: Inherited::Off });
    let agy = LibraryTools { harness: Some(harness("antigravity")), ..at(site) };
    assert!(run(&mut desk, &mut user, agy).unwrap().managed_only.on);
    assert_eq!(run(&mut desk, &mut user, at(other)).unwrap().managed_only.here, Inherited::On);
    assert_eq!(run(&mut desk, &mut user, default(Inherited::Inherit)).unwrap_err().code(), ErrorCode::BadArguments);
    assert!(run(&mut desk, &mut user, at(site)).unwrap().managed_only.everywhere);
    undoes(&mut desk, &mut user, one(change)).unwrap();
    assert_eq!(run(&mut desk, &mut user, at(other)).unwrap().managed_only, ManagedOnly { on: true, everywhere: false, here: Inherited::On });
    run(&mut desk, &mut user, default(Inherited::On)).unwrap();
    run(&mut desk, &mut user, default(Inherited::Off)).unwrap();
    assert!(run(&mut desk, &mut user, at(other)).unwrap().managed_only.on);
    run(&mut desk, &mut user, policy(Where::Project(other), Inherited::Inherit)).unwrap();
    assert!(!run(&mut desk, &mut user, at(other)).unwrap().managed_only.on);
}
#[test]
fn template_overrides_repin_unlink_and_grouped_undo() {
    let (mut desk, [site, another, other]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let save = |template, set| LibraryTemplateSave {
        template,
        name: line("My setup"),
        harness: harness("pi"),
        model: None,
        choices: Some(vec![ToolChoice { tool: line(REVIEW), set }]),
        created_from: Some(site),
    };
    let first = run(&mut desk, &mut user, save(None, Inherited::Off)).unwrap();
    assert_eq!(first.rev, 1);
    let apply = |p, pinned, preview| LibraryTemplateApply { template: first.template.clone(), place: TemplatePlace::Project(p), pinned, preview: Some(preview) };
    let preview = run(&mut desk, &mut user, apply(site, false, true)).unwrap();
    assert!(preview.change.is_none() && tool(&mut desk, &mut user, site, REVIEW).on);
    run(&mut desk, &mut user, apply(site, false, false)).unwrap();
    run(&mut desk, &mut user, apply(other, true, false)).unwrap();
    run(&mut desk, &mut user, activate(ToolPlace::Project(another), REVIEW, Inherited::Off)).unwrap();
    let over = run(&mut desk, &mut user, apply(another, false, false)).unwrap();
    assert_eq!(over.links.unwrap()[0].overridden, [line(REVIEW)]);
    assert!(!tool(&mut desk, &mut user, site, REVIEW).on);
    let choose = |set| activate(ToolPlace::Project(site), REVIEW, set);
    run(&mut desk, &mut user, choose(Inherited::On)).unwrap();
    assert_eq!(tool(&mut desk, &mut user, site, REVIEW).here, Inherited::On);
    let edit = run(&mut desk, &mut user, save(Some(first.template.clone()), Inherited::On)).unwrap();
    assert_eq!(edit.rev, 2);
    run(&mut desk, &mut user, choose(Inherited::Inherit)).unwrap();
    assert!(!tool(&mut desk, &mut user, site, REVIEW).on, "save must not sync");
    let sync = |preview| LibraryTemplateSync { template: first.template.clone(), preview: Some(preview) };
    let before = run(&mut desk, &mut user, sync(true)).unwrap();
    assert!(before.change.is_none());
    assert!(!tool(&mut desk, &mut user, site, REVIEW).on);
    let data = desk.model().engine.data().clone();
    let bytes = || ["tool-catalog.json", "setup-templates.json"].map(|name| disk.get(data.inside(&format!("v2/{name}")).unwrap().path()));
    let original = bytes();
    let changed = run(&mut desk, &mut user, sync(false)).unwrap();
    assert_ne!(changed.change, edit.change);
    let links = changed.links.as_ref().unwrap();
    assert_eq!(links.len(), 2);
    assert!(links.iter().any(|link| link.place == TemplatePlace::Project(another) && link.overridden == [line(REVIEW)]));
    assert!(!tool(&mut desk, &mut user, another, REVIEW).on);
    assert_eq!(changed.links, before.links);
    assert!(tool(&mut desk, &mut user, site, REVIEW).on);
    assert!(!tool(&mut desk, &mut user, other, REVIEW).on);
    undoes(&mut desk, &mut user, one(changed.change.unwrap())).unwrap();
    assert_eq!(bytes(), original);
    assert!(!tool(&mut desk, &mut user, site, REVIEW).on);
    let repin = run(&mut desk, &mut user, apply(other, true, false)).unwrap();
    assert_eq!(repin.links.unwrap()[0].pinned_rev, Some(2));
    assert!(tool(&mut desk, &mut user, other, REVIEW).on);
    run(&mut desk, &mut user, LibraryTemplateUnlink { place: TemplatePlace::Project(site) }).unwrap();
    let detached = tool(&mut desk, &mut user, site, REVIEW);
    assert!(!detached.on);
    assert_eq!(detached.why, Some(ToolRule::Project));
}

#[test]
fn project_layers_and_stale_receipts_are_checked_even_when_text_did_not_change() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(main_folder("instructions/AGENTS.md"), "shared");
    disk.put(main_folder("instructions/CLAUDE.md"), "addition");
    disk.put(format!("{SITE}/AGENTS.md"), "project");
    let command = LibraryInstructionPlan { project: Some(site), harness: Some(harness("claude")) };
    let apply = LibraryInstructionApply { place: Where::Project(site), which: OrAll::This(ForOneHarness { harness: harness("claude") }) };
    assert_eq!(run(&mut desk, &mut user, apply.clone()).unwrap_err().code(), ErrorCode::Stale);
    let pi = run(&mut desk, &mut user, LibraryInstructionPlan { project: Some(site), ..plan() }).unwrap().plans.remove(0);
    assert_eq!(pi.text.as_str(), "shared");
    assert!(pi.layers.iter().any(|l| l.kind == LayerKind::Project && l.delivery == Delivery::Native));
    let preview = run(&mut desk, &mut user, command.clone()).unwrap().plans.remove(0);
    assert_eq!(preview.text.as_str(), "shared\nproject\naddition");
    let applied = run(&mut desk, &mut user, apply.clone()).unwrap().plans.remove(0);
    assert!(applied.up_to_date);
    assert!(run(&mut desk, &mut user, command.clone()).unwrap().plans[0].up_to_date);
    disk.put(format!("{SITE}/CLAUDE.local.md"), "other rules");
    assert_eq!(run(&mut desk, &mut user, apply.clone()).unwrap_err().code(), ErrorCode::Stale);
    let stale = run(&mut desk, &mut user, command.clone()).unwrap().plans.remove(0);
    assert_eq!(stale.digest, applied.digest);
    assert!(!stale.up_to_date && stale.stale.is_some());
    let path = applied.to.unwrap();
    disk.put(path.as_str(), "edited");
    assert_eq!(run(&mut desk, &mut user, apply).unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(disk.get(path.as_str()).unwrap(), b"edited");
    disk.put(main_folder("instructions/overrides.json"), r#"{"claude":"replace"}"#);
    let replaced = run(&mut desk, &mut user, command).unwrap().plans.remove(0);
    assert_eq!(replaced.text.as_str(), "project\naddition");
    assert!(!replaced.conflicts.is_empty());
}

#[test]
fn template_preview_is_narrow_and_only_references_can_be_saved() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let mut browser = desk.browser();
    let save = |id: &str| LibraryTemplateSave {
        name: line("Review"),
        template: None,
        harness: harness("pi"),
        model: None,
        created_from: None,
        choices: Some(vec![ToolChoice { tool: line(id), set: Inherited::On }]),
    };
    let template = run(&mut desk, &mut user, save("skill:missing")).unwrap().template;
    let apply = |preview| LibraryTemplateApply { place: TemplatePlace::Project(site), template: template.clone(), preview: Some(preview), pinned: false };
    let show = run(&mut desk, &mut browser, apply(true)).unwrap();
    assert!(show.change.is_none());
    assert_eq!(show.links.unwrap()[0].blocked, [line("skill:missing")]);
    assert!(run(&mut desk, &mut browser, apply(false)).is_err());
    assert!(run(&mut desk, &mut user, save("not=a-reference")).is_err());
}

#[test]
fn a_late_link_edit_rolls_back_the_first_file_and_keeps_the_edit() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let data = desk.model().engine.data().clone();
    let catalog = data.inside("v2/tool-catalog.json").unwrap();
    let links = data.inside("v2/setup-templates.json").unwrap();
    let save = LibraryTemplateSave {
        name: line("Review"),
        template: None,
        harness: harness("pi"),
        model: None,
        created_from: None,
        choices: Some(vec![ToolChoice { tool: line(REVIEW), set: Inherited::Off }]),
    };
    let template = run(&mut desk, &mut user, save).unwrap().template;
    let apply = LibraryTemplateApply { place: TemplatePlace::Project(site), template, preview: None, pinned: false };
    desk.asks(&mut user, apply);
    desk.works("Read(");
    reads(&mut desk);
    desk.works("Prompts(");
    desk.works("Prepare");
    desk.works("Act");
    assert!(disk.get(catalog.path()).is_some());
    disk.put(links.path(), "foreign edit");
    rests(&mut desk);
    assert!(answer::<LibraryTemplateApply>(&mut desk, &mut user).unwrap().is_err());
    assert_eq!(disk.get(links.path()).unwrap(), b"foreign edit");
    assert!(disk.get(catalog.path()).is_none());
}

#[test]
fn execution_folder_and_account_are_narrower_than_the_owning_project() {
    let (mut desk, [site, ..]) = a_desk();
    let disk = files(&desk);
    let sub = format!("{SITE}/app");
    disk.folder(&sub);
    disk.put(skill_file("here"), a_skill("here", &format!("scope_projects: {sub}\n")));
    disk.put(format!("{HOME}/.claude/commands/personal.md"), "private");
    disk.put(format!("{HOME}/accounts/work/commands/office.md"), "work");
    let mut agent = an_agent(&mut desk, 1, Some(site), &Is { harness: "claude", account: Some("work"), ..PI });
    let ask = tools(ToolPlace::Project(site));
    let before = run(&mut desk, &mut agent, ask.clone()).unwrap();
    assert!(!before.tools.iter().any(|r| r.tool == line("skill:here")));
    desk.does(|cx| activity::known(cx, AgentId::here(1), |known| known.folder = Some(place(&sub))));
    let after = run(&mut desk, &mut agent, ask).unwrap();
    assert!(after.tools.iter().any(|r| r.tool == line("skill:here") && r.on));
    assert!(after.tools.iter().any(|r| r.tool == line("prompt:claude:office") && !r.managed));
    assert!(!after.tools.iter().any(|r| r.tool.as_str().contains("personal")));
}

#[test]
fn a_catalog_read_cannot_combine_two_revisions() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let cmd = tools(ToolPlace::Project(site));
    desk.asks(&mut user, cmd.clone());
    desk.works("Read(");
    let catalog = desk.model().engine.data().inside("v2/tool-catalog.json").unwrap();
    disk.put(catalog.path(), "{");
    rests(&mut desk);
    assert!(answer::<LibraryTools>(&mut desk, &mut user).unwrap().is_err());
    assert!(run(&mut desk, &mut user, cmd).is_err());
    assert!(run(&mut desk, &mut user, activate(ToolPlace::Project(site), REVIEW, Inherited::Off)).is_err());
    assert_eq!(disk.get(catalog.path()).unwrap(), b"{");
}

#[test]
fn a_source_edit_during_install_is_not_reported_as_current() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let shared = main_folder("instructions/AGENTS.md");
    disk.put(&shared, "before");
    run(&mut desk, &mut user, plan()).unwrap();
    desk.asks(&mut user, LibraryInstructionApply { place: Where::Default(Yes), which: OrAll::This(pi()) });
    desk.works("Read(");
    desk.works("Prepare");
    disk.put(&shared, "after");
    rests(&mut desk);
    let row = answer::<LibraryInstructionApply>(&mut desk, &mut user).unwrap().unwrap().plans.remove(0);
    assert!(row.change.is_some() && !row.up_to_date && row.stale.is_some());
    assert_eq!(disk.get(row.to.unwrap().as_str()).unwrap(), b"before");
    assert_eq!(disk.get(&shared).unwrap(), b"after");
}

#[test]
fn instruction_edits_refuse_hidden_credentials_and_nuls_before_writing() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let dest = main_folder("instructions/pi.md");
    disk.put(&dest, "safe");
    let fake = format!(concat!("api_key", "=sk-{}"), "x".repeat(40));
    for text in [format!("{fake}\rreplaced"), format!("\x1b]0;{fake}\x07"), format!("\x1bP{fake}\x1b\\"), fake.replace("sk-", "s\x1b[0mk-"), "before\0after".into()] {
        assert_eq!(run(&mut desk, &mut user, set(&text)).unwrap_err().code(), ErrorCode::BadArguments);
        assert_eq!(disk.get(&dest).unwrap(), b"safe");
    }
}

#[test]
fn unmanaged_instruction_links_are_copy_only_and_still_count_as_native() {
    for parent in [false, true] {
        let (mut desk, _) = a_desk();
        let mut user = desk.window();
        let disk = files(&desk);
        let dir = format!("{HOME}/.pi/agent");
        let source = format!("{dir}/AGENTS.md");
        let dest = main_folder("instructions/pi.md");
        disk.put("/dotfiles/AGENTS.md", "native");
        if parent {
            disk.link(&dir, "/dotfiles");
        } else {
            disk.link(&source, "/dotfiles/AGENTS.md");
        }
        let inventory = run(&mut desk, &mut user, LibraryInstructions {}).unwrap();
        let row = &inventory.native[0];
        assert!(!row.can_archive);
        assert_eq!(row.is_link, Some(!parent));
        assert_eq!(row.under_link, Some(parent));
        let mut cmd = LibraryInstructionsAdopt { source: FileArg::new(&source).unwrap(), harness: set("").harness, mode: None, archive_source: Some(true), links_too: None, digest: None };
        assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap_err().code(), ErrorCode::BadArguments);
        cmd.archive_source = Some(false);
        let preview = run(&mut desk, &mut user, cmd.clone()).unwrap();
        assert!(!preview.items[0].can_archive);
        cmd.digest = Some(preview.digest);
        let copied = run(&mut desk, &mut user, cmd).unwrap();
        assert!(copied.done && !copied.items[0].archived);
        assert_eq!(disk.get(&dest).unwrap(), b"native");
        assert_eq!(disk.get(&source).unwrap(), b"native");
        let delivery = run(&mut desk, &mut user, plan()).unwrap().plans.remove(0);
        assert!(delivery.text.as_str().is_empty() && delivery.layers.iter().any(|l| l.delivery == Delivery::Native));
    }
}

#[test]
fn adoption_refuses_credentials_read_only_archives_and_occupied_destinations() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    let source = format!("{HOME}/.pi/agent/AGENTS.md");
    let dest = main_folder("instructions/pi.md");
    let mut cmd = LibraryInstructionsAdopt { source: FileArg::new(&source).unwrap(), harness: set("").harness, mode: None, archive_source: Some(false), links_too: None, digest: None };
    disk.put(&source, format!(concat!("api_key", "=sk-{}\rclean"), "x".repeat(40)));
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap_err().code(), ErrorCode::BadArguments);
    assert!(disk.get(&dest).is_none());
    disk.put(&source, "native");
    let mut folders = the_folders();
    folders.own.iter_mut().find(|o| o.harness == harness("pi")).unwrap().can_change = false;
    desk.does(|cx| reads_from(cx, folders));
    cmd.archive_source = Some(true);
    assert_eq!(run(&mut desk, &mut user, cmd.clone()).unwrap_err().code(), ErrorCode::BadArguments);
    cmd.archive_source = Some(false);
    disk.put(&dest, "occupied");
    let preview = run(&mut desk, &mut user, cmd.clone()).unwrap();
    assert!(preview.items[0].skipped.is_some() && !preview.items[0].can_archive);
    cmd.digest = Some(preview.digest);
    assert_eq!(run(&mut desk, &mut user, cmd).unwrap_err().code(), ErrorCode::AlreadyExists);
    assert_eq!(disk.get(&source).unwrap(), b"native");
    assert_eq!(disk.get(&dest).unwrap(), b"occupied");
}

#[test]
fn managed_instruction_links_are_never_read_or_written() {
    for parent in [false, true] {
        let (mut desk, _) = a_desk();
        let mut user = desk.window();
        let disk = files(&desk);
        disk.put("/elsewhere/pi.md", "original");
        if parent {
            disk.link(main_folder("instructions"), "/elsewhere");
        } else {
            disk.link(main_folder("instructions/pi.md"), "/elsewhere/pi.md");
        }
        assert_eq!(run(&mut desk, &mut user, LibraryInstructions {}).unwrap_err().code(), ErrorCode::NotReadable);
        assert_eq!(run(&mut desk, &mut user, plan()).unwrap_err().code(), ErrorCode::NotReadable);
        assert_eq!(run(&mut desk, &mut user, set("edited")).unwrap_err().code(), ErrorCode::NotReadable);
        assert_eq!(disk.get("/elsewhere/pi.md").unwrap(), b"original");
    }
}

#[test]
fn native_prompt_links_are_skipped_but_managed_prompt_links_refuse_writes() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put("/dotfiles/hidden.md", "private");
    disk.link(format!("{HOME}/.pi/agent/prompts"), "/dotfiles");
    disk.put(format!("{SITE}/.pi/prompts/local.md"), "local");
    let rows = run(&mut desk, &mut user, tools(ToolPlace::Project(site))).unwrap().tools;
    assert!(rows.iter().any(|r| r.tool == line("prompt:pi:local")));
    assert!(!rows.iter().any(|r| r.tool == line("prompt:pi:hidden")));
    disk.link(main_folder("instructions/prompts"), "/dotfiles");
    let cmd = LibraryPromptCreate { harness: harness("pi"), name: line("new"), scope: ProfileScope::Everywhere(ProfileEverywhere {}), from: None };
    assert_eq!(run(&mut desk, &mut user, cmd).unwrap_err().code(), ErrorCode::NotReadable);
    assert!(disk.get("/dotfiles/new.md").is_none());
}

#[test]
fn native_instructions_follow_library_visibility_not_the_callers_harness() {
    let (mut desk, _) = a_desk();
    let disk = files(&desk);
    disk.put(format!("{HOME}/.claude/CLAUDE.md"), "same");
    disk.put(main_folder("instructions/CLAUDE.md"), "same");
    let mut atlas = an_agent(&mut desk, 1, None, &Is { role: AgentRole::Atlas, ..PI });
    let mut limited = an_agent(&mut desk, 2, None, &Is { role: AgentRole::Atlas, reach: Some(Reach::SameProject), ..PI });
    assert!(run(&mut desk, &mut limited, LibraryInstructions {}).unwrap().native.is_empty());
    let rows = run(&mut desk, &mut atlas, LibraryInstructions {}).unwrap().native;
    assert!(rows.iter().any(|r| r.harness == harness("claude") && r.in_deckhand));
    let claude = LibraryInstructionPlan { project: None, harness: Some(harness("claude")) };
    let row = run(&mut desk, &mut atlas, claude).unwrap().plans.remove(0);
    assert!(row.text.as_str().is_empty() && row.layers.iter().any(|l| l.delivery == Delivery::Native));
}

#[test]
fn a_browser_preview_does_not_authorize_the_window() {
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    let mut browser = desk.browser();
    run(&mut desk, &mut browser, plan()).unwrap();
    let apply = LibraryInstructionApply { place: Where::Default(Yes), which: OrAll::This(pi()) };
    assert_eq!(run(&mut desk, &mut user, apply).unwrap_err().code(), ErrorCode::Stale);
}

#[test]
fn only_the_latest_128_previews_remain() {
    let (mut desk, _) = a_desk();
    let folders: [String; 25] = std::array::from_fn(|i| format!("/w/p{i}"));
    let ids = projects(&mut desk, folders.each_ref().map(String::as_str));
    let mut user = desk.window();
    let apply = |h| LibraryInstructionApply { place: Where::Default(Yes), which: OrAll::This(ForOneHarness { harness: harness(h) }) };
    for h in ["pi", "claude", "codex"] {
        run(&mut desk, &mut user, LibraryInstructionPlan { harness: Some(harness(h)), project: None }).unwrap();
    }
    for p in ids {
        let rows = run(&mut desk, &mut user, LibraryInstructionPlan { project: Some(p), harness: None }).unwrap().plans;
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|row| row.failed.is_none()));
    }
    run(&mut desk, &mut user, LibraryInstructionPlan { harness: Some(harness("copilot")), project: None }).unwrap();
    assert_eq!(run(&mut desk, &mut user, apply("pi")).unwrap_err().code(), ErrorCode::Stale);
    assert!(run(&mut desk, &mut user, apply("claude")).unwrap().plans[0].up_to_date);
}

#[test]
fn sync_skips_an_unlisted_project_and_its_link_can_still_be_removed() {
    let (mut desk, [site, _, other]) = a_desk();
    let mut user = desk.window();
    let save =
        |template, set| LibraryTemplateSave { template, name: line("Review"), harness: harness("pi"), model: None, created_from: None, choices: Some(vec![ToolChoice { tool: line(REVIEW), set }]) };
    let template = run(&mut desk, &mut user, save(None, Inherited::Off)).unwrap().template;
    let apply = |p| LibraryTemplateApply { place: TemplatePlace::Project(p), template: template.clone(), preview: None, pinned: false };
    for p in [other, site] {
        run(&mut desk, &mut user, apply(p)).unwrap();
    }
    run(&mut desk, &mut user, save(Some(template.clone()), Inherited::On)).unwrap();
    files(&desk).delete(OTHER);
    workspace::testing::does(&mut desk, &mut user, ProjectRescan {}).unwrap();
    desk.does(|cx| assert_eq!(workspace::forget_missing(cx, Some(&[other])), [other]));
    assert!(run(&mut desk, &mut user, apply(other)).is_err());
    let sync = |preview| LibraryTemplateSync { template: template.clone(), preview: Some(preview) };
    let preview = run(&mut desk, &mut user, sync(true)).unwrap();
    assert!(!tool(&mut desk, &mut user, site, REVIEW).on);
    let synced = run(&mut desk, &mut user, sync(false)).unwrap();
    assert_eq!(preview.links, synced.links);
    let links = synced.links.unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].place, TemplatePlace::Project(site));
    assert!(tool(&mut desk, &mut user, site, REVIEW).on);
    run(&mut desk, &mut user, LibraryTemplateUnlink { place: TemplatePlace::Project(other) }).unwrap();
    files(&desk).folder(OTHER);
    assert_eq!(workspace::testing::adds(&mut desk, &mut user, OTHER).unwrap(), other);
    let row = tool(&mut desk, &mut user, other, REVIEW);
    assert!(!row.on && row.why == Some(ToolRule::Project));
}

#[test]
fn native_project_links_are_read_only_within_the_project() {
    let (mut desk, [site, ..]) = a_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(format!("{SITE}/rules.md"), "shared");
    disk.link(format!("{SITE}/AGENTS.md"), "rules.md");
    disk.put(main_folder("instructions/AGENTS.md"), "shared");
    let cmd = LibraryInstructionPlan { project: Some(site), ..plan() };
    let row = run(&mut desk, &mut user, cmd.clone()).unwrap().plans.remove(0);
    assert!(row.text.as_str().is_empty() && row.layers.iter().any(|l| l.kind == LayerKind::Project && l.delivery == Delivery::Native));
    disk.put(format!("{SITE}/rules.md"), "project-only");
    let claude = run(&mut desk, &mut user, LibraryInstructionPlan { harness: Some(harness("claude")), ..cmd.clone() }).unwrap().plans.remove(0);
    assert!(claude.text.as_str().contains("project-only") && claude.layers.iter().any(|l| l.kind == LayerKind::Project && l.delivery == Delivery::Managed));
    disk.put(format!("{OTHER}/private.md"), "private");
    disk.link(format!("{SITE}/AGENTS.override.md"), format!("{OTHER}/private.md"));
    assert_eq!(run(&mut desk, &mut user, LibraryInstructionPlan { harness: Some(harness("codex")), ..cmd.clone() }).unwrap_err().code(), ErrorCode::NotReadable);
    disk.delete(format!("{SITE}/AGENTS.md"));
    disk.link(format!("{SITE}/AGENTS.md"), format!("{OTHER}/private.md"));
    assert_eq!(run(&mut desk, &mut user, LibraryInstructionPlan { harness: Some(harness("claude")), ..cmd }).unwrap_err().code(), ErrorCode::NotReadable);
}
