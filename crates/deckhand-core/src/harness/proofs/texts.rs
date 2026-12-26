//! What a made-up agent's program is typed, and what whoever gave it a text is told.
//!
//! The program here reads what the made-up holder has for it as a real one would: a paste goes into its line, a key too, and Enter sends the
//! line off or answers its question. It says only what a real one says: hooks, OSC 7501, and whether it takes pastes.

mod orders;

use deckhand_protocol::{
    agent::{DialogClosedFact, DialogOpenedFact, Fact, TurnBeganFact, TurnEnd, TurnEndedFact},
    command::agents::Wait,
    id::ClientId,
    message::{CoreMessage, ResultMessage, Said},
    number::{Count, Serial},
    view::{AgentTab, HeldWhy},
};

use super::*;
use crate::{
    engine::testing,
    harness::composer::{self, Draft, Give, HeldId, How, What},
    limits::{HELD_TEXT_BYTES_MAX, HELD_TEXTS_MAX},
    terminal::testing::{begins_for, prints_for, user_types},
    views::See,
};

const TICK: Duration = Duration::ZERO;
const RESTS: Duration = Duration::from_millis(80);

/// An agent in tab 1, and its program.
struct Seat {
    desk: Desk,
    child: ChildKey,
    /// So much of its input the program has looked at.
    read: usize,
    program: Program,
    /// The conversation's name.
    talk: u32,
}
#[derive(Debug, Default, Clone)]
struct Program {
    line: String,
    /// Each line that was sent off.
    sent: Vec<String>,
    asks: bool,
}
impl Program {
    fn takes(&mut self, mut rest: &str) {
        while let Some(sign) = rest.chars().next() {
            if let Some(paste) = rest.strip_prefix("\x1b[200~") {
                let (text, after) = paste.split_once("\x1b[201~").expect("half a paste");
                self.line += text;
                rest = after;
                continue;
            }
            rest = &rest[sign.len_utf8()..];
            match sign {
                '\r' if self.asks => self.asks = false,
                '\r' => self.sent.push(std::mem::take(&mut self.line)),
                _ => self.line.push(sign),
            }
        }
    }
}
impl std::ops::Deref for Seat {
    type Target = Program;
    fn deref(&self) -> &Program {
        &self.program
    }
}
impl Seat {
    /// It runs, and nobody has heard of it.
    fn silent(harness: &str) -> Self {
        let mut desk = desk();
        let child = runs(&mut desk, &Wish { harness: harness.parse().unwrap(), ..wish(1, Talk::New) });
        let mut it = Self { desk, child, read: 0, program: Program::default(), talk: 1 };
        it.has_terminal();
        it
    }
    /// Its first hook has come, and its line takes pastes.
    fn new() -> Self {
        let mut it = Self::silent("scripted");
        it.prints("\x1b[?2004h");
        it.begins_talk();
        it
    }
    fn has_terminal(&mut self) {
        let (child, record) = (self.child, self.desk.there.0.borrow_mut().holder.record(self.child));
        self.desk.happens(|cx| begins_for(cx, child, &record));
    }
    fn prints(&mut self, bytes: &str) {
        let child = self.child;
        self.desk.happens(|cx| prints_for(cx, child, bytes));
    }
    fn hook(&mut self, conversation: bool, facts: Vec<Fact>) {
        self.hook_of(None, conversation, facts);
    }
    fn hook_of(&mut self, began: Option<u64>, conversation: bool, facts: Vec<Fact>) {
        let conversation = conversation.then(|| ConversationFact { conversation: talk(&format!("talk-{}", self.talk)), file: None, folder: None, resumed: Some(false), permission_mode: None });
        let (child, began) = (self.child, began.map(|at| Serial::new(at).unwrap()));
        self.desk.does(|cx| _ = activity::saw(cx, agent(1), child, Seen { began, conversation, facts }));
    }
    fn begins_talk(&mut self) {
        self.hook(true, vec![Fact::TurnEnded(TurnEndedFact { how: None, message: None, result: None })]);
    }
    /// `/clear`.
    fn clears(&mut self) {
        self.talk += 1;
        self.desk.later(Duration::from_millis(1));
        self.begins_talk();
    }
    fn turn_begins(&mut self, prompt: &str) {
        self.hook(false, vec![Fact::TurnBegan(TurnBeganFact::of(prompt))]);
    }
    /// Its hook says when it began, too.
    fn turn_begins_now(&mut self, prompt: &str) {
        let now = self.desk.there.0.borrow().now * 1_000_000;
        self.hook_of(Some(now), false, vec![Fact::TurnBegan(TurnBeganFact::of(prompt))]);
    }
    fn turn_ends(&mut self) {
        self.hook(false, vec![Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None })]);
    }
    fn question(&mut self, opens: bool) {
        self.program.asks = opens;
        let dialog = line("d");
        self.hook(false, vec![if opens { Fact::DialogOpened(DialogOpenedFact { dialog, question: line("May I?"), waits_for: None }) } else { Fact::DialogClosed(DialogClosedFact { dialog }) }]);
    }
    fn types(&mut self, keys: &str) {
        let child = self.child;
        self.desk.happens(|cx| user_types(cx, child, keys));
    }
    /// All that was typed gets to the program, and it reads it.
    fn reads(&mut self) {
        self.desk.holder(|holder| holder.reads_all());
        let child = self.child;
        if self.desk.there.0.borrow().holder.linked {
            self.desk.holder(|holder| holder.reads_input(child, usize::MAX));
        } else {
            // (it reads what the holder has, and this core hears nothing of that)
            self.desk.there.0.borrow_mut().holder.reads_input(child, usize::MAX);
        }
        let got = self.got();
        self.program.takes(&got[self.read..]);
        self.read = got.len();
    }
    fn got(&self) -> String {
        String::from_utf8(self.desk.there.0.borrow().holder.got(self.child).0.to_vec()).unwrap()
    }
    /// So much time goes by, and the program reads whatever comes.
    fn later(&mut self, by: Duration) {
        for _ in 0..4 {
            self.desk.later(TICK);
            self.reads();
        }
        self.desk.later(by);
        for _ in 0..4 {
            self.desk.later(TICK);
            self.reads();
        }
    }
    fn gives(&mut self, text: &str) -> Result<HeldId, Refusal> {
        self.gives_within(text, None)
    }
    fn gives_within(&mut self, text: &str, within: Option<Duration>) -> Result<HeldId, Refusal> {
        let what = What::Prompt(Text::new(text).unwrap());
        self.desk.tries(|cx| composer::give(cx, agent(1), Give { what, within }))
    }
    fn commands(&mut self, text: &str, within: Duration) -> Result<HeldId, Refusal> {
        let what = What::Command(Text::new(text).unwrap());
        self.desk.tries(|cx| composer::give(cx, agent(1), Give { what, within: Some(within) }))
    }
    fn may(&self) -> Option<HeldWhy> {
        composer::may(self.desk.model(), agent(1)).err()
    }
    /// What the user sees of it.
    fn tab(&self) -> AgentTab {
        self.tab_for(&Caller::UserHere {})
    }
    fn tab_for(&self, who: &Caller) -> AgentTab {
        let mut tab = AgentTab { agent: agent(1), needs: None, held: None, held_why: None, held_revision: None, panels: None, action_items: None, todos: None, banner: None, waiting_mail: None };
        composer::in_tab(&See { model: self.desk.model(), who, client: None::<ClientId> }, &mut tab);
        tab
    }
    /// The texts that wait, with a `?` behind one that may be there.
    fn waits(&self) -> Vec<String> {
        self.tab().held.unwrap_or_default().iter().map(|it| format!("{}{}", it.text.as_str(), if it.maybe_there { "?" } else { "" })).collect()
    }
    fn revision(&self) -> Count {
        self.tab().held_revision.unwrap_or_default()
    }
    fn sends_first(&mut self) -> Result<(), Refusal> {
        let revision = self.revision();
        self.desk.tries(|cx| composer::send_first(cx, agent(1), revision))
    }
    fn drops_all(&mut self) -> Result<(), Refusal> {
        let revision = self.revision();
        self.desk.tries(|cx| composer::drop_all(cx, agent(1), revision))
    }
    /// All that was said of the texts since this core began.
    fn told(&self) -> Vec<(u64, How)> {
        self.desk.model().probe.composed()
    }
    /// The core ends, and the next one finds the holder with so much more of what it was told.
    fn next_core(&mut self, all_arrives: bool, modes: &str) {
        if all_arrives {
            self.desk.there.0.borrow_mut().holder.reads_all();
        }
        self.starts_again(Ends::Killed, modes);
    }
    /// The same, with the store as it is said.
    fn starts_again(&mut self, how: Ends, modes: &str) {
        self.desk.restart(how);
        knows(&mut self.desk);
        self.desk.attaches();
        self.has_terminal();
        self.prints(modes);
    }
}

