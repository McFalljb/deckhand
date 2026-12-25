//! The bell: what happened while the user looked elsewhere.
//!
//! | Who | Says |
//! |---|---|
//! | whoever has something for the user | `ring` |
//! | whoever sees an agent do something else | `kind_of`, and then `ring` |
//! | whoever knows what the user looks at, before anybody hears of what they do there | `in_front` |
//! | whoever shows a banner or plays a sound | nothing: it hears `News::Rang` |
//!
//! What a plugin, an agent or a script posts comes through `posted`, under their own name.
//!
//! **Whose an entry is, `is_shown` says, and nothing else:** the view, `notice.list`, what both count as unread, and what somebody can
//! mark as read or clear are the rows that `shown` gives them.

#[cfg(test)]
pub(crate) mod proofs;

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    agent::TurnEnd,
    caller::Caller,
    command::desk::NoticeKind,
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, JobId, NoticeId, PluginId, ProjectId, ServiceId, SessionId, TabId},
    message::{Happened, NoticePosted},
    policy::Reach,
    text::{HarnessId, Line, Wall},
    view::{JobEnd, NoticeRow, NotificationsView},
};
use serde::{Deserialize, Serialize};

use super::{Activity, News};
use crate::{
    engine::Cx,
    limits::{NOTICE_POSTS_EVERY, NOTICES_MAX},
    model::{Model, place::Words},
    policy,
    views::{See, may_look},
};

/// Of a title and of a summary, in bytes. The bell is sent whole.
const TEXT_MAX: usize = 200;
/// The newest of a session or a job takes the place of its last one within this time. The core's own clock says so, as between two
/// posts: nobody sets that one, and with a restart nothing is the same again.
const REPLACES: Duration = Duration::from_secs(10);

/// What the bell has of one thing. `new` makes one, and whoever knows more fills it in. When it was, whether it is read and who
/// posted it, `ring` and `posted` say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: Words,
    pub session: Option<SessionId>,
    pub at: Wall,
    pub read: bool,
    /// The plugin, agent or script that posted it. `None`: Deckhand itself.
    pub by: Option<Caller>,
    pub summary: Option<Words>,
    pub conversation: Option<ConversationId>,
    pub tab: Option<TabId>,
    pub job: Option<JobId>,
    pub ended: Option<JobEnd>,
    pub service: Option<ServiceId>,
    pub plugin: Option<PluginId>,
    pub project: Option<ProjectId>,
    pub harness: Option<HarnessId>,
}
impl Notice {
    pub fn new(kind: NoticeKind, title: &str) -> Self {
        let (session, by, summary, conversation, tab, job, ended, service, plugin, project, harness) = Default::default();
        Self { kind, title: Words::new(title), session, at: Wall::at(0), read: false, by, summary, conversation, tab, job, ended, service, plugin, project, harness }
    }
    /// Whether both are of one session or one job, and of the same poster.
    fn is_of_the_same(&self, other: &Self) -> bool {
        self.by == other.by && (self.session.is_some() && self.session == other.session || self.job.is_some() && self.job == other.job)
    }
}

/// A tab that the user sees now.
#[derive(Debug, Clone, PartialEq)]
pub struct InFront {
    pub tab: TabId,
    pub session: SessionId,
    pub conversation: Option<ConversationId>,
}
impl InFront {
    /// Whether whoever sees the tab sees what this is about. (A conversation that was opened again is in another session and tab.)
    fn shows(&self, notice: &Notice) -> bool {
        notice.tab == Some(self.tab) || notice.tab.is_none() && notice.session == Some(self.session) || notice.conversation.is_some() && notice.conversation == self.conversation
    }
}

