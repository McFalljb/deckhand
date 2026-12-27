//! The dot of a tab, a session and a project. **One function decides it, `mark`,** and `settle` writes down what it says of each tab, in the
//! very unit in which that becomes another: whoever listens hears `tab.changed` then, and a watch of a tab without an agent is told.
//!
//! *Unseen* is an agent that has finished while nobody had its tab before them, or a tab that somebody marked so. It ends when the tab comes
//! before somebody (`shown`), when its agent works again, and with this core. It stays beside the dot, for an error can be unseen, too.
//!
//! What an agent asks its user beside its work `mail` knows, and says so with `asks`.

use deckhand_protocol::{
    activity::{ActivityState, Idle},
    agent::{TurnEnd, WaitsFor},
    authority::{Is, Target},
    caller::Caller,
    command::desk::{Done, SessionMarkUnread},
    error::{ErrorCode, Refusal},
    id::{AgentId, SessionId, TabId},
    message::{Happened, TabChanged},
    policy::Reach,
    text::Wall,
    view::Mark,
};

use super::{Sessions, Viewer, agents, panes, project_of, shown};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome},
    harness,
    model::{self, Model},
    policy,
    views::See,
};

/// What is drawn for a tab. `does`: its agent, if it has one that somebody knows. `ended`: its program has. `asks`: something that it asked
/// its user is open. Which one wins stands in `Mark`; here is what each means.
pub(super) fn mark(does: Option<&ActivityState>, ended: bool, asks: bool, unseen: bool) -> Mark {
    use ActivityState as S;
    match does {
        Some(S::NeedsUser(_)) => Mark::Waiting,
        // (what it asks beside its work holds nothing up)
        Some(S::Working(_) | S::WaitingOnBackground(_)) => Mark::Working,
        Some(S::Exited(_)) => Mark::Exited,
        None if ended => Mark::Exited,
        Some(S::Idle(Idle { after: Some(TurnEnd::Failed) })) => Mark::Error,
        Some(S::Idle(Idle { after: Some(TurnEnd::Question) })) => Mark::Question,
        _ if asks => Mark::Question,
        _ if unseen => Mark::Unseen,
        _ => Mark::Quiet,
    }
}
/// The dot of several together.
pub(super) fn strongest(all: impl IntoIterator<Item = Mark>) -> Mark {
    all.into_iter().min().unwrap_or(Mark::Quiet)
}

/// The dot of a tab as everybody was told it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Dot {
    pub mark: Mark,
    waits_for: Option<WaitsFor>,
    /// How far an agent is, or another word of it, changes nothing here. `None`: it was so when this core began.
    pub since: Option<Wall>,
}
fn dot_now(model: &Model, tab: TabId) -> (Mark, Option<WaitsFor>) {
    let sessions = &model[Sessions];
    let does = agents::its(model, tab).and_then(|its| activity::does(model, its.agent)).map(|(does, _)| does);
    let mark = mark(does.as_ref(), sessions.exits.get(&tab).is_some(), asks_something(model, tab), sessions.unseen.get(&tab).is_some());
    let waits_for = match (mark, does) {
        (Mark::Waiting, Some(ActivityState::NeedsUser(it))) => it.waits_for,
        (Mark::Question, _) => Some(WaitsFor::Question),
        _ => None,
    };
    (mark, waits_for)
}
fn asks_something(model: &Model, tab: TabId) -> bool {
    model[Sessions].asking.get(&tab).is_some()
}
/// Whether another agent started it, and it is that one's still: that one hears when it is done, and not the user.
pub(super) fn is_anothers(model: &Model, agent: AgentId) -> bool {
    activity::starter(model, agent).is_some() && !activity::is_taken_over(model, agent)
}

/// The dot of a session, as somebody is shown it, and whether anything in it is unseen.
pub(super) fn of_session(see: &See<'_>, session: SessionId) -> (Mark, bool) {
    let sessions = &see.model[Sessions];
    let tabs: Vec<_> = sessions.layout(session).map_or(vec![], |layout| layout.tabs.iter().map(|it| it.tab).filter(|tab| agents::may_see(see, *tab)).collect());
    (strongest(tabs.iter().filter_map(|tab| Some(sessions.dots.get(tab)?.mark))), tabs.iter().any(|tab| sessions.unseen.get(tab).is_some()))
}

/// Every dot is what it is now, and whoever wants to know hears of each that is another one. `shown::settle` calls it.
pub(super) fn settle(cx: &mut Cx<'_>) {
    let now = cx.now().wall;
    let tabs: Vec<_> = cx.model[Sessions].tabs.iter().map(|(tab, row)| (*tab, row.session)).collect();
    for (tab, session) in tabs {
        let (mark, waits_for) = dot_now(cx.model, tab);
        let was = cx.model[Sessions].dots.get(&tab).cloned();
        if was.as_ref().is_some_and(|was| (was.mark, was.waits_for) == (mark, waits_for)) {
            continue;
        }
        cx.model[Sessions].dots.insert(tab, Dot { mark, waits_for, since: Some(now) });
        let from = was.map_or(Mark::Quiet, |was| was.mark);
        if from != mark {
            let agent = agents::its(cx.model, tab).map(|its| its.agent);
            let harness = agent.and_then(|agent| harness::started(cx.model, agent)).map(|its| its.harness.clone());
            cx.happened(Happened::TabChanged(TabChanged { tab, session, from, to: mark, agent, harness, waits_for }));
            if agent.is_none() {
                activity::tab_changed(cx, tab);
            }
        }
    }
    for (project, used) in super::sidebar::used(cx.model) {
        if cx.model[Sessions].used.get(&project) != Some(&used) {
            cx.model[Sessions].used.insert(project, used);
            crate::workspace::uses(cx, project, used);
        }
    }
}
/// As it was when this core began: since when, nobody knows.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let tabs: Vec<_> = cx.model[Sessions].tabs.iter().map(|(tab, _)| *tab).collect();
    for tab in tabs {
        let (mark, waits_for) = dot_now(cx.model, tab);
        cx.model[Sessions].dots.insert(tab, Dot { mark, waits_for, since: None });
    }
}
/// The tab goes.
pub(super) fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    if agents::its(cx.model, tab).is_none() {
        activity::tab_went(cx, tab);
    }
    let sessions = &mut cx.model[Sessions];
    sessions.dots.remove(&tab);
    sessions.unseen.remove(&tab);
    sessions.asking.remove(&tab);
    sessions.reported.remove(&tab);
}

