//! What a made-up agent's program is typed, and what whoever gave it a text is told.
//!
//! The program here reads what the made-up holder has for it as a real one would: a paste goes into its line, a key too, and Enter sends the
//! line off or answers its question. It says only what a real one says: hooks, OSC 7501, and whether it takes pastes.

mod orders;

use deckhand_protocol::{
    agent::{DialogClosedFact, DialogOpenedFact, Fact, TurnBeganFact, TurnEnd, TurnEndedFact},
    id::ClientId,
    number::{Count, Serial},
    view::{AgentTab, HeldWhy},
};

use super::*;
use crate::{
    harness::composer::{self, Give, HeldId, How, What},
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
    line: String,
    /// Each line that was sent off.
    sent: Vec<String>,
    asks: bool,
    /// The conversation's name.
    talk: u32,
}
impl Seat {
    /// It runs, and nobody has heard of it.
    fn silent(harness: &str) -> Self {
        let mut desk = desk();
        let child = runs(&mut desk, &Wish { harness: harness.parse().unwrap(), ..wish(1, Talk::New) });
        let mut it = Self { desk, child, read: 0, line: String::new(), sent: vec![], asks: false, talk: 1 };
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
        self.hook(false, vec![Fact::TurnBegan(TurnBeganFact { prompt: prompt.lines().next().map(Line::cleaned) })]);
    }
    fn turn_ends(&mut self) {
        self.hook(false, vec![Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None })]);
    }
    fn question(&mut self, opens: bool) {
        self.asks = opens;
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
        self.desk.holder(|holder| holder.reads_input(child, usize::MAX));
        let got = self.got();
        let mut rest = &got[self.read..];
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
        self.desk.restart(Ends::Killed);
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
    assert_eq!(code(&it.sends_first()), Some(ErrorCode::NotNow), "none waits");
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
    it.turn_begins("a draft, one");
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
    // The core ends while it is there without Enter: the next one doesn't send that off.
    it.next_core(true, "\x1b[?2004h");
    it.later(Duration::from_secs(30));
    assert_eq!((it.waits(), it.told(), it.sent.len()), (vec!["one?".into()], vec![(id, How::Unsure)], 0));
    assert_eq!(code(&it.sends_first()), Some(ErrorCode::NotNow), "nobody has said yet what it does");
    it.turn_ends();
    it.sends_first().unwrap();
    it.later(RESTS);
    assert_eq!(it.sent, ["onekoneone"], "whatever stands there goes along: that is what the user wanted");
    it.turn_begins("onekoneone");
    assert_eq!((it.waits(), it.told()), (vec![], vec![(id, How::Unsure), (id, How::Taken)]));
}
/// The core ends right behind Enter. What the holder has of it says whether the next one waits for its turn or for the user.
#[test]
fn after_a_crash_enter_was_typed_only_if_the_holder_has_it() {
    for arrives in [false, true] {
        let mut it = Seat::new();
        let id = it.gives("one").unwrap().1.get();
        it.later(TICK);
        it.desk.later(RESTS);
        assert_eq!(it.desk.there.0.borrow().holder.unread(), 1, "Enter is on its way");
        it.next_core(arrives, "\x1b[?2004h");
        it.later(TICK);
        assert_eq!(it.sent.len(), usize::from(arrives));
        // (this says nothing of a text that was never sent off)
        it.turn_ends();
        let expected = if arrives { (vec![], vec![(id, How::Taken)]) } else { (vec!["one?".to_string()], vec![(id, How::Unsure)]) };
        assert_eq!((it.waits(), it.told()), expected);
        it.later(Duration::from_secs(30));
        assert_eq!((it.got().matches("one").count(), it.sent.len()), (1, usize::from(arrives)), "nothing is typed again by itself");
    }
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
    it.turn_begins("d");
    it.turn_ends();
    it.reads();
    let id = it.gives_within("Here are my comments.", now).unwrap().1.get();
    // Before it is typed the agent begins something: it isn't, and that is said at once.
    it.turn_begins("a loop");
    it.desk.turn(crate::engine::io::Event::Deadline);
    assert_eq!((it.told(), it.waits()), (vec![(id, How::Dropped)], vec![]));
    it.turn_ends();
    it.gives_within("Here are my comments.", now).unwrap();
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
    assert_eq!((it.waits(), it.tab().held_why), (vec!["go on".into()], Some(HeldWhy::UserTyping)), "the user may be choosing there");
    it.types("opus\r");
    it.turn_begins("x");
    it.turn_ends();
    it.reads();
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
    for (table, key) in [("agent_lines", "\"agt_1\""), ("held_texts", "[\"agt_1\",1]")] {
        let mut it = Seat::new();
        it.gives("one").unwrap();
        it.gives("two").unwrap();
        it.later(TICK);
        let key = (table.to_string(), key.to_string());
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
/// A hook that began before Enter says nothing of what Enter sent.
#[test]
fn a_turn_that_began_before_enter_isnt_that_of_the_text() {
    let mut it = Seat::new();
    it.gives("one").unwrap();
    it.later(RESTS);
    let entered = it.desk.there.0.borrow().now * 1_000_000;
    it.hook_of(Some(entered - 1), false, vec![Fact::TurnBegan(TurnBeganFact { prompt: Some(line("a loop")) })]);
    assert_eq!(it.waits(), ["one"]);
    it.hook_of(Some(entered), false, vec![Fact::TurnBegan(TurnBeganFact { prompt: Some(line("one")) })]);
    assert_eq!((it.waits(), it.told().len()), (vec![], 1));
}
/// v1: `claude_wait_idle_conditions`, `claude_wait_idle_ends_and_refusals`.
#[test]
fn an_agent_is_idle_once_it_has_been_for_a_while_and_nothing_waits_for_it() {
    const WHILE: Duration = Duration::from_millis(300);
    let mut it = Seat::silent("scripted");
    let waits = |it: &mut Seat, held: Option<HeldId>, name: &str| {
        let name = probe::Notes(name.into());
        it.desk.tries(|cx| {
            let on = composer::until_idle(cx, agent(1), held, Duration::from_secs(3600))?;
            cx.begin(on, name)
        })
    };
    let end = |it: &Seat, name: &str| it.desk.model().probe.live(name).map(str::to_string);
    waits(&mut it, None, "a").unwrap();
    it.later(Duration::from_secs(2));
    assert_eq!((end(&it, "a"), it.may()), (None, Some(HeldWhy::Starting)));
    it.prints("\x1b[?2004h");
    it.begins_talk();
    it.later(WHILE - Duration::from_millis(1));
    assert_eq!(end(&it, "a"), None);
    // Anything in between, and it begins again.
    it.turn_begins("x");
    it.later(TICK);
    it.turn_ends();
    it.later(WHILE - Duration::from_millis(1));
    assert_eq!(end(&it, "a"), None);
    it.later(Duration::from_millis(1));
    assert_eq!(end(&it, "a").as_deref(), Some("ok"));

    waits(&mut it, None, "b").unwrap();
    type Does = fn(&mut Seat);
    let busy: [(&str, Does, Does); 5] = [
        ("its terminal says that it works", |it| it.prints("\x1b]7501;state=working\x07"), |it| it.prints("\x1b]7501;state=idle\x07")),
        (
            "it asks something",
            |it| it.question(true),
            |it| {
                it.question(false);
                it.turn_ends();
            },
        ),
        ("something above is for it", |it| it.desk.does(|cx| cx.model.probe.set("to come agt_1", "1")), |it| it.desk.does(|cx| cx.model.probe.unset("to come agt_1"))),
        (
            "the user types",
            |it| it.types("d"),
            |it| {
                it.types("\r");
                it.turn_begins("d");
                it.turn_ends();
                it.reads();
            },
        ),
        (
            "a text waits",
            |it| {
                it.prints("\x1b[?2004l");
                it.gives("one").unwrap();
            },
            |it| it.drops_all().unwrap(),
        ),
    ];
    for (why, begins, ends) in busy {
        begins(&mut it);
        it.later(Duration::from_secs(2));
        assert_eq!(end(&it, "b"), None, "{why}");
        ends(&mut it);
        it.later(Duration::from_millis(200));
        assert_eq!(end(&it, "b"), None, "{why}");
    }
    // (that it takes no paste now is no reason: nobody wants to type)
    it.later(WHILE);
    assert_eq!(end(&it, "b").as_deref(), Some("ok"));

    let held = it.gives("two").unwrap();
    waits(&mut it, Some(held), "c").unwrap();
    waits(&mut it, None, "d").unwrap();
    it.drops_all().unwrap();
    assert_eq!((end(&it, "c").as_deref(), end(&it, "d")), (Some("cancelled"), None), "whose answer it was about");
    let child = it.child;
    ends(&mut it.desk, child);
    it.later(TICK);
    assert_eq!(end(&it, "d").as_deref(), Some("gone"));
    assert_eq!(code(&waits(&mut it, None, "e")), Some(ErrorCode::Gone));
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
    it.turn_begins("next");
    it.turn_ends();
    it.reads();
    assert_eq!(it.may(), None);
}
