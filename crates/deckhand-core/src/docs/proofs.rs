//! What a document promises to everybody who has it open.

mod folders;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::{
        Command, CommandName,
        desk::{DocDecision, TabClose, UnsavedFate},
        files::{DocAtPath, DocChange, DocClose, DocEdit, DocInTab, DocOfId, DocOpen, DocOpenReply, DocRedo, DocRevReply, DocState, DocTarget, DocUndo, LineEnd},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, DocId, SessionId, TabId},
    limits::{DOC_BYTES_MAX, DOC_EDIT_BYTES_MAX, DOC_OPS_MAX},
    message::{ClientMessage, CoreMessage, DocPatch, Final, Finally, Finished, FromCore, ResultMessage, Said, read_core, write},
    number::{Count, Serial},
    policy::{Level, Reach},
    text::FileArg,
    view::ViewName,
    which::{OneTab, OrAll},
};
use serde_json::json;

use super::{
    Docs,
    change::{Author, HISTORY_BYTES_MAX, HISTORY_MAX, How, take, takes_back},
    edit::{self, Edit, transform},
    edit_cases::{Dice, Marks, Unit, after, in_bytes, is_a_place},
    let_go, save, shows,
    undo::{GROUPS_MAX, Revs, Stack, Whose},
};
use crate::{
    engine::{
        Cx, ends,
        io::Event,
        outbox::{Next, Sending},
        testing::{Desk, Ends, HOME, Heard, Someone, a_machine, always, finished, may, on_disk},
        tokens::{Gets, Token},
    },
    limits::{CLIENT_WAIT, DOCS_LEFT_BYTES_MAX, OUTBOX_BYTES_MAX, REST},
    model::place::Place,
    sessions,
    views::See,
    workspace::Workspace,
};

pub(crate) mod disk;

/// In the folder of a project.
fn path(name: &str) -> String {
    format!("{HOME}/site/{name}")
}
fn place(name: &str) -> Place {
    Place::new(&path(name)).unwrap()
}

// ---- without a core: a batch is moved over all that came since, and each client's copy goes the same way

/// Edits by the units that they are of.
type InUnits = Vec<(usize, usize, Vec<Unit>)>;
/// Every edit of a text with so many units.
fn every_edit(units: usize, inserts: &[&[Unit]]) -> Vec<InUnits> {
    let ranges = (0..=units).flat_map(|from| (from..=units).map(move |to| (from, to)));
    ranges.flat_map(|(from, to)| inserts.iter().filter(move |insert| from < to || !insert.is_empty()).map(move |insert| vec![(from, to, insert.to_vec())])).collect()
}

/// A client's own copy of a text, as the window and the page have one: it shows at once what is typed in it, sends one batch at
/// a time, and moves it over those of the others that come in between.
#[derive(Clone, Debug)]
struct Copy {
    by: Serial,
    text: String,
    /// The last batch that it has.
    rev: usize,
    sent: Option<Vec<Edit>>,
}
impl Copy {
    fn new(by: Serial, text: &str) -> Self {
        Self { by, text: text.into(), rev: 0, sent: None }
    }
    fn types(&mut self, edits: Vec<Edit>) {
        self.text = after(&self.text, &edits);
        assert!(self.sent.replace(edits).is_none(), "one at a time");
    }
    fn is_told(&mut self, by: Serial, edits: &[Edit]) {
        self.rev += 1;
        let Some(sent) = &mut self.sent else {
            self.text = after(&self.text, edits);
            return;
        };
        let first = self.by < by;
        self.text = after(&self.text, &transform(edits, sent, !first));
        *sent = transform(sent, edits, first);
    }
    fn has_its_answer(&mut self) {
        self.rev += 1;
        self.sent = None;
    }
}

/// The text and its batches, as the core has them, and the same by the model.
#[derive(Clone)]
struct Both {
    text: String,
    batches: Vec<(Serial, Vec<Edit>)>,
    /// The text after each batch, and what each did.
    units: Vec<Vec<Unit>>,
    marks: Vec<Marks>,
}
impl Both {
    fn new(text: &[Unit]) -> Self {
        Self { text: text.concat(), batches: vec![], units: vec![text.to_vec()], marks: vec![] }
    }
    fn takes(&mut self, by: Serial, base: usize, edits: &InUnits) {
        let mut moved = in_bytes(&self.units[base], edits);
        let mut marks = Marks::of(self.units[base].len(), edits);
        for ((other, theirs), their_marks) in self.batches[base..].iter().zip(&self.marks[base..]) {
            moved = transform(&moved, theirs, by < *other);
            marks = marks.over(their_marks, by < *other);
        }
        self.text = after(&self.text, &moved);
        self.units.push(marks.after(self.units.last().unwrap()));
        self.batches.push((by, moved));
        self.marks.push(marks);
        assert_eq!(self.text, self.units.last().unwrap().concat(), "{:?}", self.batches);
    }
}

/// Every sequence of so many edits, by every client, on every text that it can have by then.
fn each(both: &Both, copies: &[Copy], steps: usize, inserts: &[&[Unit]], seen: &mut [usize; 3]) {
    if steps == 0 {
        seen[0] += 1;
        for copy in copies {
            let mut copy = copy.clone();
            both.batches[copy.rev..].iter().for_each(|(by, edits)| copy.is_told(*by, edits));
            assert_eq!(copy.text, both.text, "{:?}", both.batches);
        }
        return;
    }
    for n in 0..copies.len() {
        for base in copies[n].rev..=both.batches.len() {
            for edits in every_edit(both.units[base].len(), inserts) {
                let (mut both, mut copies) = (both.clone(), copies.to_vec());
                let since = both.batches[copies[n].rev..].to_vec();
                let (now, later) = since.split_at(base - copies[n].rev);
                let copy = &mut copies[n];
                now.iter().for_each(|(by, edits)| copy.is_told(*by, edits));
                copy.types(in_bytes(&both.units[base], &edits));
                both.takes(copy.by, base, &edits);
                later.iter().for_each(|(by, edits)| copy.is_told(*by, edits));
                copy.has_its_answer();
                seen[1] += usize::from(!later.is_empty());
                seen[2] += usize::from(later.len() > 1);
                each(&both, &copies, steps - 1, inserts, seen);
            }
        }
    }
}

/// The text is `é` and a line end. Two and three clients, three edits, each a deletion of any part, an `é` put anywhere, or
/// both: every one of them, on every text that its client can have by then.
#[test]
fn every_short_sequence_comes_to_the_same_text_for_everybody() {
    for (clients, at_least) in [(2, 10_000), (3, 10_000)] {
        let text: [Unit; 2] = ["é", "\r\n"];
        let copies: Vec<_> = (1..=clients).map(|by: u32| Copy::new(by.into(), &text.concat())).collect();
        let mut seen = [0; 3];
        each(&Both::new(&text), &copies, 3, &[&[], &["é"]], &mut seen);
        println!("{clients} clients: {seen:?}");
        assert!(seen[0] > at_least && seen[1] > 0 && seen[2] > 0, "{clients} clients: {seen:?}");
    }
}

// ---- on a core

/// Somebody with a document open, and their copy of it.
struct Page {
    who: Someone,
    doc: DocId,
    copy: String,
    rev: Count,
    serial: Serial,
    saved: Option<Count>,
    /// The edit that has no answer yet, moved over whatever has come since.
    sent: Option<Vec<Edit>>,
}
/// How this client names a file: its path, or its handle for whoever isn't at this machine.
fn by_path(desk: &Desk, who: &Someone, file: &Place) -> DocTarget {
    let see = See { model: desk.model(), who: &desk.caller(who).unwrap(), client: None };
    DocTarget::Path(DocAtPath { path: see.file(file) })
}
fn by_tab(tab: u64) -> DocTarget {
    DocTarget::Tab(DocInTab { tab: TabId::here(tab) })
}
fn one(at: usize, delete: usize, insert: &str) -> Vec<Edit> {
    vec![Edit { at, delete, insert: insert.into() }]
}
fn change(at: usize, delete: usize, insert: &str) -> Vec<DocChange> {
    edit::tell(&one(at, delete, insert))
}
fn count(n: usize) -> Count {
    Count::new(n as u64).unwrap()
}

/// A file that everybody may read and write.
fn there_is(desk: &mut Desk, name: &str, text: impl Into<Vec<u8>>) {
    desk.there.0.borrow().files.put(path(name), text);
    desk.does(|cx| {
        cx.model[Workspace].allow(place(""), true, false);
        cx.show_folder(&place(""));
    });
}
fn desk_with(name: &str, text: &str) -> Desk {
    let mut desk = Desk::new();
    there_is(&mut desk, name, text);
    desk
}
fn agent(desk: &mut Desk, n: u64) -> Someone {
    desk.does(|cx| may(cx, n, Level::Free, Some(Reach::AllLocal)));
    desk.program(Token { caller: Caller::Agent { agent: AgentId::here(n), role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: None, session: None, good: always() })
}
fn is_final(message: &CoreMessage) -> bool {
    matches!(message, CoreMessage::Result(ResultMessage { result: Said::Final(_), .. }) | CoreMessage::Finished(_))
}
/// The answer to `doc.open`, with its text.
fn asks_to_open(desk: &mut Desk, who: &mut Someone, target: DocTarget, attach: bool) -> (DocOpenReply, String) {
    desk.asks(who, DocOpen { target, attach: Some(attach), interactive: Some(attach) });
    if desk.is_at_work("Reads") {
        desk.works("Reads");
    }
    is_opened(desk, who)
}
fn is_opened(desk: &mut Desk, who: &mut Someone) -> (DocOpenReply, String) {
    let answer = match desk.hears_until(who, is_final).pop().expect("an answer") {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => answer,
        other => panic!("{other:?}"),
    };
    let reply = answer.read::<DocOpen>().unwrap();
    let text = String::from_utf8(desk.bytes(who.link, &reply.text)).unwrap();
    (reply, text)
}
fn is_refused(answer: Heard) -> ErrorCode {
    match answer {
        Heard::Refused(code) => code,
        Heard::Finished(answer) => is_refused(*answer),
        other => panic!("{other:?}"),
    }
}

/// The answer that an open which had to read the file came to.
fn is_refused_at_last(desk: &mut Desk, who: &mut Someone) -> ErrorCode {
    is_refused(Heard::of(desk.hears_until(who, is_final).pop().expect("an answer")))
}

impl Page {
    fn of(desk: &mut Desk, mut who: Someone, target: DocTarget) -> Self {
        let (reply, copy) = asks_to_open(desk, &mut who, target, true);
        Self { who, doc: reply.doc, copy, rev: reply.rev, serial: reply.serial, saved: reply.saved, sent: None }
    }
    fn at(desk: &mut Desk, who: Someone, name: &str) -> Self {
        let target = by_path(desk, &who, &place(name));
        Self::of(desk, who, target)
    }
    fn window(desk: &mut Desk, name: &str) -> Self {
        let who = desk.window();
        Self::at(desk, who, name)
    }
    fn browser(desk: &mut Desk, name: &str) -> Self {
        let who = desk.browser();
        Self::at(desk, who, name)
    }
    /// It opens the document anew, and has what is there now.
    fn opens_again(&mut self, desk: &mut Desk) -> DocOpenReply {
        let target = by_path(desk, &self.who, &desk.model()[Docs].doc(self.doc).unwrap().place);
        let (reply, copy) = asks_to_open(desk, &mut self.who, target, true);
        (self.copy, self.rev, self.saved, self.sent) = (copy, reply.rev, reply.saved, None);
        assert_eq!((reply.doc, reply.serial), (self.doc, self.serial), "it is the same document, and the same client");
        reply
    }

    fn takes(&mut self, patch: DocPatch) {
        assert_eq!((patch.doc, patch.rev.get()), (self.doc, self.rev.get() + 1), "one is missing, or came twice");
        (self.rev, self.saved) = (patch.rev, patch.saved);
        let theirs = edit::read(patch.changes, usize::MAX).unwrap();
        let first = self.serial < patch.by;
        self.copy = after(&self.copy, &transform(&theirs, self.sent.as_deref().unwrap_or_default(), !first));
        // (also if nothing is left of it, its answer still comes, with a revision)
        self.sent = self.sent.take().map(|ours| transform(&ours, &theirs, first));
    }
    /// The next message on its link. It takes in a patch and the answer to an edit, and gives back any other.
    fn next(&mut self, desk: &mut Desk) -> Option<Option<CoreMessage>> {
        let mut said = desk.hears_until(&mut self.who, |_| true);
        assert!(said.len() < 2, "{said:?}");
        Some(match said.pop()? {
            CoreMessage::DocPatch(patch) => {
                self.takes(patch);
                None
            }
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) if self.sent.is_some() => {
                self.rev = answer.read::<DocEdit>().unwrap().rev;
                self.sent = None;
                None
            }
            other => Some(other),
        })
    }
    /// Everything that has come.
    fn reads(&mut self, desk: &mut Desk) -> Vec<CoreMessage> {
        std::iter::from_fn(|| self.next(desk)).flatten().collect()
    }
    fn answer(&mut self, desk: &mut Desk) -> Final {
        let said = self.reads(desk);
        let [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })] = &said[..] else { panic!("{said:?}") };
        answer.clone()
    }
    /// It types in its copy, whatever has come to the core since, and shows it at once.
    fn sends(&mut self, desk: &mut Desk, edits: Vec<Edit>, group: Option<u32>) {
        assert!(self.sent.is_none(), "one at a time");
        desk.asks(&mut self.who, DocEdit { doc: self.doc, base_rev: self.rev, changes: edit::tell(&edits), group: group.map(Serial::from) });
        self.copy = after(&self.copy, &edits);
        self.sent = Some(edits);
    }
    /// The same, and it waits until it knows how the document is now.
    fn types(&mut self, desk: &mut Desk, edits: Vec<Edit>, group: Option<u32>) {
        assert!(self.reads(desk).is_empty());
        self.sends(desk, edits, group);
        assert!(self.reads(desk).is_empty());
        assert_eq!(self.copy, text(desk, self.doc));
    }
    /// Whether there was something to take back.
    fn undoes(&mut self, desk: &mut Desk, redo: bool) -> bool {
        assert!(self.reads(desk).is_empty());
        if redo {
            desk.asks(&mut self.who, DocRedo { doc: self.doc })
        } else {
            desk.asks(&mut self.who, DocUndo { doc: self.doc })
        };
        let answer = self.answer(desk);
        if let Final::Ok(_) = &answer {
            assert_eq!(answer.read::<DocUndo>().unwrap(), DocRevReply { rev: self.rev }, "its patch comes with the answer");
            assert_eq!(self.copy, text(desk, self.doc));
            return true;
        }
        false
    }
    fn closes(&mut self, desk: &mut Desk, which: OrAll<OneTab>, losing: Option<Count>) -> Final {
        desk.asks(&mut self.who, DocClose { doc: self.doc, which, losing });
        self.answer(desk)
    }
}
fn is_closed(answer: Final) -> bool {
    answer.read::<DocClose>().unwrap().closed
}
fn text(desk: &Desk, doc: DocId) -> String {
    String::from_utf8(desk.model()[Docs].doc(doc).unwrap().text.bytes().to_vec()).unwrap()
}
fn is_open(desk: &Desk, doc: DocId) -> bool {
    desk.model()[Docs].doc(doc).is_ok()
}
/// Somebody else's edits, all in one turn, without a client.
fn writes(desk: &mut Desk, doc: DocId, by: u32, times: usize, edits: impl Fn(usize) -> Vec<Edit>) {
    desk.does(|cx| {
        for n in 0..times {
            let author = Author { whose: Whose { caller: Caller::Script {}, tab: Some(TabId::here(100 + u64::from(by))) }, by: by.into() };
            take(cx, doc, author, edits(n), How::Edit(None)).unwrap();
        }
    });
}
/// What workers have begun with the copies of unsaved text is over.
pub(crate) fn copies_are_done(desk: &mut Desk) {
    desk.later(Duration::ZERO);
    while let Some(job) = ["Keeps", "Clears"].into_iter().find(|job| desk.is_at_work(job)) {
        desk.works(job);
        desk.later(Duration::ZERO);
    }
}
/// Its text gets into its file.
fn is_saved(desk: &mut Desk, doc: DocId) {
    desk.does(|cx| save(cx, doc).unwrap());
    desk.works("Save");
}

