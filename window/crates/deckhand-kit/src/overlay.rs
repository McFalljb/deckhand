//! What Escape does, and who gets it.
//!
//! [`OverlayStack`] is the whole rule, with no UI in it: one ordered stack of open layers. Escape
//! acts on the topmost layer only. An inline edit is cancelled before the form around it closes; a
//! form with unsaved changes asks before it closes, and Escape on that question keeps the form.
//!
//! [`Overlays`] is that stack as a GPUI entity. It also moves the keyboard focus into a layer as it
//! opens and back as it closes. The shells draw from it and send it [`DismissOverlay`], so a panel
//! never handles Escape itself: whichever layer is focused when the key arrives, the topmost acts.

use std::collections::HashMap;

use gpui_kit::{App, Context, EventEmitter, FocusHandle, KeyBinding, Window, actions};

actions!(deckhand_kit, [DismissOverlay]);

/// The key context of every overlay shell.
pub(crate) const CONTEXT: &str = "DeckhandOverlay";

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", DismissOverlay, Some(CONTEXT))]);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct OverlayId(u64);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OverlayKind {
    Modal,
    Sheet,
    Confirm,
    Palette,
    /// A row being edited in place, on a page or inside a form.
    InlineEdit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Overlay {
    pub id: OverlayId,
    pub kind: OverlayKind,
    /// It holds a draft that closing would lose.
    pub dirty: bool,
}

/// What a request to leave the topmost layer did.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EscapeOutcome {
    /// Nothing was open: the key belongs to the page.
    Unhandled,
    /// The inline edit ended without saving. The layer around it is untouched.
    CancelledInlineEdit(OverlayId),
    Closed(OverlayId),
    /// The layer has unsaved changes: it stays, and "Discard changes?" is now on top of it.
    ConfirmDiscard(OverlayId),
    /// "Discard changes?" was answered with no.
    KeptEditing(OverlayId),
}

/// The open layers, bottom first, and at most one "Discard changes?" above them all.
#[derive(Clone, Default, Debug)]
pub struct OverlayStack {
    layers: Vec<Overlay>,
    discard: Option<OverlayId>,
    last_id: u64,
}

impl OverlayStack {
    pub fn layers(&self) -> &[Overlay] {
        &self.layers
    }

    pub fn top(&self) -> Option<&Overlay> {
        self.layers.last()
    }

    pub fn is_open(&self, id: OverlayId) -> bool {
        self.position(id).is_some()
    }

    pub fn is_dirty(&self, id: OverlayId) -> bool {
        self.layers.iter().any(|l| l.id == id && l.dirty)
    }

    /// The layer whose unsaved changes the user is being asked about.
    pub fn discard_prompt(&self) -> Option<OverlayId> {
        self.discard
    }

    fn position(&self, id: OverlayId) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    /// Opens a layer on top. An unanswered "Discard changes?" is taken back, keeping the draft, and
    /// an inline edit replaces the one beside it: one row is edited at a time.
    pub fn open(&mut self, kind: OverlayKind) -> OverlayId {
        self.discard = None;
        if kind == OverlayKind::InlineEdit && self.top().is_some_and(|l| l.kind == kind) {
            self.layers.pop();
        }
        self.last_id += 1;
        let id = OverlayId(self.last_id);
        self.layers.push(Overlay { id, kind, dirty: false });
        self.check();
        id
    }

    pub fn set_dirty(&mut self, id: OverlayId, dirty: bool) {
        if let Some(i) = self.position(id) {
            self.layers[i].dirty = dirty;
        }
    }

    /// Escape: acts on the topmost layer only.
    pub fn escape(&mut self) -> EscapeOutcome {
        match (self.discard, self.top()) {
            (Some(id), _) => {
                self.discard = None;
                EscapeOutcome::KeptEditing(id)
            }
            (None, Some(top)) => self.request_close(top.id),
            (None, None) => EscapeOutcome::Unhandled,
        }
    }

    /// The close button, Cancel, or a click outside `id`: leaves it and everything above it, asking
    /// first when any of them holds a draft. Cancelling an inline edit is what discards its draft,
    /// so that never asks.
    pub fn request_close(&mut self, id: OverlayId) -> EscapeOutcome {
        let Some(i) = self.position(id) else { return EscapeOutcome::Unhandled };
        let inline = self.layers[i].kind == OverlayKind::InlineEdit;
        let above = if inline { i + 1 } else { i };
        if self.layers[above..].iter().any(|l| l.dirty) {
            self.discard = Some(id);
            self.check();
            return EscapeOutcome::ConfirmDiscard(id);
        }
        self.close(id);
        if inline { EscapeOutcome::CancelledInlineEdit(id) } else { EscapeOutcome::Closed(id) }
    }

