//! A reader can switch projects while discovery waits. Only a fresh reading may publish files; a rename is independent of both.
use super::agents::{Hand, start};
use super::*;
use crate::{
    engine::{
        Handle,
        testing::{ALL, Cast, done, finished, for_script, setup},
    },
    model::place::Place,
    workspace::testing::{files, looks, projects},
};
use deckhand_files::transcript::Harness;
use deckhand_protocol::{
    authority::Is,
    command::{
        agents::{AgentPlace, AgentReport, AgentResume, AgentStart, AgentStarted, AsSession, Ended, EndedConversation},
        desk::{ConversationInfo, ConversationRename, PinConversation, Pinnable, ProjectSelect, SessionPin},
    },
    message::{Call, CallWhat, CoreMessage, Finished},
    policy::{Level, Reach},
    view::ConversationRow,
};

const FILE: &str = "/accounts/main/sessions/site/one.jsonl";
const HEADER: &str = "{\"type\":\"session\",\"id\":\"one\",\"cwd\":\"/work/site\",\"timestamp\":\"2026-02-03T01:02:03Z\"}\n";
fn root(harness: &str) -> ConversationsIn {
    ConversationsIn { harness: harness.parse().unwrap(), account: None, folder: Place::new("/accounts/main/sessions").unwrap(), format: Harness::Pi }
}
fn begin_scan(desk: &mut Desk, root: ConversationsIn) {
    desk.does(|cx| conversations_in(cx, vec![root]));
}
fn scan(desk: &mut Desk, root: ConversationsIn) {
    begin_scan(desk, root);
    desk.works("Discover(");
    while desk.is_at_work("ReadChats(") {
        desk.works("ReadChats(");
    }
    looks(desk);
}
fn id() -> ConversationId {
    ConversationId::named("one").unwrap()
}
fn row(desk: &mut Desk, who: &mut Someone) -> ConversationRow {
    desk.hears(who);
    who.views.views().history.as_ref().unwrap().0[&id()].clone()
}
fn rename(name: &str) -> ConversationRename {
    ConversationRename { conversation: id(), title: Line::cleaned(name) }
}
fn resume(session: Option<SessionId>) -> AgentResume {
    AgentResume { what: Ended::Conversation(EndedConversation { conversation: id(), session, account: None }), prompt: None, model: None, pick_model: None, size: None, anew: None }
}
#[test]
fn a_reader_never_waits_for_a_scan() {
    let mut desk = Desk::new();
    let [a, b] = projects(&mut desk, ["/work/site", "/work/docs"]);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::History]);
    assert!(window.views.views().history.is_some());
    let disk = files(&desk);
    disk.put(FILE, HEADER);
    begin_scan(&mut desk, root("pi"));
    desk.works("Discover(");
    for project in [a, b, a] {
        desk.asks(&mut window, ProjectSelect { project });
        assert_eq!(desk.answer(&mut window), Heard::Done);
        assert!(desk.is_at_work("ReadChats("));
    }
    let second = ConversationsIn { folder: Place::new("/accounts/other/sessions").unwrap(), ..root("pi") };
    disk.put("/accounts/other/sessions/two.jsonl", HEADER.replace("site", "docs"));
    // The list includes harnesses that have never been used on this machine.
    let absent = ConversationsIn { folder: Place::new("/accounts/absent/sessions").unwrap(), ..root("pi") };
    desk.does(|cx| conversations_in(cx, vec![absent, second]));
    desk.works("Discover(");
    desk.works("ReadChats(");
    desk.works("ReadChats(");
    assert_eq!(row(&mut desk, &mut window).project, Some(b));
    assert_eq!(transcripts(desk.model()).unwrap().len(), 1);
}

#[test]
fn a_complete_line_changes_the_title_and_a_rewrite_starts_again() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::History]);
    let disk = files(&desk);
    disk.folder("/work/site");
    let mut text = String::from(HEADER);
    let read = |desk: &mut Desk, window: &mut Someone, text: &str| {
        disk.put(FILE, text);
        scan(desk, root("pi"));
        row(desk, window).title.to_string()
    };
    assert_eq!(read(&mut desk, &mut window, &text), "Untitled session · 2026-02-03");
    assert!(row(&mut desk, &mut window).project.is_some(), "the scan discovered the project");
    let goal = |what: &str| format!("{{\"type\":\"custom\",\"customType\":\"pi-goal\",\"data\":{{\"goal\":{{\"objective\":\"{what}\"}}}}}}\n");
    text += &goal("Ship it");
    text += &goal("Not this");
    assert_eq!(read(&mut desk, &mut window, &text), "Ship it");
    text += "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Build\"},{\"type\":\"text\",\"text\":\"it\"}]}}\n";
    text += "{\"type\":\"session_info\",\"name\":\"Named\"}";
    assert_eq!(read(&mut desk, &mut window, &text), "Build it");
    text += "\n";
    assert_eq!(read(&mut desk, &mut window, &text), "Named");
    text += "{\"type\":\"session_info\",\"name\":\" \"}\n";
    assert_eq!(read(&mut desk, &mut window, &text), "Build it");
    let mut rewritten = HEADER.to_owned() + &goal("Rewritten") + &" \n".repeat(100_000);
    assert_eq!(read(&mut desk, &mut window, &rewritten), "Rewritten");
    rewritten += "{\"type\":\"session_info\",\"name\":\"Late\"}\n";
    assert_eq!(read(&mut desk, &mut window, &rewritten), "Late");
    let no_newline = rewritten.replace("Late\"}\n", "Gone\"} ") + "\n\n";
    assert_eq!(read(&mut desk, &mut window, &no_newline), "Gone");
    let long = HEADER.to_owned() + &goal(&"é".repeat(101));
    assert_eq!(read(&mut desk, &mut window, &long), "é".repeat(100));
    desk.asks(&mut window, rename("Later"));
    assert_eq!(desk.answer(&mut window), Heard::Refused(ErrorCode::NotNow));
}

