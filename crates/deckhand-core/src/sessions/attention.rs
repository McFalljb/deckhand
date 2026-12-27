//! What needs the user, and in which order. **`order` is that of *Next one that needs me* and of the Deck:** what waits for them or has asked
//! them something, what has failed, what has finished unseen, and last what works on beside a question. Of two alike the one that has been
//! so for longer goes first, and one of which nobody knows since when goes last. No visit moves anything, so whoever goes on and on comes to
//! each. (The left column has another order, on purpose: `sidebar`.)

use deckhand_protocol::{
    authority::{Is, Target},
    command::desk::{NeedingYouReply, SessionNextNeedingYou},
    error::Refusal,
    id::{SessionId, TabId},
    policy::Reach,
    text::Wall,
    view::{AttentionRow, AttentionView, Mark},
};

use super::{Change, Kind, Sessions, Side, Viewer, agents, change, mark, membership::Layout, shown, sidebar};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::Model,
    views::See,
};

/// How much a tab needs the user. The first one needs them most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Need {
    Answer,
    Failed,
    Unseen,
    /// It works, and beside that something is open that it asked.
    Asks,
    /// Nothing. It is among these only for the lists.
    Works,
}
impl Need {
    fn of(mark: Mark, asks: bool) -> Option<Self> {
        match mark {
            Mark::Waiting | Mark::Question => Some(Self::Answer),
            Mark::Error => Some(Self::Failed),
            Mark::Unseen => Some(Self::Unseen),
            Mark::Working if asks => Some(Self::Asks),
            Mark::Working => Some(Self::Works),
            Mark::Exited | Mark::Quiet => None,
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OneTab {
    pub tab: TabId,
    pub need: Option<Need>,
    /// `None`: nobody knows.
    pub since: Option<Wall>,
}
/// A session, as far as this goes by it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct One {
    pub session: SessionId,
    /// In their order.
    pub tabs: Vec<OneTab>,
    /// The tab that has the keyboard there.
    pub keyboard: Option<TabId>,
    /// It is on a machine that nobody reaches now: what it showed last is nothing that needs anybody.
    pub offline: bool,
    pub atlas: bool,
    /// A higher one was before the user later.
    pub visited: Option<usize>,
}
impl One {
    pub fn need(&self) -> Option<Need> {
        self.tabs.iter().filter_map(|tab| tab.need).min().filter(|_| !self.offline)
    }
    fn with(&self, need: Need) -> impl Iterator<Item = &OneTab> {
        self.tabs.iter().filter(move |tab| tab.need == Some(need))
    }
    /// Of the tabs that need so much, the one that has for longest.
    fn oldest(&self, need: Need) -> Option<&OneTab> {
        self.with(need).min_by_key(|tab| unknown_last(tab.since))
    }
    /// The one that its row in `list` is about, and that it stands there by. (What works is one group there, whether it asks something or not.)
    fn of_row(&self, need: Need) -> Option<&OneTab> {
        let asks = self.oldest(Need::Asks).filter(|_| need == Need::Works);
        self.oldest(need).into_iter().chain(asks).min_by_key(|tab| unknown_last(tab.since))
    }
}
fn unknown_last(since: Option<Wall>) -> (bool, Option<Wall>) {
    (since.is_none(), since)
}

/// Those that need the user, the first one first. (Of two that are alike the one that comes first in `all`: this machine's, then each
/// other's, as they were opened.)
pub(super) fn order(all: &[One]) -> Vec<(&One, Need)> {
    let mut found: Vec<_> = all.iter().filter_map(|it| Some((it, it.need().filter(|need| *need != Need::Works)?))).collect();
    found.sort_by_key(|(it, need)| (*need, unknown_last(it.oldest(*need).and_then(|tab| tab.since))));
    found
}
/// The next one from where somebody is, or the one before it, round and round. Where they are already comes only if it is the only one:
/// then it is the next tab there.
pub(super) fn next(all: &[One], here: Option<SessionId>, back: bool) -> Option<(SessionId, TabId)> {
    fn step(many: usize, at: Option<usize>, back: bool) -> usize {
        match (at, back) {
            (None, false) => 0,
            (None, true) => many - 1,
            (Some(at), false) => (at + 1) % many,
            (Some(at), true) => (at + many - 1) % many,
        }
    }
    let found = order(all);
    let (it, need) = found.get(step(found.len().max(1), found.iter().position(|(it, _)| Some(it.session) == here), back))?;
    let has_keyboard = |tab: &&OneTab| Some(tab.tab) == it.keyboard;
    let tab = if Some(it.session) == here {
        let mut tabs: Vec<_> = it.tabs.iter().filter(|tab| tab.need.is_some_and(|need| need != Need::Works)).collect();
        tabs.sort_by_key(|tab| tab.need);
        tabs[step(tabs.len(), tabs.iter().position(has_keyboard), back)]
    } else {
        // (of what only asks something the oldest, as v1)
        let first = if *need == Need::Asks { it.oldest(*need) } else { it.with(*need).find(has_keyboard).or_else(|| it.with(*need).next()) };
        first.expect("it needs somebody by one of its tabs")
    };
    Some((it.session, tab.tab))
}
/// All open sessions: those that need the user in that order, those that work, and then the others, the last visited first. Atlas is
/// there only while something in it needs them or works. `deck`: without those that nobody reaches now. Else they are there, as idle.
pub(super) fn list(all: &[One], deck: bool) -> Vec<(&One, Option<Need>)> {
    let need = |it: &One| it.need().map(|need| if need == Need::Asks { Need::Works } else { need });
    let mut rows: Vec<_> = all.iter().filter(|it| !(deck && it.offline || it.atlas && it.need().is_none())).map(|it| (it, need(it))).collect();
    rows.sort_by_key(|(it, need)| match need {
        Some(of) => (false, *need, unknown_last(it.of_row(*of).and_then(|tab| tab.since)), None),
        None => (true, None, (false, None), Some(std::cmp::Reverse(it.visited))),
    });
    rows
}

// ---- of this model

/// Every session that somebody is shown. Atlas's own conversation is none: its drawer says how that is.
pub(super) fn all(see: &See<'_>) -> Vec<One> {
    let sessions = &see.model[Sessions];
    let (viewer, at) = (Viewer::of(see), shown::at(see.model, Viewer::of(see)));
    let ids = sessions.sessions.iter().filter(|(id, _)| agents::may_see_session(see, **id) && !sidebar::is_only_a_folder(see.model, **id));
    let one = |(id, session): (&SessionId, &super::Session)| {
        // (its other pages stay there, too)
        let is_its_own = |tab: TabId| session.is_atlas() && sessions.tabs.get(&tab).is_some_and(|tab| tab.stays && tab.kind != Kind::Atlas);
        let tabs = sessions.layout(*id).ok()?.tabs.iter().map(|it| it.tab).filter(|tab| agents::may_see(see, *tab) && !is_its_own(*tab)).collect::<Vec<_>>();
        let tabs = tabs.into_iter().filter_map(|tab| tab_of(see.model, tab)).collect();
        Some(One { session: *id, tabs, keyboard: sessions.sight(*id, viewer).ok()?.in_front(), offline: false, atlas: session.is_atlas(), visited: at.visited(*id) })
    };
    ids.filter_map(one).collect()
}
fn tab_of(model: &Model, tab: TabId) -> Option<OneTab> {
    let dot = model[Sessions].dots.get(&tab)?;
    Some(OneTab { tab, need: Need::of(dot.mark, model[Sessions].asking.get(&tab).is_some()), since: dot.since })
}
/// What the Deck shows, whatever the left column leaves out.
pub fn attention(see: &See<'_>) -> Option<AttentionView> {
    let (all, sessions, at) = (all(see), &see.model[Sessions], shown::at(see.model, Viewer::of(see)));
    let row = |(it, need): (&One, Option<Need>)| {
        // (one that works may have the keyboard's tab at something else)
        let tab = need.and_then(|need| it.of_row(need));
        let (mark, unseen) = tab.map_or_else(|| mark::of_session(see, it.session), |tab| (sessions.dots.get(&tab.tab).expect("just seen").mark, sessions.unseen.get(&tab.tab).is_some()));
        let created = || sessions.session(it.session).ok()?.created;
        let at = tab.and_then(|tab| tab.since).or_else(|| at.used(it.session)).or_else(created).unwrap_or(Wall::at(0));
        AttentionRow { mark, unseen, title: see.line(&super::title(see.model, it.session)), at, ask: None, session: Some(it.session), tab: tab.map(|tab| tab.tab), job: None, service: None }
    };
    Some(AttentionView { rows: list(&all, true).into_iter().map(row).collect(), proposals: 0, mail: 0 })
}

impl Handle<Sessions> for SessionNextNeedingYou {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }))
    }
    /// (If nothing needs them, the answer is empty. An agent is refused one whose tab isn't in front there: `change`.)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NeedingYouReply> {
        let mut all = all(&cx.see());
        // (nobody but the user is led to Atlas)
        all.retain(|it| !it.atlas || cx.caller.is_user());
        let here = shown::at(cx.model, Viewer::of(&cx.see())).session;
        let Some((session, tab)) = next(&all, here, self.back == Some(true)) else { return Ok(NeedingYouReply { session: None, tab: None }.into()) };
        change(cx, session, Change::Show { tab, keys: true })?;
        let side = |layout: &Layout| layout.pane_of(tab).and_then(|pane| layout.side_of(pane));
        let side = side(&*cx.model[Sessions].layout(session)?);
        shown::goes_to(cx, session, side.or(Some(Side::Main)));
        Ok(NeedingYouReply { session: Some(session), tab: Some(tab) }.into())
    }
}
