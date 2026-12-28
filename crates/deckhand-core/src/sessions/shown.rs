//! Where each client is: the session that it shows, the page beside that, and where Back leads. **Each has its own.** The window's is
//! stored. That of a browser, or of somebody at another machine, begins as the window's is when they come, and goes with their client.
//!
//! `goes_to` brings a session before whoever does something, and `settle` works out what is seen by that. Nothing here waits for a disk,
//! git or a scan: all of it is a change of the model.
//!
//! **Seen is a tab that somebody has in front of them:** a client that is in front shows its session, one of its panes there shows the tab,
//! with the keyboard or without, and no other pane and no page covers it.
//!
//! **The keyboard is on the side that they see.** A session has its tabs on one side and its files on the other (`side`): whoever turns to one of them
//! has the keyboard there (`has_keyboard`), and if it goes to the other one, they see that (`follows`).

use std::{borrow::Cow, collections::BTreeSet};

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::desk::{Done, LeftTab, SessionFocus, SessionShowNone, ViewLeftTab},
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    message::{Happened, SessionFocused},
    text::Wall,
    view::DeskView,
};
use serde::{Deserialize, Serialize};

use super::{
    Layout, Sessions, Side, Sight, Viewer, agents, arranged, mark,
    membership::{Whole, not_now},
    panes, start,
};
use crate::{
    activity::{self, InFront},
    engine::{Cx, Handle, LinkId, Outcome, links},
    harness,
    model::{self, Model, rows::Kept},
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
    fn here(&self, model: &Model, viewer: Viewer) -> Option<Back> {
        self.session.map(|session| {
            let files = self.page == LeftTab::Files
                || model[Sessions].layout(session).ok().zip(model[Sessions].sight(session, viewer).ok()).is_some_and(|(layout, sight)| side(self.page, &layout, &sight) == Side::Files);
            Back { session, files }
        })
    }
    fn goes_back(&mut self) {
        let back = self.back.take();
        self.session = back.map(|back| back.session);
        self.page = if back.is_some_and(|back| back.files) { LeftTab::Files } else { sessions_page() };
    }
}
/// These pages take the room of the session, too.
fn covers_all(page: LeftTab) -> bool {
    matches!(page, LeftTab::Docks | LeftTab::Inventory | LeftTab::Jobs | LeftTab::AllJobs | LeftTab::Plugins | LeftTab::Services)
}

pub(super) fn at(model: &Model, viewer: Viewer) -> Cow<'_, At> {
    let sessions = &model[Sessions];
    let found = sessions.places.get(&viewer).or_else(|| sessions.window_place.get(&())).or_else(|| sessions.places.get(&Viewer::Window));
    found.map_or_else(|| Cow::Owned(At::default()), Cow::Borrowed)
}
fn is_at(cx: &mut Cx<'_>, viewer: Viewer, now: At) {
    let by_them = cx.caller.is_user() && Viewer::of(&cx.see()) == viewer;
    let is_new = viewer != Viewer::Window && cx.model[Sessions].places.get(&viewer).is_none();
    if !is_new && *at(cx.model, viewer) == now {
        return;
    }
    let sessions = &mut cx.model[Sessions];
    if viewer == Viewer::Window && may_store(&mut sessions.window_place, by_them) {
        sessions.places.remove(&viewer);
        sessions.window_place.insert((), now);
    } else {
        sessions.places.insert(viewer, now);
    }
}
/// Whether something of the window can be stored. **What a newer core has stored, and this one can't read, stays** until the user themselves
/// decides anew about it. Until then what anybody else does there ends with this core.
pub(super) fn may_store<V>(stored: &mut Kept<(), V>, by_user: bool) -> bool {
    if by_user {
        stored.let_go_of(|_| true);
    }
    !stored.has_unread()
}
/// Everybody who has a place.
fn viewers(model: &Model) -> BTreeSet<Viewer> {
    model[Sessions].places.iter().map(|(viewer, _)| *viewer).chain([Viewer::Window]).collect()
}
fn is_atlas(model: &Model, session: SessionId) -> bool {
    model[Sessions].session(session).is_ok_and(|session| session.is_atlas())
}
fn has_atlas(model: &Model, at: &At) -> bool {
    at.session.is_some_and(|session| is_atlas(model, session))
}
pub(super) fn is_at_atlas(cx: &Cx<'_>) -> bool {
    has_atlas(cx.model, &at(cx.model, Viewer::of(&cx.see())))
}
/// The session that Atlas has, if there is one.
pub fn atlas(model: &Model) -> Option<SessionId> {
    model[Sessions].sessions.iter().find(|(_, session)| session.is_atlas()).map(|(id, _)| *id)
}

