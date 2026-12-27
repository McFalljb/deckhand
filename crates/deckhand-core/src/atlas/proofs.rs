//! Deterministic proofs for Atlas: folders, prompt/guide preservation, model selection,
//! fork recovery, dynamic-tab isolation, unread/notifications, launch-bound picker & draft, and `AtlasView`.

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Seen,
    agent::{ConversationFact, DialogOpenedFact, Fact, ModelFact, TurnBeganFact, TurnEnd, TurnEndedFact, WaitsFor},
    caller::AgentRole,
    command::{
        Command,
        agents::{AgentPlace, AgentStart, AsSession},
        desk::{
            AtlasDraft, AtlasPickModel, AtlasSetModel, AtlasSetName, AtlasShow, AtlasStart, FolderKind, FolderSet, NoticeList, PolicySet, RequestCancel, SessionMarkAllRead, SessionReply, SettingSet,
            TabFocus,
        },
    },
    error::ErrorCode,
    id::{AgentId, ConversationId, TabId},
    message::{Call, CallWhat, ClientMessage, CoreMessage, Facts, Finally, Finished, ResultMessage, Said},
    policy::{Level, PolicyChange, PolicyPreset},
    settings::Setting,
    text::{HarnessId, HostPath, Line},
    version::Release,
    view::{AtlasView, Mark, ViewName},
    which,
};

use super::*;
use crate::{
    activity,
    engine::{
        io::files::Files,
        testing::{Desk, Ends, Heard, Someone, done, for_agent, for_script, probe},
    },
    launch,
    model::place::Place,
    policy,
    sessions::{self, Change, Front, Kind, Side, Tab, To},
    workspace::{self, Held},
};
use Heard::{Done, Pending, Refused};

const PROGRAM: &str = "/home/ada/bin/scripted";
const HOME: &str = "/home/ada";
const DATA: &str = "/home/ada/.local/share/deckhand";

struct Hand {
    desk: Desk,
    window: Someone,
    calls: Vec<Call>,
}

impl Hand {
    fn new() -> Self {
        let mut desk = Desk::new();
        desk.attaches();
        {
            let world = desk.there.0.borrow();
            world.files.put(PROGRAM, "");
            world.files.mode(PROGRAM, 0o755);
            world.files.folder("/home/ada/chats");
        }
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Atlas, ViewName::Desk, ViewName::Sessions, ViewName::Tabs]);
        let mut hand = Self { desk, window, calls: vec![] };
        hand.setup_env();
        hand.set_front(true);
        hand
    }

    fn setup_env(&mut self) {
        let users = [("HOME", HOME), ("PATH", "/home/ada/bin:/usr/bin")];
        self.desk.does(|cx| {
            launch::users_environment(cx, users.map(|(k, v)| (k.into(), v.into())).into());
            workspace::holds(cx, [(Held::Chats, Place::new("/home/ada/chats").unwrap())]);
            use_harness(cx, HarnessId::new("scripted").unwrap());
        });
    }

    fn restart(&mut self, how: Ends) {
        self.desk.restart(how);
        self.desk.attaches();
        self.setup_env();
        self.window = self.desk.window();
        self.desk.watch(&mut self.window, &[ViewName::Atlas, ViewName::Desk, ViewName::Sessions, ViewName::Tabs]);
        self.set_front(true);
    }

    fn set_front(&mut self, focused: bool) {
        let facts = ClientMessage::Facts(Facts { focused, hidden: false, usage_visible: None, light: None, scale: None, fps: None });
        self.desk.says(&self.window, &facts);
        self.drain_calls();
    }

    fn drain_calls(&mut self) {
        for msg in self.desk.hears(&mut self.window) {
            if let CoreMessage::Call(call) = msg {
                self.calls.push(call);
            }
        }
    }

    fn take_calls(&mut self) -> Vec<Call> {
        self.drain_calls();
        std::mem::take(&mut self.calls)
    }

    fn asks(&mut self, command: impl Into<Command>) -> Heard {
        self.drain_calls();
        self.desk.asks(&mut self.window, command);
        let mut said = self.desk.heard(&mut self.window);
        assert_eq!(said.len(), 1, "{said:?}");
        said.pop().unwrap()
    }

    fn atlas_view(&mut self) -> AtlasView {
        self.drain_calls();
        self.window.views.views().atlas.clone().expect("AtlasView should be present")
    }

    fn finish_atlas_works(&mut self) {
        loop {
            if self.desk.is_at_work("PrepareAtlas {") {
                self.desk.works("PrepareAtlas {");
            } else if self.desk.is_at_work("Looks {") {
                self.desk.works("Looks {");
            } else {
                break;
            }
        }
    }

    fn run_started_child(&mut self) -> ChildKey {
        self.desk.holder(|h| h.reads_all());
        let starting = self.desk.there.0.borrow().holder.starting();
        assert_eq!(starting.len(), 1, "expected 1 starting child, got {starting:?}");
        let child = starting[0];
        self.desk.holder(|h| vec![h.starts(child)]);
        child
    }

    /// Starts Atlas through `AtlasStart`, completes disk/looks workers and starts the fake child.
    fn start_atlas(&mut self) -> (SessionReply, ChildKey, AgentId) {
        assert_eq!(self.asks(AtlasStart {}), Pending);
        self.finish_atlas_works();
        let reply = self.reply::<AtlasStart>();
        let child = self.run_started_child();
        let agent = config(self.desk.model()).main_agent.expect("main_agent set");
        (reply, child, agent)
    }

    fn reply<C: deckhand_protocol::command::CommandArgs>(&mut self) -> C::Reply {
        let msgs = self.desk.hears(&mut self.window);
        let mut seen = Vec::new();
        for msg in msgs {
            match msg {
                CoreMessage::Call(call) => self.calls.push(call),
                CoreMessage::Finished(Finished { answer, .. }) | CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) => {
                    return answer.read::<C>().unwrap();
                }
                other => seen.push(other),
            }
        }
        panic!("expected reply for {}, got {seen:?}", C::NAME);
    }

    fn reply_from<C: deckhand_protocol::command::CommandArgs>(&mut self, client: &mut Someone) -> C::Reply {
        let msgs = self.desk.hears(client);
        let mut seen = Vec::new();
        for msg in msgs {
            match msg {
                CoreMessage::Finished(Finished { answer, .. }) | CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) => {
                    return answer.read::<C>().unwrap();
                }
                other => seen.push(other),
            }
        }
        panic!("expected reply for {}, got {seen:?}", C::NAME);
    }

    fn prints(&mut self, child: ChildKey, bytes: &str) {
        self.desk.holder(|h| {
            h.prints(child, bytes.as_bytes());
            h.sends(child)
        });
    }

    fn argv(&self, child: ChildKey) -> Vec<String> {
        self.desk.there.0.borrow().holder.launch(child).argv
    }

    fn child_input(&mut self, child: ChildKey) -> String {
        self.desk.holder(|h| {
            let mut out = h.reads_all();
            out.extend(h.reads_input(child, usize::MAX));
            out
        });
        let world = self.desk.there.0.borrow();
        let bytes = world.holder.got(child).0;
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn saw(&mut self, agent: AgentId, child: ChildKey, seen: Seen) {
        self.desk.does(|cx| {
            let _ = activity::saw(cx, agent, child, seen);
        });
    }

    fn report_idle(&mut self, agent: AgentId, child: ChildKey, conv: Option<&str>, model: Option<&str>) {
        let conversation = conv.map(|id| ConversationFact { conversation: ConversationId::named(id).unwrap(), file: None, folder: None, resumed: Some(false), permission_mode: None, position: None });
        let mut facts = vec![Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None })];
        if let Some(m) = model {
            facts.push(Fact::Model(ModelFact { model: Line::cleaned(m), provider: None, thinking: None }));
        }
        self.saw(agent, child, Seen { began: None, conversation, facts });
    }

    fn report_working(&mut self, agent: AgentId, child: ChildKey) {
        self.saw(agent, child, Seen { began: None, conversation: None, facts: vec![Fact::TurnBegan(TurnBeganFact::of("hi"))] });
    }

    fn report_failed(&mut self, agent: AgentId, child: ChildKey) {
        self.saw(agent, child, Seen { began: None, conversation: None, facts: vec![Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Failed), message: None, result: None })] });
    }

    fn report_waiting(&mut self, agent: AgentId, child: ChildKey) {
        self.saw(
            agent,
            child,
            Seen {
                began: None,
                conversation: None,
                facts: vec![Fact::DialogOpened(DialogOpenedFact { dialog: Line::cleaned("d1"), question: Line::cleaned("Allow?"), waits_for: Some(WaitsFor::Permission) })],
            },
        );
    }

    fn exit_child(&mut self, child: ChildKey) {
        self.desk.holder(|h| vec![h.ends(child, Some(0))]);
    }
}