#[test]
fn a_user_name_beats_a_late_read_and_survives_a_new_core() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::History]);
    let disk = files(&desk);
    disk.folder("/work/site");
    disk.put(FILE, HEADER);
    scan(&mut desk, root("scripted"));
    begin_scan(&mut desk, root("scripted"));
    desk.works("Discover(");
    desk.asks(&mut window, rename(&"é".repeat(81)));
    assert_eq!(desk.answer(&mut window), Heard::Refused(ErrorCode::BadArguments));
    let name = ["Build ``` /home/ada/project/site ", "password", "=notpublic"].concat();
    desk.asks(&mut window, rename(&name));
    assert_eq!(desk.answer(&mut window), Heard::Done);
    disk.put(FILE, HEADER.to_owned() + "{\"type\":\"session_info\",\"name\":\"Too late\"}\n");
    desk.works("ReadChats(");
    looks(&mut desk);
    desk.asks(&mut window, SessionPin { what: Pinnable::Conversation(PinConversation { conversation: id() }), pinned: true, index: None });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    let info = || ConversationInfo { conversation: id(), copy: None };
    desk.asks(&mut window, info());
    let here = desk.reply::<ConversationInfo>(&mut window);
    assert_eq!(here.file.unwrap().as_str(), FILE);
    assert!(here.text.as_str().starts_with("````conversation\n") && here.text.as_str().ends_with("\n````"));
    assert!(!here.text.as_str().contains("notpublic"));
    desk.restart(Ends::Killed);
    let mut browser = desk.browser();
    desk.watch(&mut browser, &[ViewName::History]);
    let saved = row(&mut desk, &mut browser);
    assert!(saved.title.as_str().starts_with("Build ```") && !saved.title.as_str().contains("/home/ada"));
    assert_eq!(saved.pinned, Some(0));
    desk.asks(&mut browser, info());
    let away = desk.reply::<ConversationInfo>(&mut browser);
    assert!(away.file.is_none() && !away.text.as_str().contains("/home/ada"));
    disk.delete(FILE);
    scan(&mut desk, root("scripted"));
    assert!(row(&mut desk, &mut browser).gone);
}

#[test]
fn only_the_user_here_can_copy_conversation_info() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut browser = desk.browser();
    files(&desk).put(FILE, HEADER);
    scan(&mut desk, root("pi"));
    let copy = || ConversationInfo { conversation: id(), copy: Some(true) };
    desk.asks(&mut browser, copy());
    assert_eq!(desk.answer(&mut browser), Heard::Refused(ErrorCode::UserOnly));
    assert!(desk.hears(&mut window).is_empty());
    desk.asks(&mut window, copy());
    let said = desk.hears(&mut window);
    let [CoreMessage::Call(Call { call, what: CallWhat::CopyText(copy) }), pending] = &said[..] else { panic!("{said:?}") };
    assert_eq!(Heard::of(pending.clone()), Heard::Pending);
    desk.answers(&window, *call, done());
    let [CoreMessage::Finished(Finished { answer, .. })] = &desk.hears(&mut window)[..] else { panic!() };
    let reply = answer.clone().read::<ConversationInfo>().unwrap();
    assert_eq!(copy.text, reply.text);
    assert!(copy.text.as_str().contains(FILE));
}

fn live_pi(title: Option<Line>) -> (Hand, AgentStarted) {
    static PI: Cast = Cast { domains: &crate::tables::WITH_PI, ..ALL };
    let mut hand = Hand::with(Desk::of(setup(), &PI));
    files(&hand.desk).put("/home/ada/bin/pi", "");
    files(&hand.desk).mode("/home/ada/bin/pi", 0o755);
    hand.desk.watch(&mut hand.window, &[ViewName::History, ViewName::Tabs]);
    let it = hand.starts(AgentStart { harness: "pi".parse().unwrap(), title, ..start(None) });
    let mut link = hand.of(it.agent, it.session, it.tab);
    let report: AgentReport = serde_json::from_value(serde_json::json!({
        "conversation": { "conversation": id(), "file": FILE },
        "facts": [{"fact":"now", "turn":false, "running":[], "dialogs":[]}]
    }))
    .unwrap();
    assert_eq!(hand.said(&mut link, report), Heard::Done);
    (hand, it)
}

