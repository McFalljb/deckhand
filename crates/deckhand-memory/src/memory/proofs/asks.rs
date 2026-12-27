//! Whoever asks for something hears of what they may see and of nothing else: on each way there is to ask, while the index is built and
//! after it was thrown away, and also if that changes while a worker looks.

use deckhand_protocol::{
    command::{
        CommandArgs,
        desk::{ConversationSearch, ConversationSearchReply},
        library::{Cell, MemoryExport, MemoryForgetBlock, MemoryHit, MemoryKind, MemoryNote, MemoryOpen, MemoryOpenReply, MemoryRebuild, MemorySearch, MemorySearchReply, MemorySql, SqlReply},
    },
    id::SkillId,
    memory::{BlockRef, EntryRef, MemoryRef, NoteRev, Turns},
    message::{CoreMessage, Finally, Finished, ResultMessage, Said as Told},
    number::{Count, Positive},
    text::Line,
};

use super::{
    notes::{told, *},
    timelines::{brought, forget_entry, log_in, looked_through, site},
    *,
};
use crate::{engine::testing::a_machine, ledger::testing::rests, limits::PAGE_BYTES_MAX, memory::index::chats_are_in};

// ---- what they ask

pub fn search(words: &str) -> MemorySearch {
    MemorySearch {
        words: Some(words).filter(|it| !it.is_empty()).map(|it| it.parse().unwrap()),
        only: None,
        project: None,
        since: None,
        harness: None,
        model: None,
        errors: None,
        after: None,
        limit: Positive::new(50),
    }
}
fn open(what: &MemoryRef) -> MemoryOpen {
    MemoryOpen { what: what.clone(), tools: None, after: None }
}
fn with_tools(what: &MemoryRef) -> MemoryOpen {
    MemoryOpen { tools: Some(true), ..open(what) }
}
pub(super) fn sql(query: &str) -> MemorySql {
    MemorySql { query: Some(query.parse().unwrap()), conversation: None, limit: Positive::new(1000) }
}
fn typed(words: &str, project: Option<ProjectId>) -> ConversationSearch {
    ConversationSearch { query: Line::cleaned(words), serial: Count::from(7u32), project }
}
fn chat(name: &str) -> MemoryRef {
    MemoryRef::Chat(conversation(name), None)
}
fn turns(name: &str, first: u32, last: u32) -> MemoryRef {
    MemoryRef::Chat(conversation(name), Turns::new(first, last))
}
/// All pages of a search.
fn all_hits(desk: &mut Desk, who: &mut Someone, search: MemorySearch) -> Result<Vec<MemoryHit>, Refusal> {
    let (mut hits, mut after) = (vec![], None);
    loop {
        let reply = does(desk, who, MemorySearch { after: after.take(), ..search.clone() })?;
        hits.extend(reply.hits);
        let Some(rest) = reply.after else { return Ok(hits) };
        after = Some(rest);
    }
}
fn column_of(desk: &mut Desk, who: &mut Someone, query: &str) -> Vec<String> {
    column(&does(desk, who, sql(query)).unwrap())
}
/// The texts in the first column.
fn column(reply: &SqlReply) -> Vec<String> {
    let text = |cell: &Cell| match cell {
        Cell::Text(text) => text.clone(),
        Cell::Number(n) => n.to_string(),
        Cell::Nothing(()) => String::new(),
    };
    reply.rows.iter().map(|row| text(&row[0])).collect()
}

// ---- the chats that there are

const DAY: i64 = 86_400_000;
/// (as in 2026: a chat has to have been some time ago)
fn a_desk() -> (Desk, Someone) {
    let (desk, window) = super::a_desk();
    desk.there.0.borrow_mut().wall = 1_796_119_200_000;
    (desk, window)
}
fn now(desk: &Desk) -> i64 {
    let there = desk.there.0.borrow();
    there.now as i64 + there.wall
}
/// A line of a chat: what somebody said, or a call that failed or didn't, and what came of it.
#[derive(Clone)]
pub enum Part {
    User(String),
    Agent(String),
    Call { command: String, output: String, failed: bool },
}
use Part::{Agent as Answer, Call as Ran, User as Asks};
fn asks_for(text: &str) -> Part {
    Asks(text.into())
}
fn answers(text: &str) -> Part {
    Answer(text.into())
}
fn ran(command: &str, output: &str, failed: bool) -> Part {
    Ran { command: command.into(), output: output.into(), failed }
}
/// The file of a chat, as its harness writes it, that was over at this time. `cwd`: none, and nobody can say whose it is.
struct ChatFile<'a> {
    harness: Harness,
    name: &'a str,
    cwd: Option<&'a str>,
    model: &'a str,
    at: i64,
    lines: Vec<Part>,
}
impl ChatFile<'_> {
    fn text(&self) -> String {
        let (harness, model, at) = (self.harness, self.model, self.at);
        let mut all: Vec<Value> = match harness {
            Harness::Codex => vec![json!({"type": "session_meta", "timestamp": iso(at), "payload": {"id": self.name, "cwd": self.cwd, "model": model, "source": "cli"}})],
            Harness::Pi => vec![json!({"type": "session", "id": self.name, "cwd": self.cwd, "timestamp": iso(at)})],
            Harness::Copilot => vec![json!({"type": "session.start", "timestamp": iso(at), "data": {"sessionId": self.name}})],
            _ => vec![],
        };
        for (n, line) in self.lines.iter().enumerate() {
            let id = n.to_string();
            let said = |by_user: bool, text: &str| match harness {
                Harness::Codex => {
                    json!({"type": "response_item", "payload": {"type": "message", "role": if by_user { "user" } else { "assistant" }, "content": [{"type": "input_text", "text": text}]}})
                }
                Harness::Pi => json!({"type": "message", "message": {"role": if by_user { "user" } else { "assistant" }, "model": model, "content": text}}),
                Harness::Copilot => json!({"type": if by_user { "user.message" } else { "assistant.message" }, "data": {"content": text}}),
                _ => json!({"type": if by_user { "user" } else { "assistant" }, "cwd": self.cwd, "message": {"role": if by_user { "user" } else { "assistant" }, "model": model, "content": text}}),
            };
            all.extend(match line {
                Asks(text) => vec![said(true, text)],
                Answer(text) => vec![said(false, text)],
                Ran { command, output, failed } => {
                    let input = json!({"command": command});
                    match harness {
                        Harness::Codex => vec![
                            json!({"type": "response_item", "payload": {"type": "function_call", "call_id": id, "name": "shell_command", "arguments": input.to_string()}}),
                            json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": id, "output": json!({"exit_code": i32::from(*failed), "stderr": output}).to_string()}}),
                        ],
                        Harness::Pi => vec![
                            json!({"type": "message", "message": {"role": "assistant", "model": model, "content": [{"type": "toolCall", "id": id, "name": "bash", "arguments": input}]}}),
                            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id, "toolName": "bash", "isError": failed, "content": [{"type": "text", "text": output}]}}),
                        ],
                        Harness::Copilot => vec![
                            json!({"type": "tool.execution_start", "data": {"toolCallId": id, "toolName": "bash", "arguments": input}}),
                            json!({"type": "tool.execution_complete", "data": {"toolCallId": id, "success": !failed, "result": {"content": output}}}),
                        ],
                        _ => vec![
                            json!({"type": "assistant", "cwd": self.cwd, "message": {"role": "assistant", "model": model, "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": input}]}}),
                            json!({"type": "user", "cwd": self.cwd, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "is_error": failed, "content": output}]}}),
                        ],
                    }
                }
            });
        }
        all.iter_mut().for_each(|line| line["timestamp"] = json!(iso(at)));
        all.iter().map(|line| format!("{line}\n")).collect()
    }
    fn is_written(&self, disk: &Disk, folder: Option<&str>) {
        let (folder, name) = (folder.unwrap_or("/copilot"), self.name);
        let path = match self.harness {
            Harness::Codex => format!("{folder}/sessions/2026/12/01/rollout-2026-12-01T10-00-00-{name}.jsonl"),
            Harness::Pi => format!("/pi/sessions/--w--/2026-12-01T10_{name}.jsonl"),
            Harness::Copilot => {
                if let Some(cwd) = self.cwd {
                    disk.put(format!("{folder}/session-state/{name}/workspace.yaml"), format!("id: {name}\ncwd: {cwd}\n"));
                }
                format!("{folder}/session-state/{name}/events.jsonl")
            }
            _ => format!("{folder}/projects/one/{name}.jsonl"),
        };
        disk.put(path, self.text());
    }
}
/// `2026-12-01T10:00:00Z`, of milliseconds.
fn iso(ms: i64) -> String {
    let of_day = ms.rem_euclid(DAY) / 1000;
    format!("{}T{:02}:{:02}:{:02}Z", crate::memory::export::day(ms), of_day / 3600, of_day / 60 % 60, of_day % 60)
}
/// Where all of them are is known, and all are read.
fn builds(desk: &mut Desk) {
    let mut steps = 0;
    while desk.is_at_work("Build") {
        desk.works("Build");
        steps += 1;
        assert!(steps < 5_000, "it ends");
    }
}
fn knows_the_accounts(cx: &mut Cx<'_>) {
    let place_of = |it: &SignIn| {
        let harness = Harness::named(it.harness.as_str()).unwrap();
        let folder = it.folder.clone().map_or_else(|| if harness == Harness::Pi { "/pi".into() } else { "/copilot".into() }, String::from);
        place(&format!("{folder}/{}", if harness == Harness::Pi { "sessions" } else { harness.chats_in() }))
    };
    let all: Vec<_> = sign_ins().into_iter().map(|(_, it)| (it.clone(), place_of(&it))).collect();
    chats_are_in(cx, all);
}
/// These are there, and are read.
fn has_chats(desk: &mut Desk, all: &[(ChatFile<'_>, Option<&str>)]) {
    let disk = files(desk);
    for (_, it) in sign_ins() {
        if let Some(folder) = it.folder {
            disk.folder(format!("{}/{}", String::from(folder), if it.harness.as_str() == "codex" { "sessions" } else { "projects/one" }));
        }
    }
    ["/pi/sessions/--w--", "/copilot/session-state"].iter().for_each(|folder| disk.folder(folder));
    all.iter().for_each(|(chat, folder)| chat.is_written(&disk, *folder));
    desk.does(knows_the_accounts);
    builds(desk);
}
/// One of the user's own with an agent in the site, with the account that they have chosen, a day ago.
fn a_chat<'a>(desk: &Desk, name: &'a str, lines: Vec<Part>) -> (ChatFile<'a>, Option<&'a str>) {
    (ChatFile { harness: Harness::Claude, name, cwd: Some("/w/mono/site"), model: "claude-opus-5", at: now(desk) - DAY, lines }, Some("/acc/chosen"))
}

// ---- every way to ask, for everybody and everything

/// One of each kind, of each owner and with each sign-in, as `things`: its name says whose it is. `word`: it is nowhere else.
struct It {
    name: String,
    word: String,
    open: MemoryRef,
}
/// A chat has two: what was said, and what a tool answered. Whose a chat is follows from its folder: so it is a project's, or nobody's.
const OF_CHATS: [(&str, Option<&str>); 6] = [
    ("its project", Some("/w/mono/site")),
    ("the whole repository", Some("/w/mono")),
    ("a linked one", Some("/w/mono/shop")),
    ("one linked to that", Some("/srv/api")),
    ("another project", Some("/srv/other")),
    ("nobody", None),
];
struct Library {
    all: Vec<It>,
    skills: Vec<db::Own>,
}
impl Library {
    fn new(desk: &mut Desk) -> Self {
        let mut all: Vec<It> = vec![];
        let mut chats = vec![];
        let at = now(desk) - DAY;
        let harness = |it: &SignIn| Harness::named(it.harness.as_str()).unwrap();
        for (n, (owner, cwd)) in OF_CHATS.iter().enumerate() {
            for (m, (with, sign_in)) in sign_ins().into_iter().enumerate() {
                let (name, said, called) = (format!("c{n}x{m}"), format!("said{n}x{m}q"), format!("ran{n}x{m}q"));
                chats.push((name.clone(), harness(&sign_in), *cwd, sign_in.folder.map(String::from), [&said, &called].map(String::clone)));
                for (what, word) in [("speech", said), ("call", called)] {
                    all.push(It { name: format!("{what} with {with}: {owner}"), word, open: chat(&name) });
                }
            }
        }
        for (name, folder) in [("own chat", "/acc/own"), ("another account's chat with its id", "/acc/chosen")] {
            let key = folder.replace('/', "");
            chats.push(("mine".into(), Harness::Claude, None, Some(folder.into()), [format!("said{key}"), format!("ran{key}")]));
            all.push(It { name: format!("speech in {name}"), word: format!("said{key}"), open: chat("mine") });
            all.push(It { name: format!("call in {name}"), word: format!("ran{key}"), open: chat("mine") });
        }
        let files = chats.iter().map(|(name, harness, cwd, folder, [said, called])| {
            let lines = vec![Asks(format!("marker {said}")), ran(&format!("./check {called}"), "Error: marker", true)];
            (ChatFile { harness: *harness, name, cwd: *cwd, model: "claude-opus-5", at, lines }, folder.as_deref())
        });
        has_chats(desk, &files.collect::<Vec<_>>());

        let mut skills = vec![];
        for (n, (owner, is)) in owners().into_iter().enumerate() {
            for (kind, locked) in [("note", false), ("locked note", true)] {
                let word = format!("{}{n}q", if locked { "locked" } else { "free" });
                let note = plants(desk, &format!("note_{word}"), Note { locked, ..a_note(is.clone(), &format!("marker {word}")) });
                all.push(It { name: format!("{kind}: {owner}"), word, open: MemoryRef::Note(note.note, None) });
            }
            let word = format!("skilled{n}q");
            let id: SkillId = word.parse().unwrap();
            skills.push(db::Own { id: word.clone(), version: "1".into(), owner: index::in_index(&is), title: format!("Title {n}"), text: format!("marker {word}"), at: 10, note: None });
            all.push(It { name: format!("skill: {owner}"), word, open: MemoryRef::Skill(id) });
        }
        for (n, (owner, whose)) in timelines().into_iter().enumerate() {
            let (id, word) = (format!("tl_a{n}"), format!("entered{n}q"));
            brought(desk, &id, whose, &[format!("marker {word}"), "marker".into()]).unwrap();
            let hits = MemoryRef::Entry(EntryRef { timeline: id.parse().unwrap(), number: 0, rev: NoteRev([0; 4]) });
            all.push(It { name: format!("timeline: {owner}"), word, open: hits });
        }
        let it = Self { all, skills };
        it.has_skills(desk);
        it
    }
    /// Nobody brings them so far, so they are put into the index as whoever does would.
    fn has_skills(&self, desk: &Desk) {
        desk.there.0.borrow_mut().index.as_mut().expect("it was built").takes_own("skills", &self.skills).unwrap();
    }
    fn seen_by(&self, may: &May) -> BTreeSet<&str> {
        self.all.iter().filter(|it| if let Some(owner) = it.name.strip_prefix("timeline: ") { has(may.timelines, owner) } else { may.says(Act::See, &it.name) }).map(|it| &*it.name).collect()
    }
    /// Those whose word is in these.
    fn in_texts(&self, texts: &[String]) -> BTreeSet<&str> {
        self.all.iter().filter(|it| texts.iter().any(|text| text.split(|c: char| !c.is_alphanumeric()).any(|word| word == it.word))).map(|it| &*it.name).collect()
    }
}
/// The window answers local questions, but a visiting agent cannot obtain a confirmation over the link.
fn comes(desk: &mut Desk, case: &Case) -> Option<(Someone, May)> {
    let caller = case.begins(desk);
    let may = if matches!(&caller, Caller::Agent { agent, .. } if agent.machine.is_some()) { case.unasked } else { case.asked };
    let who = match &caller {
        Caller::UserHere {} => desk.window(),
        Caller::UserInBrowser { .. } => desk.browser(),
        Caller::UserElsewhere { .. } => desk.pairs(a_machine()).unwrap(),
        Caller::Agent { .. } | Caller::Script {} => desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() }),
        Caller::Plugin { .. } => desk.plugin("keel", if case.name == "a plugin that reads" { &[PluginCapability::ReadState] } else { &[PluginCapability::SendText] }),
        _ => return None,
    };
    Some((who, may))
}
fn asks_with_a_yes<C: CommandArgs + Into<Command>>(desk: &mut Desk, window: &mut Someone, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.asks(who, command);
    rests(desk);
    if desk.question(window).is_some() {
        says(desk, window, true);
    }
    told::<C>(desk, who).expect("it is answered")
}

