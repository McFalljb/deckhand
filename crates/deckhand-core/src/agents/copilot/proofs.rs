//! A window, a terminal and short-lived hooks. Only the made-up holder ever sees the command.

use std::time::Duration;

use deckhand_holder_wire::{ChildKey, record::Step};
use deckhand_protocol::{
    activity::{ActivityState, Seen},
    agent::{AgentRef, Confinement},
    command::{
        Command,
        agents::{AgentReport, AgentResume, AgentStart, AgentStarted, Ended, OneAgent},
    },
    error::{ErrorCode, Refusal},
    hello::{Client, ProgramHello},
    id::{ConversationId, SkillId},
    limits,
    message::CoreMessage,
    text::{Line, Secret, Text, Wall},
    view::HeldWhy,
};
use serde_json::{Value, json};

use super::{Copilot, copilot_skills};
use crate::{
    activity,
    engine::{
        Setup,
        io::Peer,
        testing::{ALL, Cast, Desk, Ends, Heard, Someone, a_worker, disk::Disk, setup},
    },
    harness::{self, Do, Harness, Which},
    launch,
    model::place::Place,
    probe::Probe,
};

fn desk(release: &str) -> (Desk, Someone) {
    static COPILOT: Cast = Cast {
        domains: &crate::tables::WITH_COPILOT,
        at_first: |desk| {
            crate::docs::testing::finds_copies(desk);
            if desk.is_at_work("Discover(") {
                desk.works("Discover(");
                desk.turns = 0;
            }
        },
        ..ALL
    };
    let mut desk = Desk::of(Setup { installed: None, ..setup() }, &COPILOT);
    desk.attaches();
    let bin = format!("/opt/Caskroom/copilot-cli/{release}");
    let disk = desk.there.0.borrow().files.clone();
    let (cli, plugin) = super::installation(desk.model().engine.data(), None).unwrap();
    disk.put(&cli, "stand-in");
    disk.mode(cli, 0o755);
    disk.put(plugin.inside("plugin.json").unwrap(), "{}");
    disk.put(plugin.inside("hooks/hooks.json").unwrap(), "{}");
    disk.put(format!("{bin}/copilot"), "");
    disk.mode(format!("{bin}/copilot"), 0o755);
    desk.does(|cx| {
        cx.model[Probe].set("keeps", "1");
        launch::users_environment(cx, [("PATH".into(), bin)].into());
    });
    let user = desk.window();
    (desk, user)
}
fn start() -> AgentStart {
    serde_json::from_value(json!({"harness":"copilot", "place":{"kind":"session"}})).unwrap()
}
fn asks(desk: &mut Desk, user: &mut Someone, what: impl Into<Command>) {
    desk.asks(user, what);
    assert_eq!(desk.answer(user), Heard::Pending);
    desk.works("Looks { harness");
    desk.holder(|holder| holder.reads_all());
}
fn answer(desk: &mut Desk, user: &mut Someone) -> Result<AgentStarted, Refusal> {
    match &desk.hears(user)[..] {
        [CoreMessage::Finished(done)] => done.answer.clone().read::<AgentStart>(),
        other => panic!("{other:?}"),
    }
}
fn runs(desk: &mut Desk, user: &mut Someone) -> (ChildKey, AgentStarted) {
    let child = desk.there.0.borrow().holder.starting()[0];
    desk.holder(|holder| vec![holder.starts(child)]);
    (child, answer(desk, user).unwrap())
}

#[test]
fn a_floor_and_a_warning_when_the_release_is_unknown() {
    let (mut old, mut user) = desk("1.0.118");
    asks(&mut old, &mut user, start());
    let why = answer(&mut old, &mut user).unwrap_err();
    assert_eq!(why.code(), ErrorCode::NotInstalled);
    assert!(why.message().contains("1.0.118") && why.message().contains("1.0.119"));
    assert!(old.there.0.borrow().holder.starting().is_empty());
    let (mut desk, mut user) = desk("unknown");
    asks(&mut desk, &mut user, start());
    let (_, it) = runs(&mut desk, &mut user);
    assert!(it.warnings.unwrap().iter().any(|line| line.as_str().contains("release of Copilot")));
}