#[test]
fn a_live_conversation_is_known_before_any_rescan() {
    let (mut hand, it) = live_pi(Some(Line::cleaned("Start")));
    hand.desk.asks(&mut hand.window, ConversationInfo { conversation: id(), copy: None });
    let info = hand.desk.reply::<ConversationInfo>(&mut hand.window);
    assert_eq!((info.file.unwrap().as_str(), info.title.as_str()), (FILE, "Start"));
    assert_eq!(hand.asks(rename("New")), Heard::Pending);
    hand.answers(it.agent, Ok(()));
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Heard::Done));
    assert_eq!(row(&mut hand.desk, &mut hand.window).title.as_str(), "New");
    assert!(transcripts(hand.desk.model()).is_none(), "only a listing can authorize transcript reads");
    hand.desk.works("Discover("); // An empty listing begun before Pi reported the new conversation.
    assert!(!row(&mut hand.desk, &mut hand.window).gone);
    assert!(transcripts(hand.desk.model()).unwrap().is_empty());
}

#[test]
fn pi_can_clear_even_the_name_given_at_launch() {
    let (mut hand, _) = live_pi(Some(Line::cleaned("Start")));
    hand.desk.works("Discover(");
    let disk = files(&hand.desk);
    disk.put(FILE, HEADER);
    scan(&mut hand.desk, root("pi"));
    assert_eq!(row(&mut hand.desk, &mut hand.window).title.as_str(), "Start");
    disk.put(FILE, HEADER.to_owned() + "{\"type\":\"session_info\",\"name\":\" \"}\n");
    scan(&mut hand.desk, root("pi"));
    assert_eq!(row(&mut hand.desk, &mut hand.window).title.as_str(), "Untitled session · 2026-02-03");
}

#[test]
fn a_live_pi_rename_beats_a_late_read_but_not_a_later_name_or_clear() {
    let (mut hand, it) = live_pi(None);
    hand.desk.works("Discover(");
    let disk = files(&hand.desk);
    let mut text = HEADER.to_owned() + "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"First\"}}\n";
    text += "{\"type\":\"session_info\",\"name\":\"Old\"}\n";
    disk.put(FILE, text.as_str());
    scan(&mut hand.desk, root("pi"));
    let check = |hand: &mut Hand, expected: &str| {
        assert_eq!(row(&mut hand.desk, &mut hand.window).title.as_str(), expected);
        assert_eq!(hand.window.views.views().tabs.as_ref().unwrap().0[&it.tab.unwrap()].title.as_str(), expected);
    };
    check(&mut hand, "Old");
    begin_scan(&mut hand.desk, root("pi"));
    hand.desk.works("Discover(");
    assert_eq!(hand.asks(rename("V1")), Heard::Pending);
    assert_eq!(harness::scripted::told(hand.desk.model()).unwrap(), format!("{} is called V1", it.agent));
    hand.answers(it.agent, Ok(()));
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Heard::Done));
    check(&mut hand, "V1");
    hand.desk.works("ReadChats(");
    looks(&mut hand.desk);
    check(&mut hand, "V1");
    text += "{\"type\":\"session_info\",\"name\":\"V1\"}\n";
    for (name, expected) in [("V2", "V2"), (" ", "First")] {
        text += &format!("{{\"type\":\"session_info\",\"name\":\"{name}\"}}\n");
        disk.put(FILE, text.as_str());
        scan(&mut hand.desk, root("pi"));
        check(&mut hand, expected);
    }
}

#[test]
fn resume_opens_the_disk_conversation_in_its_own_folder() {
    let mut hand = Hand::new();
    let disk = files(&hand.desk);
    disk.put(FILE, HEADER);
    disk.folder("/work/site");
    disk.put("/home/ada/.scripted/talks/one", "1");
    scan(&mut hand.desk, root("scripted"));
    let beside = hand.talks();
    assert_eq!(hand.asks(resume(beside.session)), Heard::Pending);
    disk.rename("/work/site", "/work/elsewhere");
    disk.link("/work/site", "/work/elsewhere");
    hand.desk.works("LooksIn {");
    assert!(matches!(hand.desk.answer(&mut hand.window),Heard::Finished(why) if matches!(*why,Heard::Refused(_))));
    assert!(!hand.desk.is_at_work("Looks { harness"));
    disk.delete("/work/site");
    disk.rename("/work/elsewhere", "/work/site");
    assert_eq!(hand.asks(resume(beside.session)), Heard::Pending);
    hand.looked();
    hand.runs();
    let it = hand.started();
    assert_eq!(it.session, beside.session);
    let ran = harness::started(hand.desk.model(), it.agent).unwrap();
    assert_eq!((&ran.folder, &ran.conversation), (&Place::new("/work/site").unwrap(), &Some(id())));
    assert_eq!(hand.asks(resume(None)), Heard::Refused(ErrorCode::StillRunning));
    assert_eq!(hand.asks(rename("My name")), Heard::Done);
    hand.desk.hears(&mut hand.window);
    let row = &hand.window.views.views().tabs.as_ref().unwrap().0[&it.tab.unwrap()];
    assert_eq!(row.title.as_str(), "My name");
}