/// Something happened that the user may want to know. There is no entry for what they look at.
pub fn ring(cx: &mut Cx<'_>, notice: Notice) {
    let its = &cx.model.activity;
    if notice.by.is_none() && its.in_front.iter().any(|(_, tab)| tab.shows(&notice)) {
        return;
    }
    let now = cx.now();
    let notice = Notice { at: now.wall, read: false, title: short(&notice.title), summary: notice.summary.as_ref().map(short), ..notice };
    let is_lately = |at: &Moment| now.mono.since(*at) < REPLACES;
    let lately = its.rang.iter().rev().filter(|(_, at)| is_lately(at)).filter_map(|(id, _)| Some((*id, its.notices.get(id)?)));
    // (whether it is the same, too)
    let last = { lately }.find(|(_, it)| it.is_of_the_same(&notice)).map(|(id, it)| (id, (it.kind, it.ended) == (notice.kind, notice.ended)));
    let id = cx.new_id();
    let Activity { notices, rang, .. } = &mut cx.model.activity;
    last.iter().for_each(|(last, _)| _ = notices.remove(last));
    notices.insert(id, notice.clone());
    rang.insert(id, now.mono);
    if notices.len() > NOTICES_MAX {
        let oldest = *notices.iter().next().expect("there are some").0;
        notices.remove(&oldest);
    }
    rang.remove_each(|id, at| !is_lately(at) || notices.get(id).is_none());
    // (no program hears of what another one posted: they would answer each other for ever)
    if notice.by.is_none() {
        let line = |words: &Words| Line::cleaned(words.told());
        let summary = told_to_programs(&notice).map(line);
        cx.happened(Happened::NoticePosted(NoticePosted { kind: notice.kind, title: line(&notice.title), summary, session: notice.session, tab: notice.tab }));
    }
    cx.tell(News::Rang { id, notice: Box::new(notice), again: last.is_some_and(|(_, is_the_same)| is_the_same) });
}
/// The short form.
pub fn post(cx: &mut Cx<'_>, kind: NoticeKind, title: &str, session: Option<SessionId>) {
    ring(cx, Notice { session, ..Notice::new(kind, title) });
}
/// Whoever sends this command puts one into the bell, under their own name. (A restart of the core gives each a new turn.)
pub fn posted(cx: &mut Cx<'_>, notice: Notice) -> Result<(), Refusal> {
    let (now, by) = (cx.now().mono, cx.see().who.clone());
    let mut lately = cx.model.activity.posted.get(&()).cloned().unwrap_or_default();
    lately.retain(|(_, at)| now.since(*at) < NOTICE_POSTS_EVERY);
    if lately.iter().any(|(who, _)| *who == by) {
        return Err(Refusal::new(ErrorCode::RateLimited, "One notice in five seconds, and no more."));
    }
    lately.push((by.clone(), now));
    cx.model.activity.posted.insert((), lately);
    ring(cx, Notice { by: Some(by), ..notice });
    Ok(())
}
/// Who posted one lately, and when.
pub(super) type Posted = Vec<(Caller, Moment)>;

/// The last turn of an agent, for `kind_of`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Turn {
    /// How it ended, if somebody said so. Its `Activity` keeps that until another one begins.
    pub ended: Option<TurnEnd>,
    /// It ended only now, and not before work of its own that went on.
    pub just_now: bool,
    /// One of the agent's action items is open.
    pub asks: bool,
    /// Another agent started it and hears that it is done, and the user hasn't taken it over.
    pub is_anothers: bool,
}
/// The kind of notice for an agent that does something else than before, if it is worth one. **What it did before has to be
/// known:** the first word of an integration that is there again only says where its agent is. **A turn that failed says so when it
/// fails,** whatever still runs, and nothing more when that ends, too. (Atlas's own agent rings for nothing. Who has a program that
/// ended says that itself: `NoticeKind::Exited`.)
pub fn kind_of(from: &ActivityState, to: &ActivityState, turn: Turn) -> Option<NoticeKind> {
    use ActivityState as S;
    match (from, to) {
        (S::Unknown(_), _) | (S::NeedsUser(_), S::NeedsUser(_)) => None,
        (_, S::NeedsUser(_)) => Some(NoticeKind::Waiting),
        (_, S::Idle(_) | S::WaitingOnBackground(_)) if turn.ended == Some(TurnEnd::Failed) => turn.just_now.then_some(NoticeKind::Error),
        (S::Working(_) | S::WaitingOnBackground(_) | S::NeedsUser(_), S::Idle(_)) => match turn {
            Turn { ended: Some(TurnEnd::Question), .. } | Turn { asks: true, .. } => Some(NoticeKind::Waiting),
            Turn { is_anothers: true, .. } => None,
            _ => Some(NoticeKind::Finished),
        },
        _ => None,
    }
}