#[test]
fn the_start_gives_hooks_and_mcp_only_to_this_program() {
    let (mut desk, mut user) = desk("1.0.119");
    let disk = desk.there.0.borrow().files.clone();
    let home = String::from(desk.model().engine.home().unwrap().inside(".copilot").unwrap());
    disk.put(format!("{home}/settings.json"), "{}");
    let before = disk.tree(&home);
    let flags = Some(["--model", "gpt-5", "--reasoning-effort=high", "--no-auto-update"].map(String::from).into());
    asks(&mut desk, &mut user, AgentStart { flags, ..start() });
    let (child, it) = runs(&mut desk, &mut user);
    let program = desk.there.0.borrow().holder.launch(child);
    let arg = |flag: &str| program.argv.windows(2).find(|pair| pair[0] == flag).unwrap()[1].as_str();
    let env = |key: &str| program.env.iter().find_map(|entry| entry.strip_prefix(key)).unwrap();
    assert_eq!(arg("--session-id"), it.conversation.as_ref().unwrap().local.as_str());
    assert_eq!(env("DECKHAND_COPILOT_SESSION="), arg("--session-id"));
    assert!(arg("--plugin-dir").ends_with("/copilot") && !arg("--plugin-dir").starts_with(&home));
    assert!(arg("--plugin-dir").contains("/v2/core/chosen/current/"));
    assert_eq!((arg("--model"), arg("--effort")), ("gpt-5", "high"));
    assert!(program.argv.iter().any(|word| word == "--no-auto-update"));
    let mcp: Value = serde_json::from_str(arg("--additional-mcp-config")).unwrap();
    assert_eq!(
        mcp,
        json!({"mcpServers":{"deckhand":{"type":"local","command":env("DECKHAND_CLI="),"args":["mcp","--profile","copilot"],"tools":["*"],"env":{"DECKHAND_SOCKET":"${DECKHAND_SOCKET}","DECKHAND_TOKEN":"${DECKHAND_TOKEN}"}}}})
    );
    assert!(!program.argv.join(" ").contains(env("DECKHAND_TOKEN=")));
    assert_eq!(disk.tree(&home), before);
    assert!(matches!(harness::can(desk.model(), it.agent, &Do::Interrupt), harness::Can::No(_)));
    assert_eq!(harness::started(desk.model(), it.agent).unwrap().confinement, Confinement::NotKnown);
}

#[test]
fn a_trial_core_uses_its_own_cli_and_plugin_before_it_is_chosen() {
    let (mut desk, mut user) = desk("1.0.119");
    let disk = desk.there.0.borrow().files.clone();
    let core = desk.model().engine.data().inside("v2/core").unwrap();
    let current = core.inside("chosen/current").unwrap();
    let trial = core.inside("V2").unwrap();
    disk.rename(&current, &trial);
    disk.folder(core.inside("V1").unwrap());
    disk.link(current, core.inside("V1").unwrap());
    desk.core.learns(|setup| {
        setup.installed = Some(Line::new("V2").unwrap());
        setup.is_tried = true;
    });
    asks(&mut desk, &mut user, start());
    let (child, _) = runs(&mut desk, &mut user);
    let launch = desk.there.0.borrow().holder.launch(child);
    let prefix = format!("{}/", String::from(trial));
    assert!(launch.argv.windows(2).any(|pair| pair[0] == "--plugin-dir" && pair[1].starts_with(&prefix)));
    assert!(launch.env.iter().any(|entry| entry.starts_with(&format!("DECKHAND_CLI={prefix}"))));
}

// cli_test.odin:598–606,1013–1045 at the agent.report boundary. Substitute the id that the holder actually received.
fn reports(it: &AgentStarted) -> Vec<AgentReport> {
    include_str!("../../../../deckhand-harness/src/harness/recorded/copilot/hooks.jsonl")
        .lines()
        .map(|line| {
            let mut report: AgentReport = serde_json::from_str(line).unwrap();
            if let Some(says) = &mut report.conversation {
                says.conversation = it.conversation.clone().unwrap();
            }
            report
        })
        .collect()
}
fn hook(desk: &mut Desk, report: AgentReport) {
    let ran = desk.there.0.borrow().holder.ran.last().unwrap().clone();
    let token = Secret::new(ran.launch.env.iter().find_map(|entry| entry.strip_prefix("DECKHAND_TOKEN=")).unwrap());
    let mut cli = desk.opens(Peer::Program { line: vec![ran.id()], ours: None }, Client::Program(ProgramHello { token })).unwrap();
    desk.asks(&mut cli, report);
    assert_eq!(desk.answer(&mut cli), Heard::Done);
    desk.hangs_up(&cli);
    desk.later(Duration::from_millis(2));
}
#[test]
fn a_turn_report_alone_marks_an_adopted_copilot_as_heard() {
    let (mut desk, mut user) = desk("1.0.119");
    asks(&mut desk, &mut user, start());
    let (child, it) = runs(&mut desk, &mut user);
    desk.restart(Ends::Killed);
    desk.attaches();
    desk.holder(|holder| {
        holder.prints(child, b"\x1b[?2004h");
        holder.reads_confirms()
    });
    desk.later(Duration::from_millis(300));
    assert_eq!(harness::may_give(desk.model(), it.agent), Err(HeldWhy::Starting));
    hook(&mut desk, reports(&it).pop().unwrap()); // turn_ended, without sessionStart
    assert_eq!(harness::may_give(desk.model(), it.agent), Ok(()));
}

