//! Comments on pages, apps, documents and changes. The session owns them, even after the source tab is gone.
//! `words` separates a pick from the user's words. `delivery` owns the offer for a prompt and its acknowledgement.

mod delivery;
#[cfg(test)]
pub(crate) mod proofs;
mod words;

use crate::{
    engine::{Cx, Handle, Now, Outcome, UnitNo, Warning},
    limits::{COMMENT_LABEL_BYTES_MAX, COMMENT_TEXT_BYTES_MAX, COMMENTS_MAX},
    model::{self, Domain, Model, rows::state},
    sessions::{self, Closes, InTabs, Kind, Sessions},
    views::See,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        agents::{CommentAdd, CommentClear, CommentDelete, CommentEdit, CommentKeep, CommentList, CommentListReply, CommentOn, CommentReply, CommentResolve, CommentRow, CommentSource},
        desk::{CommentsFate, Done},
    },
    error::{ErrorCode, Refusal},
    id::{CommentId, SessionId, TabId},
    policy::Reach,
    table::Table,
    text::{Line, Text},
    view::SessionRow,
};

state! {
    pub struct Comments {
        notes: Live<CommentId, Note>,
        offers: Live<SessionId, delivery::Offer>,
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Note {
    row: CommentRow,
    /// The unit of the last real edit is both the revision and what a close decision may cover.
    rev: UnitNo,
    crop: Option<delivery::Crop>,
}
#[derive(Debug)]
pub enum News {
    Changed(SessionId),
}
impl Domain for Comments {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        delivery::hear(cx, news);
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        model[Comments].offers.iter().filter_map(|(_, it)| it.until()).min()
    }
    fn due(cx: &mut Cx<'_>) {
        let now = cx.now().mono;
        cx.model[Comments].offers.remove_each(|_, it| it.until().is_some_and(|at| at <= now));
    }
    fn check(model: &Model) {
        let comments = &model[Comments];
        let mut counts = std::collections::BTreeMap::new();
        for (id, it) in comments.notes.iter() {
            let row = &it.row;
            assert_eq!(*id, row.comment);
            assert!(model[Sessions].session(row.session).is_ok());
            assert!(row.tab.is_none_or(|tab| model[Sessions].tab(tab).is_ok_and(|tab| tab.session == row.session)));
            let count = counts.entry(row.session).or_insert(0);
            *count += 1;
            assert!(*count <= COMMENTS_MAX);
            assert!(row.text.as_str().len() <= COMMENT_TEXT_BYTES_MAX && !row.text.as_str().trim().is_empty());
            assert!(row.what.as_str().len() <= COMMENT_LABEL_BYTES_MAX);
            assert_eq!(row.has_crop, it.crop.is_some());
        }
        for (session, offer) in comments.offers.iter() {
            assert!(model[Sessions].session(*session).is_ok());
            offer.check(model, *session);
        }
    }
}
impl Comments {
    fn of(&self, session: SessionId) -> impl Iterator<Item = &Note> {
        self.notes.iter().map(|(_, it)| it).filter(move |it| it.row.session == session)
    }
    fn note(&self, id: CommentId) -> Result<&Note, Refusal> {
        self.notes.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such comment."))
    }
    fn add(cx: &mut Cx<'_>, row: CommentRow, crop: Option<delivery::Crop>) -> Outcome<CommentReply> {
        let session = row.session;
        if cx.model[Comments].of(session).count() >= COMMENTS_MAX {
            let oldest = cx.model[Comments].of(session).find(|it| it.row.resolved).map(|it| it.row.comment);
            let oldest = oldest.ok_or_else(|| Refusal::new(ErrorCode::QueueFull, format!("{COMMENTS_MAX} comments are waiting. Send or clear some first.")))?;
            cx.model[Comments].notes.remove(&oldest);
        }
        let comment = row.comment;
        let rev = cx.unit();
        cx.model[Comments].notes.insert(comment, Note { row, rev, crop });
        cx.tell(News::Changed(session));
        Ok(CommentReply { comment }.into())
    }
    fn edit(cx: &mut Cx<'_>, id: CommentId, change: impl FnOnce(&mut CommentRow)) -> Outcome<Done> {
        let note = cx.model[Comments].note(id)?;
        let mut row = note.row.clone();
        change(&mut row);
        if row != note.row {
            let rev = cx.unit();
            let session = row.session;
            let note = cx.model[Comments].notes.change(&id).unwrap();
            (note.row, note.rev) = (row, rev);
            cx.tell(News::Changed(session));
        }
        Ok(Done {}.into())
    }
}

/// The view reads the queue itself, so an edit that doesn't change the count sends no spurious delta.
pub fn in_sessions(see: &See<'_>, sessions: &mut Table<SessionId, SessionRow>) {
    for (_, it) in see.model[Comments].notes.iter() {
        if !it.row.resolved
            && let Some(session) = sessions.0.get_mut(&it.row.session)
        {
            session.unsent_comments += 1;
        }
    }
}
fn own_session(cx: &Cx<'_>) -> Option<SessionId> {
    let (tab, session) = cx.at();
    session.or_else(|| Some(cx.model[Sessions].tab(tab?).ok()?.session))
}
fn target(cx: &Cx<'_>, session: SessionId) -> Result<Target, Refusal> {
    if !sessions::may_see_session(&cx.see(), session) {
        return Err(Refusal::new(ErrorCode::NotFound, "There is no such session."));
    }
    let own = own_session(cx);
    let project = |id| sessions::project_of(cx.model, id);
    let at = match own {
        Some(id) if id == session => Reach::OwnSession,
        Some(id) if project(id).is_some() && project(id) == project(session) => Reach::SameProject,
        _ => Reach::AllLocal,
    };
    Ok(Target::new(at, Is::Thing { started: false, taken_over: false }))
}
fn about(cx: &Cx<'_>, comment: CommentId) -> Result<Target, Refusal> {
    target(cx, cx.model[Comments].note(comment)?.row.session)
}
fn destination(cx: &Cx<'_>, session: Option<SessionId>, tab: Option<TabId>) -> Result<SessionId, Refusal> {
    if let Some(tab) = tab {
        let owner = cx.model[Sessions].tab(tab)?.session;
        if session.is_some_and(|it| it != owner) {
            return Err(Refusal::new(ErrorCode::NotFound, "This session has no such tab."));
        }
        Ok(owner)
    } else {
        sessions::meant(cx, session)
    }
}
fn new_row(cx: &mut Cx<'_>, session: SessionId, tab: Option<TabId>, source: CommentSource, text: Text) -> CommentRow {
    CommentRow {
        comment: cx.new_id(),
        number: 0,
        session,
        tab,
        source,
        text,
        what: Line::new("").unwrap(),
        resolved: false,
        has_crop: false,
        path: None,
        line: None,
        end_line: None,
        hunk: None,
        shortened: None,
    }
}
impl Handle<Comments> for CommentAdd {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CommentReply> {
        let (source, tab) = match &self.on {
            CommentOn::Window(_) if self.session.is_none() => return Err(Refusal::new(ErrorCode::BadArguments, "Say which session this pick is for.")),
            CommentOn::Window(_) => (CommentSource::Window, None),
            CommentOn::Tab(it) => match cx.model[Sessions].tab(it.tab)?.kind {
                Kind::App => (CommentSource::App, Some(it.tab)),
                Kind::Browser => (CommentSource::Page, Some(it.tab)),
                _ => return Err(Refusal::new(ErrorCode::BadArguments, "This isn't a page or an app.")),
            },
            CommentOn::Code(it) if matches!(cx.model[Sessions].tab(it.tab)?.kind, Kind::Doc | Kind::Changes) => (CommentSource::Code, Some(it.tab)),
            CommentOn::Code(_) => return Err(Refusal::new(ErrorCode::BadArguments, "This isn't a document or changes tab.")),
        };
        let session = destination(cx, self.session, tab)?;
        cx.model[Sessions].session(session)?;
        if sessions::main_agent(cx.model, session).is_none() {
            return Err(Refusal::new(ErrorCode::Unsupported, "This session has no agent for comments."));
        }
        let text = words::text(&self.text)?;
        let mut row = new_row(cx, session, tab, source, text);
        let mut crop = None;
        match self.on {
            CommentOn::Tab(it) => {
                row.what = words::label(it.what.as_str());
                crop = it.crop.map(delivery::Crop::read);
                row.has_crop = crop.is_some();
            }
            CommentOn::Code(it) => words::code(&mut row, it),
            CommentOn::Window(it) => row.what = words::inspect(it)?,
        }
        Comments::add(cx, row, crop)
    }
}
impl Handle<Comments> for CommentEdit {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.comment)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let text = words::text(&self.text)?;
        Comments::edit(cx, self.comment, |row| row.text = text)
    }
}
impl Handle<Comments> for CommentResolve {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.comment)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        Comments::edit(cx, self.comment, |row| row.resolved = self.resolved)
    }
}
impl Handle<Comments> for CommentDelete {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.comment)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let session = cx.model[Comments].note(self.comment)?.row.session;
        cx.model[Comments].notes.remove(&self.comment);
        cx.tell(News::Changed(session));
        Ok(Done {}.into())
    }
}
impl Handle<Comments> for CommentClear {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(cx, self.session)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model[Comments].offers.remove(&self.session);
        if !cx.model[Comments].notes.remove_each(|_, it| it.row.session == self.session).is_empty() {
            cx.tell(News::Changed(self.session));
        }
        Ok(Done {}.into())
    }
}
impl Handle<Comments> for CommentList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(cx, destination(cx, self.session, self.tab)?)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CommentListReply> {
        let session = destination(cx, self.session, self.tab)?;
        let mut comments = vec![];
        for (i, it) in cx.model[Comments].of(session).enumerate() {
            if self.tab.is_some() && self.tab != it.row.tab {
                continue;
            }
            let mut row = cx.see().all(it.row.clone());
            row.number = i as u32 + 1;
            row.shortened = (row.text != it.row.text).then_some(true);
            comments.push(row);
        }
        Ok(CommentListReply { comments }.into())
    }
}
impl Handle<Comments> for CommentKeep {
    fn run(self, _: &mut Cx<'_>) -> Outcome<Done> {
        // The close question lives in the client. Keeping the tab needs no further action in the core.
        Ok(Done {}.into())
    }
}