// ---- edits

/// What a refused edit leaves: everything as it was.
fn is_as_before(desk: &mut Desk, page: &mut Page, other: &mut Page, changes: Vec<DocChange>, base: Count) -> ErrorCode {
    let doc = page.doc;
    let state = |desk: &Desk| (desk.model()[Docs].doc(doc).unwrap().clone(), desk.model()[Docs].history.len());
    page.reads(desk);
    other.reads(desk);
    let before = state(desk);
    desk.asks(&mut page.who, DocEdit { doc: page.doc, base_rev: base, changes, group: None });
    let code = is_refused(desk.answer(&mut page.who));
    assert_eq!((state(desk), other.reads(desk)), (before, vec![]));
    code
}
#[test]
fn an_edit_goes_in_whole_or_not_at_all() {
    let mut desk = desk_with("a.md", "a\u{f1}b\r\nc");
    let (mut page, mut other) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    let two = |a: Vec<Edit>, b: Vec<Edit>| edit::tell(&[a, b].concat());
    let bad = |page: &Page| {
        let end = page.copy.len();
        let far = DocChange { at: count(5), delete: Count::MAX, insert: "x".into() };
        let huge = DocChange { at: Count::MAX, delete: Count::MAX, insert: "x".into() };
        // inside a letter, inside a line end, in no order, one over the other, past the end, and one good one beside a bad one
        [change(2, 0, "x"), change(5, 0, "x"), change(1, 1, ""), change(4, 1, ""), two(one(3, 1, ""), one(0, 0, "x")), two(one(0, 3, ""), one(1, 2, ""))]
            .into_iter()
            .chain([change(end, 1, ""), change(end + 1, 0, "x"), vec![far], vec![huge], vec![], two(one(0, 0, "ok"), one(2, 0, "x"))])
            .collect::<Vec<_>>()
    };
    for changes in bad(&page) {
        assert_eq!(is_as_before(&mut desk, &mut page, &mut other, changes.clone(), Count::default()), ErrorCode::BadArguments, "{changes:?}");
    }
    assert_eq!(is_as_before(&mut desk, &mut page, &mut other, change(0, 0, "x"), count(1)), ErrorCode::BadArguments, "a revision that isn't there yet");
    // The same for a text that isn't the last one. (Whether it was inside a letter then, nobody can tell any more.)
    other.types(&mut desk, one(7, 0, "!"), None);
    page.reads(&mut desk);
    for changes in bad(&page) {
        let code = is_as_before(&mut desk, &mut page, &mut other, changes.clone(), Count::default());
        assert!(matches!(code, ErrorCode::BadArguments | ErrorCode::Stale), "{changes:?}: {code:?}");
    }
    // A text that nobody changes here.
    desk.does(|cx| cx.model[Workspace].allow(place(""), true, true));
    let now = page.rev;
    assert_eq!(is_as_before(&mut desk, &mut page, &mut other, change(0, 0, "x"), now), ErrorCode::NoAccess);
    desk.asks(&mut page.who, DocUndo { doc: page.doc });
    assert_eq!(is_refused(desk.answer(&mut page.who)), ErrorCode::NoAccess);
}

/// Moved over the edit that took the `X` out, it would come between the two halves of what is a line end by now.
#[test]
fn an_edit_that_ends_up_inside_a_line_end_is_made_again() {
    let mut desk = desk_with("a.md", "\rX\n");
    let (mut page, mut other) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    other.types(&mut desk, one(1, 1, ""), None);
    assert_eq!(is_as_before(&mut desk, &mut page, &mut other, change(1, 0, "y"), Count::default()), ErrorCode::Stale);
    // The undo of the other would, too. It is refused whole, and can still be done.
    page.reads(&mut desk);
    let before = desk.model()[Docs].doc(page.doc).unwrap().clone();
    assert!(!other.undoes(&mut desk, false));
    assert_eq!(desk.model()[Docs].doc(page.doc).unwrap(), &before);
}
/// v1's `doc_undo_refused_whole`: one of the two could be taken back, and isn't without the other.
#[test]
fn a_group_is_taken_back_whole_or_not_at_all() {
    let mut desk = desk_with("a.md", "\rX\n");
    let mut page = Page::window(&mut desk, "a.md");
    page.types(&mut desk, one(1, 1, ""), Some(5));
    page.types(&mut desk, one(2, 0, "z"), Some(5));
    let before = desk.model()[Docs].doc(page.doc).unwrap().clone();
    assert!(!page.undoes(&mut desk, false));
    let now = desk.model()[Docs].doc(page.doc).unwrap();
    assert_eq!((now, now.undo.len(), page.copy.as_str()), (&before, 1, "\r\nz"));
}

/// Whoever types counts their own steps. Others can take away all that one did before it arrives: then it is still that step which an
/// undo takes back, and not the one before it.
#[test]
fn a_step_of_which_nothing_is_left_is_still_a_step() {
    let mut desk = desk_with("a.md", "ab");
    let (mut page, mut other) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    page.types(&mut desk, one(0, 0, "x"), Some(1));
    page.types(&mut desk, vec![], Some(2));
    for (redo, text) in [(false, "xab"), (false, "ab"), (true, "xab"), (true, "xab")] {
        assert!(page.undoes(&mut desk, redo), "{redo}, {text}");
        assert_eq!(page.copy, text);
    }
    assert!(!page.undoes(&mut desk, true), "there is no third");
    other.reads(&mut desk);
    assert_eq!(other.copy, "xab");
    // Without a step of its own it would be nothing at all.
    let now = page.rev;
    assert_eq!(is_as_before(&mut desk, &mut page, &mut other, vec![], now), ErrorCode::BadArguments);
}

#[test]
fn only_so_many_edits_are_remembered() {
    let mut desk = desk_with("a.md", "");
    let (mut page, mut other) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    writes(&mut desk, page.doc, 9, HISTORY_MAX as usize + 2, |_| one(0, 0, "z"));
    other.reads(&mut desk);
    assert_eq!(is_as_before(&mut desk, &mut page, &mut other, change(0, 0, "q"), count(1)), ErrorCode::Stale, "one too many since");
    assert_eq!(desk.model()[Docs].history.len() as u64, HISTORY_MAX);
    desk.asks(&mut page.who, DocEdit { doc: page.doc, base_rev: count(2), changes: change(0, 0, "q"), group: None });
    assert!(page.sent.is_none() && page.reads(&mut desk).len() == 1);
    assert_eq!(text(&desk, page.doc).len() as u64, HISTORY_MAX + 3);
}
/// The same for an undo: as far back as the history has it, and no further.
#[test]
fn only_what_the_history_still_has_can_be_undone() {
    for (others, says) in [(HISTORY_MAX - 1, Heard::Done), (HISTORY_MAX, Heard::Refused(ErrorCode::NotNow))] {
        let mut desk = desk_with("a.md", "");
        let mut page = Page::window(&mut desk, "a.md");
        page.types(&mut desk, one(0, 0, "x"), None);
        page.closes(&mut desk, OrAll::ALL, None);
        writes_in_one_group(&mut desk, page.doc, others);
        desk.asks(&mut page.who, DocUndo { doc: page.doc });
        assert_eq!(desk.answer(&mut page.who), says);
        assert_eq!(text(&desk, page.doc).contains('x'), says != Heard::Done);
    }
}
/// What was brought back is taken back once more, also if the history has only the undo and the redo of it left.
#[test]
fn a_redo_can_be_undone_also_if_the_edit_itself_is_forgotten() {
    let mut desk = desk_with("a.md", "");
    let mut page = Page::window(&mut desk, "a.md");
    page.types(&mut desk, one(0, 0, "x"), None);
    assert!(page.undoes(&mut desk, false) && page.undoes(&mut desk, true));
    page.closes(&mut desk, OrAll::ALL, None);
    writes_in_one_group(&mut desk, page.doc, HISTORY_MAX - 2);
    assert_eq!(desk.model()[Docs].doc(page.doc).unwrap().oldest, count(1));
    desk.asks(&mut page.who, DocUndo { doc: page.doc });
    assert_eq!((desk.answer(&mut page.who), text(&desk, page.doc).contains('x')), (Heard::Done, false));
}
/// Somebody else's edits, all one group, so that the pile keeps what was there before.
fn writes_in_one_group(desk: &mut Desk, doc: DocId, times: u64) {
    desk.does(|cx| {
        for _ in 0..times {
            let author = Author { whose: Whose { caller: Caller::Script {}, tab: None }, by: 9.into() };
            take(cx, doc, author, one(0, 0, "z"), How::Edit(Some(1.into()))).unwrap();
        }
    });
}
/// And only so many groups, whoever they are of.
#[test]
fn an_edit_on_a_full_pile_pushes_out_the_oldest_group() {
    for (others, is_there) in [(GROUPS_MAX - 1, true), (GROUPS_MAX, false)] {
        let mut desk = desk_with("a.md", "");
        let mut page = Page::window(&mut desk, "a.md");
        page.types(&mut desk, one(0, 0, "x"), None);
        writes(&mut desk, page.doc, 9, others, |_| one(0, 0, "z"));
        assert_eq!(page.undoes(&mut desk, false), is_there);
        assert_eq!(page.copy.contains('x'), !is_there);
        // What was taken back is a pile of its own, and as high.
        if is_there {
            desk.does(|cx| {
                for n in 0..GROUPS_MAX as u64 {
                    let author = Author { whose: Whose { caller: Caller::Script {}, tab: None }, by: 9.into() };
                    take(cx, page.doc, author, one(0, 0, "z"), How::Undoes(Revs::one(GROUPS_MAX as u64 - n))).unwrap();
                }
            });
            assert!(!page.undoes(&mut desk, true));
            assert_eq!(desk.model()[Docs].doc(page.doc).unwrap().redo.len(), GROUPS_MAX);
        }
    }
}
/// As much as one edit may have goes in, in the order in which it is written. One more is refused whole.
#[test]
fn an_edit_has_only_so_many_changes_and_so_much_text() {
    let mut desk = desk_with("a.md", "()");
    let (mut page, mut other) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    let numbers = |n: usize| (0..n).flat_map(|n| one(1, 0, &format!("{n},"))).collect::<Vec<_>>();
    let long = "x".repeat(DOC_EDIT_BYTES_MAX);
    let two = |second: &str| [one(1, 0, &long[1..]), one(1, 0, second)].concat();
    for (most, more) in [(numbers(DOC_OPS_MAX), numbers(DOC_OPS_MAX + 1)), (two("y"), two("yz"))] {
        let now = page.rev;
        assert_eq!(is_as_before(&mut desk, &mut page, &mut other, edit::tell(&more), now), ErrorCode::BadArguments);
        let want = format!("({}{}", most.iter().map(|edit| &*edit.insert).collect::<String>(), &page.copy[1..]);
        page.types(&mut desk, most, None);
        other.reads(&mut desk);
        assert!(page.copy == want && other.copy == want);
    }
}
/// The disk has no room for what the core keeps of a command. Then nothing of it was done, nobody heard of it, and it can be done
/// later. (So with a full disk nobody types or opens anything: `rust-core-engine.md`, §4.)
#[test]
fn what_couldnt_be_stored_was_not_done() {
    let mut desk = desk_with("a.md", "text");
    let (mut window, mut other) = (desk.window(), Page::browser(&mut desk, "a.md"));
    let doc = other.doc;
    let target = by_path(&desk, &window, &place("a.md"));
    let commands: [Command; 5] = [
        DocOpen { target, attach: Some(true), interactive: Some(true) }.into(),
        DocEdit { doc, base_rev: count(0), changes: change(0, 0, "y"), group: None }.into(),
        DocUndo { doc }.into(),
        DocRedo { doc }.into(),
        DocClose { doc, which: OrAll::ALL, losing: None }.into(),
    ];
    let state = |desk: &Desk| (desk.model()[Docs].doc(doc).cloned().ok(), desk.model()[Docs].history.len(), desk.model()[Docs].views.len());
    let mut asks = |desk: &mut Desk, command: &Command, is_full: bool| {
        desk.there.0.borrow_mut().trouble = is_full.then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        desk.asks(&mut window, command.clone());
        let answer = desk.hears_until(&mut window, is_final).pop().unwrap();
        if let (CommandName::DocOpen, CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })) = (command.name(), &answer)
            && let Ok(reply) = answer.clone().read::<DocOpen>()
        {
            desk.bytes(window.link, &reply.text);
        }
        Heard::of(answer)
    };
    for command in &commands {
        let before = state(&desk);
        assert_eq!(asks(&mut desk, command, true), Heard::Refused(ErrorCode::DiskFull), "{command:?}");
        assert_eq!((state(&desk), other.reads(&mut desk)), (before, vec![]), "{command:?}");
        assert_eq!(asks(&mut desk, command, false), Heard::Done, "{command:?}");
        other.reads(&mut desk);
        assert_eq!(other.copy, text(&desk, doc), "{command:?}");
    }
    assert_eq!((other.copy.as_str(), other.rev, desk.model()[Docs].views.len()), ("ytext", count(3), 1));
}
/// One client has several documents, and is told of each which one it is.
#[test]
fn a_client_with_two_documents_keeps_them_apart() {
    let mut desk = desk_with("a.md", "a");
    there_is(&mut desk, "b.md", "b");
    let mut both = desk.browser();
    let docs = ["a.md", "b.md"].map(|name| {
        let target = by_path(&desk, &both, &place(name));
        asks_to_open(&mut desk, &mut both, target, true).0.doc
    });
    let agent = agent(&mut desk, 1);
    let mut others = [Page::window(&mut desk, "a.md"), Page::at(&mut desk, agent, "b.md")];
    let mut told_of = |desk: &mut Desk, n: usize| {
        others[n].types(desk, one(0, 0, "x"), None);
        let of = |message| if let CoreMessage::DocPatch(patch) = message { Some((patch.doc, patch.rev)) } else { None };
        desk.hears(&mut both).into_iter().filter_map(of).collect::<Vec<_>>()
    };
    assert_eq!((told_of(&mut desk, 1), told_of(&mut desk, 0)), (vec![(docs[1], count(1))], vec![(docs[0], count(1))]));
    desk.asks(&mut both, DocClose { doc: docs[0], which: OrAll::ALL, losing: None });
    desk.hears(&mut both);
    let mut told_of = |desk: &mut Desk, n: usize| {
        others[n].types(desk, one(0, 0, "x"), None);
        told(desk, &mut both).len()
    };
    assert_eq!((told_of(&mut desk, 0), told_of(&mut desk, 1)), (0, 1));
    desk.leaves(&both);
    assert_eq!(desk.model()[Docs].views.len(), 2, "the two others");
}
/// Whoever still has a document of the core before gets no other one by its id.
#[test]
fn no_id_means_another_document_after_a_restart() {
    let mut desk = desk_with("a.md", "text");
    let page = Page::window(&mut desk, "a.md");
    desk.restart(Ends::Killed);
    there_is(&mut desk, "b.md", "other");
    let again = Page::window(&mut desk, "b.md");
    assert_ne!(again.doc, page.doc);
    let mut window = again.who;
    let doc = page.doc;
    let commands: [Command; 3] =
        [DocEdit { doc, base_rev: count(0), changes: change(0, 0, "x"), group: None }.into(), DocUndo { doc }.into(), DocClose { doc, which: OrAll::ALL, losing: Some(count(0)) }.into()];
    for command in commands {
        let name = command.name();
        desk.asks(&mut window, command);
        assert_eq!(is_refused(desk.answer(&mut window)), ErrorCode::NotFound, "{name}");
    }
    assert_eq!(text(&desk, again.doc), "other");
}