// ---- 1. Folders, prompt/starter preservation & guide/extra_args

#[test]
fn atlas_cwd_and_files_dir_fallbacks_never_home() {
    let hand = Hand::new();
    let world = hand.desk.there.0.borrow();
    world.files.folder("/home/ada");
    world.files.folder("/home/ada/notes");
    world.files.link("/home/ada/link-to-home", "/home/ada");
    let mut files = world.files.files();
    let data = Place::new(DATA).unwrap();
    let home = Place::new(HOME).unwrap();

    // No main folder -> terminal fallback is <data>/home, Files fallback is <data>/atlas, neither ~.
    assert_eq!(atlas_cwd(&mut files, None, Some(&home), &data), data.inside("home").unwrap());
    assert_eq!(atlas_files_dir(&mut files, None, Some(&home), &data), data.inside("atlas").unwrap());

    // Valid main folder -> both use main folder.
    let notes = Place::new("/home/ada/notes").unwrap();
    assert_eq!(atlas_cwd(&mut files, Some(&notes), Some(&home), &data), notes);
    assert_eq!(atlas_files_dir(&mut files, Some(&notes), Some(&home), &data), notes);

    // Main folder set to ~ itself -> NEVER ~, falls back to <data>/home and <data>/atlas!
    assert_eq!(atlas_cwd(&mut files, Some(&home), Some(&home), &data), data.inside("home").unwrap());
    assert_eq!(atlas_files_dir(&mut files, Some(&home), Some(&home), &data), data.inside("atlas").unwrap());

    // Main folder is a symlink resolving to ~ -> STILL NEVER ~!
    let link = Place::new("/home/ada/link-to-home").unwrap();
    assert_eq!(atlas_cwd(&mut files, Some(&link), Some(&home), &data), data.inside("home").unwrap());
    assert_eq!(atlas_files_dir(&mut files, Some(&link), Some(&home), &data), data.inside("atlas").unwrap());

    // Unreachable / missing main folder -> falls back cleanly.
    let gone = Place::new("/Volumes/Unmounted/notes").unwrap();
    assert_eq!(atlas_cwd(&mut files, Some(&gone), Some(&home), &data), data.inside("home").unwrap());
    assert_eq!(atlas_files_dir(&mut files, Some(&gone), Some(&home), &data), data.inside("atlas").unwrap());
}

#[test]
fn prompt_starter_created_once_and_single_edited_byte_preserved() {
    let hand = Hand::new();
    let world = hand.desk.there.0.borrow();
    let mut files = world.files.files();
    let data = Place::new(DATA).unwrap();

    // First call creates starter in data dir when no main folder.
    let first = prepare_prompt(&mut files, &data, None, "2026-12-27");
    let path = first.prompt_path.expect("prompt created");
    assert_eq!(path, data.inside("atlas/ATLAS.md").unwrap());
    assert!(!first.migrated);
    assert!(first.warning.is_some());
    let content = std::str::from_utf8(&files.read(&path, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes).unwrap().to_owned();
    assert_eq!(content, ATLAS_PROMPT_STARTER);

    // Replace with an old starter + ONE edited byte: must NOT migrate!
    drop(files);
    let mut edited = ATLAS_PROMPT_OLD_STARTERS[0].to_owned();
    edited.push(' ');
    world.files.put(path.path(), edited.as_str());
    let mut files = world.files.files();
    let second = prepare_prompt(&mut files, &data, None, "2026-12-27");
    assert!(!second.migrated, "even one edited byte must block migration");
    let after = std::str::from_utf8(&files.read(&path, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes).unwrap().to_owned();
    assert_eq!(after, edited);
}

#[test]
fn prompt_migrates_exact_old_starters_preserving_frontmatter_and_backup() {
    let hand = Hand::new();
    let data = Place::new(DATA).unwrap();
    let notes_atlas = Place::new("/home/ada/notes/atlas").unwrap();
    let notes_prompt = notes_atlas.inside("ATLAS.md").unwrap();
    let bak_prompt = notes_atlas.inside("ATLAS.md.bak-2026-12-27").unwrap();

    for (idx, old) in ATLAS_PROMPT_OLD_STARTERS.iter().enumerate() {
        let world = hand.desk.there.0.borrow();
        world.files.folder("/home/ada/notes/atlas");
        let custom_front = format!("---\ntype: atlas\ncustom_tag: keep-{idx}\n---\n");
        let full_old = format!("{custom_front}{old}");
        world.files.put(notes_prompt.path(), full_old.as_str());
        if world.files.get(bak_prompt.path()).is_some() {
            world.files.delete(bak_prompt.path());
        }

        let mut files = world.files.files();
        let res = prepare_prompt(&mut files, &data, Some(&notes_atlas), "2026-12-27");
        assert!(res.migrated, "old starter V{} should migrate", idx + 1);
        assert_eq!(res.warning, None);

        let migrated = std::str::from_utf8(&files.read(&notes_prompt, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes).unwrap().to_owned();
        assert_eq!(migrated, format!("{custom_front}{ATLAS_PROMPT_STARTER}"), "frontmatter must be preserved byte-for-byte");

        let backup = std::str::from_utf8(&files.read(&bak_prompt, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes).unwrap().to_owned();
        assert_eq!(backup, full_old, "backup must retain exact old file");
    }

    // Copying from data dir to notes folder: exact old starter substitutes current starter + frontmatter;
    // user-edited data copy preserves edits + adds frontmatter.
    {
        let world = hand.desk.there.0.borrow();
        world.files.delete(notes_prompt.path());
        world.files.put(format!("{DATA}/atlas/ATLAS.md"), ATLAS_PROMPT_OLD_STARTERS[2]);
        let mut files = world.files.files();
        let res = prepare_prompt(&mut files, &data, Some(&notes_atlas), "2026-12-27");
        assert_eq!(res.prompt_path, Some(notes_prompt.clone()));
        let copied = std::str::from_utf8(&files.read(&notes_prompt, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes).unwrap().to_owned();
        assert!(copied.starts_with("---\n"));
        assert!(copied.ends_with(ATLAS_PROMPT_STARTER), "old starter must be upgraded on copy to notes");
    }
    {
        let world = hand.desk.there.0.borrow();
        world.files.delete(notes_prompt.path());
        world.files.put(format!("{DATA}/atlas/ATLAS.md"), "# My Custom Atlas\nBe concise.\n");
        let mut files = world.files.files();
        let res = prepare_prompt(&mut files, &data, Some(&notes_atlas), "2026-12-27");
        assert_eq!(res.prompt_path, Some(notes_prompt.clone()));
        let copied = std::str::from_utf8(&files.read(&notes_prompt, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes).unwrap().to_owned();
        assert!(copied.starts_with("---\n"));
        assert!(copied.ends_with("# My Custom Atlas\nBe concise.\n"));
    }
}

#[test]
fn guide_installed_and_extra_args_order() {
    let hand = Hand::new();
    let world = hand.desk.there.0.borrow();
    world.files.put("/home/ada/.pi/agent/APPEND_SYSTEM.md", "global rules");
    let mut files = world.files.files();
    let data = Place::new(DATA).unwrap();
    let pi_dir = Place::new("/home/ada/.pi/agent").unwrap();

    let prep = prepare_prompt(&mut files, &data, None, "2026-12-27");
    let guide = install_guide(&mut files, &data, "guide-v1").expect("guide written");
    assert_eq!(guide, data.inside("atlas/GUIDE.md").unwrap());

    let args = extra_args(&mut files, Some("anthropic/claude-sonnet-4-5:high"), Some(&pi_dir), prep.prompt_path.as_ref(), Some(&guide));
    assert_eq!(
        args,
        vec![
            "--model",
            "anthropic/claude-sonnet-4-5:high",
            "--append-system-prompt",
            "/home/ada/.pi/agent/APPEND_SYSTEM.md",
            "--append-system-prompt",
            "/home/ada/.local/share/deckhand/atlas/ATLAS.md",
            "--append-system-prompt",
            "Deckhand user guide: /home/ada/.local/share/deckhand/atlas/GUIDE.md",
        ]
    );

    // Updating guide when content differs rewrites it.
    let guide2 = install_guide(&mut files, &data, "guide-v2").expect("guide updated");
    let bytes = files.read(&guide2, 1 << 20, crate::engine::io::files::Over::Refuse).unwrap().bytes;
    assert_eq!(bytes, b"guide-v2");
}

// ---- 2. Name, model validation & apply-until-first-report

#[test]
fn set_name_and_model_validation_and_persistence() {
    let mut hand = Hand::new();
    assert_eq!(hand.atlas_view().name.as_str(), "Atlas");

    // Valid name updates view and persists across restart.
    assert_eq!(hand.asks(AtlasSetName { name: Line::cleaned("Jarvis") }), Done);
    assert_eq!(hand.atlas_view().name.as_str(), "Jarvis");

    hand.restart(Ends::PowerCut);
    assert_eq!(hand.atlas_view().name.as_str(), "Jarvis");
    let prefix = "é".repeat(15);
    assert_eq!(hand.asks(AtlasSetName { name: Line::cleaned(&format!("{prefix}☀more")) }), Done);
    assert_eq!(hand.atlas_view().name.as_str(), prefix);

    // Empty name resets to default "Atlas".
    assert_eq!(hand.asks(AtlasSetName { name: Line::cleaned("   ") }), Done);
    assert_eq!(hand.atlas_view().name.as_str(), "Atlas");

    // Model validation.
    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("anthropic/claude-sonnet-4-5:high")), thinking: None }), Done);
    assert_eq!(hand.atlas_view().model.as_ref().map(Line::as_str), Some("anthropic/claude-sonnet-4-5"));
    assert_eq!(hand.atlas_view().thinking.as_ref().map(Line::as_str), Some("high"));

    // Reject spaces, bad format, invalid thinking, thinking without model.
    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("bad model")), thinking: None }), Refused(ErrorCode::BadArguments));
    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("no-slash")), thinking: None }), Refused(ErrorCode::BadArguments));
    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("anthropic/x")), thinking: Some(Line::cleaned("turbo")) }), Refused(ErrorCode::BadArguments));
    assert_eq!(hand.asks(AtlasSetModel { model: None, thinking: Some(Line::cleaned("high")) }), Refused(ErrorCode::BadArguments));

    // Persists across restart.
    hand.restart(Ends::PowerCut);
    assert_eq!(hand.atlas_view().model.as_ref().map(Line::as_str), Some("anthropic/claude-sonnet-4-5"));
    assert_eq!(hand.atlas_view().thinking.as_ref().map(Line::as_str), Some("high"));

    // Empty clears back to harness default.
    assert_eq!(hand.asks(AtlasSetModel { model: None, thinking: None }), Done);
    assert_eq!(hand.atlas_view().model, None);
    assert_eq!(hand.atlas_view().thinking, None);

    // Non-owner callers (e.g. TabAgent, Script) cannot change Atlas's name or model.
    let mut script = hand.desk.program(for_script());
    hand.desk.asks(&mut script, AtlasSetName { name: Line::cleaned("Rogue") });
    assert!(matches!(hand.desk.answer(&mut script), Refused(_)));
    hand.desk.asks(&mut script, AtlasSetModel { model: Some(Line::cleaned("other/model")), thinking: None });
    assert!(matches!(hand.desk.answer(&mut script), Refused(_)));
    assert_eq!(hand.atlas_view().model, None);
}

