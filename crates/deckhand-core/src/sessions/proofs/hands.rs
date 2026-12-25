//! What the user, a script and an agent can do with tabs and panes by their commands. The cases are v1's (`panes.cmd` and
//! `panes_room.cmd`), without its limit of eight panes.

use deckhand_protocol::{
    caller::Caller,
    command::{
        Command,
        desk::{NewShell, PaneClose, PaneContent, PaneEqualize, PaneFocus, PaneReply, PaneResize, PaneSplit, PaneStep, PaneZoom, TabClose, TabFocus, TabKeep, TabMove},
    },
    policy::{Level, Reach},
};

use super::*;
use crate::{
    engine::{
        testing::{for_agent, for_script, may},
        tokens::Token,
    },
    sessions::membership::as_it_stands,
};
use Heard::{Done, Refused};

/// The user at their window, and one session.
struct Hand {
    desk: Desk,
    window: Someone,
    session: SessionId,
}
impl Hand {
    /// Tab 1, which stays, and 2, which is shown. Beside them 3, 4, which is shown, and 5, and the keyboard is there.
    fn two() -> Self {
        let mut hand = Self::one([1, 2, 3, 4, 5]);
        hand.says(splits(None, Direction::Right, 3), Done, "across(500 [1 2 4 5*] @[3*])");
        let pane = hand.pane(3);
        hand.says(moves(4, pane, None), Done, "across(500 [1 2 5*] @[3 4*])");
        hand.says(moves(5, pane, None), Done, "across(500 [1 2*] @[3 4 5*])");
        hand.says(shows(4), Done, "across(500 [1 2*] @[3 4* 5])");
        hand
    }
    fn one(tabs: impl IntoIterator<Item = u64>) -> Self {
        let mut desk = Desk::new();
        let mut session = None;
        desk.does(|cx| session = Some(opens(cx, tabs)));
        let window = looks(&mut desk);
        Self { desk, window, session: session.unwrap() }
    }
    fn pane(&self, of: u64) -> PaneId {
        pane_of(&self.desk, of)
    }
    /// The split that this pane is one of the two in.
    fn split(&self, of: u64) -> SplitId {
        let panes = &self.window.views.views().panes.as_ref().unwrap().0[&self.session];
        let leaf = panes.main.nodes.iter().find_map(|node| if let PaneNode::Pane(leaf) = node { (leaf.pane == self.pane(of)).then_some(leaf) } else { None });
        leaf.unwrap().within.unwrap()
    }
    fn looks(&mut self) -> String {
        drawn(&mut self.desk, &mut self.window, self.session)
    }
    fn hears(&mut self, command: impl Into<Command>) -> Heard {
        self.desk.asks(&mut self.window, command);
        self.desk.answer(&mut self.window)
    }
    /// What the user does, what they are told, and how it looks then. A refusal changes nothing.
    #[track_caller]
    fn says(&mut self, command: impl Into<Command>, told: Heard, should: &str) {
        let command = command.into();
        let text = format!("{command:?}");
        let said = if let Refused(_) = &told {
            let Self { window, .. } = self;
            let window = &mut *window;
            writes_nothing(&mut self.desk, |desk| {
                desk.asks(window, command);
                desk.answer(window)
            })
        } else {
            self.hears(command)
        };
        assert_eq!((said, self.looks().as_str()), (told, should), "{text}");
    }
    /// How large all panes together are from now on: a letter is 8 by 16.
    fn has_room(&mut self, width: u32, height: u32) {
        let room = PaneRoom { width, height, cell_w: 8., cell_h: 16., around_w: 0., around_h: 0. };
        self.desk.does(|cx| _ = cx.model.sessions.room.insert((), room));
    }
    /// Somebody whose program runs in this tab: the agent, or a script.
    fn in_tab(&mut self, id: u64, token: Token) -> Someone {
        self.desk.program(Token { tab: Some(tab(id)), session: Some(self.session), ..token })
    }
    /// An agent that may do everything on this machine without a question.
    fn agent(&mut self, id: u64) -> Someone {
        self.desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
        self.in_tab(id, for_agent(1))
    }
    #[track_caller]
    fn by(&mut self, who: &mut Someone, command: impl Into<Command>, told: Heard, should: &str) {
        let command = command.into();
        let text = format!("{command:?}");
        self.desk.asks(who, command);
        assert_eq!((self.desk.answer(who), self.looks().as_str()), (told, should), "{text}");
    }
}
fn moves(id: u64, pane: PaneId, index: Option<u32>) -> TabMove {
    TabMove { tab: tab(id), pane, index }
}
fn splits(pane: Option<PaneId>, direction: Direction, with: u64) -> PaneSplit {
    PaneSplit { direction, content: PaneContent::Move(tab(with)), pane, focus: None }
}
fn shows(id: u64) -> TabFocus {
    TabFocus { tab: tab(id) }
}
fn closes(id: u64) -> TabClose {
    TabClose { tab: tab(id), comments: None, unsaved: None }
}
fn goes(step: PaneStep) -> PaneFocus {
    PaneFocus { pane: None, step: Some(step) }
}
fn to(pane: PaneId) -> PaneFocus {
    PaneFocus { pane: Some(pane), step: None }
}
fn joins(pane: PaneId) -> PaneClose {
    PaneClose { pane }
}
fn covers(pane: PaneId, zoom: Option<bool>) -> PaneZoom {
    PaneZoom { pane: Some(pane), zoom }
}
const NOT_THERE: Heard = Refused(ErrorCode::NotFound);
const NOT_NOW: Heard = Refused(ErrorCode::NotNow);
const USER_ONLY: Heard = Refused(ErrorCode::UserOnly);