/// Whoever does this has that session before them from now on. `side`: the one that they meant, if they named something there.
///
/// **Only the user's own hand takes them away from Atlas, or from a page that covers all.** Whatever else would is behind it: Back leads
/// there then.
pub(crate) fn goes_to(cx: &mut Cx<'_>, session: SessionId, side: Option<Side>) {
    let (viewer, by_user, now) = (Viewer::of(&cx.see()), cx.caller.is_user(), cx.now().wall);
    let was = at(cx.model, viewer).into_owned();
    let (to_atlas, from_atlas) = (is_atlas(cx.model, session), has_atlas(cx.model, &was));
    let mut new = was.clone();
    new.visits(session, now);
    if from_atlas && !to_atlas && !by_user {
        new.back = Some(was.back.filter(|back| back.session == session).unwrap_or(Back { session, files: false }));
        return is_at(cx, viewer, new);
    }
    if !(to_atlas && from_atlas) {
        new.back = was.here(cx.model, viewer).filter(|_| to_atlas);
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
    if cx.caller.is_user() {
        cx.tell(super::News::Chose(viewer));
    }
    let session = now.session;
    if !has_atlas(cx.model, &now) || covers_all(now.page) {
        arranged::leaves_atlas(cx, viewer);
    }
    is_at(cx, viewer, now);
    if viewer == Viewer::Window && was.session != session {
        workspace::window_focus(cx, session);
    }
    if let Some(session) = session {
        cx.model[Sessions].has_own_place(session, viewer).expect("whoever brings it there has looked it up");
        has_keyboard(cx, viewer, session);
        // (what a browser shows is no news of this desk)
        if was.session != Some(session) && viewer == Viewer::Window {
            let title = See { model: cx.model, who: &Caller::Core {}, client: None }.line(&super::title(cx.model, session));
            cx.happened(Happened::SessionFocused(SessionFocused { session, title }));
        }
    }
    looks(cx, viewer);
}

pub(super) fn page(cx: &Cx<'_>) -> LeftTab {
    at(cx.model, Viewer::of(&cx.see())).page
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
    if open {
        let atlas = atlas(cx.model).ok_or_else(|| not_now("Atlas has no session yet."))?;
        goes_to(cx, atlas, None);
        return Ok(());
    }
    let viewer = Viewer::of(&cx.see());
    let was = at(cx.model, viewer).into_owned();
    let new = without_atlas(cx, &was);
    if new != was {
        comes_to(cx, viewer, &was, new);
    } else if arranged::leaves_atlas(cx, viewer) {
        looks(cx, viewer);
    }
    Ok(())
}
/// Where Back leads from Atlas. From anywhere else: there.
fn without_atlas(cx: &Cx<'_>, was: &At) -> At {
    let mut new = was.clone();
    if has_atlas(cx.model, was) {
        new.goes_back();
        new.session.into_iter().for_each(|session| new.visits(session, cx.now().wall));
    }
    new
}
/// Whether this page would take whoever does this away from one that covers all, or from Atlas. That does only the user's own hand.
pub(super) fn takes_away(cx: &Cx<'_>, page: LeftTab) -> bool {
    let was = at(cx.model, Viewer::of(&cx.see()));
    covers_all(was.page) && was.page != page || covers_all(page) && has_atlas(cx.model, &was)
}

/// This session is gone. Whoever was there comes to the one that was opened last: first to one of the user's own, then to one that another
/// agent works in, which stays that agent's. Never to Atlas, and to none without tabs. Nothing is started by it.
pub(super) fn closed(cx: &mut Cx<'_>, session: SessionId) {
    let next = next_after_close(cx.model);
    for viewer in viewers(cx.model) {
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
/// The agent that Atlas's session is for, if Atlas has a session and an agent.
pub fn atlas_agent(model: &Model) -> Option<deckhand_protocol::id::AgentId> {
    main_agent(model, atlas(model)?)
}
/// Whether any viewer has visited or currently shows this session.
pub(super) fn was_visited(model: &Model, session: SessionId) -> bool {
    viewers(model).into_iter().any(|viewer| {
        let place = at(model, viewer);
        place.session == Some(session) || place.visited(session).is_some()
    })
}
/// The session that this viewer currently shows, if any.
pub(super) fn current_session(cx: &Cx<'_>) -> Option<SessionId> {
    at(cx.model, Viewer::of(&cx.see())).session
}

/// The agent that a session is for.
pub(crate) fn main_agent(model: &Model, session: SessionId) -> Option<deckhand_protocol::id::AgentId> {
    let sessions = &model[Sessions];
    let layout = sessions.layout(session).ok()?;
    layout.tabs.iter().filter_map(|it| sessions.tabs.get(&it.tab)).find(|tab| tab.stays && tab.agent.is_some())?.agent.as_ref().map(|its| its.agent)
}

// ---- what is seen

/// The side of a session that somebody sees. A page that is neither of the two leaves them on the one where their keyboard is.
fn side(page: LeftTab, layout: &Layout, sight: &Sight) -> Side {
    match page {
        _ if layout.files.is_none() => Side::Main,
        _ if layout.panes_of(Side::Main).all(|pane| layout.strip(pane).next().is_none()) => Side::Files,
        LeftTab::Sessions => Side::Main,
        LeftTab::Files => Side::Files,
        _ => layout.side_of(sight.keyboard()).expect("its pane is there"),
    }
}
/// Whoever has come there has the keyboard on the side that they see, in the pane that had it there last.
fn has_keyboard(cx: &mut Cx<'_>, viewer: Viewer, session: SessionId) {
    let (page, sessions) = (at(cx.model, viewer).page, &mut cx.model[Sessions]);
    let there = sessions.layout(session).and_then(|layout| Ok((layout.into_owned(), sessions.sight(session, viewer)?)));
    let (layout, mut sight) = there.expect("whoever brings it there has looked it up");
    let pane = sight.last_used(&layout, side(page, &layout, &sight)).expect("each side has a pane");
    if pane != sight.keyboard() {
        sight.focus(pane);
        let layout = sessions.session(session).expect("just seen").layout.clone();
        sessions.writes(session, Some(Whole { layout, sights: vec![(viewer, sight)] }));
    }
}
/// Something was done with the tabs of this session. Whoever is there, and has the keyboard on the other side by that, sees that one from now on.
pub(super) fn follows(cx: &mut Cx<'_>, session: SessionId, had_files: bool) {
    for viewer in viewers(cx.model) {
        let was = at(cx.model, viewer).into_owned();
        let sessions = &cx.model[Sessions];
        if was.session == Some(session)
            && let (Ok(layout), Ok(sight)) = (sessions.layout(session), sessions.sight(session, viewer))
            && let Some(keyboard) = layout.side_of(sight.keyboard())
            && let shown_side = side(was.page, &layout, &sight)
            && keyboard != shown_side
        {
            // With no Main tabs even the Sessions page shows Files. Changing pages cannot bring Main into view.
            if sight.in_front().is_none() || !had_files && was.page == LeftTab::Files && shown_side == Side::Files {
                has_keyboard(cx, viewer, session);
            } else {
                is_at(cx, viewer, At { page: if keyboard == Side::Files { LeftTab::Files } else { sessions_page() }, ..was });
            }
        }
    }
}
/// What somebody would see there if their client were in front.
pub(super) fn in_view(model: &Model, viewer: Viewer) -> Option<(SessionId, Vec<TabId>)> {
    let (at, sessions) = (at(model, viewer), &model[Sessions]);
    let session = at.session.filter(|_| !covers_all(at.page) && !arranged::is_covered(model, viewer))?;
    let (sight, layout) = (sessions.sight(session, viewer).ok()?, sessions.layout(session).ok()?);
    Some((session, sight.visible(&layout, side(at.page, &layout, &sight))))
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
pub fn is_seen(model: &Model, tab: TabId) -> bool {
    in_front(model).into_iter().filter_map(|viewer| in_view(model, viewer)).any(|(_, tabs)| tabs.contains(&tab))
}
/// **What anybody sees may be another now, or how a tab is:** the bell hears what the user has in front of them, what has come before them is
/// seen, and every dot is what it is by that.
pub(super) fn settle(cx: &mut Cx<'_>) {
    let now = seen_now(cx.model);
    let was = cx.model[Sessions].seen.get(&()).cloned().unwrap_or_default();
    if was != now {
        let new = now.iter().filter(|it| was.iter().all(|other| other.tab != it.tab));
        for it in new {
            cx.model[Sessions].unseen.remove(&it.tab);
            cx.tell(super::News::Saw(it.tab));
        }
        cx.model[Sessions].seen.insert((), now.clone());
        activity::in_front(cx, now);
    }
    mark::settle(cx);
}
/// Somebody has come to what they have before them now. A tab there that they had marked as unread themselves is seen by that, too.
pub(super) fn looks(cx: &mut Cx<'_>, viewer: Viewer) {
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
            if viewer != Viewer::Window && cx.model[Sessions].places.get(&viewer).is_none() {
                let window = at(cx.model, Viewer::Window).into_owned();
                window.session.into_iter().for_each(|session| cx.model[Sessions].has_own_place(session, viewer).expect("the window shows it"));
                is_at(cx, viewer, window);
                arranged::comes(cx, viewer);
            }
            start::seen(cx, viewer);
        }
        Some(links::News::Shows(link)) => {
            let link = cx.model.engine.links().find(|(id, _)| *id == link).map(|(_, link)| link);
            if let Some(client) = link.filter(|link| !link.views.is_empty()).and_then(|link| link.client())
                && cx.model[Sessions].places.get(&Viewer::Client(client)).is_some()
            {
                cx.model[Sessions].looked.insert(client, ());
            }
        }
        Some(links::News::Went(link)) => _ = cx.model[Sessions].front.remove(link),
        Some(links::News::Left(client)) => {
            cx.model[Sessions].places.remove(&Viewer::Client(*client));
            cx.model[Sessions].looked.remove(client);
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
/// The window comes back to where it was, and from the Deck to the session that was before it there. What is stored and can't be is put right.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let mut place = at(cx.model, Viewer::Window).into_owned();
    let is_there = |model: &Model, session| model[Sessions].session(session).is_ok();
    place.back = place.back.filter(|back| is_there(cx.model, back.session) && !is_atlas(cx.model, back.session));
    place.visits.retain(|(session, _)| is_there(cx.model, *session));
    if place.session.is_none_or(|session| !is_there(cx.model, session)) {
        place.goes_back();
    }
    if let Some(session) = place.session {
        place.visits(session, cx.now().wall);
        place.back = place.back.filter(|_| is_atlas(cx.model, session));
    }
    let session = place.session;
    is_at(cx, Viewer::Window, place);
    session.into_iter().for_each(|session| has_keyboard(cx, Viewer::Window, session));
}

pub(super) fn check(model: &Model) {
    let sessions = &model[Sessions];
    let is_there = |session: SessionId| sessions.sessions.get(&session).is_some();
    assert!(sessions.places.get(&Viewer::Window).is_none() || sessions.window_place.has_unread(), "the window is in two places");
    assert!(sessions.looked.iter().all(|(client, ())| sessions.places.get(&Viewer::Client(*client)).is_some()), "a client is kept for a place that it hasn't");
    for viewer in viewers(model) {
        let at = at(model, viewer);
        let named = at.session.into_iter().chain(at.back.map(|back| back.session)).chain(at.visits.iter().map(|(session, _)| *session));
        assert!(named.into_iter().all(is_there), "{viewer:?} is in a session that is gone: {at:?}");
        assert!(at.back.is_none() || at.session.is_none_or(|session| is_atlas(model, session)), "Back leads from a session to another: {at:?}");
        assert!(at.back.is_none_or(|back| !is_atlas(model, back.session)), "Back leads to Atlas");
        assert!(at.session.is_none_or(|session| at.visits.last().is_some_and(|(last, _)| *last == session) || is_atlas(model, session)), "{viewer:?} was somewhere else since: {at:?}");
        assert!(!arranged::is_at_the_prompt(model, viewer) || has_atlas(model, &at), "{viewer:?} writes to Atlas, and is at {at:?}");
        let there = at.session.map(|session| (sessions.layout(session).unwrap(), sessions.sight(session, viewer).unwrap()));
        assert!(there.is_none_or(|(layout, sight)| layout.side_of(sight.keyboard()) == Some(side(at.page, &layout, &sight))), "{viewer:?} has the keyboard on a side that they don't see: {at:?}");
    }
    let seen = sessions.seen.get(&()).cloned().unwrap_or_default();
    assert_eq!(seen, seen_now(model), "somebody sees something else than the bell knows of");
}

// ---- the commands, and what a client is shown

impl Handle<Sessions> for SessionFocus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        panes::about(cx, self.session)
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
        let back = if has_atlas(cx.model, &was) { was.back } else { was.here(cx.model, viewer).or(was.back) };
        comes_to(cx, viewer, &was, At { session: None, back, page: sessions_page(), ..was.clone() });
        Ok(Done {}.into())
    }
}
impl Handle<Sessions> for ViewLeftTab {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !cx.caller.is_user() && takes_away(cx, self.tab) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user leaves Atlas, or a page that covers everything else."));
        }
        if self.keep_layout != Some(true) {
            arranged::changes(cx, |it| it.left_open = true);
        }
        let viewer = Viewer::of(&cx.see());
        let was = at(cx.model, viewer).into_owned();
        // (a page that covers all covers Atlas, too: whoever goes there leaves it, and it goes on. What is behind that page then nobody has seen)
        let new = if covers_all(self.tab) { without_atlas(cx, &was) } else { was.clone() };
        comes_to(cx, viewer, &was, At { page: self.tab, ..new });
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
        surfaces: None,
        styles: None,
        atlas_open: session.is_some_and(|session| is_atlas(see.model, session)),
        left_tab: at.page,
        project: workspace::selected(see.model, see.who),
        session,
        tab,
        back_to: at.back.map(|back| back.session).filter(is_told),
    })
}

/// Set only the stored window position, never announce a visit or start an agent.
pub(super) fn restore(cx: &mut Cx<'_>, session: Option<SessionId>, page: Option<LeftTab>) {
    let mut at = At { session, page: page.unwrap_or_else(sessions_page), ..At::default() };
    if let Some(id) = session {
        at.visits(id, cx.now().wall);
    }
    is_at(cx, Viewer::Window, at);
    if let Some(id) = session {
        has_keyboard(cx, Viewer::Window, id);
    }
}