/// A tab shows another file by now. Whoever has something of the first one that isn't sent asks for it by its id, and gets that one or
/// none.
#[test]
fn a_document_is_opened_again_by_its_id_whatever_its_tab_shows() {
    let mut desk = desk_with("a.md", "a");
    there_is(&mut desk, "b.md", "b");
    desk.does(|cx| shows(cx, TabId::here(1), place("a.md")));
    let who = desk.browser();
    let mut page = Page::of(&mut desk, who, by_tab(1));
    page.types(&mut desk, one(1, 0, "x"), None);
    desk.does(|cx| shows(cx, TabId::here(1), place("b.md")));
    let by_id = |doc| DocTarget::Doc(DocOfId { doc, for_tab: Some(TabId::here(1)) });
    let (reply, copy) = asks_to_open(&mut desk, &mut page.who, by_id(page.doc), true);
    assert_eq!((reply.doc, copy.as_str(), reply.mine), (page.doc, "ax", Some(count(1))));
    let (other, copy) = asks_to_open(&mut desk, &mut page.who, by_tab(1), true);
    assert_eq!((other.doc == page.doc, copy.as_str()), (false, "b"));
    // it is open in that tab only if that is what the tab shows
    asks_to_open(&mut desk, &mut page.who, by_id(other.doc), true);
    let views: Vec<_> = desk.model()[Docs].views.iter().map(|((doc, _, tab), _)| (*doc, *tab)).collect();
    assert_eq!(views, [(page.doc, None), (other.doc, Some(TabId::here(1)))]);
    // it is told of both from now on
    for name in ["a.md", "b.md"] {
        Page::window(&mut desk, name).types(&mut desk, one(0, 0, "y"), None);
    }
    assert_eq!(told(&mut desk, &mut page.who).len(), 2);
    // nobody gets at it by its id who couldn't by its path, and one that isn't there any more is no other one
    desk.does(|cx| cx.model[Workspace].allow(place(""), false, false));
    desk.asks(&mut page.who, DocOpen { target: by_id(page.doc), attach: Some(true), interactive: None });
    assert_eq!(is_refused(desk.answer(&mut page.who)), ErrorCode::OutsideProject);
    desk.restart(Ends::Killed);
    there_is(&mut desk, "b.md", "b");
    let mut again = Page::window(&mut desk, "b.md");
    desk.asks(&mut again.who, DocOpen { target: by_id(page.doc), attach: Some(true), interactive: None });
    assert_eq!(is_refused(desk.answer(&mut again.who)), ErrorCode::NotFound);
}

/// The same by what they take.
#[test]
fn only_so_much_of_the_history_is_kept() {
    let mut desk = desk_with("a.md", "");
    let mut page = Page::window(&mut desk, "a.md");
    page.types(&mut desk, one(0, 0, "x"), None);
    // (it is told nothing more, and the document stays: it isn't saved)
    page.closes(&mut desk, OrAll::ALL, None);
    const SOME: usize = 4 << 20;
    // (each takes as much for its text as for the one that it replaces)
    let most = HISTORY_BYTES_MAX / (2 * SOME);
    writes(&mut desk, page.doc, 9, most + 2, |n| one(0, if n > 0 { SOME } else { 0 }, &char::from(b'a' + n as u8).to_string().repeat(SOME)));
    let doc = desk.model()[Docs].doc(page.doc).unwrap();
    assert!(doc.history_bytes > HISTORY_BYTES_MAX - 4 * SOME && doc.history_bytes <= HISTORY_BYTES_MAX, "{}", doc.history_bytes);
    desk.asks(&mut page.who, DocEdit { doc: page.doc, base_rev: count(1), changes: change(0, 0, "q"), group: None });
    assert_eq!(is_refused(desk.answer(&mut page.who)), ErrorCode::Stale);
    desk.asks(&mut page.who, DocUndo { doc: page.doc });
    assert_eq!(is_refused(desk.answer(&mut page.who)), ErrorCode::NotNow, "nor can anything so old be taken back");
}
#[test]
fn no_document_gets_larger_than_one_can_be() {
    let mut desk = desk_with("a.md", "");
    let (mut page, mut other) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    writes(&mut desk, page.doc, 9, 20, |_| one(0, 0, &"x".repeat(DOC_BYTES_MAX as usize / 20)));
    page.reads(&mut desk);
    other.reads(&mut desk);
    let now = page.rev;
    assert_eq!(is_as_before(&mut desk, &mut page, &mut other, change(0, 0, "x"), now), ErrorCode::TooLarge);
}

/// At one place what the user types here comes first, then what they type in a browser, then an agent's.
#[test]
fn the_users_own_text_comes_first() {
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let mut desk = desk_with("a.md", "()");
        let agent = agent(&mut desk, 1);
        let mut pages = [Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"), Page::at(&mut desk, agent, "a.md")];
        for n in order {
            pages[n].sends(&mut desk, one(1, 0, ["w", "b", "a"][n]), None);
        }
        for page in &mut pages {
            page.reads(&mut desk);
            assert_eq!((page.copy.as_str(), text(&desk, page.doc).as_str()), ("(wba)", "(wba)"), "{order:?}");
        }
    }
}

/// Two of one kind have an order, too, however near their ids are. Each has shown its own text by then.
#[test]
fn two_browsers_that_type_at_one_place_see_the_same_text() {
    for order in [[0, 1], [1, 0]] {
        let mut desk = desk_with("a.md", "()");
        let mut pages = [0, 1].map(|_| Page::browser(&mut desk, "a.md"));
        assert!(pages[0].serial < pages[1].serial);
        for n in order {
            pages[n].sends(&mut desk, one(1, 0, ["1", "2"][n]), None);
        }
        for page in &mut pages {
            page.reads(&mut desk);
            assert_eq!((page.copy.as_str(), text(&desk, page.doc).as_str()), ("(12)", "(12)"), "{order:?}");
        }
    }
}

