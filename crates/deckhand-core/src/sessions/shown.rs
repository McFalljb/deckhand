//! Where each client is: the session that it shows, the page beside that, and where Back leads. **Each has its own.** The window's is
//! stored. That of a browser, or of somebody at another machine, begins as the window's is when they come, and goes with their client.
//!
//! `goes_to` brings a session before whoever does something, and `settle` works out what is seen by that. Nothing here waits for a disk,
//! git or a scan: all of it is a change of the model.
//!
//! **Seen is a tab that somebody has in front of them:** a client that is in front shows its session, one of its panes there shows the tab,
//! with the keyboard or without, and no other pane and no page covers it.

use std::{borrow::Cow, collections::BTreeSet};

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::desk::{Done, LeftTab, SessionFocus, SessionShowNone, ViewLeftTab},
    error::{ErrorCode, Refusal},
    id::{ClientId, SessionId, TabId},
    message::{Happened, SessionFocused},
    text::Wall,
    view::DeskView,
};
use serde::{Deserialize, Serialize};

use super::{Sessions, Side, Viewer, agents, arranged, mark, membership::not_now, panes, start};
use crate::{
    activity::{self, InFront},
    engine::{Cx, Handle, LinkId, Outcome, links},
    harness,
    model::{self, Model},
    settings,
    views::See,
    workspace,
};

/// Where somebody is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct At {
    /// Without one it is the Deck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    back: Option<Back>,
    #[serde(default = "sessions_page")]
    page: LeftTab,
    /// Which sessions they were in, and when: the last one comes last.
    #[serde(default)]
    visits: Vec<(SessionId, Wall)>,
}
/// Where Back leads from Atlas and from the Deck: a session, and whether its files were in front.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Back {
    session: SessionId,
    #[serde(default)]
    files: bool,
}
fn sessions_page() -> LeftTab {
    LeftTab::Sessions
}
impl Default for At {
    fn default() -> Self {
        Self { session: None, back: None, page: sessions_page(), visits: vec![] }
    }
}
impl At {
    /// A higher one was there later.
    pub(super) fn visited(&self, session: SessionId) -> Option<usize> {
        self.visits.iter().position(|(it, _)| *it == session)
    }
    pub(super) fn used(&self, session: SessionId) -> Option<Wall> {
        self.visits.iter().find(|(it, _)| *it == session).map(|(_, at)| *at)
    }
    fn visits(&mut self, session: SessionId, now: Wall) {
        if self.visits.last().is_none_or(|(last, _)| *last != session) {
            self.visits.retain(|(it, _)| *it != session);
            self.visits.push((session, now));
        }
    }
    fn here(&self) -> Option<Back> {
        self.session.map(|session| Back { session, files: self.page == LeftTab::Files })
    }
    fn goes_back(&mut self) {
        let back = self.back.take();
        self.session = back.map(|back| back.session);
        self.page = if back.is_some_and(|back| back.files) { LeftTab::Files } else { sessions_page() };
    }
}
/// These pages take the room of the session, too.
fn covers_all(page: LeftTab) -> bool {
    matches!(page, LeftTab::Docks | LeftTab::Inventory | LeftTab::AllJobs | LeftTab::Plugins | LeftTab::Services)
}

