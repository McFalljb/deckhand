//! What somebody does with tabs and panes: their commands, and what clients are shown of it.

use std::borrow::Cow;

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::desk::{Done, PaneClose, PaneContent, PaneEqualize, PaneFocus, PaneReply, PaneResize, PaneSplit, PaneZoom, TabFocus, TabKeep, TabMove},
    error::{ErrorCode, Refusal},
    id::{PaneId, SessionId, SplitId, TabId},
    policy::Reach,
    table::Table,
    view::SessionPanes,
};

use super::{
    Change, Front, Layout, Sessions, Side, Sight, To, Viewer, agents, change,
    membership::{no_such, not_now},
    no_session, project_of, shell, shown,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    views::See,
};

pub fn panes(see: &See<'_>) -> Table<SessionId, SessionPanes> {
    let of = |id: SessionId| {
        let (layout, sight) = shown_to(see, id)?;
        let told = |side| Some(layout.tree(side)?.told(|pane| (layout.strip(pane).collect(), sight.shows(pane)), sight.last_used(&layout, side)?, sight.covers[side as usize]));
        Some((id, SessionPanes { main: told(Side::Main)?, files: told(Side::Files) }))
    };
    Table(see.model[Sessions].sessions.iter().filter_map(|(id, _)| of(*id)).collect())
}
/// **A session as somebody is shown it:** without the tabs that aren't theirs to see, and without the panes and splits that only those need.
/// Whatever they name there is looked for in this, so what they aren't shown is refused like what never was.
fn shown_to<'a>(see: &See<'a>, session: SessionId) -> Option<(Cow<'a, Layout>, Sight)> {
    if !agents::may_see_session(see, session) {
        return None;
    }
    let (sessions, mut tabs) = (&see.model[Sessions], see.model[Sessions].tabs_of(session));
    let mut sight = sessions.sight(session, Viewer::of(see)).ok()?;
    let all = sessions.layout(session).ok()?;
    tabs.known.retain(|tab, _| agents::may_see(see, *tab));
    let layout = sessions.session(session).ok()?.layout.as_far_as(&tabs);
    if layout != all {
        sight.settle(&all, &layout);
        let covers = |side| sight.covers[side as usize].filter(|pane| sight.last_used(&layout, side) == Some(*pane) && layout.panes_of(side).nth(1).is_some());
        sight.covers = [Side::Main, Side::Files].map(covers);
    }
    Some((layout, sight))
}

// ---- whose it is, and what is meant

/// Reach from the caller's own session to `session`.
pub(super) fn reach(cx: &Cx<'_>, session: SessionId) -> Reach {
    let own = own_session(cx);
    let project = |session| project_of(cx.model, session);
    match own {
        Some(own) if own == session => Reach::OwnSession,
        Some(own) if project(own).is_some() && project(own) == project(session) => Reach::SameProject,
        _ => Reach::AllLocal,
    }
}

