//! Through the public start command and holder. No executable here is real.
use super::Codex;
use crate::{
    acp::{self, ChannelError},
    engine::{
        io::{Peer, Work},
        testing::{a_worker, always, disk::Disk},
        tokens::{Gets, Token},
    },
    harness::{Harness, Talk, Which, Wish},
    model::place::Place,
    policy::StartedBy,
};
use crate::{
    activity,
    engine::{
        Setup,
        testing::{ALL, Cast, Desk, Ends, Heard, Someone, setup},
    },
    harness::{self, Do},
    launch,
    probe::{Notes, Probe},
};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::ActivityState,
    command::agents::{AgentConfigure, AgentInterrupt, AgentReport, AgentStart, AgentStarted, FlagsSetting, HarnessSetting, SkipPermissionsSetting},
    error::{ErrorCode, Refusal},
    message::CoreMessage,
    text::Text,
};
use deckhand_protocol::{
    agent::{AgentRef, NewsItem},
    caller::{AgentRole, Caller, Placement},
    command::desk::PolicySet,
    hello::{Client, ProgramHello},
    id::{AgentId, ConversationId, TabId},
    policy::{Level, PolicyChange, PolicyPreset},
    text::{Line, Secret},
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
    let bin = if release.contains('-') { format!("/opt/packages/standalone/releases/{release}/bin") } else { format!("/opt/Caskroom/codex/{release}") };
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
        let (mut desk, mut user) = desk(&format!("{release}-aarch64-apple-darwin"));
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
        if n > 0 {
            desk.restart(Ends::Killed);
            desk.attaches();
        }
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
    desk.there.0.borrow().files.folder("/selected");
    select(&mut desk, "/selected");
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
        (3, json!({"method":"model/rerouted","params":{}})),
        (3, json!({"method":"thread/settings/updated","params":{}})),
        (3, json!({"method":"error","params":{"willRetry":false}})),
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
    let mut user = desk.window();
    desk.asks(&mut user, AgentInterrupt { agent: AgentRef::Agent(agent) });
    assert_eq!(desk.answer(&mut user), Heard::Done);
    assert!(desk.tries(|cx| harness::tell(cx, agent, Do::Interrupt).map(drop)).is_err());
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

// A tab without a terminal exercises the adapter independently of the sessions front door.
fn wish() -> Wish {
    Wish {
        agent: AgentId::here(7),
        owner: launch::Owner::Tab(TabId::here(7)),
        session: None,
        harness: "codex".parse().unwrap(),
        by: StartedBy::User { role: AgentRole::TabAgent, asked: None },
        by_hand: true,
        gives_flags: true,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: None,
        folder: Place::new("/project").unwrap(),
        placement: Placement::Host,
        title: None,
        talk: Talk::New,
        atlas: None,
        anew: false,
        chosen: harness::Chosen { model: Some(Line::cleaned("example")), thinking: Some(Line::cleaned("high")), ..Default::default() },
        picked: None,
        prompt: None,
        tools: vec![],
        size: None,
    }
}
fn look(desk: &mut Desk, it: &Wish) -> Result<harness::Saw, Refusal> {
    let work = desk.tries(|cx| harness::looks(cx, it))?;
    let disk = desk.there.0.borrow().files.clone();
    disk.folder("/project");
    work.work(&mut a_worker(disk.files()))
}
fn run(desk: &mut Desk, it: &Wish) -> Result<harness::Begun, Refusal> {
    let saw = look(desk, it)?;
    let began = desk.tries(|cx| {
        let began = harness::start(cx, it, &saw)?;
        cx.model[Probe].set("child.7", &began.child.get().to_string());
        Ok(began)
    })?;
    desk.holder(|h| {
        let mut events = h.reads_all();
        events.push(h.starts(began.child));
        events
    });
    Ok(began)
}
fn select(desk: &mut Desk, path: &str) {
    let bin = launch::users_have(desk.model(), "PATH").unwrap().to_owned();
    let home = String::from(desk.model().engine.home().unwrap().clone());
    desk.does(|cx| launch::users_environment(cx, [("HOME".into(), home), ("PATH".into(), bin), ("CODEX_HOME".into(), path.into())].into()));
}
fn resume(desk: &Desk) -> Wish {
    let home = String::from(desk.model().engine.home().unwrap().inside(".codex").unwrap());
    desk.there
        .0
        .borrow()
        .files
        .put(format!("{home}/sessions/2026/11/12/rollout-2026-11-12T10-00-00-{ID}.jsonl"), format!("{}\n", json!({"type":"session_meta","payload":{"id":ID,"cwd":"/project","source":"cli"}})));
    Wish { talk: Talk::GoesOn { conversation: ConversationId::named(ID).unwrap(), began: None, or_new: false }, ..wish() }
}
#[test]
fn resolved_home_is_bound_to_the_selected_launch() {
    let (mut desk, _) = desk("0.167.2");
    let disk = desk.there.0.borrow().files.clone();
    disk.folder("/real");
    disk.link("/alias", "/real");
    select(&mut desk, "/alias");
    let mut it = wish();
    use deckhand_protocol::policy::Bounds;
    it.by = StartedBy::User { role: AgentRole::TabAgent, asked: Some(Box::new(Bounds { shell: false, ..Bounds::none() })) };
    assert_eq!(run(&mut desk, &it).unwrap_err().code(), ErrorCode::CantNarrow);
    let it = wish();
    let saw = look(&mut desk, &it).unwrap();
    let unresolved = harness::Saw { resolved_home: None, ..saw.clone() };
    assert_eq!(desk.tries(|cx| harness::start(cx, &it, &unresolved)).unwrap_err().code(), ErrorCode::NotReadable);
    select(&mut desk, "/other");
    assert_eq!(desk.tries(|cx| harness::start(cx, &it, &saw)).unwrap_err().code(), ErrorCode::NotNow);
    select(&mut desk, "/alias");
    let child = run(&mut desk, &it).unwrap().child;
    desk.restart(Ends::Killed);
    desk.attaches();
    push(&mut desk, child, &json!({"id":1,"result":{"codexHome":"/real"}}));
    assert!(input(&mut desk, child).contains("account/read"));
}
#[test]
fn default_home_link_accepts_only_the_two_selected_names() {
    for reply in ["logical", "/resolved", "/third"] {
        let (mut desk, _) = desk("0.167.2");
        let disk = desk.there.0.borrow().files.clone();
        let home = String::from(desk.model().engine.home().unwrap().inside(".codex").unwrap());
        disk.delete(&home);
        disk.folder("/resolved");
        disk.link(&home, "/resolved");
        let child = run(&mut desk, &wish()).unwrap().child;
        let launch = desk.there.0.borrow().holder.launch(child);
        desk.restart(Ends::Killed);
        desk.attaches();
        let path = if reply == "logical" { &home } else { reply };
        push(&mut desk, child, &json!({"id":1,"result":{"codexHome":path}}));
        assert_eq!(input(&mut desk, child).contains("account/read"), reply != "/third", "{reply}");
        assert_eq!(acp::channel(desk.model(), child).unwrap().is_open(), reply != "/third");
        assert!(launch.env.iter().any(|var| var == "CODEX_HOME=/resolved"));
    }
}
#[test]
fn inherited_terminal_settings_warn_but_explicit_flags_and_restrictions_refuse() {
    for (flags, ok) in [(Some("--no-alt-screen --strict-config"), true), (None, true), (Some("--sandbox read-only"), false)] {
        let (mut desk, mut user) = desk("0.167.2");
        let set = flags.map_or(HarnessSetting::SkipPermissions(SkipPermissionsSetting { on: Some(true) }), |flags| HarnessSetting::Flags(FlagsSetting { flags: Some(Line::cleaned(flags)) }));
        desk.asks(&mut user, AgentConfigure { harness: "codex".parse().unwrap(), place: which::Place::Default(which::Yes), set });
        if let Heard::Asks(ask, _, Some(token)) = desk.answer(&mut user) {
            desk.asks(&mut user, deckhand_protocol::command::desk::ConfirmAccept { ask, token });
            assert_eq!(desk.answer(&mut user), Heard::Done);
        }
        let mut it = wish();
        it.chosen.flags.push("--no-alt-screen".into());
        assert_eq!(run(&mut desk, &it).unwrap_err().code(), ErrorCode::Unsupported);
        it.chosen.flags.clear();
        let began = run(&mut desk, &it);
        if !ok {
            assert_eq!(began.unwrap_err().code(), ErrorCode::Unsupported);
            continue;
        }
        let began = began.unwrap();
        assert!(began.warnings.iter().any(|s| s.as_str().contains("terminal")));
        let args = desk.there.0.borrow().holder.launch(began.child).argv;
        assert!(args.iter().any(|s| s == "model_reasoning_effort=\"high\""));
        assert!(!args.iter().any(|s| s.starts_with("--")));
    }
}
fn tell(desk: &mut Desk, agent: AgentId, what: Do, key: &str) {
    desk.tries(|cx| {
        let on = harness::tell(cx, agent, what)?;
        cx.begin(on, Notes(key.into()))
    })
    .unwrap();
}
#[test]
fn synchronous_interrupt_withdraws_an_unoffered_prompt() {
    let (mut desk, _) = desk("0.167.2");
    let it = wish();
    let child = run(&mut desk, &it).unwrap().child;
    for line in lines(&desk, it.agent).into_iter().take(3) {
        push(&mut desk, child, &line);
        input(&mut desk, child);
    }
    desk.there.0.borrow_mut().holder.full = true;
    tell(&mut desk, it.agent, Do::Prompt(Text::new("hold").unwrap()), "prompt");
    // The holder has space again, but no room notification has flushed the queued prompt yet.
    desk.there.0.borrow_mut().holder.full = false;
    tell(&mut desk, it.agent, Do::Interrupt, "stop");
    desk.later(Duration::ZERO);
    assert_eq!(desk.model()[Probe].live("prompt"), Some("interrupted"));
    assert_eq!(desk.model()[Probe].live("stop"), Some("ok"));
    assert!(acp::channel(desk.model(), child).unwrap().turn.is_none());
    assert!(!input(&mut desk, child).contains("turn/start"));
}
#[test]
fn synchronous_interrupt_commits_fatal_partial_approval_cleanup() {
    use deckhand_holder_wire::{launch::Kind, message::ToCore};
    let (mut desk, child, agent, _) = native();
    for line in lines(&desk, agent).into_iter().take(5) {
        push(&mut desk, child, &line);
        input(&mut desk, child);
    }
    push(&mut desk, child, &json!({"method":"item/commandExecution/requestApproval","id":4,"params":{"threadId":ID,"turnId":"one","itemId":"cmd","command":"pwd"}}));
    let ask = acp::channel(desk.model(), child).unwrap().server_requests[&acp::RpcId::Int(4)].ask().unwrap();
    desk.tries(|cx| acp::approve_permission(cx, ask)).unwrap();
    let mut record = desk.there.0.borrow_mut().holder.record(child);
    record.input.accepted += 1;
    desk.holder(|_| vec![crate::engine::testing::holder::frame(&ToCore::Child { key: child, kind: Kind::Stdio, record })]);
    assert!(acp::channel(desk.model(), child).unwrap().outbox.front().unwrap().prefix_confirmed);
    tell(&mut desk, agent, Do::Interrupt, "stop");
    desk.later(Duration::ZERO);
    assert_eq!(desk.model()[Probe].live("stop"), Some("interrupted"));
    let ch = acp::channel(desk.model(), child).unwrap();
    assert!(matches!(ch.error(), Some(ChannelError::ProtocolViolation { .. })));
    assert!(ch.turn.is_none() && ch.server_requests.is_empty());
    assert!(!launch::runs_now(desk.model(), child));
}
#[test]
fn prompt_and_interrupt_settle_only_their_own_turn() {
    for outcome in ["failed", "reordered", "refused", "invalidated", "acknowledged", "interrupt failed"] {
        let (mut desk, _) = desk("0.167.2");
        let it = wish();
        let child = run(&mut desk, &it).unwrap().child;
        let stream = lines(&desk, it.agent);
        for line in &stream[..3] {
            push(&mut desk, child, line);
            input(&mut desk, child);
        }
        if outcome == "invalidated" {
            use deckhand_holder_wire::message::{Code, ToCore};
            desk.holder(|_| vec![crate::engine::testing::holder::frame(&ToCore::Refused { key: Some(child), code: Code::InputFull, wire: 0, text: "full" })]);
        }
        tell(&mut desk, it.agent, Do::Prompt(Text::new("one").unwrap()), "prompt");
        input(&mut desk, child);
        tell(&mut desk, it.agent, Do::Interrupt, "stop");
        if outcome == "invalidated" {
            desk.holder(|h| vec![h.says(child)]);
            assert_eq!(desk.model()[Probe].live("prompt"), Some("interrupted"));
            assert_eq!(desk.model()[Probe].live("stop"), Some("ok"));
            assert!(!input(&mut desk, child).contains("turn/start"));
            continue;
        }
        if outcome == "refused" {
            push(&mut desk, child, &json!({"id":4,"error":{"code":-1,"message":"no"}}));
            for key in ["prompt", "stop"] {
                assert_eq!(desk.model()[Probe].live(key), Some("interrupted"));
            }
            continue;
        }
        push(&mut desk, child, &stream[3]);
        assert_eq!(desk.model()[Probe].live("prompt"), Some("ok"));
        assert_eq!(desk.model()[Probe].live("stop"), None);
        assert!(input(&mut desk, child).contains("turn/interrupt"));
        push(&mut desk, child, &stream[4]);
        if outcome == "interrupt failed" {
            push(&mut desk, child, &json!({"id":5,"error":{"code":-1,"message":"no"}}));
            assert_eq!(desk.model()[Probe].live("stop"), Some("interrupted"));
            continue;
        }
        if outcome == "acknowledged" {
            push(&mut desk, child, &json!({"id":5,"result":{}}));
            assert_eq!(desk.model()[Probe].live("stop"), Some("ok"));
            assert!(acp::channel(desk.model(), child).unwrap().turn.is_some());
        }
        let mut end = stream[7].clone();
        end["params"]["turn"]["status"] = json!(if outcome == "failed" { "failed" } else { "interrupted" });
        push(&mut desk, child, &end);
        assert_eq!(desk.model()[Probe].live("stop"), Some(if outcome == "failed" { "interrupted" } else { "ok" }));
        tell(&mut desk, it.agent, Do::Prompt(Text::new("two").unwrap()), "second");
        input(&mut desk, child);
        if outcome != "acknowledged" {
            push(&mut desk, child, &json!({"id":5,"result":{}}));
        }
        assert_eq!(desk.model()[Probe].live("second"), None);
        push(&mut desk, child, &json!({"id":6,"result":{"turn":{"id":"two"}}}));
        assert_eq!(desk.model()[Probe].live("second"), Some("ok"));
    }
}
#[test]
fn resume_thread_and_keep_a_tab_open_after_completion() {
    for bad in ["id", "model", "none"] {
        let (mut desk, _) = desk("0.167.2");
        let it = resume(&desk);
        let child = run(&mut desk, &it).unwrap().child;
        let mut stream = lines(&desk, it.agent);
        stream[1]["result"] = json!({"account":null,"requiresOpenaiAuth":false});
        if bad == "id" {
            stream[2]["result"]["thread"]["id"] = json!("01a1d0d6-5353-7ff3-9308-ff91070ad531");
        }
        if bad == "model" {
            stream[2]["result"]["model"] = json!("other");
        }
        for line in &stream[..2] {
            push(&mut desk, child, line);
        }
        let req: Value = serde_json::from_str(input(&mut desk, child).lines().last().unwrap()).unwrap();
        assert_eq!(req["method"], "thread/resume");
        assert_eq!(req["params"]["threadId"], ID);
        assert_eq!(req["params"]["model"], "example");
        push(&mut desk, child, &stream[2]);
        if bad != "none" {
            assert!(acp::channel(desk.model(), child).unwrap().error().is_some());
            continue;
        }
        tell(&mut desk, it.agent, Do::Prompt(Text::new("one").unwrap()), "first");
        // The first response may race the holder receipt. Never remove already offered bytes to make room for turn two.
        for line in &stream[3..] {
            push(&mut desk, child, line);
        }
        tell(&mut desk, it.agent, Do::Prompt(Text::new("two").unwrap()), "second");
        let wrote = input(&mut desk, child);
        assert_eq!(wrote.matches("turn/start").count(), 2, "{wrote}");
    }
}
#[test]
fn file_changes_need_the_displayed_once_option() {
    for once in [true, false] {
        let (mut desk, _) = desk("0.167.2");
        let it = wish();
        let child = run(&mut desk, &it).unwrap().child;
        desk.there.0.borrow().files.folder("/project/sub");
        let stream = lines(&desk, it.agent);
        for line in &stream[..3] {
            push(&mut desk, child, line);
        }
        tell(&mut desk, it.agent, Do::Prompt(Text::new("edit").unwrap()), "first");
        input(&mut desk, child);
        for line in &stream[3..5] {
            push(&mut desk, child, line);
        }
        for line in include_str!("../../../../deckhand-harness/src/harness/recorded/codex/edits.jsonl").lines() {
            let mut msg: Value = serde_json::from_str(line).unwrap();
            if !once && msg["id"] == 9 {
                msg["params"]["availableDecisions"] = json!(["acceptForSession", "decline"]);
            }
            push(&mut desk, child, &msg);
        }
        if desk.is_at_work("CheckPermissionPaths") {
            desk.works("CheckPermissionPaths");
        }
        let ch = acp::channel(desk.model(), child).unwrap();
        assert_eq!((ch.session_config.context_used, ch.session_config.context_window), (Some(37), Some(8192)));
        assert!(serde_json::to_string(&ch.chat).unwrap().contains("Checking the patch."));
        let req = &ch.server_requests[&acp::RpcId::Int(9)];
        if once {
            let action = &req.permission_binding().unwrap().fingerprint;
            assert!(action.has_diff && action.paths.contains(&"/project/file".into()) && action.paths.contains(&"/project/sub".into()), "{action:?}");
            let ask = req.ask().unwrap();
            desk.tries(|cx| acp::approve_permission(cx, ask)).unwrap();
        } else {
            assert!(req.ask().is_none(), "a persistent grant isn't an option");
        }
        while desk.is_at_work("CheckPermissionPaths") {
            desk.works("CheckPermissionPaths");
        }
        let wrote = input(&mut desk, child);
        let reply: Value = serde_json::from_str(wrote.lines().last().unwrap()).unwrap();
        assert_eq!(reply, json!({"id":9,"result":{"decision":if once{"accept"}else{"decline"}}}));
    }
}
#[test]
fn plain_resume_reserves_the_writer_and_has_no_integrated_features() {
    for release in ["0.160.0", "0.163.0"] {
        let (mut desk, _) = desk(release);
        let cli = super::cli(desk.model().engine.data(), None).unwrap();
        desk.there.0.borrow().files.delete(cli);
        let mut it = resume(&desk);
        assert_eq!(run(&mut desk, &it).unwrap_err().code(), ErrorCode::NotInstalled);
        it.size = Some(deckhand_holder_wire::launch::Size { columns: 80, rows: 24, width: 0, height: 0 });
        if release == "0.163.0" {
            assert_eq!(run(&mut desk, &it).unwrap_err().code(), ErrorCode::NotInstalled);
            continue;
        }
        it.prompt = Some(Text::new("hi").unwrap());
        assert_eq!(run(&mut desk, &it).unwrap_err().code(), ErrorCode::Unsupported);
        it.prompt = None;
        it.tools.push(Line::cleaned("read"));
        assert_eq!(run(&mut desk, &it).unwrap_err().code(), ErrorCode::MissingTools);
        it.tools.clear();
        let child = run(&mut desk, &it).unwrap().child;
        assert!(desk.there.0.borrow().holder.launch(child).argv.windows(2).any(|pair| pair == ["resume", ID]));
        it.agent = AgentId::here(8);
        it.owner = launch::Owner::Tab(TabId::here(8));
        let env = [("HOME".into(), String::from(desk.model().engine.home().unwrap().clone())), ("PATH".into(), launch::users_have(desk.model(), "PATH").unwrap().to_owned())];
        for after in [false, true] {
            if after {
                desk.restart(Ends::Killed);
                desk.attaches();
                desk.does(|cx| launch::users_environment(cx, env.clone().into()));
            }
            let why = look(&mut desk, &it).unwrap_err();
            assert_eq!(why.code(), ErrorCode::StillRunning, "after={after} {why:?}");
        }
        it.talk = Talk::CopyOf(ConversationId::named(ID).unwrap());
        assert_eq!(look(&mut desk, &it).unwrap_err().code(), ErrorCode::Unsupported);
    }
}

fn terminal_wish(name: &str) -> Wish {
    Wish { harness: name.parse().unwrap(), size: Some(deckhand_holder_wire::launch::Size { columns: 80, rows: 24, width: 0, height: 0 }), ..wish() }
}

#[test]
fn staged_codex_config_preserves_hooks_and_native_handshake_without_promoting_a_catalogue() {
    let stage = Place::new("/stage/fallback 2").unwrap();
    let config = r#"agents.deckhand_reader.config_file="/stage/fallback 2/agents/deckhand-reader.toml""#;
    let args = ["-c", config, "-c", "skills.bundled.enabled=false", "-c", "mcp_servers.outside.enabled=false"].map(String::from);
    let inputs = harness::LaunchInputs { stage_dir: &stage, args: &args, env: &[], codex_skills_catalog: None, delivery_digest: deckhand_protocol::text::Sha256([1; 32]) };
    for (release, it) in [("0.162.9", terminal_wish("codex")), ("0.167.2", terminal_wish("codex")), ("0.167.2", wish())] {
        let (mut desk, _) = desk(release);
        let saw = look(&mut desk, &it).unwrap();
        let facts = desk.tries(|cx| harness::effective_launch(cx, &it, &saw)).unwrap();
        let start = |d: &mut Desk, lib: &harness::LaunchInputs<'_>| {
            d.tries(|cx| {
                let begun = harness::start_prepared(cx, &it, &saw, &facts, lib)?;
                cx.model[Probe].set("child.7", &begun.child.get().to_string());
                Ok(begun)
            })
        };
        for bad in ["sandbox_mode=\"danger-full-access\"", "mcp_servers.deckhand.enabled=false", r#"agents.deckhand_reader.config_file="/other""#] {
            let why = start(&mut desk, &harness::LaunchInputs { args: &["-c".into(), bad.into()], ..inputs }).unwrap_err();
            assert!(matches!(why.code(), ErrorCode::BadArguments | ErrorCode::Unsupported));
        }
        let why = start(&mut desk, &harness::LaunchInputs { codex_skills_catalog: Some("untrusted"), ..inputs }).unwrap_err();
        assert_eq!(why.code(), ErrorCode::Unsupported);
        assert!(why.message().contains("Codex"));
        assert!(desk.there.0.borrow().holder.starting().is_empty());
        if facts.plain_terminal {
            assert_eq!(start(&mut desk, &inputs).unwrap_err().code(), ErrorCode::Unsupported);
            continue;
        }
        let child = start(&mut desk, &inputs).unwrap().child;
        desk.holder(|h| h.reads_all());
        let launch = desk.there.0.borrow().holder.launch(child);
        assert!(launch.argv.windows(args.len()).any(|a| a == args));
        assert_eq!(launch.argv.iter().any(|a| a.starts_with("hooks.SessionStart=")), facts.terminal);
        assert!(launch.argv.iter().any(|a| a.starts_with("mcp_servers.deckhand={enabled=true")));
        assert!(!launch.argv.join(" ").contains("untrusted"));
        if !facts.terminal {
            desk.holder(|h| vec![h.starts(child)]);
            for line in &lines(&desk, it.agent)[..2] {
                push(&mut desk, child, line);
            }
            let req: Value = serde_json::from_str(input(&mut desk, child).lines().last().unwrap()).unwrap();
            assert_eq!(req["method"], "thread/start");
            assert_eq!(req["params"], json!({"cwd":"/project","model":"example"}));
        }
    }
}