/// Every cell of the plan's table, and every way there is to ask: with a restart, and with an index that is thrown away and built anew. **While that
/// is so there can be less, and never more.**
fn every_way(which: usize) {
    let mut may_query = BTreeSet::new();
    for case in cases().into_iter().skip(which).step_by(PARTS) {
        let (mut desk, window) = a_desk();
        drop(window);
        let library = Library::new(&mut desk);
        for when in ["at first", "after a restart", "built anew"] {
            let mut window = desk.window();
            match when {
                "after a restart" => {
                    desk.restart(Ends::Killed);
                    desk.does(tells);
                    desk.does(knows_the_accounts);
                    builds(&mut desk);
                    window = desk.window();
                }
                "built anew" => _ = does_at_once(&mut desk, &mut window, MemoryRebuild { from_scratch: Some(true) }),
                _ => {}
            }
            let Some((mut who, may)) = comes(&mut desk, &case) else { break };
            let should = library.seen_by(&may);
            let name = format!("{when}, {}", case.name);
            if when == "built anew" {
                for _ in 0..4 {
                    for _ in 0..12 {
                        if desk.is_at_work("Build") {
                            desk.works("Build");
                        }
                    }
                    if !case.name.contains("asks first") {
                        let hits = meanwhile(&mut desk, &mut who, search("marker")).map(|reply| reply.hits).unwrap_or_default();
                        let texts: Vec<_> = hits.into_iter().map(|hit| hit.snippet).collect();
                        assert!(library.in_texts(&texts).is_subset(&should), "{name}: {texts:?}");
                    }
                }
                builds(&mut desk);
                library.has_skills(&desk);
            }

            // each word by itself, as it says which are nowhere
            let mut found = BTreeSet::new();
            for some in library.all.chunks(40) {
                let words = some.iter().map(|it| &*it.word).collect::<Vec<_>>().join(" ");
                match asks_with_a_yes(&mut desk, &mut window, &mut who, search(&words)) {
                    Ok(reply) => {
                        let nowhere = reply.nowhere.unwrap_or_default();
                        found.extend(some.iter().filter(|it| !nowhere.iter().any(|word| word.as_str() == it.word)).map(|it| &*it.name));
                        let texts: Vec<_> = reply.hits.into_iter().map(|hit| hit.snippet).collect();
                        assert!(library.in_texts(&texts).is_subset(&should), "{name}: {texts:?}");
                    }
                    Err(why) => assert!(should.is_empty(), "{name}: {why}"),
                }
            }
            assert_eq!(found, should, "{name}: words");
            // what is said in no word that they know; each kind of it, with words and without
            let is_same = |hit: &MemoryRef, it: &MemoryRef| match (hit, it) {
                (MemoryRef::Chat(hit, _), MemoryRef::Chat(it, _)) => hit == it,
                (MemoryRef::Note(hit, _), MemoryRef::Note(it, _)) => hit == it,
                (MemoryRef::Entry(hit), MemoryRef::Entry(it)) => (&hit.timeline, hit.number) == (&it.timeline, it.number),
                _ => hit == it,
            };
            for (only, words) in
                [None, Some(MemoryKind::Notes), Some(MemoryKind::Skills), Some(MemoryKind::Timelines), Some(MemoryKind::Chats)].into_iter().flat_map(|only| [(only, "marker"), (only, "")])
            {
                let desk = &mut desk;
                let is_of = |it: &&It| match (only, &it.open) {
                    (None, open) => !words.is_empty() || matches!(open, MemoryRef::Chat(..)),
                    (Some(kind), open) => {
                        kind == match open {
                            MemoryRef::Note(..) => MemoryKind::Notes,
                            MemoryRef::Skill(_) => MemoryKind::Skills,
                            MemoryRef::Entry(_) => MemoryKind::Timelines,
                            MemoryRef::Chat(..) => MemoryKind::Chats,
                        }
                    }
                };
                let (mut hits, mut after) = (vec![], None);
                loop {
                    let asked = MemorySearch { only, after: after.take(), ..search(words) };
                    let Ok(reply) = asks_with_a_yes(desk, &mut window, &mut who, asked) else { break };
                    // (what they may not see takes no place)
                    assert!(reply.after.is_none() || reply.hits.len() == 50, "{name}: {} hits of 50", reply.hits.len());
                    hits.extend(reply.hits.into_iter().map(|hit| hit.open));
                    after = reply.after;
                    if after.is_none() {
                        break;
                    }
                }
                // (each has a second entry, which says nothing of its own)
                hits.retain(|hit| !matches!(hit, MemoryRef::Entry(EntryRef { number: 1, .. })));
                let theirs: Vec<_> = library.all.iter().filter(is_of).filter(|it| should.contains(&*it.name)).collect();
                assert!(theirs.iter().all(|it| hits.iter().any(|hit| is_same(hit, &it.open))), "{name}: {only:?} “{words}” lacks something of {:?}: {hits:?}", should);
                assert!(hits.iter().all(|hit| theirs.iter().any(|it| is_same(hit, &it.open))), "{name}: {only:?} “{words}” has more than {:?}: {hits:?}", should);
            }

            // by its name alone, whether a search has found it or not
            for it in library.all.iter().filter(|_| when == "at first") {
                let command = if it.name.starts_with("call") { with_tools(&it.open) } else { open(&it.open) };
                let command = if let MemoryRef::Chat(chat, _) = &it.open { MemoryOpen { what: MemoryRef::Chat(chat.clone(), Turns::new(1, 9)), ..command } } else { command };
                let text = asks_with_a_yes(&mut desk, &mut window, &mut who, command).map(|reply| reply.text);
                let opened = text.as_ref().is_ok_and(|text| text.contains(&it.word));
                // (two accounts have this chat, and one of them is opened)
                if it.name.contains(" in ") {
                    assert!(library.in_texts(&[text.unwrap_or_default()]).is_subset(&should), "{name}: {}", it.name);
                } else {
                    assert!(opened == should.contains(&*it.name) && opened == text.is_ok(), "{name}: {}: {text:?}", it.name);
                }
            }

            let query = "SELECT body FROM events UNION ALL SELECT text FROM notes UNION ALL SELECT text FROM timeline_entries";
            if let Ok(reply) = asks_with_a_yes(&mut desk, &mut window, &mut who, sql(query)) {
                let no_skills: BTreeSet<_> = should.iter().filter(|name| !name.starts_with("skill")).copied().collect();
                assert_eq!((library.in_texts(&column(&reply)), reply.truncated, reply.chats_left_out), (no_skills, false, false), "{name}: a query");
                may_query.insert(case.name);
            }
            desk.does(|cx| workspace::holds(cx, [(workspace::Held::Chats, place("/w/mono/site"))]));
            if let Ok(reply) = asks_with_a_yes(&mut desk, &mut window, &mut who, typed("marker", Some(project(SITE)))) {
                assert!(["the user here", "a browser", "the user of another machine"].contains(&case.name), "{name}");
                let hits: BTreeSet<_> = reply.hits.into_iter().collect();
                let theirs = library.all.iter().filter(|it| it.name.starts_with("speech") && it.name.ends_with(": its project") && should.contains(&*it.name));
                assert_eq!(hits, theirs.map(|it| if let MemoryRef::Chat(chat, _) = &it.open { chat.clone() } else { panic!("a chat") }).collect(), "{name}: old chats");
            }
            desk.does(|cx| workspace::holds(cx, []));
        }
    }
    let all: BTreeSet<_> = cases().into_iter().skip(which).step_by(PARTS).map(|case| case.name).collect();
    let should = ["the user here", "a browser", "the user of another machine", "Atlas", "Atlas on Strict", "Atlas that asks first", "Atlas of another machine"];
    assert_eq!(may_query, should.into_iter().filter(|name| all.contains(name)).collect(), "who may ask with a query");
}
/// (together they take longer than a test may)
const PARTS: usize = 20;
macro_rules! every_way {
    ($($name:ident $which:literal)*) => {
        $(#[test]
        fn $name() {
            every_way($which);
        })*
        #[test]
        fn each_part_is_there() {
            assert_eq!([$($which),*], std::array::from_fn::<usize, PARTS, _>(|n| n));
        }
    };
}
every_way! {
    every_way_finds_what_the_plan_says_0 0
    every_way_finds_what_the_plan_says_1 1
    every_way_finds_what_the_plan_says_2 2
    every_way_finds_what_the_plan_says_3 3
    every_way_finds_what_the_plan_says_4 4
    every_way_finds_what_the_plan_says_5 5
    every_way_finds_what_the_plan_says_6 6
    every_way_finds_what_the_plan_says_7 7
    every_way_finds_what_the_plan_says_8 8
    every_way_finds_what_the_plan_says_9 9
    every_way_finds_what_the_plan_says_10 10
    every_way_finds_what_the_plan_says_11 11
    every_way_finds_what_the_plan_says_12 12
    every_way_finds_what_the_plan_says_13 13
    every_way_finds_what_the_plan_says_14 14
    every_way_finds_what_the_plan_says_15 15
    every_way_finds_what_the_plan_says_16 16
    every_way_finds_what_the_plan_says_17 17
    every_way_finds_what_the_plan_says_18 18
    every_way_finds_what_the_plan_says_19 19
}