pub(super) fn at(model: &Model, viewer: Viewer) -> Cow<'_, At> {
    let sessions = &model[Sessions];
    let own = if let Viewer::Client(client) = viewer { sessions.places.get(&client) } else { None };
    own.or_else(|| sessions.window_place.get(&())).map_or_else(|| Cow::Owned(At::default()), Cow::Borrowed)
}
fn is_at(cx: &mut Cx<'_>, viewer: Viewer, now: At) {
    let sessions = &mut cx.model[Sessions];
    match viewer {
        Viewer::Client(client) if sessions.places.get(&client) != Some(&now) => _ = sessions.places.insert(client, now),
        Viewer::Window if sessions.window_place.get(&()) != Some(&now) => _ = sessions.window_place.insert((), now),
        _ => {}
    }
}
/// They find something when they come back: they were elsewhere than the window, or saw something else there. (A new one begins as the window is.)
pub(super) fn keeps_for(sessions: &Sessions, client: ClientId) -> bool {
    let own = sessions.places.get(&client);
    let differs = |session| sessions.sights.get(&(session, client)).is_some_and(|own| sessions.sight(session, Viewer::Window).as_ref() != Ok(own));
    own.is_some_and(|own| *own != sessions.window_place.get(&()).cloned().unwrap_or_default()) || sessions.sessions.iter().any(|(session, _)| differs(*session))
}
fn is_atlas(model: &Model, session: SessionId) -> bool {
    model[Sessions].session(session).is_ok_and(|session| session.is_atlas())
}
/// The session that Atlas has, if there is one.
pub(super) fn atlas(model: &Model) -> Option<SessionId> {
    model[Sessions].sessions.iter().find(|(_, session)| session.is_atlas()).map(|(id, _)| *id)
}

/// Whoever does this has that session before them from now on. `side`: the one that they meant, if they named something there.
///
/// **Only the user's own hand takes them away from Atlas, or from a page that covers all.** Whatever else would is behind it: Back leads
/// there then.
pub(super) fn goes_to(cx: &mut Cx<'_>, session: SessionId, side: Option<Side>) {
    let (viewer, by_user, now) = (Viewer::of(&cx.see()), cx.caller.is_user(), cx.now().wall);
    let was = at(cx.model, viewer).into_owned();
    let (to_atlas, from_atlas) = (is_atlas(cx.model, session), was.session.is_some_and(|it| is_atlas(cx.model, it)));
    let mut new = was.clone();
    new.visits(session, now);
    if from_atlas && !to_atlas && !by_user {
        new.back = Some(was.back.filter(|back| back.session == session).unwrap_or(Back { session, files: false }));
        return is_at(cx, viewer, new);
    }
    if !(to_atlas && from_atlas) {
        new.back = was.here().filter(|_| to_atlas);
    }
    new.session = Some(session);
    match side {
        None if by_user => new.page = sessions_page(),
        Some(side) if by_user || matches!(was.page, LeftTab::Sessions | LeftTab::Files) => new.page = if side == Side::Files { LeftTab::Files } else { sessions_page() },
        _ => {}
    }
    comes_to(cx, viewer, &was, new);
}
/// The place is another one now, and all that follows from that.
fn comes_to(cx: &mut Cx<'_>, viewer: Viewer, was: &At, now: At) {
    let session = now.session;
    is_at(cx, viewer, now);
    if let Some(session) = session {
        cx.model[Sessions].has_own_place(session, viewer).expect("whoever brings it there has looked it up");
        // (what a browser shows is no news of this desk)
        if was.session != Some(session) && viewer == Viewer::Window {
            let title = See { model: cx.model, who: &Caller::Core {}, client: None }.line(&super::title(cx.model, session));
            cx.happened(Happened::SessionFocused(SessionFocused { session, title }));
        }
    }
    looks(cx, viewer);
}

/// Whoever does this has another page beside their session now.
pub(super) fn turns_to(cx: &mut Cx<'_>, page: LeftTab) {
    let viewer = Viewer::of(&cx.see());
    let was = at(cx.model, viewer).into_owned();
    comes_to(cx, viewer, &was, At { page, ..was.clone() });
}

/// Atlas's session comes before whoever does this, or they go back to where they were: to the same session and the same side of it, or to
/// the Deck if that is closed by now. **Atlas isn't started by it, and nobody else's place or keyboard changes.**
pub fn shows_atlas(cx: &mut Cx<'_>, open: bool) -> Result<(), Refusal> {
    not_an_agents(cx)?;
    if open {
        let atlas = atlas(cx.model).ok_or_else(|| not_now("Atlas has no session yet."))?;
        goes_to(cx, atlas, None);
        return Ok(());
    }
    let viewer = Viewer::of(&cx.see());
    let was = at(cx.model, viewer).into_owned();
    if was.session.is_some_and(|it| is_atlas(cx.model, it)) {
        let mut new = was.clone();
        new.goes_back();
        if let Some(session) = new.session {
            new.visits(session, cx.now().wall);
        }
        comes_to(cx, viewer, &was, new);
    }
    Ok(())
}