#[test]
fn a_tab_is_split_off_to_any_side() {
    let mut hand = Hand::two();
    let (one, three) = (hand.pane(1), hand.pane(3));
    hand.desk.asks(&mut hand.window, splits(Some(three), Direction::Down, 3));
    let reply = hand.desk.reply::<PaneSplit>(&mut hand.window);
    assert_eq!(reply, PaneReply { pane: hand.pane(3), tab: Some(tab(3)) }, "it says which pane is new");
    assert_eq!(hand.looks(), "across(500 [1 2*] down(500 [4* 5] @[3*]))");
    // to the left and up the new one comes first, and without the keyboard it stays where it was
    hand.says(PaneSplit { focus: Some(false), ..splits(Some(one), Direction::Left, 2) }, Done, "across(500 across(500 [2*] [1*]) down(500 [4* 5] @[3*]))");
    let four = hand.pane(4);
    let now = "across(500 across(500 [2*] [1*]) down(500 down(500 @[5*] [4*]) [3*]))";
    hand.says(splits(Some(four), Direction::Up, 5), Done, now);
    hand.says(splits(Some(PaneId::here(99)), Direction::Right, 5), NOT_THERE, now);
    hand.says(splits(Some(one), Direction::Right, 99), NOT_THERE, now);
    hand.says(splits(Some(one), Direction::Right, 1), NOT_NOW, now);
    // The only tab of a pane splits another one. Its own pane goes.
    hand.says(splits(Some(one), Direction::Down, 5), Done, "across(500 across(500 [2*] down(500 [1*] @[5*])) down(500 [4*] [3*]))");
    // (more than v1's eight)
    let mut many = Hand::one(1..=12);
    let first = many.pane(1);
    (2..=12).for_each(|id| assert_eq!(many.hears(splits(Some(first), Direction::Right, id)), Done));
    assert_eq!(many.looks().matches('[').count(), 12);
    // S2 opens the shell. Until then it says so, and not that it's done.
    let now = many.looks();
    many.says(PaneSplit { direction: Direction::Right, content: PaneContent::Shell(NewShell { size: None }), pane: Some(first), focus: None }, Refused(ErrorCode::Unsupported), &now);
}

#[test]
fn a_pane_that_is_taken_apart_hands_all_to_the_one_beside_it() {
    let mut hand = Hand::two();
    let (one, three) = (hand.pane(1), hand.pane(3));
    hand.says(splits(None, Direction::Down, 5), Done, "across(500 [1 2*] down(500 [3 4*] @[5*]))");
    hand.says(to(one), Done, "across(500 @[1 2*] down(500 [3 4*] [5*]))");
    let five = hand.pane(5);
    hand.says(to(five), Done, "across(500 [1 2*] down(500 [3 4*] @[5*]))");
    // the one beside it has the keyboard then, and not the one that had it before
    hand.says(joins(five), Done, "across(500 [1 2*] @[3 4 5*])");
    hand.says(shows(3), Done, "across(500 [1 2*] @[3* 4 5])");
    hand.says(joins(three), Done, "@[1 2 3* 4 5]");
    hand.says(joins(one), NOT_NOW, "@[1 2 3* 4 5]");
    hand.says(joins(three), NOT_THERE, "@[1 2 3* 4 5]");
}