#[test]
fn model_applied_only_until_first_report_so_subsequent_picks_survive() {
    let mut hand = Hand::new();
    // Pre-create an existing conversation file so we test resume behavior (not new session).
    {
        let world = hand.desk.there.0.borrow();
        world.files.folder(format!("{DATA}/home"));
        world.files.put(format!("{DATA}/home/2026-12-27T00-00-00-000Z_conv-1.jsonl"), format!("{{\"cwd\":\"{DATA}/home\"}}\n"));
    }
    hand.desk.does(|cx| {
        let mut cfg = config(cx.model);
        cfg.conversation = Some(ConversationId::named("conv-1").unwrap());
        cx.model[Atlas].config.insert((), cfg);
    });

    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("anthropic/claude-sonnet-4-5")), thinking: None }), Done);

    // Launch 1: passes --model.
    let (_, child1, agent) = hand.start_atlas();
    let args1 = hand.argv(child1);
    assert!(args1.windows(2).any(|w| w == ["--model", "anthropic/claude-sonnet-4-5"]), "{args1:?}");

    // Exit BEFORE Pi ever reports status: model_applied must STILL be None, so Launch 2 passes --model again!
    hand.exit_child(child1);
    let (_, child2, _) = hand.start_atlas();
    let args2 = hand.argv(child2);
    assert!(args2.windows(2).any(|w| w == ["--model", "anthropic/claude-sonnet-4-5"]), "{args2:?}");

    // Pi reports status (and user picks openai/gpt-5 in-Pi): model_applied is now recorded!
    hand.report_idle(agent, child2, Some("conv-1"), Some("openai/gpt-5"));
    assert_eq!(hand.atlas_view().model.as_ref().map(Line::as_str), Some("openai/gpt-5"));

    // Exit & Launch 3: --model is OMITTED so in-Pi pick survives!
    hand.exit_child(child2);
    let (_, child3, _) = hand.start_atlas();
    let args3 = hand.argv(child3);
    assert!(!args3.iter().any(|a| a == "--model"), "subsequent resume must omit --model: {args3:?}");

    // Changing AtlasSetModel again causes Launch 4 to pass the new model!
    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("openai/gpt-5-mini")), thinking: None }), Done);
    hand.exit_child(child3);
    let (_, child4, _) = hand.start_atlas();
    let args4 = hand.argv(child4);
    assert!(args4.windows(2).any(|w| w == ["--model", "openai/gpt-5-mini"]), "{args4:?}");
}

#[test]
fn last_model_change_reads_jsonl_and_thinking_updates() {
    let jsonl = concat!(
        "{\"type\":\"session\",\"id\":\"s1\",\"cwd\":\"/w\"}\n",
        "not json\n",
        "{\"type\":\"model_change\",\"provider\":\"anthropic\",\"modelId\":\"claude-sonnet-4-5\",\"thinkingLevel\":\"low\"}\n",
        "{\"type\":\"thinking_level_change\",\"thinkingLevel\":\"high\"}\n",
    );
    assert_eq!(last_model_change(jsonl.as_bytes()), Some(("anthropic/claude-sonnet-4-5".to_owned(), Some("high".to_owned()))));
    assert_eq!(last_model_change(b"{\"type\":\"session\"}\n"), None);
}

// ---- 3. Fork recovery & dynamic tab isolation