/// This session is gone. Whoever was there comes to the one that was opened last: first to one of the user's own, then to one that another
/// agent works in, which stays that agent's. Never to Atlas, and to none without tabs. Nothing is started by it.
pub(super) fn closed(cx: &mut Cx<'_>, session: SessionId) {
    let clients: Vec<_> = cx.model[Sessions].places.iter().map(|(client, _)| Viewer::Client(*client)).collect();
    let next = next_after_close(cx.model);
    for viewer in clients.into_iter().chain([Viewer::Window]) {
        let was = at(cx.model, viewer).into_owned();
        let mut new = was.clone();
        new.visits.retain(|(it, _)| *it != session);
        new.back = was.back.filter(|back| back.session != session);
        if was.session != Some(session) {
            is_at(cx, viewer, new);
            continue;
        }
        new.session = next;
        new.back = new.back.filter(|_| next.is_none());
        if let Some(next) = next {
            new.visits(next, cx.now().wall);
        }
        comes_to(cx, viewer, &was, new);
    }
}
fn next_after_close(model: &Model) -> Option<SessionId> {
    let sessions = &model[Sessions];
    let mut open: Vec<_> = sessions.sessions.iter().filter(|(_, it)| !it.is_atlas()).map(|(id, _)| *id).collect();
    open.retain(|id| sessions.layout(*id).is_ok_and(|layout| !layout.tabs.is_empty()));
    let is_anothers = |id: &&SessionId| main_agent(model, **id).is_some_and(|agent| mark::is_anothers(model, agent));
    open.iter().rev().find(|id| !is_anothers(id)).or(open.last()).copied()
}
/// The agent that a session is for.
pub(super) fn main_agent(model: &Model, session: SessionId) -> Option<deckhand_protocol::id::AgentId> {
    let sessions = &model[Sessions];
    let layout = sessions.layout(session).ok()?;
    layout.tabs.iter().filter_map(|it| sessions.tabs.get(&it.tab)).find(|tab| tab.stays && tab.agent.is_some())?.agent.as_ref().map(|its| its.agent)
}

// ---- what is seen

