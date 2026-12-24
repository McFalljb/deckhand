//! Closing a tab: nothing typed is lost unasked, and its program has ended before the tab is gone.

use std::time::Duration;

use deckhand_protocol::{
    activity::Exit,
    authority::{Is, Target},
    command::{
        desk::{DocDecision, Done, TabClose, UnsavedFate},
        files::{DocInTab, DocState, DocStateReply, DocTarget},
    },
    error::Refusal,
    id::{DocId, TabId},
    policy::Reach,
};

use super::News;
use crate::{
    docs,
    engine::{Cx, Handle, Outcome, Step, Warning, on},
    terminal,
};

const STOP_WAIT: Duration = Duration::from_secs(10);
/// (It comes in the same turn.)
const SAVE_WAIT: Duration = Duration::from_secs(1);

impl Handle for TabClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        cx.model.sessions.tab(self.tab)?;
        let harmless = self.warns(cx).is_none() && cx.model.docs.lost_with(self.tab).is_none();
        Ok(Target { harmless, ..Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }) })
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let tab = cx.model.sessions.tab(self.tab).ok()?;
        let program = cx.model.terminal.running(tab.child()?)?;
        Some(Warning::new(&(tab.child, program), format!("{program} still runs in {}, and ends with it.", tab.title)))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let closing = Closing { tab: self.tab, unsaved: self.unsaved.unwrap_or_default() };
        if !cx.model.docs.is_shown_in(self.tab) {
            return closing.go(cx);
        }
        // The window sends what was typed and isn't here yet, and then answers.
        cx.wait(on::window(self.tab, DocState { target: DocTarget::Tab(DocInTab { tab: self.tab }) }), closing)
    }
}

/// The window has sent all that was typed.
#[derive(Debug, Clone)]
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
/// Its text is in its file.
#[derive(Debug, Clone)]
struct Saved(Closing, DocId);
impl Step for Saved {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came??;
        self.0.go(cx)
    }
}
/// The program has ended.
#[derive(Debug, Clone)]
struct Stopped(Closing);
impl Step for Stopped {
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
        if let Some(doc) = cx.model.docs.lost_with(self.tab)
            && docs::decided(cx, doc, &self.unsaved)? == UnsavedFate::Save
        {
            docs::save(cx, doc)?;
            return cx.wait(on::word(SAVE_WAIT), Saved(self, doc));
        }
        let child = cx.model.sessions.tab(self.tab)?.child();
        if let Some(child) = child.filter(|child| cx.model.terminal.running(*child).is_some()) {
            terminal::stop(cx, child);
            return cx.wait(on::word(STOP_WAIT), Stopped(self));
        }
        docs::let_go(cx, self.tab);
        cx.model.sessions.tabs.remove(&self.tab);
        cx.model.sessions.exits.remove(&self.tab);
        cx.tell(News::TabClosed(self.tab));
        Ok(Done {}.into())
    }
}

pub(super) fn program_ended(cx: &mut Cx<'_>, tab: TabId, exit: &Exit) {
    cx.end(exit, |step: &Stopped| step.0.tab == tab);
}
pub(super) fn text_saved(cx: &mut Cx<'_>, doc: DocId, how: Result<(), Refusal>) {
    cx.end(&how, |step: &Saved| step.1 == doc);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::testing::{Desk, Heard::*, Someone, finished},
        model::place::Place,
        sessions::Tab,
    };
    use deckhand_holder_wire::ChildKey;
    use deckhand_protocol::{command::desk::ConfirmAccept, error::ErrorCode, id::SessionId, message::Final, text::Line, view::ViewName};

    const TAB: u64 = 1;
    fn child() -> ChildKey {
        ChildKey::new(5).unwrap()
    }
    fn types(desk: &mut Desk, text: &str, rev: u32) {
        desk.does(|cx| cx.model.docs.put(DocId::here(1), Place::new("/w/a.md").unwrap(), text, rev, TabId::here(TAB)));
    }
    fn exits(desk: &mut Desk) {
        desk.does(|cx| terminal::exited(cx, child(), Exit::Code(0)));
    }

    /// Up to the window's answer about the text: the user has agreed to end npm, and to save what was there at `rev`.
    fn agreed(rev: u32) -> (Desk, Someone) {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Tabs]);
        desk.does(|cx| {
            cx.model.terminal.put(child(), "npm");
            cx.model.sessions.put(TabId::here(TAB), Tab { session: SessionId::here(1), title: Line::new("site").unwrap(), child: Some(5) });
        });
        types(&mut desk, "typed", 3);
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: rev.into(), then: UnsavedFate::Save }]);
        desk.asks(&mut window, TabClose { tab: TabId::here(TAB), comments: None, unsaved });
        let Asks(ask, words, Some(token)) = desk.answer(&mut window) else { panic!() };
        assert!(words.contains("npm still runs in site"), "{words}");
        desk.asks(&mut window, ConfirmAccept { ask, token });
        let said: Vec<_> = desk.heard(&mut window);
        let [Done, Called(call)] = said[..] else { panic!("{said:?}") };
        let state = r#"{"doc":"doc_1","path":"/w/a.md","rev":3,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":5}"#;
        desk.answers(&window, call, Final::ok::<DocState>(&serde_json::from_str(state).unwrap()));
        (desk, window)
    }
    fn tabs(window: &Someone) -> usize {
        window.views.views().tabs.as_ref().unwrap().0.len()
    }

    #[test]
    fn a_tab_closes_when_its_text_is_saved_and_its_program_has_ended() {
        let (mut desk, mut window) = agreed(3);
        assert_eq!(desk.there.0.borrow().files["/w/a.md"], b"typed");
        assert!(desk.heard(&mut window).is_empty() && desk.model().terminal.is_stopping(child()) && tabs(&window) == 1);
        exits(&mut desk);
        assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Done), 0));
    }

    #[test]
    fn a_text_that_moved_on_is_asked_about_again() {
        let (mut desk, mut window) = agreed(2);
        assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Refused(ErrorCode::UnsavedChanges)), 1));
        assert!(desk.there.0.borrow().files.is_empty());
    }

    #[test]
    fn what_is_typed_while_the_program_ends_is_not_lost() {
        let (mut desk, mut window) = agreed(3);
        types(&mut desk, "typed more", 4);
        exits(&mut desk);
        assert_eq!((desk.answer(&mut window), tabs(&window)), (finished(Refused(ErrorCode::UnsavedChanges)), 1));
    }

    #[test]
    fn a_text_that_cant_be_saved_stays_unsaved() {
        let mut desk = Desk::new();
        types(&mut desk, "typed", 3);
        desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        desk.does(|cx| docs::save(cx, DocId::here(1)).unwrap());
        assert!(desk.model().docs.lost_with(TabId::here(TAB)).is_some());
        desk.there.0.borrow_mut().trouble = None;
        desk.does(|cx| docs::save(cx, DocId::here(1)).unwrap());
        assert!(desk.model().docs.lost_with(TabId::here(TAB)).is_none());
    }
}