#[test]
fn fork_id_is_deterministic_uuidv8() {
    let a = fork_id("old-1", "/work/main");
    let b = fork_id("old-1", "/work/main");
    let c = fork_id("old-1", "/work/other");
    let d = fork_id("old-2", "/work/main");
    assert_eq!(a, b);
    assert_ne!(a, "old-1");
    assert_ne!(a, c);
    assert_ne!(a, d);
    // UUIDv8 format check: 8-4-4-4-12 with version nibble '8' and RFC 4122 variant.
    let parts: Vec<&str> = a.split('-').collect();
    assert_eq!(parts.len(), 5);
    assert!(parts[2].starts_with('8'), "expected UUIDv8: {a}");
    assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'), "expected RFC 4122 variant: {a}");
}

#[test]
fn fork_plan_resumes_existing_copy_and_blocks_on_unmounted_unknown_or_old_pi() {
    let hand = Hand::new();
    let world = hand.desk.there.0.borrow();
    world.files.folder("/home/ada/.deckhand/home");
    world.files.folder("/work/main");
    world.files.put("/home/ada/.deckhand/home/2026-12-27T00-00-00-000Z_old-1.jsonl", "{\"type\":\"session\",\"id\":\"old-1\",\"cwd\":\"/home/ada/.deckhand/home\"}\n");
    world.files.put("/home/ada/.deckhand/home/2026-12-27T00-00-00-000Z_no-hdr.jsonl", "not a header\n");
    let mut files = world.files.files();
    let session_dir = Place::new("/home/ada/.deckhand/home").unwrap();
    let target_cwd = Place::new("/work/main").unwrap();
    let unmounted = Place::new("/Volumes/Offline").unwrap();
    let old_file = session_dir.inside("2026-12-27T00-00-00-000Z_old-1.jsonl").unwrap();

    // 1. Same folder -> Resume without fork.
    let same = plan_fork(&mut files, &session_dir, Some("old-1"), &session_dir, None, None, None, None);
    assert!(matches!(same, ForkDecision::Resume { ref id, .. } if id == "old-1"), "{same:?}");

    // 2. Unmounted main folder -> NEVER fork!
    let unm = plan_fork(&mut files, &session_dir, Some("old-1"), &target_cwd, Some(&unmounted), None, None, None);
    assert!(matches!(unm, ForkDecision::Resume { ref id, .. } if id == "old-1"), "{unm:?}");

    // 3. Unknown / unreadable header -> NEVER fork!
    let no_hdr = plan_fork(&mut files, &session_dir, Some("no-hdr"), &target_cwd, Some(&target_cwd), None, None, None);
    assert!(matches!(no_hdr, ForkDecision::Resume { ref id, .. } if id == "no-hdr"), "{no_hdr:?}");

    // 4. Pi < 1.4.0 -> NEVER fork!
    let old_pi = plan_fork(&mut files, &session_dir, Some("old-1"), &target_cwd, Some(&target_cwd), None, None, Some(Release { major: 1, minor: 3, patch: 9 }));
    assert!(matches!(old_pi, ForkDecision::Resume { ref id, .. } if id == "old-1"), "{old_pi:?}");

    // 5. Path in fork_skip -> NEVER fork!
    let skipped = plan_fork(&mut files, &session_dir, Some("old-1"), &target_cwd, Some(&target_cwd), None, Some(&old_file), None);
    assert!(matches!(skipped, ForkDecision::Resume { ref id, .. } if id == "old-1"), "{skipped:?}");

    // 6. Valid move -> Forks to deterministic ID while old file stays untouched.
    let expected_id = fork_id("old-1", "/work/main");
    let forked = plan_fork(&mut files, &session_dir, Some("old-1"), &target_cwd, Some(&target_cwd), None, None, None);
    assert_eq!(forked, ForkDecision::Fork { old_id: "old-1".into(), old_path: old_file.clone(), target_id: expected_id.clone() });

    // 7. Pending fork dropped & reverted to old session when main folder disappears!
    let reverted = plan_fork(&mut files, &session_dir, Some(&expected_id), &target_cwd, Some(&unmounted), Some(&old_file), None, None);
    assert_eq!(reverted, ForkDecision::RevertToOld { old_id: "old-1".into(), old_path: old_file.clone() });

    // 8. If deterministic target copy already exists on disk -> ResumeExistingCopy (no re-fork!).
    drop(files);
    world.files.put(format!("/home/ada/.deckhand/home/2026-12-27T01-00-00-000Z_{expected_id}.jsonl"), "{\"type\":\"session\",\"cwd\":\"/work/main\"}\n");
    let mut files = world.files.files();
    let existing = plan_fork(&mut files, &session_dir, Some("old-1"), &target_cwd, Some(&target_cwd), None, None, None);
    assert!(matches!(existing, ForkDecision::ResumeExistingCopy { ref target_id, .. } if target_id == &expected_id), "{existing:?}");
}

#[test]
fn fork_rollback_on_main_chat_exit_only_never_dynamic_tab() {
    let mut hand = Hand::new();
    {
        let world = hand.desk.there.0.borrow();
        world.files.folder(format!("{DATA}/home"));
        world.files.folder("/home/ada/notes");
        world.files.put(format!("{DATA}/home/2026-12-27T00-00-00-000Z_old-1.jsonl"), format!("{{\"type\":\"session\",\"id\":\"old-1\",\"cwd\":\"{DATA}/home\"}}\n"));
        world.files.put("/home/ada/.scripted/talks/old-1", "1000");
    }
    // Configure main folder to /home/ada/notes so Atlas forks old-1 into /home/ada/notes.
    assert_eq!(hand.asks(FolderSet { folder: FolderKind::Main, path: Some(HostPath::new("/home/ada/notes").unwrap()), create: Some(false), also: None, finish: None }), Pending);
    hand.desk.works("Prepare {");
    let _ = hand.reply::<FolderSet>();

    hand.desk.does(|cx| {
        let mut cfg = config(cx.model);
        cfg.conversation = Some(ConversationId::named("old-1").unwrap());
        cx.model[Atlas].config.insert((), cfg);
    });

    let (reply, main_child, _) = hand.start_atlas();
    let forked_id = fork_id("old-1", "/home/ada/notes");
    let argv = hand.argv(main_child);
    let source = format!("{DATA}/home/2026-12-27T00-00-00-000Z_old-1.jsonl");
    assert!(argv.windows(2).any(|w| w == ["--fork", &source]), "{argv:?}");
    assert!(argv.windows(2).any(|w| w == ["--session-id", &forked_id]), "{argv:?}");
    assert_eq!(harness::started(hand.desk.model(), config(hand.desk.model()).main_agent.unwrap()).unwrap().conversation, Some(ConversationId::named(&forked_id).unwrap()));
    assert!(config(hand.desk.model()).pending_fork_from.is_some());

    // Add a dynamic shell tab inside Atlas's session and simulate its exit:
    // MUST NOT trigger fork rollback!
    let dyn_child = ChildKey::new(9999).unwrap();
    hand.desk.does(|cx| {
        let dyn_tab: TabId = cx.new_id();
        let row = Tab { session: reply.session, title: Words::new("Scratch"), child: Some(dyn_child.get()), kind: Kind::Shell, stays: false, agent: None };
        sessions::change(cx, reply.session, Change::New { tab: dyn_tab, row, to: To::Side(Side::Main), front: Front::Behind, preview: false }).unwrap();
        cx.tell(terminal::News::Exited { child: dyn_child, exit: None });
    });
    assert!(!hand.desk.is_at_work("CheckForkRollback"), "dynamic tab exit must NEVER check fork rollback");
    assert!(config(hand.desk.model()).pending_fork_from.is_some());

    // Now Atlas's main Chat exits WITHOUT writing the target fork file -> rollback to old-1 + fork_skip!
    hand.exit_child(main_child);
    assert!(hand.desk.is_at_work("CheckForkRollback"));
    hand.desk.works("CheckForkRollback");

    let cfg = config(hand.desk.model());
    assert_eq!(cfg.conversation.as_ref().map(|c| c.local.as_str()), Some("old-1"));
    assert_eq!(cfg.pending_fork_from, None);
    assert!(hand.desk.model()[Atlas].fork_skip.get(&()).is_some());
}

