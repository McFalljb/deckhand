//! Recorded ACP exchanges against the actual adapter on a made-up disk and holder.
use super::*;
use crate::{
    activity,
    engine::{
        Setup,
        io::Work,
        testing::{ALL, Cast, Desk, Ends, a_worker, setup},
    },
    launch::{self, Owner},
    policy::StartedBy,
    probe::Probe,
};
use deckhand_holder_wire::{ChildKey, launch::Size};
use deckhand_protocol::{
    activity::{ActivityState, Seen},
    caller::{AgentRole, Placement},
    command::agents::AgentReport,
    id::ConversationId,
    text::{Line, Text},
};
use serde_json::{Value, json};
const SID: &str = "8131fd52-86cf-4b67-8749-6c48b24b2921";
const OTHER: &str = "ac575205-5123-4780-8546-3801ade9749c";
const SERVER: &str = include_str!("../../../../deckhand-harness/src/harness/recorded/antigravity/server.jsonl");
const HOOKS: &str = include_str!("../../../../deckhand-harness/src/harness/recorded/antigravity/hooks.jsonl");
fn settle(desk: &mut Desk) {
    for _ in 0..64 {
        let Some(slot) = desk.there.0.borrow().jobs.keys().next().copied() else { return };
        desk.works_in(slot, false);
    }
    assert!(desk.there.0.borrow().jobs.is_empty());
}
fn desk(release: &str, accounts: &str) -> Desk {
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
    settle(&mut desk);
    let disk = desk.there.0.borrow().files.clone();
    let bin = format!("/opt/Caskroom/agy/{release}");
    let data = desk.model().engine.data();
    let cli = cli(data, None).unwrap();
    disk.put(&cli, "stand-in");
    disk.mode(cli, 0o755);
    disk.put(format!("{bin}/agy"), "stand-in");
    disk.mode(format!("{bin}/agy"), 0o755);
    disk.put(data.inside("antigravity/accounts.json").unwrap(), accounts);
    disk.put("/w/other/settings.json", "{unmodified}");
    disk.folder("/w/site");
    desk.does(|cx| {
        cx.model[Probe].set("keeps", "1");
        launch::users_environment(cx, [("PATH".into(), bin), ("HOME".into(), "/home/ada".into())].into());
        harness::looks_anew(cx);
    });
    settle(&mut desk);
    desk
}
fn wish(n: u64, talk: Talk) -> Wish {
    let agent = AgentId::here(n);
    Wish {
        agent,
        owner: Owner::Agent(agent),
        session: None,
        harness: "antigravity".parse().unwrap(),
        by: StartedBy::User { role: AgentRole::TabAgent, asked: None },
        by_hand: true,
        gives_flags: false,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: None,
        folder: Place::new("/w/site").unwrap(),
        placement: Placement::Host,
        title: None,
        talk,
        atlas: None,
        anew: false,
        chosen: Default::default(),
        picked: None,
        prompt: None,
        tools: vec![],
        size: None,
    }
}
fn launch_it(d: &mut Desk, w: &Wish) -> Result<harness::Begun, Refusal> {
    let look = d.tries(|cx| harness::looks(cx, w))?;
    let saw = look.work(&mut a_worker(d.there.0.borrow().files.files()))?;
    let b = d.tries(|cx| {
        let b = harness::start(cx, w, &saw)?;
        let n = w.agent.local;
        cx.model[Probe].set(&format!("child.agent-{n}"), &b.child.get().to_string());
        cx.model[Probe].set(&format!("agent.agent-{n}"), &n.to_string());
        Ok(b)
    })?;
    d.holder(|h| h.reads_all());
    d.holder(|h| vec![h.starts(b.child)]);
    d.holder(|h| h.reads_all());
    Ok(b)
}
fn output(d: &mut Desk, child: ChildKey, s: &str) {
    d.holder(|h| {
        h.prints(child, format!("{s}\n").as_bytes());
        let mut frames = h.reads_all();
        frames.extend(h.sends(child));
        frames
    });
    while d.is_at_work("CheckPermissionPaths") {
        d.works("CheckPermissionPaths");
    }
}
fn input(d: &mut Desk, child: ChildKey) -> Vec<Value> {
    d.holder(|h| {
        let mut frames = h.reads_all();
        frames.extend(h.reads_input(child, 1 << 20));
        frames
    });
    let world = d.there.0.borrow();
    std::str::from_utf8(world.holder.got(child).0).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect()
}
fn prompt(d: &mut Desk, n: u64) -> Result<(), Refusal> {
    d.tries(|cx| harness::tell(cx, AgentId::here(n), Do::Prompt(Text::new("test").unwrap())).map(|_| ()))
}
fn record(i: usize) -> &'static str {
    SERVER.lines().nth(i).unwrap()
}
fn authenticate(d: &mut Desk, c: ChildKey) {
    for n in 0..2 {
        input(d, c);
        output(d, c, record(n));
    }
}
fn native(d: &mut Desk, n: u64, talk: Talk) -> ChildKey {
    let c = launch_it(d, &wish(n, talk)).unwrap().child;
    authenticate(d, c);
    c
}
fn bound(d: &mut Desk, c: ChildKey, id: &str) {
    input(d, c);
    let mut setup: Value = serde_json::from_str(record(4)).unwrap();
    setup["id"] = json!(3);
    setup["result"]["sessionId"] = json!(id);
    output(d, c, &setup.to_string());
}
fn resume() -> Talk {
    Talk::GoesOn { conversation: ConversationId::named(SID).unwrap(), began: None, or_new: true }
}
fn fork() -> Talk {
    Talk::CopyOf(ConversationId::named(SID).unwrap())
}