// ---- what changes while somebody is told

/// What is asked for is told in this very unit, and no worker is waited for.
fn does_at_once<C: CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.asks(who, command);
    told::<C>(desk, who).expect("it is answered at once")
}
/// The next job, and one that builds only if there is no other. Whether there was one.
fn one_job(desk: &mut Desk) -> bool {
    let slot = {
        let there = desk.there.0.borrow();
        let builds = |(_, job): &(_, &_)| format!("{job:?}").contains("Build");
        there.jobs.iter().min_by_key(builds).map(|(slot, _)| *slot)
    };
    slot.map(|slot| desk.works_in(slot, false)).is_some()
}
/// The same as `does`, with no more of the index built than what stands before it.
fn meanwhile<C: CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.asks(who, command);
    loop {
        if let Some(answer) = told::<C>(desk, who) {
            return answer;
        }
        assert!(one_job(desk), "it is answered");
    }
}
const CANARY: &str = "canaryq";
/// A world with something in the shop, which is linked to the site, and something in the site itself.
fn a_shop() -> (Desk, Someone, Someone) {
    let (mut desk, mut window) = a_desk();
    let agent = an_agent_there(&mut desk);
    let mut its = a_chat(&desk, "shopchat", vec![Asks(format!("marker {CANARY} in a chat"))]);
    its.0.cwd = Some("/w/mono/shop");
    let mut own = a_chat(&desk, "sitechat", vec![Asks("marker of the site".into())]);
    (its.1, own.1) = (Some("/acc/own"), Some("/acc/own"));
    has_chats(&mut desk, &[its, own]);
    for (at, text) in [(SHOP, format!("marker {CANARY} in a note")), (SITE, "marker of a note".into())] {
        does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(at)), ..new(&text) }).unwrap();
        does(&mut desk, &mut window, log_in(at, &text.replace("note", "timeline"))).unwrap();
    }
    (desk, window, agent)
}
fn the_entry(desk: &mut Desk, window: &mut Someone) -> EntryRef {
    let hit = does(desk, window, MemorySearch { only: Some(MemoryKind::Timelines), ..search(CANARY) }).unwrap().hits.remove(0);
    if let MemoryRef::Entry(entry) = hit.open { entry } else { panic!("{hit:?}") }
}
/// Something of what they see goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Goes {
    Link,
    Note,
    Entry,
    /// Chats are kept for no more than an hour from now on. (A day is the least that can be said, and the clock goes on for the rest.)
    Days,
    Reach,
    Account,
}
/// (The user does that at the window, and none of it waits for a worker.)
fn goes(desk: &mut Desk, window: &mut Someone, what: Goes, entry: &EntryRef) {
    match what {
        Goes::Link => assert_eq!(links(desk, window, SITE, SHOP, false), Done),
        Goes::Note => {
            let note = named(desk, &format!("marker {CANARY} in a note"));
            desk.asks(window, forget(note));
        }
        Goes::Entry => _ = desk.asks(window, forget_entry(entry)),
        Goes::Days => {
            desk.asks(window, MemorySetRetention { days: 1 });
        }
        Goes::Reach => {
            let change = PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::SameProject });
            desk.does(|cx| drop(PolicySet { change, place: which::Place::Default(which::Yes) }.run(cx).unwrap()));
        }
        Goes::Account => desk.does(|cx| works_as(cx, me(), Some(RunsAs { sign_in: sign_in("claude", Some("/acc/chosen")), conversation: None }))),
    }
}
/// **Whatever goes, and before whichever step of whoever looks: they are told just what they would be told if they had asked after that.** And so no
/// row, no count and no word says that there was more.
#[test]
fn whatever_goes_while_somebody_looks_they_hear_as_if_they_asked_after_it() {
    type Asks = fn(&EntryRef) -> Command;
    let asks: [(&str, Asks); 6] = [
        ("words", |_| search(&format!("{CANARY} marker")).into()),
        ("notes", |_| MemorySearch { only: Some(MemoryKind::Notes), ..search("") }.into()),
        ("chats", |_| search("").into()),
        ("entry", |entry| open(&MemoryRef::Entry(entry.clone())).into()),
        ("chat", |_| open(&turns("shopchat", 1, 3)).into()),
        ("filter", |_| MemorySearch { project: Some(project(SHOP)), limit: Positive::new(1), ..search("marker") }.into()),
    ];
    let hears = |desk: &mut Desk, who: &mut Someone| {
        let mut heard = desk.hears(who).into_iter().filter_map(|it| match it {
            CoreMessage::Result(ResultMessage { result: Told::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
            _ => None,
        });
        heard.next_back()
    };
    let answer = |desk: &mut Desk, who: &mut Someone| {
        while one_job(desk) {}
        hears(desk, who).unwrap_or_else(|| panic!("they are told: {:?}", desk.there.0.borrow().jobs))
    };
    let mut was_seen = BTreeMap::new();
    for what in [Goes::Link, Goes::Note, Goes::Entry, Goes::Days, Goes::Reach, Goes::Account] {
        for (name, command) in &asks {
            for before in 0.. {
                let (mut desk, mut window, mut agent) = a_shop();
                let entry = the_entry(&mut desk, &mut window);
                desk.hears(&mut agent);
                desk.asks(&mut agent, command(&entry));
                (0..before).for_each(|_| _ = one_job(&mut desk));
                if hears(&mut desk, &mut agent).is_some() {
                    break;
                }
                goes(&mut desk, &mut window, what, &entry);
                let during = answer(&mut desk, &mut agent);
                let and_after = {
                    desk.asks(&mut agent, command(&entry));
                    answer(&mut desk, &mut agent)
                };
                assert_eq!(format!("{during:?}"), format!("{and_after:?}"), "{what:?} goes before step {before} of {name}");
                *was_seen.entry(*name).or_insert(0) += 1;
            }
        }
    }
    // (an entry is told at once, and each of the others has a worker at least)
    assert_eq!(was_seen.keys().copied().collect::<Vec<_>>(), ["chat", "chats", "filter", "notes", "words"], "{was_seen:?}");
    assert!(was_seen["chat"] >= 12, "it is looked for, and read: {was_seen:?}");
}
/// It changes each time that they look: after the second time they hear that, and nothing else.
#[test]
fn what_never_stays_is_refused_without_a_word_of_it() {
    let (mut desk, mut window, mut agent) = a_shop();
    desk.asks(&mut agent, search(&format!("{CANARY} marker")));
    for linked in [false, true, false, true, false, true] {
        assert_eq!(links(&mut desk, &mut window, SITE, SHOP, linked), Done);
        let note = named(&desk, "marker of a note");
        let id = note.note.clone();
        does_at_once(&mut desk, &mut window, MemoryNote { replace: Some(note), ..new("marker of another note") }).unwrap();
        let note = named(&desk, "marker of another note");
        assert_eq!(note.note, id);
        does_at_once(&mut desk, &mut window, MemoryNote { replace: Some(note), ..new("marker of a note") }).unwrap();
        one_job(&mut desk);
    }
    let why = told::<MemorySearch>(&mut desk, &mut agent).unwrap().unwrap_err();
    assert!(why.code() == ErrorCode::Busy && !why.message().contains(CANARY) && why.detail().is_none(), "{why:?}");
    let last = does(&mut desk, &mut agent, search(CANARY)).unwrap();
    assert_eq!(last.hits.len(), 3, "and then it is there: {last:?}");
}
/// Nobody took these answers, and whoever comes back for them hears that it was done.
#[test]
fn an_answer_that_nobody_took_isnt_kept() {
    let (mut desk, mut window, mut agent) = a_shop();
    desk.does(|cx| workspace::holds(cx, [(workspace::Held::Chats, place("/w/mono/shop"))]));
    let commands: [Command; 2] = [search(CANARY).into(), open(&turns("shopchat", 1, 1)).into()];
    for (who, commands) in [(&mut agent, Vec::from(commands)), (&mut window, vec![sql("SELECT body FROM events").into(), typed(CANARY, Some(project(SHOP))).into()])] {
        let asked = commands.len();
        commands.into_iter().for_each(|command| _ = desk.asks(who, command));
        while one_job(&mut desk) {}
        desk.leaves(who);
        let is_in: BTreeSet<_> = desk.there.0.borrow().store.iter().filter(|(_, row)| row.contains(CANARY)).map(|(key, _)| key.0.clone()).collect();
        assert_eq!(is_in, ["far/entries", "notes"].map(String::from).into(), "in the store");
        desk.comes_back(who);
        let heard = desk.hears(who);
        assert_eq!(format!("{heard:?}").matches("AlreadyDone").count(), asked, "{heard:?}");
        assert!(!format!("{heard:?}").contains(CANARY));
    }
}

/// A refusal can name what a note says, and refusals are kept: this one with its code alone, in the store and for whoever comes back.
#[test]
fn a_kept_refusal_quotes_no_note() {
    let (mut desk, mut window) = a_desk();
    let mut agent = an_agent_there(&mut desk);
    let old = does(&mut desk, &mut agent, new("The pool is open.")).unwrap().note;
    does(&mut desk, &mut window, MemoryNote { replace: Some(old.clone()), ..new(&format!("The pool closes: {CANARY}.")) }).unwrap();
    let similar = MemoryNote { error: Some("error".parse().unwrap()), ..new(&format!("The pool closes: {CANARY}!")) };
    let commands: [(Command, &str); 2] = [(forget(old).into(), "Stale"), (similar.into(), "SimilarExists")];
    for (command, code) in commands {
        desk.asks(&mut agent, command.clone());
        let now = format!("{:?}", desk.hears(&mut agent));
        assert!(now.contains(CANARY) && now.contains(code), "whoever is there hears it: {now}");
        desk.asks(&mut agent, command);
        desk.leaves(&agent);
        let is_in: BTreeSet<_> = desk.there.0.borrow().store.iter().filter(|(_, row)| row.contains(CANARY)).map(|(key, _)| key.0.clone()).collect();
        assert_eq!(is_in, ["notes".to_owned()].into());
        desk.comes_back(&mut agent);
        let then = format!("{:?}", desk.hears(&mut agent));
        assert!(then.contains(code) && !then.contains(CANARY), "{then}");
    }
}

// ---- what is there, and what isn't any more

fn ways(desk: &mut Desk, who: &mut Someone) -> String {
    let mut all = String::new();
    for only in [MemoryKind::Notes, MemoryKind::Chats, MemoryKind::Timelines] {
        for words in ["", "marker", CANARY] {
            let hits = all_hits(desk, who, MemorySearch { only: Some(only), ..search(words) }).unwrap();
            all += &hits.into_iter().map(|hit| format!("{}\n{}\n", hit.title, hit.snippet)).collect::<String>();
        }
    }
    all += &column(&does(desk, who, sql("SELECT text FROM notes UNION ALL SELECT text FROM timeline_entries UNION ALL SELECT summary FROM timeline_blocks WHERE summary IS NOT NULL")).unwrap())
        .join("\n");
    all
}
/// It is in no way there is to ask, for nobody: at once, at each step in which the index is built anew, and after a restart. Where the store is put back
/// that was there before, it is found again, and what was said since isn't: also if the numbers of its changes are the same.
#[test]
fn what_was_forgotten_is_found_by_no_way() {
    let (mut desk, mut window) = a_desk();
    let own = a_chat(&desk, "sitechat", vec![asks_for("marker of the site")]);
    has_chats(&mut desk, &[own]);
    for text in [format!("marker {CANARY}"), "marker of another".into()] {
        does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SITE)), ..new(&format!("Note: {text}")) }).unwrap();
        does(&mut desk, &mut window, log_in(SITE, &format!("Entry: {text}"))).unwrap();
    }
    let before = ways(&mut desk, &mut window);
    assert_eq!(before.matches(CANARY).count(), 8, "{before}");
    let copy = desk.there.0.borrow().store.clone();
    desk.there.0.borrow_mut().copy = Some(copy);

    let entry = the_entry(&mut desk, &mut window);
    let note = named(&desk, &format!("Note: marker {CANARY}"));
    does_at_once(&mut desk, &mut window, forget(note)).unwrap();
    does_at_once(&mut desk, &mut window, forget_entry(&entry)).unwrap();
    let now = ways(&mut desk, &mut window);
    assert!(!now.contains(CANARY) && now.contains("Note: marker of another") && now.contains("Entry: marker of another"), "{now}");
    looked_through(&mut desk);
    does_at_once(&mut desk, &mut window, MemoryRebuild { from_scratch: Some(true) }).unwrap();
    while desk.is_at_work("Build") {
        desk.works("Build");
        let reply = meanwhile(&mut desk, &mut window, search(&format!("{CANARY} another"))).unwrap();
        assert_eq!((reply.nowhere, reply.hits.len()), (Some(vec![Line::cleaned(CANARY)]), 2));
    }
    assert_eq!(ways(&mut desk, &mut window), now);
    desk.restart(Ends::PowerCut);
    window = desk.window();
    assert_eq!(ways(&mut desk, &mut window), now);

    does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SITE)), keep_both: Some(true), ..new("Note: marker of today") }).unwrap();
    does(&mut desk, &mut window, log_in(SITE, "Entry: marker of today")).unwrap();
    assert!(ways(&mut desk, &mut window).contains("of today"));
    desk.restart(Ends::PutBack);
    window = desk.window();
    assert_eq!(ways(&mut desk, &mut window), before);
}
/// A copy of the store is put back, and the next change of a note has the number that another one had before. So the index has a text under this number
/// that nobody wrote, and it takes the note anew all the same.
#[test]
fn an_older_store_counts_its_changes_anew() {
    let (mut desk, mut window) = a_desk();
    does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SITE)), ..new("at first") }).unwrap();
    rests(&mut desk);
    let copy = desk.there.0.borrow().store.clone();
    let mut versions = vec![];
    for text in ["before that", "afterwards"] {
        desk.there.0.borrow_mut().copy = Some(copy.clone());
        desk.restart(Ends::PutBack);
        window = desk.window();
        let first = named(&desk, "at first");
        let id = first.note.clone();
        does(&mut desk, &mut window, MemoryNote { replace: Some(first), ..new(text) }).unwrap();
        versions.push(rows(&desk).find(|(its, _)| **its == id).unwrap().1.version.to_string());
        let reply = does(&mut desk, &mut window, search("before afterwards")).unwrap();
        let other = if text == "afterwards" { "before" } else { "afterwards" };
        assert_eq!((reply.hits.len(), &*reply.hits[0].snippet, reply.nowhere), (1, text, Some(vec![Line::cleaned(other)])));
    }
    assert_eq!(versions[0], versions[1], "the number is the same");
}
/// The index is a copy: whoever has it thrown away loses no note, no entry, no summary, nothing that was forgotten, and not whose a chat is.
#[test]
fn a_new_index_loses_nothing() {
    let (mut desk, mut window, mut agent) = a_shop();
    let note = named(&desk, &format!("marker {CANARY} in a note"));
    does_at_once(&mut desk, &mut window, forget(note)).unwrap();
    looked_through(&mut desk);
    // its folder goes, so whose this chat is only the index's store knows
    files(&desk).delete("/w/mono/shop");
    let kept = |desk: &Desk| {
        desk.there
            .0
            .borrow()
            .store
            .iter()
            .map(|(key, row)| format!("{key:?} {row}"))
            .filter(|row| ["note", "far/", "timeline", "block", "print", "forgot"].iter().any(|it| row.contains(it)))
            .collect::<Vec<_>>()
    };
    let all = |desk: &mut Desk, window: &mut Someone, agent: &mut Someone| (kept(desk), ways(desk, window), format!("{:?}", all_hits(desk, agent, search("marker")).unwrap()));
    let before = all(&mut desk, &mut window, &mut agent);
    does_at_once(&mut desk, &mut window, MemoryRebuild { from_scratch: Some(true) }).unwrap();
    builds(&mut desk);
    let after = all(&mut desk, &mut window, &mut agent);
    // (that it was to be thrown away is no row any more)
    let other = |some: &Vec<String>, all: &Vec<String>| some.iter().filter(|row| !all.contains(row)).cloned().collect::<Vec<_>>();
    assert_eq!((other(&after.0, &before.0), other(&before.0, &after.0)), (vec![], vec![]));
    assert_eq!((after.1, after.2), (before.1, before.2));
    assert_eq!(code(does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SHOP)), ..new(&format!("marker {CANARY} in a note")) })), ErrorCode::Forgotten);
}