    /// "Discard" on the question: closes the layer it asked about, and everything above it.
    pub fn confirm_discard(&mut self) -> Option<OverlayId> {
        let id = self.discard?;
        self.close(id);
        Some(id)
    }

    /// Closes `id` and everything above it without asking: its draft was saved, or is gone.
    pub fn close(&mut self, id: OverlayId) -> bool {
        let Some(i) = self.position(id) else { return false };
        self.layers.truncate(i);
        self.discard = self.discard.filter(|d| self.is_open(*d));
        self.check();
        true
    }

    /// Holds after every change: ids ascend from bottom to top, and a question is about an open
    /// layer that has a draft to lose in it or above it.
    fn check(&self) {
        debug_assert!(self.layers.is_sorted_by(|a, b| a.id < b.id), "overlay ids out of order: {:?}", self.layers);
        debug_assert!(self.discard.is_none_or(|id| self.is_open(id)), "a discard question about a closed overlay: {self:?}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayEvent {
    /// A layer is gone. `committed`: its owner closed it after saving, rather than the user leaving.
    Closed { id: OverlayId, kind: OverlayKind, committed: bool },
}

struct LayerFocus {
    handle: FocusHandle,
    restore: Option<FocusHandle>,
}

/// A window's overlays: create one per window and pass it to every overlay shell.
pub struct Overlays {
    stack: OverlayStack,
    focus: HashMap<OverlayId, LayerFocus>,
    discard_focus: LayerFocus,
}

impl EventEmitter<OverlayEvent> for Overlays {}

impl Overlays {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { stack: OverlayStack::default(), focus: HashMap::new(), discard_focus: LayerFocus { handle: cx.focus_handle(), restore: None } }
    }

    pub fn stack(&self) -> &OverlayStack {
        &self.stack
    }

    pub fn is_open(&self, id: OverlayId) -> bool {
        self.stack.is_open(id)
    }

    /// Opens a layer and focuses it. To start in a field, focus that field after this.
    pub fn open(&mut self, kind: OverlayKind, window: &mut Window, cx: &mut Context<Self>) -> OverlayId {
        let id = self.change(None, window, cx, |stack| stack.open(kind));
        let handle = cx.focus_handle();
        let restore = window.focused(cx);
        window.focus(&handle, cx);
        self.focus.insert(id, LayerFocus { handle, restore });
        id
    }

    pub fn set_dirty(&mut self, id: OverlayId, dirty: bool, cx: &mut Context<Self>) {
        if self.stack.is_open(id) && self.stack.is_dirty(id) != dirty {
            self.stack.set_dirty(id, dirty);
            cx.notify();
        }
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> EscapeOutcome {
        self.change(None, window, cx, OverlayStack::escape)
    }

    pub fn request_close(&mut self, id: OverlayId, window: &mut Window, cx: &mut Context<Self>) -> EscapeOutcome {
        self.change(None, window, cx, |stack| stack.request_close(id))
    }

    pub fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<OverlayId> {
        self.change(None, window, cx, OverlayStack::confirm_discard)
    }

    /// Closes a layer whose work is saved.
    pub fn commit(&mut self, id: OverlayId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.change(Some(id), window, cx, |stack| stack.close(id))
    }

    /// The focus handle of an open layer: its shell tracks it.
    pub(crate) fn focus_handle(&self, id: OverlayId) -> Option<&FocusHandle> {
        self.focus.get(&id).map(|f| &f.handle)
    }

    pub(crate) fn discard_focus_handle(&self) -> &FocusHandle {
        &self.discard_focus.handle
    }

    /// Runs one change of the stack, then reports what closed and puts the focus where it belongs.
    fn change<R>(&mut self, committed: Option<OverlayId>, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut OverlayStack) -> R) -> R {
        let before = self.stack.clone();
        let result = f(&mut self.stack);

        match (before.discard, self.stack.discard) {
            (None, Some(_)) => {
                self.discard_focus.restore = window.focused(cx);
                window.focus(&self.discard_focus.handle, cx);
            }
            (Some(_), None) => {
                if let Some(handle) = self.discard_focus.restore.take() {
                    window.focus(&handle, cx);
                }
            }
            _ => {}
        }
        // Top first, so the focus ends where it was before the lowest closed layer opened.
        for layer in before.layers.iter().rev().filter(|l| !self.stack.is_open(l.id)) {
            if let Some(handle) = self.focus.remove(&layer.id).and_then(|f| f.restore) {
                window.focus(&handle, cx);
            }
            cx.emit(OverlayEvent::Closed { id: layer.id, kind: layer.kind, committed: committed == Some(layer.id) });
        }
        cx.notify();
        result
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{EscapeOutcome::*, OverlayKind::*, *};

    #[test]
    fn escape_cancels_the_inline_edit_before_the_form() {
        let mut stack = OverlayStack::default();
        let form = stack.open(Modal);
        let row = stack.open(InlineEdit);
        stack.set_dirty(row, true); // typed, not saved: cancelling is what drops it
        assert_eq!(stack.escape(), CancelledInlineEdit(row));
        assert!(stack.is_open(form));
        assert_eq!(stack.escape(), Closed(form));
        assert_eq!(stack.escape(), Unhandled);
    }

    #[test]
    fn a_dirty_form_asks_and_escape_on_the_question_keeps_it() {
        let mut stack = OverlayStack::default();
        let form = stack.open(Modal);
        stack.set_dirty(form, true);
        assert_eq!(stack.escape(), ConfirmDiscard(form));
        assert_eq!((stack.is_open(form), stack.discard_prompt()), (true, Some(form)));
        assert_eq!(stack.escape(), KeptEditing(form));
        assert_eq!((stack.is_dirty(form), stack.discard_prompt()), (true, None));

        assert_eq!(stack.escape(), ConfirmDiscard(form));
        assert_eq!(stack.confirm_discard(), Some(form));
        assert!(stack.layers().is_empty());
    }

    #[test]
    fn a_clean_form_closes_directly() {
        for kind in [Modal, Sheet, Confirm, Palette] {
            let mut stack = OverlayStack::default();
            let id = stack.open(kind);
            stack.set_dirty(id, true);
            stack.set_dirty(id, false); // edited back to what was saved
            assert_eq!(stack.escape(), Closed(id));
        }
    }

    #[test]
    fn closing_a_form_with_a_draft_above_it_asks() {
        let mut stack = OverlayStack::default();
        let sheet = stack.open(Sheet);
        let form = stack.open(Modal);
        stack.set_dirty(form, true);
        assert_eq!(stack.request_close(sheet), ConfirmDiscard(sheet));
        assert_eq!(stack.confirm_discard(), Some(sheet));
        assert!(stack.layers().is_empty());
        // The same for a row still being edited when the form's × is clicked.
        let form = stack.open(Modal);
        let row = stack.open(InlineEdit);
        stack.set_dirty(row, true);
        assert_eq!(stack.request_close(form), ConfirmDiscard(form));
    }

    /// Every sequence of 5 operations over up to 3 layers. Escape touches the topmost layer only,
    /// and nothing but "Discard", or cancelling an inline edit, ever loses a draft.
    #[test]
    fn no_sequence_loses_a_draft_silently() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Op {
            Open(OverlayKind),
            Dirty(usize),
            Escape,
            Close(usize),
            Discard,
        }
        const OPS: [Op; 9] = [Op::Open(Modal), Op::Open(InlineEdit), Op::Dirty(0), Op::Dirty(1), Op::Dirty(2), Op::Escape, Op::Close(0), Op::Close(1), Op::Discard];

        let mut reached = HashSet::new();
        let mut frontier = vec![(OverlayStack::default(), Vec::new())];
        for _ in 0..5 {
            let mut next = Vec::new();
            for (before, path) in &frontier {
                for op in OPS {
                    let mut stack: OverlayStack = before.clone();
                    let at = |i: usize| before.layers().get(i).map(|l| l.id);
                    let outcome = match op {
                        Op::Open(_) if before.layers().len() == 3 => continue,
                        Op::Open(kind) => {
                            stack.open(kind);
                            None
                        }
                        Op::Dirty(i) | Op::Close(i) if at(i).is_none() => continue,
                        Op::Dirty(i) => {
                            stack.set_dirty(at(i).unwrap(), true);
                            None
                        }
                        Op::Close(i) => Some(stack.request_close(at(i).unwrap())),
                        Op::Escape => Some(stack.escape()),
                        Op::Discard => {
                            stack.confirm_discard();
                            None
                        }
                    };
                    let path: Vec<Op> = path.iter().copied().chain([op]).collect();
                    stack.check();
                    let lost: Vec<&Overlay> = before.layers().iter().filter(|l| l.dirty && !stack.is_open(l.id)).collect();
                    let inline_only = lost.iter().all(|l| l.kind == InlineEdit);
                    assert!(lost.is_empty() || op == Op::Discard || inline_only, "{path:?} lost {lost:?}");
                    if op == Op::Escape {
                        let kept = before.layers().len().saturating_sub(1);
                        assert_eq!(stack.layers().get(..kept), before.layers().get(..kept), "{path:?} changed a layer below the top");
                        assert_eq!(outcome == Some(Unhandled), before.layers().is_empty(), "{path:?}");
                    }
                    if let Some(outcome) = outcome {
                        reached.insert(std::mem::discriminant(&outcome));
                    }
                    if op == Op::Discard && before.discard_prompt().is_some() {
                        assert!(!stack.is_open(before.discard_prompt().unwrap()), "{path:?}");
                    }
                    next.push((stack, path));
                }
            }
            frontier = next;
        }
        assert_eq!(reached.len(), 5, "some outcomes were never exercised");
    }
}
