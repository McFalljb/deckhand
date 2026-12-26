//! What each rule lets pass, and what it doesn't: from facts alone. Each history is right, and one thing in it makes it wrong.

use std::panic::{AssertUnwindSafe, catch_unwind};

use deckhand_core::{model::rows::Change, probe::a_script};
use deckhand_protocol::{
    command::{
        Command, Replied,
        desk::{AnsweredRequest, ConfirmCancel, Done, NoAnswer, RequestCancel},
    },
    error::Refusal,
    id::StoreEpoch,
    message::{Finally, Pending, Request},
    view::ViewRev,
};
use serde_json::json;

use super::*;
use crate::lane::Does;

const HOUR: u64 = CLIENT_WAIT.as_millis() as u64;
const RUN: u64 = 7;
const ANSWERS: u64 = ANSWERS_KEPT_MAX as u64;

/// A judge who is told what a test makes up. All requests are of one client, and it is 0 o'clock unless a test says otherwise.
struct Told {
    judge: Judge,
    epoch: u64,
    now: u64,
    serial: u64,
}
fn id(n: usize, epoch: u64) -> RequestId {
    RequestId { epoch: StoreEpoch(epoch), client: RUN, seq: (n as u64 + 1).into() }
}
fn count(n: u64) -> Count {
    Count::new(n).unwrap()
}
fn text(what: &impl serde::Serialize) -> String {
    serde_json::to_string(what).unwrap()
}
fn row(key: &str) -> Change {
    Change { table: "probe", key: text(&key), row: Some(text(&"1")) }
}
fn mark(up_to: u64) -> Change {
    Change { table: "let_go", key: RUN.to_string(), row: Some(json!({ "up_to": up_to }).to_string()) }
}
fn epoch(epoch: u64) -> Change {
    Change { table: "store", key: "null".into(), row: Some(json!({ "epoch": StoreEpoch(epoch), "run": "1", "machine": "0000000000000001" }).to_string()) }
}
fn no(code: ErrorCode) -> Final {
    Refusal::new(code, "No.").into()
}
fn done() -> Final {
    Final::ok::<ConfirmCancel>(&Done {})
}
fn acts() -> Vec<Does> {
    vec![Does::acts(Leaves::Job("a".into())), Does::row("probe", &"k", json!("1"))]
}
fn writes() -> Vec<Does> {
    vec![Does::row("probe", &"k", json!("1"))]
}
fn looks() -> Vec<Does> {
    vec![Does::looks(Leaves::Job("l".into())), Does::row("probe", &"k", json!("1"))]
}