/// All that the user sees now, in whichever window or browser. What the bell has of it is read. With none of them in front:
/// nothing.
pub fn in_front(cx: &mut Cx<'_>, tabs: Vec<InFront>) {
    mark_read(cx, |_, notice| tabs.iter().any(|tab| tab.shows(notice)));
    let its = &mut cx.model.activity.in_front;
    its.remove_each(|tab, it| !tabs.iter().any(|now| now.tab == *tab && now == it));
    tabs.into_iter().for_each(|tab| {
        if its.get(&tab.tab).is_none() {
            its.insert(tab.tab, tab);
        }
    });
}
pub fn mark_read(cx: &mut Cx<'_>, which: impl Fn(NoticeId, &Notice) -> bool) {
    cx.model.activity.notices.change_each(|id, notice| notice.read |= which(*id, notice));
}
/// (Of what this core can't read nobody is shown anything. It goes when the user clears the bell.)
pub fn clear(cx: &mut Cx<'_>, which: impl Fn(NoticeId) -> bool) {
    let is_user = cx.caller.is_user();
    let notices = &mut cx.model.activity.notices;
    notices.remove_each(|id, _| which(*id));
    if is_user {
        notices.let_go_of(|_| true);
    }
}

/// One line, and no longer than there is room.
fn short(words: &Words) -> Words {
    let line = Line::cleaned(words.told());
    let text = line.as_str();
    if text.len() <= TEXT_MAX {
        return Words::new(text);
    }
    Words::new(&format!("{}…", text[..text.floor_char_boundary(TEXT_MAX - '…'.len_utf8())].trim_end()))
}
/// What a job found is the user's to read.
fn told_to_programs(notice: &Notice) -> Option<&Words> {
    notice.summary.as_ref().filter(|_| notice.job.is_none())
}

/// Whether whoever looks is told of an agent. **It stands in for `shown::is_shown`** (part 1), which also knows who reaches how far:
/// until then no agent hears of another one.
fn is_agent_shown(see: &See<'_>, agent: AgentId) -> bool {
    !matches!(see.who, Caller::Agent { agent: own, .. } if *own != agent)
}
/// Whether whoever looks is shown an entry. `may_look`: at something of this session or project, by how far it is from them.
///
/// The user is shown all, and only they what a plugin posted. What an agent said stays when it is gone, for them alone: whom
/// else it was for, nobody can tell any more.
fn is_shown(see: &See<'_>, it: &Notice, may_look: impl Fn(Option<SessionId>, Option<ProjectId>) -> bool) -> bool {
    let is_there = |agent| !matches!(policy::stands(see.model, agent), Err(None));
    see.who.is_user()
        || match &it.by {
            Some(Caller::Plugin { .. }) => false,
            Some(Caller::Agent { agent, .. }) if !is_there(agent) => false,
            Some(by) if by == see.who => true,
            Some(Caller::Agent { agent, .. }) if !is_agent_shown(see, *agent) => false,
            _ => may_look(it.session, it.project),
        }
}
fn row(see: &See<'_>, id: NoticeId, it: &Notice) -> NoticeRow {
    let summary = if see.who.is_user() { it.summary.as_ref() } else { told_to_programs(it) };
    NoticeRow {
        notice: id,
        kind: it.kind,
        title: see.line(&it.title),
        at: it.at,
        read: it.read,
        by: it.by.clone(),
        summary: summary.map(|words| see.line(words)),
        session: it.session,
        conversation: it.conversation.clone(),
        tab: it.tab,
        job: it.job.clone(),
        ended: it.ended,
        service: it.service.clone(),
        plugin: it.plugin.clone(),
        project: it.project,
        harness: it.harness.clone(),
    }
}
/// The entries that whoever looks is shown, newest first, and how many of these are unread.
pub fn shown(see: &See<'_>, may_look: impl Fn(Option<SessionId>, Option<ProjectId>) -> bool) -> NotificationsView {
    let theirs = see.model.activity.notices.iter().rev().filter(|(_, it)| is_shown(see, it, &may_look));
    let rows: Vec<_> = theirs.map(|(id, it)| row(see, *id, it)).collect();
    NotificationsView { unread: (rows.iter().filter(|row| !row.read).count() as u32).into(), rows }
}
/// The view. Whoever has one may look at everything here, so only what is on another machine is still asked about.
pub fn bell(see: &See<'_>) -> NotificationsView {
    shown(see, |session, project| {
        let is_away = session.is_some_and(|it| it.machine.is_some()) || project.is_some_and(|it| it.machine.is_some());
        !is_away || may_look(see, Reach::PairedMachines)
    })
}

pub(super) fn check(model: &Model) {
    let Activity { notices, rang, .. } = &model.activity;
    assert!(notices.len() <= NOTICES_MAX && rang.len() <= NOTICES_MAX, "the bell has {} entries, and knows when {} came", notices.len(), rang.len());
}