#[test]
fn the_farther_folder_counts_for_agents_and_scripts() {
    let mut hand = Hand::new();
    let disk = files(&hand.desk);
    disk.put(FILE, HEADER);
    disk.folder("/work/site");
    scan(&mut hand.desk, root("scripted"));
    let its = hand.talks();
    let who = hand.of(its.agent, its.session, its.tab);
    let script = hand.desk.program(crate::engine::tokens::Token { session: its.session, ..for_script() });
    for caller in [&who, &script] {
        hand.desk.does_as(caller, |cx| {
            assert_eq!(resume(its.session).about(cx).unwrap().at, Reach::AllLocal);
        });
    }
    let mut reader = hand.desk.agent(42, Level::Strict);
    let mut atlas = None;
    hand.desk.does(|cx| atlas = Some(begin(cx, true)));
    hand.desk.does_as(&reader, |cx| assert!(!sessions(&cx.see()).unwrap().0.contains_key(&atlas.unwrap())));
    hand.desk.asks(&mut reader, resume(its.session));
    assert!(matches!(hand.desk.answer(&mut reader), Heard::Asks(..) | Heard::Refused(_)));
}

#[test]
fn a_different_account_is_not_the_callers() {
    let mut hand = Hand::new();
    let disk = files(&hand.desk);
    disk.put(FILE, HEADER);
    let mut home = root("scripted");
    home.account = Some(activity::Account { name: Line::cleaned("team"), folder: Place::new("/accounts/main").unwrap() });
    scan(&mut hand.desk, home);
    let mut who = hand.agent(None, Level::Free);
    hand.desk.does_as(&who, |cx| {
        assert!(matches!(resume(None).about(cx).unwrap().is, Is::NewAgent { other_account: true, .. }));
        assert!(history(&cx.see()).unwrap().0.is_empty());
    });
    assert!(matches!(hand.said(&mut who, resume(None)), Heard::Refused(_)));
    use deckhand_protocol::{
        caller::AgentRole,
        command::desk::PolicySet,
        policy::{Capability, Decision, PolicyCapability, PolicyChange},
        which,
    };
    let change = PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::Workspace, decision: Decision::Ask });
    assert_eq!(hand.asks(PolicySet { change, place: which::Place::Default(which::Yes) }), Heard::Done);
    assert_eq!(hand.said(&mut who, ConversationInfo { conversation: id(), copy: None }), Heard::Refused(ErrorCode::NotFound));
}

#[test]
fn an_unknown_writer_is_asked_about_before_opening_a_tab() {
    let mut hand = Hand::new();
    let disk = files(&hand.desk);
    let [site] = projects(&mut hand.desk, ["/work/site"]);
    hand.window = super::looks(&mut hand.desk);
    disk.put("/home/ada/bin/silent", "");
    disk.mode("/home/ada/bin/silent", 0o755);
    disk.put("/home/ada/.silent/talks/one", "1");
    disk.put(FILE, HEADER.replace("2026-02-03", "2099-02-03"));
    scan(&mut hand.desk, root("silent"));
    let it = hand.starts(AgentStart { harness: "silent".parse().unwrap(), place: AgentPlace::Session(AsSession { project: Some(site) }), ..start(None) });
    let mut script = hand.desk.program(for_script());
    let asked = hand.said(&mut script, resume(it.session));
    assert!(matches!(asked, Heard::Asks(..)), "{asked:?}");
    let (ask, words, token) = hand.desk.question(&mut hand.window).unwrap();
    assert!(words.contains("hasn't said yet which conversation"), "{words}");
    assert!(!hand.desk.is_at_work("Looks { harness"));
    assert_eq!(hand.asks(deckhand_protocol::command::desk::ConfirmAccept { ask, token }), Heard::Done);
    hand.looked();
    hand.runs();
    assert_eq!(hand.desk.answer(&mut script), crate::engine::testing::finished(Heard::Done));
}