impl Told {
    fn new() -> Self {
        let rows = [epoch(1)].into_iter().map(|it| ((it.table.into(), it.key), it.row.unwrap())).collect();
        let mut judge = Judge::new(rows);
        judge.comes(RUN, count(0), None, &[]);
        Self { judge, epoch: 1, now: 0, serial: 0 }
    }
    fn asks(&mut self, does: Vec<Does>) -> usize {
        self.says(a_script("as `does` says"), does, None)
    }
    fn says(&mut self, command: impl Into<Command>, does: Vec<Does>, about: Option<About>) -> usize {
        let Request { id, command } = Request { id: id(self.judge.book.len(), self.epoch), command: command.into() };
        let n = self.judge.asks(Asked::new(id, WINDOW, command, does, about));
        self.judge.is_sent(n, self.now, &[]);
        n
    }
    fn record(&self, n: usize, end: serde_json::Value) -> Change {
        let row = json!({ "by": { "kind": "user_here" }, "command": self.judge.book[n].command.name(), "end": end });
        Change { table: "requests", key: text(&self.judge.book[n].id), row: Some(row.to_string()) }
    }
    fn runs(&self, n: usize) -> Change {
        self.record(n, json!("Running"))
    }
    fn over(&self, n: usize, end: &Final) -> Change {
        self.record(n, json!({ "Over": end }))
    }
    fn gone(&self, n: usize) -> Change {
        Change { row: None, ..self.runs(n) }
    }
    fn stores(&mut self, changes: impl IntoIterator<Item = Change>) {
        self.judge.commits(self.now, changes.into_iter().collect(), true);
    }
    fn fails(&mut self, changes: impl IntoIterator<Item = Change>) {
        self.judge.commits(self.now, changes.into_iter().collect(), false);
    }
    fn hears(&mut self, n: usize, result: Said) {
        self.serial += 1;
        let (id, serial) = (self.judge.book[n].id, count(self.serial));
        self.judge.said(&CoreMessage::Result(ResultMessage { id, serial, needs: ViewRev { epoch: 1.into(), rev: count(1) }, result }));
    }
    fn hears_the_end(&mut self, n: usize, answer: Final) {
        self.hears(n, Said::Final(Finally { answer }));
    }
    fn finishes(&mut self, n: usize, answer: Final) {
        self.serial += 1;
        self.judge.said(&CoreMessage::Finished(Finished { id: self.judge.book[n].id, serial: count(self.serial), needs: ViewRev { epoch: 1.into(), rev: count(1) }, answer }));
    }
    fn leaves(&mut self, what: &str) {
        let (at, effect) = (At::Client(self.now), if what == "l" { Effect::Looks } else { Effect::Acts });
        let left = Left { what: Leaves::Job(what.into()), at, when: self.now, effect, is_on_drive: true, of: None };
        assert!(self.judge.left(&left), "nobody wants {what}");
    }
    fn comes_back_with(&mut self, what: &str) {
        assert!(self.judge.came(At::Client(self.now), self.now, true, |_| true).is_some(), "{what} is nobody's");
    }
    /// It asks what became of the nth, and is told this.
    fn is_told_of(&mut self, n: usize, outcome: RequestOutcomeReply) {
        let asks = self.says(RequestOutcome { request: self.judge.book[n].id }, Does::nothing("it only asks"), Some(About::Became(n)));
        self.hears_the_end(asks, Final::ok::<RequestOutcome>(&outcome));
    }
    fn ends(&mut self, how: Ends) {
        let rows = self.judge.stored.rows.clone();
        self.judge.core_ends(how, rows, self.now, [RUN]);
        self.serial = 0;
    }
    /// One row, stored with its end, and said.
    fn wrote(&mut self) -> usize {
        let n = self.asks(writes());
        self.stores([row("k"), self.over(n, &done())]);
        self.hears_the_end(n, done());
        n
    }
}
type History = fn(&mut Told);

/// The rule that the second one breaks. The first breaks none.
fn holds(rule: &str, right: History, wrong: History) {
    right(&mut Told::new());
    let broke = catch_unwind(AssertUnwindSafe(|| wrong(&mut Told::new()))).expect_err(rule);
    let breach = broke.downcast::<Breach>().unwrap_or_else(|_| panic!("something else than a rule broke, for {rule}"));
    assert_eq!(breach.rule, rule, "{}", breach.why);
}
fn never_ran() -> RequestOutcomeReply {
    RequestOutcomeReply::NotRun(NoAnswer {})
}
fn was_done() -> RequestOutcomeReply {
    RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(Replied::TerminalSendText(Done {})) })
}
fn unknown() -> RequestOutcomeReply {
    RequestOutcomeReply::Unknown(NoAnswer {})
}

