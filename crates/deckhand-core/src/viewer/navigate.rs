//! The position belongs to the tab, not the pane. A jump also tells the client that can scroll it.

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        desk::Done,
        files::{DocGoto, DocScroll, DocViewSource, DocWrap},
    },
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    message::{CallWhat, GoTo},
    number::Positive,
    policy::Reach,
    text::Heading,
    view::DocView,
};
use serde::{Deserialize, Serialize};

use super::{Page, Viewer, changes::THING};
use crate::{
    engine::{Cx, Handle, Outcome, Step, Unasked, on},
    model::place::Place,
    sessions::{self, Kind, Sessions},
    workspace::{self, For},
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Position {
    pub line: Option<Positive>,
    pub column: Option<Positive>,
    pub anchor: Option<Heading>,
}
impl Position {
    pub fn go(self, cx: &mut Cx<'_>, tab: TabId) {
        let page = cx.model[Viewer].pages.change(&tab).expect("an open page");
        page.position = self.clone();
        let Self { line, column, anchor } = self;
        let link = if cx.caller.is_user() { cx.link() } else { None };
        let _ = cx.begin(on::call(link, CallWhat::GoTo(GoTo { tab, line, column, anchor })), Told(tab));
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Told(TabId);
impl Step for Told {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Told {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Viewer].pages.get(&self.0).is_some()
    }
}

pub(super) fn target(cx: &Cx<'_>, session: Option<SessionId>, file: &Place) -> Result<Target, Refusal> {
    let mut at = workspace::reach(cx.model, cx.caller, file, For::Read)?.at;
    if let Some(session) = session {
        let row = cx.model[Sessions].session(session)?;
        let own = Some(session) == cx.at().1;
        if row.is_atlas() && !own && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user opens a file in Atlas's session."));
        }
        if !sessions::may_see_session(&cx.see(), session) {
            return Err(Refusal::new(ErrorCode::NotFound, "There is no such session."));
        }
        if own && at == Reach::SameProject {
            at = Reach::OwnSession;
        } else if !own && !cx.caller.is_user() {
            let there = workspace::worked_in(cx.model, session).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "The session has no folder."))?;
            at = at.max(workspace::reach(cx.model, cx.caller, there, For::List)?.at);
        }
    }
    Ok(Target::new(at, THING))
}
pub(super) fn page<'a>(cx: &'a Cx<'_>, tab: TabId) -> Result<(SessionId, &'a Page), Refusal> {
    let row = cx.model[Sessions].tab(tab)?;
    if row.kind != Kind::Doc {
        return Err(Refusal::new(ErrorCode::NotFound, "This tab shows no document."));
    }
    let page = cx.model[Viewer].pages.get(&tab).ok_or_else(|| Refusal::new(ErrorCode::Stale, "This document is no longer there."))?;
    Ok((row.session, page))
}
pub(super) fn about(cx: &Cx<'_>, tab: TabId, view: DocView) -> Result<Target, Refusal> {
    let (session, page) = page(cx, tab)?;
    if page.view != view {
        return Err(Refusal::new(ErrorCode::WrongKind, "The tab doesn't show that kind of document."));
    }
    target(cx, Some(session), &page.file)
}
impl Handle<Viewer> for DocGoto {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.tab, DocView::Editor)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        Position { line: Some(self.line), column: self.column, anchor: None }.go(cx, self.tab);
        Ok(Done {}.into())
    }
}
impl Handle<Viewer> for DocScroll {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.tab, DocView::Page)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if self.line.is_some() == self.anchor.is_some() {
            return Err(Refusal::new(ErrorCode::BadArguments, "Say either a line or a heading."));
        }
        Position { line: self.line, column: None, anchor: self.anchor }.go(cx, self.tab);
        Ok(Done {}.into())
    }
}
impl Handle<Viewer> for DocViewSource {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.tab, DocView::Page)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model[Viewer].pages.change(&self.tab).expect("just checked").source = self.source;
        Ok(Done {}.into())
    }
}
impl Handle<Viewer> for DocWrap {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.tab, DocView::Editor)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let tab = self.tab;
        cx.model[Viewer].pages.change(&tab).expect("just checked").wrap = Some(self.on);
        if !matches!(cx.caller, Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. }) {
            let _ = cx.begin(on::window(tab, self), Told(tab));
        }
        Ok(Done {}.into())
    }
}