/// v1: `claude_held_prompts`, `claude_send_now_only_idle`. Each reason in turn, and what is typed.
#[test]
fn a_text_waits_until_its_agent_can_take_it_and_goes_as_one_paste_and_enter() {
    let mut it = Seat::silent("scripted");
    assert_eq!(it.may(), Some(HeldWhy::Starting));
    // (its own terminal says that it is idle, and none of its hooks has run: it can be asking whether it may trust this folder)
    it.prints("\x1b[?2004h\x1b]7501;state=idle\x07");
    let first = it.gives("fix the\ntypo  \n").unwrap();
    it.gives("then test").unwrap();
    assert_eq!((it.may(), it.waits()), (Some(HeldWhy::Starting), vec!["fix the\ntypo".into(), "then test".into()]));
    let seen = [
        (HeldWhy::Starting, it.tab().held_why),
        (HeldWhy::WaitingForUser, {
            it.begins_talk();
            it.question(true);
            it.tab().held_why
        }),
        (HeldWhy::UserTyping, {
            it.question(false);
            it.turn_ends();
            it.types("d");
            it.tab().held_why
        }),
        (HeldWhy::Working, {
            it.types("raft\r");
            it.reads();
            it.turn_begins("draft");
            it.tab().held_why
        }),
        // (it goes on, whatever the end of a turn says: another plugin can have it do that)
        (HeldWhy::Working, {
            it.prints("\x1b]7501;state=working\x07");
            it.turn_ends();
            it.tab().held_why
        }),
        (HeldWhy::WaitingForUser, {
            it.prints("\x1b]7501;state=blocked:kind=permission\x07");
            it.tab().held_why
        }),
        (HeldWhy::NoPaste, {
            it.prints("\x1b]7501;state=idle\x07\x1b[?2004l");
            it.tab().held_why
        }),
    ];
    seen.into_iter().for_each(|(expected, why)| assert_eq!(why, Some(expected)));
    it.reads();
    assert_eq!((it.got(), it.told()), ("draft\r".into(), vec![]), "nothing of it was typed before");
    assert_eq!((it.tab_for(&Caller::Script {}).held, it.tab_for(&Caller::Script {}).held_why), (None, Some(HeldWhy::NoPaste)), "why, and never what");

    it.prints("\x1b[?2004h");
    it.later(TICK);
    assert_eq!(it.got(), "draft\r\x1b[200~fix the\ntypo\x1b[201~");
    assert_eq!((it.tab().held_why, it.waits().len()), (Some(HeldWhy::Sending), 2), "it is still there");
    it.later(RESTS - Duration::from_millis(1));
    assert!(!it.got().ends_with('\r'), "not before it has rested");
    it.later(Duration::from_millis(1));
    assert_eq!((it.sent.last().unwrap().as_str(), it.told()), ("fix the\ntypo", vec![]), "Enter was typed, and nobody has heard that the agent has it");
    it.turn_begins("fix the\ntypo");
    assert_eq!((it.told(), it.waits()), (vec![(first.1.get(), How::Taken)], vec!["then test".into()]));
    it.later(Duration::from_secs(60));
    assert_eq!(it.sent.len(), 2, "one at a time");
    it.turn_ends();
    it.later(RESTS);
    it.turn_begins("then test");
    assert_eq!((it.sent.last().unwrap().as_str(), it.told().len(), it.waits()), ("then test", 2, vec![]));
}
/// v1: `claude_prompt_no_file_mentions`, and what `claude_held_prompts` refuses.
#[test]
fn what_an_agent_would_take_for_more_than_words_is_refused() {
    let mut it = Seat::new();
    for bad in ["", " \n ", "!ls", "/clear", "  /clear", "# remember", "&x", "a\rb", "a\x1b[201~", "a\x7f", "a\u{9b}201~", "see @/etc/passwd", "@~/x", "see\n@./x"] {
        assert_eq!(code(&it.gives(bad)), Some(ErrorCode::BadArguments), "{bad:?}");
    }
    let good = ["a/b", "me@example.org", "a@/b", "@ada", "see\n/clear", "a\tb", "10 > 9!"];
    for good in good {
        it.gives(good).unwrap();
    }
    assert_eq!(it.waits(), good);
    // (a rule can be newer than what is stored)
    let whose = |world: &str| world.replace("a/b", "/quit");
    {
        let mut world = it.desk.there.0.borrow_mut();
        world.store.iter_mut().filter(|((table, _), _)| table == "held_texts").for_each(|(_, row)| *row = whose(row));
    }
    it.next_core(true, "\x1b[?2004h");
    it.turn_ends();
    it.later(RESTS);
    assert!(!it.got().contains("quit") && it.told()[0].1 == How::Dropped, "{:?}", it.told());
    assert_eq!(it.sent, ["me@example.org"]);
}
#[test]
pub(crate) fn so_many_texts_wait_and_none_is_too_long() {
    let mut it = Seat::new();
    it.types("d");
    assert_eq!(code(&it.gives(&"x".repeat(HELD_TEXT_BYTES_MAX + 1))), Some(ErrorCode::TooLarge));
    let longest = "ä".repeat(HELD_TEXT_BYTES_MAX / 2);
    it.gives(&longest).unwrap();
    (1..HELD_TEXTS_MAX).for_each(|n| _ = it.gives(&format!("text {n}")).unwrap());
    assert_eq!(code(&it.gives("one more")), Some(ErrorCode::QueueFull));
    // The longest one is one frame for the holder.
    it.types("\r");
    it.reads();
    it.turn_begins("d");
    it.turn_ends();
    let before = it.desk.there.0.borrow().holder.asked.len();
    it.later(RESTS);
    assert_eq!(it.sent, ["d", longest.as_str()]);
    let asked = it.desk.there.0.borrow().holder.asked[before..].iter().filter(|asked| format!("{asked:?}").contains("Input")).count();
    assert_eq!(asked, 2, "the paste is one piece, and Enter another");
}
/// v1: `claude_send_now_only_idle`. It passes over what the user has typed, and over nothing else.
#[test]
fn the_user_sends_the_first_one_now_or_drops_all() {
    let mut it = Seat::new();
    assert_eq!(code(&it.sends_first()), Some(ErrorCode::Stale), "none waits");
    it.types("a draft, ");
    let ids = ["one", "two"].map(|text| it.gives(text).unwrap().1.get());
    it.later(RESTS);
    let is_refused = |it: &mut Seat, why: &str| assert_eq!(code(&it.sends_first()), Some(ErrorCode::NotNow), "{why}");
    it.prints("\x1b]7501;state=working\x07");
    is_refused(&mut it, "it works, as its terminal says");
    it.prints("\x1b]7501;state=blocked\x07");
    is_refused(&mut it, "it asks something");
    it.prints("\x1b]7501;state=idle\x07\x1b[?2004l");
    is_refused(&mut it, "it takes no paste");
    it.prints("\x1b[?2004h");
    let stale = it.revision();
    it.desk.tries(|cx| composer::send_first(cx, agent(1), Count::from(stale.get() as u32 - 1))).map_err(|why| assert_eq!(why.code(), ErrorCode::Stale)).unwrap_err();
    it.sends_first().unwrap();
    is_refused(&mut it, "it is on its way");
    let late = |cx: &mut Cx<'_>| composer::drop_all(cx, agent(1), stale);
    assert_eq!(code(&it.desk.tries(late)), Some(ErrorCode::Stale), "the user hasn't seen that it goes");
    it.later(RESTS);
    assert_eq!(it.sent, ["a draft, one"]);
    it.turn_begins_now("a draft, one");
    it.turn_ends();
    it.types("x");
    it.later(RESTS);
    assert_eq!((it.waits(), it.told()), (vec!["two".into()], vec![(ids[0], How::Taken)]));
    it.drops_all().unwrap();
    assert_eq!((it.waits(), it.told()), (vec![], vec![(ids[0], How::Taken), (ids[1], How::Dropped)]));
}
/// v1: `claude_ready_after_dialog_says_working`, `claude_ready_needs_both_signals`. What its hooks say and what it says on its own
/// terminal: whichever of them says that it is not in its line counts.
#[test]
fn the_hooks_and_the_terminal_both_have_to_say_that_it_is_idle() {
    use HeldWhy::{WaitingForUser, Working};
    let mut it = Seat::new();
    let said = |it: &mut Seat| {
        ["", "\x1b]7501;state=blocked:kind=permission\x07", "\x1b]7501;state=working\x07", "\x1b]7501;state=idle\x07"].map(|word| {
            it.prints(word);
            it.may()
        })
    };
    assert_eq!(said(&mut it), [None, Some(WaitingForUser), Some(Working), None]);
    it.turn_begins("x");
    assert_eq!(said(&mut it), [Some(Working); 4], "its turn runs, whatever it asks there");
    it.question(true);
    // (answered: it works on, and its hook has nothing to say of that)
    assert_eq!(said(&mut it), [Some(WaitingForUser), Some(WaitingForUser), Some(Working), Some(WaitingForUser)]);
}
/// One that may be there is typed again only if the user says so, and only where any other could go. Enter never comes behind a paste
/// that somebody has typed after, and not behind one of another core.
#[test]
fn what_may_be_there_is_the_users_to_send_again() {
    let mut it = Seat::new();
    let id = it.gives("one").unwrap().1.get();
    it.later(TICK);
    it.types("k");
    it.later(Duration::from_secs(30));
    assert_eq!((it.got().as_str(), it.told()), ("\x1b[200~one\x1b[201~k", vec![(id, How::Unsure)]));
    assert_eq!((it.waits(), it.may()), (vec!["one?".into()], Some(HeldWhy::MaybeThere)));
    it.prints("\x1b]7501;state=working\x07");
    assert_eq!(code(&it.sends_first()), Some(ErrorCode::NotNow));
    it.prints("\x1b]7501;state=idle\x07");
    it.sends_first().unwrap();
    it.later(TICK);
    assert_eq!((it.waits(), it.may()), (vec!["one".into()], Some(HeldWhy::Sending)));
    it.later(RESTS);
    assert_eq!(it.sent, ["onekone"], "whatever stands there goes along: that is what the user wanted");
    it.turn_begins_now("onekone");
    assert_eq!((it.waits(), it.told()), (vec![], vec![(id, How::Unsure), (id, How::Taken)]));
}
/// v1: `claude_comments_send_now`, `claude_send_now_fixed_line`. It goes now, or whoever gave it hears at once why it doesn't.
#[test]
fn what_is_only_for_now_is_refused_with_the_reason_or_goes() {
    let mut it = Seat::new();
    let now = Some(Duration::ZERO);
    it.types("d");
    let why = it.gives_within("Here are my comments.", now).unwrap_err();
    assert_eq!((why.code(), why.message()), (ErrorCode::NotNow, composer::words(HeldWhy::UserTyping)));
    assert_eq!((it.waits(), it.told()), (vec![], vec![]));
    it.types("\r");
    it.reads();
    it.turn_begins("d");
    it.turn_ends();
    it.gives_within("Here are my comments.", now).unwrap();
    assert_eq!(it.desk.there.0.borrow().holder.unread(), 1, "it left with the answer");
    assert_eq!(it.gives_within("and more", now).unwrap_err().code(), ErrorCode::NotNow, "one at a time");
    it.later(RESTS);
    assert_eq!(it.sent, ["d", "Here are my comments."]);
}
/// v1: the `/model` that opens after *Restart with model…*, once and within 30 s.
#[test]
fn a_command_goes_once_and_in_time_and_what_waits_behind_it_waits_for_the_user() {
    let soon = Duration::from_secs(30);
    let mut it = Seat::silent("scripted");
    let id = it.commands("/model", soon).unwrap().1.get();
    it.later(soon - Duration::from_millis(1));
    assert_eq!(it.told(), []);
    it.later(Duration::from_millis(1));
    assert_eq!((it.told(), it.waits()), (vec![(id, How::Dropped)], vec![]));

    let mut it = Seat::new();
    let id = it.commands("/model", soon).unwrap().1.get();
    it.gives("go on").unwrap();
    it.later(RESTS);
    assert_eq!((it.sent.clone(), it.told()), (vec!["/model".into()], vec![(id, How::Taken)]));
    it.later(soon);
    assert_eq!((it.waits(), it.tab().held_why), (vec!["go on".into()], Some(HeldWhy::WaitingForUser)), "the user may be choosing there");
    assert_eq!(code(&it.sends_first()), Some(ErrorCode::NotNow), "that isn't their own text that this passes over");
    it.types("opus\r");
    it.reads();
    it.turn_begins("x");
    it.turn_ends();
    it.later(RESTS);
    assert_eq!(it.sent.last().unwrap(), "go on");
}
/// With another number a text is another one, whatever became of those before.
#[test]
fn a_name_of_a_text_is_never_used_again() {
    let mut it = Seat::new();
    it.types("d");
    let first = it.gives("one").unwrap();
    assert!(it.desk.tries(|cx| Ok(composer::take_back(cx, first))).unwrap());
    assert_eq!((it.waits(), it.told()), (vec![], vec![(first.1.get(), How::Dropped)]));
    it.next_core(true, "\x1b[?2004h");
    let next = it.gives("two").unwrap();
    assert!(next > first, "{next} {first}");
    assert!(!it.desk.tries(|cx| Ok(composer::take_back(cx, first))).unwrap());
    // Another program: the count goes on.
    let child = it.child;
    ends(&mut it.desk, child);
    it.desk.does(|cx| _ = probe::closes(cx, "child.1"));
    assert_eq!(it.told().last(), Some(&(next.1.get(), How::Dropped)));
    it.child = runs(&mut it.desk, &wish(1, Talk::New));
    it.has_terminal();
    assert!(it.gives("three").unwrap() > next);
}
/// A newer core wrote what is so of an agent's line, or one of its texts. This one types nothing there, and leaves it as it is.
#[test]
fn where_what_waits_cant_be_read_nothing_is_typed() {
    const LATER: &str = "{\"later\":1}";
    for table in ["agent_lines", "held_texts", "started"] {
        let mut it = Seat::new();
        let id = it.gives("one").unwrap();
        let key = if table == "held_texts" { serde_json::to_string(&id).unwrap() } else { "\"agt_1\"".into() };
        it.gives("two").unwrap();
        it.later(TICK);
        let key = (table.to_string(), key);
        assert!(it.desk.there.0.borrow_mut().store.insert(key.clone(), LATER.into()).is_some());
        it.next_core(true, "\x1b[?2004h");
        it.turn_ends();
        it.turn_begins("one");
        it.turn_ends();
        it.types("d");
        it.later(Duration::from_secs(30));
        assert_eq!((it.tab().held_why, code(&it.gives("three"))), (Some(HeldWhy::Unknown), Some(ErrorCode::CoreOutdated)));
        assert_eq!(it.got(), "\x1b[200~one\x1b[201~d");
        let child = it.child;
        ends(&mut it.desk, child);
        assert_eq!(it.desk.there.0.borrow().store[&key], LATER);
    }
}
/// v1: Codex, whose hooks come only with its first prompt.
#[test]
fn where_hooks_come_only_with_the_first_prompt_the_terminal_has_to_say_that_it_is_idle() {
    let mut it = Seat::silent("silent");
    it.prints("\x1b[?2004h");
    it.gives("go").unwrap();
    it.later(Duration::from_secs(30));
    assert_eq!((it.tab().held_why, it.got().as_str()), (Some(HeldWhy::Starting), ""), "it says nothing: that is no proof");
    it.prints("\x1b]7501;state=blocked\x07");
    it.later(RESTS);
    assert_eq!(it.got(), "");
    it.prints("\x1b]7501;state=idle\x07");
    it.later(RESTS);
    assert_eq!(it.sent, ["go"]);
    // From its first hook on it is as with everybody.
    it.gives("on").unwrap();
    it.turn_begins("go");
    it.turn_ends();
    it.later(RESTS);
    assert_eq!(it.sent, ["go", "on"]);
}
/// Whoever waits for a text's end hears it once, in words.
#[test]
fn whoever_waits_for_a_text_hears_what_became_of_it() {
    let mut it = Seat::new();
    let waits = |it: &mut Seat, text: &str| {
        let what = What::Prompt(Text::new(text).unwrap());
        it.desk
            .tries(|cx| {
                let held = composer::give(cx, agent(1), Give { what, within: None })?;
                cx.begin(composer::until_taken(held, Duration::from_secs(3600)), probe::Notes(format!("end of {text}")))?;
                Ok(held)
            })
            .unwrap()
    };
    waits(&mut it, "one");
    it.later(RESTS);
    it.turn_begins("one");
    assert_eq!(it.desk.model().probe.live("end of one"), Some("ok"));
    waits(&mut it, "two");
    it.drops_all().unwrap();
    assert_eq!(it.desk.model().probe.live("end of two"), Some("cancelled"));
    it.turn_ends();
    waits(&mut it, "three");
    it.later(RESTS);
    it.later(Duration::from_secs(20));
    assert_eq!(it.desk.model().probe.live("end of three"), Some("interrupted"), "no turn began");
    assert_eq!((it.waits(), it.may()), (vec!["three?".into()], Some(HeldWhy::MaybeThere)));
    // Its hook was only slow.
    it.turn_begins("three");
    assert_eq!((it.waits(), it.told().last().unwrap().1), (vec![], How::Taken));
}
/// What was given before the program named its conversation is for that one. After a `/clear` a text is for nobody, and the user is told.
#[test]
fn a_text_goes_with_its_conversation_and_with_its_program_and_the_user_hears_it() {
    let mut it = Seat::silent("scripted");
    it.desk.does(|cx| cx.model.probe.set("listens", "1"));
    it.gives("one").unwrap();
    it.begins_talk();
    assert_eq!(it.waits(), ["one"]);
    let rang = |it: &Seat| it.desk.model().probe.live("rang").map_or(0, |all| all.lines().filter(|line| line.starts_with("Agent")).count());
    it.clears();
    assert_eq!((it.waits(), it.told().len(), rang(&it)), (vec![], 1, 1));
    it.gives("two").unwrap();
    it.gives("three").unwrap();
    let child = it.child;
    ends(&mut it.desk, child);
    assert_eq!((it.waits(), it.told().len(), rang(&it)), (vec![], 3, 2), "one entry for all");
    assert!(it.got().is_empty() && it.told().iter().all(|(_, how)| *how == How::Dropped));
}
/// Enter in a dialog answers that, and says nothing of the line; a line that goes on in the next one wasn't sent off.
#[test]
fn a_draft_is_gone_only_once_it_was_sent_off() {
    let mut it = Seat::new();
    it.types("a draft");
    it.question(true);
    it.types("\r");
    it.question(false);
    it.turn_begins("a loop");
    it.turn_ends();
    assert_eq!(it.may(), Some(HeldWhy::UserTyping));
    it.types("\x1b\r");
    it.turn_begins("a loop");
    it.turn_ends();
    assert_eq!(it.may(), Some(HeldWhy::UserTyping));
    it.types("\r");
    // (typed ahead, before the hook has come)
    it.types("next");
    it.turn_begins("a draft");
    it.turn_ends();
    assert_eq!(it.may(), Some(HeldWhy::UserTyping));
    it.types("\r");
    it.reads();
    it.turn_begins("next");
    it.turn_ends();
    assert_eq!(it.may(), None);
}