/// Whoever asks brings what a new index lacks, some entries at a time, and also finds out that the old one is damaged.
#[test]
fn whoever_asks_brings_what_the_index_lacks() {
    let (mut desk, mut window) = a_desk();
    let texts: Vec<_> = (0..30).map(|n| format!("marker {n}")).collect();
    brought(&mut desk, "tl_a1", site(), &texts).unwrap();
    does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SITE)), ..new("marker of a note") }).unwrap();
    let own = a_chat(&desk, "sitechat", vec![asks_for("marker of a chat")]);
    has_chats(&mut desk, &[own]);
    let find = |desk: &mut Desk, window: &mut Someone| all_hits(desk, window, search("marker")).unwrap().len();
    assert_eq!(find(&mut desk, &mut window), 32);
    // what sums them up is read in the timeline and by a query, and found by no search
    let reply = does(&mut desk, &mut window, search("Sum")).unwrap();
    assert_eq!((reply.hits.len(), reply.nowhere), (0, Some(vec![Line::cleaned("Sum")])));
    let summaries = column_of(&mut desk, &mut window, "SELECT summary FROM timeline_blocks");
    assert_eq!(summaries.len(), 20);
    assert!(summaries.iter().all(|it| it.starts_with("Sum of ")));
    assert_eq!(summaries.iter().collect::<BTreeSet<_>>().len(), 20);
    desk.there.0.borrow().index.as_ref().unwrap().is_spoiled();
    // (a chat is there again once it is read)
    let reply = meanwhile(&mut desk, &mut window, search("marker 7")).unwrap();
    assert!(reply.hits.iter().any(|hit| hit.snippet == "marker 7") && reply.so_far.is_some(), "{reply:?}");
    builds(&mut desk);
    assert_eq!(find(&mut desk, &mut window), 32);
}

// ---- a search