/// Every two edits on a core, with a third client that only looks. That the core does what `transform` does, and what each is told
/// of it: the long proof is above.
#[test]
fn every_two_edits_come_to_the_same_text_for_everybody() {
    let text_of: [Unit; 2] = ["\u{e9}", "\r\n"];
    let mut desk = desk_with("a.md", &text_of.concat());
    let agent = agent(&mut desk, 1);
    let mut pages = [Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"), Page::at(&mut desk, agent, "a.md")];
    let edits = every_edit(2, &[&[], &["\u{e9}"], &["x", "\r\n"]]);
    let mut cases = 0;
    for a in &edits {
        for b in &edits {
            for (first, second) in [(0, 1), (1, 0)] {
                let mut both = Both::new(&text_of);
                for (n, it) in [(first, a), (second, b)] {
                    let edits = in_bytes(&text_of, it);
                    pages[n].sends(&mut desk, edits, None);
                    both.takes(pages[n].serial, 0, it);
                }
                for page in &mut pages {
                    assert!(page.reads(&mut desk).is_empty());
                    assert_eq!((&page.copy, &text(&desk, page.doc)), (&both.text, &both.text), "{a:?}, {b:?}");
                }
                // the text as it was, for the next two
                let all = one(0, both.text.len(), &text_of.concat());
                pages[2].types(&mut desk, all, None);
                pages.iter_mut().for_each(|page| assert!(page.reads(&mut desk).is_empty()));
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 2 * 15 * 15);
}

// ---- undo

/// By v1's code (`doc_undo_apply` moves each inverse over the whole history) the second undo finds the `a` deleted, does nothing,
/// and the `a` stays for good.
#[test]
fn what_was_typed_deleted_and_brought_back_can_still_be_undone() {
    let mut desk = desk_with("a.md", "");
    let mut page = Page::window(&mut desk, "a.md");
    page.types(&mut desk, one(0, 0, "a"), None);
    page.types(&mut desk, one(0, 1, ""), None);
    let mut texts = vec![page.copy.clone()];
    for redo in [false, false, true, true] {
        assert!(page.undoes(&mut desk, redo));
        texts.push(page.copy.clone());
    }
    assert_eq!(texts, ["", "a", "", "a", ""]);
    assert!(!page.undoes(&mut desk, true));
}

/// Something that somebody could type in this text: near the end of what they typed last, or anywhere.
fn some_edits(dice: &mut Dice, text: &str, letters: &[Unit]) -> Vec<Edit> {
    let mut edits: Vec<Edit> = vec![];
    for _ in 0..=dice.below(2) {
        let begin = edits.last().map_or(0, Edit::end);
        let mut place = |from: usize, most: usize| (from + dice.below(most.min(text.len() - from) + 1)..).find(|at| is_a_place(text, *at)).unwrap();
        let at = place(begin, usize::MAX >> 1);
        let end = place(at, 4);
        let some = usize::from(at == end) + dice.below(3);
        edits.push(Edit { at, delete: end - at, insert: dice.units(letters, some).concat().into() });
    }
    edits
}

/// One client, and a twin that is a pile of texts. Every undo and redo gives back exactly the text that there was, whatever was
/// done and taken back in between.
#[test]
fn undo_and_redo_go_through_the_very_same_texts() {
    let (mut undone, mut redone) = (0, 0);
    for seed in 0..12 {
        let mut dice = Dice(seed);
        let mut desk = desk_with("a.md", "one\r\ntwo");
        let mut page = Page::window(&mut desk, "a.md");
        // each group: what was there before it, and its number
        let (mut undo, mut redo): (Vec<(String, u32)>, Vec<String>) = (vec![], vec![]);
        for _ in 0..80 {
            let before = page.copy.clone();
            match dice.below(5) {
                0 | 1 => {
                    let group = dice.below(3) as u32;
                    let edits = some_edits(&mut dice, &before, &["a", "\u{e9}", "\r\n", "\u{1d11e}"]);
                    page.types(&mut desk, edits, Some(group).filter(|group| *group > 0));
                    if group == 0 || undo.last().is_none_or(|(_, last)| *last != group) {
                        undo.push((before, group));
                    }
                    redo.clear();
                }
                2 | 3 => {
                    assert_eq!(page.undoes(&mut desk, false), !undo.is_empty());
                    if let Some((text, _)) = undo.pop() {
                        assert_eq!(page.copy, text, "seed {seed}");
                        redo.push(before);
                        undone += 1;
                    }
                }
                _ => {
                    assert_eq!(page.undoes(&mut desk, true), !redo.is_empty());
                    if let Some(text) = redo.pop() {
                        assert_eq!(page.copy, text, "seed {seed}");
                        // (nothing joins what was redone)
                        undo.push((before, 0));
                        redone += 1;
                    }
                }
            }
        }
        // All of it, and back.
        let last = page.copy.clone();
        let mut texts = vec![last.clone()];
        while page.undoes(&mut desk, false) {
            texts.push(page.copy.clone());
        }
        assert_eq!(page.copy, undo.first().map_or(last, |(text, _)| text.clone()));
        for text in texts.iter().rev().skip(1) {
            assert!(page.undoes(&mut desk, true));
            assert_eq!(&page.copy, text, "seed {seed}");
        }
    }
    assert!(undone > 100 && redone > 50, "{undone}, {redone}");
}

/// What somebody does in the text as it is then. Places are letters of it.
#[derive(Debug, Clone, Copy)]
enum Does {
    Types {
        at: usize,
        delete: usize,
        letters: usize,
        group: u32,
    },
    Undo,
    Redo,
    /// Nobody: from now on the history begins behind what was done so many steps ago.
    Forgets(usize),
}
/// Somebody's group, as this test knows it: the letters that they typed in it, and those that they deleted. Every letter that is
/// typed is another one.
struct Mine {
    who: u32,
    group: u32,
    typed: String,
    deleted: String,
}
fn some_steps(dice: &mut Dice, people: usize, steps: usize, forgets: bool) -> Vec<(u32, Does)> {
    let does = |dice: &mut Dice| match dice.below(if forgets { 21 } else { 20 }) {
        0..8 => {
            let delete = [0, 1, 1, 2, 9][dice.below(5)];
            Does::Types { at: dice.below(4), delete, letters: usize::from(delete == 0) + dice.below(2), group: dice.below(3) as u32 }
        }
        8..15 => Does::Undo,
        15..20 => Does::Redo,
        _ => Does::Forgets(dice.below(6)),
    };
    (0..steps).map(|_| (1 + dice.below(people) as u32, does(dice))).collect()
}
/// Does it all in a document of its own, and says how the text was after each step. `far`: what others do at its end after each step.
fn each_text(cx: &mut Cx<'_>, steps: &[(u32, Does)], far: &[Vec<(u32, Does)>], seen: &mut [usize; 5]) -> Vec<String> {
    const TAB: u64 = 50;
    let doc = cx.new_id();
    cx.model[Docs].put(doc, place("a.md"), "mn|", 0, on_disk(None), TabId::here(TAB));
    let whole = |cx: &Cx<'_>| String::from_utf8(cx.model[Docs].doc(doc).unwrap().text.bytes().to_vec()).unwrap();
    let near = |cx: &Cx<'_>| whole(cx).split('|').next().unwrap().to_string();
    let author = |who: u32| Author { whose: Whose { caller: Caller::Script {}, tab: Some(TabId::here(u64::from(who))) }, by: who.into() };
    let mut letters = (0x100..).map(|n| char::from_u32(n).unwrap());
    // every letter that there ever was, in its order
    let mut all: Vec<char> = "mn".chars().collect();
    let (mut undo, mut redo): (Vec<Mine>, Vec<Mine>) = (vec![], vec![]);
    // the revision after each step
    let mut revs = vec![Count::default()];
    let (mut texts, mut forgot) = (vec![], false);
    for ((who, does), far) in steps.iter().copied().zip(far) {
        let before = near(cx);
        match does {
            Does::Forgets(ago) => {
                let docs = &mut cx.model[Docs];
                let row = docs.open.change(&doc).unwrap();
                let oldest = row.oldest.max(revs[revs.len().saturating_sub(1 + ago)]);
                for rev in row.oldest.get() + 1..=oldest.get() {
                    row.history_bytes -= docs.history.remove(&(doc, Count::new(rev).unwrap())).unwrap().bytes();
                    forgot = true;
                }
                row.oldest = oldest;
            }
            Does::Types { at, delete, letters: n, group } => {
                let was: Vec<char> = before.chars().collect();
                let at = at.min(was.len());
                let end = (at + delete).min(was.len());
                let typed: String = letters.by_ref().take(n.max(usize::from(at == end))).collect();
                let bytes = |n: usize| was[..n].iter().map(|c| c.len_utf8()).sum::<usize>();
                take(cx, doc, author(who), one(bytes(at), bytes(end) - bytes(at), &typed), How::Edit((group > 0).then(|| group.into()))).unwrap();
                let behind = end.checked_sub(1).map_or(0, |last| 1 + all.iter().position(|c| *c == was[last]).unwrap());
                all.splice(behind..behind, typed.chars());
                let deleted: String = was[at..end].iter().collect();
                redo.retain(|it| it.who != who);
                match undo.last_mut().filter(|it| group > 0 && (it.who, it.group) == (who, group)) {
                    Some(it) => {
                        it.typed += &typed;
                        it.deleted += &deleted;
                    }
                    None => undo.push(Mine { who, group, typed, deleted }),
                }
            }
            Does::Undo | Does::Redo => {
                let is_redo = matches!(does, Does::Redo);
                let row = cx.model[Docs].doc(doc).unwrap();
                let theirs = |stack: &Stack| stack.iter().rev().find(|it| it.whose == author(who).whose).map(|it| it.revs.first() > row.oldest.get());
                let can = theirs(if is_redo { &row.redo } else { &row.undo });
                let from = if is_redo { &mut redo } else { &mut undo };
                let last = from.iter().rposition(|it| it.who == who);
                assert_eq!(can.is_some(), last.is_some());
                assert_eq!(takes_back(cx, doc, author(who), is_redo).is_ok(), can == Some(true));
                if can == Some(true) {
                    let it = from.remove(last.unwrap());
                    let after = near(cx);
                    let (came, went) = (more(&after, &before), more(&before, &after));
                    let (shows, hides) = if is_redo { (&it.typed, &it.deleted) } else { (&it.deleted, &it.typed) };
                    assert!(more(&came, shows).is_empty() && more(&went, hides).is_empty(), "what is somebody else's stays as it is: {before} -> {after}");
                    assert!(forgot || more(hides, &after) == *hides, "all of it goes: {before} -> {after}");
                    seen[usize::from(is_redo)] += usize::from(before != after);
                    seen[2] += usize::from(before == after);
                    (if is_redo { &mut undo } else { &mut redo }).push(Mine { group: 0, ..it });
                }
            }
        }
        revs.push(cx.model[Docs].doc(doc).unwrap().rev);
        for (who, does) in far.iter().copied() {
            match does {
                Does::Undo | Does::Redo => seen[3] += usize::from(takes_back(cx, doc, author(who), matches!(does, Does::Redo)).is_ok()),
                _ => {
                    let len = whole(cx).len();
                    take(cx, doc, author(who), one(len, 0, "z"), How::Edit(None)).unwrap();
                    seen[4] += 1;
                }
            }
            // (on top of the pile they would keep an edit from joining the one before it, as is meant)
            let pile = &mut cx.model[Docs].open.change(&doc).unwrap().undo;
            Arc::make_mut(pile).sort_by_key(|it| it.by != who.into());
        }
        let now = near(cx);
        let mut order = all.iter();
        assert!(forgot || now.chars().all(|c| order.any(|other| *other == c)), "always in the same order: {before} -> {now}");
        assert!(now.char_indices().all(|(at, c)| !now[..at].contains(c)), "each once: {before} -> {now}");
        texts.push(now);
    }
    let_go(cx, TabId::here(TAB));
    texts
}
/// The letters of the one that the other hasn't.
fn more(text: &str, than: &str) -> String {
    text.chars().filter(|c| !than.contains(*c)).collect()
}
/// Three people in a few letters, who take back and bring back more than they type. What a group did is gone after its undo, and
/// nothing of anybody else. And nobody notices whether others do something elsewhere in the meantime.
fn undo_is_the_same_whoever_does_something_elsewhere(seeds: std::ops::Range<u64>, steps: usize) -> [usize; 5] {
    let mut desk = desk_with("a.md", "");
    let mut seen = [0; 5];
    desk.does(|cx| {
        for seed in seeds {
            let mut dice = Dice(seed);
            let steps = some_steps(&mut dice, 3, 2 + seed as usize % steps, seed % 4 == 0);
            let nobody = vec![vec![]; steps.len()];
            let some: Vec<_> = steps
                .iter()
                .map(|_| {
                    let n = dice.below(3);
                    some_steps(&mut dice, 1, n, false).into_iter().map(|(_, does)| (9, does)).collect()
                })
                .collect();
            let both = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| [&nobody, &some].map(|far| each_text(cx, &steps, far, &mut seen))));
            let [alone, others] = both.unwrap_or_else(|_| panic!("seed {seed}: {steps:#?}, elsewhere {some:?}"));
            // (what is older than the history counts as a text of its own, and which texts are is decided by all that is written)
            let reaches = !steps.iter().any(|(_, does)| matches!(does, Does::Forgets(_)));
            assert!(!reaches || alone == others, "seed {seed}: {alone:?}, {others:?}: {steps:#?}, elsewhere {some:?}");
        }
    });
    seen
}
/// Two type and delete the same letters. After an undo of a redo all of a group is gone, also what the redo didn't have to bring.
/// Each of these left something there, or took the wrong letter: as the undo was, by `{redo, and what that brings back}` alone, if
/// two that undo each other were always passed over, and if a letter that a redo put in counted as one that it gave back.
#[test]
fn a_redo_stands_for_what_was_done_at_first() {
    let (types, deletes) = (Does::Types { at: 0, delete: 0, letters: 2, group: 0 }, Does::Types { at: 0, delete: 1, letters: 0, group: 0 });
    let instead = |at, delete, letters| Does::Types { at, delete, letters, group: 0 };
    let orders: [(&[_], &[&str]); 3] = [
        (&[(1, types), (2, deletes), (1, Does::Undo), (1, Does::Redo), (2, Does::Undo), (1, Does::Undo)], &["xymn", "ymn", "mn", "ymn", "xymn", "mn"]),
        (&[(1, types), (2, deletes), (1, Does::Undo), (2, Does::Undo), (1, Does::Redo), (1, Does::Undo), (2, Does::Redo), (1, Does::Redo)], &["xymn", "ymn", "mn", "xmn", "xymn", "mn", "mn", "xymn"]),
        (
            &[(2, instead(0, 1, 1)), (2, Does::Undo), (1, instead(2, 0, 1)), (2, Does::Redo), (3, instead(0, 9, 1)), (2, Does::Undo), (3, Does::Undo), (2, Does::Redo)],
            &["xn", "mn", "mny", "xny", "z", "mz", "mxny", "xny"],
        ),
    ];
    desk_with("a.md", "").does(|cx| {
        for (steps, want) in orders {
            for between in 0..=steps.len() {
                let far: Vec<_> = (0..steps.len()).map(|n| if n == between { vec![(9, types)] } else { vec![] }).collect();
                let texts = each_text(cx, steps, &far, &mut [0; 5]);
                assert_eq!(texts.iter().map(|it| it.replace('\u{100}', "x").replace('\u{101}', "y").replace('\u{102}', "z")).collect::<Vec<_>>(), want, "something elsewhere after {between}");
            }
        }
    });
}
/// The second one takes back and brings back a deletion whose first undo is forgotten in between. By then nobody knows how that text
/// stood to a third one's. (The shortest that was found in which its letters came twice.)
#[test]
fn nothing_comes_twice_if_its_beginning_is_forgotten() {
    let types = |at, delete, letters| Does::Types { at, delete, letters, group: 0 };
    let steps = [
        (1, types(2, 0, 1)),
        (2, types(1, 2, 1)),
        (3, types(1, 1, 1)),
        (2, Does::Undo),
        (1, types(3, 1, 0)),
        (2, Does::Redo),
        (1, Does::Undo),
        (2, Does::Undo),
        (1, Does::Undo),
        (3, types(2, 2, 0)),
        (3, Does::Forgets(5)),
        (2, Does::Redo),
        (2, Does::Undo),
    ];
    desk_with("a.md", "").does(|cx| {
        let texts = each_text(cx, &steps, &vec![vec![]; steps.len()], &mut [0; 5]);
        assert_eq!(texts[9..], ["mn", "mn", "m", "mn"]);
    });
}
#[test]
fn an_undo_is_the_same_whoever_does_something_elsewhere() {
    let seen = undo_is_the_same_whoever_does_something_elsewhere(0..3_000, 12);
    assert!(seen.iter().all(|seen| *seen > 100), "{seen:?}");
}
#[test]
#[ignore = "the same for long: some minutes"]
fn an_undo_is_the_same_for_very_long() {
    println!("seen: {:?}", undo_is_the_same_whoever_does_something_elsewhere(0..1_000_000, 12));
    println!("seen: {:?}", undo_is_the_same_whoever_does_something_elsewhere(0..60_000, 60));
}

/// v1's `doc_undo_keeps_the_other_clients_edits`.
#[test]
fn an_undo_takes_back_ones_own_and_leaves_the_others() {
    let mut desk = desk_with("a.md", "hello world");
    let (mut a, mut b) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    a.types(&mut desk, one(5, 0, ","), Some(7));
    b.next(&mut desk);
    a.types(&mut desk, one(12, 0, "!"), Some(7));
    b.sends(&mut desk, one(0, 1, "J"), None);
    b.reads(&mut desk);
    assert_eq!(b.copy, "Jello, world!");
    assert!(a.undoes(&mut desk, false));
    assert_eq!(a.copy, "Jello world", "both of its group");
    assert!(!a.undoes(&mut desk, false));
    assert!(a.undoes(&mut desk, true));
    assert_eq!(a.copy, "Jello, world!");
    assert!(b.undoes(&mut desk, false));
    assert_eq!(b.copy, "hello, world!");
}

/// The agent brings back a piece of a text that was taken back meanwhile. So its edit and its undo aren't as if neither had been,
/// and whoever goes by that takes the wrong letter.
#[test]
fn an_undo_finds_its_own_text_behind_what_somebody_brought_back() {
    let mut desk = desk_with("a.md", "");
    let agent = agent(&mut desk, 1);
    let (mut window, mut page, mut agent) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"), Page::at(&mut desk, agent, "a.md"));
    page.types(&mut desk, one(0, 0, "b"), None);
    window.reads(&mut desk);
    window.types(&mut desk, one(0, 0, "aaa"), None);
    agent.reads(&mut desk);
    agent.types(&mut desk, one(1, 1, ""), None);
    assert!(window.undoes(&mut desk, false) && window.copy == "b");
    assert!(agent.undoes(&mut desk, false) && agent.copy == "ab");
    assert!(page.undoes(&mut desk, false));
    assert_eq!(page.copy, "a");
}

/// The letter between two of the agent's is taken back by the browser, and the window's own is brought back there. Wherever it comes
/// then, it is the window's, and goes when the rest of the window's is taken back. (By v1's code it stays for good.)
#[test]
fn ones_own_text_goes_also_if_what_was_beside_it_is_gone() {
    let mut desk = desk_with("a.md", "");
    let agent = agent(&mut desk, 1);
    let (mut window, mut page, mut agent) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"), Page::at(&mut desk, agent, "a.md"));
    window.types(&mut desk, one(0, 0, "w"), None);
    page.reads(&mut desk);
    page.types(&mut desk, one(0, 0, "m"), None);
    window.reads(&mut desk);
    window.types(&mut desk, one(1, 1, ""), None);
    agent.reads(&mut desk);
    agent.types(&mut desk, [one(0, 0, "a"), one(1, 0, "z")].concat(), None);
    assert!(page.undoes(&mut desk, false) && page.copy == "az");
    assert!(window.undoes(&mut desk, false));
    assert_eq!(window.copy, "azw", "right behind the text that was typed where it had been");
    assert!(window.undoes(&mut desk, false));
    assert_eq!(window.copy, "az");
}
/// Also longer than the history reaches back: what was brought back last can always be taken back.
#[test]
fn somebody_can_go_back_and_forth_as_often_as_they_like() {
    const SOME: usize = 1 << 20;
    let whole = ["a", "b"].map(|letter| letter.repeat(SOME));
    let mut desk = desk_with("a.md", &whole[0]);
    let mut page = Page::window(&mut desk, "a.md");
    page.types(&mut desk, one(0, SOME, &whole[1]), None);
    // (without a message for each)
    page.closes(&mut desk, OrAll::ALL, None);
    let oldest = |desk: &Desk| desk.model()[Docs].doc(page.doc).unwrap().oldest.get();
    // how often the history begins with something and what took it back
    let mut begins = [0; 2];
    for n in 0..HISTORY_BYTES_MAX / SOME + 2 {
        // Now and then somebody else writes something in between, so it isn't always the same that is lost first.
        writes(&mut desk, page.doc, 9, usize::from(n % 14 == 6), |_| one(0, 0, &"z".repeat(SOME)));
        desk.asks(&mut page.who, if n % 2 == 0 { DocUndo { doc: page.doc }.into() } else { Command::from(DocRedo { doc: page.doc }) });
        assert_eq!(desk.answer(&mut page.who), Heard::Done, "{n}");
        assert!(text(&desk, page.doc).trim_start_matches('z') == whole[n % 2], "{n}");
        let docs = &desk.model()[Docs];
        let undoes = |later: u64| docs.history.get(&(page.doc, count((oldest(&desk) + later) as usize))).and_then(|batch| batch.undoes.clone());
        begins[usize::from(undoes(1).is_some() && undoes(2) == Some(Revs::one(oldest(&desk) + 1)))] += 1;
    }
    assert!(oldest(&desk) > 20 && begins[1] > 20, "{begins:?}");
}
/// It says so before it does anything, however long the history is. (Here thousands of letters that were deleted lie between the two
/// that somebody deletes and brings back.)
#[test]
fn an_undo_that_would_take_too_long_is_refused_and_changes_nothing() {
    for (times, says) in [(10, None), (400, Some("Too much was written since for this to be taken back."))] {
        let mut desk = desk_with("a.md", "()");
        let mut page = Page::window(&mut desk, "a.md");
        page.types(&mut desk, one(2, 0, "x"), None);
        desk.does(|cx| {
            let mut writes = |edits: Vec<Edit>, how: How| {
                let author = Author { whose: Whose { caller: Caller::Script {}, tab: None }, by: 9.into() };
                take(cx, page.doc, author, edits, how).unwrap().get()
            };
            for _ in 0..20 {
                writes((0..1_000).flat_map(|_| one(1, 0, "z")).collect(), How::Edit(None));
                writes(one(1, 1_000, ""), How::Edit(None));
            }
            let mut last = writes(one(0, 2, ""), How::Edit(None));
            for _ in 0..times {
                last = writes(one(0, 0, "()"), How::Undoes(Revs::one(last)));
                // (two that undo each other would be passed over)
                writes(one(3, 0, "y"), How::Edit(Some(1.into())));
                last = writes(one(0, 2, ""), How::Redoes(Revs::one(last)));
                writes(one(1, 0, "y"), How::Edit(Some(1.into())));
            }
        });
        page.reads(&mut desk);
        let before = desk.model()[Docs].doc(page.doc).unwrap().clone();
        desk.asks(&mut page.who, DocUndo { doc: page.doc });
        let answer = page.answer(&mut desk);
        let said = if let Final::Refused(it) = &answer { Some(it.refusal.message()) } else { None };
        assert_eq!(said, says);
        assert_eq!(page.copy, format!("{}{}", if says.is_some() { "x" } else { "" }, "y".repeat(2 * times)));
        assert!(says.is_none() || *desk.model()[Docs].doc(page.doc).unwrap() == before);
    }
}
/// A replace in a whole file comes in many batches of one group.
#[test]
fn a_replace_in_a_whole_file_is_taken_back_in_one_step() {
    let whole = "one two ".repeat(20_000);
    let mut desk = desk_with("a.md", &whole);
    let mut page = Page::window(&mut desk, "a.md");
    for batch in 0..20 {
        let edits = (0..1_000).map(|n| Edit { at: batch * 10_000 + n * 8, delete: 3, insert: "three".into() }).collect();
        page.types(&mut desk, edits, Some(1));
    }
    writes(&mut desk, page.doc, 9, 100, |n| one(n * 11, 0, "z"));
    page.reads(&mut desk);
    assert!(page.undoes(&mut desk, false));
    assert_eq!((page.copy.replace('z', ""), page.copy.len()), (whole, 160_100));
}

/// Somebody with two carets, at both ends of a long text that was changed everywhere: what lies between is passed over.
#[test]
fn edits_all_over_a_text_dont_stand_in_the_way_of_an_undo() {
    let whole = "a ".repeat(20_000);
    let mut desk = desk_with("a.md", &whole);
    let mut page = Page::window(&mut desk, "a.md");
    for batch in 0..20 {
        page.types(&mut desk, (0..1_000).map(|n| Edit { at: (batch * 1_000 + n) * 2, delete: 1, insert: "b".into() }).collect(), Some(1));
    }
    writes(&mut desk, page.doc, 9, 180, |n| [one(0, 0, "z"), one(40_000 + 2 * n, 0, "z")].concat());
    page.reads(&mut desk);
    assert!(page.undoes(&mut desk, false));
    assert_eq!(page.copy.replace('z', ""), whole);
}

/// Both ask before either has heard of the other.
#[test]
fn two_undos_at_the_same_moment_take_back_both() {
    let mut desk = desk_with("a.md", "()");
    let mut pages = [Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md")];
    for (n, page) in pages.iter_mut().enumerate() {
        page.reads(&mut desk);
        page.types(&mut desk, one(1, 0, ["w", "b"][n]), None);
    }
    for (redo, want) in [(false, "()"), (true, "(bw)")] {
        let doc = pages[0].doc;
        for page in &mut pages {
            desk.asks(&mut page.who, if redo { Command::from(DocRedo { doc }) } else { DocUndo { doc }.into() });
        }
        for page in &mut pages {
            assert_eq!(page.reads(&mut desk).len(), 1, "its answer");
            assert_eq!((page.copy.as_str(), text(&desk, doc).as_str()), (want, want));
        }
    }
}
/// Groups join only if one follows the other: no edit of somebody else is between them in the pile.
#[test]
fn an_edit_joins_only_the_last_group_of_all() {
    let mut desk = desk_with("a.md", "");
    let (mut a, mut b) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    a.types(&mut desk, one(0, 0, "a"), Some(1));
    b.types(&mut desk, one(0, 0, "b"), Some(1));
    a.types(&mut desk, one(0, 0, "c"), Some(1));
    assert!(a.undoes(&mut desk, false));
    assert_eq!(a.copy, "ba", "b's was in between, and its number is its own");
    // An edit throws away what its own client could have redone, and nobody else's.
    assert!(b.undoes(&mut desk, false));
    a.types(&mut desk, one(0, 0, "d"), None);
    assert!(!a.undoes(&mut desk, true) && b.undoes(&mut desk, true));
    assert_eq!(b.copy, "dba");
}

/// A page that is loaded again, or a window that was started again, is another client, and still the same user.
#[test]
fn an_undo_is_there_for_whoever_comes_back() {
    let mut desk = desk_with("a.md", "");
    let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    page.types(&mut desk, one(0, 0, "b"), None);
    window.types(&mut desk, one(0, 0, "w"), None);
    desk.hangs_up(&page.who);
    let mut page = Page::browser(&mut desk, "a.md");
    assert!(page.undoes(&mut desk, false));
    assert_eq!(page.copy, "w");
    assert!(!page.undoes(&mut desk, false), "the window's isn't the browser's to take back");
}

/// v1's `doc_redo_regroups_on_a_full_undo_stack` and `doc_redo_on_a_full_undo_stack_evicts_one_group`.
#[test]
fn a_redo_on_a_full_pile_pushes_out_one_group() {
    let mut desk = desk_with("a.md", "abc");
    let mut page = Page::window(&mut desk, "a.md");
    for (n, letter) in ["X", "Y", "Z"].into_iter().enumerate() {
        page.types(&mut desk, one(3 + n, 0, letter), Some(5));
    }
    assert!(page.undoes(&mut desk, false));
    assert_eq!(page.copy, "abc");
    writes(&mut desk, page.doc, 9, GROUPS_MAX + 5, |_| one(0, 0, "b"));
    page.reads(&mut desk);
    let before = page.copy.clone();
    let doc = page.doc;
    let pile = |desk: &Desk| desk.model()[Docs].doc(doc).unwrap().undo.clone();
    let full = pile(&desk);
    assert_eq!(full.len(), GROUPS_MAX);
    assert!(page.undoes(&mut desk, true));
    assert!(page.copy.ends_with("abcXYZ"));
    let now = pile(&desk);
    assert_eq!((now.len(), &now[..GROUPS_MAX - 1]), (GROUPS_MAX, &full[1..]));
    assert!(page.undoes(&mut desk, false));
    assert_eq!(page.copy, before, "all three in one step");
}

/// Three people for a long time: they type in a text that they don't have the newest of, take back, bring back, lose their link,
/// close, and load their page anew. Each takes away only what is their own. So if all take back all that they did, the first text is
/// there again. `any`: they delete the letters of the others, too. Then a letter that somebody else had deleted can still be there at
/// the end: whoever wrote it took it back while nobody saw it.
fn for_long(seed: u64, steps: usize, any: bool, seen: &mut [usize; 8]) {
    let mut dice = Dice(seed);
    let mut desk = desk_with("a.md", "\u{e9}\r\n-");
    let own: [&[Unit]; 3] = [&["w", "\u{fc}"], &["b", "\u{df}"], &["a", "\u{e4}"]];
    let opens = |desk: &mut Desk, n: usize| match n {
        0 => Page::window(desk, "a.md"),
        1 => Page::browser(desk, "a.md"),
        _ => {
            let who = agent(desk, 1);
            Page::at(desk, who, "a.md")
        }
    };
    let mut pages = [0, 1, 2].map(|n| opens(&mut desk, n));
    let start = pages[0].copy.clone();
    let is_of = |letters: &[Unit], c: char| letters.iter().any(|letter| letter.starts_with(c));
    // the letters that somebody deleted whose writer was another
    let mut lost = String::new();
    for _ in 0..steps {
        let n = dice.below(3);
        let page = &mut pages[n];
        match dice.below(17) {
            0..5 if page.sent.is_none() => {
                let copy = &page.copy;
                let at = (dice.below(copy.len() + 1)..).find(|at| is_a_place(copy, *at)).unwrap();
                let mut end = at;
                while let Some(c) = copy[end..].chars().next().filter(|c| any || is_of(own[n], *c))
                    && dice.below(3) > 0
                {
                    end += if copy[end..].starts_with("\r\n") { 2 } else { c.len_utf8() };
                }
                let others: String = copy[at..end].chars().filter(|c| !is_of(own[n], *c)).collect();
                seen[6] += others.chars().count();
                lost += &others;
                let some = usize::from(at == end) + dice.below(2);
                let insert = dice.units(own[n], some).concat();
                let group = dice.below(3) as u32;
                page.sends(&mut desk, one(at, end - at, &insert), Some(group).filter(|group| *group > 0));
                seen[0] += 1;
            }
            5..8 => _ = page.next(&mut desk),
            8..12 => {
                page.reads(&mut desk);
                seen[1] += usize::from(page.undoes(&mut desk, false));
            }
            12..14 => {
                page.reads(&mut desk);
                seen[2] += usize::from(page.undoes(&mut desk, true));
            }
            14 => {
                // Its link is lost, and maybe an edit or its answer with it.
                let sent = page.sent.as_ref().map(|_| page.rev);
                desk.leaves(&page.who);
                desk.comes_back(&mut page.who);
                // (the answers that it didn't get come again)
                desk.hears(&mut page.who);
                let reply = page.opens_again(&mut desk);
                if let Some(base) = sent {
                    assert!(reply.mine.is_some_and(|mine| mine > base) && reply.oldest_base <= base, "it can tell that its edit was taken");
                    seen[3] += 1;
                }
            }
            15 => {
                page.reads(&mut desk);
                let closed = is_closed(page.closes(&mut desk, OrAll::ALL, None));
                assert!(!closed);
                page.opens_again(&mut desk);
                seen[4] += 1;
            }
            16 => {
                // Another client of the same user or agent, that has nothing but what the core gives it.
                desk.hangs_up(&page.who);
                let doc = page.doc;
                *page = opens(&mut desk, n);
                assert_eq!((page.doc, &page.copy), (doc, &text(&desk, doc)));
                seen[7] += 1;
            }
            _ => {}
        }
    }
    for n in 0..3 {
        pages[n].reads(&mut desk);
        let now = pages[n].copy.clone();
        while pages[n].undoes(&mut desk, false) {
            seen[5] += 1;
        }
        let others = |text: &str| text.chars().filter(|c| !is_of(own[n], *c)).collect::<String>();
        let (now, mut left) = (others(&now), pages[n].copy.chars());
        assert!(now.chars().all(|c| left.any(|other| other == c)), "seed {seed}: nothing of the others is gone");
        assert!(any || pages[n].copy == now, "seed {seed}: and all of one's own is, and nothing came");
    }
    pages.iter_mut().for_each(|page| assert!(page.reads(&mut desk).is_empty()));
    assert!(pages.iter().all(|page| page.copy == pages[0].copy), "seed {seed}");
    // All of the first text is there, each letter once and in its place, and of the others only such as somebody else had deleted.
    let (first, more): (String, String) = pages[0].copy.chars().partition(|c| start.contains(*c));
    assert_eq!(first, start, "seed {seed}");
    let times = |text: &str, c: char| text.chars().filter(|other| *other == c).count();
    assert!(more.chars().all(|c| times(&more, c) <= times(&lost, c)), "seed {seed}: {more} of {lost}");
}
#[test]
fn three_people_can_type_for_a_long_time() {
    for any in [false, true] {
        let mut seen = [0; 8];
        (0..6).for_each(|seed| for_long(seed, 150, any, &mut seen));
        // (many short ones find what a few long ones don't)
        (1_800..1_900).for_each(|seed| for_long(seed, 12, any, &mut seen));
        assert!(seen.iter().enumerate().all(|(n, seen)| *seen > 10 || n == 6 && !any), "{seen:?}");
    }
}
#[test]
#[ignore = "the same for long: some minutes"]
fn three_people_can_type_for_a_very_long_time() {
    for any in [false, true] {
        (0..20_000).for_each(|seed| for_long(seed, 25, any, &mut [0; 8]));
        (0..1_000).for_each(|seed| for_long(seed, 400, any, &mut [0; 8]));
    }
}

// ---- who is told

/// A long text goes in pieces, and messages go between them, so that nobody waits for all of it. So a patch can come before the
/// text that it is of, and even one that the text has already. Whoever keeps them all and takes the later ones has everything. So
/// can the word that a patch is missing: then they open it again.
#[test]
fn a_patch_can_come_before_its_text() {
    let mut desk = desk_with("a.md", &"text ".repeat(50_000));
    let mut window = Page::window(&mut desk, "a.md");
    window.types(&mut desk, one(0, 0, "a"), None);
    let mut who = desk.browser();
    let target = by_path(&desk, &who, &place("a.md"));
    desk.asks(&mut who, DocOpen { target, attach: Some(true), interactive: Some(true) });
    let [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })] = &desk.hears_until(&mut who, is_final)[..] else { panic!() };
    let reply = answer.clone().read::<DocOpen>().unwrap();
    // Its first piece is on its way, and there are more when the window types on.
    let next = |desk: &Desk| desk.there.0.borrow_mut().links.get_mut(&who.link).unwrap().take();
    let Next::Send(Sending::Stream(_, bytes)) = next(&desk) else { panic!("the text comes behind the answer") };
    window.types(&mut desk, one(0, 0, "b"), None);
    window.types(&mut desk, one(2, 0, "c"), None);
    let mut kept = vec![];
    while let Some(Sending::Message(message)) = desk.there.0.borrow_mut().links.get_mut(&who.link).unwrap().take_between() {
        let Ok(FromCore::Message(CoreMessage::DocPatch(patch))) = read_core(&message) else { panic!() };
        kept.push(patch);
    }
    assert_eq!(kept.iter().map(|patch| patch.rev.get()).collect::<Vec<_>>(), [2, 3]);
    // Now all of the text is there.
    let copy = String::from_utf8(bytes.to_vec()).unwrap();
    let mut page = Page { who, doc: reply.doc, copy, rev: reply.rev, serial: reply.serial, saved: reply.saved, sent: None };
    kept.into_iter().filter(|patch| patch.rev > reply.rev).for_each(|patch| page.takes(patch));
    page.reads(&mut desk);
    assert!(page.copy == window.copy && page.copy.starts_with("bactext"));
    // (the file is closed to it for a moment)
    let mut who = desk.browser();
    let target = by_path(&desk, &who, &place("a.md"));
    desk.asks(&mut who, DocOpen { target, attach: Some(true), interactive: Some(true) });
    desk.hears_until(&mut who, is_final);
    let next = |desk: &Desk| desk.there.0.borrow_mut().links.get_mut(&who.link).unwrap().take();
    assert!(matches!(next(&desk), Next::Send(Sending::Stream(..))));
    desk.does(|cx| cx.model[Workspace].allow(place(""), false, false));
    window.types(&mut desk, one(0, 0, "d"), None);
    let Some(Sending::Message(message)) = desk.there.0.borrow_mut().links.get_mut(&who.link).unwrap().take_between() else { panic!() };
    let Ok(FromCore::Message(CoreMessage::DocAnew(anew))) = read_core(&message) else { panic!() };
    assert_eq!((anew.doc, anew.rev), (reply.doc, count(4)));
    desk.does(|cx| cx.model[Workspace].allow(place(""), true, false));
    assert_eq!(Page::at(&mut desk, who, "a.md").copy, window.copy);
}