#[test]
fn staged_plugins_keep_the_installed_integration_and_only_claudes_chosen_agents() {
    let stage = Place::new("/stage/fallback 2").unwrap();
    for (name, staged, user) in [("copilot", true, false), ("claude", false, false), ("claude", true, false), ("claude", true, true)] {
        let mut desk = Desk::with_adapters();
        desk.attaches();
        let disk = desk.there.0.borrow().files.clone();
        let bin = format!("/opt/Caskroom/{name}/2.1.295");
        disk.put(format!("{bin}/{name}"), "stand-in");
        disk.mode(format!("{bin}/{name}"), 0o755);
        let setup = desk.model().engine.setup();
        let core = setup.data.inside(&format!("v2/core/{}", setup.installed.as_ref().unwrap())).unwrap();
        let (cli, plugins) = if cfg!(target_os = "macos") { ("Deckhand Core.app/Contents/MacOS/deckhand", "Deckhand Core.app/Contents/Resources/integrations") } else { ("deckhand", ".") };
        disk.put(core.inside(cli).unwrap(), "stand-in");
        disk.mode(core.inside(cli).unwrap(), 0o755);
        let copilot = name == "copilot";
        let plugin = core.inside(plugins).unwrap().inside(if copilot { "copilot" } else { "claude-code" }).unwrap();
        disk.put(plugin.inside(if copilot { "plugin.json" } else { ".claude-plugin/plugin.json" }).unwrap(), "{}");
        disk.put(plugin.inside("hooks/hooks.json").unwrap(), "{}");
        disk.put(plugin.inside("agents/worker.md").unwrap(), "---\ndescription: Builds\n---\nWork");
        desk.does(|cx| launch::users_environment(cx, [("PATH".into(), bin)].into()));
        let mut it = terminal_wish(name);
        if user {
            it.chosen.flags = vec!["--agents={}".into()];
        }
        let saw = look(&mut desk, &it).unwrap();
        let facts = desk.tries(|cx| harness::effective_launch(cx, &it, &saw)).unwrap();
        assert_eq!(facts.user_args.iter().filter(|a| a.starts_with("--agents")).count(), usize::from(user));
        let mut args = vec!["--plugin-dir".into(), String::from(stage.clone())];
        let mut env = vec![("DECKHAND_INSTRUCTIONS_FILE".into(), "/stage/fallback 2/instructions.md".into())];
        if copilot {
            args.extend(["--disable-builtin-mcps".into(), "--disable-mcp-server=other".into()]);
        } else {
            if !user {
                args.extend(["--agents".into(), r#"{"reader":{"prompt":"read"}}"#.into()]);
            }
            args.extend(["--setting-sources", "project,local", "--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#].map(String::from));
            env.push(("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into()));
        }
        let inputs = harness::LaunchInputs { stage_dir: &stage, args: &args, env: &env, codex_skills_catalog: None, delivery_digest: deckhand_protocol::text::Sha256([2; 32]) };
        let start = |d: &mut Desk, lib: &harness::LaunchInputs<'_>| d.tries(|cx| harness::start_prepared(cx, &it, &saw, &facts, lib));
        let child = if staged {
            for bad in [vec![env[0].clone(), env[0].clone()], vec![("PATH".into(), "/other".into())], vec![(env[0].0.clone(), "/other".into())]] {
                assert_eq!(start(&mut desk, &harness::LaunchInputs { env: &bad, ..inputs }).unwrap_err().code(), ErrorCode::BadArguments);
            }
            assert!(start(&mut desk, &harness::LaunchInputs { args: &["--plugin-dir".into(), "/other".into()], ..inputs }).is_err());
            if user {
                assert_eq!(start(&mut desk, &harness::LaunchInputs { args: &["--agents".into(), r#"{"reader":{"prompt":"read"}}"#.into()], ..inputs }).unwrap_err().code(), ErrorCode::BadArguments);
            }
            start(&mut desk, &inputs).unwrap().child
        } else {
            desk.tries(|cx| harness::start(cx, &it, &saw)).unwrap().child
        };
        desk.holder(|h| h.reads_all());
        let launch = desk.there.0.borrow().holder.launch(child);
        let mounts: Vec<_> = launch.argv.windows(2).filter(|p| p[0] == "--plugin-dir").map(|p| p[1].clone()).collect();
        assert_eq!(mounts, if staged { vec![String::from(plugin), String::from(stage.clone())] } else { vec![String::from(plugin)] });
        if staged {
            assert!(launch.argv.windows(args.len()).any(|a| a == args));
            assert!(env.iter().all(|(k, v)| launch.env.contains(&format!("{k}={v}"))));
        }
        if copilot {
            assert!(launch.argv.iter().any(|a| a == "--additional-mcp-config"));
            let session = launch.argv.windows(2).find(|p| p[0] == "--session-id").unwrap();
            assert!(launch.env.contains(&format!("DECKHAND_COPILOT_SESSION={}", session[1])));
        } else {
            assert_eq!(launch.argv.iter().filter(|a| a.starts_with("--agents")).count(), 1);
            assert_eq!(launch.argv.iter().any(|a| a.contains("Builds")), !staged);
            assert_eq!(launch.argv.iter().any(|a| a == "--agents={}"), user);
        }
    }
}

#[test]
fn codex_app_server_refuses_staged_instructions_while_terminal_delivers_them() {
    use crate::library::{Folders, GiveRequest, export_given, gather_for_launch, reads_from, resolve_given};

    let (mut desk, _) = desk("0.167.2");
    let disk = desk.there.0.borrow().files.clone();
    let main = Place::new("/library").unwrap();
    disk.folder(main.inside("skills").unwrap());
    disk.put(main.inside("instructions/AGENTS.md").unwrap(), "Follow repository rules.\n");
    disk.put(main.inside("instructions/agents/reader.md").unwrap(), "---\ndescription: Reads code\nmode: read-only\n---\nInspect files only.\n");
    desk.does(|cx| {
        reads_from(cx, Folders { skills: main.inside("skills"), instructions: main.inside("instructions"), own: vec![] });
    });

    for it in [wish(), terminal_wish("codex")] {
        let saw = look(&mut desk, &it).unwrap();
        let facts = desk.tries(|cx| harness::effective_launch(cx, &it, &saw)).unwrap();
        let req = GiveRequest {
            project: facts.project,
            folder: facts.folder.clone(),
            account: facts.account.clone(),
            pi_home: facts.pi_home.clone(),
            harness: facts.harness.clone(),
            model: facts.model.clone(),
            is_atlas: facts.is_atlas,
            is_chat: facts.is_chat,
            shared_profile: facts.shared_profile,
            user_args: facts.user_args.clone(),
            codex_version: facts.version,
            mcp_problem: None,
            claude_has_managed_mcp: false,
            codex_mcp_server_ids: vec![],
            copilot_mcp_server_ids: vec![],
        };
        let gathered = gather_for_launch(desk.model(), &req).unwrap().work(&mut a_worker(disk.files())).unwrap();
        let given = resolve_given(desk.model(), &req, &gathered).unwrap();
        let plan = export_given(&given, desk.model().engine.data(), &req).unwrap();
        assert!(plan.codex_skills_catalog.is_none());
        let expected_env = plan.env.iter().find(|(k, _)| k == deckhand_protocol::environment::INSTRUCTIONS_FILE).unwrap().clone();
        assert!(plan.args.windows(2).any(|pair| pair[0] == "-c" && pair[1].starts_with("agents.deckhand_reader.config_file=")));
        let inputs =
            harness::LaunchInputs { stage_dir: &plan.stage_dir, args: &plan.args, env: &plan.env, codex_skills_catalog: plan.codex_skills_catalog.as_deref(), delivery_digest: plan.delivery_digest };
        let result = desk.tries(|cx| harness::start_prepared(cx, &it, &saw, &facts, &inputs));
        if !facts.terminal {
            let why = result.unwrap_err();
            assert_eq!(why.code(), ErrorCode::Unsupported);
            assert!(desk.there.0.borrow().holder.starting().is_empty(), "refusal must happen before launching app-server");
        } else {
            let child = result.unwrap().child;
            desk.holder(|h| h.reads_all());
            let launch = desk.there.0.borrow().holder.launch(child);
            assert!(launch.argv.windows(plan.args.len()).any(|a| a == plan.args));
            assert!(launch.argv.iter().any(|a| a.starts_with("hooks.SessionStart=")));
            assert!(launch.env.contains(&format!("{}={}", expected_env.0, expected_env.1)));
        }
    }
}

#[test]
fn regression_capabilities_modern_codex_not_plain_and_copilot_antigravity_deliver() {
    use deckhand_protocol::command::agents::AgentCapabilities;

    let query = |version: &str| {
        let (mut desk, _) = desk(version);
        desk.does(harness::looks_anew);
        while !desk.there.0.borrow().jobs.is_empty() {
            desk.works("");
        }
        let mut window = desk.window();
        desk.asks(&mut window, AgentCapabilities { harness: None });
        desk.hears(&mut window)
            .into_iter()
            .find_map(|msg| match msg {
                deckhand_protocol::message::CoreMessage::Result(deckhand_protocol::message::ResultMessage {
                    result: deckhand_protocol::message::Said::Final(deckhand_protocol::message::Finally { answer }),
                    ..
                }) => Some(answer.read::<AgentCapabilities>().unwrap()),
                _ => None,
            })
            .expect("AgentCapabilities reply")
    };

    // Modern Codex 0.165.0 must NOT be reported as plain terminal.
    let reply = query("0.165.0");
    let codex = reply.harnesses.iter().find(|r| r.harness.as_str() == "codex").unwrap();
    assert!(codex.installed && codex.version.as_ref().map(Line::as_str) == Some("0.165.0"), "codex={codex:?}");
    let notes = codex.notes.as_deref().unwrap_or(&[]);
    assert!(!notes.iter().any(|n| n.as_str().contains("plain terminal")), "modern Codex 0.165.0 must NOT be reported as plain terminal: {notes:?}");

    // Legacy Codex 0.160.0 (< 0.163.0) MUST still report the plain-terminal note.
    let old = query("0.160.0");
    let old_codex = old.harnesses.iter().find(|r| r.harness.as_str() == "codex").unwrap();
    let old_notes = old_codex.notes.as_deref().unwrap_or(&[]);
    assert!(old_notes.iter().any(|n| n.as_str().contains("plain terminal")), "legacy Codex 0.160.0 should report plain terminal: {old_notes:?}");

    // Copilot and Antigravity must report real library delivery (not read-only / managed_elsewhere).
    for name in ["copilot", "antigravity"] {
        let row = reply.harnesses.iter().find(|r| r.harness.as_str() == name).unwrap();
        let lib = row.library.as_deref().expect("library rows present");
        assert!(!lib.is_empty());
        for item in lib {
            assert!(item.can.iter().any(|c| c.as_str() == "deliver"), "{name} library `{}` must not be misreported as read-only: {:?}", item.kind, item);
            assert!(!item.managed_elsewhere, "{name} library `{}` must not claim managed_elsewhere: {:?}", item.kind, item);
        }
    }
}