/// Atlas's own tabs only the user arranges.
pub(super) fn about(cx: &Cx<'_>, session: SessionId) -> Result<Target, Refusal> {
    if !agents::may_see_session(&cx.see(), session) {
        return Err(no_session(session));
    }
    if cx.model[Sessions].session(session)?.is_atlas() && !cx.caller.is_user() {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user arranges Atlas's tabs."));
    }
    Ok(Target::new(reach(cx, session), Is::Thing { started: false, taken_over: false }))
}
fn about_tab(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    about(cx, agents::tab(cx, tab)?.session)
}
/// The one that the caller is in, also if this core can't read what their tab is.
pub(super) fn own_session(cx: &Cx<'_>) -> Option<SessionId> {
    let (tab, session) = cx.at();
    let with = |tab| cx.model[Sessions].sessions.iter().find(|(_, session)| session.layout.member(tab).is_some());
    session.or_else(|| Some(*with(tab?)?.0))
}
/// The session of somebody who names none: the one they are in, or the one that they look at.
pub(crate) fn meant(cx: &Cx<'_>, session: Option<SessionId>) -> Result<SessionId, Refusal> {
    session.or_else(|| own_session(cx)).or_else(|| looks_at(cx)).ok_or_else(|| not_now("You have no session in front of you, so say which one."))
}
/// The session in which they are shown such a thing.
fn with(cx: &Cx<'_>, what: impl std::fmt::Display, has: impl Fn(&Layout) -> bool) -> Result<SessionId, Refusal> {
    let mut all = cx.model[Sessions].sessions.iter().map(|(id, _)| *id);
    let found = all.find(|id| shown_to(&cx.see(), *id).is_some_and(|(layout, _)| has(&layout)));
    found.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {what}.")))
}
fn with_pane(cx: &Cx<'_>, pane: PaneId) -> Result<SessionId, Refusal> {
    with(cx, pane, |layout| layout.side_of(pane).is_some())
}
/// Without a pane: the one that had the keyboard last.
fn meant_pane(cx: &Cx<'_>, pane: Option<PaneId>) -> Result<(SessionId, PaneId), Refusal> {
    match pane {
        Some(pane) => Ok((with_pane(cx, pane)?, pane)),
        None => meant(cx, None).and_then(|session| Ok((session, sight(cx, session)?.keyboard()))),
    }
}
fn layout<'a>(cx: &'a Cx<'_>, session: SessionId) -> Result<Cow<'a, Layout>, Refusal> {
    cx.model[Sessions].layout(session)
}
/// What the caller has in front of them there.
fn sight(cx: &Cx<'_>, session: SessionId) -> Result<Sight, Refusal> {
    cx.model[Sessions].sight(session, Viewer::of(&cx.see()))
}
/// The session that this client shows.
fn looks_at(cx: &Cx<'_>) -> Option<SessionId> {
    shown::at(cx.model, Viewer::of(&cx.see())).session.filter(|session| agents::may_see_session(&cx.see(), *session))
}
/// This client shows that session from now on, on the side where the keyboard is. An agent that arranges tabs brings nobody there.
pub(super) fn looks_there(cx: &mut Cx<'_>, session: SessionId) -> Result<(), Refusal> {
    if !matches!(cx.caller, Caller::Agent { .. } | Caller::Sandboxed { .. }) {
        let side = layout(cx, session)?.side_of(sight(cx, session)?.keyboard());
        shown::goes_to(cx, session, side);
    }
    Ok(())
}

/// How far to the front something comes that is moved. `keys`: whether it is to have the keyboard, if somebody says. Only the user's
/// own hand, or their script, brings it there: an agent leaves them where they are, and a plugin that may move a tab may not have the
/// leave to take their keyboard.
pub(super) fn front(cx: &Cx<'_>, keys: Option<bool>) -> Front {
    match cx.caller {
        _ if keys == Some(false) => Front::Beside,
        by if !by.is_user() && !matches!(by, Caller::Script {}) => Front::Behind,
        _ if keys == Some(true) => Front::Keys,
        _ => Front::Shown,
    }
}
fn done(cx: &mut Cx<'_>, session: SessionId, what: Change) -> Outcome<Done> {
    change(cx, session, what)?;
    Ok(Done {}.into())
}

// ---- tabs

impl Handle<Sessions> for TabFocus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let session = agents::tab(cx, self.tab)?.session;
        // (an agent shows a tab only in a pane beside the user's keyboard: `change` sees to that)
        let keys = !matches!(cx.caller, Caller::Agent { .. } | Caller::Sandboxed { .. });
        change(cx, session, Change::Show { tab: self.tab, keys })?;
        if keys {
            looks_there(cx, session)?;
        }
        Ok(Done {}.into())
    }
}
impl Handle<Sessions> for TabKeep {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let session = agents::tab(cx, self.tab)?.session;
        done(cx, session, Change::Keep(self.tab))
    }
}
impl Handle<Sessions> for TabMove {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let session = agents::tab(cx, self.tab)?.session;
        with_pane(cx, self.pane)?;
        let front = front(cx, None);
        done(cx, session, Change::Move { tab: self.tab, to: To::Pane { pane: self.pane, index: self.index }, front })
    }
}

// ---- panes