/// The only old bytes consulted on append are the prefix and the previous newline. An unchanged rescan stores no history row.
#[test]
fn a_checkpoint_resumes_after_the_newline_without_reading_the_middle() {
    use super::super::titles::Cursor;
    use crate::engine::io::files::{Chat, Thing};
    struct Counted {
        bytes: Vec<u8>,
        is: Thing,
        read: usize,
    }
    impl Chat for Counted {
        fn is(&mut self) -> Result<Thing, Refusal> {
            Ok(Thing { size: self.bytes.len() as u64, ..self.is.clone() })
        }
        fn part(&mut self, from: u64, most: usize) -> Result<Vec<u8>, Refusal> {
            let start = from as usize;
            let data = &self.bytes[start..self.bytes.len().min(start + most)];
            self.read += data.len();
            Ok(data.to_vec())
        }
        fn cancelled(&self) -> bool {
            false
        }
    }
    let mut desk = Desk::new();
    let disk = files(&desk);
    let mut bytes = HEADER.as_bytes().to_vec();
    bytes.extend(vec![b' '; 300_000]);
    bytes.extend_from_slice(b"\n\xff broken\n{\"type\":\"session_info\",\"name\":\"bad\xff utf\"}\n");
    disk.put(FILE, bytes.clone());
    let mut file = Counted { bytes, is: disk.thing(FILE).unwrap(), read: 0 };
    let is = file.is().unwrap();
    let before = Cursor::read(Harness::Pi, &mut file, &is, None, false).unwrap();
    let title = before.reader().title().unwrap();
    assert!(title.starts_with("bad") && title.ends_with("utf"));
    file.bytes.extend_from_slice(b"{\"type\":\"session_info\",\"name\":\"Here\"}\n");
    file.read = 0;
    let is = file.is().unwrap();
    let next = Cursor::read(Harness::Pi, &mut file, &is, Some(&before), false).unwrap();
    assert_eq!(next.reader().title().map(|it| &**it), Some("Here"));
    assert!(file.read < 5000, "{} bytes reread", file.read);
    file.bytes.extend_from_slice(b"{\"type\":\"session_info\",\"name\":\"Tail\"}");
    let is = file.is().unwrap();
    let partial = Cursor::read(Harness::Pi, &mut file, &is, Some(&next), false).unwrap();
    assert_eq!(partial.reader().title().map(|it| &**it), Some("Here"));
    file.bytes.push(b'\n');
    file.read = 0;
    let is = file.is().unwrap();
    let complete = Cursor::read(Harness::Pi, &mut file, &is, Some(&partial), false).unwrap();
    assert_eq!(complete.reader().title().map(|it| &**it), Some("Tail"));
    assert!(file.read < 5000, "{} bytes reread after a partial line", file.read);
    scan(&mut desk, root("pi"));
    desk.there.0.borrow_mut().seen = Some(Seen::default());
    scan(&mut desk, root("pi"));
    let seen = desk.there.0.borrow_mut().seen.take().unwrap();
    assert!(!seen.saw.iter().any(|it| matches!(it,Saw::Commit{changes,..} if changes.iter().any(|ch|ch.table=="sessions_history"))));
}

#[test]
fn claude_history_never_repoints_a_verified_file() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::History]);
    let disk = files(&desk);
    let root = ConversationsIn { format: Harness::Claude, ..root("claude") };
    let text = |id: &str, cwd: &str| format!("{{\"type\":\"user\",\"sessionId\":\"{id}\",\"cwd\":\"{cwd}\",\"message\":{{\"role\":\"user\",\"content\":\"First\"}}}}\n");
    disk.put(FILE, text("other", "/work/a-b"));
    scan(&mut desk, root.clone());
    desk.hears(&mut window);
    assert!(window.views.views().history.as_ref().unwrap().0.is_empty());
    disk.put(FILE, text("one", "/work/a-b"));
    scan(&mut desk, root.clone());
    assert_eq!(row(&mut desk, &mut window).title.as_str(), "First");
    desk.asks(&mut window, rename("Named"));
    assert_eq!(desk.answer(&mut window), Heard::Done);
    disk.put(FILE, text("one", "/work/a/b"));
    disk.put("/accounts/main/sessions/other/one.jsonl", text("one", "/work/a-b"));
    scan(&mut desk, root.clone());
    let old = row(&mut desk, &mut window);
    assert!(old.gone);
    assert_eq!(old.title.as_str(), "Named");
    disk.put(FILE, text("one", "/work/a-b"));
    scan(&mut desk, root);
    let restored = row(&mut desk, &mut window);
    assert!(!restored.gone);
    assert_eq!(restored.title.as_str(), "Named");
}