/// The first check can be followed by other questions. Only `let_go`, in the actual close unit, may act.
pub struct InClosing;
fn closes_note(closes: &Closes, row: &CommentRow) -> bool {
    closes.session == Some(row.session) || row.tab.is_some_and(|tab| closes.tabs.contains(&tab))
}
impl InTabs for InClosing {
    fn lost(&self, cx: &Cx<'_>, closes: &Closes) -> Result<Option<Warning>, Refusal> {
        let these: Vec<_> = cx.model[Comments].notes.iter().filter(|(_, it)| !it.row.resolved && closes_note(closes, &it.row)).collect();
        let Some((_, first)) = these.first() else {
            return Ok(None);
        };
        let decided = closes.comments.filter(|_| these.iter().all(|(_, it)| it.rev <= closes.after));
        let count = these.len();
        let words = if count == 1 { "A comment there wasn't sent to its agent".into() } else { format!("{count} comments there weren't sent to their agent") };
        match decided {
            None => Err(Refusal::new(ErrorCode::UnsentComments, format!("{words}."))),
            Some(CommentsFate::Send) if closes.session.is_some() => Err(Refusal::new(ErrorCode::NotNow, "The agent ends with its session. Send the comments before you close it, or drop them.")),
            Some(CommentsFate::Send) => {
                delivery::ready(cx, first.row.session)?;
                Ok(None)
            }
            Some(CommentsFate::Drop) if cx.caller.is_user() => Ok(None),
            Some(CommentsFate::Drop) => Ok(Some(Warning::new(&these.iter().map(|(id, _)| *id).collect::<Vec<_>>(), format!("{words}, and would be lost.")))),
        }
    }
    fn let_go(&self, cx: &mut Cx<'_>, closes: &Closes) {
        if let Some(session) = closes.session {
            cx.model[Comments].notes.remove_each(|_, it| it.row.session == session);
            cx.model[Comments].offers.remove(&session);
            return;
        }
        let Some(session) = cx.model[Comments].notes.iter().find(|(_, it)| closes_note(closes, &it.row)).map(|(_, it)| it.row.session) else {
            return;
        };
        match closes.comments {
            Some(CommentsFate::Send) => delivery::closing(cx, session, &closes.tabs),
            Some(CommentsFate::Drop) => {
                cx.model[Comments].notes.remove_each(|_, it| !it.row.resolved && it.rev <= closes.after && closes_note(closes, &it.row));
            }
            None => {}
        }
        cx.model[Comments].notes.change_each(|_, it| {
            if closes_note(closes, &it.row) {
                it.row.tab = None;
            }
        });
        cx.tell(News::Changed(session));
    }
}

#[cfg(test)]
impl Comments {
    pub(crate) fn waiting(&self) -> usize {
        self.notes.len()
    }
}
#[cfg(test)]
pub(crate) fn comment(cx: &mut Cx<'_>, tab: TabId) {
    let session = cx.model[Sessions].tab(tab).unwrap().session;
    let row = new_row(cx, session, Some(tab), CommentSource::Page, "note".parse().unwrap());
    let _ = Comments::add(cx, row, None).unwrap();
}
#[cfg(test)]
pub(crate) fn edit(cx: &mut Cx<'_>, tab: TabId) {
    let now = cx.unit();
    cx.model[Comments].notes.change_each(|_, it| {
        if it.row.tab == Some(tab) {
            it.rev = now;
        }
    });
}