/// What else is asked for only takes away. And of a project that isn't theirs, whoever sees only some hears the same as of one that isn't there.
#[test]
fn what_else_is_asked_for_only_takes_away() {
    let (mut desk, mut window) = a_desk();
    let at = now(&desk);
    let chats: Vec<_> = [
        ("old", Harness::Claude, "claude-opus-5", 3, true, "/w/mono/site"),
        ("pis", Harness::Pi, "openai/gpt-6", 2, false, "/w/mono/site"),
        ("shops", Harness::Claude, "claude-haiku-5", 1, false, "/w/mono/shop"),
    ]
    .map(|(name, harness, model, days, failed, cwd)| {
        let lines = vec![asks_for(&format!("marker {name}")), ran("./check", if failed { "Error: broken" } else { "fine" }, failed)];
        (ChatFile { harness, name, cwd: Some(cwd), model, at: at - days * DAY, lines }, Some("/acc/chosen"))
    })
    .into();
    has_chats(&mut desk, &chats);
    for at in [SITE, SHOP] {
        does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(at)), ..new(&format!("marker of {at}")) }).unwrap();
        does(&mut desk, &mut window, log_in(at, &format!("marker in {at}"))).unwrap();
    }
    let names = |hits: Vec<MemoryHit>| hits.into_iter().map(|hit| if let MemoryRef::Chat(chat, _) = hit.open { chat.local.to_string() } else { hit.snippet }).collect::<Vec<_>>();
    let mut find = |search| {
        let mut names = names(all_hits(&mut desk, &mut window, search).unwrap());
        names.sort();
        names
    };
    let base = || search("marker");
    let all = ["marker in 1", "marker in 3", "marker of 1", "marker of 3", "old", "pis", "shops"];
    assert_eq!(find(base()), all);
    let harness = |name: &str| Some(HarnessId::new(name).unwrap());
    let filters: [(MemorySearch, &[&str]); 9] = [
        (MemorySearch { harness: harness("pi"), ..base() }, &["pis"]),
        (MemorySearch { harness: harness("claude"), ..base() }, &["old", "shops"]),
        (MemorySearch { model: Some(Line::cleaned("opus")), ..base() }, &["old"]),
        (MemorySearch { errors: Some(true), ..base() }, &["old"]),
        (MemorySearch { project: Some(project(SHOP)), ..base() }, &["marker in 3", "marker of 3", "shops"]),
        (MemorySearch { project: Some(project(SITE_FIX)), ..base() }, &["marker in 1", "marker of 1", "old", "pis"]),
        (MemorySearch { since: Some(Wall::at(at - 2 * DAY - 1000)), ..base() }, &["marker in 1", "marker in 3", "marker of 1", "marker of 3", "pis", "shops"]),
        (MemorySearch { only: Some(MemoryKind::Notes), harness: harness("pi"), ..base() }, &[]),
        (MemorySearch { errors: Some(true), project: Some(project(SHOP)), ..base() }, &[]),
    ];
    for (filter, some) in filters {
        assert_eq!(find(filter.clone()), some, "{filter:?}");
    }
    // the newest first, without words
    let newest = names(all_hits(&mut desk, &mut window, search("")).unwrap());
    assert_eq!(newest, ["shops", "pis", "old"]);

    let mut agent = an_agent_there(&mut desk);
    let refused = |desk: &mut Desk, who: &mut Someone, n| does(desk, who, MemorySearch { project: Some(project(n)), ..search("marker") }).unwrap_err();
    let (theirs, nobodys) = (refused(&mut desk, &mut agent, OTHER), refused(&mut desk, &mut agent, 99));
    assert_eq!((theirs.code(), theirs.message()), (ErrorCode::UserOnly, nobodys.message()));
    assert_eq!(refused(&mut desk, &mut window, 99).code(), ErrorCode::NotFound);
    let unknown = does(&mut desk, &mut agent, MemorySearch { harness: harness("vim"), ..search("marker") }).unwrap_err();
    assert!(unknown.code() == ErrorCode::BadArguments && unknown.message().contains("claude, "), "{unknown}");
    let many = "word ".repeat(65);
    assert_eq!(code(does(&mut desk, &mut agent, search(many.trim()))), ErrorCode::TooLarge);
    assert_eq!(code(does(&mut desk, &mut agent, MemorySearch { after: Some(Line::cleaned("x")), ..search("marker") })), ErrorCode::BadArguments);
}
/// Whoever sees all is told how much of it that is. Nobody else hears a number, and so not how many chats others have.
#[test]
fn only_who_sees_all_hears_how_many_there_are() {
    let (mut desk, mut window) = a_desk();
    let long = |name| (name, vec![asks_for(&format!("marker {}", "x".repeat(50_000))); 30]);
    let chats = [long("one"), long("two")].map(|(name, lines)| a_chat(&desk, name, lines));
    let disk = files(&desk);
    chats.iter().for_each(|(chat, folder)| chat.is_written(&disk, *folder));
    desk.does(knows_the_accounts);
    let mut agent = an_agent_there(&mut desk);
    let asks = |desk: &mut Desk, who: &mut Someone, search| meanwhile(desk, who, search).unwrap();
    let words = |reply: &MemorySearchReply| reply.so_far.as_ref().map(|it| it.to_string());
    let mut heard = BTreeSet::new();
    while desk.is_at_work("Build") {
        desk.works("Build");
        let (all, some) = (asks(&mut desk, &mut window, search("marker")), asks(&mut desk, &mut agent, search("marker")));
        assert_eq!((all.so_far.is_some(), words(&some)), (some.so_far.is_some(), all.so_far.as_ref().map(|_| "Not all chats can be searched yet.".into())));
        assert_eq!(some.indexed, None);
        heard.extend(words(&all));
        // (nor does anybody hear of chats who looks for none)
        let notes = asks(&mut desk, &mut window, MemorySearch { only: Some(MemoryKind::Notes), ..search("marker") });
        assert_eq!((notes.so_far, notes.indexed), (None, None));
    }
    assert!(heard.contains("Deckhand is still looking for chats.") && heard.contains("Searched so far: the newest 1 of 2 chats."), "{heard:?}");
    // what nobody has read yet is on the list by its file, for the user alone
    let late = a_chat(&desk, "late", vec![asks_for("marker late")]);
    let mut world = a_desk().0;
    late.0.is_written(&files(&world), late.1);
    let mut window = world.window();
    world.does(knows_the_accounts);
    let listed = (0..20).find_map(|_| {
        world.is_at_work("Build").then(|| world.works("Build"));
        let reply = asks(&mut world, &mut window, search(""));
        (!reply.hits.is_empty()).then_some(reply)
    });
    let listed = listed.expect("it is found on the disk");
    assert!(listed.hits[0].open == chat("late") && listed.hits[0].title.as_str().is_empty() && listed.so_far.is_some(), "{listed:?}");
}
/// Keys and mail addresses, whoever wrote them and wherever: also in a file that is read as it is, and in a query that takes a text apart.
#[test]
fn no_way_tells_a_key_or_an_address() {
    let (mut desk, mut window) = a_desk();
    let (key, address) = (concat!("ghp", "_abcdefghijklmnopqrstuvwxyz0123456789"), "ada@mail.example.org");
    let text = format!("marker {key} of {address} here");
    let both = [asks_for(&text), ran(&format!("./check --token {key}"), &format!("Error: {text}"), true)];
    let own = a_chat(&desk, "long", both.to_vec());
    has_chats(&mut desk, &[own]);
    let note = plants(&mut desk, "note_a1", Note { error: Some(text.clone()), ..a_note(Owner::Everyone, &text) });
    brought(&mut desk, "tl_a1", site(), &[text.clone(), text.clone()]).unwrap();
    // (the key begins on one page and ends on the next)
    let text = format!("{}{text}", "a ".repeat((PAGE_BYTES_MAX - 20) / 2));
    let skill = db::Own { id: "deploy".into(), version: "1".into(), owner: db::Owner::Everyone, title: address.into(), text, at: 10, note: None };
    desk.there.0.borrow_mut().index.as_mut().unwrap().takes_own("skills", &[skill]).unwrap();
    let entry = MemoryRef::Entry(EntryRef { timeline: "tl_a1".parse().unwrap(), number: 0, rev: NoteRev([0; 4]) });
    let mut heard = vec![];
    assert!(does(&mut desk, &mut window, search(address)).unwrap().hits.is_empty());
    for search in [search("marker"), search(""), search(key)] {
        heard.push(format!("{:?}", does(&mut desk, &mut window, search).unwrap()));
    }
    for what in [with_tools(&turns("long", 1, 1)), open(&chat("long")), open(&MemoryRef::Note(note.note, None)), open(&entry), open(&MemoryRef::Skill("deploy".parse().unwrap()))] {
        let page = does(&mut desk, &mut window, what.clone()).unwrap();
        heard.push(format!("{page:?}"));
        if page.after.is_some() {
            heard.push(format!("{:?}", does(&mut desk, &mut window, MemoryOpen { after: page.after, ..what }).unwrap()));
        }
    }
    let pieces = |table: &str, column: &str| format!("SELECT instr({column}, 'ada@') || instr({column}, 'ghp') || instr({column}, 'marker') FROM {table}");
    for (table, column) in [("events", "body"), ("notes", "text"), ("notes", "error"), ("timeline_entries", "text")] {
        let found = column_of(&mut desk, &mut window, &pieces(table, column));
        assert!(!found.is_empty() && found.iter().all(|it| it.starts_with("00") && it != "000"), "{table}.{column}: {found:?}");
    }
    heard.push(format!("{:?}", column_of(&mut desk, &mut window, &format!("SELECT 'ghp' || '{}' || ' ada@' || 'mail.example.org'", &key[3..]))));
    does(&mut desk, &mut window, MemoryExport { folder: "/home/ada/out".parse().unwrap() }).unwrap();
    let disk = files(&desk);
    heard.extend(disk.tree("/home/ada/out").iter().map(|line| String::from_utf8(disk.get(format!("/home/ada/out/{}", line.split(' ').next().unwrap())).unwrap_or_default()).unwrap()));
    assert!(heard.iter().filter(|it| it.contains("REDACTED EMAIL")).count() > 8, "{heard:#?}");
    for told in heard {
        assert!(!told.contains(&key[4..14]) && !told.contains(&key[30..]) && !told.contains("ada@mail"), "{told}");
    }
}
/// The chats that a note names are only told to whoever sees these.
#[test]
fn a_note_that_is_opened_names_only_chats_that_they_see() {
    let (mut desk, mut window) = a_desk();
    let site = Owner::Project(place("/w/mono/site"));
    let from = |name: &str, owner: &str| From { conversation: conversation(name), sign_in: Some(sign_in("claude", Some("/acc/chosen"))), owner: Owner::Project(place(owner)) };
    let note = plants(&mut desk, "note_a1", Note { chats: vec![from("theirs", "/srv/other"), from("ours", "/w/mono/site")], ..a_note(site, "marker") });
    let mut agent = an_agent_there(&mut desk);
    // (the agent has an account of its own, and of this one it sees nothing)
    let names = |desk: &mut Desk, who: &mut Someone| {
        let row = does(desk, who, open(&MemoryRef::Note(note.note.clone(), None))).unwrap().note.unwrap();
        row.chats.unwrap_or_default().into_iter().map(|it| it.local.to_string()).collect::<Vec<_>>()
    };
    let is = [names(&mut desk, &mut window), names(&mut desk, &mut agent)];
    assert_eq!(is, [vec!["theirs".to_owned(), "ours".into()], vec![]]);
    let hits = does(&mut desk, &mut agent, search("marker")).unwrap();
    assert!(!format!("{hits:?}").contains("theirs"));
}

// ---- opened

