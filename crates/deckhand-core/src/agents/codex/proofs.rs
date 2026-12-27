//! Through the public start command and holder. No executable here is real.
use super::Codex;
use crate::{
    acp::{self, ChannelError},
    engine::{
        io::Peer,
        testing::{a_worker, always, disk::Disk},
        tokens::{Gets, Token},
    },
    harness::{Harness, Which},
    model::place::Place,
};
use crate::{
    activity,
    engine::{
        Setup,
        testing::{ALL, Cast, Desk, Ends, Heard, Someone, setup},
    },
    harness::{self, Do},
    launch,
    probe::Probe,
};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::ActivityState,
    command::agents::{AgentReport, AgentStart, AgentStarted},
    error::{ErrorCode, Refusal},
    message::CoreMessage,
    text::Text,
};
use deckhand_protocol::{
    agent::NewsItem,
    caller::{AgentRole, Caller},
    command::desk::PolicySet,
    hello::{Client, ProgramHello},
    id::{AgentId, ConversationId},
    policy::{Level, PolicyChange, PolicyPreset},
    text::Secret,
    which,
};
use serde_json::{Value, json};
use std::time::Duration;

fn desk(release: &str) -> (Desk, Someone) {
    static CAST: Cast = Cast {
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
    let mut desk = Desk::of(Setup { installed: None, ..setup() }, &CAST);
    desk.attaches();
    let bin = format!("/opt/Caskroom/codex/{release}");
    let disk = desk.there.0.borrow().files.clone();
    disk.put(format!("{bin}/scripted"), "");
    disk.mode(format!("{bin}/scripted"), 0o755);
    disk.put(format!("{bin}/codex"), "");
    disk.mode(format!("{bin}/codex"), 0o755);
    let cli = super::cli(desk.model().engine.data(), None).unwrap();
    disk.put(&cli, "stand-in");
    disk.mode(cli, 0o755);
    let home = String::from(desk.model().engine.home().unwrap().clone());
    disk.put(format!("{home}/.codex/config.toml"), "[hooks.state]");
    desk.does(|cx| {
        cx.model[Probe].set("keeps", "1");
        launch::users_environment(cx, [("HOME".into(), home), ("PATH".into(), bin)].into());
    });
    let user = desk.window();
    (desk, user)
}
fn start(desk: &mut Desk, who: &mut Someone, options: Value) -> Result<(ChildKey, AgentStarted), Refusal> {
    let mut what = json!({"harness":"codex","place":{"kind":"session"}});
    what.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
    desk.asks(who, serde_json::from_value::<AgentStart>(what).unwrap());
    assert_eq!(desk.answer(who), Heard::Pending);
    desk.works("Looks { harness");
    desk.holder(|h| h.reads_all());
    let child = desk.there.0.borrow().holder.starting().first().copied();
    if let Some(c) = child {
        desk.holder(|h| vec![h.starts(c)]);
    }
    match &desk.hears(who)[..] {
        [CoreMessage::Finished(it)] => {
            let started = it.answer.clone().read::<AgentStart>()?;
            Ok((child.unwrap(), started))
        }
        other => panic!("{other:?}"),
    }
}
#[test]
fn floors_and_warning() {
    for release in ["0.156.9", "0.157.0", "0.162.9", "0.163.0", "unknown"] {
        let (mut desk, mut user) = desk(release);
        let answer = start(&mut desk, &mut user, json!({}));
        if release == "0.156.9" {
            let why = answer.unwrap_err();
            assert_eq!(why.code(), ErrorCode::NotInstalled);
            assert!(why.message().contains(release) && why.message().contains("0.157.0"));
            continue;
        }
        let (child, it) = answer.unwrap();
        let launch = desk.there.0.borrow().holder.launch(child);
        let plain = matches!(release, "0.157.0" | "0.162.9");
        let warnings = it.warnings.unwrap_or_default();
        assert_eq!(warnings.iter().any(|s| s.as_str().contains("release of Codex")), release == "unknown");
        assert_eq!(warnings.iter().any(|s| s.as_str().contains("0.163.0")), plain);
        assert_eq!(launch.env.iter().any(|s| s.starts_with("DECKHAND_TOKEN=")), !plain);
        assert_eq!(launch.argv.iter().any(|s| s.starts_with("hooks.")), !plain);
        assert_eq!(launch.argv.iter().any(|s| s.starts_with("mcp_servers.")), !plain);
        assert_eq!(harness::writers(desk.model()).count(), 1);
        assert_eq!(matches!(harness::can(desk.model(), it.agent, &Do::Prompt(Text::new("hello").unwrap())), harness::Can::No(_)), plain);
    }
}

const ID: &str = "01a1d0d6-5353-7ff3-9308-ff91070ad530";
const SERVER: &str = include_str!("../../../../deckhand-harness/src/harness/recorded/codex/server.jsonl");
fn send(desk: &mut Desk, child: ChildKey, bytes: &[u8]) {
    desk.holder(|h| {
        h.prints(child, bytes);
        let mut frames = h.reads_all();
        frames.extend(h.sends(child));
        frames
    });
    desk.later(Duration::ZERO);
}
fn input(desk: &mut Desk, child: ChildKey) -> String {
    desk.holder(|h| h.reads_all());
    desk.holder(|h| h.reads_input(child, usize::MAX));
    String::from_utf8(desk.there.0.borrow().holder.got(child).0.to_vec()).unwrap()
}
#[test]
fn only_four_exact_handlers_and_mcp_by_name_without_writing_the_home() {
    let (mut desk, mut user) = desk("0.167.2");
    let home = String::from(desk.model().engine.home().unwrap().inside(".codex").unwrap());
    let disk = desk.there.0.borrow().files.clone();
    disk.put(format!("{home}/config.toml"), "[hooks.state.mine]\ntrusted_hash='my own'\n");
    let before = disk.tree(&home);
    for flag in ["--dangerously-bypass-hook-trust", "--config=hooks.state={}", "--config=hooks.Stop=[]", "--config=mcp_servers.deckhand.enabled=false", "--remote=x", "--cd=/elsewhere", "--no-daemon"]
    {
        let it: AgentStart = serde_json::from_value(json!({"harness":"codex","place":{"kind":"session"},"flags":[flag]})).unwrap();
        desk.asks(&mut user, it);
        assert_eq!(desk.answer(&mut user), Heard::Refused(ErrorCode::BadArguments), "{flag}");
    }
    let (child, it) = start(&mut desk, &mut user, json!({"model":"example"})).unwrap();
    let launch = desk.there.0.borrow().holder.launch(child);
    let args = launch.argv;
    assert!(args.windows(2).any(|p| p == ["--model", "example"]));
    assert!(args.iter().any(|s| s == "--no-daemon"));
    assert!(it.conversation.is_none());
    assert!(acp::channel(desk.model(), child).is_none());
    let config = args.windows(2).filter(|p| p[0] == "-c").map(|p| p[1].as_str()).collect::<Vec<_>>().join("\n");
    let parsed = config.parse::<toml_edit::DocumentMut>().unwrap();
    let state = parsed["hooks"]["state"].as_inline_table().unwrap();
    assert_eq!(state.len(), 4);
    for (event, key, arg) in [
        ("Stop", "stop", "stop"),
        ("SessionStart", "session_start", "session-start"),
        ("UserPromptSubmit", "user_prompt_submit", "prompt-submit"),
        ("PermissionRequest", "permission_request", "permission"),
    ] {
        let hook = &parsed["hooks"][event][0]["hooks"][0];
        assert_eq!(hook["timeout"].as_integer(), Some(10));
        let cmd = hook["command"].as_str().unwrap();
        assert!(cmd.ends_with(&format!("/deckhand' hook codex-{arg}")));
        let key_in_state = format!("/<session-flags>/config.toml:{key}:0:0");
        assert_eq!(state[&key_in_state].as_inline_table().unwrap()["trusted_hash"].as_str().unwrap(), super::hash(key, cmd));
    }
    assert_eq!(super::hash("stop", "'/opt/Tool Box/deckhand' hook codex-stop"), concat!("sha256:08609a643c372580eb33f06176cbc53e", "39f146cea22fb7610f908e5cf59f2fbc"));
    let mcp = &parsed["mcp_servers"]["deckhand"];
    assert_eq!(mcp["args"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect::<Vec<_>>(), ["mcp", "--profile", "codex", "--no-shell"]);
    assert_eq!(mcp["enabled"].as_bool(), Some(true));
    assert_eq!(mcp["tool_timeout_sec"].as_integer(), Some(620));
    assert_eq!(mcp["env_vars"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect::<Vec<_>>(), ["DECKHAND_SOCKET", "DECKHAND_TOKEN"]);
    assert!(!config.contains(launch.env.iter().find_map(|s| s.strip_prefix("DECKHAND_TOKEN=")).unwrap()));
    assert_eq!(disk.tree(&home), before);
}

#[test]
fn terminal_waits_for_osc_and_rechecks_before_enter() {
    for change in ["working", "submitted", "no paste", "unchanged"] {
        let (mut desk, mut user) = desk("0.167.2");
        let (child, it) = start(&mut desk, &mut user, json!({})).unwrap();
        send(&mut desk, child, b"\x1b[?2004h");
        desk.later(Duration::from_secs(21));
        let give = |desk: &mut Desk, text| desk.tries(|cx| harness::tell(cx, it.agent, Do::Prompt(Text::new(text).unwrap())).map(drop));
        for text in [" /quit", "!pwd", "$5", "safe @file", "safe $name", "safe $_", "bad\x1b"] {
            assert_eq!(give(&mut desk, text).unwrap_err().code(), ErrorCode::BadArguments);
        }
        give(&mut desk, "cost $5\n!ok a@b @").unwrap();
        assert!(input(&mut desk, child).is_empty());
        send(&mut desk, child, b"\x1b]7501;state=idle\x07");
        desk.later(Duration::from_millis(300));
        let paste = "\x1b[200~cost $5\n!ok a@b @\x1b[201~";
        assert_eq!(input(&mut desk, child), paste);
        match change {
            "working" => send(&mut desk, child, b"\x1b]7501;state=working\x07"),
            "submitted" => desk.does(|cx| {
                activity::saw(
                    cx,
                    it.agent,
                    child,
                    deckhand_protocol::activity::Seen { began: None, conversation: None, facts: vec![deckhand_protocol::agent::Fact::TurnBegan(deckhand_protocol::agent::TurnBeganFact::of("mine"))] },
                )
                .unwrap();
            }),
            "no paste" => send(&mut desk, child, b"\x1b[?2004l"),
            _ => (),
        }
        desk.later(Duration::from_millis(79));
        assert_eq!(input(&mut desk, child), paste);
        desk.later(Duration::from_millis(1));
        let enter = if change == "unchanged" { "\r" } else { "" };
        assert_eq!(input(&mut desk, child), format!("{paste}{enter}"), "{change}");
    }
}

#[test]
fn recorded_hooks_do_not_claim_a_thread_until_first_submission() {
    let (mut desk, mut user) = desk("0.163.0");
    let (child, it) = start(&mut desk, &mut user, json!({})).unwrap();
    assert!(harness::started(desk.model(), it.agent).unwrap().conversation.is_none());
    for (n, line) in include_str!("../../../../deckhand-harness/src/harness/recorded/codex/hooks.jsonl").lines().enumerate() {
        let ran = desk.there.0.borrow().holder.ran.last().unwrap().clone();
        let token = Secret::new(ran.launch.env.iter().find_map(|s| s.strip_prefix("DECKHAND_TOKEN=")).unwrap());
        let mut cli = desk.opens(Peer::Program { line: vec![ran.id()], ours: None }, Client::Program(ProgramHello { token })).unwrap();
        let report = serde_json::from_str::<AgentReport>(line).unwrap();
        desk.asks(&mut cli, report);
        assert_eq!(desk.answer(&mut cli), Heard::Done);
        desk.hangs_up(&cli);
        desk.later(Duration::from_millis(2));
        let status = activity::does(desk.model(), it.agent).unwrap().0;
        assert!(matches!((n, &status), (0 | 3, ActivityState::Idle(_)) | (1, ActivityState::Working(_)) | (2, ActivityState::NeedsUser(_))), "{status:?}");
        assert_eq!(harness::started(desk.model(), it.agent).unwrap().child, child);
        assert_eq!(harness::started(desk.model(), it.agent).unwrap().conversation, Some(ConversationId::named(ID).unwrap()));
    }
}

fn native() -> (Desk, ChildKey, AgentId, AgentId) {
    let (mut desk, mut user) = desk("0.167.2");
    let bin = launch::users_have(desk.model(), "PATH").unwrap().to_owned();
    let home = String::from(desk.model().engine.home().unwrap().clone());
    desk.there.0.borrow().files.folder("/selected");
    desk.does(|cx| launch::users_environment(cx, [("HOME".into(), home), ("PATH".into(), bin), ("CODEX_HOME".into(), "/selected".into())].into()));
    let role = AgentRole::TabAgent;
    desk.asks(&mut user, PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: Some(role) }), place: which::Place::Default(which::Yes) });
    assert_eq!(desk.answer(&mut user), Heard::Done);
    let (_, parent) = start(&mut desk, &mut user, json!({"harness":"scripted"})).unwrap();
    let mut who = desk.program(Token { caller: Caller::Agent { agent: parent.agent, role }, gets: Gets::Nothing, tab: parent.tab, session: parent.session, good: always() });
    let (child, it) = start(&mut desk, &mut who, json!({"place":{"kind":"child"},"model":"example","prompt":"Check it"})).unwrap();
    assert!(desk.there.0.borrow().holder.launch(child).env.iter().any(|s| s == "CODEX_HOME=/selected"));
    assert!(desk.there.0.borrow().holder.launch(child).argv.iter().any(|s| s == "app-server"));
    assert_eq!(input(&mut desk, child).lines().count(), 1);
    (desk, child, it.agent, parent.agent)
}
fn lines(desk: &Desk, agent: AgentId) -> Vec<Value> {
    let home = String::from(harness::started(desk.model(), agent).unwrap().account.as_ref().unwrap().folder.clone());
    SERVER.replace("/test-home", &home).lines().map(|s| serde_json::from_str(s).unwrap()).collect()
}
fn push(desk: &mut Desk, child: ChildKey, line: &Value) {
    send(desk, child, format!("{line}\n").as_bytes());
}
#[test]
fn recorded_server_survives_a_kill_at_every_boundary_and_delivers_one_result() {
    for cut in 0..=SERVER.lines().count() {
        let (mut desk, child, agent, parent) = native();
        let stream = lines(&desk, agent);
        for i in 0..=stream.len() {
            if i == cut {
                desk.restart(Ends::Killed);
                desk.attaches();
            }
            let wrote = input(&mut desk, child);
            if i < 3 {
                assert!(!wrote.contains("turn/start"));
            }
            if let Some(line) = stream.get(i) {
                push(&mut desk, child, line);
            }
            if (3..7).contains(&i) {
                assert!(matches!(activity::does(desk.model(), agent).unwrap().0, ActivityState::Working(_)), "cut={cut},i={i}: {:?}", acp::channel(desk.model(), child).unwrap().error());
            }
        }
        let wrote = input(&mut desk, child);
        let said: Vec<Value> = wrote.lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        assert_eq!(said.iter().map(|s| s["method"].as_str().unwrap()).collect::<Vec<_>>(), ["initialize", "initialized", "account/read", "thread/start", "turn/start"]);
        assert!(said.iter().all(|s| s.get("jsonrpc").is_none()));
        assert_eq!(said[4]["params"]["model"], "example");
        assert_eq!(said[4]["params"]["input"][0]["text"], "Check it");
        let ch = acp::channel(desk.model(), child).unwrap();
        assert!(ch.turn.is_none());
        assert_eq!(serde_json::to_string(&ch.chat).unwrap().matches("Done.").count(), 1);
        desk.holder(|h| vec![h.ends(child, Some(0))]);
        desk.later(Duration::from_secs(6));
        let mut results = vec![];
        desk.does(|cx| {
            for news in activity::takes(cx, parent) {
                if let NewsItem::Agent(it) = news.news
                    && it.agent == agent
                    && let Some(result) = it.result
                {
                    results.push(result.as_str().to_owned());
                }
            }
        });
        assert_eq!(results, ["Done."], "cut={cut}");
        assert!(matches!(activity::does(desk.model(),agent).unwrap().0,ActivityState::Exited(ref it) if matches!(it.outcome,deckhand_protocol::activity::Outcome::Done(_))));
    }
}
#[test]
fn exit_after_reattachment_and_broken_input_needs_no_more_output() {
    let (mut desk, child, agent, _) = native();
    for line in lines(&desk, agent).into_iter().take(5) {
        push(&mut desk, child, &line);
        input(&mut desk, child);
    }
    desk.restart(Ends::Killed);
    desk.attaches();
    desk.holder(|h| vec![h.reads_no_more(child)]);
    assert!(matches!(acp::channel(desk.model(), child).unwrap().error(), Some(ChannelError::ProcessEnded { .. })));
    desk.holder(|h| vec![h.ends(child, Some(1))]);
    desk.later(Duration::from_secs(6));
    assert!(matches!(activity::does(desk.model(), agent).unwrap().0, ActivityState::Exited(_)));
}
#[test]
fn wrong_home_sign_out_model_swap_and_bad_order_fail_closed() {
    for (at, line) in [
        (0, json!({"id":1,"result":{"codexHome":"/another"}})),
        (0, json!({"id":1,"result":{}})),
        (1, json!({"id":2,"result":{"account":null,"requiresOpenaiAuth":true}})),
        (2, json!({"id":3,"result":{"thread":{"id":ID},"model":"other","approvalPolicy":"on-request"}})),
        (0, json!({"id":9,"result":{}})),
        (0, json!({"method":"turn/completed","params":{"threadId":ID}})),
        (0, json!({"jsonrpc":"2.0","id":1,"result":{}})),
        (3, json!({"method":"account/updated","params":{}})),
    ] {
        let (mut desk, child, agent, parent) = native();
        for before in lines(&desk, agent).into_iter().take(at) {
            push(&mut desk, child, &before);
            input(&mut desk, child);
        }
        if at == 1 {
            desk.restart(Ends::Killed);
            desk.attaches();
            input(&mut desk, child);
        }
        push(&mut desk, child, &line);
        let ch = acp::channel(desk.model(), child).unwrap();
        let err = ch.error().expect("typed failure");
        assert_eq!(matches!(err, ChannelError::SignInRequired { .. }), at == 1);
        if at < 3 {
            assert!(!input(&mut desk, child).contains("turn/start"));
        }
        assert!(launch::runs_now(desk.model(), harness::started(desk.model(), parent).unwrap().child));
    }
}