#[test]
fn a_closed_tab_leaves_its_pane_to_the_next_one() {
    let mut hand = Hand::two();
    // its next, and else the one before
    hand.says(closes(4), Done, "across(500 [1 2*] @[3 5*])");
    hand.says(closes(5), Done, "across(500 [1 2*] @[3*])");
    hand.says(shows(1), Done, "across(500 @[1* 2] [3*])");
    // one that isn't shown, and then a pane that hasn't the keyboard
    hand.says(closes(2), Done, "across(500 @[1*] [3*])");
    hand.says(closes(3), Done, "@[1*]");
    // One that stays goes only with its session.
    hand.says(closes(1), NOT_NOW, "@[1*]");

    // The last one of its pane: the keyboard goes to the pane that had it before, and not to the one beside it.
    let mut hand = Hand::two();
    let (one, two, three) = (hand.pane(1), hand.pane(2), hand.pane(3));
    hand.says(splits(Some(two), Direction::Down, 2), Done, "across(500 down(500 [1*] @[2*]) [3 4* 5])");
    let two = hand.pane(2);
    for pane in [one, three, two] {
        assert_eq!(hand.hears(to(pane)), Done);
    }
    hand.says(closes(2), Done, "across(500 [1*] @[3 4* 5])");
}

#[test]
fn a_tab_moves_among_the_others_and_to_another_pane() {
    let mut hand = Hand::two();
    let (one, three) = (hand.pane(1), hand.pane(3));
    // nothing comes before the one that stays, and the keyboard goes with the tab that has it
    hand.says(moves(4, one, Some(0)), Done, "across(500 @[1 4* 2] [3 5*])");
    // the one that stays is the first wherever it goes
    hand.says(moves(1, three, None), Done, "across(500 @[4* 2] [1* 3 5])");
    hand.says(moves(4, one, None), Done, "across(500 @[2 4*] [1* 3 5])");
    hand.says(moves(4, three, Some(1)), Done, "across(500 [2*] @[1 4* 3 5])");
    hand.says(moves(5, three, Some(2)), Done, "across(500 [2*] @[1 4 5* 3])");
    hand.says(moves(2, three, None), Done, "@[1 4 5 3 2*]");
    hand.says(moves(2, one, None), NOT_THERE, "@[1 4 5 3 2*]");
    hand.says(moves(99, three, None), NOT_THERE, "@[1 4 5 3 2*]");
}

#[test]
fn the_keyboard_goes_from_pane_to_pane() {
    let mut hand = Hand::two();
    let (one, three) = (hand.pane(1), hand.pane(3));
    hand.says(to(one), Done, "across(500 @[1 2*] [3 4* 5])");
    hand.says(PaneFocus { pane: Some(one), step: Some(PaneStep::Left) }, Refused(ErrorCode::BadArguments), "across(500 @[1 2*] [3 4* 5])");
    hand.says(to(PaneId::here(99)), NOT_THERE, "across(500 @[1 2*] [3 4* 5])");
    // (a script in the session means that one. What the user's window looks at, S4 says)
    let mut script = hand.in_tab(1, for_script());
    let (left, right) = ("across(500 @[1 2*] [3 4* 5])", "across(500 [1 2*] @[3 4* 5])");
    use PaneStep::*;
    for (step, told, should) in
        [(Left, NOT_NOW, left), (Up, NOT_NOW, left), (Right, Done, right), (Right, NOT_NOW, right), (Left, Done, left), (Next, Done, right), (Next, Done, left), (Previous, Done, right)]
    {
        hand.by(&mut script, goes(step), told, should);
    }
    hand.says(splits(Some(three), Direction::Down, 5), Done, "across(500 [1 2*] down(500 [3 4*] @[5*]))");
    hand.by(&mut script, goes(Up), Done, "across(500 [1 2*] down(500 @[3 4*] [5*]))");
    hand.by(&mut script, goes(Down), Done, "across(500 [1 2*] down(500 [3 4*] @[5*]))");
}

