//! The bell says what happened. Independently, this machine's window may show it, play a sound, or both.

use std::time::Duration;

use super::{Sessions, agents, mark, project_of, shown, sidebar};
use crate::{
    activity::{self, Notice, Turn},
    engine::{Cx, Outcome, Step, Unasked, on},
    harness,
    launch::{self, Owner},
    model,
    settings::Settings,
    views::{self, See},
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::{ActivityState, Exit},
    agent::TurnEnd,
    caller::Caller,
    command::{
        agents::ActionItemState,
        desk::{Done, NoticeKind as Kind},
    },
    error::Refusal,
    id::{AgentId, JobId, SessionId, TabId, is_on_another_machine},
    message::{CallWhat, Notify},
    settings::{NoticeSound as Sound, NotifyBy, NotifyWhen},
    text::Line,
    view::{Asked, JobEnd, TabShows, ViewName},
};

const SECOND: Duration = Duration::from_secs(1);
const BURST: Duration = Duration::from_secs(5);
const REPEAT: Duration = Duration::from_secs(10);

fn plugin(what: &Notice) -> bool {
    matches!(what.by, Some(Caller::Plugin { .. })) || what.plugin.is_some() || what.kind == Kind::Plugin
}
/// Never consult the bell column. A sound may be the only thing the user wants.
pub(super) fn decide(what: &Notice, settings: &NotifyBy, looking: bool) -> (bool, Sound) {
    if what.kind == Kind::Job && what.ended == Some(JobEnd::Finished) || looking && settings.system != NotifyWhen::Always {
        return (false, Sound::None);
    }
    (settings.system != NotifyWhen::Never, if plugin(what) { Sound::None } else { settings.sound })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Paced {
    sounded: Option<Moment>,
    burst: Option<(Moment, u8, u8)>,
    recent: Vec<(Moment, Option<SessionId>, Option<JobId>)>,
}
impl Paced {
    /// No summary can point to an individual tab or carry its reply button.
    fn allows(&mut self, now: Moment, it: &mut Notify) -> bool {
        self.recent.retain(|(at, ..)| now.since(*at) < REPEAT);
        if self.recent.iter().any(|(_, session, job)| session.is_some() && *session == it.session || job.is_some() && *job == it.job) {
            return false;
        }
        let key = (now, it.session, it.job.clone());
        if it.shown {
            let (at, n, need) = self.burst.get_or_insert((now, 0, 0));
            if now.since(*at) >= BURST {
                (*at, *n, *need) = (now, 0, 0);
            }
            if *n == 3 {
                return false;
            }
            *n += 1;
            *need += u8::from(!matches!(it.kind, Kind::Finished));
            if *n == 3 {
                let text = match *need {
                    0 => "3 sessions finished".into(),
                    3 => "3 sessions need you".into(),
                    1 => "1 session needs you, 2 finished".into(),
                    n => format!("{n} sessions need you, 1 finished"),
                };
                *it = Notify {
                    kind: Kind::Finished,
                    title: Line::cleaned("Deckhand"),
                    body: Line::cleaned(&text),
                    session: None,
                    tab: None,
                    job: None,
                    agent: None,
                    ask: None,
                    item: None,
                    rev: None,
                    ..*it
                };
            }
        }
        if it.sound != Sound::None {
            if self.sounded.is_some_and(|at| now.since(at) < SECOND) {
                it.sound = Sound::None;
            } else {
                self.sounded = Some(now);
            }
        }
        if !it.shown && it.sound == Sound::None {
            return false;
        }
        if key.1.is_some() || key.2.is_some() {
            self.recent.push(key);
        }
        true
    }
}

/// Only an unambiguous local question has a reply button. The window returns these very ids in `ask.answer` or
/// `action_item.answer`: those commands, not the tab that has the keyboard by then, decide whether the answer still fits.
fn reply(see: &See<'_>, notice: &Notice, it: &mut Notify) {
    let Some(session) = it.session.filter(|session| session.machine.is_none()) else { return };
    let Some(tab) = it.tab.or_else(|| agents::tab_of(see.model, shown::main_agent(see.model, session)?)) else { return };
    let Some(agent) = agents::its(see.model, tab).map(|its| its.agent) else { return };
    if tab.machine.is_some() || agent.machine.is_some() || !activity::is_shown(see, agent) || !see.model[Sessions].tab(tab).is_ok_and(|row| row.session == session) {
        return;
    }
    let Some(its) = harness::started(see.model, agent) else { return };
    if !launch::runs_now(see.model, its.child) || notice.conversation.as_ref().is_some_and(|id| Some(id) != its.conversation.as_ref()) {
        return;
    }
    let views = views::build(see, &[ViewName::Confirmations, ViewName::Tabs]);
    let asks: Vec<_> = views.confirmations.iter().flat_map(|rows| rows.0.values()).filter(|row| row.tab == Some(tab)).collect();
    let Some(TabShows::Agent(row)) = views.tabs.as_ref().and_then(|tabs| tabs.0.get(&tab)).map(|row| &row.shows) else { return };
    let items: Vec<_> = row.action_items.iter().flatten().filter(|it| matches!(it.state, ActionItemState::Open(_))).collect();
    match (&asks[..], &items[..]) {
        ([row], []) if matches!(&row.asked,Asked::Question(q) if q.free_text) => it.ask = Some(row.ask),
        ([], [item]) if item.free_text => {
            it.item = Some(item.asked.item.clone());
            it.rev = Some(item.rev);
            it.agent = Some(agent);
        }
        _ => return,
    }
    it.tab = Some(tab);
}

fn label(what: &Notice) -> &'static str {
    match what.kind {
        Kind::Finished => "Finished",
        Kind::Waiting => "Waiting for you",
        Kind::Error => "Stopped with an error",
        Kind::Exited => "The program ended",
        Kind::Job if what.ended == Some(JobEnd::Failed) => "Job failed",
        Kind::Job => "A job needs you",
        Kind::Service => "A service needs you",
        Kind::Plugin => "Plugin notice",
        Kind::Agent => "An agent needs you",
    }
}
fn show(cx: &mut Cx<'_>, what: &Notice) {
    let Some(window) = cx.model.engine.window() else { return };
    let see = See { model: cx.model, who: &Caller::UserHere {}, client: None };
    let sessions = &cx.model[Sessions];
    let by = cx.model[Settings].notifies(what.kind);
    let looking = sessions.front.get(&window).is_some();
    let (shown, sound) = decide(what, &by, looking);
    if !shown && sound == Sound::None {
        return;
    }
    if what.session.is_some_and(|id| sidebar::is_hidden(cx.model, id) || cx.model[Sessions].session(id).is_ok_and(|it| it.is_atlas()) && !cx.model[Settings].atlas_notifies()) {
        return;
    }
    if what.by.is_none() && by.system != NotifyWhen::Always && what.tab.is_some_and(|tab| shown::is_seen(cx.model, tab)) {
        return;
    }
    // Notification Center may be visible on a locked screen. Keep the question itself and file paths out of it.
    let title = if let Some(Caller::Plugin { plugin }) = &what.by {
        format!("{plugin} · Deckhand")
    } else {
        let title = see.line(&what.title);
        if title.as_str().contains(['/', '\\']) { "Deckhand".into() } else { deckhand_files::secrets::hidden_in_a_prompt(title.as_str()).into_owned() }
    };
    let mut it = Notify {
        kind: what.kind,
        title: Line::cleaned(&title),
        body: Line::cleaned(label(what)),
        shown,
        in_front: by.system == NotifyWhen::Always,
        sound,
        session: what.session,
        tab: what.tab,
        job: what.job.clone(),
        agent: None,
        ask: None,
        item: None,
        rev: None,
    };
    if !plugin(what) {
        if shown && what.kind == Kind::Waiting && what.by.is_none() && !is_on_another_machine(what.tab) {
            reply(&see, what, &mut it);
        }
        let now = cx.now().mono;
        let pace = &mut cx.model[Sessions].pace;
        if pace.get(&()).is_none() {
            pace.insert((), Paced::default());
        }
        if !pace.change(&()).expect("just put there").allows(now, &mut it) {
            return;
        }
    }
    let _ = cx.begin(on::call(None, CallWhat::Notify(it)), Sent);
}
#[derive(Debug, Clone, PartialEq)]
struct Sent;
impl Step for Sent {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Sent {}

fn ring(cx: &mut Cx<'_>, tab: TabId, kind: Kind) {
    let Some(agent) = agents::its(cx.model, tab).map(|it| it.agent) else { return };
    let Some(its) = harness::started(cx.model, agent) else { return };
    let Ok(row) = cx.model[Sessions].tab(tab) else { return };
    if agents::is_atlas(cx.model, tab) && shown::main_agent(cx.model, row.session) == Some(agent) {
        return;
    }
    let what = Notice {
        session: Some(row.session),
        tab: Some(tab),
        project: project_of(cx.model, row.session),
        conversation: its.conversation.clone(),
        harness: Some(its.harness.clone()),
        ..Notice::new(kind, row.title.told())
    };
    activity::ring(cx, what);
}
fn changed(cx: &mut Cx<'_>, agent: AgentId, from: &ActivityState, to: &ActivityState, failed: bool) {
    let Some(tab) = agents::tab_of(cx.model, agent) else { return };
    let ended = match to {
        _ if failed => Some(TurnEnd::Failed),
        ActivityState::Idle(idle) => idle.after,
        _ => None,
    };
    let turn = Turn { ended, just_now: failed, asks: cx.model[Sessions].asking.get(&tab).is_some(), is_anothers: mark::is_anothers(cx.model, agent) };
    if let Some(kind) = activity::kind_of(from, to, turn)
        && (!failed || kind == Kind::Error)
    {
        ring(cx, tab, kind);
    }
}
pub(super) fn rings_on_exit(harness: &str, exit: Exit) -> bool {
    harness == "pi" || matches!(exit,Exit::Code(code) if !matches!(code,0|127))
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news.of() {
        Some(activity::News::Rang { notice, again: false, .. }) => show(cx, notice),
        Some(activity::News::Changed { agent, from, to }) => changed(cx, *agent, from, to, false),
        Some(activity::News::FailedTurn { agent, from }) => {
            if let Some((to, _)) = activity::does(cx.model, *agent) {
                changed(cx, *agent, from, &to, true);
            }
        }
        _ => {}
    }
    if let Some(launch::News::Over { child, owner: Owner::Tab(tab), exit: Some(exit) }) = news.of()
        && let Some(its) = agents::its(cx.model, *tab).and_then(|it| harness::started(cx.model, it.agent))
        && its.child == *child
        && rings_on_exit(its.harness.as_str(), *exit)
    {
        ring(cx, *tab, Kind::Exited);
    }
}