#[test]
fn recorded_hooks_after_adoption_and_a_crash_between_any_two() {
    for cut in 0..4 {
        let (mut desk, mut user) = desk("1.0.119");
        asks(&mut desk, &mut user, start());
        let (child, it) = runs(&mut desk, &mut user);
        assert!(matches!(activity::does(desk.model(), it.agent).unwrap().0, ActivityState::Unknown(_)));
        for (at, report) in reports(&it).into_iter().enumerate() {
            if at == cut {
                desk.restart(Ends::Killed);
                desk.attaches();
            }
            assert_eq!(harness::writers(desk.model()).count(), 1);
            assert_eq!(harness::started(desk.model(), it.agent).unwrap().child, child);
            hook(&mut desk, report);
            let state = activity::does(desk.model(), it.agent).unwrap().0;
            assert!(matches!((at, &state), (0 | 3, ActivityState::Idle(_)) | (1, ActivityState::Working(_)) | (2, ActivityState::NeedsUser(_))), "{at}: {state:?}");
        }
    }
}

#[test]
fn osc_alone_never_types_and_only_a_message_gets_paste_and_delayed_enter() {
    let (mut desk, mut user) = desk("1.0.119");
    asks(&mut desk, &mut user, start());
    let (child, it) = runs(&mut desk, &mut user);
    desk.holder(|holder| holder.reads_confirms());
    desk.holder(|holder| {
        holder.prints(child, b"\x1b[?2004h\x1b]7501;state=idle\x07");
        holder.sends(child)
    });
    desk.later(Duration::from_millis(300));
    let send = |desk: &mut Desk, text| desk.tries(|cx| harness::tell(cx, it.agent, Do::Prompt(Text::new(text).unwrap())).map(drop));
    for command in ["/clear", "  !ls", "@", "check @file.ts now", "hi\x1b[31m"] {
        assert_eq!(send(&mut desk, command).unwrap_err().code(), ErrorCode::BadArguments);
    }
    send(&mut desk, "email user@example.com\nplease\tnow").unwrap();
    let input = |desk: &mut Desk| {
        desk.later(Duration::ZERO);
        desk.holder(|holder| holder.reads_all());
        desk.holder(|holder| holder.reads_input(child, usize::MAX));
        desk.there.0.borrow().holder.got(child).0.to_vec()
    };
    assert_eq!(harness::may_give(desk.model(), it.agent), Err(HeldWhy::Starting));
    assert!(input(&mut desk).is_empty());
    hook(&mut desk, reports(&it).remove(0));
    let paste = "\x1b[200~email user@example.com\nplease\tnow\x1b[201~";
    assert_eq!(input(&mut desk), paste.as_bytes());
    desk.later(Duration::from_millis(79));
    assert_eq!(input(&mut desk), paste.as_bytes());
    desk.later(Duration::from_millis(1));
    assert_eq!(input(&mut desk), format!("{paste}\r").as_bytes());
    // Only a missing answer *after* a prompt counts as silence. Another hook recovers it.
    desk.later(Duration::from_secs(21));
    assert!(matches!(activity::does(desk.model(), it.agent).unwrap().0, ActivityState::Unknown(_)));
    hook(&mut desk, reports(&it).remove(1));
    assert!(matches!(activity::does(desk.model(), it.agent).unwrap().0, ActivityState::Working(_)));
}