#[test]
fn a_line_between_two_is_moved_and_all_are_evened_out() {
    let mut hand = Hand::two();
    let (line, session) = (hand.split(1), Some(hand.session));
    let share = |split, per_mille| PaneResize { split, per_mille };
    hand.says(share(line, 700), Done, "across(700 [1 2*] @[3 4* 5])");
    hand.says(share(line, 999), Done, "across(950 [1 2*] @[3 4* 5])");
    for bad in [0, 1000, 1500] {
        hand.says(share(line, bad), Refused(ErrorCode::BadArguments), "across(950 [1 2*] @[3 4* 5])");
    }
    hand.says(share(SplitId::here(99), 500), NOT_THERE, "across(950 [1 2*] @[3 4* 5])");
    hand.says(splits(None, Direction::Right, 5), Done, "across(950 [1 2*] across(500 [3 4*] @[5*]))");
    hand.says(PaneEqualize { session }, Done, "across(333 [1 2*] across(500 [3 4*] @[5*]))");
    // (one below the other count as one)
    let one = hand.pane(1);
    hand.says(splits(Some(one), Direction::Down, 2), Done, "across(333 down(500 [1*] @[2*]) across(500 [3 4*] [5*]))");
    let line = hand.split(1);
    hand.says(share(line, 800), Done, "across(333 down(800 [1*] @[2*]) across(500 [3 4*] [5*]))");
    hand.says(PaneEqualize { session }, Done, "across(333 down(500 [1*] @[2*]) across(500 [3 4*] [5*]))");
    hand.says(PaneEqualize { session: Some(SessionId::here(99)) }, NOT_THERE, "across(333 down(500 [1*] @[2*]) across(500 [3 4*] [5*]))");
}

/// v1's cases with the centre's size. v2's client says it in points, so there is none for a screen with twice as many pixels.
#[test]
fn a_pane_is_split_only_if_both_have_room() {
    let mut hand = Hand::one([1, 2, 3]);
    let one = hand.pane(1);
    let (right, down) = (splits(Some(one), Direction::Right, 2), splits(Some(one), Direction::Down, 2));
    hand.says(moves(3, one, Some(1)), Done, "@[1 3* 2]");
    hand.has_room(480, 280);
    hand.says(right.clone(), NOT_NOW, "@[1 3* 2]");
    hand.says(down.clone(), NOT_NOW, "@[1 3* 2]");
    hand.has_room(480, 281);
    hand.says(down, Done, "down(500 [1 3*] @[2*])");
    hand.says(moves(2, one, None), Done, "@[1 3 2*]");
    hand.has_room(481, 280);
    hand.says(right.clone(), Done, "across(500 [1 3*] @[2*])");
    // Three beside each other need 722, and the one that is split has to have room for two.
    hand.has_room(1000, 600);
    let third = splits(Some(one), Direction::Right, 3);
    hand.says(third.clone(), Done, "across(500 across(500 [1*] @[3*]) [2*])");
    hand.says(moves(3, one, None), Done, "across(500 @[1 3*] [2*])");
    let line = hand.split(1);
    hand.says(PaneResize { split: line, per_mille: 300 }, Done, "across(300 @[1 3*] [2*])");
    hand.says(third.clone(), NOT_NOW, "across(300 @[1 3*] [2*])");
    // The room of a pane that goes with this counts: 2 is the only one of its pane.
    hand.has_room(481, 600);
    hand.says(splits(Some(one), Direction::Left, 2), Done, "across(500 @[2*] [1 3*])");
    hand.says(third, NOT_NOW, "across(500 @[2*] [1 3*])");

    // A share leaves each pane its least size, if there is room for that, and never less than a twentieth.
    let line = hand.split(1);
    for (width, asked, share) in [(1001, 100, 240), (1001, 950, 760), (1001, 500, 500), (300, 100, 100), (300, 10, 50), (0, 960, 950)] {
        hand.has_room(width, 600);
        hand.says(PaneResize { split: line, per_mille: asked }, Done, &format!("across({share} @[2*] [1 3*])"));
    }
    assert_eq!(size_of(hand.desk.model(), hand.pane(1)), Some((1, 37)));
    hand.has_room(1601, 640);
    hand.says(PaneResize { split: line, per_mille: 250 }, Done, "across(250 @[2*] [1 3*])");
    assert_eq!([1, 2].map(|id| size_of(hand.desk.model(), hand.pane(id)).unwrap()), [(150, 40), (50, 40)]);
}

