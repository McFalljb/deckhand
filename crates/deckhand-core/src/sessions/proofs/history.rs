//! A reader can switch projects while discovery waits. Only a fresh reading may publish files; a rename is independent of both.
use super::agents::{Hand, start};
use super::*;
use crate::{
    engine::{Handle, testing::for_script},
    model::place::Place,
    workspace::testing::{files, looks, projects},
};
use deckhand_files::transcript::Harness;
use deckhand_protocol::{
    authority::Is,
    command::{
        agents::{AgentPlace, AgentResume, AgentStart, AsSession, Ended, EndedConversation},
        desk::{ConversationInfo, ConversationRename, PinConversation, Pinnable, ProjectSelect, SessionPin},
    },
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
    scan(&mut desk, root("pi"));
    desk.there.0.borrow_mut().seen = Some(Seen::default());
    scan(&mut desk, root("pi"));
    let seen = desk.there.0.borrow_mut().seen.take().unwrap();
    assert!(!seen.saw.iter().any(|it| matches!(it,Saw::Commit{changes,..} if changes.iter().any(|ch|ch.table=="sessions_history"))));
}