#[test]
fn only_a_successful_start_publishes_an_id_and_an_old_hook_cannot_take_it() {
    let (mut desk, mut user) = desk("1.0.119");
    asks(&mut desk, &mut user, start());
    let (child, it) = runs(&mut desk, &mut user);
    let agent = it.agent;
    let old = it.conversation.clone().unwrap();
    // The user never spoke. No file was made, so another start will have a fresh id.
    desk.holder(|holder| vec![holder.ends(child, Some(0))]);
    let resume = || AgentResume { what: Ended::Agent(OneAgent { agent: AgentRef::Agent(agent) }), prompt: None, model: None, pick_model: None, size: None, anew: None };
    asks(&mut desk, &mut user, resume());
    let failed = desk.there.0.borrow().holder.starting()[0];
    assert_eq!(harness::started(desk.model(), agent).unwrap().conversation, Some(old.clone()));
    desk.holder(|holder| vec![holder.fails(failed, Step::Program, 2)]);
    assert!(answer(&mut desk, &mut user).is_err());
    assert_eq!(harness::started(desk.model(), agent).unwrap().conversation, Some(old.clone()));
    asks(&mut desk, &mut user, resume());
    let (again, now) = runs(&mut desk, &mut user);
    assert_ne!(now.conversation, Some(old));
    let AgentReport { began, conversation, facts, .. } = reports(&it).remove(0);
    desk.does(|cx| assert!(activity::saw(cx, agent, child, Seen { began, conversation, facts }).is_err()));
    assert_eq!(harness::started(desk.model(), agent).unwrap().conversation, now.conversation);
    assert!(matches!(activity::does(desk.model(), agent).unwrap().0, ActivityState::Unknown(_)));
    hook(&mut desk, reports(&now).remove(0));
    desk.holder(|holder| vec![holder.ends(again, Some(0))]);
    let saved = now.conversation.unwrap();
    let path = desk.model().engine.home().unwrap().inside(&format!(".copilot/session-state/{}/events.jsonl", saved.local.as_str())).unwrap();
    desk.there.0.borrow().files.put(path, json!({"type":"session.start","data":{"sessionId":saved.local.as_str()}}).to_string());
    asks(&mut desk, &mut user, resume());
    let (last, resumed) = runs(&mut desk, &mut user);
    assert_eq!(resumed.conversation, Some(saved.clone()));
    assert!(desk.there.0.borrow().holder.launch(last).argv.windows(2).any(|pair| pair == ["--session-id", saved.local.as_str()]));
}

#[test]
fn flags_cannot_redirect_the_tab_its_hooks_or_its_account() {
    let (mut desk, mut user) = desk("1.0.119");
    for flag in "--resume=x -r=x --continue --session-id=x --plugin-dir=/tmp --additional-mcp-config={} --config-dir=/tmp -p=x --prompt=x --acp --server --port=2 --remote --connect=x --worktree \
        --help --version --unknown positional --model --allow-all=true"
        .split_whitespace()
        .chain(["--model=a\nb", "--model=--plugin-dir"])
    {
        desk.asks(&mut user, AgentStart { flags: Some(vec![flag.into()]), ..start() });
        assert_eq!(desk.answer(&mut user), Heard::Refused(ErrorCode::BadArguments), "{flag}");
    }
    assert!(desk.there.0.borrow().holder.starting().is_empty());
    asks(&mut desk, &mut user, AgentStart { flags: Some(vec!["--deny-tool".into(), "shell".into()]), ..start() });
    let (child, _) = runs(&mut desk, &mut user);
    let launch = desk.there.0.borrow().holder.launch(child);
    assert!(launch.argv.iter().any(|arg| arg.contains("--no-shell")));
}