#[test]
fn a_pane_covers_the_others_until_something_else_is_done() {
    let mut hand = Hand::two();
    let (one, three, session) = (hand.pane(1), hand.pane(3), hand.session);
    let seen = |hand: &Hand| hand.desk.model().sessions.visible(session, Side::Main);
    assert_eq!(seen(&hand), [tab(2), tab(4)]);
    // it isn't stored
    writes_nothing(&mut hand.desk, |desk| {
        desk.asks(&mut hand.window, covers(three, None));
        assert_eq!(desk.answer(&mut hand.window), Done);
    });
    assert_eq!((hand.looks().as_str(), seen(&hand)), ("across(500 [1 2*] @![3 4* 5])", vec![tab(4)]));
    hand.says(shows(5), Done, "across(500 [1 2*] @![3 4 5*])");
    hand.says(covers(three, Some(true)), Done, "across(500 [1 2*] @![3 4 5*])");
    // whatever shows another pane ends it
    hand.says(shows(1), Done, "across(500 @[1* 2] [3 4 5*])");
    hand.says(covers(three, None), Done, "across(500 [1* 2] @![3 4 5*])");
    hand.says(covers(three, None), Done, "across(500 [1* 2] @[3 4 5*])");
    hand.says(covers(one, Some(true)), Done, "across(500 @![1* 2] [3 4 5*])");
    hand.says(splits(Some(three), Direction::Down, 5), Done, "across(500 [1* 2] down(500 [3 4*] @[5*]))");
    hand.says(covers(one, Some(true)), Done, "across(500 @![1* 2] down(500 [3 4*] [5*]))");
    hand.desk.restart(Ends::Killed);
    hand.window = looks(&mut hand.desk);
    assert_eq!(hand.looks(), "across(500 @[1* 2] down(500 [3 4*] [5*]))", "all else is as it was");
    for id in [3, 5] {
        let pane = hand.pane(id);
        assert_eq!(hand.hears(joins(pane)), Done);
    }
    hand.says(covers(one, Some(true)), NOT_NOW, "@[1 2 5 3 4*]");
    hand.says(covers(one, Some(false)), Done, "@[1 2 5 3 4*]");
}

/// A session shows files in panes of their own. They come and go with the files.
#[test]
fn files_have_panes_of_their_own() {
    let mut hand = Hand::two();
    let session = hand.session;
    let opens = |desk: &mut Desk, id: u64, side, preview| {
        desk.does(|cx| change(cx, session, Change::New { tab: tab(id), row: a_tab(session.local.get()), to: To::Side(side), front: Front::Keys, stays: false, preview }).unwrap());
    };
    opens(&mut hand.desk, 6, Side::Files, true);
    opens(&mut hand.desk, 7, Side::Files, false);
    assert_eq!(hand.looks(), "across(500 [1 2*] @[3 4* 5]) / @[6 7*]");
    let preview = |hand: &Hand| hand.window.views.views().tabs.as_ref().unwrap().0[&tab(6)].preview;
    assert!(preview(&hand));
    hand.says(TabKeep { tab: tab(6) }, Done, "across(500 [1 2*] @[3 4* 5]) / @[6 7*]");
    assert!(!preview(&hand));
    // The one with the tab is split if nobody says which, and a shell never opens among files.
    hand.says(splits(None, Direction::Right, 6), Done, "across(500 [1 2*] @[3 4* 5]) / across(500 [7*] @[6*])");
    let (three, six) = (hand.pane(3), hand.pane(6));
    let shell = PaneSplit { direction: Direction::Down, content: PaneContent::Shell(NewShell { size: None }), pane: Some(six), focus: None };
    hand.says(shell, Refused(ErrorCode::WrongKind), "across(500 [1 2*] @[3 4* 5]) / across(500 [7*] @[6*])");
    // Each side has a pane that covers its others, and one that had the keyboard.
    hand.says(covers(six, Some(true)), Done, "across(500 [1 2*] @[3 4* 5]) / across(500 [7*] @![6*])");
    hand.says(covers(three, Some(true)), Done, "across(500 [1 2*] @![3 4* 5]) / across(500 [7*] @![6*])");
    // The user moves a tab from the one side to the other.
    hand.says(moves(6, three, None), Done, "across(500 [1 2*] @![3 4 5 6*]) / @[7*]");
    hand.says(closes(7), Done, "across(500 [1 2*] @![3 4 5 6*])");
}

