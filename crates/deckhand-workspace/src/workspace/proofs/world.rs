//! A core for the tests here: this domain and those that it uses. In place of those above it somebody has the Changes tabs, knows of
//! conversations and has texts that aren't saved.

use std::cell::{Cell, RefCell};

use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::{Done, TabClose, TabReply},
        files::{ChangesCommit, ChangesDiscard, ChangesList, ChangesListReply, ChangesOpen, ChangesSelect, ChangesStage, ChangesUnstage},
    },
    error::Refusal,
    id::{SessionId, TabId},
    policy::Reach,
};

use super::{super as workspace, seen_at};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        command::commands,
        on,
        testing::{Cast, cast},
    },
    launch::Launches,
    model::{Domain, place::Place, rows::state},
    policy::{self, Policy},
    settings::Settings,
    terminal::Terminals,
    workspace::{AllAbove, Does, Finds, For, InCheckout, IsIn, Reading, Workspace},
};

static CAST: Cast = Cast { is_on: policy::testing::is_on, at_the_end: policy::testing::check_all, ..cast!(Settings, Policy, Terminals, Launches, Workspace, ChangesTabs; AllAbove::new(&[&Somebody])) };
deckhand_engine::desk!(CAST);

// ---- who knows something of folders

/// It reads one conversation, in this folder, and has a text in that one, if a test says so.
struct Somebody;
thread_local! {
    pub static READS: Cell<Option<&'static str>> = const { Cell::new(None) };
    pub static RUNNING: RefCell<Option<Place>> = const { RefCell::new(None) };
    pub static UNSAVED: RefCell<Option<Place>> = const { RefCell::new(None) };
}
impl workspace::Above for Somebody {
    fn reads_again(&self, cx: &mut Cx<'_>, reading: Reading) -> bool {
        let Some(folder) = READS.get() else { return false };
        workspace::seen_all(cx, reading, vec![seen_at(folder, 5)], Ok(())).unwrap();
        true
    }
    fn running_in(&self, _: &crate::model::Model, folder: &Place) -> bool {
        RUNNING.with_borrow(|path| path.as_ref().is_some_and(|path| folder.way_to(path).is_some()))
    }
    fn unsaved_in(&self, cx: &Cx<'_>, folder: &Place) -> Option<Warning> {
        let text = UNSAVED.with_borrow(Clone::clone)?;
        folder.way_to(&text).map(|_| Warning::new(&1, format!("{} has changes that aren't saved.", cx.see().named(&text))))
    }
}

// ---- who has the tabs

state! {
    /// What `viewer` has. Each is for the user, whoever asks: who may what there is shown with that one.
    pub struct ChangesTabs {
        of: Kept<TabId, InCheckout> = "changes_tabs",
    }
}
#[allow(dead_code, reason = "it tells nothing")]
pub enum News {}
impl Domain for ChangesTabs {
    commands! { ChangesOpen ChangesList ChangesSelect ChangesStage ChangesUnstage ChangesDiscard ChangesCommit TabClose DockCreate WorktreeRemove }
}
const THING: Target = Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false });
fn checkout_of(cx: &Cx<'_>, tab: TabId) -> InCheckout {
    cx.model[ChangesTabs].of.get(&tab).cloned().expect("a test opened it")
}
/// For a folder that somebody names, or else that of the session.
fn finds(cx: &Cx<'_>, path: Option<&deckhand_protocol::text::FileArg>, session: Option<SessionId>) -> Result<Finds, Refusal> {
    let folder = path.map(|path| cx.place(path, None)).unwrap_or_else(|| Ok(workspace::worked_in(cx.model, session.expect("one of the two")).expect("it is in a folder").clone()))?;
    workspace::bounds(cx.model, cx.caller, &folder, For::List).map(Finds)
}
impl Handle<ChangesTabs> for ChangesOpen {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(THING)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        cx.wait(on::work(finds(cx, self.path.as_ref(), self.session)?), Opens(self.session.expect("a test names it")))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opens(SessionId);
impl Step for Opens {
    type Came = IsIn;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<TabReply> {
        let IsIn { checkout, file } = came?;
        let open = cx.model[ChangesTabs].of.iter().find(|(_, it)| it.top == checkout.top).map(|(tab, _)| *tab);
        let tab = open.unwrap_or_else(|| cx.new_id());
        cx.model[ChangesTabs].of.insert(tab, checkout.clone());
        workspace::looks_at_changes(cx, &checkout, file);
        Ok(TabReply { tab, session: self.0 }.into())
    }
}
impl Handle<ChangesTabs> for ChangesList {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(THING)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangesListReply> {
        match self.tab {
            Some(tab) => workspace::list_changes(cx, checkout_of(cx, tab)),
            None => cx.wait(on::work(finds(cx, self.path.as_ref(), None)?), Lists),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Lists;
impl Step for Lists {
    type Came = IsIn;
    type Reply = ChangesListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<IsIn, Refusal>) -> Outcome<ChangesListReply> {
        workspace::list_changes(cx, came?.checkout)
    }
}
impl Handle<ChangesTabs> for ChangesDiscard {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        workspace::may_discard(cx, &checkout_of(cx, self.tab), &self.file, self.trash == Some(true)).map(|()| Target::ITSELF)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        workspace::discard_loses(cx, &checkout_of(cx, self.tab), &self.file)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        workspace::discard(cx, &checkout_of(cx, self.tab), &self.file)
    }
}
macro_rules! hands_on {
    ($($what:ident, $about:expr; |$cx:ident, $of:ident, $it:ident| $does:expr;)*) => {$(
        impl Handle<ChangesTabs> for $what {
            fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
                Ok($about)
            }
            fn run(self, $cx: &mut Cx<'_>) -> Outcome<Done> {
                let ($of, $it) = (&checkout_of($cx, self.tab), self);
                $does
            }
        }
    )*};
}
hands_on! {
    ChangesSelect, Target::ITSELF; |cx, of, it| workspace::select_change(cx, of, it.change);
    ChangesStage, Target::ITSELF; |cx, of, it| workspace::stage(cx, of, &it.file, it.hunk.as_ref(), Does::Stage);
    ChangesUnstage, Target::ITSELF; |cx, of, it| workspace::stage(cx, of, &it.file, it.hunk.as_ref(), Does::Unstage);
    ChangesCommit, Target::ITSELF; |cx, of, it| workspace::commit(cx, of, it.message.as_str());
    TabClose, THING; |cx, of, it| {
        cx.model[ChangesTabs].of.remove(&it.tab);
        workspace::closes_changes(cx, &of.top);
        Ok(Done {}.into())
    };
}

impl Handle<ChangesTabs> for deckhand_protocol::command::files::DockCreate {
    const PREFLIGHT: bool = true;
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(THING)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply> {
        workspace::make_dock(cx, self)
    }
}
impl Handle<ChangesTabs> for deckhand_protocol::command::desk::WorktreeRemove {
    const PREFLIGHT: bool = true;
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(THING)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let at = cx.place(&self.path, None)?;
        if self.unsaved.is_some() { workspace::clean_up(cx, &at) } else { workspace::remove_checkout(cx, &at) }
    }
}