#[test]
fn account_method_before_session_mcp_and_no_home_writes() {
    let mut d = desk("1.5.18", r#"{"accounts":[{"name":"team","dir":"/w/other","method":"gemini-api-key","unknown":[1]}],"defaultAccount":"team"}"#);
    let disk = d.there.0.borrow().files.clone();
    let before = disk.tree("/w/other");
    let c = native(&mut d, 1, Talk::New);
    let argv = d.there.0.borrow().holder.launch(c).argv;
    assert!(argv.ends_with(&["acp", "--gemini-dir", "/w/other", "--app-data-dir", "antigravity-acp"].map(String::from)));
    let sent = input(&mut d, c);
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["method"], "initialize");
    assert_eq!(sent[1]["method"], "authenticate");
    assert_eq!(sent[1]["params"]["methodId"], "gemini-api-key");
    assert_eq!(sent[2]["method"], "session/new");
    let mcp = &sent[2]["params"]["mcpServers"][0];
    assert_eq!(mcp["args"], json!(["mcp", "--profile", "antigravity"]));
    assert!(mcp["command"].as_str().unwrap().ends_with("/deckhand"));
    assert_eq!(mcp["env"], json!([]));
    assert_eq!(disk.tree("/w/other"), before);
    let mut d = desk("1.5.18", r#"{"accounts":[{"name":"team","dir":"/w/other","storage":"file"}],"defaultAccount":"team"}"#);
    assert!(launch_it(&mut d, &wish(1, Talk::New)).is_err());
    assert!(d.there.0.borrow().holder.starting().is_empty());
}
#[test]
fn floor_unknown_release_and_missing_auth_or_mode_never_send() {
    let mut d = desk("1.5.0", "{}");
    let why = launch_it(&mut d, &wish(1, Talk::New)).err().unwrap();
    assert!(why.message().contains("1.5.0") && why.message().contains("1.5.1"));
    let mut d = desk("unknown", "{}");
    let b = launch_it(&mut d, &wish(1, Talk::New)).unwrap();
    assert!(!b.warnings.is_empty());
    input(&mut d, b.child);
    output(&mut d, b.child, &record(0).replace("1.5.18", "1.5.0"));
    assert!(matches!(acp::channel(d.model(),b.child).unwrap().error(),Some(acp::ChannelError::ProtocolViolation{detail}) if detail.contains("1.5.0") && detail.contains("1.5.1")));
    let mut d = desk("1.5.18", "{}");
    let c = launch_it(&mut d, &wish(1, Talk::New)).unwrap().child;
    input(&mut d, c);
    output(&mut d, c, &record(0).replace("oauth-personal", "other"));
    assert!(acp::channel(d.model(), c).unwrap().error().is_some());
    let mut d = desk("1.5.18", "{}");
    let c = native(&mut d, 1, Talk::New);
    input(&mut d, c);
    output(&mut d, c, &record(3).replace("default", "auto"));
    assert!(prompt(&mut d, 1).is_err());
}
#[test]
fn recorded_turn_recovers_at_every_message_without_a_second_prompt_or_result() {
    for cut in 0..SERVER.lines().count() {
        let mut d = desk("1.5.18", "{}");
        let c = launch_it(&mut d, &wish(1, Talk::New)).unwrap().child;
        for (n, line) in SERVER.lines().enumerate() {
            if n == 4 {
                let sent = input(&mut d, c);
                assert_eq!(sent.len(), 4);
                assert_eq!(sent[3]["method"], "session/set_config_option");
                assert_eq!(sent[3]["params"], json!({"sessionId":SID,"configId":"access","value":"default"}));
                assert!(prompt(&mut d, 1).is_err());
            }
            if n == 5 {
                assert_eq!(acp::channel(d.model(), c).unwrap().available_commands, ["help"]);
                prompt(&mut d, 1).unwrap();
            }
            input(&mut d, c);
            if cut == n {
                d.restart(Ends::Killed);
                d.attaches();
                d.holder(|h| h.reads_all());
            }
            output(&mut d, c, line);
            if n == 6 {
                assert!(matches!(activity::does(d.model(), AgentId::here(1)).unwrap().0, ActivityState::NeedsUser(_)));
                let ask = acp::channel(d.model(), c).unwrap().server_requests.values().find_map(acp::PendingServerRequest::ask).unwrap();
                d.tries(|cx| acp::decline_permission(cx, ask)).unwrap();
            }
        }
        let tells = input(&mut d, c);
        assert_eq!(tells.len(), 6, "{cut}: {tells:?}");
        assert_eq!(tells[4]["method"], "session/prompt");
        assert_eq!(tells[5]["result"]["outcome"]["optionId"], "no");
        let ch = acp::channel(d.model(), c).unwrap();
        assert_eq!(serde_json::to_string(&ch.chat).unwrap().matches("Done.").count(), 1);
        assert!(ch.turn.is_none() && !acp::can_auto_continue(d.model(), c));
        assert!(launch_it(&mut d, &wish(2, resume())).is_err());
    }
}
fn past(d: &mut Desk) -> ChildKey {
    let c = native(d, 1, Talk::New);
    bound(d, c, SID);
    prompt(d, 1).unwrap();
    input(d, c);
    for n in 7..9 {
        output(d, c, &record(n).replace(r#""id":5"#, r#""id":4"#));
    }
    assert!(launch_it(d, &wish(2, fork())).is_err());
    d.holder(|h| vec![h.ends(c, Some(0))]);
    c
}
#[test]
fn resumed_or_forked_only_with_verified_parent_and_returned_id() {
    for (talk, reply, allowed) in [(resume(), SID, true), (resume(), OTHER, false), (fork(), SID, false), (fork(), OTHER, true), (Talk::New, SID, false)] {
        let mut d = desk("1.5.18", "{}");
        assert!(launch_it(&mut d, &wish(2, resume())).is_err());
        past(&mut d);
        let method = match talk {
            Talk::GoesOn { .. } => "session/resume",
            Talk::CopyOf(_) => "session/fork",
            Talk::New => "session/new",
        };
        let c = native(&mut d, 2, talk);
        let sent = input(&mut d, c);
        assert_eq!(sent[2]["method"], method);
        assert_eq!(sent[2]["params"]["mcpServers"][0]["name"], "deckhand");
        bound(&mut d, c, reply);
        assert_eq!(prompt(&mut d, 2).is_ok(), allowed, "{method} {reply}");
        if allowed {
            assert_eq!(harness::started(d.model(), AgentId::here(2)).unwrap().conversation.as_ref().unwrap().local.as_str(), reply);
        } else {
            assert!(acp::channel(d.model(), c).unwrap().error().is_some());
        }
    }
}
#[test]
fn fork_rechecks_parent_after_request_even_if_the_other_writer_already_ended() {
    let mut d = desk("1.5.18", "{}");
    past(&mut d);
    let c = native(&mut d, 2, fork());
    let sent = input(&mut d, c);
    assert_eq!(sent[2]["method"], "session/fork");
    let r = native(&mut d, 3, resume());
    bound(&mut d, r, SID);
    prompt(&mut d, 3).unwrap();
    input(&mut d, r);
    output(&mut d, r, &record(7).replace("Done.", "New answer."));
    output(&mut d, r, &record(8).replace(r#""id":5"#, r#""id":4"#));
    d.holder(|h| vec![h.ends(r, Some(0))]);
    bound(&mut d, c, OTHER);
    assert!(prompt(&mut d, 2).is_err());
    assert!(acp::channel(d.model(), c).unwrap().error().is_some());
}
#[test]
fn no_model_substitution_or_prompt_after_mode_changes() {
    let mut d = desk("1.5.18", "{}");
    let mut w = wish(1, Talk::New);
    w.chosen.model = Some(Line::new("moon").unwrap());
    let c = launch_it(&mut d, &w).unwrap().child;
    authenticate(&mut d, c);
    bound(&mut d, c, SID);
    let sent = input(&mut d, c);
    assert_eq!(sent[3]["method"], "session/set_config_option");
    assert_eq!(sent[3]["params"]["value"], "moon");
    assert!(prompt(&mut d, 1).is_err());
    output(&mut d, c, &json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":SID,"update":{"sessionUpdate":"current_mode_update","currentModeId":"auto"}}}).to_string());
    output(&mut d, c, r#"{"jsonrpc":"2.0","id":4,"result":{"configOptions":[{"id":"model","currentValue":"moon"}]}}"#);
    assert!(prompt(&mut d, 1).is_err());
    assert_eq!(input(&mut d, c).len(), 4);
}
fn terminal(d: &mut Desk, n: u64) -> ChildKey {
    let w = Wish { size: Some(Size { columns: 80, rows: 24, width: 0, height: 0 }), ..wish(n, Talk::New) };
    let c = launch_it(d, &w).unwrap().child;
    assert!(prompt(d, n).is_err());
    assert!(acp::channel(d.model(), c).is_none());
    c
}
fn hook(d: &mut Desk, c: ChildKey, n: u64, i: usize) -> ActivityState {
    let r: AgentReport = serde_json::from_str(HOOKS.lines().nth(i).unwrap()).unwrap();
    let agent = AgentId::here(n);
    d.does(|cx| drop(activity::saw(cx, agent, c, Seen { began: r.began, conversation: r.conversation, facts: r.facts }).unwrap()));
    activity::does(d.model(), agent).unwrap().0
}
#[test]
fn only_fresh_terminal_auth_is_suppressed_not_permission_adoption_or_another_child() {
    let mut d = desk("1.5.18", "{}");
    let first = terminal(&mut d, 1);
    d.later(Duration::from_millis(2999));
    assert!(!matches!(hook(&mut d, first, 1, 0), ActivityState::NeedsUser(_)));
    let other = terminal(&mut d, 2);
    d.later(Duration::from_millis(1));
    assert!(matches!(activity::does(d.model(), AgentId::here(1)).unwrap().0, ActivityState::NeedsUser(_)));
    assert!(matches!(hook(&mut d, other, 2, 1), ActivityState::NeedsUser(_)));
    let adopted = terminal(&mut d, 3);
    assert!(!matches!(hook(&mut d, adopted, 3, 0), ActivityState::NeedsUser(_)));
    d.restart(Ends::Killed);
    d.attaches();
    assert!(matches!(hook(&mut d, adopted, 3, 0), ActivityState::NeedsUser(_)));
}
#[test]
fn stop_without_an_authoritative_empty_task_list_does_not_end_subagents() {
    let mut d = desk("1.5.18", "{}");
    let c = terminal(&mut d, 1);
    hook(&mut d, c, 1, 2);
    assert!(matches!(hook(&mut d, c, 1, 3), ActivityState::WaitingOnBackground(_)));
    assert!(matches!(hook(&mut d, c, 1, 4), ActivityState::Idle(_)));
}

#[test]
fn no_unverified_authentication_or_unbounded_handshake() {
    for bad in [None, Some(r#"{"jsonrpc":"2.0","id":2,"result":{"authenticated":false}}"#), Some(r#"{"jsonrpc":"2.0","id":2,"result":{"methodId":"another"}}"#)] {
        let mut d = desk("1.5.18", "{}");
        let c = launch_it(&mut d, &wish(1, Talk::New)).unwrap().child;
        input(&mut d, c);
        output(&mut d, c, record(0));
        input(&mut d, c);
        if let Some(line) = bad {
            output(&mut d, c, line);
        } else {
            d.later(Duration::from_secs(30));
        }
        let ch = acp::channel(d.model(), c).unwrap();
        assert!(ch.error().is_some() && ch.session_id.is_none());
        assert!(launch::is_ending(d.model(), c));
    }
}
#[test]
fn terminal_pins_profile_and_flags_but_never_falls_back_or_sends_automatically() {
    let mut d = desk("1.5.18", r#"{"accounts":[{"name":"work","dir":"/w/other","storage":"file"}],"defaultAccount":"work"}"#);
    let mut w = wish(1, Talk::New);
    w.size = Some(Size { columns: 80, rows: 24, width: 0, height: 0 });
    w.chosen.flags = vec!["--gemini_dir".into(), "/w/else".into()];
    assert!(launch_it(&mut d, &w).is_err());
    w.chosen.flags = vec!["--model".into(), "sun".into(), "--effort".into(), "low".into()];
    let disk = d.there.0.borrow().files.clone();
    let before = disk.tree("/w/other");
    let b = launch_it(&mut d, &w).unwrap();
    let program = d.there.0.borrow().holder.launch(b.child);
    assert!(b.warnings.iter().any(|v| v.as_str().contains("keychain")));
    assert!(program.argv.ends_with(&["--gemini_dir", "/w/other", "--app_data_dir", "antigravity-acp", "--model", "sun", "--effort", "low"].map(String::from)));
    assert!(program.env.iter().any(|e| e == "AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1"));
    assert_eq!(disk.tree("/w/other"), before);
    assert!(prompt(&mut d, 1).is_err());
    assert!(d.there.0.borrow().holder.got(b.child).0.is_empty());
    let mut other = wish(2, resume());
    other.size = w.size;
    assert!(launch_it(&mut d, &other).is_err());
}

#[test]
fn resume_can_omit_but_not_replace_or_null_the_requested_id() {
    for (id, allowed) in [(None, true), (Some(Value::Null), false), (Some(json!("")), false), (Some(json!(7)), false)] {
        let mut d = desk("1.5.18", "{}");
        past(&mut d);
        let c = native(&mut d, 2, resume());
        assert_eq!(input(&mut d, c)[2]["params"]["sessionId"], SID);
        let mut reply: Value = serde_json::from_str(record(4)).unwrap();
        reply["id"] = json!(3);
        if let Some(id) = id {
            reply["result"]["sessionId"] = id;
        }
        output(&mut d, c, &reply.to_string());
        assert_eq!(prompt(&mut d, 2).is_ok(), allowed, "{reply}");
        if allowed {
            assert_eq!(input(&mut d, c)[3]["params"]["sessionId"], SID);
        } else {
            assert!(acp::channel(d.model(), c).unwrap().error().is_some());
        }
    }
}
#[test]
fn set_mode_only_when_advertised_and_no_substitution_when_mode_sticks() {
    for option in [true, false] {
        let mut d = desk("1.5.18", "{}");
        let c = native(&mut d, 1, Talk::New);
        input(&mut d, c);
        let mut setup: Value = serde_json::from_str(record(3)).unwrap();
        if !option {
            setup["result"]["configOptions"].as_array_mut().unwrap().remove(0);
            setup["result"]["modes"] = json!({"currentModeId":"auto","availableModes":[{"id":"default"}]});
        }
        output(&mut d, c, &setup.to_string());
        assert!(prompt(&mut d, 1).is_err());
        let sent = input(&mut d, c);
        assert_eq!(sent.len(), 4);
        if option {
            output(&mut d, c, &record(4).replace("default", "auto"));
            assert!(prompt(&mut d, 1).is_err());
            assert!(acp::channel(d.model(), c).unwrap().error().is_some());
        } else {
            assert_eq!(sent[3]["method"], "session/set_mode");
            assert_eq!(sent[3]["params"]["modeId"], "default");
            output(&mut d, c, r#"{"jsonrpc":"2.0","id":4,"result":{}}"#);
            prompt(&mut d, 1).unwrap();
        }
    }
}
#[test]
fn idle_permission_or_close_supersedes_startup_auth_before_the_deadline() {
    for i in [1, 3, 5] {
        let mut d = desk("1.5.18", "{}");
        let c = terminal(&mut d, 1);
        hook(&mut d, c, 1, 0);
        let expected = hook(&mut d, c, 1, i);
        d.later(Duration::from_secs(3));
        assert_eq!(activity::does(d.model(), AgentId::here(1)).unwrap().0, expected);
    }
}
#[test]
fn shared_profile_accepts_a_linked_ancestor_but_rechecks_its_destination() {
    let mut d = desk("1.5.18", r#"{"accounts":[{"name":"work","dir":"/alias/work","storage":"file"}],"defaultAccount":"work"}"#);
    let disk = d.there.0.borrow().files.clone();
    for base in ["/first", "/second"] {
        disk.put(format!("{base}/work/antigravity-acp/acp_token.json"), "synthetic");
    }
    disk.link("/alias", "/first");
    d.does(harness::looks_anew);
    settle(&mut d);
    let w = wish(1, Talk::New);
    let look = d.tries(|cx| harness::looks(cx, &w)).unwrap();
    let c = past(&mut d);
    let argv = d.there.0.borrow().holder.launch(c).argv;
    assert!(argv.iter().any(|arg| arg == "/first/work"));
    disk.delete("/alias");
    disk.link("/alias", "/second");
    assert_eq!(look.work(&mut a_worker(disk.files())).unwrap_err().code(), ErrorCode::Stale);
    d.does(harness::looks_anew);
    settle(&mut d);
    assert!(launch_it(&mut d, &wish(2, resume())).is_err());
}

#[test]
fn staged_plugins_require_a_real_mount_in_both_modes() {
    for terminal in [true, false] {
        let mut d = desk("1.5.18", "{}");
        let mut w = wish(1, Talk::New);
        w.size = terminal.then_some(Size { columns: 80, rows: 24, width: 0, height: 0 });
        let look = d.tries(|cx| harness::looks(cx, &w)).unwrap();
        let saw = look.work(&mut a_worker(d.there.0.borrow().files.files())).unwrap();
        let facts = d.tries(|cx| harness::effective_launch(cx, &w, &saw)).unwrap();
        let inputs = harness::LaunchInputs { stage_dir: &Place::new("/stage").unwrap(), args: &[], env: &[], codex_skills_catalog: None, delivery_digest: deckhand_protocol::text::Sha256([3; 32]) };
        let why = d.tries(|cx| harness::start_prepared(cx, &w, &saw, &facts, &inputs)).unwrap_err();
        assert_eq!(why.code(), ErrorCode::Unsupported);
        assert!(why.message().contains("Antigravity") && why.message().contains("plugin"));
        assert!(d.there.0.borrow().holder.starting().is_empty());
    }
}