/// It may arrange tabs, but the user keeps their place, their keyboard and what they see in front.
#[test]
fn an_agent_leaves_the_user_where_they_are() {
    let mut hand = Hand::two();
    let session = hand.session;
    let (one, three) = (hand.pane(1), hand.pane(3));
    let mut agent = hand.agent(1);
    let now = "across(500 [1 2*] @[3 4* 5])";
    hand.by(&mut agent, shows(5), USER_ONLY, now);
    hand.by(&mut agent, to(one), USER_ONLY, now);
    hand.by(&mut agent, goes(PaneStep::Next), USER_ONLY, now);
    hand.by(&mut agent, covers(one, Some(true)), USER_ONLY, now);
    hand.by(&mut agent, joins(one), USER_ONLY, now);
    // Beside them it can, also in a pane that it shares with nobody.
    hand.by(&mut agent, shows(1), Done, "across(500 [1* 2] @[3 4* 5])");
    hand.by(&mut agent, splits(Some(one), Direction::Down, 2), Done, "across(500 down(500 [1*] [2*]) @[3 4* 5])");
    hand.by(&mut agent, moves(2, three, Some(0)), Done, "across(500 [1*] @[2 3 4* 5])");
    // The tab that the user types into takes the keyboard with it.
    hand.by(&mut agent, moves(4, one, None), Done, "across(500 @[1 4*] [2 3 5*])");

    // What it opens is with it, behind what is shown there, wherever the user is.
    let opens = |desk: &mut Desk, agent: &Someone, id: u64, side| {
        let caller: &'static Caller = Box::leak(desk.caller(agent).unwrap().into());
        desk.does(|cx| {
            // (S2's commands come from the agent itself. Here the core opens it, so the test says whose it is)
            cx.caller = caller;
            let to = as_it_stands(cx.model.sessions.session(session).unwrap(), To::Side(side), Some(tab(1)));
            change(cx, session, Change::New { tab: tab(id), row: a_tab(session.local.get()), to, front: Front::Behind, stays: false, preview: false }).unwrap();
        });
    };
    hand.says(moves(1, three, None), Done, "across(500 @[4*] [1* 2 3 5])");
    opens(&mut hand.desk, &agent, 6, Side::Files);
    opens(&mut hand.desk, &agent, 7, Side::Files);
    assert_eq!(hand.looks(), "across(500 @[4*] [1* 2 3 5]) / @[6* 7]");
    opens(&mut hand.desk, &agent, 8, Side::Main);
    assert_eq!(hand.looks(), "across(500 @[4*] [1* 2 3 5 8]) / @[6* 7]");
    hand.says(closes(8), Done, "across(500 @[4*] [1* 2 3 5]) / @[6* 7]");
    // It never moves one from the one side to the other.
    let six = hand.pane(6);
    hand.by(&mut agent, moves(5, six, None), USER_ONLY, "across(500 @[4*] [1* 2 3 5]) / @[6* 7]");
    hand.by(&mut agent, moves(6, one, None), USER_ONLY, "across(500 @[4*] [1* 2 3 5]) / @[6* 7]");
    // A pane that covers the others goes on with that, whatever comes behind it.
    hand.says(covers(one, Some(true)), Done, "across(500 @![4*] [1* 2 3 5]) / @[6* 7]");
    hand.by(&mut agent, splits(Some(three), Direction::Down, 5), Done, "across(500 @![4*] down(500 [1* 2 3] [5*])) / @[6* 7]");
    // A script is the user's own, and does what they could.
    let mut script = hand.in_tab(1, for_script());
    hand.by(&mut script, shows(5), Done, "across(500 [4*] down(500 [1* 2 3] @[5*])) / @[6* 7]");
}