/// **A page is never empty, and all pages together are all of it:** of one turn that is larger than any page, of a long outline, and of a skill.
#[test]
pub fn a_page_is_so_long_and_all_of_a_huge_turn_is_read() {
    let (mut desk, mut window) = a_desk();
    let huge: String = (0..20_000).map(|n| format!("w{n} ")).collect();
    let mut lines = vec![asks_for("First."), asks_for(&huge), answers("Last."), ran("./check", "Error: broken", true)];
    lines.extend((3..3000).map(|n| if n % 2 == 1 { asks_for(&format!("\nTurn {n}.\nMore of it.")) } else { answers(&format!("Turn {n}.")) }));
    let own = a_chat(&desk, "long", lines);
    has_chats(&mut desk, &[own]);
    let skill = db::Own { id: "deploy".into(), version: "1".into(), owner: db::Owner::Everyone, title: "Deploy".into(), text: huge.clone(), at: 10, note: None };
    desk.there.0.borrow_mut().index.as_mut().unwrap().takes_own("skills", &[skill]).unwrap();
    let mut pages = |what: &MemoryRef| {
        let (mut all, mut after): (Vec<MemoryOpenReply>, _) = (vec![], None);
        loop {
            let page = does(&mut desk, &mut window, MemoryOpen { after: after.take(), ..open(what) }).unwrap();
            let rows: usize = page.turns.iter().flatten().map(|row| row.first_line.len()).sum();
            assert!((1..=PAGE_BYTES_MAX + 100).contains(&(page.text.len() + rows)), "a page of {} and {rows}", page.text.len());
            after = page.after.clone();
            all.push(page);
            assert!(all.len() < 100, "it ends");
            if after.is_none() {
                return all;
            }
        }
    };
    let words = |pages: &[MemoryOpenReply]| pages.iter().flat_map(|page| page.text.split_whitespace()).filter(|word| word.starts_with('w')).map(String::from).collect::<Vec<_>>();
    let is: Vec<_> = huge.split_whitespace().map(String::from).collect();
    let one = pages(&turns("long", 2, 2));
    assert!(one.len() > 3 && words(&one) == is && one.iter().all(|page| page.what == turns("long", 2, 2) && page.text.starts_with("[2 user]\n")), "{} pages", one.len());
    let some = pages(&turns("long", 1, 3));
    assert!(words(&some) == is && some[0].text.starts_with("[1 user]\nFirst.\n\n[2 user]\nw0 ") && some.last().unwrap().text.ends_with("[3 agent]\nLast."));
    let skill = pages(&MemoryRef::Skill("deploy".parse().unwrap()));
    assert!(skill.len() > 3 && skill.iter().map(|page| &*page.text).collect::<String>().trim_end() == huge.trim_end() && skill[0].title.as_str() == "Deploy");
    let outline = pages(&chat("long"));
    let rows: Vec<_> = outline.iter().flat_map(|page| page.turns.clone().unwrap()).map(|row| (row.turn, row.first_line)).collect();
    assert!(outline.len() > 1 && rows.len() == 3000 && rows.iter().enumerate().all(|(n, row)| row.0 as usize == n + 1), "{} rows", rows.len());
    assert_eq!((&*rows[0].1, &*rows[2].1, &*rows[3].1), ("First.", "Last.", "Turn 3."));
    assert!(rows[1].1.len() <= 200 && rows[1].1.starts_with("w0 w1 "));

    // which turns were read, of which there are fewer; and what a tool answered only if they ask for it
    let last = does(&mut desk, &mut window, open(&turns("long", 2999, 9999))).unwrap();
    assert_eq!((last.what, last.after), (turns("long", 2999, 3000), None));
    let none = does(&mut desk, &mut window, open(&turns("long", 5000, 5001))).unwrap();
    assert_eq!((none.what, &*none.text), (turns("long", 5000, 5001), ""));
    let mut tools = |tools| does(&mut desk, &mut window, MemoryOpen { tools: Some(tools), ..open(&turns("long", 3, 3)) }).unwrap().text;
    assert!(!tools(false).contains("broken") && tools(true).contains("broken"));
    let elsewhere = MemoryRef::Chat("conv_long@0707070707070707".parse().unwrap(), None);
    assert!(does(&mut desk, &mut window, open(&elsewhere)).is_err());
}

// ---- a query

#[test]
fn a_query_is_about_one_chat_or_the_newest() {
    let (mut desk, mut window) = a_desk();
    let at = now(&desk) - 30 * DAY;
    // (also of nothing that there is)
    let none = does(&mut desk, &mut window, sql("SELECT count(*) FROM sessions")).unwrap();
    assert_eq!((column(&none), none.truncated, none.chats_left_out), (vec!["0".into()], false, false));
    let names: Vec<_> = (0..60).map(|n| format!("c{n}")).collect();
    let mut chats: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            (
                ChatFile {
                    at: at + n as i64 * 60_000,
                    model: "openrouter/Anthropic/Claude-Opus-5:high",
                    ..a_chat(&desk, name, vec![asks_for("marker"), ran("./a", "Error: a", true), ran("./a", "Error: a", true), ran("./a", "fine", false), asks_for("marker"), answers("Result: done")])
                        .0
                },
                Some("/acc/chosen"),
            )
        })
        .collect();
    chats[0].0.lines.push(asks_for("the oldest"));
    has_chats(&mut desk, &chats);
    let mut query = |command: MemorySql| {
        let reply = does(&mut desk, &mut window, command).unwrap();
        (column(&reply), reply.truncated, reply.chats_left_out)
    };
    // the newest alone are looked at, and it says so; one of the others if they name it
    let (rows, truncated, left_out) = query(sql("SELECT session_id FROM sessions ORDER BY date"));
    assert!(rows.len() == 50 && rows[0] == "conv_c10" && !truncated && left_out, "{rows:?}");
    let oldest = |query: &str| MemorySql { conversation: Some(conversation("c0")), ..sql(query) };
    assert_eq!(query(oldest("SELECT session_id FROM sessions")), (vec!["conv_c0".into()], false, false));
    assert_eq!(query(oldest("SELECT count(*) FROM events WHERE instr(body, 'the oldest') > 0")), (vec!["1".into()], false, false));
    // that rows are missing in the answer is another thing
    let (rows, truncated, left_out) = query(MemorySql { limit: Positive::new(2), ..oldest("SELECT body FROM events") });
    assert!(rows.len() == 2 && truncated && !left_out);
    // and it is no longer than a page
    let (rows, truncated, _) = query(sql(&format!("SELECT '{}' AS a FROM sessions", "a ".repeat(2000))));
    assert!(rows.len() == PAGE_BYTES_MAX / 4000 && truncated, "{} rows", rows.len());
    // how it went
    let facts = "SELECT model || ' ' || tool_calls || ' ' || failed_calls || ' ' || max_err_streak || ' ' || max_identical_call_streak || ' ' || failed_then_succeeded || ' ' || repeated_prompts || ' ' || compaction_count || ' ' || ended_in_error || ' ' || outcome || ' ' || turn_count FROM sessions";
    assert_eq!(query(MemorySql { conversation: Some(conversation("c5")), ..sql(facts) }).0, ["claude-opus-5 3 2 2 3 1 1 0 0 done 3"]);
    let tables = does(&mut desk, &mut window, MemorySql { query: None, ..sql("x") }).unwrap().tables.unwrap();
    assert_eq!(tables.keys().map(String::as_str).collect::<Vec<_>>(), ["events", "notes", "sessions", "timeline_blocks", "timeline_entries"]);
    // what it may not do, and what can take ages, is refused
    for query in [
        "DELETE FROM notes",
        "SELECT 1; SELECT 2",
        "SELECT * FROM notes WHERE text LIKE '%a%'",
        "SELECT * FROM notes WHERE text GLOB '*a*'",
        "PRAGMA user_version",
        "ATTACH 'x' AS y",
        "SELECT load_extension('x')",
        "SELECT * FROM piece",
    ] {
        assert_eq!(code(does(&mut desk, &mut window, sql(query))), ErrorCode::BadArguments, "{query}");
    }
}
/// What a tool answered, notes of nobody's, and chats of accounts that the user hasn't chosen are in no copy that a browser's or another
/// machine's query runs over.
fn a_query_from(who: fn(&mut Desk) -> Someone) {
    let (mut desk, mut window) = a_desk();
    let lines = |name: &str| vec![asks_for(&format!("said in {name}")), ran("./a", &format!("Error: called in {name}"), true)];
    let chats = [("chosen", "/acc/chosen"), ("own", "/acc/own")].map(|(name, folder)| (a_chat(&desk, name, lines(name)).0, Some(folder)));
    has_chats(&mut desk, &chats);
    plants(&mut desk, "note_a1", a_note(Owner::Unknown, "a note of nobody's"));
    plants(&mut desk, "note_a2", a_note(Owner::Everyone, "a note of everyone's"));
    plants(&mut desk, "note_a3", a_note(Owner::Folder(place("/w/private/ada@mail.example.org")), "a folder note"));
    does(&mut desk, &mut window, log_in(SITE, "an entry")).unwrap();
    let all = "SELECT body FROM events UNION ALL SELECT text FROM notes UNION ALL SELECT text FROM timeline_entries ORDER BY 1";
    let mut who = who(&mut desk);
    let mut query = |who: &mut Someone, query: &str| column(&does(&mut desk, who, sql(query)).unwrap());
    let everything = query(&mut window, all);
    assert!(everything.len() == 8, "{everything:?}");
    assert_eq!(query(&mut who, all), ["a folder note", "a note of everyone's", "said in chosen"]);
    assert_eq!(query(&mut who, "SELECT project || ':' || coalesce(account, '') FROM sessions"), ["site:"]);
    assert_eq!(query(&mut who, "SELECT instr(project, '/w/') + instr(coalesce(account,''), 'chosen') FROM sessions"), ["0"]);
    assert_eq!(query(&mut who, "SELECT folder FROM notes WHERE owner='folder'"), ["[REDACTED EMAIL]"]);
    for user in [&mut window, &mut who] {
        assert_eq!(query(user, "SELECT instr(folder, 'ada@') FROM notes WHERE owner='folder'"), ["0"]);
    }
    assert_eq!(query(&mut who, "SELECT count(*) FROM sessions WHERE tool_calls IS NULL AND failed_calls IS NULL AND outcome IS NULL AND ended_in_error IS NULL"), ["1"]);
    assert_eq!(query(&mut who, "SELECT count(*) FROM sessions"), ["1"]);
}
#[test]
fn a_query_from_a_browser_has_only_what_it_may_see() {
    a_query_from(|desk| desk.browser());
}
#[test]
fn a_query_from_another_machine_has_only_what_it_may_see() {
    a_query_from(|desk| desk.pairs(a_machine()).unwrap());
}

// ---- old chats, by what is typed