// A single uncompressed zstd block with an explicit window. No dependence on a compressor's heuristics.
fn packed(bytes: &[u8], log: u8) -> Vec<u8> {
    let header = [0x28, 0xb5, 0x2f, 0xfd, 0, (log - 10) << 3];
    let size = ((bytes.len() << 3) | 1).to_le_bytes();
    [&header[..], &size[..3], bytes].concat()
}
#[test]
fn rollout_bounds_and_plain_precedence() {
    let disk = Disk::default();
    let home = Place::new("/account").unwrap();
    let mut worker = a_worker(disk.files());
    let path = format!("/account/sessions/2026/11/12/rollout-2026-11-12T10-00-00-{ID}.jsonl");
    let zst = format!("{path}.zst");
    let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":"/project","source":"cli"}}).to_string();
    let exact = format!("{meta:<65535}\n");
    let over = format!("{meta:<65535} \n");
    let good = packed(exact.as_bytes(), 23);
    let mut prefix = vec![0x50, 0x2a, 0x4d, 0x18, 0, 0, 4, 0];
    prefix.resize(262_152, 0);
    prefix.extend_from_slice(&good);
    let id = ConversationId::named(ID).unwrap();
    for suffix in [".gz", ".zst.tmp"] {
        disk.put(format!("{path}{suffix}"), exact.clone());
    }
    let mut listed = || {
        let all = Codex.find(&mut worker, &home, Which::All);
        assert_eq!(all.whole, Ok(()));
        assert_eq!(Codex.find(&mut worker, &home, Which::One(&id)), all);
        all.them.into_iter().map(|it| String::from(it.folder.unwrap())).collect::<Vec<_>>()
    };
    for bad in [
        vec![],
        vec![1, 2],
        good[..10].to_vec(),
        packed(exact.as_bytes(), 24),
        packed(over.as_bytes(), 23),
        prefix,
        packed(meta.as_bytes(), 23),
        packed(format!("{}\n", meta.replace(ID, "other")).as_bytes(), 23),
    ] {
        disk.put(&zst, bad);
        assert!(listed().is_empty());
    }
    disk.put(&zst, good);
    // An unreadable listing is unknown, not gone. The next ordinary scan retries it.
    disk.fails(0, 1);
    assert!(Codex.find(&mut a_worker(disk.files()), &home, Which::All).whole.is_err());
    assert_eq!(listed(), ["/project"]);
    for bad in
        [meta.clone(), over, format!("{}\n", meta.replace("cli", "exec")), format!("{}\n", meta.replace("/project", "relative")), format!("{}\n", meta.replace(ID, "wrong")), format!("{{\n{exact}")]
    {
        disk.put(&path, bad);
        assert!(listed().is_empty());
    }
    let folder = "/home/test/Documents/Codex/date/slug";
    disk.put(&path, format!("{}\n", meta.replace("cli", "vscode").replace("/project", folder)));
    assert_eq!(listed(), [folder]);
    let chat = Codex.find(&mut worker, &home, Which::One(&id)).them.remove(0);
    assert!(Codex.check_resume(&home, &chat).is_err());
    assert!(Codex.check_resume(&Place::new(folder).unwrap(), &chat).is_ok());
    disk.delete(&path);
    disk.delete(&zst);
    disk.put("/other", exact);
    disk.link(&path, "/other");
    assert!(Codex.find(&mut worker, &home, Which::All).them.is_empty());
    disk.link("/second/sessions", "/account/sessions");
    assert!(Codex.find(&mut worker, &Place::new("/second").unwrap(), Which::One(&id)).whole.is_err());
}
#[test]
fn last_valid_title_per_home_without_following_links() {
    let disk = Disk::default();
    let mut worker = a_worker(disk.files());
    let id = ConversationId::named(ID).unwrap();
    for name in ["one", "two"] {
        let home = Place::new(&format!("/{name}")).unwrap();
        let title = |s: &str| json!({"id":ID,"thread_name":s}).to_string();
        let path = format!("/{name}/session_index.jsonl");
        disk.put(&path, format!("{}\n{{bad}}\n{}\n{}\n{{", title("before"), title(name), title(&"x".repeat(16_384))));
        assert_eq!(super::codex_titles(&mut worker, &home).unwrap()[&id].as_str(), name);
        disk.delete(&path);
        disk.link(&path, "/other");
        assert!(super::codex_titles(&mut worker, &home).is_err());
    }
}