/// The batches that somebody was told of: the revision, and whose it was.
fn told(desk: &mut Desk, who: &mut Someone) -> Vec<(u64, Serial)> {
    let of = |message| if let CoreMessage::DocPatch(patch) = message { Some((patch.rev.get(), patch.by)) } else { None };
    desk.hears(who).into_iter().filter_map(of).collect()
}
/// v1's `doc_wire_patch_goes_to_attached_non_originators` and `doc_wire_patch_routing_table`.
#[test]
fn a_batch_goes_to_everybody_who_has_it_open_and_to_nobody_else() {
    let mut desk = desk_with("a.md", "text");
    let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    let doc = window.doc;
    let mut looks = agent(&mut desk, 1);
    let target = by_path(&desk, &looks, &place("a.md"));
    let (reply, copy) = asks_to_open(&mut desk, &mut looks, target, false);
    assert_eq!((copy.as_str(), reply.doc), ("text", doc));
    let mut machine = desk.pairs(a_machine()).unwrap();
    let target = by_path(&desk, &machine, &place("a.md"));
    desk.asks(&mut machine, DocOpen { target: target.clone(), attach: Some(true), interactive: None });
    assert_eq!(is_refused(desk.answer(&mut machine)), ErrorCode::Unsupported, "it would wait for what never comes");
    asks_to_open(&mut desk, &mut machine, target, false);

    let edit = |rev: u32| DocEdit { doc, base_rev: rev.into(), changes: change(0, 0, "x"), group: None };
    let (w, b) = (window.serial, page.serial);
    let everybody = |desk: &mut Desk, window: &mut Page, page: &mut Page, looks: &mut Someone, machine: &mut Someone| [&mut window.who, &mut page.who, looks, machine].map(|who| told(desk, who));
    desk.asks(&mut window.who, edit(0));
    assert_eq!(everybody(&mut desk, &mut window, &mut page, &mut looks, &mut machine), [vec![], vec![(1, w)], vec![], vec![]], "its answer tells the window");
    desk.asks(&mut window.who, DocUndo { doc });
    assert_eq!(everybody(&mut desk, &mut window, &mut page, &mut looks, &mut machine), [vec![(2, w)], vec![(2, w)], vec![], vec![]], "what an undo came to, the answer doesn't");
    desk.asks(&mut window.who, DocRedo { doc });
    assert_eq!(everybody(&mut desk, &mut window, &mut page, &mut looks, &mut machine), [vec![(3, w)], vec![(3, w)], vec![], vec![]]);
    desk.asks(&mut page.who, edit(3));
    assert_eq!(everybody(&mut desk, &mut window, &mut page, &mut looks, &mut machine), [vec![(4, b)], vec![], vec![], vec![]]);
    writes(&mut desk, doc, 0, 1, |_| one(0, 0, "x"));
    assert_eq!(everybody(&mut desk, &mut window, &mut page, &mut looks, &mut machine), [vec![(5, 0.into())], vec![(5, 0.into())], vec![], vec![]], "the core's own");
    page.closes(&mut desk, OrAll::ALL, None);
    desk.asks(&mut window.who, edit(5));
    assert_eq!(everybody(&mut desk, &mut window, &mut page, &mut looks, &mut machine), [vec![], vec![], vec![], vec![]], "whoever closed it hears nothing more");
}