#[test]
fn rule_1_a_record_that_runs() {
    let rule = "what is stored as running lives, is wanted, and does something";
    let acts_next: History = |t| {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
    };
    holds(rule, acts_next, |t| {
        let n = t.asks(looks());
        t.stores([t.runs(n)]);
    });
    // Or something of it is in the commit.
    fn writes_first(t: &mut Told, key: &str) {
        let n = t.asks([writes(), looks()].concat());
        t.stores([row(key), t.runs(n)]);
    }
    holds(rule, |t| writes_first(t, "k"), |t| writes_first(t, "i"));
    holds(rule, acts_next, |t| {
        let n = t.wrote();
        t.stores([t.runs(n)]);
    });
    holds(rule, acts_next, |t| {
        let n = t.asks(acts());
        t.judge.book[n].is_unwanted(false);
        t.stores([t.runs(n)]);
    });
}
#[test]
fn rule_2_a_record_gets_its_end() {
    let wrote: History = |t| _ = t.wrote();
    holds("what is said to be done is done", wrote, |t| {
        let n = t.asks(writes());
        t.stores([t.over(n, &done())]);
    });
    let is_cancelled: History = |t| {
        let n = t.asks(acts());
        t.judge.book[n].reaches(ErrorCode::Cancelled);
        t.stores([t.over(n, &no(ErrorCode::Cancelled))]);
    };
    holds("a refusal has a reason", is_cancelled, |t| {
        let n = t.asks(acts());
        t.stores([t.over(n, &no(ErrorCode::Cancelled))]);
    });
    holds("whoever is refused had nothing done", is_cancelled, |t| {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.judge.book[n].reaches(ErrorCode::Timeout);
        t.stores([t.over(n, &no(ErrorCode::Timeout))]);
    });
    // What a full disk didn't take comes later, just as it was said.
    let one_end = "a record gets one end, and that is what is said";
    fn is_declined_on_a_full_disk(t: &mut Told) -> usize {
        let n = t.asks(acts());
        t.judge.book[n].reaches(ErrorCode::Declined);
        t.fails([t.over(n, &no(ErrorCode::Declined))]);
        t.hears_the_end(n, no(ErrorCode::Declined));
        n
    }
    let is_owed: History = |t| {
        let n = is_declined_on_a_full_disk(t);
        t.stores([t.over(n, &no(ErrorCode::Declined))]);
    };
    holds(one_end, is_owed, |t| {
        let n = is_declined_on_a_full_disk(t);
        t.stores([t.over(n, &no(ErrorCode::Cancelled))]);
    });
    // Of what an earlier core left running, nobody knows.
    fn is_killed(t: &mut Told) -> usize {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.ends(Ends::Killed);
        n
    }
    let is_unknown: History = |t| {
        let n = is_killed(t);
        t.stores([t.over(n, &no(ErrorCode::Interrupted))]);
    };
    holds(one_end, is_unknown, |t| {
        let n = is_killed(t);
        t.stores([t.over(n, &no(ErrorCode::Timeout))]);
    });
    holds("a record is of what was asked", wrote, |t| {
        let n = t.asks(writes());
        let mut record = t.over(n, &done());
        record.row = record.row.map(|row| row.replace("terminal.send_text", "request.cancel"));
        t.stores([row("k"), record]);
    });
}
#[test]
fn rule_3_a_record_goes() {
    let rule = "a record stays until its client has the end, or an hour is over, or it is one of too many";
    let has_it: History = |t| {
        let n = t.wrote();
        t.judge.has(RUN, count(1));
        t.stores([t.gone(n), mark(1)]);
    };
    holds(rule, has_it, |t| {
        let n = t.wrote();
        t.stores([t.gone(n), mark(1)]);
    });
    // They have the `result`, and the end came after that.
    fn is_finished(t: &mut Told, has: u64) {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.hears(n, Said::Pending(Pending {}));
        t.comes_back_with("a");
        t.stores([row("k"), t.over(n, &done())]);
        t.finishes(n, done());
        t.judge.has(RUN, count(has));
        t.stores([t.gone(n), mark(1)]);
    }
    holds(rule, |t| is_finished(t, 2), |t| is_finished(t, 1));
    // What another core counted says nothing here.
    fn has_that_of_another_core(t: &mut Told, is_known: bool) {
        let n = t.wrote();
        t.ends(Ends::Killed);
        if is_known {
            t.judge.comes(RUN, count(1), None, &[]);
            t.judge.is_sent(n, t.now, &[]);
            t.hears_the_end(n, done());
        }
        t.judge.has(RUN, count(1));
        t.stores([t.gone(n), mark(1)]);
    }
    holds(rule, |t| has_that_of_another_core(t, true), |t| has_that_of_another_core(t, false));
    fn is_away_for(t: &mut Told, long: u64) {
        let n = t.wrote();
        t.judge.goes(RUN, 0, false);
        t.now = long;
        t.stores([t.gone(n), mark(1)]);
    }
    holds(rule, |t| is_away_for(t, HOUR), |t| is_away_for(t, HOUR - 1));
    fn has_so_many(t: &mut Told, many: u64) {
        let n = t.wrote();
        (1..many).for_each(|_| _ = t.hears_of_nothing());
        t.stores([t.gone(n), mark(1)]);
    }
    holds(rule, |t| has_so_many(t, ANSWERS + 1), |t| has_so_many(t, ANSWERS));
    // On a full disk it was let go of in time. That can be stored whenever there is room.
    fn is_back_after(t: &mut Told, long: u64) {
        let n = t.wrote();
        t.judge.goes(RUN, 0, false);
        t.now = long;
        if long >= HOUR {
            t.fails([t.gone(n), mark(1)]);
        }
        let again = (long < HOUR).then_some(Again { after: count(0), up_to: count(1) });
        t.judge.comes(RUN, count(0), again, &[count(1)][..usize::from(long < HOUR)]);
        t.stores([t.gone(n), mark(1)]);
    }
    holds(rule, |t| is_back_after(t, HOUR), |t| is_back_after(t, HOUR - 1));
}
/// A question of whoever was away for an hour is written down and let go of at once: on a full disk only its mark says so. By the
/// next commit its client is back.
#[test]
fn what_was_let_go_of_on_a_full_disk_goes_whenever_there_is_room() {
    fn is_back(t: &mut Told, failed: Change) {
        let n = t.asks(acts());
        t.judge.goes(RUN, 0, false);
        t.now = HOUR;
        t.fails([failed]);
        t.judge.comes(RUN, count(0), None, &[]);
        t.stores([t.gone(n), mark(1)]);
    }
    holds("a record stays until its client has the end, or an hour is over, or it is one of too many", |t| is_back(t, mark(1)), |t| is_back(t, row("i")));
}
/// Its first end was a refusal that was stored nowhere, and its client has that. It did something the second time.
#[test]
fn an_answer_to_the_time_before_doesnt_let_a_record_go() {
    fn is_sent_again(t: &mut Told, has: u64) {
        let n = t.asks(acts());
        t.judge.book[n].reaches(ErrorCode::DiskFull);
        t.hears_the_end(n, no(ErrorCode::DiskFull));
        t.judge.is_sent(n, 0, &[]);
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.comes_back_with("a");
        t.stores([row("k"), t.over(n, &done())]);
        if has > 1 {
            t.hears_the_end(n, done());
        }
        t.judge.has(RUN, count(has));
        t.stores([t.gone(n), mark(1)]);
    }
    holds("a record stays until its client has the end, or an hour is over, or it is one of too many", |t| is_sent_again(t, 2), |t| is_sent_again(t, 1));
}
impl Told {
    /// It asked what became of something that never came.
    fn hears_of_nothing(&mut self) -> usize {
        let n = self.says(RequestOutcome { request: id(99_999, 1) }, Does::nothing("it only asks"), None);
        self.hears_the_end(n, Final::ok::<RequestOutcome>(&never_ran()));
        n
    }
}
#[test]
fn rule_4_a_mark_moves() {
    let rule = "a mark is the highest of those that went";
    /// It has both ends. The first goes, or both.
    fn two(t: &mut Told, goes: usize, up_to: Option<u64>) {
        let first = t.wrote();
        let second = t.asks(vec![Does::row("probe", &"i", json!("1"))]);
        t.stores([row("i"), t.over(second, &done())]);
        t.hears_the_end(second, done());
        t.judge.has(RUN, count(2));
        let gone: Vec<_> = [first, second][..goes].iter().map(|n| t.gone(*n)).chain(up_to.map(mark)).collect();
        t.stores(gone);
    }
    holds(rule, |t| two(t, 1, Some(1)), |t| two(t, 1, Some(2)));
    holds(rule, |t| two(t, 2, Some(2)), |t| two(t, 2, Some(1)));
    holds(rule, |t| two(t, 2, Some(2)), |t| two(t, 2, None));
    holds(rule, |t| two(t, 0, None), |t| two(t, 0, Some(1)));
    // A question of whoever was away for an hour is written down and let go of at once.
    fn a_question(t: &mut Told, long: u64) {
        t.asks(acts());
        t.judge.goes(RUN, 0, false);
        t.now = long;
        t.stores([mark(1)]);
    }
    holds(rule, |t| a_question(t, HOUR), |t| a_question(t, HOUR - 1));
    // A mark goes only with a new epoch.
    fn no_mark(t: &mut Told, how: Ends, new: Option<u64>) {
        two(t, 2, Some(2));
        t.ends(how);
        let gone = Change { row: None, ..mark(2) };
        t.stores([gone].into_iter().chain(new.map(epoch)));
    }
    holds(rule, |t| no_mark(t, Ends::PutBack, Some(2)), |t| no_mark(t, Ends::Killed, None));
}
#[test]
fn rule_5_the_epoch() {
    let rule = "the epoch is new if the store may lack something, and only then";
    let same: History = |t| {
        t.ends(Ends::Killed);
        t.stores([epoch(1)]);
    };
    holds(rule, same, |t| {
        t.ends(Ends::Killed);
        t.stores([epoch(2)]);
    });
    let new: History = |t| {
        t.ends(Ends::PowerCut);
        // (nothing was stored, so the next one can't rely on it either)
        t.fails([epoch(2)]);
        t.ends(Ends::Killed);
        t.stores([epoch(3)]);
        t.stores([row("k")]);
    };
    holds(rule, new, |t| {
        t.ends(Ends::PowerCut);
        t.stores([epoch(1)]);
    });
    holds(rule, new, |t| {
        t.ends(Ends::PowerCut);
        t.fails([epoch(2)]);
        t.ends(Ends::Killed);
        t.stores([row("k")]);
    });
}
#[test]
fn rule_6_a_row_of_a_request() {
    holds(
        "a row is stored with what became of its request",
        |t| _ = t.wrote(),
        |t| {
            t.asks(writes());
            t.stores([row("k")]);
        },
    );
    let is_known: History = |t| {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.comes_back_with("a");
        t.stores([row("k")]);
    };
    holds("one thing is done after the other", is_known, |t| {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.stores([row("k")]);
    });
}
#[test]
fn rule_7_after_each_commit() {
    fn is_killed(t: &mut Told, says_so: bool) {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.ends(Ends::Killed);
        t.stores(says_so.then(|| t.over(n, &no(ErrorCode::Interrupted))).into_iter().chain([row("i")]));
    }
    holds("whatever is said to run lives", |t| is_killed(t, true), |t| is_killed(t, false));
    fn has_room_again(t: &mut Told, stores: bool) {
        let n = t.asks(acts());
        t.judge.book[n].reaches(ErrorCode::Declined);
        let over = t.over(n, &no(ErrorCode::Declined));
        t.fails([over.clone()]);
        t.hears_the_end(n, no(ErrorCode::Declined));
        t.stores(stores.then_some(over).into_iter().chain([row("i")]));
    }
    holds("an end that was said while nothing could be stored is stored after that", |t| has_room_again(t, true), |t| has_room_again(t, false));
}

