//! When an account is asked how much is used: one after the other, and only while somebody can see it.
//!
//! | What | When |
//! |---|---|
//! | the limits of an account, by itself | while a window of this machine shows them: every five minutes |
//! | the same after a turn, of a harness that has no status line | half a minute later, and never twice within a minute |
//! | the same while a tab's status line says them | once that is five minutes old |
//! | what Pi used | once as soon as there is a window, since without anything to show nobody opens the page. Then every half a minute while it is shown |
//! | all of it, by hand | now, whatever is shown |
//!
//! **A source that the user switched off is never asked,** and what still comes from it counts for nothing.

use std::{sync::Arc, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::Done,
    error::{ErrorCode, Refusal},
    text::Wall,
    view::UsageState,
};

use super::{
    Account, AllRead, Shows, SignIn, Usage,
    limits::{Answer, Known},
    pi::{Came, Chats, Scan},
    problem, reader, sources,
    sums::Sums,
};
use crate::{
    engine::{Cx, Now, Outcome, Step, Unasked, on},
    model::{
        Model,
        place::{Place, Words},
    },
};

const EVERY: Duration = Duration::from_secs(5 * 60);
const AFTER_A_TURN: Duration = Duration::from_secs(30);
const APART: Duration = Duration::from_secs(60);
const PI_EVERY: Duration = Duration::from_secs(30);

/// How it stands with reading one account.
#[derive(Debug, Clone, PartialEq)]
pub struct Tries {
    pub next: Moment,
    pub last: Option<Moment>,
    /// Somebody wants it now.
    pub is_wanted: bool,
    /// Why the last one failed.
    pub problem: Option<Words>,
}
impl Tries {
    /// What was read before this core counts, with its age.
    pub fn new(known: Option<&Known>, now: Now) -> Self {
        let read = known.filter(|it| !matches!(it.is, UsageState::NotRead(_))).map(|it| it.read);
        Self { next: read.map_or(now.mono, |at| aged(at, now)), last: None, is_wanted: false, problem: None }
    }
    pub fn turn_ended(&mut self, now: Moment) {
        let soon = now.after(AFTER_A_TURN);
        self.next = self.next.min(self.last.map_or(soon, |last| soon.max(last.after(APART))));
    }
}
/// The one that is asked now.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub of: SignIn,
    pub began: Wall,
    /// The account was replaced, or the source switched off: whatever it answers is of somebody else, or not wanted.
    pub is_void: bool,
}
/// When what was said then is too old, as this core counts. (Somebody can have set the clock.)
fn aged(read: Wall, now: Now) -> Moment {
    let left = (read.ms() + EVERY.as_millis() as i64 - now.wall.ms()).clamp(0, EVERY.as_millis() as i64);
    now.mono.after(Duration::from_millis(left as u64))
}

/// What Pi used, and when somebody looks next.
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    /// Where its chats are. Without an account there are none.
    pub folders: Vec<Place>,
    pub is_wanted: bool,
    /// `None`: a worker is at it.
    next: Option<Moment>,
    /// Somebody has looked, or is about to: the first look needs no page that shows it.
    has_begun: bool,
    /// What the worker looks through isn't what is so now.
    pub is_void: bool,
    pub read: Option<Wall>,
    pub sums: Arc<Sums>,
    chats: Arc<Chats>,
    pub problem: Option<Words>,
}
impl Local {
    pub fn new(now: Moment) -> Self {
        let (folders, sums, chats) = (vec![], Arc::default(), Arc::default());
        Self { folders, is_wanted: false, next: Some(now), has_begun: false, is_void: false, read: None, sums, chats, problem: None }
    }
    /// What was read is of somewhere else.
    pub fn is_at(&mut self, folders: Vec<Place>) {
        if self.folders != folders {
            let is_void = self.is_read();
            *self = Self { folders, is_void, next: self.next, ..Self::new(Moment(0)) };
        }
    }
    pub fn is_read(&self) -> bool {
        self.next.is_none()
    }
}