#[test]
fn only_the_user_arranges_atlas() {
    let mut hand = Hand::one([1]);
    let mut atlas = None;
    hand.desk.does(|cx| {
        let session = begin(cx, true);
        atlas = Some(session);
        for (id, stays) in [(11, true), (12, true), (13, false)] {
            // (a file, too: Atlas has one side)
            let to = To::Side(if id == 13 { Side::Files } else { Side::Main });
            change(cx, session, Change::New { tab: tab(id), row: a_tab(session.local.get()), to, front: Front::Shown, stays, preview: false }).unwrap();
        }
    });
    let mut agent = hand.agent(1);
    let mut script = hand.in_tab(1, for_script());
    let (own, home) = (hand.pane(1), hand.pane(11));
    hand.session = atlas.unwrap();
    assert_eq!(hand.looks(), "@[11 12 13*]");
    let pinned = |hand: &Hand, id| hand.window.views.views().tabs.as_ref().unwrap().0[&tab(id)].pinned;
    assert_eq!([1, 11, 12, 13].map(|id| pinned(&hand, id)), [false, true, true, false]);
    for who in [&mut agent, &mut script] {
        for command in [
            Command::from(splits(Some(home), Direction::Right, 13)),
            joins(home).into(),
            to(home).into(),
            moves(13, home, Some(0)).into(),
            shows(11).into(),
            PaneEqualize { session: atlas }.into(),
            covers(home, None).into(),
        ] {
            hand.by(who, command, USER_ONLY, "@[11 12 13*]");
        }
    }
    hand.says(splits(Some(home), Direction::Right, 13), Done, "across(500 [11 12*] @[13*])");
    hand.says(to(home), Done, "across(500 @[11 12*] [13*])");
    hand.says(moves(13, home, None), Done, "@[11 12 13*]");
    hand.says(closes(12), NOT_NOW, "@[11 12 13*]");
    // Nothing goes from one session into another one.
    hand.says(moves(1, home, None), NOT_THERE, "@[11 12 13*]");
    hand.says(moves(13, own, None), NOT_THERE, "@[11 12 13*]");
    hand.says(splits(Some(own), Direction::Right, 13), NOT_THERE, "@[11 12 13*]");
}

/// Whoever does the same once more writes nothing. And what does change something writes the row of its session, and no other.
#[test]
fn what_leaves_all_as_it_was_writes_nothing() {
    let mut hand = Hand::two();
    hand.says(splits(None, Direction::Down, 5), Done, "across(500 [1 2*] down(500 [3 4*] @[5*]))");
    let (one, three, five, line, session) = (hand.pane(1), hand.pane(3), hand.pane(5), hand.split(1), Some(hand.session));
    assert_eq!(hand.hears(covers(five, Some(true))), Done);
    let now = hand.looks();
    let all: [Command; 8] = [
        shows(5).into(),
        TabKeep { tab: tab(4) }.into(),
        to(five).into(),
        moves(4, three, Some(1)).into(),
        moves(5, five, None).into(),
        PaneResize { split: line, per_mille: 500 }.into(),
        PaneEqualize { session }.into(),
        covers(five, Some(true)).into(),
    ];
    for command in all {
        let text = format!("{command:?}");
        let said = writes_nothing(&mut hand.desk, |desk| {
            desk.asks(&mut hand.window, command);
            desk.hears(&mut hand.window).into_iter().map(Heard::of).collect::<Vec<_>>()
        });
        assert_eq!((said, hand.looks()), (vec![Done], now.clone()), "{text}");
    }

    let changes: [Command; 6] =
        [shows(3).into(), to(one).into(), moves(4, three, Some(0)).into(), PaneResize { split: line, per_mille: 400 }.into(), PaneEqualize { session }.into(), joins(five).into()];
    for command in changes {
        let text = format!("{command:?}");
        let (said, written) = writes(&mut hand.desk, |desk| {
            desk.asks(&mut hand.window, command);
            desk.answer(&mut hand.window)
        });
        assert_eq!((said, written), (Done, vec!["sessions"]), "{text}");
    }
}

#[test]
fn a_browser_focus_does_not_move_the_windows_keyboard() {
    let mut hand = Hand::two();
    let mut browser = hand.desk.browser();
    hand.desk.watch(&mut browser, &[ViewName::Panes, ViewName::Tabs]);
    hand.desk.asks(&mut browser, shows(1));
    assert_eq!(hand.desk.answer(&mut browser), Done);
    assert_eq!(
        drawn(&mut hand.desk, &mut browser, hand.session),
        "across(500 @[1* 2] [3 4* 5])"
    );
    assert_eq!(hand.looks(), "across(500 [1 2*] @[3 4* 5])");
}

#[test]
fn splitting_the_keyboard_tab_without_focus_leaves_the_keyboard_behind() {
    let mut hand = Hand::one([1, 2]);
    let one = hand.pane(1);
    hand.says(
        PaneSplit { focus: Some(false), ..splits(Some(one), Direction::Right, 2) },
        Done,
        "across(500 @[1*] [2*])",
    );
}

