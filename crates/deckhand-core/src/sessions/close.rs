//! Closing a tab: nothing typed is lost unasked, and its program has ended before the tab is gone.

use std::time::Duration;

use deckhand_protocol::{
    activity::Exit,
    authority::{Is, Target},
    command::{
        desk::{DocDecision, Done, TabClose},
        files::{DocInTab, DocState, DocStateReply, DocTarget},
    },
    error::Refusal,
    id::TabId,
    policy::Reach,
};

use super::News;
use crate::{
    docs,
    engine::{Cx, Handle, Outcome, Step},
    terminal,
};

const STOP_WAIT: Duration = Duration::from_secs(10);

impl Handle for TabClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        cx.model.sessions.tab(self.tab)?;
        let harmless = self.warns(cx).is_none() && cx.model.docs.lost_with(self.tab).is_none();
        Ok(Target { harmless, ..Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }) })
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<String> {
        let tab = cx.model.sessions.tab(self.tab).ok()?;
        let program = cx.model.terminal.running(tab.child()?)?;
        Some(format!("{program} still runs in {}, and ends with it.", tab.title))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let closing = Closing { tab: self.tab, unsaved: self.unsaved.unwrap_or_default() };
        if !cx.model.docs.is_shown_in(self.tab) {
            return closing.go(cx);
        }
        // The window sends what was typed and isn't here yet, and then answers.
        cx.ask_window(self.tab, DocState { target: DocTarget::Tab(DocInTab { tab: self.tab }) }, closing)
    }
}

/// The window has sent all that was typed.
#[derive(Debug)]
struct Closing {
    tab: TabId,
    unsaved: Vec<DocDecision>,
}
impl Step for Closing {
    type Came = DocStateReply;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<DocStateReply, Refusal>) -> Outcome<Done> {
        came?;
        self.go(cx)
    }
}
/// The program has ended.
#[derive(Debug)]
struct Stopping(Closing);
impl Step for Stopping {
    type Came = Exit;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Exit, Refusal>) -> Outcome<Done> {
        came?;
        self.0.go(cx)
    }
}

impl Closing {
    /// As far as it gets now. It looks at everything anew, so what was typed while the program ended isn't lost.
    fn go(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if let Some(doc) = cx.model.docs.lost_with(self.tab) {
            docs::settle(cx, doc, &self.unsaved)?;
        }
        let child = cx.model.sessions.tab(self.tab)?.child();
        if let Some(child) = child.filter(|child| cx.model.terminal.running(*child).is_some()) {
            terminal::stop(cx, child);
            return cx.wait(STOP_WAIT, Stopping(self));
        }
        docs::let_go(cx, self.tab);
        cx.model.sessions.tabs.remove(&self.tab);
        cx.model.sessions.exits.remove(&self.tab);
        cx.tell(News::TabClosed(self.tab));
        Ok(Done {}.into())
    }
}

pub(super) fn program_ended(cx: &mut Cx<'_>, tab: TabId, exit: &Exit) {
    cx.end(exit, |step: &Stopping| step.0.tab == tab);
}