/// Whoever types while Deckhand ends hears nothing of it, and asks the next core. That it is there would be a lie: the text ends
/// with this one.
#[test]
fn what_is_typed_into_a_core_that_ends_is_never_acknowledged() {
    let mut desk = desk_with("a.md", "text");
    let mut window = Page::window(&mut desk, "a.md");
    window.types(&mut desk, one(0, 0, "a "), None);
    let doc = window.doc;
    is_saved(&mut desk, doc);
    window.reads(&mut desk);
    desk.does(|cx| {
        cx.caller = &Caller::UserHere {};
        ends::quit(cx, &[]).unwrap(); // (it was in the same round)
    });
    window.sends(&mut desk, one(0, 0, "b "), None);
    desk.asks(&mut window.who, DocUndo { doc });
    assert_eq!((window.reads(&mut desk), window.sent.is_some(), text(&desk, doc).as_str()), (vec![], true, "a text"));
    assert_eq!(desk.model()[Docs].unsaved().count(), 0);
}

/// Nobody is there any more, and nobody saved it: it is there when they come back, however long that takes.
#[test]
fn unsaved_text_keeps_its_core_awake() {
    let mut desk = desk_with("a.md", "text");
    let mut window = Page::window(&mut desk, "a.md");
    window.types(&mut desk, one(0, 0, "my "), None);
    let doc = window.doc;
    desk.leaves(&window.who);
    for long in [REST, Duration::from_secs(24 * 60 * 60)] {
        desk.later(long);
        assert_eq!((desk.core.ending(), text(&desk, doc).as_str()), (None, "my text"), "after {long:?}");
    }
    desk.comes_back(&mut window.who);
    let target = by_path(&desk, &window.who, &place("a.md"));
    assert_eq!(asks_to_open(&mut desk, &mut window.who, target, true).1, "my text");
    is_saved(&mut desk, doc);
    copies_are_done(&mut desk);
    // (that a text on the drive holds no core up: `disk::what_isnt_kept_says_why_and_holds_the_core_up`)
    desk.leaves(&window.who);
    desk.later(REST);
    assert_eq!(desk.core.ending(), Some(ends::Ending::Rest), "nothing is lost any more");
}

/// What isn't theirs to read any more, they aren't told, and they know that something is missing.
#[test]
fn whoever_may_not_read_it_any_more_is_told_no_text() {
    let mut desk = desk_with("a.md", "text");
    let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    desk.does(|cx| cx.model[Workspace].allow(place(""), false, false));
    window.types(&mut desk, one(0, 0, "secret "), None);
    let said = page.reads(&mut desk);
    assert!(matches!(&said[..], [CoreMessage::DocAnew(anew)] if (anew.doc, anew.rev) == (page.doc, count(1))), "{said:?}");
    window.types(&mut desk, one(0, 0, "x"), None);
    assert!(page.reads(&mut desk).is_empty());
    let target = by_path(&desk, &page.who, &place("a.md"));
    desk.asks(&mut page.who, DocOpen { target, attach: Some(true), interactive: None });
    assert_eq!(is_refused(desk.answer(&mut page.who)), ErrorCode::OutsideProject);
}

/// v1's `doc_commands_keep_to_the_callers_scope`: nobody gets at a document through its id who couldn't open its file.
#[test]
fn nobody_gets_at_a_document_whose_file_they_may_not_open() {
    let mut desk = desk_with("a.md", "text");
    desk.does(|cx| cx.model[Workspace].allow(place(""), false, false));
    let mut window = Page::window(&mut desk, "a.md");
    let doc = window.doc;
    window.types(&mut desk, one(0, 0, "my "), None);
    let script = Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: always() };
    let others = [desk.browser(), desk.pairs(a_machine()).unwrap(), agent(&mut desk, 1), desk.program(script)];
    for mut other in others {
        desk.watch(&mut other, &[ViewName::Docs]);
        let target = by_path(&desk, &other, &place("a.md"));
        let commands: [Command; 5] = [
            DocOpen { target, attach: None, interactive: None }.into(),
            DocEdit { doc, base_rev: count(1), changes: change(0, 0, "x"), group: None }.into(),
            DocUndo { doc }.into(),
            DocRedo { doc }.into(),
            DocClose { doc, which: OrAll::ALL, losing: Some(count(1)) }.into(),
        ];
        for command in commands {
            let name = command.name();
            desk.asks(&mut other, command);
            assert_eq!(is_refused(desk.answer(&mut other)), ErrorCode::OutsideProject, "{name}");
        }
        assert!(other.views.views().docs.as_ref().is_none_or(|docs| docs.0.is_empty()), "nor do they hear that it is open");
    }
    assert_eq!((text(&desk, doc).as_str(), window.reads(&mut desk).len()), ("my text", 0));
}

/// A link that nobody reads costs a bounded amount, and nothing is missing on it: everything up to its end is there, and its end.
#[test]
fn a_client_that_doesnt_read_is_told_that_it_has_to_open_it_again() {
    let mut desk = desk_with("a.md", "");
    let mut page = Page::browser(&mut desk, "a.md");
    let doc = page.doc;
    const SOME: usize = 1 << 20;
    let mut sent = 0;
    while !desk.there.0.borrow().dropped.contains(&page.who.link) {
        writes(&mut desk, doc, 9, 1, |_| one(0, if sent > 0 { SOME } else { 0 }, &char::from(b'a' + sent % 26).to_string().repeat(SOME)));
        sent += 1;
    }
    assert!(usize::from(sent) <= OUTBOX_BYTES_MAX / SOME + 1, "{sent}");
    let said = page.reads(&mut desk);
    assert!(matches!(&said[..], [CoreMessage::Refused(_)]), "its last word: {}", said.len());
    // (`Page` looks that each follows the one before)
    assert!(page.rev.get() + 3 > sent.into() && page.rev < count(sent.into()), "{:?} of {sent}", page.rev);
    desk.leaves(&page.who);
    writes(&mut desk, doc, 9, 1, |_| one(0, 0, "x"));
    desk.comes_back(&mut page.who);
    page.opens_again(&mut desk);
    assert!(page.copy == text(&desk, doc));
    writes(&mut desk, doc, 9, 1, |_| one(0, 0, "y"));
    page.reads(&mut desk);
    assert!(page.copy == text(&desk, doc));
}

/// Everything is deleted and brought back: one batch, larger than any message.
#[test]
fn a_batch_too_large_for_a_message_says_so() {
    let large = "0123456789abcde\n".repeat((17 << 20) / 16);
    let mut desk = desk_with("a.md", &large);
    let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    window.sends(&mut desk, one(0, large.len(), ""), None);
    assert!(window.reads(&mut desk).is_empty() && page.reads(&mut desk).is_empty() && page.copy.is_empty());
    desk.asks(&mut window.who, DocUndo { doc: window.doc });
    let doc = page.doc;
    let anew = |said: Vec<CoreMessage>| said.iter().any(|it| matches!(it, CoreMessage::DocAnew(anew) if (anew.doc, anew.rev) == (doc, count(2))));
    assert!(anew(window.reads(&mut desk)) && anew(page.reads(&mut desk)), "whoever undid it, too");
    page.opens_again(&mut desk);
    assert!(page.copy == large);
    window.opens_again(&mut desk);
    window.types(&mut desk, one(0, 0, "x"), None);
    page.reads(&mut desk);
    assert!(page.copy == window.copy);
}

/// v1's `doc_patch_from_disk_says_saved`, as far as it is a batch's: each says which revision the file has.
#[test]
fn everybody_knows_which_text_is_saved() {
    let mut desk = desk_with("a.md", "text");
    let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    assert_eq!(window.saved, Some(count(0)));
    window.types(&mut desk, one(0, 0, "x"), None);
    page.reads(&mut desk);
    assert_eq!((page.rev, page.saved), (count(1), Some(count(0))));
    is_saved(&mut desk, window.doc);
    window.types(&mut desk, one(0, 0, "y"), None);
    page.reads(&mut desk);
    assert_eq!((page.rev, page.saved), (count(2), Some(count(1))));
}

// ---- how long it is there

/// The link is lost before the edit gets to the core, or before its answer gets back. The client opens the document again, and
/// can tell which it was.
#[test]
fn a_client_can_tell_whether_its_last_edit_was_taken() {
    for taken in [false, true] {
        let mut desk = desk_with("a.md", "text");
        let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
        page.types(&mut desk, one(0, 0, "1"), None);
        window.types(&mut desk, one(0, 0, "w"), None);
        page.reads(&mut desk);
        let base = page.rev;
        if taken {
            page.sends(&mut desk, one(0, 0, "2"), None);
        }
        desk.leaves(&page.who);
        window.reads(&mut desk);
        window.types(&mut desk, one(0, 0, "v"), None);
        desk.comes_back(&mut page.who);
        desk.hears(&mut page.who);
        let reply = page.opens_again(&mut desk);
        let mine = reply.mine.expect("it did something here");
        assert_eq!((mine > base, reply.oldest_base), (taken, count(0)));
        assert_eq!(page.copy.matches('2').count(), usize::from(taken));
    }
}

/// v1's `doc_attachments_share_one_buffer` and its end: the last one that closes it keeps what isn't saved.
#[test]
fn a_document_stays_until_nobody_has_it_and_nothing_is_lost() {
    let mut desk = desk_with("a.md", "text");
    let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
    let doc = window.doc;
    assert_eq!(page.doc, doc, "one for each file");
    assert!(!is_closed(page.closes(&mut desk, OrAll::ALL, None)), "the window has it");
    window.types(&mut desk, one(0, 0, "x"), None);
    assert!(!is_closed(window.closes(&mut desk, OrAll::ALL, None)) && text(&desk, doc) == "xtext");
    // It stays for as long as it takes, and whoever opens the file finds it.
    desk.later(3 * CLIENT_WAIT);
    let mut page = Page::browser(&mut desk, "a.md");
    assert_eq!((page.doc, page.copy.as_str(), page.saved), (doc, "xtext", Some(count(0))));
    // What the user agreed to lose is this revision, and no other.
    page.types(&mut desk, one(0, 0, "y"), None);
    let refused = page.closes(&mut desk, OrAll::ALL, Some(count(1)));
    assert!(matches!(refused, Final::Refused(it) if it.refusal.code() == ErrorCode::UnsavedChanges));
    window.reads(&mut desk);
    page.types(&mut desk, one(0, 0, "z"), None);
    let now = page.rev;
    assert!(is_closed(page.closes(&mut desk, OrAll::ALL, Some(now))) && !is_open(&desk, doc));
    // Saved: it goes with the last one.
    let mut page = Page::browser(&mut desk, "a.md");
    assert!(page.doc != doc && page.copy == "text");
    page.types(&mut desk, one(0, 0, "x"), None);
    is_saved(&mut desk, page.doc);
    assert!(is_closed(page.closes(&mut desk, OrAll::ALL, None)) && !is_open(&desk, page.doc));
    assert_eq!((desk.model()[Docs].history.len(), desk.model()[Docs].views.len()), (0, 0));
}

/// A file that was only looked at takes no room here afterwards, whoever looked, and however.
#[test]
fn a_document_that_nobody_changed_goes_with_the_last_link() {
    let mut desk = desk_with("a.md", "text");
    let mut looks = agent(&mut desk, 1);
    let target = by_path(&desk, &looks, &place("a.md"));
    let (reply, copy) = asks_to_open(&mut desk, &mut looks, target, false);
    assert!(copy == "text" && !is_open(&desk, reply.doc), "nobody has it open");
    desk.asks(&mut looks, DocEdit { doc: reply.doc, base_rev: count(0), changes: change(0, 0, "x"), group: None });
    assert_eq!(is_refused(desk.answer(&mut looks)), ErrorCode::NotFound);
    let page = Page::browser(&mut desk, "a.md");
    desk.leaves(&page.who);
    assert!(!is_open(&desk, page.doc));
}
/// One that they changed, and that is saved, waits for them. They find their undo.
#[test]
fn a_document_waits_for_a_client_that_can_come_back() {
    let mut desk = desk_with("a.md", "text");
    desk.is_needed();
    let mut page = Page::browser(&mut desk, "a.md");
    page.types(&mut desk, one(0, 0, "x"), None);
    is_saved(&mut desk, page.doc);
    desk.leaves(&page.who);
    desk.later(CLIENT_WAIT - Duration::from_secs(1));
    desk.comes_back(&mut page.who);
    page.opens_again(&mut desk);
    assert!(page.undoes(&mut desk, false) && page.copy == "text");
    // (one that isn't saved waits for as long as it takes. When it is, its time is over)
    desk.leaves(&page.who);
    desk.later(2 * CLIENT_WAIT);
    assert!(is_open(&desk, page.doc));
    is_saved(&mut desk, page.doc);
    assert!(!is_open(&desk, page.doc));

    let mut page = Page::browser(&mut desk, "a.md");
    page.types(&mut desk, one(0, 0, "x"), None);
    is_saved(&mut desk, page.doc);
    desk.leaves(&page.who);
    desk.later(CLIENT_WAIT);
    assert!(!is_open(&desk, page.doc));
}

/// Whoever comes back to one that had to go opens another, with another id.
#[test]
pub fn of_the_documents_left_the_first_goes() {
    let mut desk = Desk::new();
    let large = "x".repeat(DOCS_LEFT_BYTES_MAX / 5);
    let names = ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md"];
    names.iter().for_each(|name| there_is(&mut desk, name, large.clone()));
    let mut docs = vec![];
    for name in names {
        let mut page = Page::browser(&mut desk, name);
        page.types(&mut desk, one(0, 0, "x"), None);
        // (the second isn't saved, and doesn't count)
        if name != "b.md" {
            is_saved(&mut desk, page.doc);
        }
        desk.leaves(&page.who);
        desk.later(Duration::from_secs(1));
        docs.push(page.doc);
    }
    let there: Vec<_> = docs.iter().map(|doc| is_open(&desk, *doc)).collect();
    assert_eq!(there, [false, true, true, true, true, true]);
    // Its history counts, too: this text is small by now, and what was deleted is not.
    let mut page = Page::browser(&mut desk, "c.md");
    let all = one(0, page.copy.len(), "");
    page.types(&mut desk, all, None);
    is_saved(&mut desk, page.doc);
    desk.leaves(&page.who);
    let there: Vec<_> = docs.iter().map(|doc| is_open(&desk, *doc)).collect();
    assert_eq!(there, [false, true, true, true, true, true]);
    is_saved(&mut desk, docs[1]);
    assert_eq!(desk.model()[Docs].open.len(), 4, "it is the first that was left, so it goes as soon as it is saved");
    assert!(!is_open(&desk, docs[1]));
}

/// Two ask for the same file before either has it.
#[test]
fn whoever_opens_a_file_at_the_same_moment_gets_the_same_document() {
    let mut desk = desk_with("a.md", "text");
    let (mut window, mut page) = (desk.window(), desk.browser());
    for who in [&mut window, &mut page] {
        let target = by_path(&desk, who, &place("a.md"));
        desk.asks(who, DocOpen { target, attach: Some(true), interactive: Some(true) });
    }
    desk.works("Reads");
    let (first, _) = is_opened(&mut desk, &mut window);
    // (what the second one reads is older than what is written by now)
    writes(&mut desk, first.doc, 9, 1, |_| one(0, 0, "my "));
    desk.works("Reads");
    let (second, text) = is_opened(&mut desk, &mut page);
    assert_eq!((second.doc, second.rev, text.as_str()), (first.doc, count(1), "my text"));
    assert_eq!(desk.model()[Docs].views.len(), 2);
}