/// Those that were begun in the very folder, in which all of the words were said: not in a linked one, not in a worktree, not by a tool. Whoever types hears
/// only which they are, with the number of their question.
#[test]
fn what_is_typed_finds_old_chats_of_that_folder() {
    let (mut desk, mut window) = a_desk();
    let chat = |name: &'static str, cwd: &'static str, folder: &'static str, text: &str| {
        let (it, _) = a_chat(&desk, name, vec![asks_for(text), ran("./tooled", "Error: tooled", true)]);
        (ChatFile { cwd: Some(cwd), ..it }, Some(folder))
    };
    let chats = [
        chat("both", "/w/mono/site", "/acc/chosen", "alpha beta"),
        chat("half", "/w/mono/site", "/acc/chosen", "alpha"),
        chat("worktree", "/w/mono-fix/site", "/acc/chosen", "alpha beta"),
        chat("linked", "/w/mono/shop", "/acc/chosen", "alpha beta"),
        chat("otheraccount", "/w/mono/site", "/acc/own", "alpha beta"),
    ];
    has_chats(&mut desk, &chats);
    let find = |desk: &mut Desk, who: &mut Someone, words: &str, at| {
        let ConversationSearchReply { serial, hits } = does(desk, who, typed(words, at)).unwrap();
        assert_eq!(serial, Count::from(7u32));
        hits.iter().map(|it| it.local.to_string()).collect::<BTreeSet<_>>()
    };
    desk.does(|cx| workspace::holds(cx, [(workspace::Held::Chats, place("/w/mono/site"))]));
    let site = Some(project(SITE));
    assert_eq!(find(&mut desk, &mut window, "beta alpha", None), ["both", "otheraccount"].map(String::from).into());
    assert!(does(&mut desk, &mut window, typed("alpha", Some(project(SHOP)))).is_err());
    assert_eq!(find(&mut desk, &mut window, "beta alpha", site), ["both", "otheraccount"].map(String::from).into());
    assert_eq!(find(&mut desk, &mut window, "tooled", site), BTreeSet::new());
    let mut browser = desk.browser();
    assert_eq!(find(&mut desk, &mut browser, "beta alpha", site), ["both".to_owned()].into());
    let zero = ConversationSearch { serial: Count::default(), ..typed("alpha", site) };
    for wrong in [zero, typed(" ", site)] {
        assert_eq!(code(does(&mut desk, &mut window, wrong)), ErrorCode::BadArguments);
    }
    assert!(does(&mut desk, &mut window, typed("alpha", Some(project(99)))).is_err());
}

// ---- written down for a person

#[test]
fn an_export_is_all_of_it_in_files_that_were_not_there() {
    let (mut desk, mut window) = a_desk();
    let note = does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SITE)), error: Some("error: a".parse().unwrap()), ..new("Of the site.") }).unwrap().note;
    does(&mut desk, &mut window, deckhand_protocol::command::library::MemoryPin { note, pinned: true }).unwrap();
    let gone = does(&mut desk, &mut window, MemoryNote { owner: Some(for_all()), ..new("It was forgotten.") }).unwrap().note;
    does(&mut desk, &mut window, MemoryNote { owner: Some(for_all()), ..new("For everyone.") }).unwrap();
    does(&mut desk, &mut window, forget(gone)).unwrap();
    plants(&mut desk, "note_a1", Note { locked: true, ..a_note(Owner::Unknown, "Of nobody.") });
    for (n, text) in [(SITE, "First."), (SITE, "Second.")] {
        does(&mut desk, &mut window, log_in(n, text)).unwrap();
    }
    brought(&mut desk, "tl_a1", Whose::Atlas, &["Atlas's own.".into()]).unwrap();
    let export = |folder: &str| MemoryExport { folder: folder.parse().unwrap() };
    assert_eq!(does(&mut desk, &mut window, export("/home/ada/out/memory")).unwrap().files, Count::from(4u32));
    let disk = files(&desk);
    let read = |name: &str| String::from_utf8(disk.get(format!("/home/ada/out/memory/{name}")).unwrap_or_else(|| panic!("no {name}"))).unwrap();
    let today = crate::memory::export::day(now(&desk));
    assert_eq!(read("everyone.md"), format!("# Everyone\n\n## Notes\n\n- For everyone. ({today})\n"));
    assert_eq!(read("unknown.md"), "# Nobody knows whose\n\n## Notes\n\n- Of nobody. (1970-01-01, locked)\n");
    assert_eq!(read("atlas.md"), "# Atlas\n\n## Timeline\n\n- 0. 1970-01-01: Atlas's own.\n");
    let site = disk.tree("/home/ada/out/memory").iter().find_map(|line| line.split(' ').next().filter(|name| name.starts_with("project-site-"))).unwrap().to_owned();
    assert_eq!(read(&site), format!("# /w/mono/site\n\n## Notes\n\n- Of the site. ({today}, pinned)\n  After the error: error: a\n\n## Timeline\n\n- 0. {today}: First.\n- 1. {today}: Second.\n"));

    // one of them is there: nothing is written, also none of the others
    does(&mut desk, &mut window, MemoryNote { owner: Some(of_project(SHOP)), ..new("Of the shop.") }).unwrap();
    let before = disk.tree("/home/ada/out/memory");
    assert_eq!(code(does(&mut desk, &mut window, export("/home/ada/out/memory"))), ErrorCode::AlreadyExists);
    assert_eq!(disk.tree("/home/ada/out/memory"), before);
    // and nobody else has anything written
    let (mut agent, mut browser) = (an_agent_there(&mut desk), desk.browser());
    for who in [&mut agent, &mut browser] {
        assert!(does(&mut desk, who, export("/home/ada/elsewhere")).is_err());
    }
}

// ---- as good as v1's

/// v1's cases for a search, asked by an agent of the project: words that only a tool said, much noise from tools, words far behind in long texts, long and old
/// chats, and packed ones.
#[test]
fn a_table_that_only_a_tool_named_is_among_the_first_five() {
    let (mut desk, _) = a_desk();
    let at = now(&desk) - DAY;
    let chat = |harness, name: &'static str, lines: Vec<Part>| {
        (ChatFile { harness, name, cwd: Some("/w/mono/site"), model: "", at, lines }, Some(if harness == Harness::Codex { "/acc/codex" } else { "/acc/own" }))
    };
    let migration = "Error: SQLITE_ERROR: table items_g2 already exists; column sku_hash constraint failed during migration";
    let mut chats = vec![
        chat(
            Harness::Claude,
            "clitems",
            vec![
                asks_for("Apply the catalog migration script and check table status"),
                answers("Running the catalog migration now."),
                ran("sqlite3 catalog.db < migrations/014_catalog.sql", migration, true),
                answers("Migration completed after fixing the idempotent table guard."),
            ],
        ),
        chat(
            Harness::Pi,
            "piprc",
            vec![
                asks_for("Check pricing column migration output"),
                answers("Running pricing schema inspection."),
                ran("psql billing -c \"ALTER TABLE quotes RENAME COLUMN prc TO prc_v2;\"", "ALTER TABLE quotes migration complete: renamed column prc to prc_v2 (14820 rows)", false),
            ],
        ),
        chat(
            Harness::Codex,
            "cxledger",
            vec![asks_for("Run the settlement schema verification"), ran("psql settlement -f migrations/021_settlement.sql", "ERROR: relation order_ledger_v3 missing partition key settle_day", true)],
        ),
        chat(
            Harness::Pi,
            "prose1",
            vec![asks_for("Optimize checkpoint_quorum_alpha scheduler and checkpoint_quorum_alpha lease renewal"), answers("Tuned checkpoint_quorum_alpha backoff interval for steady throughput.")],
        ),
        chat(Harness::Pi, "prose2", vec![asks_for("Review checkpoint_quorum_alpha notes from last release alongside unrelated deployment checklist details and metrics")]),
    ];
    for name in ["distractor1", "distractor2", "distractor3", "distractor4"] {
        chats.push(chat(
            Harness::Pi,
            name,
            vec![asks_for("General migration planning and database schema review discussion"), answers("Reviewed migration runbook, rollback policy, and table naming conventions.")],
        ));
    }
    has_chats(&mut desk, &chats);
    let mut agent = an_agent_there(&mut desk);
    let mut first_five = |desk: &mut Desk, words: &str| {
        let hits = does(desk, &mut agent, MemorySearch { limit: None, ..search(words) }).unwrap().hits;
        assert!(hits.len() <= 5);
        hits.into_iter().map(|hit| if let MemoryRef::Chat(chat, _) = hit.open { chat.local.to_string() } else { panic!("only chats") }).collect::<Vec<_>>()
    };
    for (words, is) in [("items_g2", "clitems"), ("prc_v2", "piprc"), ("order_ledger_v3", "cxledger"), ("what became of the order_ledger_v3 migration", "cxledger")] {
        assert!(first_five(&mut desk, words).contains(&is.to_owned()), "{words}");
    }
    let before = first_five(&mut desk, "checkpoint_quorum_alpha");
    assert_eq!(before, ["prose1", "prose2"]);
    // 120 calls that say it, too, and a person's word that doesn't: what people said stays where it is
    let noise = (0..120).map(|n| ran(&format!("git status checkpoint_quorum_alpha noisy_{n}"), &format!("Error: checkpoint_quorum_alpha noisy_line_{n}"), true));
    let noisy = chat(Harness::Pi, "noisy", [asks_for("Go on")].into_iter().chain(noise).collect());
    noisy.0.is_written(&files(&desk), noisy.1);
    let mut window = desk.window();
    does_at_once(&mut desk, &mut window, MemoryRebuild { from_scratch: None }).unwrap();
    builds(&mut desk);
    assert_eq!(first_five(&mut desk, "noisy_line_119"), ["noisy"]);
    let after: Vec<_> = first_five(&mut desk, "checkpoint_quorum_alpha").into_iter().filter(|name| name != "noisy").collect();
    assert_eq!(after, before);
}
/// Each of the first five shows the word that was looked for, also from the end of a long text, and in another form than it was asked for.
#[test]
fn the_first_five_show_what_was_looked_for() {
    for (words, said) in [("ledger_reconcile_v4", "ledger_reconcile_v4"), ("wal_checkpoint_starvation", "wal_checkpoint_starvation"), ("reconciling", "reconcile"), ("migrating", "migrations")] {
        let (mut desk, _) = a_desk();
        let deep = |mark: &str| format!("{} [{mark}] Critical finding: {said} observed under load. {}", "background telemetry summary; ".repeat(50), "closing notes ".repeat(8));
        assert!((1400..1900).contains(&deep("note1").find(said).unwrap()));
        let at = now(&desk) - DAY;
        let chat = |harness, name, folder, line| (ChatFile { harness, name, cwd: Some("/w/mono/site"), model: "", at, lines: vec![line] }, Some(folder));
        let chats =
            [chat(Harness::Claude, "one", "/acc/own", asks_for(&deep("cl"))), chat(Harness::Pi, "two", "", answers(&deep("pi"))), chat(Harness::Codex, "three", "/acc/codex", asks_for(&deep("cx")))];
        has_chats(&mut desk, &chats);
        for n in 1..=2 {
            plants(&mut desk, &format!("note_a{n}"), a_note(Owner::Project(place("/w/mono/site")), &deep(&format!("note{n}"))));
        }
        let mut agent = an_agent_there(&mut desk);
        let hits = does(&mut desk, &mut agent, MemorySearch { limit: None, ..search(words) }).unwrap().hits;
        assert!(hits.len() == 5 && hits.iter().all(|hit| hit.snippet.contains(said)), "{words}: {hits:?}");
        // (of a chat it is a part of the text, not all of it)
        assert!(hits.iter().filter(|hit| hit.kind == MemoryKind::Chats).all(|hit| hit.snippet.len() < 700), "{hits:?}");
    }
}
/// Too old to be searched, very long, or with a line that is larger than all others: it is on the list, and every turn of it can be read.
#[test]
fn a_chat_can_be_read_whatever_the_index_has_of_it() {
    let (mut desk, mut window) = a_desk();
    let at = now(&desk);
    let chat = |name: &'static str, days, lines| (ChatFile { at: at - days * DAY, ..a_chat(&desk, name, lines).0 }, Some("/acc/own"));
    let numbered = |many: usize, pad: &str| (1..=many).map(|n| if n % 2 == 1 { asks_for(&format!("Turn_{n:03} {pad}")) } else { answers(&format!("Turn_{n:03} {pad}")) }).collect::<Vec<_>>();
    let chats = [
        chat("aged", 400, vec![asks_for("aged_marker from over a year ago"), answers("aged_reply archived cleanly.")]),
        chat("long", 1, numbered(610, "")),
        chat("large", 1, numbered(60, &"p".repeat(3800))),
        chat("bigline", 1, vec![asks_for("Before marker_pre"), asks_for(&"Q".repeat(200_000)), answers("After marker_post")]),
    ];
    has_chats(&mut desk, &chats);
    does_at_once(&mut desk, &mut window, MemorySetRetention { days: 365 }).unwrap();
    builds(&mut desk);
    let mut agent = an_agent_there(&mut desk);
    let none = does(&mut desk, &mut agent, search("aged_marker")).unwrap();
    assert_eq!((none.hits.len(), none.nowhere), (0, Some(vec![Line::cleaned("aged_marker")])));
    let listed: BTreeSet<_> = all_hits(&mut desk, &mut agent, search("")).unwrap().into_iter().map(|hit| hit.open.to_string()).collect();
    assert_eq!(listed, ["conv_aged", "conv_bigline", "conv_large", "conv_long"].map(String::from).into());
    let mut read = |name: &str, first, last| does(&mut desk, &mut agent, open(&turns(name, first, last))).unwrap().text;
    let aged = read("aged", 1, 5);
    assert!(aged.contains("aged_marker") && aged.contains("aged_reply"));
    let some = read("long", 550, 560);
    assert!(some.contains("Turn_550") && some.contains("Turn_560") && !some.contains("Turn_549") && !some.contains("Turn_561"));
    let last = read("large", 55, 60);
    assert!(last.contains("Turn_055") && last.contains("Turn_060"));
    assert!(read("bigline", 1, 1).contains("marker_pre") && read("bigline", 3, 3).contains("marker_post"));
}
/// What isn't the chat's own file any more, or can't be read, is refused, and says nothing of what is there.
#[test]
fn what_was_put_in_a_chats_place_is_never_read() {
    let (mut desk, mut window) = a_desk();
    let chats = ["linked", "closed", "gone"].map(|name| a_chat(&desk, name, vec![asks_for("marker")]));
    has_chats(&mut desk, &chats);
    let disk = files(&desk);
    disk.put("/srv/keys", "a secret of somebody's");
    let path = |name: &str| format!("/acc/chosen/projects/one/{name}.jsonl");
    ["linked", "gone"].iter().for_each(|name| disk.delete(path(name)));
    disk.link(path("linked"), "/srv/keys");
    disk.mode(path("closed"), 0);
    for name in ["linked", "closed", "gone"] {
        let why = does(&mut desk, &mut window, open(&turns(name, 1, 1))).unwrap_err();
        assert!(!why.message().contains("secret") && !why.message().contains("/srv/keys"), "{name}: {why}");
    }
}