// ---- 4. Concurrent starts coalesce

#[test]
fn concurrent_atlas_starts_coalesce_to_single_launch() {
    let mut hand = Hand::new();
    let mut browser = hand.desk.browser();

    assert_eq!(hand.asks(AtlasStart {}), Pending);
    hand.desk.asks(&mut browser, AtlasStart {});
    assert_eq!(hand.desk.heard(&mut browser), vec![Pending]);

    hand.finish_atlas_works();
    let r1 = hand.reply::<AtlasStart>();
    let r2 = hand.reply_from::<AtlasStart>(&mut browser);
    assert_eq!(r1, r2);

    // Only ONE child process was spawned!
    let _ = hand.run_started_child();
}

// ---- 5. Unread count, dynamic tab isolation & background notifications (5s gap + dialog bypass)

#[test]
fn main_chat_owns_unread_and_notifications_with_five_second_gap_and_dialog_bypass() {
    let mut hand = Hand::new();
    let (_, child, agent) = hand.start_atlas();
    assert_eq!(hand.asks(AtlasShow { open: true }), Done);

    // On-screen: finishing does NOT increment unread and sends NO OS notification.
    hand.report_working(agent, child);
    hand.report_idle(agent, child, Some("atlas-conv"), None);
    assert_eq!(hand.atlas_view().unread.get(), 0);
    assert!(hand.take_calls().is_empty());

    // Close Atlas while window stays in front: each finished turn accumulates unread, zero OS notifications.
    assert_eq!(hand.asks(AtlasShow { open: false }), Done);
    hand.report_working(agent, child);
    hand.report_idle(agent, child, None, None);
    hand.report_working(agent, child);
    hand.report_failed(agent, child);
    assert_eq!(hand.atlas_view().unread.get(), 2);
    assert!(hand.take_calls().is_empty(), "active window must not emit OS notifications");

    // Window goes to background -> completion notifies with 5s gap, new dialog bypasses 5s gap!
    hand.set_front(false);
    hand.report_working(agent, child);
    hand.report_idle(agent, child, None, None);
    let calls1 = hand.take_calls();
    assert_eq!(calls1.len(), 1);
    assert!(matches!(&calls1[0].what, CallWhat::Notify(n) if n.body.as_str() == "Atlas finished"));

    // 2 seconds later (< 5s gap): second completion is suppressed!
    hand.desk.later(Duration::from_secs(2));
    hand.report_working(agent, child);
    hand.report_idle(agent, child, None, None);
    assert!(hand.take_calls().is_empty(), "5s NOTIFY_GAP must hold back second completion");

    // 1 second later (still within 5s gap!): new dialog BYPASSES the 5s gap!
    hand.desk.later(Duration::from_secs(1));
    hand.report_waiting(agent, child);
    let calls2 = hand.take_calls();
    assert_eq!(calls2.len(), 1);
    assert!(matches!(&calls2[0].what, CallWhat::Notify(n) if n.body.as_str() == "Atlas needs you"));

    // 6 seconds after dialog (> 5s gap): error completion notifies!
    hand.desk.later(Duration::from_secs(6));
    hand.report_working(agent, child);
    hand.report_failed(agent, child);
    let calls3 = hand.take_calls();
    assert_eq!(calls3.len(), 1);
    assert!(matches!(&calls3[0].what, CallWhat::Notify(n) if n.body.as_str() == "Atlas stopped with an error"));

    // Turning AtlasNotifications off suppresses even dialog notifications!
    assert_eq!(hand.asks(SettingSet { setting: Setting::AtlasNotifications(false) }), Done);
    hand.desk.later(Duration::from_secs(10));
    hand.report_waiting(agent, child);
    assert!(hand.take_calls().is_empty());

    // SessionMarkAllRead clears Atlas's unread count!
    assert!(hand.atlas_view().unread.get() > 0);
    hand.desk.asks(&mut hand.window, SessionMarkAllRead {});
    let _ = hand.reply::<SessionMarkAllRead>();
    assert_eq!(hand.atlas_view().unread.get(), 0);
}

// ---- 6. Launch-bound picker & draft races

#[test]
fn picker_sends_ctrl_l_or_waits_for_first_status_and_never_leaks_to_next_process() {
    let mut hand = Hand::new();
    let (_, child1, agent) = hand.start_atlas();

    // Case 1: Starting (no status yet, within 15s) -> queues PendingPicker, fires Ctrl+L on first status!
    assert_eq!(hand.asks(AtlasPickModel {}), Done);
    assert_eq!(hand.child_input(child1), "");
    hand.report_idle(agent, child1, Some("c1"), None);
    assert_eq!(hand.child_input(child1), PI_MODEL_SELECT_KEY);

    // Case 2: Running & status reported -> immediate Ctrl+L.
    assert_eq!(hand.asks(AtlasPickModel {}), Done);
    assert_eq!(hand.child_input(child1), format!("{PI_MODEL_SELECT_KEY}{PI_MODEL_SELECT_KEY}"));

    // Case 3: Waiting for user -> refused!
    hand.report_waiting(agent, child1);
    assert_eq!(hand.asks(AtlasPickModel {}), Refused(ErrorCode::NotNow));

    // Case 4: Exit & new launch: arm picker while starting, then exit before status -> NEVER sends into child3!
    hand.exit_child(child1);
    let (_, child2, _) = hand.start_atlas();
    assert_eq!(hand.asks(AtlasPickModel {}), Done);
    hand.exit_child(child2);
    let (_, child3, _) = hand.start_atlas();
    hand.report_idle(agent, child3, Some("c1"), None);
    assert_eq!(hand.child_input(child3), "", "dropped picker must NEVER send Ctrl+L into next process");

    // Case 5: 15s deadline expires before first status -> dropped, late status sends nothing!
    hand.exit_child(child3);
    let (_, child4, _) = hand.start_atlas();
    assert_eq!(hand.asks(AtlasPickModel {}), Done);
    hand.desk.later(PICKER_WAIT + Duration::from_secs(1));
    hand.report_idle(agent, child4, Some("c1"), None);
    assert_eq!(hand.child_input(child4), "", "expired picker must not fire on late status");
}

#[test]
fn draft_formats_fenced_block_with_dynamic_backticks_and_secret_redaction() {
    let facts = SessionFacts {
        id: "sess-42".into(),
        agent: String::new(),
        file: "/tmp/s.jsonl".into(),
        project: "api".into(),
        folder: "/work/api".into(),
        title: concat!("Use ```code``` with sk-ant-api", "03-1234567890abcdef1234567890abcdef\nsecond line").into(),
        created: "2026-12-27T10:00:00Z".into(),
        modified: String::new(),
        used: String::new(),
        model: "anthropic/claude-sonnet-4-5".into(),
    };
    let text = format_session_info(&facts);
    assert!(text.starts_with("````pi-session\n"), "fence must be longer than ``` in title: {text}");
    assert!(text.ends_with("\n````"), "{text}");
    assert!(!text.contains(concat!("sk-ant-api", "03-1234567890abcdef")), "secrets must be redacted: {text}");
    assert!(!text.contains("modified:"), "empty fields must be omitted: {text}");

    let pasted = bracketed_paste_bytes(&format!("{text}\n"));
    assert!(pasted.starts_with("\x1b[200~") && pasted.ends_with("\x1b[201~"));
    assert!(!pasted.ends_with('\r'), "AtlasDraft must NEVER submit");
}