// ---- what is said, and what leaves
#[test]
fn what_is_said_of_a_request_is_what_is_known_of_it() {
    let rule = "what is said of a request is what is known of it";
    fn after(t: &mut Told, has: bool, said: RequestOutcomeReply) {
        let n = t.wrote();
        if has {
            t.judge.has(RUN, count(1));
            t.stores([t.gone(n), mark(1)]);
        }
        t.is_told_of(n, said);
    }
    holds(rule, |t| after(t, false, was_done()), |t| after(t, false, unknown()));
    holds(rule, |t| after(t, false, was_done()), |t| after(t, false, never_ran()));
    holds(rule, |t| after(t, true, unknown()), |t| after(t, true, never_ran()));
    holds(rule, |t| after(t, true, unknown()), |t| after(t, true, was_done()));
    // The whole refusal, and of which command.
    fn is_refused(t: &mut Told, command: &str, why: &str) {
        let n = t.asks(acts());
        t.judge.book[n].reaches(ErrorCode::Declined);
        t.stores([t.over(n, &no(ErrorCode::Declined))]);
        t.hears_the_end(n, no(ErrorCode::Declined));
        let said = json!({ "state": "refused", "command": command, "refusal": { "code": "declined", "message": why } });
        t.is_told_of(n, serde_json::from_value(said).unwrap());
    }
    holds(rule, |t| is_refused(t, "terminal.send_text", "No."), |t| is_refused(t, "request.cancel", "No."));
    holds(rule, |t| is_refused(t, "terminal.send_text", "No."), |t| is_refused(t, "terminal.send_text", "It isn't wanted."));
    // The power went, and the store lost all of it. What left the core was done all the same.
    fn acted(t: &mut Told, said: RequestOutcomeReply) {
        let n = t.asks(acts());
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.judge.core_ends(Ends::PowerCut, [(("store".into(), "null".into()), epoch(1).row.unwrap())].into(), 0, [RUN]);
        t.judge.comes(RUN, count(0), None, &[]);
        t.epoch = 2;
        t.serial = 0;
        t.stores([epoch(2)]);
        t.is_told_of(n, said);
    }
    holds(rule, |t| acted(t, unknown()), |t| acted(t, never_ran()));
}
/// It was undone, or this core owes it: only the core knows.
#[test]
fn on_a_full_disk_two_words_are_right() {
    let rule = "what is said of a request is what is known of it";
    fn is_let_go(t: &mut Told, said: RequestOutcomeReply) {
        let n = t.wrote();
        t.judge.has(RUN, count(1));
        t.fails([t.gone(n), mark(1)]);
        t.is_told_of(n, said);
    }
    holds(rule, |t| is_let_go(t, was_done()), |t| is_let_go(t, never_ran()));
    holds(rule, |t| is_let_go(t, unknown()), |t| is_let_go(t, never_ran()));
    // But it is in its new epoch from the start.
    fn is_new(t: &mut Told, of_the_new_one: bool, said: RequestOutcomeReply) {
        t.ends(Ends::PutBack);
        t.judge.comes(RUN, count(0), None, &[]);
        t.fails([epoch(2)]);
        t.epoch = if of_the_new_one { 2 } else { 1 };
        let n = t.judge.asks(Asked::new(id(500, t.epoch), WINDOW, a_script("x"), writes(), None));
        t.epoch = 2;
        t.is_told_of(n, said);
    }
    holds(rule, |t| is_new(t, true, never_ran()), |t| is_new(t, true, unknown()));
    holds(rule, |t| is_new(t, false, unknown()), |t| is_new(t, false, never_ran()));
}
/// The commit that failed was two in one: what this core owes since before, which it goes by, and a request that was to begin and
/// didn't. If its client has let go of a later one meanwhile, nobody can tell this one from those that went.
#[test]
fn what_was_undone_on_a_full_disk_is_behind_what_was_let_go_of() {
    fn is_undone(t: &mut Told, is_behind: bool) {
        let n = t.asks(acts());
        let later = t.wrote();
        t.judge.has(RUN, count(1));
        t.judge.goes(RUN, 0, false);
        let mut owed = vec![];
        if is_behind {
            owed = vec![t.gone(later), mark(2)];
            t.fails(owed.clone());
        }
        t.fails(owed.into_iter().chain([t.runs(n)]));
        t.is_told_of(n, unknown());
    }
    holds("what is said of a request is what is known of it", |t| is_undone(t, true), |t| is_undone(t, false));
}
/// The same of one that was to be done in that commit, and was refused for it. If it is sent again, nobody can tell. But that isn't
/// said of the first time, nor of an end that was said and is owed.
#[test]
fn what_was_to_be_done_on_a_full_disk_is_behind_what_was_let_go_of() {
    fn is_undone(t: &mut Told, is_behind: bool, said: ErrorCode, again: ErrorCode) {
        let n = t.asks(writes());
        t.judge.book[n].reaches(ErrorCode::DiskFull);
        let later = t.wrote();
        t.judge.has(RUN, count(1));
        let owed = if is_behind { vec![t.gone(later), mark(2)] } else { vec![] };
        t.fails(owed.clone());
        t.fails(owed.into_iter().chain([row("k"), t.over(n, &done())]));
        t.hears_the_end(n, no(said));
        t.judge.is_sent(n, 0, &[]);
        t.judge.book[n].reaches(ErrorCode::DiskFull);
        t.hears_the_end(n, no(again));
    }
    use ErrorCode::{DiskFull, Interrupted};
    let rule = "whoever hears that nobody knows had something begun";
    holds(rule, |t| is_undone(t, true, DiskFull, Interrupted), |t| is_undone(t, false, DiskFull, Interrupted));
    holds(rule, |t| is_undone(t, true, DiskFull, Interrupted), |t| is_undone(t, true, Interrupted, Interrupted));
    fn is_owed(t: &mut Told, again: ErrorCode) {
        let n = t.asks(writes());
        let later = t.wrote();
        t.judge.has(RUN, count(1));
        t.judge.book[n].reaches(ErrorCode::Declined);
        t.fails([t.gone(later), mark(2), t.over(n, &no(ErrorCode::Declined))]);
        t.hears_the_end(n, no(ErrorCode::Declined));
        t.judge.is_sent(n, 0, &[]);
        t.hears_the_end(n, no(again));
    }
    holds("what is said of its end is what is known of it", |t| is_owed(t, ErrorCode::Declined), |t| is_owed(t, Interrupted));
}
/// What a request began beside itself has a time of its own: that it was in time says nothing of what the request waits for.
#[test]
fn only_what_is_waited_for_is_too_late() {
    const LONG: u64 = CALL_WAIT.as_millis() as u64;
    fn is_late(t: &mut Told, beside_comes: u64, comes: bool) {
        let n = t.asks(vec![Does::acts(Leaves::Job("g".into())).beside(), Does::acts(Leaves::Job("a".into()))]);
        t.stores([t.runs(n)]);
        t.leaves("a");
        t.now = 1;
        t.leaves("g");
        if beside_comes < LONG {
            t.judge.came(At::Client(1), beside_comes, true, |_| true);
        }
        t.judge.waits(LONG);
        t.now = LONG;
        if beside_comes >= LONG {
            t.judge.came(At::Client(1), beside_comes, true, |_| true);
        }
        if comes {
            t.judge.came(At::Client(0), LONG, true, |_| true);
        }
        t.stores([t.over(n, &no(ErrorCode::Interrupted))]);
    }
    let rule = "nobody knows only if something came between";
    holds(rule, |t| is_late(t, LONG / 2, false), |t| is_late(t, LONG / 2, true));
    holds(rule, |t| is_late(t, LONG, false), |t| is_late(t, LONG, true));
}
/// Its client was away when it ended, on a full disk. Somebody else hears of it, and then there is room.
#[test]
fn what_somebody_heard_of_an_end_is_stored_later() {
    fn is_declined(t: &mut Told, stored: ErrorCode) {
        let n = t.asks(acts());
        t.judge.goes(RUN, 0, false);
        t.judge.book[n].reaches(ErrorCode::Declined);
        t.judge.book[n].reaches(ErrorCode::Cancelled);
        t.fails([t.over(n, &no(ErrorCode::Declined))]);
        let said = json!({ "state": "refused", "command": "terminal.send_text", "refusal": { "code": "declined", "message": "No." } });
        t.is_told_of(n, serde_json::from_value(said).unwrap());
        t.stores([t.over(n, &no(stored))]);
    }
    holds("a record gets one end, and that is what is said", |t| is_declined(t, ErrorCode::Declined), |t| is_declined(t, ErrorCode::Cancelled));
}
#[test]
fn an_end_is_stored_before_it_is_said() {
    fn is_cancelled(t: &mut Told, is_stored: bool) {
        let n = t.asks(acts());
        let cancels = t.says(RequestCancel { request: t.judge.book[n].id }, Does::nothing("it is about another"), Some(About::Unwants(n, ErrorCode::Cancelled)));
        if is_stored {
            t.stores([t.over(cancels, &done()), t.over(n, &no(ErrorCode::Cancelled))]);
        }
        t.hears_the_end(cancels, done());
    }
    holds("what did something is stored before its end is said", |t| is_cancelled(t, true), |t| is_cancelled(t, false));
    fn is_over(t: &mut Told, second: Final) {
        let n = t.wrote();
        t.judge.is_sent(n, 0, &[]);
        t.hears_the_end(n, second);
    }
    holds("what is said of its end is what is known of it", |t| is_over(t, done()), |t| is_over(t, no(ErrorCode::Interrupted)));
}
#[test]
fn what_acts_leaves_once_and_only_when_it_is_known() {
    fn acted(t: &mut Told, is_stored: bool, times: u64) {
        let n = t.asks(acts());
        if is_stored {
            t.stores([t.runs(n)]);
        }
        for time in 0..times {
            t.now = time;
            t.leaves("a");
        }
    }
    holds("whatever acts leaves once", |t| acted(t, true, 1), |t| acted(t, true, 2));
    holds("the store knows that it runs before anything of it acts", |t| acted(t, true, 1), |t| acted(t, false, 1));
}
/// One of two that are out at once was too late, and the other one is in time: the request can still be refused for the first.
#[test]
fn what_is_in_time_says_nothing_of_what_is_out_beside_it() {
    fn both_are_out(t: &mut Told) -> usize {
        let n = t.asks(vec![Does::acts(Leaves::Job("g".into())).beside(), Does::acts(Leaves::Job("a".into()))]);
        t.stores([t.runs(n)]);
        t.leaves("g");
        t.now = 1;
        t.leaves("a");
        n
    }
    let is_late: History = |t| {
        let n = both_are_out(t);
        t.judge.waits(1 + CALL_WAIT.as_millis() as u64);
        t.judge.came(At::Client(0), 2 + CALL_WAIT.as_millis() as u64, true, |_| true);
        t.stores([t.over(n, &no(ErrorCode::Interrupted))]);
    };
    holds("nobody knows only if something came between", is_late, |t| {
        let n = both_are_out(t);
        t.judge.came(At::Client(0), 2, true, |_| true);
        t.stores([t.over(n, &no(ErrorCode::Interrupted))]);
    });
}
/// What a request begins beside itself can leave when it is over. By then it counts as done.
#[test]
fn what_is_begun_beside_a_request_is_done_by_it() {
    fn began(t: &mut Told, end: ErrorCode, leaves: u64) {
        let n = t.asks(vec![Does::acts(Leaves::Job("g".into())).beside(), Does::looks(Leaves::Job("l".into()))]);
        t.stores([t.runs(n)]);
        t.judge.book[n].reaches(ErrorCode::QueueFull);
        t.stores([t.over(n, &no(end))]);
        for time in 0..leaves {
            t.now = time;
            t.leaves("g");
        }
    }
    holds("whoever is refused had nothing done", |t| began(t, ErrorCode::Interrupted, 1), |t| began(t, ErrorCode::QueueFull, 1));
    holds("whatever acts leaves once", |t| began(t, ErrorCode::Interrupted, 1), |t| began(t, ErrorCode::Interrupted, 2));
}
#[test]
fn a_welcome_says_what_comes_again() {
    let rule = "a welcome says which answers come again, and they do";
    fn welcomes(t: &mut Told, has: u64, after: u64, up_to: u64, came: std::ops::RangeInclusive<u64>) {
        (0..up_to.min(ANSWERS + 1)).for_each(|_| _ = t.hears_of_nothing());
        t.judge.has(RUN, count(has));
        t.judge.goes(RUN, 0, false);
        let came: Vec<_> = came.map(count).collect();
        t.judge.comes(RUN, count(has), Some(Again { after: count(after), up_to: count(up_to) }), &came);
    }
    holds(rule, |t| welcomes(t, 1, 1, 3, 2..=3), |t| welcomes(t, 1, 1, 3, 2..=2));
    holds(rule, |t| welcomes(t, 1, 1, 3, 2..=3), |t| welcomes(t, 1, 2, 3, 3..=3));
    holds(rule, |t| welcomes(t, 0, 1, ANSWERS + 1, 2..=ANSWERS + 1), |t| welcomes(t, 0, 2, ANSWERS + 1, 3..=ANSWERS + 1));
    fn finds(t: &mut Told, is_known: bool) {
        t.hears_of_nothing();
        t.judge.goes(RUN, 0, false);
        let again = is_known.then_some(Again { after: count(0), up_to: count(1) });
        t.judge.comes(RUN, count(0), again, &[count(1)][..usize::from(is_known)]);
    }
    holds("whoever comes back within the hour finds all that is theirs", |t| finds(t, true), |t| finds(t, false));
}

/// What it began beside itself is out, and nobody waits for that: so it says nothing of whether there was time.
#[test]
fn an_outstanding_beside_job_is_not_a_timeout_of_the_foreground() {
    fn foreground_came(t: &mut Told) -> usize {
        let n = t.asks(vec![Does::acts(Leaves::Job("g".into())).beside(), Does::acts(Leaves::Job("a".into()))]);
        t.stores([t.runs(n)]);
        t.leaves("g");
        t.now = 1;
        t.leaves("a");
        t.now += CALL_WAIT.as_millis() as u64;
        t.judge.waits(t.now);
        assert_eq!(t.judge.came(At::Client(1), t.now, true, |_| true), Some(n));
        n
    }

    holds(
        "nobody knows only if something came between",
        |t| {
            let n = foreground_came(t);
            t.stores([t.over(n, &done())]);
        },
        |t| {
            let n = foreground_came(t);
            t.stores([t.over(n, &no(ErrorCode::Interrupted))]);
        },
    );
}