#[test]
fn claude_opens_only_the_listed_account_and_transcript() {
    use deckhand_protocol::command::agents::AgentAccountRemove;
    let mut hand = Hand::with(Desk::with_adapters());
    let disk = files(&hand.desk);
    disk.put("/home/ada/bin/claude", "");
    disk.mode("/home/ada/bin/claude", 0o755);
    disk.folder("/work/a-b");
    disk.folder("/work/a/b");
    let account = "/home/ada/.claude-work";
    disk.put(format!("{account}/.credentials.json"), "");
    let file = format!("{account}/projects/-work-a-b/one.jsonl");
    let text = "{\"type\":\"user\",\"sessionId\":\"one\",\"cwd\":\"/work/a-b\",\"message\":{\"role\":\"user\",\"content\":\"Build\"}}\n";
    disk.put(&file, text);
    hand.desk.does(harness::looks_anew);
    for job in ["OnDisk {", "Scans(", "Discover(", "ReadChats("] {
        while hand.desk.is_at_work(job) {
            hand.desk.works(job);
        }
    }
    looks(&mut hand.desk);
    assert_eq!(hand.asks(rename("Pinned")), Heard::Done);
    // A second account acquires the same id after the user named the first conversation.
    disk.put("/home/ada/.claude/projects/-work-a-b/one.jsonl", text);
    let roots = hand.desk.model()[Sessions].homes.get(&()).unwrap().clone();
    hand.desk.does(|cx| conversations_in(cx, roots));
    hand.desk.works("Discover(");
    hand.desk.works("ReadChats(");
    looks(&mut hand.desk);
    assert_eq!(hand.asks(resume(None)), Heard::Refused(ErrorCode::NotFound));
    for different in [true, false] {
        let ask = AgentResume { what: Ended::Conversation(EndedConversation { conversation: id(), session: None, account: Some("Work".parse().unwrap()) }), ..resume(None) };
        assert_eq!(hand.asks(ask), Heard::Pending);
        hand.desk.works("LooksIn {");
        if different {
            disk.put(&file, text.replace("a-b", "a/b"));
        } else {
            disk.put(&file, text);
        }
        hand.looked();
        if different {
            assert_eq!(hand.desk.answer(&mut hand.window), finished(Heard::Refused(ErrorCode::Gone)));
            assert!(hand.desk.there.0.borrow().holder.ran.is_empty());
        }
    }
    let child = hand.runs();
    let it = hand.started();
    let ran = hand.desk.there.0.borrow().holder.launch(child);
    assert_eq!(ran.cwd, "/work/a-b");
    assert!(ran.argv.windows(2).any(|pair| pair == ["--resume", &file]));
    assert!(ran.env.contains(&format!("CLAUDE_CONFIG_DIR={account}")));
    assert_eq!(hand.window.views.views().tabs.as_ref().unwrap().0[&it.tab.unwrap()].title.as_str(), "Pinned");
    hand.desk.holder(|h| vec![h.ends(child, Some(0))]);
    assert_eq!(hand.asks(AgentAccountRemove { harness: "claude".parse().unwrap(), account: "Work".parse().unwrap() }), Heard::Done);
    assert_eq!(hand.asks(resume(None)), Heard::Refused(ErrorCode::NotFound));
    assert!(disk.thing(file).is_some());
}