#[test]
fn an_agent_cannot_end_a_zoom_by_splitting_off_the_keyboard_tab() {
    let mut hand = Hand::two();
    let mut agent = hand.agent(1);
    let pane = hand.pane(4);
    let now = "across(500 [1 2*] @![3 4* 5])";
    hand.says(covers(pane, Some(true)), Done, now);
    hand.by(&mut agent, splits(Some(pane), Direction::Down, 4), USER_ONLY, now);
}

#[test]
fn an_agent_cannot_close_an_ordinary_tab_of_atlas() {
    let mut hand = Hand::one([1]);
    let mut agent = hand.agent(1);
    let mut atlas = None;
    hand.desk.does(|cx| {
        let session = begin(cx, true);
        atlas = Some(session);
        for id in [11, 12] {
            change(cx, session, Change::New {
                tab: tab(id),
                row: a_tab(session.local.get()),
                to: To::Side(Side::Main),
                front: Front::Keys,
                stays: id == 11,
                preview: false,
            }).unwrap();
        }
    });
    hand.session = atlas.unwrap();
    hand.by(&mut agent, closes(12), USER_ONLY, "@[11 12*]");
}

#[test]
fn a_change_cannot_borrow_another_sessions_identity() {
    let mut hand = Hand::one([1, 2]);
    let first = hand.session;
    let mut other = None;
    hand.desk.does(|cx| other = Some(opens(cx, [3, 4])));
    let other = other.unwrap();

    writes_nothing(&mut hand.desk, |desk| desk.does(|cx| {
        let new = Change::New {
            tab: tab(1),
            row: a_tab(other.local.get()),
            to: To::Side(Side::Main),
            front: Front::Behind,
            stays: false,
            preview: false,
        };
        assert!(change(cx, other, new).is_err());
        let close = Closes {
            tabs: vec![tab(1), tab(2)],
            session: Some(other),
            comments: None,
            after: cx.unit(),
        };
        assert!(change(cx, first, Change::Close(close)).is_err());
    }));
    assert_eq!(hand.looks(), "@[1 2*]");
    assert_eq!(hand.desk.model().sessions.tab(tab(1)).unwrap().session, first);
}

#[test]
fn putting_a_sole_tab_back_in_its_pane_writes_nothing() {
    let mut hand = Hand::two();
    let three = hand.pane(3);
    assert_eq!(hand.hears(splits(Some(three), Direction::Down, 5)), Done);
    let five = hand.pane(5);
    assert_eq!(hand.hears(splits(Some(three), Direction::Down, 3)), Done);
    let before = hand.looks();
    writes_nothing(&mut hand.desk, |desk| {
        desk.asks(&mut hand.window, moves(5, five, None));
        assert_eq!(desk.answer(&mut hand.window), Done);
    });
    assert_eq!(hand.looks(), before);
}

#[test]
fn an_agent_cannot_move_the_keyboard_out_of_a_zoom() {
    let mut hand = Hand::two();
    let (one, three) = (hand.pane(1), hand.pane(3));
    let mut agent = hand.agent(1);
    let now = "across(500 [1 2*] @![3 4* 5])";
    hand.says(covers(three, Some(true)), Done, now);
    hand.by(&mut agent, moves(4, one, None), USER_ONLY, now);
}

#[test]
fn joining_a_background_pane_does_not_promote_its_neighbour() {
    let mut hand = Hand::one([1, 2, 3, 4]);
    let one = hand.pane(1);
    hand.says(
        splits(Some(one), Direction::Right, 3),
        Done,
        "across(500 [1 2 4*] @[3*])",
    );
    let three = hand.pane(3);
    hand.says(
        splits(Some(one), Direction::Right, 2),
        Done,
        "across(500 across(500 [1 4*] @[2*]) [3*])",
    );
    hand.says(
        splits(Some(three), Direction::Right, 4),
        Done,
        "across(500 across(500 [1*] [2*]) across(500 [3*] @[4*]))",
    );
    let two = hand.pane(2);
    hand.says(
        joins(two),
        Done,
        "across(500 [1 2*] across(500 [3*] @[4*]))",
    );
    hand.says(closes(4), Done, "across(500 [1 2*] @[3*])");
}

#[test]
fn keeping_a_shell_is_not_keeping_an_editor() {
    let mut hand = Hand::one([1, 2]);
    hand.says(
        TabKeep { tab: tab(2) },
        Refused(ErrorCode::WrongKind),
        "@[1 2*]",
    );
}