/// The malformed lines and managed/native names of copilot_memory_test.odin:313–357,443–462,498–535.
#[test]
fn old_chats_skip_bad_lines_and_count_each_managed_skill_once_per_session() {
    let disk = Disk::default();
    disk.link("/copilot-home", "/custom");
    let home = Place::new("/copilot-home").unwrap();
    let first = "aaaaaaaa-0000-4000-8000-000000000001";
    let second = "aaaaaaaa-0000-4000-8000-000000000002";
    let events = include_str!("../../../../deckhand-harness/src/harness/recorded/copilot/events.jsonl");
    let where_is = |id| format!("/custom/session-state/{id}");
    for id in [first, second] {
        let body = events.replace(first, id);
        let decoy = r#"{"type":"session.start","data":{"sessionId":"wrong"}}"#;
        let deep = format!(r#"{{"type":"session.start","data":{{"sessionId":"wrong","x":{}0{}}}}}"#, "[".repeat(70), "]".repeat(70));
        let mut body = format!("{}{decoy}\n{deep}\n\0\0\n{body}{{\"type\":", " ".repeat(limits::JSON_BYTES_MAX + 1));
        if id == second {
            body = body.replace("\"sessionId\":", "\"context\":{\"cwd\":\"/w/second\"},\"sessionId\":");
        }
        disk.put(format!("{}/events.jsonl", where_is(id)), body);
        disk.put(format!("{}/workspace.yaml", where_is(id)), "cwd: '/w/first'\n");
    }
    let skill = |name: &str| (Place::new(&format!("/notes/skills/{name}/SKILL.md")).unwrap(), SkillId::named(name).unwrap());
    let (at, used) = skill("cp-deploy-check");
    let (link, other) = skill("cp-never-used");
    disk.put(&at, "");
    disk.put("/native/skills/cp-never-used/SKILL.md", "");
    disk.link(&link, "/native/skills/cp-never-used/SKILL.md");
    let managed = [(at, used.clone()), (link, other)].into();
    let mut worker = a_worker(disk.files());
    let all = Copilot.find(&mut worker, &home, Which::All);
    assert_eq!(all.whole, Ok(()));
    assert_eq!(all.them.len(), 2);
    for (chat, (name, folder)) in all.them.iter().zip([(first, "/w/first"), (second, "/w/second")]) {
        let id = ConversationId::named(name).unwrap();
        assert_eq!(chat.conversation, id);
        assert_eq!(Copilot.find(&mut worker, &home, Which::One(&id)).them, std::slice::from_ref(chat));
        assert_eq!(chat.folder, Some(Place::new(folder).unwrap()));
        assert!(chat.began.is_some());
        for _ in 0..2 {
            assert_eq!(copilot_skills(&mut worker, &home, &id, &managed).unwrap(), [used.clone()].into());
        }
    }
    let other = Place::new("/other").unwrap();
    disk.link("/other/session-state", "/custom/session-state");
    let id = &all.them[0].conversation;
    assert!(Copilot.find(&mut worker, &other, Which::All).whole.is_err());
    assert!(Copilot.find(&mut worker, &other, Which::One(id)).them.is_empty());
    assert!(copilot_skills(&mut worker, &other, id, &managed).is_err());
    let nested = "aaaaaaaa-0000-4000-8000-000000000003";
    disk.put(format!("{}/nested/events.jsonl", where_is(nested)), events);
    assert_eq!(Copilot.find(&mut worker, &home, Which::All), all);
    let alias = "aaaaaaaa-0000-4000-8000-000000000004";
    disk.link(where_is(alias), where_is(first));
    disk.link(format!("{}/events.jsonl", where_is(nested)), format!("{}/events.jsonl", where_is(first)));
    for name in [alias, nested, "chat/../../secret"] {
        let id = ConversationId::named(name).unwrap();
        assert!(Copilot.find(&mut worker, &home, Which::One(&id)).them.is_empty());
        assert!(copilot_skills(&mut worker, &home, &id, &managed).is_err());
    }
}

#[test]
fn the_first_parseable_start_time_counts() {
    let disk = Disk::default();
    let home = Place::new("/custom").unwrap();
    let id = ConversationId::named("aaaaaaaa-0000-4000-8000-000000000001").unwrap();
    let mut worker = a_worker(disk.files());
    for (timestamp, ms) in [("", 1000), ("not a date", 1000), ("1970-01-01T00:00:02Z", 2000)] {
        let event = json!({"type":"session.start", "timestamp":timestamp, "data":{"startTime":"1970-01-01T00:00:01Z"}});
        disk.put(format!("/custom/session-state/{}/events.jsonl", id.local.as_str()), event.to_string());
        let found = Copilot.find(&mut worker, &home, Which::One(&id));
        assert_eq!(found.them[0].began, Some(Wall::at(ms)), "{timestamp:?}");
    }
}

#[test]
fn a_cancel_stops_the_skill_scan_even_in_the_middle_of_a_line() {
    let disk = Disk::default();
    let home = Place::new("/custom").unwrap();
    let id = ConversationId::named("aaaaaaaa-0000-4000-8000-000000000001").unwrap();
    let path = format!("/custom/session-state/{}/events.jsonl", id.local.as_str());
    let mut worker = a_worker(disk.files());
    let mut scan = || copilot_skills(&mut worker, &home, &id, &Default::default());
    disk.put(&path, "{}");
    assert!(scan().unwrap().is_empty());
    // A one-block scan ends with the read. Cancel at that same read in a longer scan.
    let first_block = disk.calls();
    disk.put(path, " ".repeat(1 << 20));
    disk.at_call(first_block - 1, |disk| disk.steps().is_cancelled(true));
    assert_eq!(scan().unwrap_err().code(), ErrorCode::Cancelled);
    assert_eq!(disk.calls(), 2 * first_block);
}

#[test]
fn missing_cli_or_plugin_refuses_before_launch() {
    for command in [true, false] {
        let (mut desk, mut user) = desk("1.0.119");
        let (cli, plugin) = super::installation(desk.model().engine.data(), None).unwrap();
        desk.there.0.borrow().files.delete(if command { cli } else { plugin });
        asks(&mut desk, &mut user, start());
        assert_eq!(answer(&mut desk, &mut user).unwrap_err().code(), ErrorCode::NotInstalled);
        assert!(desk.there.0.borrow().holder.starting().is_empty());
    }
}