/// Whoever only reads a file leaves nothing open, also if a tab shows it whose window hasn't opened it yet.
#[test]
fn reading_a_file_opens_nothing() {
    for is_shown in [false, true] {
        let mut desk = desk_with("a.md", "text");
        if is_shown {
            desk.does(|cx| shows(cx, TabId::here(1), place("a.md")));
        }
        let mut looks = agent(&mut desk, 1);
        let target = by_path(&desk, &looks, &place("a.md"));
        let (reply, copy) = asks_to_open(&mut desk, &mut looks, target, false);
        assert_eq!((copy.as_str(), is_open(&desk, reply.doc), desk.model()[Docs].is_shown_in(TabId::here(1))), ("text", false, false));
        // The next one gets what is in the file then.
        desk.there.0.borrow().files.put(path("a.md"), "new");
        assert_eq!(Page::window(&mut desk, "a.md").copy, "new");
    }
}

/// v1's `doc_wire_tab_views_one_document`: the tab shows another file by now, and each client goes over to it by itself.
#[test]
fn a_tab_that_shows_another_file_takes_only_that_clients_view_along() {
    let mut desk = desk_with("a.md", "a");
    there_is(&mut desk, "b.md", "b");
    desk.does(|cx| shows(cx, TabId::here(1), place("a.md")));
    let (window, browser) = (desk.window(), desk.browser());
    let mut window = Page::of(&mut desk, window, by_tab(1));
    let mut page = Page::of(&mut desk, browser, by_tab(1));
    let a = window.doc;
    assert!(page.doc == a && desk.model()[Docs].tabs(a).eq([TabId::here(1)]));
    desk.does(|cx| shows(cx, TabId::here(1), place("b.md")));
    let (reply, copy) = asks_to_open(&mut desk, &mut window.who, by_tab(1), true);
    assert_eq!(copy, "b");
    // The browser still types in the first.
    page.types(&mut desk, one(0, 0, "x"), None);
    assert!(window.reads(&mut desk).is_empty(), "the window has let go of it");
    let (again, _) = asks_to_open(&mut desk, &mut page.who, by_tab(1), true);
    assert_eq!(again.doc, reply.doc);
    let left = desk.model()[Docs].doc(a).unwrap();
    assert!(desk.model()[Docs].tabs(a).next().is_none() && left.is_unsaved(), "what was typed is there without a tab");
    // Another tab closes. That is nothing to it.
    desk.does(|cx| super::let_go(cx, TabId::here(1)));
    assert!(is_open(&desk, a) && !is_open(&desk, reply.doc));
}

/// A tab that closes: what only it showed goes, and what somebody has open elsewhere stays.
#[test]
fn what_would_be_lost_with_a_tab() {
    let mut desk = desk_with("a.md", "a");
    let tabs = [1, 2].map(TabId::here);
    desk.does(|cx| shows(cx, tabs[0], place("a.md")));
    let mut window = desk.window();
    let (reply, _) = asks_to_open(&mut desk, &mut window, by_tab(1), true);
    let lost = |desk: &Desk| tabs.map(|tab| desk.model()[Docs].lost_with(tab).len());
    assert_eq!(lost(&desk), [0, 0]);
    writes(&mut desk, reply.doc, 9, 1, |_| one(0, 0, "x"));
    assert_eq!(lost(&desk), [1, 0]);
    desk.does(|cx| shows(cx, tabs[1], place("a.md")));
    assert_eq!(lost(&desk), [0, 0], "the other tab still has it, whoever opens it there");
    asks_to_open(&mut desk, &mut window, by_tab(2), true);
    desk.asks(&mut window, DocClose { doc: reply.doc, which: OrAll::This(OneTab { tab: tabs[1] }), losing: None });
    desk.hears(&mut window);
    assert_eq!(lost(&desk), [0, 0], "nor does the tab go with the window's view: whoever closes it says so");
    desk.does(|cx| super::let_go(cx, tabs[1]));
    assert_eq!(lost(&desk), [1, 0]);
    let page = Page::browser(&mut desk, "a.md");
    assert_eq!(lost(&desk), [0, 0], "the browser has it, in no tab");
    // A lost link takes a view along, and no tab.
    desk.leaves(&page.who);
    desk.leaves(&window);
    assert_eq!(lost(&desk), [1, 0]);
    desk.does(|cx| super::let_go(cx, tabs[0]));
    assert!(!is_open(&desk, reply.doc));
}

#[test]
fn a_client_types_in_one_view_of_a_document() {
    let mut desk = desk_with("a.md", "a");
    let tabs = [1, 2].map(TabId::here);
    desk.does(|cx| tabs.iter().for_each(|tab| shows(cx, *tab, place("a.md"))));
    let (mut window, mut page) = (desk.window(), desk.browser());
    asks_to_open(&mut desk, &mut page, by_tab(1), true);
    for tab in [1, 2, 1] {
        asks_to_open(&mut desk, &mut window, by_tab(tab), true);
        let typed_in: Vec<_> = desk.model()[Docs].views.iter().filter(|(_, view)| view.interactive).map(|((_, link, tab), _)| (*link, tab.unwrap())).collect();
        assert_eq!(typed_in, [(window.link, TabId::here(tab)), (page.link, tabs[0])], "nobody else's is changed");
    }
}

/// Whose text it is, and whose tab: nobody else throws either away.
#[test]
fn nobody_loses_the_users_text_for_them() {
    let mut desk = desk_with("a.md", "text");
    let tab = TabId::here(1);
    desk.does(|cx| shows(cx, tab, place("a.md")));
    let window = desk.window();
    let mut window = Page::of(&mut desk, window, by_tab(1));
    let (doc, in_tab) = (window.doc, OrAll::This(OneTab { tab }));
    window.types(&mut desk, one(0, 0, "x"), None);
    desk.leaves(&window.who);
    let state = |desk: &Desk| (desk.model()[Docs].doc(doc).cloned().unwrap(), desk.model()[Docs].tabs(doc).collect::<Vec<_>>());
    let before = state(&desk);
    let asks = |desk: &mut Desk, who: &mut Someone, which: OrAll<OneTab>, losing: Option<u32>| {
        desk.asks(who, DocClose { doc, which, losing: losing.map(Count::from) });
        desk.answer(who)
    };
    // The window's link is gone, and the tab is still there. An agent and a browser that may only read ask for it.
    let (mut agent, mut browser) = (agent(&mut desk, 1), desk.browser());
    assert_eq!(asks(&mut desk, &mut browser, in_tab.clone(), None), Heard::Done);
    assert_eq!(state(&desk), before);
    assert_eq!(is_refused(asks(&mut desk, &mut agent, in_tab.clone(), Some(1))), ErrorCode::NoAccess);
    desk.does(|cx| cx.model[Workspace].allow(place(""), true, true));
    assert_eq!(is_refused(asks(&mut desk, &mut browser, in_tab.clone(), Some(1))), ErrorCode::NoAccess);
    assert_eq!(state(&desk), before);
    // Nor when it is in no tab any more, and nobody has it open.
    desk.does(|cx| shows(cx, tab, place("b.md")));
    assert_eq!(is_refused(asks(&mut desk, &mut browser, OrAll::ALL, Some(1))), ErrorCode::NoAccess);
    desk.does(|cx| cx.model[Workspace].allow(place(""), true, false));
    assert_eq!(is_refused(asks(&mut desk, &mut agent, OrAll::ALL, Some(1))), ErrorCode::NoAccess);
    // What the agent wrote on top of it is its own, and the rest isn't.
    desk.asks(&mut agent, DocEdit { doc, base_rev: count(1), changes: change(0, 0, "y"), group: None });
    assert_eq!(desk.answer(&mut agent), Heard::Done);
    assert_eq!(is_refused(asks(&mut desk, &mut agent, OrAll::ALL, Some(2))), ErrorCode::NoAccess);
    // Once that is saved, all that isn't is the agent's.
    is_saved(&mut desk, doc);
    let mut agent = Page::at(&mut desk, agent, "a.md");
    agent.types(&mut desk, one(0, 0, "z"), None);
    agent.types(&mut desk, one(0, 0, "z"), None);
    assert!(is_closed(agent.closes(&mut desk, OrAll::ALL, Some(count(4)))) && !is_open(&desk, agent.doc));
    // And the user may, wherever they are.
    let mut page = Page::browser(&mut desk, "a.md");
    writes(&mut desk, page.doc, 9, 1, |_| one(0, 0, "x"));
    page.reads(&mut desk);
    assert!(is_closed(page.closes(&mut desk, OrAll::ALL, Some(count(1)))));
}
/// Of a text whose history doesn't reach back to its file, nobody can tell whose it is.
#[test]
fn an_agent_loses_no_text_whose_writer_isnt_known_any_more() {
    let mut desk = desk_with("a.md", "text");
    let who = agent(&mut desk, 1);
    let mut agent = Page::at(&mut desk, who, "a.md");
    let (author, caller) = (agent.serial, desk.caller(&agent.who).unwrap());
    desk.does(|cx| {
        for _ in 0..=HISTORY_MAX {
            let whose = Whose { caller: caller.clone(), tab: None };
            take(cx, agent.doc, Author { whose, by: author }, one(0, 0, "x"), How::Edit(None)).unwrap();
        }
    });
    agent.reads(&mut desk);
    let now = agent.rev;
    assert!(matches!(agent.closes(&mut desk, OrAll::ALL, Some(now)), Final::Refused(it) if it.refusal.code() == ErrorCode::NoAccess));
}

/// Closing a tab asks no less than closing the document. Whoever may only read the file neither throws the text away nor has it
/// written, and whoever may not even do that isn't told which file it is.
#[test]
fn whoever_closes_a_tab_decides_only_about_what_they_may_write() {
    let tab = TabId::here(1);
    let cases = [(true, None, ErrorCode::UnsavedChanges), (true, Some(UnsavedFate::Discard), ErrorCode::NoAccess), (true, Some(UnsavedFate::Save), ErrorCode::NoAccess)];
    for (reads, then, says) in cases.into_iter().chain([None, Some(UnsavedFate::Discard)].map(|then| (false, then, ErrorCode::OutsideProject))) {
        let mut desk = desk_with("a.md", "text");
        desk.does(|cx| {
            sessions::put(cx, tab, SessionId::here(1), "site", None);
            shows(cx, tab, place("a.md"));
        });
        let who = desk.window();
        let mut window = Page::of(&mut desk, who, by_tab(1));
        window.types(&mut desk, one(0, 0, "x"), None);
        desk.does(|cx| cx.model[Workspace].allow(place(""), reads, true));
        let mut browser = desk.browser();
        desk.asks(&mut browser, TabClose { tab, comments: None, unsaved: then.map(|then| vec![DocDecision { doc: window.doc, rev: count(1), then }]) });
        assert_eq!(desk.answer(&mut browser), Heard::Pending);
        let [Heard::Called(call)] = desk.heard(&mut window.who)[..] else { panic!("it is asked for what isn't here yet") };
        let state = json!({ "doc": window.doc, "path": path("a.md"), "rev": 1, "line_end": "lf", "readonly": true, "disk": "same", "lines": 1, "bytes": 5 });
        desk.answers(&window.who, call, Final::ok::<DocState>(&serde_json::from_value(state).unwrap()));
        let said = desk.hears(&mut browser);
        assert_eq!(format!("{said:?}").contains("a.md"), reads, "{said:?}");
        assert_eq!(said.into_iter().map(Heard::of).map(is_refused).collect::<Vec<_>>(), [says], "{then:?}");
        assert!(text(&desk, window.doc) == "xtext" && !desk.is_at_work("Save"));
    }
}
/// Its file can't be written any more, or its project has gone, and the document is still open in front of them.
#[test]
fn whoever_sits_here_can_close_whatever_is_open_here() {
    let tab = TabId::here(1);
    let to_read: fn(&mut Workspace) = |it| it.allow(place(""), true, true);
    let gone: fn(&mut Workspace) = |it| it.forbid(&place(""));
    for (is_so, no) in [(to_read, ErrorCode::NoAccess), (gone, ErrorCode::OutsideProject)] {
        let typed = |target: fn(&Desk, &Someone) -> DocTarget| {
            let mut desk = desk_with("a.md", "text");
            desk.does(|cx| sessions::put(cx, tab, SessionId::here(1), "site", None));
            let who = desk.window();
            let target = target(&desk, &who);
            if matches!(target, DocTarget::Tab(_)) {
                desk.does(|cx| shows(cx, tab, place("a.md")));
            }
            let mut window = Page::of(&mut desk, who, target);
            window.types(&mut desk, one(0, 0, "x"), None);
            desk.does(|cx| is_so(&mut cx.model[Workspace]));
            (desk, window)
        };

        let (mut desk, mut window) = typed(|desk, who| by_path(desk, who, &place("a.md")));
        let gives_up = DocClose { doc: window.doc, which: OrAll::ALL, losing: Some(count(1)) };
        let mut browser = desk.browser();
        desk.asks(&mut browser, gives_up.clone());
        assert_eq!(is_refused(desk.answer(&mut browser)), no, "whoever is somewhere else is refused as before");
        assert!(is_open(&desk, window.doc));
        desk.asks(&mut window.who, gives_up);
        assert_eq!((desk.answer(&mut window.who), is_open(&desk, window.doc)), (Heard::Done, false));

        let (mut desk, mut window) = typed(|_, _| by_tab(1));
        let state = json!({ "doc": window.doc, "path": path("a.md"), "rev": 1, "line_end": "lf", "readonly": true, "disk": "same", "lines": 1, "bytes": 5 });
        // (the first says that something isn't saved, so that the window can ask)
        let steps = [(None, Some(ErrorCode::UnsavedChanges)), (Some(UnsavedFate::Save), Some(no)), (Some(UnsavedFate::Discard), None)];
        // (v1's `doc_service:1231`: they save whatever they have open, in a project or not)
        for (then, says) in steps.into_iter().filter(|(then, _)| no == ErrorCode::NoAccess || *then != Some(UnsavedFate::Save)) {
            desk.asks(&mut window.who, TabClose { tab, comments: None, unsaved: then.map(|then| vec![DocDecision { doc: window.doc, rev: count(1), then }]) });
            let heard = desk.heard(&mut window.who);
            let [Heard::Called(call), Heard::Pending] = heard[..] else { panic!("it is asked for what isn't here yet: {heard:?}") };
            desk.answers(&window.who, call, Final::ok::<DocState>(&serde_json::from_value(state.clone()).unwrap()));
            let answer = desk.answer(&mut window.who);
            assert_eq!(if answer == finished(Heard::Done) { None } else { Some(is_refused(answer)) }, says, "{then:?}");
            assert_eq!(is_open(&desk, window.doc), says.is_some());
        }
    }
}
/// Every call of `deckhand` is another client, and the agent behind it is the same. All scripts have one name, so there each is
/// only itself.
#[test]
fn an_agent_gives_up_its_own_text_whatever_link_it_has() {
    let script = |desk: &mut Desk| desk.program(Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: always() });
    let first: fn(&mut Desk) -> Someone = |desk| agent(desk, 1);
    let second: fn(&mut Desk) -> Someone = |desk| agent(desk, 2);
    for (writer, closer, may) in [(first, first, true), (first, second, false), (script, script, false), (script, first, false)] {
        let mut desk = desk_with("a.md", "text");
        let who = writer(&mut desk);
        let mut page = Page::at(&mut desk, who, "a.md");
        page.types(&mut desk, one(0, 0, "draft "), None);
        desk.hangs_up(&page.who);
        let mut who = closer(&mut desk);
        desk.asks(&mut who, DocClose { doc: page.doc, which: OrAll::ALL, losing: Some(count(1)) });
        let answer = desk.answer(&mut who);
        assert!(if may { answer == Heard::Done } else { is_refused(answer) == ErrorCode::NoAccess });
        assert_eq!(is_open(&desk, page.doc), !may);
    }
}