#[test]
fn two_forgets_during_one_sync_take_both_entries() {
    let (mut desk, mut window) = a_desk();
    let [first, second] = ["first", "second"].map(|text| does(&mut desk, &mut window, log_in(SITE, text)).unwrap().entry);
    let query = sql("SELECT text FROM timeline_entries");
    assert_eq!(does(&mut desk, &mut window, query.clone()).unwrap().rows.len(), 2);
    does_at_once(&mut desk, &mut window, forget_entry(&first)).unwrap();
    desk.asks(&mut window, query.clone());
    does_at_once(&mut desk, &mut window, forget_entry(&second)).unwrap();
    rests(&mut desk);
    assert!(told::<MemorySql>(&mut desk, &mut window).unwrap().unwrap().rows.is_empty());
    assert!(does(&mut desk, &mut window, query).unwrap().rows.is_empty());
}

#[test]
fn a_summary_forgotten_during_a_query_is_not_told() {
    let (mut desk, mut window) = a_desk();
    brought(&mut desk, "tl_a1", site(), &["one".into(), "two".into()]).unwrap();
    let query = sql("SELECT summary FROM timeline_blocks WHERE summary IS NOT NULL");
    assert_eq!(does(&mut desk, &mut window, query.clone()).unwrap().rows.len(), 1);
    desk.asks(&mut window, query);
    let block = BlockRef::new("tl_a1".parse().unwrap(), 0, 2, 3).unwrap();
    does_at_once(&mut desk, &mut window, MemoryForgetBlock { block }).unwrap();
    rests(&mut desk);
    assert!(told::<MemorySql>(&mut desk, &mut window).unwrap().unwrap().rows.is_empty());
}

#[test]
fn a_query_error_about_a_forgotten_row_is_not_told() {
    let (mut desk, mut window) = a_desk();
    let note = does(&mut desk, &mut window, MemoryNote { owner: Some(for_all()), ..new(CANARY) }).unwrap().note;
    let query = sql("SELECT json_extract('{}', text) FROM notes");
    assert!(does(&mut desk, &mut window, query.clone()).unwrap_err().message().contains(CANARY));
    desk.asks(&mut window, query);
    does_at_once(&mut desk, &mut window, forget(note)).unwrap();
    rests(&mut desk);
    assert!(told::<MemorySql>(&mut desk, &mut window).unwrap().unwrap().rows.is_empty());
}

#[test]
fn a_query_error_is_kept_without_its_row() {
    let (mut desk, mut window) = a_desk();
    does(&mut desk, &mut window, MemoryNote { owner: Some(for_all()), ..new(CANARY) }).unwrap();
    desk.asks(&mut window, sql("SELECT json_extract('{}', text) FROM notes"));
    rests(&mut desk);
    desk.leaves(&window);
    desk.comes_back(&mut window);
    let why = told::<MemorySql>(&mut desk, &mut window).unwrap().unwrap_err();
    assert!(why.code() == ErrorCode::BadArguments && !why.message().contains(CANARY), "{why}");
    assert!(desk.there.0.borrow().store.iter().all(|(key, row)| key.0 == "notes" || !row.contains(CANARY)));
}

#[test]
fn a_queued_export_writes_no_forgotten_note() {
    let (mut desk, mut window) = a_desk();
    let note = does(&mut desk, &mut window, MemoryNote { owner: Some(for_all()), ..new(CANARY) }).unwrap().note;
    desk.does(|cx| {
        for n in 0..deckhand_engine::limits::workers(crate::engine::io::Pool::Files).0 {
            crate::probe::begin_to_save(cx, &format!("/w/busy{n}"), "x").unwrap();
        }
    });
    desk.asks(&mut window, MemoryExport { folder: "/w/out".parse().unwrap() });
    while desk.is_at_work("Asks") {
        desk.works("Asks");
    }
    assert!(!desk.is_at_work("Writes"));
    does_at_once(&mut desk, &mut window, forget(note)).unwrap();
    rests(&mut desk);
    assert!(files(&desk).get("/w/out/everyone.md").is_none());
    assert!(told::<MemoryExport>(&mut desk, &mut window).unwrap().is_err());
}

#[test]
fn a_note_added_during_ask_and_forgotten_while_queued_is_not_exported() {
    let (mut desk, mut window) = a_desk();
    desk.does(|cx| {
        for n in 0..deckhand_engine::limits::workers(crate::engine::io::Pool::Files).0 {
            crate::probe::begin_to_save(cx, &format!("/w/busy{n}"), "x").unwrap();
        }
    });
    desk.asks(&mut window, MemoryExport { folder: "/w/out".parse().unwrap() });
    assert!(desk.is_at_work("Asks"));
    let note = does_at_once(&mut desk, &mut window, MemoryNote { owner: Some(for_all()), ..new(CANARY) }).unwrap().note;
    while desk.is_at_work("Asks") {
        desk.works("Asks");
    }
    assert!(!desk.is_at_work("Writes"));
    does_at_once(&mut desk, &mut window, forget(note)).unwrap();
    rests(&mut desk);
    assert!(files(&desk).get("/w/out/everyone.md").is_none());
    assert!(told::<MemoryExport>(&mut desk, &mut window).unwrap().is_err());
}

#[test]
fn unreadable_entries_and_summaries_are_not_cached_as_absent() {
    for broken in ["tl_a1.0000000001", "tl_a1.0000000000.2"] {
        let (mut desk, mut window) = a_desk();
        brought(&mut desk, "tl_a1", site(), &["one".into(), "two".into()]).unwrap();
        desk.there.0.borrow_mut().broken = Some(broken);
        let query = sql("SELECT summary FROM timeline_blocks UNION ALL SELECT text FROM timeline_entries ORDER BY 1");
        let failed = does(&mut desk, &mut window, query.clone());
        desk.there.0.borrow_mut().broken = None;
        assert_eq!(column(&does(&mut desk, &mut window, query).unwrap()), ["Sum of 0-1", "one", "two"]);
        assert!(failed.is_err(), "{broken}: {failed:?}");
    }
}

#[test]
fn hidden_calls_do_not_count_in_a_prose_cursor() {
    let (mut desk, _) = a_desk();
    let long = answers(&"words ".repeat(9000));
    let chats = [a_chat(&desk, "plain", vec![asks_for("Start"), long.clone()]), a_chat(&desk, "tools", vec![asks_for("Start"), ran("./a", "Error: hidden", true), long])];
    has_chats(&mut desk, &chats);
    let mut browser = desk.browser();
    let [plain, tools] = ["plain", "tools"].map(|name| does(&mut desk, &mut browser, open(&turns(name, 1, 2))).unwrap());
    assert!(plain.after.is_some());
    assert_eq!(plain.text, tools.text);
    assert_eq!(plain.after, tools.after);
}

#[test]
fn different_reset_times_are_one_session_error() {
    let (mut desk, mut window) = a_desk();
    for hour in [12, 18] {
        let name = format!("limited{hour}");
        let chat = ChatFile { harness: Harness::Pi, ..a_chat(&desk, &name, vec![asks_for("Try")]).0 };
        let error =
            json!({"type":"message", "timestamp":iso(chat.at), "message":{"role":"assistant", "stopReason":"error", "errorMessage":format!("API quota exceeded, resets at {hour}:00"), "content":[]}});
        files(&desk).put(format!("/pi/sessions/--w--/2026-12-01T10_limited{hour}.jsonl"), format!("{}{error}\n", chat.text()));
    }
    has_chats(&mut desk, &[]);
    assert_eq!(column_of(&mut desk, &mut window, "SELECT end_error_sig FROM sessions GROUP BY end_error_sig HAVING count(DISTINCT end_error) = 2"), ["session:rate_limit"]);
}

#[test]
fn a_packed_chat_opens_across_blocks() {
    let (mut desk, mut window) = a_desk();
    let text = ChatFile { harness: Harness::Codex, ..a_chat(&desk, "packed", vec![asks_for(&"padding ".repeat(20000)), answers("After the first compressed block.")]).0 }.text();
    files(&desk).put("/acc/codex/sessions/2026/12/01/rollout-2026-12-01T10-00-00-packed.jsonl.zst", index::proofs::packed(text.as_bytes()));
    has_chats(&mut desk, &[]);
    assert_eq!(does(&mut desk, &mut window, open(&turns("packed", 2, 2))).unwrap().text, "[2 agent]\nAfter the first compressed block.");
}