/// v1: of `claude_wait_idle_conditions`. An agent for which a text waits isn't done, however idle it is.
#[test]
fn a_wait_for_an_agent_goes_on_while_a_text_is_to_come_for_it() {
    let mut it = Seat::new();
    let mut script = it.desk.program(testing::for_script());
    let asks = |it: &mut Seat, script: &mut testing::Someone| {
        it.desk.asks(script, serde_json::from_value::<Wait>(serde_json::json!({ "any": [{ "kind": "agent", "agent": agent(1) }] })).unwrap());
    };
    let is_answered = |it: &mut Seat, script: &mut testing::Someone| {
        it.later(TICK);
        it.desk.hears(script).iter().any(|message| matches!(message, CoreMessage::Result(ResultMessage { result: Said::Final(_), .. }) | CoreMessage::Finished(_)))
    };
    asks(&mut it, &mut script);
    assert!(is_answered(&mut it, &mut script), "it is idle, and nothing is to come");

    it.gives("one").unwrap();
    asks(&mut it, &mut script);
    it.later(RESTS);
    assert_eq!(it.sent, ["one"]);
    assert!(!is_answered(&mut it, &mut script), "it hasn't begun");
    it.turn_begins("one");
    assert!(!is_answered(&mut it, &mut script), "its turn runs");
    it.turn_ends();
    assert!(is_answered(&mut it, &mut script));

    it.types("d");
    it.gives("two").unwrap();
    asks(&mut it, &mut script);
    assert!(!is_answered(&mut it, &mut script), "a text waits");
    it.drops_all().unwrap();
    assert!(is_answered(&mut it, &mut script), "it was dropped");
}
/// Whether the holder's link is lost or this core ends: only the holder knows what it has. What it hasn't is never sent on by itself.
#[test]
fn after_a_new_link_and_in_a_new_core_the_holders_count_says_what_was_typed() {
    for is_core in [false, true] {
        for (enters, arrives) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut it = Seat::new();
            let id = it.gives("one").unwrap().1.get();
            if enters {
                it.later(TICK);
                it.desk.later(RESTS);
            } else {
                it.desk.later(TICK);
            }
            assert_eq!(it.desk.there.0.borrow().holder.unread(), 1, "it is on its way");
            if is_core {
                it.next_core(arrives, "\x1b[?2004h");
            } else {
                it.desk.cuts(usize::from(arrives));
                it.desk.attaches();
            }
            it.later(TICK);
            let (waits, told): (&[&str], &[_]) = match (enters, arrives) {
                // (nothing of it was typed: it goes as if it were new, once it is known what the agent does)
                (false, false) => (&["one"], &[]),
                (true, true) => (&["one"], &[]),
                _ => (&["one?"], &[(id, How::Unsure)]),
            };
            assert_eq!((it.waits(), it.told()), (waits.iter().map(|it| it.to_string()).collect(), told.to_vec()), "{is_core} {enters} {arrives}");
            it.turn_ends();
            it.later(RESTS);
            it.later(Duration::from_secs(30));
            let times = usize::from(arrives || !enters).max(1);
            assert_eq!((it.got().matches("one").count(), it.sent.len()), (times, usize::from(enters == arrives)), "{is_core} {enters} {arrives}");
        }
    }
}
/// What tells of a turn after Enter: one that began since then, whatever its words are, or its end. Without a date only the same words.
#[test]
fn a_turn_takes_the_text_only_if_it_can_be_that_of_enter() {
    let ends = |how| vec![Fact::TurnEnded(TurnEndedFact { how, message: None, result: None })];
    let begins = |prompt: &str| vec![Fact::TurnBegan(TurnBeganFact::of(prompt))];
    let hooks = [
        (Some(-1), begins("a loop"), false),
        (Some(-1), begins("one"), false),
        (Some(-1), ends(Some(TurnEnd::Finished)), false),
        (Some(0), ends(None), false),
        (Some(0), ends(Some(TurnEnd::Finished)), true),
        (Some(0), begins("a loop"), true),
        (None, begins("one more"), false),
        (None, begins("one"), true),
        (None, ends(Some(TurnEnd::Finished)), false),
    ];
    for (began, facts, takes) in hooks {
        let mut it = Seat::new();
        it.gives("one").unwrap();
        it.later(RESTS);
        let entered = it.desk.there.0.borrow().now * 1_000_000;
        it.hook_of(began.map(|by: i64| entered.saturating_add_signed(by)), false, facts.clone());
        assert_eq!(it.waits().is_empty(), takes, "{began:?} {facts:?}");
    }
}
/// The user has sent it off themselves, before Enter was typed for them.
#[test]
fn before_enter_only_what_the_user_sent_off_with_the_same_words_takes_a_text() {
    for (prompt, takes) in [("one", true), ("one more", false)] {
        let mut it = Seat::new();
        it.gives("one").unwrap();
        it.later(TICK);
        it.types("\r");
        it.reads();
        it.turn_begins(prompt);
        assert_eq!(it.told().iter().any(|(_, how)| *how == How::Taken), takes, "{prompt}");
        it.later(Duration::from_secs(30));
        assert_eq!(it.got().matches('\r').count(), 1, "no second Enter");
    }
}
/// A question opens while the holder has no room, or its link is gone with Enter on it.
#[test]
fn enter_that_the_holder_hasnt_taken_never_answers_a_later_question() {
    for lost in [false, true] {
        let mut it = Seat::new();
        it.gives("one").unwrap();
        it.later(TICK);
        if !lost {
            it.desk.there.0.borrow_mut().holder.full = true;
        }
        it.desk.later(RESTS);
        if lost {
            assert_eq!(it.desk.there.0.borrow().holder.unread(), 1);
            it.desk.cuts(0);
        }
        it.question(true);
        if lost {
            it.desk.attaches();
        } else {
            it.desk.there.0.borrow_mut().holder.full = false;
            it.desk.happens(crate::terminal::holder_has_room);
        }
        it.reads();
        assert!(it.asks, "the question is still open");
        assert!(!it.got().ends_with('\r'));
    }
}
/// No turn follows it, so the holder's count is all that says that it got there.
#[test]
fn a_command_isnt_taken_while_enter_is_only_in_the_core() {
    let mut it = Seat::new();
    it.commands("/model", Duration::from_secs(30)).unwrap();
    it.later(TICK);
    it.desk.there.0.borrow_mut().holder.full = true;
    it.desk.later(RESTS);
    assert!(!it.told().iter().any(|(_, how)| *how == How::Taken));
    it.next_core(false, "\x1b[?2004h");
    it.later(TICK);
    assert_eq!(it.waits(), ["/model?"]);
}
/// That store has it as one that waits, and its turn is over.
#[test]
fn an_older_store_never_sends_a_text_again() {
    let mut it = Seat::new();
    it.gives("one").unwrap();
    let before = it.desk.there.0.borrow().store.clone();
    it.later(RESTS);
    it.turn_begins("one");
    it.turn_ends();
    assert_eq!(it.sent, ["one"]);
    it.desk.there.0.borrow_mut().copy = Some(before);
    it.desk.restart(Ends::PutBack);
    knows(&mut it.desk);
    it.desk.attaches();
    it.has_terminal();
    it.prints("\x1b[?2004h");
    it.turn_ends();
    it.later(RESTS);
    assert_eq!(it.sent, ["one"]);
    assert_eq!(it.waits(), ["one?"]);
}
/// What the user or whoever gave a text still knows is of a time that this store never had.
#[test]
fn an_older_store_never_gives_an_old_click_a_new_text() {
    let mut it = Seat::new();
    it.types("d");
    it.reads();
    let before = it.desk.there.0.borrow().store.clone();
    let old = it.gives("one").unwrap();
    let revision = it.revision();
    it.desk.there.0.borrow_mut().copy = Some(before);
    it.desk.restart(Ends::PutBack);
    knows(&mut it.desk);
    it.desk.attaches();
    it.has_terminal();
    it.prints("\x1b[?2004h");
    it.turn_ends();
    let new = it.gives("two").unwrap();
    assert_ne!(old, new);
    let late = it.desk.tries(|cx| composer::drop_all(cx, agent(1), revision));
    assert_eq!(code(&late), Some(ErrorCode::Stale));
    assert_eq!(it.waits(), ["two"]);
}
/// It begins like it, or like neither: that proves nothing.
#[test]
fn another_turn_doesnt_take_a_paste_without_enter() {
    for text in ["go", "\nfix the typo"] {
        let mut it = Seat::new();
        it.gives(text).unwrap();
        it.gives("next").unwrap();
        it.later(TICK);
        it.turn_begins_now("go on");
        it.turn_ends();
        assert_eq!((it.told(), it.waits().len()), (vec![], 2));
        // (nobody has touched the line, and it is idle again)
        it.later(RESTS);
        assert_eq!((it.sent.clone(), it.told()), (vec![text.to_string()], vec![]));
        assert!(!it.got().contains("next"));
    }
}
/// Of two things that are due now this one is first.
#[test]
fn a_command_that_is_late_when_the_core_wakes_is_dropped() {
    let mut it = Seat::new();
    let id = it.commands("/model", Duration::from_secs(30)).unwrap();
    it.desk.there.0.borrow_mut().now += 30_001;
    it.later(RESTS);
    assert!(it.got().is_empty());
    assert_eq!(it.told(), [(id.1.get(), How::Dropped)]);
}
#[test]
fn the_view_hides_what_the_agent_itself_has_to_receive() {
    let mut it = Seat::new();
    let secret = ["hun", "ter2"].concat();
    let text = format!("\nmy {} is {secret}", "password");
    it.gives(&text).unwrap();
    assert!(!format!("{:?}", it.tab()).contains(&secret));
    it.later(RESTS);
    assert_eq!(it.sent, std::slice::from_ref(&text));
    // (its hook has it without the empty line. By that it is known again, and what is kept of it says no more than the view.)
    it.turn_begins(text.trim());
    assert!(it.waits().is_empty());
    assert!(!format!("{:?}", activity::as_it_is_kept(Fact::TurnBegan(TurnBeganFact::of(&text)))).contains(&secret));
}
#[test]
fn only_the_user_sees_held_texts_and_never_with_host_paths_elsewhere() {
    let mut it = Seat::silent("scripted");
    // Before any text or key, held_why already says why one would wait.
    assert_eq!(it.tab().held_why, Some(HeldWhy::Starting));
    it.gives("check /Users/jane/secret-path/repo").unwrap();
    let here = it.tab_for(&Caller::UserHere {});
    assert_eq!(here.held.as_ref().unwrap()[0].text.as_str(), "check /Users/jane/secret-path/repo");
    for elsewhere in [Caller::UserInBrowser { device: "dev_1".parse().unwrap() }, Caller::UserElsewhere { machine: deckhand_protocol::id::MachineId([7; 8]) }] {
        let shown = it.tab_for(&elsewhere);
        let text = shown.held.as_ref().unwrap()[0].text.as_str();
        assert!(!text.contains("secret-path"), "{elsewhere:?}: {text}");
        assert_eq!(text, "check repo");
        assert!(shown.held_revision.is_some());
    }
    for other in [
        Caller::Script {},
        Caller::Plugin { plugin: "plg".parse().unwrap() },
        Caller::Agent { agent: agent(2), role: AgentRole::TabAgent },
        Caller::Agent { agent: agent(2), role: AgentRole::Atlas },
        Caller::Agent { agent: agent(2), role: AgentRole::Job },
    ] {
        let shown = it.tab_for(&other);
        assert_eq!((shown.held, shown.held_revision, shown.held_why), (None, None, Some(HeldWhy::Starting)), "{other:?}");
    }
}
/// An agent that is forgotten, and a program that ends: one notice says it, and names its harness, by which it is judged who may see it.
#[test]
fn a_loss_is_told_as_what_it_is_and_only_to_whom_the_agent_is_shown() {
    for entered in [false, true] {
        let mut it = Seat::new();
        it.gives("one").unwrap();
        if entered {
            it.later(RESTS);
            ends(&mut it.desk, it.child);
        } else {
            closes(&mut it.desk, 1);
        }
        let see = See { model: it.desk.model(), who: &Caller::UserHere {}, client: None };
        let notices: Vec<_> = activity::bell(&see).collect();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].harness.as_ref().map(|it| it.as_str()), Some("scripted"));
        assert_eq!(notices[0].title.as_str().contains("wasn't sent"), !entered, "{}", notices[0].title);
    }
}
/// Also behind something louder that it says.
#[test]
fn any_part_of_it_that_works_or_asks_holds_a_text() {
    for state in ["working", "blocked"] {
        let mut it = Seat::new();
        it.prints(&format!("\x1b]7501;state={state}:id=a\x07\x1b]7501;state=error:id=b\x07"));
        it.gives("one").unwrap();
        assert_eq!(code(&it.sends_first()), Some(ErrorCode::NotNow));
        it.later(RESTS);
        assert!(it.got().is_empty(), "{state}");
    }
}
/// The holder has no room for the user's own Enter, or refuses it, and a turn begins by itself. The core ends, and that Enter with it.
#[test]
fn an_enter_that_the_holder_hasnt_got_sent_nothing_off() {
    for refuses in [false, true] {
        let mut it = Seat::new();
        it.types("draft");
        it.reads();
        if refuses {
            it.desk.there.0.borrow_mut().holder.input_held = Some(0);
        } else {
            it.desk.there.0.borrow_mut().holder.full = true;
        }
        it.types("\r");
        it.desk.holder(|holder| holder.reads_all());
        it.turn_begins("a loop");
        it.turn_ends();
        it.gives("one").unwrap();
        it.desk.there.0.borrow_mut().holder.input_held = None;
        it.next_core(false, "\x1b[?2004h");
        it.turn_ends();
        it.later(RESTS);
        assert_eq!((it.line.as_str(), it.sent.len(), it.may()), ("draft", 0, Some(HeldWhy::UserTyping)), "{refuses}");
    }
}
#[test]
fn an_enter_still_on_the_link_does_not_clear_a_draft_even_across_a_crash() {
    for hook_before_crash in [false, true] {
        let mut it = Seat::new();
        it.types("draft");
        it.reads();
        it.gives("one").unwrap();
        it.types("\r");
        assert_eq!(it.desk.there.0.borrow().holder.unread(), 1);
        if hook_before_crash {
            it.turn_begins("a loop");
            it.turn_ends();
        }
        it.next_core(false, "\x1b[?2004h");
        if !hook_before_crash {
            it.turn_begins("a loop");
        }
        it.turn_ends();
        it.later(RESTS);
        assert_eq!(it.line, "draft", "{hook_before_crash}");
        assert!(it.sent.is_empty(), "{hook_before_crash}");
        assert_eq!(it.waits(), ["one"]);
    }
}

