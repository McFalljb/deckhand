//! The commands of the bell that ask how far something is from whoever sends them. The bell itself is `activity`'s.

use std::{cmp::Reverse, collections::BTreeSet};

use deckhand_protocol::{
    authority::Target,
    command::{
        CommandArgs,
        desk::{Done, NoticeClear, NoticeKind, NoticeList, NoticeListReply, NoticeMarkRead, NoticePost, PostedKind},
    },
    error::{ErrorCode, Refusal},
    id::NoticeId,
    policy::Reach,
    text::Line,
    view::{NoticeRow, NotificationsView, ViewName},
    which::{NoticesOf, OrAll},
};

use super::{
    pages::Page,
    state::{Near, build, none, target},
};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Handle, Outcome},
    model::place::Words,
    views::may_look,
};

/// As many as are told if nobody says how many.
const AT_ONCE: u32 = 20;

/// What whoever asks is shown of the bell. They are told of no more than `state.get` would tell them, but for what the command is
/// about, which the gate has let through: `about` is how far that is.
fn theirs(cx: &Cx<'_>, about: Reach) -> NotificationsView {
    let near = Near::of(cx);
    activity::shown(&near.see, |session, project| {
        let at = near.how_far(session, project);
        at <= about || may_look(&near.see, at)
    })
}
/// Those of them that somebody means who changes something. That is about all of Deckhand here.
fn meant(cx: &Cx<'_>, which: impl Fn(&NoticeRow) -> bool) -> BTreeSet<NoticeId> {
    theirs(cx, Reach::AllLocal).rows.iter().filter(|row| which(row)).map(|row| row.notice).collect()
}

impl Handle for NoticeList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoticeListReply> {
        let NotificationsView { unread, rows } = theirs(cx, Reach::OwnSession);
        let mut reply = NoticeListReply { unread, notices: vec![], after: None };
        let limit = self.limit.filter(|limit| *limit > 0).unwrap_or(AT_ONCE);
        let mut page = Page::new(Self::NAME, &reply, self.after.map(Reverse), limit as usize);
        reply.notices = page.rows(rows.into_iter().map(|row| (Reverse(row.notice), row)));
        reply.after = page.after().map(|Reverse(last)| last);
        Ok(reply.into())
    }
}

impl Handle for NoticeMarkRead {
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
                let views = build(&cx.see(), &[ViewName::Sessions, ViewName::Agents]);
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

impl Handle for NoticeClear {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let which = meant(cx, |_| true);
        activity::clear(cx, |id| which.contains(&id));
        Ok(Done {}.into())
    }
}

impl Handle for NoticePost {
    /// A click on it leads to the session that it names.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let near = Near::of(cx);
        let at = self.session.map_or(Ok(near.own()), |session| near.session(session).map(|_| near.how_far(Some(session), None)))?;
        Ok(target(at))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if self.title.as_str().trim().is_empty() {
            return Err(Refusal::new(ErrorCode::BadArguments, "A notice needs a title."));
        }
        let kind = self.kind.map_or(NoticeKind::Finished, |kind: PostedKind| kind.into());
        let summary = self.summary.as_ref().map(Line::as_str).filter(|it| !it.trim().is_empty()).map(Words::new);
        activity::posted(cx, Notice { summary, session: self.session, ..Notice::new(kind, self.title.as_str()) })?;
        Ok(Done {}.into())
    }
}
