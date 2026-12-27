//! Whom an entry of the bell is for, and the commands that ask it. The bell itself is `activity`'s.

use std::{cmp::Reverse, collections::BTreeSet};

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        CommandArgs,
        desk::{Done, NoticeClear, NoticeKind, NoticeList, NoticeListReply, NoticeMarkRead, NoticePost, PostedKind},
    },
    error::{ErrorCode, Refusal},
    id::{NoticeId, ProjectId, SessionId, is_on_another_machine},
    policy::Reach,
    text::Line,
    view::{NoticeRow, NotificationsView, ViewName},
    which::{NoticesOf, OrAll},
};

use super::Toolset;
use super::state::{Near, Of, none, target};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Handle, Outcome},
    model::place::Words,
    policy,
    views::{
        self, See, may_look,
        pages::{Page, Row},
    },
};

/// As many as are told if nobody says how many.
const AT_ONCE: usize = 20;

/// Whether somebody is shown an entry. **Nothing else says whose one is.** They are told of no more than `state.get` would tell them, but
/// for what the command is about, which the gate has let through: `about` is how far that is. `own`: the session that they are in.
///
/// The user is shown all, and only they what a plugin posted. What an agent or a script said stays when the agent is gone or the project
/// is off the list, for them alone: whom else it was for, nobody can tell any more.
pub fn shows<'a>(see: See<'a>, own: Option<SessionId>, about: Reach) -> impl Fn(&NoticeRow) -> bool + 'a {
    let near = Near::new(see, own);
    move |it| {
        // A ring names its machine in the caller, not in any of the row's scoped ids.
        if matches!(it.by, Some(Caller::UserElsewhere { .. })) && !may_look(&see, Reach::PairedMachines) {
            return false;
        }
        let is_there = |agent| !matches!(policy::stands(see.model, agent), Err(None));
        let is_listed = |project: ProjectId| is_on_another_machine(project) || near.projects().0.contains_key(&project);
        let is_near = || {
            let at = near.at(&Of { session: it.session, project: it.project, away: is_on_another_machine(it.clone()), ..Of::default() });
            at <= about || may_look(&see, at)
        };
        // (of an agent that they may not see they hear nothing at all, and once it is gone no other agent does)
        let is_of_a_hidden_one = |it: &NoticeRow| match it.tab.and_then(|tab| activity::in_tab(see.model, tab)) {
            Some(agent) => !activity::is_shown(&see, agent),
            None => matches!(see.who, Caller::Agent { .. }) && (it.harness.is_some() || it.conversation.is_some()),
        };
        see.who.is_user()
            || match &it.by {
                None => is_near() && !is_of_a_hidden_one(it),
                Some(Caller::Plugin { .. }) => false,
                Some(Caller::Agent { agent, .. }) if !is_there(agent) => false,
                Some(_) if !it.project.is_none_or(is_listed) => false,
                Some(by) if by == see.who => true,
                Some(Caller::Agent { agent, .. }) if !activity::is_shown(&see, *agent) => false,
                Some(_) => is_near(),
            }
    }
}
fn shown(see: &See<'_>, own: Option<SessionId>, about: Reach) -> NotificationsView {
    let rows: Vec<_> = activity::bell(see).filter(shows(*see, own, about)).collect();
    NotificationsView { unread: (rows.iter().filter(|row| !row.read).count() as u32).into(), rows }
}
/// The view. (Whoever has one may look at everything here, so it makes no difference where they are.)
pub fn bell(see: &See<'_>) -> NotificationsView {
    shown(see, None, Reach::OwnSession)
}
fn theirs(cx: &Cx<'_>, about: Reach) -> NotificationsView {
    shown(&cx.see(), cx.at().1, about)
}
/// Those of them that somebody means who changes something. That is about all of Deckhand here.
fn meant(cx: &Cx<'_>, which: impl Fn(&NoticeRow) -> bool) -> BTreeSet<NoticeId> {
    theirs(cx, Reach::AllLocal).rows.iter().filter(|row| which(row)).map(|row| row.notice).collect()
}

impl Row<Toolset> for NoticeRow {}
impl Handle<Toolset> for NoticeList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoticeListReply> {
        let NotificationsView { unread, rows } = theirs(cx, Reach::OwnSession);
        let mut reply = NoticeListReply { unread, notices: vec![], after: None };
        let limit = self.limit.map_or(AT_ONCE, |limit| limit.get() as usize);
        let mut page = Page::new(Self::NAME, &reply, self.after.map(Reverse), limit, false);
        reply.notices = page.rows(rows.into_iter().map(|row| (Reverse(row.notice), row)))?;
        reply.after = page.after().map(|Reverse(last)| last);
        Ok(reply.into())
    }
}

impl Handle<Toolset> for NoticeMarkRead {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let which = match self.which {
            OrAll::All(_) => meant(cx, |_| true),
            OrAll::This(NoticesOf::Notice(one)) => {
                let it = meant(cx, |row| row.notice == one);
                if it.is_empty() {
                    return Err(none(one));
                }
                it
            }
            OrAll::This(NoticesOf::Session(session)) => {
                // (a conversation that was opened again was in another session before)
                let views = views::build(&cx.see(), &[ViewName::Sessions, ViewName::Agents]);
                let its_own = views.sessions.and_then(|mut all| all.0.remove(&session)?.conversation);
                let agents = views.agents.unwrap_or_default().0.into_values().filter(|row| row.session == Some(session));
                let conversations: Vec<_> = agents.filter_map(|row| row.conversation).chain(its_own).collect();
                meant(cx, |row| row.session == Some(session) || row.conversation.as_ref().is_some_and(|it| conversations.contains(it)))
            }
        };
        activity::mark_read(cx, |id, _| which.contains(&id));
        Ok(Done {}.into())
    }
}

impl Handle<Toolset> for NoticeClear {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let which = meant(cx, |_| true);
        activity::clear(cx, |id| which.contains(&id));
        Ok(Done {}.into())
    }
}

impl Handle<Toolset> for NoticePost {
    /// A click on it leads to the session that it names.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let near = Near::of(cx);
        self.session.map_or(Ok(()), |session| near.session(session).map(drop))?;
        Ok(target(near.at(&Of { session: self.session, own: self.session.is_none(), ..Of::default() })))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if self.title.as_str().trim().is_empty() {
            return Err(Refusal::new(ErrorCode::BadArguments, "A notice needs a title."));
        }
        let kind = self.kind.map_or(NoticeKind::Finished, |kind: PostedKind| kind.into());
        let summary = self.summary.as_ref().map(Line::as_str).filter(|it| !it.trim().is_empty()).map(Words::new);
        // (when the session is gone nobody could tell any more)
        let project = Near::of(cx).project_of(self.session);
        activity::posted(cx, Notice { summary, session: self.session, project, ..Notice::new(kind, self.title.as_str()) })?;
        Ok(Done {}.into())
    }
}
