//! The commands of the bell that ask how far something is from whoever sends them. The bell itself is `activity`'s.

use std::cmp::Reverse;

use deckhand_protocol::{
    authority::{About, Is, Target, row},
    command::{
        CommandArgs,
        desk::{Done, NoticeKind, NoticeList, NoticeListReply, NoticeMarkRead, NoticePost, PostedKind},
    },
    error::{ErrorCode, Refusal},
    text::Line,
    view::{NoticeRow, ViewName},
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
};

/// As many as are told if nobody says how many.
const AT_ONCE: u32 = 20;

impl Handle for NoticeList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoticeListReply> {
        let near = Near::of(cx);
        let who = near.see.who;
        // (nobody is told of more than `state.get` would tell them, but what they posted themselves is theirs)
        let is_told = |row: &NoticeRow| who.is_user() || row.by.as_ref() == Some(who) || near.may_look(near.how_far(row.session, row.project));
        let theirs: Vec<_> = activity::bell(&near.see).rows.into_iter().filter(is_told).collect();
        let mut reply = NoticeListReply { unread: (theirs.iter().filter(|row| !row.read).count() as u32).into(), notices: vec![], after: None };
        let limit = self.limit.filter(|limit| *limit > 0).unwrap_or(AT_ONCE);
        let mut page = Page::new(Self::NAME, &reply, self.after.map(Reverse), limit as usize);
        reply.notices = page.rows(theirs.into_iter().map(|row| (Reverse(row.notice), row)));
        reply.after = page.after().map(|Reverse(last)| last);
        Ok(reply.into())
    }
}

impl Handle for NoticeMarkRead {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        match self.which {
            OrAll::All(_) => _ = activity::mark_read(cx, |_, _| true),
            OrAll::This(NoticesOf::Notice(one)) if activity::mark_read(cx, |id, _| id == one) => {}
            OrAll::This(NoticesOf::Notice(one)) => return Err(none(one)),
            OrAll::This(NoticesOf::Session(session)) => {
                // (a conversation that was opened again was in another session before)
                let agents = build(&cx.see(), &[ViewName::Agents]).agents.unwrap_or_default();
                let conversations: Vec<_> = agents.0.into_values().filter(|row| row.session == Some(session)).filter_map(|row| row.conversation).collect();
                activity::mark_read(cx, |_, it| it.session == Some(session) || it.conversation.as_ref().is_some_and(|it| conversations.contains(it)));
            }
        }
        Ok(Done {}.into())
    }
}

impl Handle for NoticePost {
    /// A click on it leads to the session that it names.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let near = Near::of(cx);
        let at = self.session.map_or(Ok(near.own()), |session| near.session(session).map(|_| near.how_far(Some(session), None)))?;
        // (the table is about to say so itself: `33ef5ec36`)
        Ok(if row(Self::NAME).about == About::Itself { Target::new(at, Is::Itself) } else { target(at) })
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