/// What somebody would see there if their client were in front.
pub(super) fn in_view(model: &Model, viewer: Viewer) -> Option<(SessionId, Vec<TabId>)> {
    let (at, sessions) = (at(model, viewer), &model[Sessions]);
    let session = at.session.filter(|_| !covers_all(at.page))?;
    let (sight, layout) = (sessions.sight(session, viewer).ok()?, sessions.layout(session).ok()?);
    let is_only_files = layout.panes_of(Side::Main).all(|pane| layout.strip(pane).next().is_none());
    let side = if layout.files.is_some() && (at.page == LeftTab::Files || is_only_files) { Side::Files } else { Side::Main };
    Some((session, sight.visible(&layout, side)))
}
/// Whose client this is that shows something of its own.
fn viewer_of(model: &Model, link: LinkId) -> Option<Viewer> {
    let link = model.engine.links().find(|(id, _)| **id == link)?.1;
    match link.caller.as_ref()? {
        Caller::UserHere {} => Some(Viewer::Window),
        Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } => link.client().map(Viewer::Client),
        _ => None,
    }
}
fn in_front(model: &Model) -> BTreeSet<Viewer> {
    model[Sessions].front.iter().filter_map(|(link, ())| viewer_of(model, *link)).collect()
}
/// All that the user sees now, wherever they are.
fn seen_now(model: &Model) -> Vec<InFront> {
    let all: BTreeSet<_> = in_front(model).into_iter().filter_map(|viewer| in_view(model, viewer)).flat_map(|(session, tabs)| tabs.into_iter().map(move |tab| (tab, session))).collect();
    let conversation = |tab| agents::its(model, tab).and_then(|its| harness::started(model, its.agent)?.conversation.clone());
    all.into_iter().map(|(tab, session)| InFront { tab, session, conversation: conversation(tab) }).collect()
}
pub(super) fn is_seen(model: &Model, tab: TabId) -> bool {
    in_front(model).into_iter().filter_map(|viewer| in_view(model, viewer)).any(|(_, tabs)| tabs.contains(&tab))
}
/// **What anybody sees may be another now, or how a tab is:** the bell hears what the user has in front of them, what has come before them is
/// seen, and every dot is what it is by that.
pub(super) fn settle(cx: &mut Cx<'_>) {
    let now = seen_now(cx.model);
    let was = cx.model[Sessions].seen.get(&()).cloned().unwrap_or_default();
    if was != now {
        let new = now.iter().filter(|it| was.iter().all(|other| other.tab != it.tab));
        new.for_each(|it| _ = cx.model[Sessions].unseen.remove(&it.tab));
        cx.model[Sessions].seen.insert((), now.clone());
        activity::in_front(cx, now);
    }
    mark::settle(cx);
}
/// Somebody has come to what they have before them now. A tab there that they had marked as unread themselves is seen by that, too.
fn looks(cx: &mut Cx<'_>, viewer: Viewer) {
    let tabs = in_view(cx.model, viewer).filter(|_| in_front(cx.model).contains(&viewer)).map_or(vec![], |(_, tabs)| tabs);
    tabs.iter().for_each(|tab| _ = cx.model[Sessions].unseen.remove(tab));
    if cx.caller.is_user() && Viewer::of(&cx.see()) == viewer {
        start::seen(cx, viewer);
    }
    settle(cx);
}

// ---- who comes and goes

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news.of() {
        Some(links::News::Came(link)) => {
            let Some(viewer) = viewer_of(cx.model, *link) else { return };
            if let Viewer::Client(client) = viewer
                && cx.model[Sessions].places.get(&client).is_none()
            {
                let window = at(cx.model, Viewer::Window).into_owned();
                window.session.into_iter().for_each(|session| cx.model[Sessions].has_own_place(session, viewer).expect("the window shows it"));
                is_at(cx, viewer, window);
                arranged::comes(cx, viewer);
            }
            start::seen(cx, viewer);
        }
        Some(links::News::Went(link)) => _ = cx.model[Sessions].front.remove(link),
        Some(links::News::Left(client)) => {
            cx.model[Sessions].places.remove(client);
            arranged::left(cx, Viewer::Client(*client));
        }
        _ => {}
    }
    if let Some(settings::News::Front { link, front }) = news.of()
        && let Some(viewer) = viewer_of(cx.model, *link)
        && cx.model[Sessions].front.get(link).is_some() != *front
    {
        if *front {
            cx.model[Sessions].front.insert(*link, ());
            // (they may have worked in a terminal meanwhile)
            if viewer == Viewer::Window {
                workspace::glance(cx);
            }
        } else {
            cx.model[Sessions].front.remove(link);
        }
    }
}
/// The window comes back to where it was, and from the Deck to the session that was before it there.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let sessions = &mut cx.model[Sessions];
    // (a newer core's page, which this one can't show)
    if sessions.window_place.has_unread() {
        sessions.window_place.let_go_of(|_| true);
    }
    let mut place = at(cx.model, Viewer::Window).into_owned();
    let is_there = |model: &Model, session| model[Sessions].session(session).is_ok();
    place.back = place.back.filter(|back| is_there(cx.model, back.session));
    place.visits.retain(|(session, _)| is_there(cx.model, *session));
    if place.session.is_none_or(|session| !is_there(cx.model, session)) {
        place.goes_back();
        if let Some(session) = place.session {
            place.visits(session, cx.now().wall);
        }
    }
    if place != *at(cx.model, Viewer::Window) {
        is_at(cx, Viewer::Window, place);
    }
}