fn start_other_conversation(hand: &mut Hand) -> ConversationId {
    assert_eq!(
        hand.asks(AgentStart {
            place: AgentPlace::Session(AsSession { project: None }),
            harness: HarnessId::new("scripted").unwrap(),
            folder: None,
            profile: None,
            model: None,
            thinking: None,
            account: None,
            flags: None,
            title: Some(Line::cleaned("Investigate bug")),
            prompt: None,
            required_tools: None,
            rights: None,
            placement: None,
            key: None,
            use_default_for_now: None,
            launch_revision: None,
            size: None,
        }),
        Pending
    );
    while hand.desk.is_at_work("Looks { harness") {
        hand.desk.works("Looks { harness");
    }
    let child = hand.run_started_child();
    let started = hand.reply::<AgentStart>();
    let conv = ConversationId::named("other-conv-1").unwrap();
    hand.report_idle(started.agent, child, Some("other-conv-1"), Some("anthropic/claude-sonnet-4-5"));
    conv
}

#[test]
fn draft_paste_wait_never_extends_and_falls_back_cleanly_to_clipboard() {
    let mut hand = Hand::new();
    let conv = start_other_conversation(&mut hand);

    // 1. Start Atlas; status NOT yet reported; queue AtlasDraft.
    let (_, child1, agent) = hand.start_atlas();
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation: conv.clone() });
    let r1 = hand.reply::<AtlasDraft>();
    assert!(!r1.copied);

    // First status arrives with bracketed paste OFF -> arms 2s PASTE_WAIT.
    hand.report_idle(agent, child1, Some("atlas-c1"), None);
    assert_eq!(hand.child_input(child1), "");

    // At +1.5s, a second status arrives -> MUST NOT extend PASTE_WAIT deadline!
    hand.desk.later(Duration::from_millis(1500));
    hand.report_idle(agent, child1, Some("atlas-c1"), None);
    assert_eq!(hand.child_input(child1), "");

    // At +1.6s, user sends AtlasDraft again while still waiting for paste mode ->
    // previous draft falls back to clipboard, new draft KEEPS original +2.0s deadline!
    hand.desk.later(Duration::from_millis(100));
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation: conv.clone() });
    let r2 = hand.reply::<AtlasDraft>();
    assert!(!r2.copied);
    let prev_calls = hand.take_calls();
    assert!(prev_calls.iter().any(|c| matches!(c.what, CallWhat::CopyText(_))), "first draft should copy on supersede");

    // At +2.05s (only 450ms after second draft / 550ms after second status, proving deadline was NOT extended!):
    // second draft times out and falls back to clipboard!
    hand.desk.later(Duration::from_millis(450));
    let timeout_calls = hand.take_calls();
    assert!(timeout_calls.iter().any(|c| matches!(c.what, CallWhat::CopyText(_))), "deadline must not extend");
    assert_eq!(hand.child_input(child1), "", "timed out draft must NEVER paste");

    // 2. When DEC mode 2004 turns ON before 2s expires -> pastes cleanly without submitting!
    hand.exit_child(child1);
    let (_, child2, _) = hand.start_atlas();
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation: conv.clone() });
    let r3 = hand.reply::<AtlasDraft>();
    assert!(!r3.copied);
    hand.report_idle(agent, child2, Some("atlas-c1"), None);
    hand.desk.later(Duration::from_millis(500));
    hand.prints(child2, "\x1b[?2004h");
    hand.desk.later(Duration::from_millis(100));
    let pasted = hand.child_input(child2);
    assert!(pasted.starts_with("\x1b[200~```pi-session\n") || pasted.starts_with("\x1b[200~```claude-session\n"), "{pasted:?}");
    assert!(pasted.contains("id: other-conv-1"), "{pasted:?}");
    assert!(pasted.ends_with("\x1b[201~"), "must end with bracketed paste close, NO Enter: {pasted:?}");

    // 3. Dialog waiting -> immediate clipboard fallback, never pastes!
    hand.report_waiting(agent, child2);
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation: conv.clone() });
    let calls = hand.take_calls();
    let copy = calls.iter().find(|c| matches!(c.what, CallWhat::CopyText(_))).unwrap();
    hand.desk.answers(&hand.window, copy.call, done());
    let r4 = hand.reply::<AtlasDraft>();
    assert!(r4.copied && r4.why.as_ref().unwrap().as_str().contains("is waiting for you"));

    // 4. Picker opening at same first status cancels draft -> clipboard fallback!
    hand.exit_child(child2);
    let (_, child3, _) = hand.start_atlas();
    hand.prints(child3, "\x1b[?2004h");
    assert_eq!(hand.asks(AtlasPickModel {}), Done);
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation: conv.clone() });
    let _ = hand.reply::<AtlasDraft>();
    hand.report_idle(agent, child3, Some("atlas-c1"), None);
    assert_eq!(hand.child_input(child3), PI_MODEL_SELECT_KEY, "only picker Ctrl+L should go to terminal");
    assert!(hand.take_calls().iter().any(|c| matches!(c.what, CallWhat::CopyText(_))), "draft must fall back to clipboard when picker opens");

    // 5. Exit before delivery -> clipboard fallback immediately, NEVER pastes into child4!
    hand.exit_child(child3);
    let (_, child4, _) = hand.start_atlas();
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation: conv });
    let _ = hand.reply::<AtlasDraft>();
    hand.exit_child(child4);
    assert!(hand.take_calls().iter().any(|c| matches!(c.what, CallWhat::CopyText(_))));
    let (_, child5, _) = hand.start_atlas();
    hand.prints(child5, "\x1b[?2004h");
    hand.report_idle(agent, child5, Some("atlas-c1"), None);
    assert_eq!(hand.child_input(child5), "", "draft from exited launch must NEVER paste into next process");
}

// ---- 7. View projection & Shown::check gating

#[test]
fn atlas_view_gates_agent_and_tab_and_reflects_live_state() {
    let mut hand = Hand::new();
    let (reply, child, agent) = hand.start_atlas();
    hand.report_idle(agent, child, Some("atlas-v1"), Some("anthropic/claude-sonnet-4-5"));

    let view = hand.atlas_view();
    assert_eq!(view.session, Some(reply.session));
    assert_eq!(view.tab, reply.tab);
    assert_eq!(view.agent, Some(agent));
    assert_eq!(view.model.as_ref().map(Line::as_str), Some("anthropic/claude-sonnet-4-5"));
    assert_eq!(view.mark, Mark::Quiet);

    // A TabAgent on Strict policy cannot see Atlas's agent/tab (`Shown::check` enforces this!).
    assert_eq!(hand.asks(PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None }), place: which::Place::Default(which::Yes {}) }), Done);
    let mut restricted = hand.desk.program(for_agent(77));
    hand.desk.does(|cx| {
        policy::begins(cx, AgentId::here(77), policy::Origin::new(StartedBy::User { role: AgentRole::TabAgent, asked: None }, None, deckhand_protocol::agent::Confinement::None, true)).unwrap();
    });
    hand.desk.watch(&mut restricted, &[ViewName::Atlas]);
    let _ = hand.desk.hears(&mut restricted);
    assert!(restricted.views.views().atlas.is_none());
    let caller = hand.desk.caller(&restricted).unwrap();
    let view = atlas(&See { model: hand.desk.model(), who: &caller, client: None }).unwrap();
    assert_eq!((view.agent, view.tab), (None, None));
}

#[test]
fn launched_argv_has_session_directory_and_ordered_prompts() {
    let mut hand = Hand::new();
    hand.desk.there.0.borrow().files.put("/home/ada/.pi/agent/APPEND_SYSTEM.md", "global");
    assert_eq!(hand.asks(AtlasSetModel { model: Some(Line::cleaned("provider/model")), thinking: Some(Line::cleaned("high")) }), Done);
    let (_, child, _) = hand.start_atlas();
    let argv = hand.argv(child);
    assert!(argv.windows(2).any(|w| w == ["--model", "provider/model:high"]), "{argv:?}");
    assert!(argv.windows(2).any(|w| w == ["--session-dir", &format!("{DATA}/home")]), "{argv:?}");
    let prompts = argv.windows(2).filter(|w| w[0] == "--append-system-prompt").map(|w| w[1].as_str()).collect::<Vec<_>>();
    assert_eq!(prompts, ["/home/ada/.pi/agent/APPEND_SYSTEM.md", &format!("{DATA}/atlas/ATLAS.md"), &format!("Deckhand user guide: {DATA}/atlas/GUIDE.md")]);
}