/// An agent does something else.
pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    use ActivityState as S;
    let Some(activity::News::Changed { agent, from, to }) = news.of() else { return };
    let Some(tab) = agents::tab_of(cx.model, *agent) else { return };
    match (from, to) {
        (_, S::Working(_)) => _ = cx.model[Sessions].unseen.remove(&tab),
        (S::Working(_) | S::WaitingOnBackground(_) | S::NeedsUser(_), S::Idle(_)) if !is_anothers(cx.model, *agent) && !shown::is_seen(cx.model, tab) => {
            cx.model[Sessions].unseen.insert(tab, ());
        }
        _ => {}
    }
}
/// **For whoever keeps what an agent asks its user** beside its work, like `mail` its action items: whether any of that is open in this tab.
/// They say so when that changes, and once more when a core begins. It goes with the tab.
pub fn asks(cx: &mut Cx<'_>, tab: TabId, open: bool) {
    if cx.model[Sessions].tab(tab).is_err() || asks_something(cx.model, tab) == open {
        return;
    }
    if open {
        cx.model[Sessions].asking.insert(tab, ());
    } else {
        cx.model[Sessions].asking.remove(&tab);
    }
    shown::settle(cx);
}
/// What is only finished and not seen is seen, in all sessions here: nothing that waits for the user, that has failed or that asked
/// something. In how many sessions there was any. (Atlas's own conversation counts by its tab, like any. If W4-H keeps `AtlasView.unread` apart
/// from that, it has to end here, and be counted.)
pub fn sees_all(cx: &mut Cx<'_>) -> u32 {
    let sessions = &cx.model[Sessions];
    let all: Vec<_> = sessions.dots.iter().filter(|(_, dot)| dot.mark == Mark::Unseen).filter_map(|(tab, _)| Some((*tab, sessions.tabs.get(tab)?.session))).collect();
    all.iter().for_each(|(tab, _)| _ = cx.model[Sessions].unseen.remove(tab));
    shown::settle(cx);
    cx.tell(super::News::SawAll);
    let of: std::collections::BTreeSet<_> = all.into_iter().map(|(_, session)| session).collect();
    of.len().try_into().expect("nobody has so many sessions")
}

impl Handle<Sessions> for SessionMarkUnread {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        panes::about(cx, self.session)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (session, unread) = (self.session, self.unread);
        let tabs = match self.tab {
            Some(tab) if agents::tab(cx, tab)?.session == session => vec![tab],
            Some(tab) => return Err(Refusal::new(ErrorCode::NotFound, format!("There is no {tab} in {session}."))),
            None if unread => cx.model[Sessions].sight(session, Viewer::of(&cx.see()))?.in_front().into_iter().collect(),
            None => cx.model[Sessions].layout(session)?.tabs.iter().map(|it| it.tab).collect(),
        };
        for tab in tabs {
            if unread { _ = cx.model[Sessions].unseen.insert(tab, ()) } else { _ = cx.model[Sessions].unseen.remove(&tab) }
        }
        shown::settle(cx);
        Ok(Done {}.into())
    }
}

/// The tabs, for whoever watches one without an agent.
pub struct Tabs;
impl activity::Tabs for Tabs {
    fn look(&self, see: &See<'_>, tab: TabId) -> Option<activity::Tab> {
        let row = see.model[Sessions].tab(tab).ok().filter(|_| agents::may_see(see, tab))?;
        let is = Is::Agent { started: false, taken_over: true, muted: false, other_account: false, atlas: agents::is_atlas(see.model, tab) };
        let mark = see.model[Sessions].dots.get(&tab).map_or(Mark::Quiet, |dot| dot.mark);
        Some(activity::Tab { mark, title: see.line(&row.title), target: Target::new(how_far(see, row.session), is) })
    }
}
fn how_far(see: &See<'_>, session: SessionId) -> Reach {
    let Caller::Agent { agent, .. } = see.who else { return Reach::AllLocal };
    let own = agents::tab_of(see.model, *agent).and_then(|tab| see.model[Sessions].tab(tab).ok()).map(|tab| tab.session);
    if own == Some(session) { Reach::OwnSession } else { policy::between(see.model, own.and_then(|own| project_of(see.model, own)), project_of(see.model, session)) }
}

pub(super) fn check(model: &Model) {
    let sessions = &model[Sessions];
    for (tab, _) in sessions.tabs.iter() {
        let dot = sessions.dots.get(tab).unwrap_or_else(|| panic!("nobody was told how {tab} is"));
        assert_eq!((dot.mark, dot.waits_for), dot_now(model, *tab), "{tab} is something else than everybody was told");
    }
    let is_there = |tab: &TabId| sessions.tabs.get(tab).is_some();
    assert!(sessions.reported.iter().all(|(tab, _)| is_there(tab)), "a closed tab still reports a conversation");
    assert!(sessions.dots.iter().map(|it| it.0).chain(sessions.unseen.iter().map(|it| it.0)).chain(sessions.asking.iter().map(|it| it.0)).all(is_there), "something is known of a tab that is gone");
}