#[test]
fn claude_symlinked_account_discovers_resumes_and_restarts_while_rejecting_linked_transcripts() {
    use deckhand_protocol::{
        activity::Seen,
        agent::{AgentRef, ConversationFact},
        command::agents::{AgentRestart, AgentSet, OneAgent},
        text::HostPath,
    };
    let mut hand = Hand::with(Desk::with_adapters());
    hand.desk.watch(&mut hand.window, &[ViewName::History, ViewName::Tabs]);
    let disk = files(&hand.desk);
    disk.put("/home/ada/bin/claude", "");
    disk.mode("/home/ada/bin/claude", 0o755);
    disk.folder("/work/a-b");
    let real_acct = "/volumes/work/claude";
    let link_acct = "/home/ada/.claude-work";
    disk.put(format!("{real_acct}/.credentials.json"), "");
    disk.link(link_acct, real_acct);
    let real_file = format!("{real_acct}/projects/-work-a-b/one.jsonl");
    let text = "{\"type\":\"user\",\"sessionId\":\"one\",\"cwd\":\"/work/a-b\",\"message\":{\"role\":\"user\",\"content\":\"Linked\"}}\n";
    disk.put(&real_file, text);
    disk.put("/outside/linked.jsonl", text.replace("one", "linked"));
    disk.link(format!("{real_acct}/projects/-work-a-b/linked.jsonl"), "/outside/linked.jsonl");
    hand.desk.does(harness::looks_anew);
    for job in ["OnDisk {", "Scans(", "Discover(", "ReadChats("] {
        while hand.desk.is_at_work(job) {
            hand.desk.works(job);
        }
    }
    looks(&mut hand.desk);
    hand.desk.hears(&mut hand.window);
    let hist = &hand.window.views.views().history.as_ref().unwrap().0;
    assert!(hist.contains_key(&id()), "symlinked account transcript must be discovered");
    assert!(!hist.contains_key(&ConversationId::named("linked").unwrap()), "symlinked transcript inside projects/ must be rejected");
    let ask = AgentResume { what: Ended::Conversation(EndedConversation { conversation: id(), session: None, account: Some("Work".parse().unwrap()) }), ..resume(None) };
    assert_eq!(hand.asks(ask), Heard::Pending);
    hand.looked();
    let child = hand.runs();
    let it = hand.started();
    let ran = hand.desk.there.0.borrow().holder.launch(child);
    assert!(ran.argv.windows(2).any(|pair| pair == ["--resume", &real_file]), "{:?}", ran.argv);
    assert!(ran.env.contains(&format!("CLAUDE_CONFIG_DIR={link_acct}")), "{:?}", ran.env);
    let restart = |agent| AgentRestart { which: AgentSet::One(OneAgent { agent: AgentRef::Agent(agent) }), losing_work: None };
    // Restarting the running tab on the symlinked account also succeeds.
    hand.turn(it.agent, true);
    hand.turn(it.agent, false);
    assert_eq!(hand.asks(restart(it.agent)), Heard::Done);
    hand.looked();
    hand.ends_as_told();
    hand.looked();
    let next = hand.runs();
    let restarted = hand.desk.there.0.borrow().holder.launch(next);
    assert!(restarted.argv.windows(2).any(|pair| pair == ["--resume", &real_file]), "{:?}", restarted.argv);
    // A provisional hook row with a non-canonical path must not block AgentRestart when Code::find verifies the real file.
    let fresh = hand.starts(AgentStart { harness: "claude".parse().unwrap(), account: Some("Work".parse().unwrap()), ..start(None) });
    let fresh_child = hand.child(fresh.agent);
    let fresh_id = harness::started(hand.desk.model(), fresh.agent).unwrap().conversation.clone().unwrap();
    let real_fresh = format!("{real_acct}/projects/-home-ada-chats/{}.jsonl", fresh_id.local);
    let link_fresh = format!("{link_acct}/projects/-home-ada-chats/{}.jsonl", fresh_id.local);
    disk.put(&real_fresh, format!("{{\"type\":\"user\",\"sessionId\":\"{}\",\"cwd\":\"/home/ada/chats\",\"message\":{{\"role\":\"user\",\"content\":\"Fresh\"}}}}\n", fresh_id.local));
    let fact = ConversationFact { conversation: fresh_id, file: Some(HostPath::new(&link_fresh).unwrap()), folder: None, resumed: None, permission_mode: None, position: None };
    hand.desk.does(|cx| drop(activity::saw(cx, fresh.agent, fresh_child, Seen { began: None, conversation: Some(fact), facts: vec![] }).unwrap()));
    hand.turn(fresh.agent, true);
    hand.turn(fresh.agent, false);
    assert_eq!(hand.asks(restart(fresh.agent)), Heard::Done);
    hand.looked();
    hand.ends_as_told();
    hand.looked();
    let restarted_fresh = hand.runs();
    let ran_fresh = hand.desk.there.0.borrow().holder.launch(restarted_fresh);
    assert!(ran_fresh.argv.windows(2).any(|pair| pair == ["--resume", &real_fresh]), "{:?}", ran_fresh.argv);
}