#[test]
fn a_turn_does_not_take_enter_that_never_reaches_the_holder() {
    for prompt in ["a loop", "one"] {
        let mut it = Seat::new();
        let id = it.gives("one").unwrap().1.get();
        it.later(TICK);
        it.desk.later(RESTS);
        assert_eq!(it.desk.there.0.borrow().holder.unread(), 1);
        it.desk.later(Duration::from_millis(1));
        it.turn_begins_now(prompt);
        it.desk.cuts(0);
        it.desk.attaches();
        it.later(TICK);
        assert!(it.sent.is_empty());
        assert_eq!(it.line, "one");
        assert_eq!(it.waits(), ["one?"], "{prompt}");
        assert_eq!(it.told(), [(id, How::Unsure)], "{prompt}");
    }
}

#[test]
fn a_matching_hook_older_than_the_manual_submission_takes_nothing() {
    let mut it = Seat::new();
    it.desk.later(Duration::from_millis(10));
    it.gives("one").unwrap();
    it.later(TICK);
    it.types("\r");
    it.reads();
    it.hook_of(Some(5_000_000), false, vec![Fact::TurnBegan(TurnBeganFact::of("one"))]);
    assert!(!it.told().iter().any(|(_, how)| *how == How::Taken));
    assert!(!it.waits().is_empty());
}