fn resume(hand: &mut Hand, id: &str, contents: impl Into<Vec<u8>>) {
    hand.desk.there.0.borrow().files.put(format!("{DATA}/home/2026-12-27T00-00-00-000Z_{id}.jsonl"), contents);
    hand.desk.does(|cx| {
        let mut cfg = config(cx.model);
        cfg.conversation = Some(ConversationId::named(id).unwrap());
        cx.model[Atlas].config.insert((), cfg);
    });
}

#[test]
fn an_unknown_writer_is_not_agreed_to_by_atlas() {
    let mut hand = Hand::new();
    start_other_conversation(&mut hand);
    let child = hand.desk.there.0.borrow().holder.running()[0];
    assert!(hand.desk.there.0.borrow_mut().store.insert(("starts".into(), child.get().to_string()), r#"{"new":1}"#.into()).is_some());
    hand.restart(Ends::Killed);
    resume(&mut hand, "other-conv-1", "{}\n");
    assert_eq!(launch::may_run(hand.desk.model(), child), launch::MayRun::NobodyKnows);
    assert_eq!(hand.asks(AtlasStart {}), Pending);
    hand.finish_atlas_works();
    assert_eq!(hand.desk.answer(&mut hand.window), Heard::Finished(Box::new(Refused(ErrorCode::Busy))));
    hand.desk.holder(|h| h.reads_all());
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
}

#[test]
fn browser_sees_notes_warning_without_host_path() {
    let mut hand = Hand::new();
    let path = "/home/ada/private notes";
    hand.desk.there.0.borrow().files.folder(path);
    assert_eq!(hand.asks(FolderSet { folder: FolderKind::Atlas, path: Some(HostPath::new(path).unwrap()), create: Some(false), also: None, finish: None }), Pending);
    hand.desk.works("Prepare {");
    hand.reply::<FolderSet>();
    hand.desk.there.0.borrow().files.delete(path);
    hand.start_atlas();
    let mut browser = hand.desk.browser();
    hand.desk.watch(&mut browser, &[ViewName::Atlas]);
    hand.desk.hears(&mut browser);
    let warning = browser.views.views().atlas.as_ref().unwrap().notes_problem.as_ref().unwrap().as_str();
    assert!(warning.contains("not reachable") && !warning.contains('/'), "{warning}");
}

#[test]
fn migrating_a_link_never_touches_its_target() {
    let hand = Hand::new();
    let world = hand.desk.there.0.borrow();
    let old = ATLAS_PROMPT_OLD_STARTERS[0];
    world.files.put("/elsewhere/original", old);
    world.files.link("/notes/ATLAS.md", "/elsewhere/original");
    let result = prepare_prompt(&mut world.files.files(), &Place::new(DATA).unwrap(), Some(&Place::new("/notes").unwrap()), "2026-12-27");
    assert_eq!(world.files.get("/elsewhere/original").as_deref(), Some(old.as_bytes()));
    assert!(!result.migrated);
    assert!(world.files.get("/notes/ATLAS.md.bak-2026-12-27").is_none());
}

#[test]
fn composer_never_submits_the_unsent_atlas_draft() {
    let mut hand = Hand::new();
    let conversation = start_other_conversation(&mut hand);
    let (_, child, agent) = hand.start_atlas();
    hand.report_idle(agent, child, Some("atlas"), None);
    hand.prints(child, "\x1b[?2004h");
    assert!(harness::line_is_free(hand.desk.model(), agent));
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation });
    assert!(!hand.reply::<AtlasDraft>().copied);
    let pasted = hand.child_input(child);
    assert!(pasted.ends_with("\x1b[201~"));
    assert!(!harness::line_is_free(hand.desk.model(), agent));
    hand.desk.does(|cx| {
        harness::give(cx, agent, harness::Give { what: harness::What::Prompt(deckhand_protocol::text::Text::new("another prompt").unwrap()), within: None }).unwrap();
    });
    hand.desk.later(Duration::from_secs(1));
    assert_eq!(hand.child_input(child), pasted);
    assert_eq!(harness::may_give(hand.desk.model(), agent), Err(deckhand_protocol::view::HeldWhy::UserTyping));
}

#[test]
fn model_changed_during_start_is_not_acknowledged_by_the_old_run() {
    let mut hand = Hand::new();
    resume(&mut hand, "id", "{}\n");
    let set = |name: &str| AtlasSetModel { model: Some(Line::cleaned(name)), thinking: None };
    assert_eq!(hand.asks(set("a/old")), Done);
    let (_, child, agent) = hand.start_atlas();
    assert_eq!(hand.asks(set("a/new")), Done);
    hand.report_idle(agent, child, Some("id"), None);
    hand.exit_child(child);
    let (_, next, _) = hand.start_atlas();
    assert!(hand.argv(next).windows(2).any(|w| w == ["--model", "a/new"]));
    hand.report_idle(agent, next, Some("id"), None);
    assert_eq!(hand.asks(AtlasSetModel { model: None, thinking: None }), Done);
    hand.exit_child(next);
    let (_, cleared, _) = hand.start_atlas();
    assert!(!hand.argv(cleared).contains(&"--model".to_owned()));
}

#[test]
fn full_files_pool_draft_fallback_allows_a_later_start() {
    let mut hand = Hand::new();
    let conversation = start_other_conversation(&mut hand);
    hand.desk.does(|cx| _ = (0..).take_while(|n| probe::begin_to_look(cx, &format!("busy{n}"), "").is_ok()).count());
    hand.desk.asks(&mut hand.window, AtlasDraft { conversation });
    let calls = hand.take_calls();
    let copy = calls.iter().find(|c| matches!(c.what, CallWhat::CopyText(_))).unwrap();
    hand.desk.answers(&hand.window, copy.call, done());
    hand.drain_calls();
    while hand.desk.is_at_work("busy") {
        hand.desk.works("busy");
    }
    hand.start_atlas();
}

#[test]
fn cancelled_launch_has_no_child_and_can_retry() {
    for prepared in [true, false] {
        let mut hand = Hand::new();
        let request = hand.desk.asks(&mut hand.window, AtlasStart {});
        assert_eq!(hand.desk.answer(&mut hand.window), Pending);
        if prepared {
            hand.desk.works("PrepareAtlas {");
        }
        hand.desk.asks(&mut hand.window, RequestCancel { request });
        hand.drain_calls();
        hand.finish_atlas_works();
        hand.desk.holder(|h| h.reads_all());
        assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
        hand.start_atlas();
    }
}

#[test]
fn launch_refusal_leaves_no_ghost_agent() {
    let mut hand = Hand::new();
    assert_eq!(hand.asks(AtlasStart {}), Pending);
    hand.desk.works("PrepareAtlas {");
    hand.desk.cuts(0);
    hand.finish_atlas_works();
    assert_eq!(hand.desk.answer(&mut hand.window), Heard::Finished(Box::new(Refused(ErrorCode::Busy))));
    hand.desk.does(|cx| assert!(activity::agents(&cx.see()).unwrap().0.is_empty()));
    hand.desk.attaches();
    hand.start_atlas();
}

#[test]
fn late_fork_rollback_cannot_undo_retry() {
    let mut hand = Hand::new();
    resume(&mut hand, "old", "{\"cwd\":\"/previous\"}\n");
    hand.desk.there.0.borrow().files.put("/home/ada/.scripted/talks/old", "1000");
    let (_, child, _) = hand.start_atlas();
    hand.exit_child(child);
    let (_, retry, _) = hand.start_atlas();
    hand.desk.works("CheckForkRollback");
    hand.exit_child(retry);
    assert!(hand.desk.is_at_work("CheckForkRollback"));
    hand.desk.works("CheckForkRollback");
    let (_, restored, _) = hand.start_atlas();
    assert!(hand.argv(restored).windows(2).any(|w| w[0] == "--session" && w[1].ends_with("_old.jsonl")));
}