#[test]
fn claude_account_identity_survives_rename_and_name_swap() {
    use deckhand_protocol::{activity::Seen, agent::ConversationFact, command::agents::AgentAccountRename};
    let mut hand = Hand::with(Desk::with_adapters());
    hand.desk.watch(&mut hand.window, &[ViewName::History, ViewName::Tabs, ViewName::Sessions]);
    let disk = files(&hand.desk);
    disk.put("/home/ada/bin/claude", "");
    disk.mode("/home/ada/bin/claude", 0o755);
    disk.folder("/work/a-b");
    let work = "/home/ada/.claude-work";
    let play = "/home/ada/.claude-play";
    disk.put(format!("{work}/.credentials.json"), "");
    disk.put(format!("{play}/.credentials.json"), "");
    let file_one = format!("{work}/projects/-work-a-b/one.jsonl");
    let file_two = format!("{work}/projects/-work-a-b/two.jsonl");
    let file_three = format!("{work}/projects/-work-a-b/three.jsonl");
    let msg = |id: &str, text: &str| format!("{{\"type\":\"user\",\"sessionId\":\"{id}\",\"cwd\":\"/work/a-b\",\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}\n");
    disk.put(&file_one, msg("one", "First"));
    disk.put(&file_two, msg("two", "Second"));
    disk.put(&file_three, msg("three", "Third"));
    hand.desk.does(harness::looks_anew);
    let drain = |hand: &mut Hand| {
        for job in ["OnDisk {", "Scans(", "Discover(", "ReadChats("] {
            while hand.desk.is_at_work(job) {
                hand.desk.works(job);
            }
        }
        looks(&mut hand.desk);
    };
    drain(&mut hand);
    let rename_acct = |hand: &mut Hand, from: &str, to: &str| {
        assert_eq!(hand.asks(AgentAccountRename { harness: "claude".parse().unwrap(), account: from.parse().unwrap(), label: to.parse().unwrap() }), Heard::Done);
    };
    let resume_acct =
        |cid: ConversationId, acct: &str| AgentResume { what: Ended::Conversation(EndedConversation { conversation: cid, session: None, account: Some(acct.parse().unwrap()) }), ..resume(None) };

    // Scenario 2: rename Work -> Client and Play -> Work; resume from history BEFORE async rescan completes.
    rename_acct(&mut hand, "Work", "Client");
    rename_acct(&mut hand, "Play", "Work");
    assert_eq!(row(&mut hand.desk, &mut hand.window).account.as_ref().map(|it| it.as_str()), Some("Client"));
    assert_eq!(hand.asks(resume_acct(id(), "Work")), Heard::Refused(ErrorCode::NotFound));
    assert_eq!(hand.asks(resume_acct(id(), "Client")), Heard::Pending);
    // Complete both LooksIn and Looks while chat.account still caches stale "Work".
    hand.looked();
    let child = hand.runs();
    let it = hand.started();
    let ran = hand.desk.there.0.borrow().holder.launch(child);
    assert!(ran.env.contains(&format!("CLAUDE_CONFIG_DIR={work}")), "{:?}", ran.env);
    // Also exercise OpensChat::go_on when the async rescan finishes while LooksIn is in flight.
    let three = ConversationId::named("three").unwrap();
    assert_eq!(hand.asks(resume_acct(three, "Client")), Heard::Pending);
    for job in ["Discover(", "ReadChats("] {
        while hand.desk.is_at_work(job) {
            hand.desk.works(job);
        }
    }
    hand.looked();
    let three_child = hand.runs();
    let _ = hand.started();
    assert!(hand.desk.there.0.borrow().holder.launch(three_child).env.contains(&format!("CLAUDE_CONFIG_DIR={work}")));
    looks(&mut hand.desk);

    // Scenario 1: exited tab after rename + name swap (Client -> Alpha, Work -> Client).
    rename_acct(&mut hand, "Client", "Alpha");
    rename_acct(&mut hand, "Work", "Client");
    hand.desk.holder(|h| vec![h.ends(child, Some(0))]);
    assert_eq!(hand.asks(resume_acct(id(), "Client")), Heard::Refused(ErrorCode::NotFound));
    assert_eq!(hand.asks(resume_acct(id(), "Alpha")), Heard::Pending);
    hand.looked();
    let resumed_child = hand.runs();
    let resumed = hand.started();
    assert_eq!(resumed.agent, it.agent);
    let ran = hand.desk.there.0.borrow().holder.launch(resumed_child);
    assert!(ran.env.contains(&format!("CLAUDE_CONFIG_DIR={work}")), "{:?}", ran.env);

    // Scenario 3: live hook updates and remembered choices after rename + rescan.
    drain(&mut hand);
    let live = hand.starts(AgentStart {
        harness: "claude".parse().unwrap(),
        account: Some("Alpha".parse().unwrap()),
        model: Some(Line::cleaned("opus")),
        flags: Some(vec!["--verbose".into()]),
        ..start(None)
    });
    let live_child = hand.child(live.agent);
    let live_id = harness::started(hand.desk.model(), live.agent).unwrap().conversation.clone().unwrap();
    disk.put(
        format!("{work}/projects/-home-ada-chats/{}.jsonl", live_id.local),
        format!("{{\"type\":\"user\",\"sessionId\":\"{}\",\"cwd\":\"/home/ada/chats\",\"message\":{{\"role\":\"user\",\"content\":\"Live\"}}}}\n", live_id.local),
    );
    rename_acct(&mut hand, "Alpha", "Beta");
    drain(&mut hand);
    let remembered = hand.desk.model()[Sessions].chats.get(&live_id).and_then(|c| c.chosen.as_ref()).expect("remembered choices must survive rename");
    assert_eq!(remembered.model.as_ref().map(|it| it.as_str()), Some("opus"));
    assert_eq!(remembered.flags, ["--verbose"]);
    hand.desk.hears(&mut hand.window);
    assert_eq!(hand.window.views.views().sessions.as_ref().unwrap().0[&live.session.unwrap()].on_disk, Some(true));
    // A live hook switching to `two` after rename must match by folder and sync the tab title.
    let two = ConversationId::named("two").unwrap();
    let fact = ConversationFact { conversation: two, file: None, folder: None, resumed: Some(true), permission_mode: None, position: None };
    hand.desk.later(std::time::Duration::from_millis(5));
    hand.desk.does(|cx| drop(activity::saw(cx, live.agent, live_child, Seen { began: None, conversation: Some(fact), facts: vec![] }).unwrap()));
    hand.desk.hears(&mut hand.window);
    assert_eq!(hand.window.views.views().tabs.as_ref().unwrap().0[&live.tab.unwrap()].title.as_str(), "Second");
}