pub(super) fn check(model: &Model) {
    let sessions = &model[Sessions];
    let is_there = |session: SessionId| sessions.sessions.get(&session).is_some();
    for viewer in sessions.places.iter().map(|(client, _)| Viewer::Client(*client)).chain([Viewer::Window]) {
        let at = at(model, viewer);
        let named = at.session.into_iter().chain(at.back.map(|back| back.session)).chain(at.visits.iter().map(|(session, _)| *session));
        assert!(named.into_iter().all(is_there), "{viewer:?} is in a session that is gone: {at:?}");
        assert!(at.back.is_none() || at.session.is_none_or(|session| is_atlas(model, session)), "Back leads from a session to another: {at:?}");
        assert!(at.back.is_none_or(|back| !is_atlas(model, back.session)), "Back leads to Atlas");
        assert!(at.session.is_none_or(|session| at.visits.last().is_some_and(|(last, _)| *last == session) || is_atlas(model, session)), "{viewer:?} was somewhere else since: {at:?}");
    }
    let seen = sessions.seen.get(&()).cloned().unwrap_or_default();
    let tabs = |all: &[InFront]| all.iter().map(|it| (it.tab, it.session)).collect::<Vec<_>>();
    assert_eq!(tabs(&seen), tabs(&seen_now(model)), "somebody sees another tab than the bell knows of");
}

// ---- the commands, and what a client is shown

/// **An agent never takes the user's place.**
pub(super) fn not_an_agents(cx: &Cx<'_>) -> Result<(), Refusal> {
    let is_agent = matches!(cx.caller, Caller::Agent { .. } | Caller::Sandboxed { .. });
    if is_agent { Err(Refusal::new(ErrorCode::UserOnly, "Only the user, and what they run, changes which session they have before them.")) } else { Ok(()) }
}
impl Handle<Sessions> for SessionFocus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let target = panes::about(cx, self.session)?;
        not_an_agents(cx).map(|()| target)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model[Sessions].session(self.session)?;
        goes_to(cx, self.session, None);
        Ok(Done {}.into())
    }
}
impl Handle<Sessions> for SessionShowNone {
    /// The Deck. From Atlas Back leads where it led there.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let viewer = Viewer::of(&cx.see());
        let was = at(cx.model, viewer).into_owned();
        let from_atlas = was.session.is_some_and(|it| is_atlas(cx.model, it));
        let back = if from_atlas { was.back } else { was.here().or(was.back) };
        comes_to(cx, viewer, &was, At { session: None, back, page: sessions_page(), ..was.clone() });
        Ok(Done {}.into())
    }
}
impl Handle<Sessions> for ViewLeftTab {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        not_an_agents(cx).map(|()| Target::ITSELF)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        // (a page that covers all covers Atlas, too: whoever goes there leaves it, and it goes on)
        if covers_all(self.tab) && cx.caller.is_user() {
            shows_atlas(cx, false)?;
        }
        if self.keep_layout != Some(true) {
            arranged::changes(cx, |it| it.left_open = true);
        }
        turns_to(cx, self.tab);
        Ok(Done {}.into())
    }
}
pub fn desk(see: &See<'_>) -> Option<DeskView> {
    let (viewer, sessions) = (Viewer::of(see), &see.model[Sessions]);
    let at = at(see.model, viewer);
    let is_told = |session: &SessionId| agents::may_see_session(see, *session);
    let session = at.session.filter(is_told);
    let tab = session.and_then(|session| sessions.sight(session, viewer).ok()?.in_front()).filter(|tab| agents::may_see(see, *tab));
    Some(DeskView {
        atlas_open: session.is_some_and(|session| is_atlas(see.model, session)),
        left_tab: at.page,
        project: workspace::selected(see.model, see.who),
        session,
        tab,
        back_to: at.back.map(|back| back.session).filter(is_told),
    })
}