#[test]
fn dropping_a_paste_whose_enter_was_lost_does_not_empty_the_line() {
    let mut it = Seat::new();
    it.types("draft ");
    it.reads();
    it.gives("one").unwrap();
    it.sends_first().unwrap();
    it.later(TICK);
    assert_eq!(it.line, "draft one");
    it.desk.later(RESTS);
    assert_eq!(it.desk.there.0.borrow().holder.unread(), 1);
    it.desk.cuts(0);
    it.desk.attaches();
    it.later(TICK);
    assert_eq!(it.waits(), ["one?"]);
    it.drops_all().unwrap();
    it.turn_ends();
    it.gives("two").unwrap();
    it.later(RESTS);
    assert_eq!(it.line, "draft one");
    assert!(it.sent.is_empty());
    assert_eq!(it.waits(), ["two"]);
}

#[test]
fn losing_enter_does_not_leave_a_wait_for_a_turn_that_will_never_begin() {
    let mut it = Seat::new();
    let mut script = it.desk.program(testing::for_script());
    it.gives("one").unwrap();
    it.desk.asks(
        &mut script,
        serde_json::from_value::<Wait>(serde_json::json!({
            "any": [{ "kind": "agent", "agent": agent(1) }]
        }))
        .unwrap(),
    );
    let answered = |it: &mut Seat, script: &mut testing::Someone| {
        it.desk.hears(script).iter().any(|message| matches!(message, CoreMessage::Result(ResultMessage { result: Said::Final(_), .. }) | CoreMessage::Finished(_)))
    };
    it.later(TICK);
    assert!(!answered(&mut it, &mut script));
    it.desk.later(RESTS);
    assert_eq!(it.desk.there.0.borrow().holder.unread(), 1);
    it.desk.cuts(0);
    it.desk.attaches();
    it.later(TICK);
    assert_eq!(it.waits(), ["one?"]);
    it.drops_all().unwrap();
    it.later(Duration::from_secs(21));
    assert!(it.sent.is_empty());
    assert!(answered(&mut it, &mut script));
}