#[test]
fn evidence_survives_kill_and_interrupt_waits_for_completion() {
    let (mut desk, child, agent, _) = native();
    for before in lines(&desk, agent).into_iter().take(5) {
        push(&mut desk, child, &before);
        input(&mut desk, child);
    }
    push(&mut desk, child, &json!({"method":"item/started","params":{"threadId":ID,"turnId":"one","item":{"id":"cmd","type":"commandExecution","command":"pwd"}}}));
    desk.restart(Ends::Killed);
    desk.attaches();
    let request = json!({"method":"item/commandExecution/requestApproval","id":4,"params":{"threadId":ID,"turnId":"one","itemId":"cmd"}});
    push(&mut desk, child, &request);
    let ch = acp::channel(desk.model(), child).unwrap();
    assert!(matches!(activity::does(desk.model(), agent).unwrap().0, ActivityState::NeedsUser(_)));
    let open = &ch.server_requests[&acp::RpcId::Int(4)];
    assert_eq!(open.permission_binding().unwrap().fingerprint.command.as_deref(), Some("pwd"));
    let ask = open.ask().unwrap();
    desk.tries(|cx| acp::decline_permission(cx, ask)).unwrap();
    let said = input(&mut desk, child);
    assert!(said.contains(r#""decision":"decline""#));
    assert!(!acp::can_auto_continue(desk.model(), child));
    desk.tries(|cx| acp::cancel_turn(cx, child)).unwrap();
    let said = input(&mut desk, child);
    let cancel: Value = serde_json::from_str(said.lines().last().unwrap()).unwrap();
    assert_eq!(cancel["method"], "turn/interrupt");
    assert_eq!(cancel["params"], json!({"threadId":ID,"turnId":"one"}));
    push(&mut desk, child, &json!({"id":cancel["id"],"result":{}}));
    assert!(acp::channel(desk.model(), child).unwrap().turn.as_ref().unwrap().cancelling);
    push(&mut desk, child, &json!({"method":"turn/completed","params":{"threadId":ID,"turn":{"id":"one","status":"interrupted"}}}));
    let ch = acp::channel(desk.model(), child).unwrap();
    assert!(ch.is_open() && ch.turn.is_none() && ch.last_turn_user_refused);
}