/// The pane to split. Without one, a tab that is there splits the pane of its own side.
fn to_split(it: &PaneSplit, cx: &Cx<'_>) -> Result<(SessionId, PaneId), Refusal> {
    let PaneContent::Move(tab) = &it.content else { return meant_pane(cx, it.pane) };
    it.pane.map(|pane| with_pane(cx, pane)).transpose()?;
    let session = agents::tab(cx, *tab)?.session;
    let layout = layout(cx, session)?;
    let own_side = || layout.pane_of(*tab).and_then(|pane| layout.side_of(pane)).and_then(|side| sight(cx, session).ok()?.last_used(&layout, side));
    let pane = it.pane.or_else(own_side).ok_or_else(|| no_such(tab))?;
    Ok((session, pane))
}
impl Handle<Sessions> for PaneSplit {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let harmless = matches!(self.content, PaneContent::Move(_));
        Ok(Target { harmless, ..about(cx, to_split(self, cx)?.0)? })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PaneReply> {
        let (session, pane) = to_split(&self, cx)?;
        let front = front(cx, Some(self.focus != Some(false)));
        let to = To::Edge { pane, at: self.direction };
        let tab = match self.content {
            PaneContent::Move(tab) => tab,
            PaneContent::Shell(_) if layout(cx, session)?.side_of(pane) == Some(Side::Files) => {
                return Err(Refusal::new(ErrorCode::WrongKind, "A shell opens beside the session's agent, and not among its files. Split this pane with one of them."));
            }
            PaneContent::Shell(new_shell) => {
                return shell::split(cx, session, pane, self.direction, front, new_shell.size);
            }
        };
        change(cx, session, Change::Move { tab, to, front })?;
        if front == Front::Keys {
            looks_there(cx, session)?;
        }
        let pane = layout(cx, session)?.pane_of(tab).expect("it was just put there");
        Ok(PaneReply { pane, tab: Some(tab) }.into())
    }
}
impl Handle<Sessions> for PaneClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, with_pane(cx, self.pane)?)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let session = with_pane(cx, self.pane)?;
        done(cx, session, Change::Join(self.pane))
    }
}
impl Handle<Sessions> for PaneFocus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, meant_pane(cx, self.pane)?.0)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (session, from) = meant_pane(cx, self.pane)?;
        let to = match (self.pane, self.step) {
            (Some(pane), None) => pane,
            (None, Some(step)) => {
                let layout = layout(cx, session)?;
                let tree = layout.side_of(from).and_then(|side| layout.tree(side));
                tree.and_then(|tree| tree.step(from, step)).ok_or_else(|| not_now("There is no pane that way."))?
            }
            _ => return Err(Refusal::new(ErrorCode::BadArguments, "Say either which pane, or which way.")),
        };
        change(cx, session, Change::Focus(to))?;
        looks_there(cx, session)?;
        Ok(Done {}.into())
    }
}
fn with_split(cx: &Cx<'_>, split: SplitId) -> Result<SessionId, Refusal> {
    with(cx, split, |layout| layout.side_with(split).is_some())
}
impl Handle<Sessions> for PaneResize {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, with_split(cx, self.split)?)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !(1..1000).contains(&self.per_mille) {
            return Err(Refusal::new(ErrorCode::BadArguments, "The first side's share is between 0 and 1000 thousandths, and neither of these."));
        }
        let session = with_split(cx, self.split)?;
        done(cx, session, Change::Share { split: self.split, per_mille: self.per_mille })
    }
}
impl Handle<Sessions> for PaneEqualize {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, meant(cx, self.session)?)
    }
    /// Those of the side where the keyboard was last.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let session = meant(cx, self.session)?;
        let side = layout(cx, session)?.side_of(sight(cx, session)?.keyboard()).expect("its pane is there");
        done(cx, session, Change::EvenOut(side))
    }
}
impl Handle<Sessions> for PaneZoom {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, meant_pane(cx, self.pane)?.0)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (session, pane) = meant_pane(cx, self.pane)?;
        let covers = sight(cx, session)?.covers.contains(&Some(pane));
        let on = self.zoom.unwrap_or(!covers);
        change(cx, session, Change::Zoom { pane, on })?;
        if on {
            looks_there(cx, session)?;
        }
        Ok(Done {}.into())
    }
}