/// Its terminal says that something else works, and the hook that the question is closed can come before the holder's word.
#[test]
fn an_answer_to_a_question_never_sends_the_draft_off() {
    for hook_first in [false, true] {
        let mut it = Seat::new();
        it.types("draft");
        it.reads();
        it.question(true);
        it.prints("\x1b]7501;state=working:id=task\x07");
        it.types("\r");
        let said = it.desk.there.0.borrow_mut().holder.reads_all();
        if hook_first {
            it.question(false);
        }
        it.desk.holder(|_| said);
        it.program.asks = true;
        it.reads();
        assert_eq!((it.asks, it.line.as_str()), (false, "draft"));
        it.question(false);
        it.prints("\x1b]7501;state=idle:id=task\x07");
        it.turn_begins("a loop");
        it.turn_ends();
        it.gives("one").unwrap();
        it.later(RESTS);
        assert_eq!((it.line.as_str(), it.sent.len(), it.waits()), ("draft", 0, vec!["one".to_string()]), "{hook_first}");
    }
}

#[test]
fn an_older_store_without_a_line_does_not_mean_an_empty_terminal() {
    let mut it = Seat::new();
    let before = it.desk.there.0.borrow().store.clone();
    it.types("draft");
    it.reads();
    assert_eq!(it.line, "draft");
    it.desk.there.0.borrow_mut().copy = Some(before);
    it.desk.restart(Ends::PutBack);
    knows(&mut it.desk);
    it.desk.attaches();
    it.has_terminal();
    it.prints("\x1b[?2004h");
    it.turn_ends();
    it.gives("one").unwrap();
    it.later(RESTS);
    assert_eq!(it.line, "draft");
    assert!(it.sent.is_empty());
    assert_eq!(it.waits(), ["one"]);
}