#[test]
fn immediate_picker_cancels_pending_browser_draft_at_its_origin() {
    let mut hand = Hand::new();
    let conversation = start_other_conversation(&mut hand);
    let (_, child, agent) = hand.start_atlas();
    hand.report_idle(agent, child, Some("id"), None);
    let mut browser = hand.desk.browser();
    hand.desk.asks(&mut browser, AtlasDraft { conversation });
    assert!(!hand.reply_from::<AtlasDraft>(&mut browser).copied);
    assert_eq!(hand.asks(AtlasPickModel {}), Done);
    hand.prints(child, "\x1b[?2004h");
    hand.child_input(child);
    hand.desk.later(Duration::from_millis(100));
    assert_eq!(hand.child_input(child), PI_MODEL_SELECT_KEY);
    assert!(hand.take_calls().is_empty());
    assert!(hand.desk.hears(&mut browser).iter().any(|m| matches!(m, CoreMessage::Call(Call { what: CallWhat::CopyText(_), .. }))));
}

#[test]
fn failed_browser_copy_reports_failure_even_with_atlas_visible() {
    let mut hand = Hand::new();
    let conversation = start_other_conversation(&mut hand);
    let (_, child, agent) = hand.start_atlas();
    assert_eq!(hand.asks(AtlasShow { open: true }), Done);
    hand.report_waiting(agent, child);
    let mut browser = hand.desk.browser();
    hand.desk.asks(&mut browser, AtlasDraft { conversation });
    assert!(!hand.take_calls().iter().any(|c| matches!(c.what, CallWhat::CopyText(_))));
    let call = hand
        .desk
        .hears(&mut browser)
        .into_iter()
        .find_map(|m| match m {
            CoreMessage::Call(Call { call, what: CallWhat::CopyText(copy) }) => {
                assert!(!copy.text.as_str().contains(HOME));
                Some(call)
            }
            _ => None,
        })
        .unwrap();
    hand.desk.answers(&browser, call, Refusal::new(ErrorCode::NotNow, "Clipboard unavailable"));
    let reply = hand.reply_from::<AtlasDraft>(&mut browser);
    assert!(!reply.copied && reply.why.is_some());
    hand.desk.asks(&mut hand.window, NoticeList { after: None, limit: None });
    assert!(hand.reply::<NoticeList>().notices.iter().any(|n| n.title.as_str().contains("Send to Atlas") && !n.read));
}

#[test]
fn starting_draft_falls_back_once_on_dialog_or_timeout_even_if_browser_leaves() {
    for disconnected in [false, true] {
        let mut hand = Hand::new();
        let conversation = start_other_conversation(&mut hand);
        let mut browser = hand.desk.browser();
        hand.desk.asks(&mut browser, AtlasDraft { conversation });
        assert_eq!(hand.desk.answer(&mut browser), Pending);
        hand.finish_atlas_works();
        let child = hand.run_started_child();
        let agent = hand.atlas_view().agent.unwrap();
        assert!(!hand.reply_from::<AtlasDraft>(&mut browser).copied);
        if disconnected {
            hand.desk.leaves(&browser);
            hand.desk.later(PICKER_WAIT + Duration::from_secs(1));
        } else {
            hand.report_waiting(agent, child);
            let [Heard::Called(call)] = hand.desk.heard(&mut browser)[..] else { panic!("expected browser copy") };
            hand.desk.answers(&browser, call, done());
        }
        hand.prints(child, "\x1b[?2004h");
        hand.report_idle(agent, child, Some("id"), None);
        assert_eq!(hand.child_input(child), "");
        assert!(!hand.take_calls().iter().any(|c| matches!(c.what, CallWhat::CopyText(_))));
        if !disconnected {
            assert!(hand.desk.hears(&mut browser).is_empty());
        }
        hand.desk.asks(&mut hand.window, NoticeList { after: None, limit: None });
        let notices = hand.reply::<NoticeList>();
        let feedback = notices.notices.iter().filter(|n| n.title.as_str().contains("Send to Atlas")).collect::<Vec<_>>();
        assert_eq!(feedback.len(), 1);
        let reason = if disconnected { "took too long to start: could not copy" } else { "is waiting for you: copied" };
        assert!(feedback[0].title.as_str().contains(reason));
    }
}

#[test]
fn worker_uses_only_four_mib_tail_above_sixteen_mib() {
    for recent in [false, true] {
        let mut hand = Hand::new();
        let mut bytes = vec![b'\n'; 12 * 1024 * 1024];
        bytes.extend_from_slice(b"{\"type\":\"model_change\",\"modelId\":\"too-old\"}\n");
        bytes.resize(17 * 1024 * 1024, b' ');
        if recent {
            bytes.extend_from_slice(b"\n{\"type\":\"model_change\",\"modelId\":\"recent\"}\n");
        }
        resume(&mut hand, "big", bytes);
        hand.start_atlas();
        assert_eq!(hand.atlas_view().model.as_ref().map(Line::as_str), recent.then_some("recent"));
    }
}

#[test]
fn unread_clears_when_chat_is_seen_not_when_another_tab_is_shown() {
    let mut hand = Hand::new();
    let (reply, child, agent) = hand.start_atlas();
    let other = TabId::here(999);
    hand.desk.does(|cx| {
        let row = Tab { session: reply.session, title: Words::new("Scratch"), child: None, kind: Kind::Shell, stays: false, agent: None };
        sessions::change(cx, reply.session, Change::New { tab: other, row, to: To::Side(Side::Main), front: Front::Keys, preview: false }).unwrap();
    });
    hand.report_working(agent, child);
    hand.report_idle(agent, child, None, None);
    assert_eq!(hand.atlas_view().unread.get(), 1);
    assert_eq!(hand.asks(AtlasShow { open: true }), Done);
    assert_eq!(hand.atlas_view().unread.get(), 1);
    assert_eq!(hand.asks(TabFocus { tab: reply.tab.unwrap() }), Done);
    assert_eq!(hand.atlas_view().unread.get(), 0);
    assert_eq!(hand.asks(TabFocus { tab: other }), Done);
    assert_eq!(hand.atlas_view().unread.get(), 0);
}

#[test]
fn terminal_and_files_fallbacks_are_distinct_on_start() {
    let mut hand = Hand::new();
    let (reply, child, _) = hand.start_atlas();
    assert_eq!(hand.desk.there.0.borrow().holder.launch(child).cwd, format!("{DATA}/home"));
    hand.drain_calls();
    let sessions = hand.window.views.views().sessions.as_ref().unwrap();
    assert_eq!(sessions.0[&reply.session].folder, Some(HostPath::new(format!("{DATA}/atlas")).unwrap().into()));
}

#[test]
fn fallback_link_to_home_refuses_launch() {
    let mut hand = Hand::new();
    hand.desk.there.0.borrow().files.link(format!("{DATA}/home"), HOME);
    assert_eq!(hand.asks(AtlasStart {}), Pending);
    hand.finish_atlas_works();
    assert_eq!(hand.desk.answer(&mut hand.window), Heard::Finished(Box::new(Refused(ErrorCode::NotNow))));
    hand.desk.holder(|h| h.reads_all());
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
}

#[test]
fn a_revoked_caller_cannot_launch_from_the_looks_completion() {
    let mut hand = Hand::new();
    let mut script = hand.desk.program(for_script());
    hand.desk.asks(&mut script, AtlasStart {});
    assert_eq!(hand.desk.answer(&mut script), Pending);
    hand.desk.works("PrepareAtlas {");
    assert!(hand.desk.is_at_work("Looks {"));
    hand.desk.does(|cx| crate::engine::tokens::revoke(cx, |who| matches!(who, Caller::Script {})));
    hand.finish_atlas_works();
    hand.desk.holder(|h| h.reads_all());
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
    hand.start_atlas();
}