/// While its file is being written, whoever closes it still has it: it is judged when that is over.
#[test]
fn a_close_that_is_refused_changes_nothing() {
    let mut desk = desk_with("a.md", "text");
    let mut window = Page::window(&mut desk, "a.md");
    window.types(&mut desk, one(0, 0, "x"), None);
    let views = desk.model()[Docs].views.len();
    // Another revision than the one they saw.
    assert!(matches!(window.closes(&mut desk, OrAll::ALL, Some(count(0))), Final::Refused(it) if it.refusal.code() == ErrorCode::UnsavedChanges));
    assert_eq!(desk.model()[Docs].views.len(), views);
    // The same, but somebody types while it waits.
    desk.does(|cx| save(cx, window.doc).unwrap());
    desk.asks(&mut window.who, DocClose { doc: window.doc, which: OrAll::ALL, losing: Some(count(1)) });
    assert_eq!((desk.answer(&mut window.who), desk.model()[Docs].views.len()), (Heard::Pending, views));
    writes(&mut desk, window.doc, 9, 1, |_| one(0, 0, "y"));
    desk.works("Save");
    let said = window.reads(&mut desk);
    assert!(matches!(&said[..], [CoreMessage::Finished(it)] if matches!(&it.answer, Final::Refused(it) if it.refusal.code() == ErrorCode::UnsavedChanges)), "{said:?}");
    assert_eq!((window.copy.as_str(), window.rev), ("yxtext", count(2)), "it was told of the edit in between");
}
/// Nobody has it open, it is saved in the end, and it takes more than all such documents together may: it goes before whoever
/// closes it is asked again. That is what they wanted.
#[test]
fn a_document_that_goes_by_itself_is_closed() {
    let mut desk = desk_with("a.md", &"text".repeat(18 << 18));
    let mut page = Page::browser(&mut desk, "a.md");
    page.types(&mut desk, one(0, 4, ""), None);
    assert!(!is_closed(page.closes(&mut desk, OrAll::ALL, None)));
    const SOME: usize = 8 << 20;
    writes(&mut desk, page.doc, 9, 7, |n| if n % 2 == 0 { one(0, SOME, "") } else { one(0, 0, &"x".repeat(SOME)) });
    assert!(desk.model()[Docs].bytes(page.doc) > DOCS_LEFT_BYTES_MAX);
    let now = desk.model()[Docs].doc(page.doc).unwrap().rev;
    desk.does(|cx| save(cx, page.doc).unwrap());
    desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: Some(now) });
    assert_eq!(desk.answer(&mut page.who), Heard::Pending);
    desk.works("Save");
    let said = page.reads(&mut desk);
    let [CoreMessage::Finished(it)] = &said[..] else { panic!("{said:?}") };
    assert!(is_closed(it.answer.clone()) && !is_open(&desk, page.doc));
}

/// The user gives up the text while it is being written. What becomes of the file is known first.
#[test]
fn a_text_that_is_being_written_is_closed_afterwards() {
    let mut desk = desk_with("a.md", "text");
    let mut page = Page::window(&mut desk, "a.md");
    page.types(&mut desk, one(0, 0, "x"), None);
    desk.does(|cx| save(cx, page.doc).unwrap());
    desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: Some(count(1)) });
    assert_eq!((desk.answer(&mut page.who), is_open(&desk, page.doc)), (Heard::Pending, true));
    desk.works("Save");
    assert_eq!((desk.answer(&mut page.who), is_open(&desk, page.doc)), (finished(Heard::Done), false));
}

// ---- what a file is

#[test]
fn a_document_is_a_text_with_the_line_ends_of_its_file() {
    let mut desk = desk_with("a.md", "");
    let mut window = desk.window();
    let opens = |desk: &mut Desk, window: &mut Someone, text: &[u8]| {
        desk.there.0.borrow().files.put(path("a.md"), text);
        let target = by_path(desk, window, &place("a.md"));
        desk.asks(window, DocOpen { target, attach: None, interactive: None });
        desk.works("Reads");
    };
    // (one of them is that of v1's `buffer_crlf_line_ends`: a `\r` alone ends no line)
    let texts =
        [("", LineEnd::Lf), ("one", LineEnd::Lf), ("a\nb\r\n", LineEnd::Lf), ("a\r\nb\n", LineEnd::Crlf), ("\r\n", LineEnd::Crlf), ("a\rx\r\nbb\r\n\r\nc", LineEnd::Crlf), ("a\rb\n", LineEnd::Lf)];
    for (text, line_end) in texts.into_iter().chain([("\u{feff}a\t\u{1b}[0m", LineEnd::Lf)]) {
        opens(&mut desk, &mut window, text.as_bytes());
        let (reply, copy) = is_opened(&mut desk, &mut window);
        assert_eq!((copy.as_str(), reply.line_end), (text, line_end), "{text:?}: not a byte is changed");
    }
    for binary in [&b"\x7fELF\0\0\x01"[..], b"a\0b", b"\x01\x02\x03 a", b"caf\xe9"] {
        opens(&mut desk, &mut window, binary);
        assert_eq!(is_refused_at_last(&mut desk, &mut window), ErrorCode::NotReadable, "{binary:?}");
    }
    opens(&mut desk, &mut window, &vec![b'x'; DOC_BYTES_MAX as usize + 1]);
    assert_eq!(is_refused_at_last(&mut desk, &mut window), ErrorCode::TooLarge);
    desk.there.0.borrow().files.delete(path("a.md"));
    let target = by_path(&desk, &window, &place("a.md"));
    desk.asks(&mut window, DocOpen { target, attach: None, interactive: None });
    desk.works("Reads");
    assert_eq!((is_refused_at_last(&mut desk, &mut window), desk.model()[Docs].open.len()), (ErrorCode::NotFound, 0));
    desk.asks(&mut window, DocOpen { target: by_tab(1), attach: None, interactive: None });
    assert_eq!(is_refused(desk.answer(&mut window)), ErrorCode::NotFound, "a tab without a document");
}

/// v1 showed such a file, too, but put every edit behind the odd byte into another place than the user did.
#[test]
fn a_text_that_isnt_all_utf_8_is_shown_and_never_written() {
    let mut desk = Desk::new();
    let was = b"a line in Latin-1: caf\xe9 au lait\r\n";
    there_is(&mut desk, "a.md", was);
    let mut window = desk.window();
    let target = by_path(&desk, &window, &place("a.md"));
    let (reply, copy) = asks_to_open(&mut desk, &mut window, target, true);
    assert_eq!((copy.as_str(), reply.readonly), ("a line in Latin-1: caf\u{fffd} au lait\r\n", true));
    desk.asks(&mut window, DocEdit { doc: reply.doc, base_rev: reply.rev, changes: change(0, 0, "x"), group: None });
    assert_eq!(is_refused(desk.answer(&mut window)), ErrorCode::NoAccess);
    desk.does(|cx| assert_eq!(save(cx, reply.doc).unwrap_err().code(), ErrorCode::NoAccess));
    assert_eq!(desk.there.0.borrow().files.get(path("a.md")).unwrap(), was);
}

/// Each sees what is so now, with the file as they may know it.
#[test]
fn the_view_says_which_documents_are_open() {
    let mut desk = desk_with("a.rs", "text");
    desk.does(|cx| shows(cx, TabId::here(1), place("a.rs")));
    let (window, browser) = (desk.window(), desk.browser());
    let mut window = Page::of(&mut desk, window, by_tab(1));
    let mut page = Page::of(&mut desk, browser, by_tab(1));
    window.types(&mut desk, one(0, 0, "x"), None);
    page.reads(&mut desk);
    let at_the_window = window.serial;
    for it in [&mut window, &mut page] {
        desk.watch(&mut it.who, &[ViewName::Docs]);
        let docs = &it.who.views.views().docs.as_ref().unwrap().0;
        let [(id, row)] = &docs.iter().collect::<Vec<_>>()[..] else { panic!("{docs:?}") };
        assert_eq!((**id, row.doc, row.rev, row.saved, &row.tabs[..], row.readonly), (it.doc, it.doc, count(1), Some(count(0)), &[TabId::here(1)][..], false));
        assert_eq!(row.language.as_ref().map(|it| it.as_str()), Some("rust"));
        assert_eq!(row.path == FileArg::new(path("a.rs")).unwrap(), it.serial == at_the_window, "a browser is told no path: {:?}", row.path);
    }
}

// ---- how long it takes

/// `cargo nextest run --release --run-ignored only --no-capture -p deckhand-core how_long_a_key_takes`: from the message to the
/// core until all has left, with a long history, a full pile, and somebody else who is told of it. Beside it a command that
/// changes nothing: that much is the engine's, and this test's own world, which reads each message once more.
#[test]
#[ignore = "measures: says something only for an optimized build on a quiet machine"]
fn how_long_a_key_takes() {
    for (name, bytes, at_most) in [("20 MB", DOC_BYTES_MAX as usize - 10_000, 1_000), ("100 KB", 100 << 10, 50)] {
        let mut desk = desk_with("a.md", &"let x = some_call(argument, 42); // \u{e9}\r\n".repeat(bytes / 41));
        let (mut window, mut page) = (Page::window(&mut desk, "a.md"), Page::browser(&mut desk, "a.md"));
        let doc = window.doc;
        writes(&mut desk, doc, 9, HISTORY_MAX as usize + 10, |n| one(n, 0, "z"));
        let mut half_of = |key: bool| {
            let mut times = vec![];
            for n in 0..2_000 {
                desk.hears(&mut window.who);
                desk.hears(&mut page.who);
                let base_rev = desk.model()[Docs].doc(doc).unwrap().rev;
                let command: Command = if key {
                    DocEdit { doc, base_rev, changes: change(n * 41, 0, "x"), group: Some((n as u32 / 20 + 1).into()) }.into()
                } else {
                    DocClose { doc, which: OrAll::This(OneTab { tab: TabId::here(77) }), losing: None }.into()
                };
                let (link, bytes) = (window.who.link, write(&ClientMessage::Command(window.who.request(command))));
                let began = Instant::now();
                desk.core.turn(Event::Said { link, bytes }).unwrap();
                times.push(began.elapsed().as_nanos() as u64 / 1_000);
            }
            times.sort_unstable();
            times[times.len() / 2]
        };
        let (nothing, key) = (half_of(false), half_of(true));
        println!("{name}: a key {key} \u{b5}s, a command that changes nothing {nothing} \u{b5}s");
        assert!(key.saturating_sub(nothing) < at_most, "{name}");
    }
}

/// A text that was deleted and brought back many times, and then cut into thousands of pieces: each of them can be deleted again by
/// each of those redos. That counts, too: it takes hundreds of megabytes otherwise.
#[test]
fn what_was_brought_back_often_costs_more() {
    const SOME: usize = 16 << 10;
    for (times, says) in [(500, Heard::Done), (1_800, Heard::Refused(ErrorCode::NotNow))] {
        let block = "a".repeat(SOME);
        let mut desk = desk_with("a.md", &block);
        let mut page = Page::window(&mut desk, "a.md");
        page.types(&mut desk, one(0, 0, "x"), None);
        page.closes(&mut desk, OrAll::ALL, None);
        desk.does(|cx| {
            let mut writes = |edits: Vec<Edit>, how: How| {
                let author = Author { whose: Whose { caller: Caller::Script {}, tab: None }, by: 9.into() };
                take(cx, page.doc, author, edits, how).unwrap().get()
            };
            for _ in 0..times {
                let last = writes(one(1, SOME, ""), How::Edit(Some(1.into())));
                writes(one(1, 0, &block), How::Undoes(Revs::one(last)));
            }
            (0..16).for_each(|batch| _ = writes((0..1_000).flat_map(|n| one(1 + n * (16 + batch), 0, "z")).collect(), How::Edit(Some(1.into()))));
        });
        let (link, bytes) = (page.who.link, write(&ClientMessage::Command(page.who.request(DocUndo { doc: page.doc }))));
        let began = Instant::now();
        desk.core.turn(Event::Said { link, bytes }).unwrap();
        let took = began.elapsed().as_millis();
        println!("brought back {times} times: it took {took} ms");
        assert_eq!(desk.answer(&mut page.who), says);
        assert!(took < 100 || cfg!(debug_assertions));
    }
}

/// The longest that an undo can take, and what makes it long: every one of these is a history that clients can make.
#[test]
#[ignore = "measures: says something only for an optimized build on a quiet machine"]
fn how_long_the_worst_undo_takes() {
    let replaced = |batch: usize, edits: usize| (0..edits).map(|n| Edit { at: (batch * edits + n) * 2, delete: 1, insert: "b".into() }).collect();
    // how many batches of how many edits, all one group (or each its own, of one letter), the same of what somebody else wrote since,
    // all over the text, and what an undo says. A large one is brought back, and taken back again, as often as the history has room for.
    let cases = [
        (GROUPS_MAX - 1, 0, (HISTORY_MAX as usize - 2 * GROUPS_MAX, 1), Heard::Done),
        (100, 1_000, (0, 1), Heard::Done),
        (100, 1_000, (500, 1), Heard::Done),
        (1_000, 100, (0, 1), Heard::Done),
        (1_000, 100, (500, 1), Heard::Done),
        (200, 1_000, (0, 1), Heard::Done),
        (200, 1_000, (3_000, 1), Heard::Done),
        (20, 1_000, (200, 2), Heard::Done),
        (20, 1_000, (200, 20), Heard::Done),
        (100, 1_000, (500, 20), Heard::Done),
        (1_000, 900, (500, 1), Heard::Refused(ErrorCode::NotNow)),
    ];
    for (batches, edits, (others, each), says) in cases {
        let mut desk = desk_with("a.md", &"a ".repeat(batches * edits.max(1)));
        let mut page = Page::window(&mut desk, "a.md");
        // (nobody is told of anything: this world reads each message, and that takes longer than all that the core does)
        desk.does(|cx| shows(cx, TabId::here(1), place("a.md")));
        page.closes(&mut desk, OrAll::ALL, None);
        desk.does(|cx| {
            let mut writes = |caller: Caller, by: Serial, edits: Vec<Edit>, group: Option<Serial>| {
                take(cx, page.doc, Author { whose: Whose { caller, tab: None }, by }, edits, How::Edit(group)).unwrap();
            };
            for batch in 0..batches {
                let (edits, group) = if edits == 0 { (one(4, 0, "x"), None) } else { (replaced(batch, edits), Some(1.into())) };
                writes(Caller::UserHere {}, page.serial, edits, group);
            }
            // (all of it one group, or it would push the first ones out)
            let all_over = |n: usize| (0..each).flat_map(|k| one(n + k * 2 * batches * edits / each, 0, "z")).collect();
            (0..others).for_each(|n| writes(Caller::Script {}, 9.into(), all_over(n), Some(1.into())));
        });
        let mut took = vec![];
        for n in 0..if edits == 0 { batches } else { 25 } {
            let command: Command = if edits > 0 && n % 2 == 1 && says == Heard::Done { DocRedo { doc: page.doc }.into() } else { DocUndo { doc: page.doc }.into() };
            let (link, bytes) = (page.who.link, write(&ClientMessage::Command(page.who.request(command))));
            let began = Instant::now();
            desk.core.turn(Event::Said { link, bytes }).unwrap();
            took.push(began.elapsed().as_millis());
            assert_eq!(desk.answer(&mut page.who), says);
        }
        let longest = *took.iter().max().unwrap();
        println!("{batches} batches of {edits}, {others} of {each} by others: the first {} ms, the last {} ms, the longest {longest} ms", took[0], took.last().unwrap());
        assert!(longest < if batches * edits > 100_000 { 150 } else { 100 });
        assert!(says != Heard::Done || !text(&desk, page.doc).contains(['b', 'x']), "all of it was taken back");
    }
}

// ---- what a file may say

/// A rule like those of the domains above: a file `no-tabs.*` has none.
pub struct NoTabs;
impl super::Rules for NoTabs {
    fn may_say(&self, cx: &Cx<'_>, file: &Place, text: &[u8]) -> Result<(), Refusal> {
        let is_bad = file.name().starts_with("no-tabs") && text.contains(&b'\t');
        if is_bad { Err(Refusal::new(ErrorCode::BadArguments, format!("{} can't have tabs.", cx.see().named(file)))) } else { Ok(()) }
    }
}