#[test]
fn a_clock_correction_and_an_older_store_do_not_reuse_a_click() {
    let mut it = Seat::new();
    it.desk.there.0.borrow_mut().wall = 1_000_000;
    it.types("draft");
    it.reads();
    let before = it.desk.there.0.borrow().store.clone();
    it.gives("one").unwrap();
    let old = it.gives("two").unwrap();
    let revision = it.revision();
    {
        let mut world = it.desk.there.0.borrow_mut();
        world.copy = Some(before);
        world.wall -= 60_000;
    }
    it.desk.restart(Ends::PutBack);
    knows(&mut it.desk);
    it.desk.attaches();
    it.has_terminal();
    it.prints("\x1b[?2004h");
    it.turn_ends();
    let new = it.gives("three").unwrap();
    let late = it.desk.tries(|cx| composer::drop_all(cx, agent(1), revision));
    assert_eq!(code(&late), Some(ErrorCode::Stale));
    assert_ne!(old, new);
    assert_eq!(it.waits(), ["three"]);
}

#[test]
fn loss_with_an_unreadable_start_does_not_break_the_core() {
    let mut it = Seat::new();
    let id = it.gives("one").unwrap().1.get();
    let key = ("started".to_string(), "\"agt_1\"".to_string());
    let later = r#"{"new":1}"#;
    assert!(it.desk.there.0.borrow_mut().store.insert(key.clone(), later.into()).is_some());
    it.next_core(true, "\x1b[?2004h");
    let child = it.child;
    ends(&mut it.desk, child);
    assert_eq!(it.told(), [(id, How::Dropped)]);
    assert!(it.waits().is_empty());
    assert_eq!(it.desk.there.0.borrow().store[&key], later);
    let see = See { model: it.desk.model(), who: &Caller::UserHere {}, client: None };
    assert!(activity::bell(&see).next().is_some());
}

#[test]
fn each_automated_piece_has_its_attempt_on_the_drive_before_it_leaves() {
    let mut it = Seat::new();
    let id = it.gives("one").unwrap().1.get();
    it.desk.later(TICK);
    {
        let world = it.desk.there.0.borrow();
        assert_eq!(world.holder.unread(), 1);
        assert!(world.on_drive == world.store, "the paste left before its attempt was durable");
    }
    it.reads();
    it.desk.later(RESTS);
    {
        let world = it.desk.there.0.borrow();
        assert_eq!(world.holder.unread(), 1);
        assert!(world.on_drive == world.store, "Enter left before its attempt was durable");
    }
    it.reads();
    assert_eq!(it.sent, ["one"]);
    it.desk.restart(Ends::PowerCut);
    assert_eq!(it.told(), [(id, How::Unsure)]);
}