fn is_seen(its: &Usage, by: impl Fn(&Shows) -> bool) -> bool {
    its.windows.iter().any(|(_, window)| by(window))
}
/// When this account may be asked. `None`: not by itself.
fn at(model: &Model, now: Now, account: &Account) -> Option<Moment> {
    let its = &model[Usage];
    if !can_be_read(model, account) {
        return None;
    }
    let tries = its.tries.get(&account.of).expect("each account has them");
    if tries.is_wanted {
        return Some(now.mono);
    }
    let live = its.known.get(&account.of).filter(|it| it.is_live).map(|it| aged(it.read, now));
    is_seen(its, |window| window.usage).then(|| live.map_or(tries.next, |live| tries.next.max(live)))
}
pub fn can_be_read(model: &Model, account: &Account) -> bool {
    sources(model, &account.of.harness).background && reader(model, &account.of.harness).is_some() && !super::is_unread(&model[Usage], &account.of)
}
fn pi_at(its: &Usage, now: Now) -> Option<Moment> {
    let local = its.local.get(&()).filter(|it| !it.folders.is_empty())?;
    let next = local.next?;
    if local.is_wanted || !local.has_begun && is_seen(its, |window| window.is_visible) {
        return Some(now.mono);
    }
    is_seen(its, |window| window.usage).then_some(next)
}
pub fn next(model: &Model, now: Now) -> Option<Moment> {
    let its = &model[Usage];
    let accounts = its.accounts.get(&()).into_iter().flat_map(|all| all.iter()).filter(|_| its.reading.is_empty());
    // (a limit that begins anew is reached no more, also while nobody looks)
    let reset = |until: Wall| now.mono.after(Duration::from_millis((until.ms() - now.wall.ms()).max(0) as u64));
    let resets = its.known.iter().filter_map(|(_, known)| known.reached).map(reset);
    accounts.filter_map(|account| at(model, now, account)).chain(resets).chain(pi_at(its, now)).min()
}
pub fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    super::expire_reached(&mut cx.model[Usage], now.wall);
    let accounts = cx.model[Usage].accounts.get(&()).cloned().unwrap_or_default();
    for account in accounts.iter() {
        if cx.model[Usage].reading.is_empty() && at(cx.model, now, account).is_some_and(|at| at <= now.mono) {
            begins(cx, account);
        }
    }
    if pi_at(&cx.model[Usage], now).is_some_and(|at| at <= now.mono) {
        looks(cx, None);
    }
    is_through(cx);
}
fn begins(cx: &mut Cx<'_>, account: &Account) {
    let now = cx.now();
    let tries = cx.model[Usage].tries.change(&account.of).expect("each account has them");
    (tries.is_wanted, tries.last, tries.next) = (false, Some(now.mono), now.mono.after(EVERY));
    let reader = reader(cx.model, &account.of.harness).expect("it can be read");
    let began = reader.asks(cx, account).and_then(|on| cx.begin(on, Asked { of: account.of.clone() }));
    let its = &mut cx.model[Usage];
    match began {
        Ok(()) => drop(its.reading.insert((), Reading { of: account.of.clone(), began: now.wall, is_void: false })),
        Err(why) => its.tries.change(&account.of).expect("it was there").problem = Some(problem(&why)),
    }
}
/// Whether all that somebody wanted by hand is done.
pub fn has_all(model: &Model) -> bool {
    let its = &model[Usage];
    let local = its.local.get(&()).is_some_and(|it| it.is_wanted || it.is_read());
    its.reading.is_empty() && !local && its.tries.iter().all(|(_, it)| !it.is_wanted)
}
pub(super) fn is_through(cx: &mut Cx<'_>) {
    if has_all(cx.model) {
        cx.end_of::<AllRead>(&"usage", &Ok(AllRead));
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Asked {
    of: SignIn,
}
impl Step for Asked {
    type Came = Answer;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Answer, Refusal>) -> Outcome<Done> {
        let reading = cx.model[Usage].reading.remove(&()).expect("only this one is read");
        assert_eq!(reading.of, self.of, "one after the other");
        if !reading.is_void {
            super::answered(cx, &reading, came);
        }
        is_through(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Asked {}

// ---- Pi's chats

/// The next step of this look, or the first of a new one.
fn looks(cx: &mut Cx<'_>, goes_on: Option<Box<Scan>>) {
    let now = cx.now();
    let local = cx.model[Usage].local.change(&()).expect("the accounts are known");
    let scan = goes_on.unwrap_or_else(|| {
        (local.is_wanted, local.has_begun, local.is_void) = (false, true, false);
        Scan::of(local.folders.clone(), local.chats.clone(), now.wall)
    });
    local.next = None;
    if let Err(why) = cx.begin(on::work(scan), Looked) {
        rests(cx, Some(why));
    }
}
fn rests(cx: &mut Cx<'_>, why: Option<Refusal>) {
    let next = cx.now().mono.after(PI_EVERY);
    let local = cx.model[Usage].local.change(&()).expect("the accounts are known");
    (local.next, local.problem) = (Some(next), why.map(|why| problem(&why)));
}
#[derive(Debug, Clone, PartialEq)]
struct Looked;
impl Step for Looked {
    type Came = Came;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<Done> {
        let now = cx.now();
        let local = cx.model[Usage].local.change(&()).expect("the accounts are known");
        match came {
            _ if local.is_void => looks(cx, None),
            Ok(Came::Goes(scan)) => looks(cx, Some(scan)),
            Ok(Came::Through { chats, sums }) => {
                (local.chats, local.sums, local.read) = (Arc::new(chats), Arc::new(sums), Some(now.wall));
                rests(cx, None);
            }
            Err(why) => rests(cx, Some(why)),
        }
        is_through(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Looked {}

pub fn nobody_reads() -> Refusal {
    Refusal::new(ErrorCode::NotNow, "There is nothing to read now: no account is known that can be asked, or its background check is off.")
}
