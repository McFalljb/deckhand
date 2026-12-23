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

use gpui_kit::{App, Context, EventEmitter, FocusHandle, KeyBinding, Subscription, Window, actions};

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
    /// What can be done with a thing, at the pointer.
    Menu,
    /// A row being edited in place, on a page or inside a form.
    InlineEdit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Overlay {
    pub id: OverlayId,
    pub kind: OverlayKind,
    /// It holds a draft that closing would lose.
    pub dirty: bool,
    /// The user cannot leave it now: something in it has to end first.
    pub held: bool,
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
    /// This layer cannot be left now, so nothing closed. Escape is for what has the keyboard in it.
    Held(OverlayId),
}

/// What closing a layer as saved did.
#[must_use = "a blocked commit leaves the layer open"]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CommitOutcome {
    Committed,
    /// This layer above it still holds a draft, so nothing closed: save or leave that one first.
    BlockedByChild(OverlayId),
    NotOpen,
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

    /// The topmost layer above `id` that holds a draft: what stops `id` from being committed.
    pub fn dirty_child(&self, id: OverlayId) -> Option<OverlayId> {
        let i = self.position(id)?;
        self.layers[i + 1..].iter().rfind(|l| l.dirty).map(|l| l.id)
    }

    /// Whether leaving `id` would lose a draft. Cancelling an inline edit is what discards its own,
    /// so only the ones above it count.
    fn loses_draft(&self, id: OverlayId) -> bool {
        self.dirty_child(id).is_some() || self.layers.iter().any(|l| l.id == id && l.dirty && l.kind != OverlayKind::InlineEdit)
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
        self.layers.push(Overlay { id, kind, dirty: false, held: false });
        self.check();
        id
    }

    pub fn set_dirty(&mut self, id: OverlayId, dirty: bool) {
        if let Some(i) = self.position(id) {
            self.layers[i].dirty = dirty;
        }
    }

    /// It cannot be left by the user until it is let go. Its owner can still end it: `commit`, `dismiss`.
    pub fn set_held(&mut self, id: OverlayId, held: bool) {
        if let Some(i) = self.position(id) {
            self.layers[i].held = held;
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
    /// first when that would lose a draft.
    pub fn request_close(&mut self, id: OverlayId) -> EscapeOutcome {
        let Some(i) = self.position(id) else { return EscapeOutcome::Unhandled };
        let inline = self.layers[i].kind == OverlayKind::InlineEdit;
        if let Some(held) = self.layers[i..].iter().rfind(|l| l.held) {
            return EscapeOutcome::Held(held.id);
        }
        if self.loses_draft(id) {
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
        if self.layers.iter().any(|l| l.held && l.id >= id) {
            self.discard = None; // it was let be left when it was asked
            return None;
        }
        self.close(id);
        Some(id)
    }

    /// Closes `id` because its work is saved. That says nothing about the drafts above it, such as a
    /// row still being edited in a form, so one of those blocks it.
    pub fn commit(&mut self, id: OverlayId) -> CommitOutcome {
        match self.dirty_child(id) {
            Some(child) => CommitOutcome::BlockedByChild(child),
            None if self.close(id) => CommitOutcome::Committed,
            None => CommitOutcome::NotOpen,
        }
    }

    /// Takes out this one layer, whatever it holds, and leaves the ones above it: its owner is done
    /// with it, or gone. A question about a draft that went with it goes too.
    pub fn dismiss(&mut self, id: OverlayId) -> Option<Overlay> {
        let layer = self.layers.remove(self.position(id)?);
        self.discard = self.discard.filter(|d| self.loses_draft(*d));
        self.check();
        Some(layer)
    }

    /// Closes `id` and everything above it, whatever they hold.
    fn close(&mut self, id: OverlayId) -> bool {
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
    focus_lost: Option<Subscription>,
}

impl EventEmitter<OverlayEvent> for Overlays {}

impl Overlays {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { stack: OverlayStack::default(), focus: HashMap::new(), discard_focus: LayerFocus { handle: cx.focus_handle(), restore: None }, focus_lost: None }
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
        self.focus_lost.get_or_insert_with(|| cx.on_focus_lost(window, Self::keep_focus));
        id
    }

    /// What had the keyboard is not drawn any more, as when a tab in a layer changes what the layer shows:
    /// the topmost layer has it then, or Escape would not reach it.
    fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.stack.discard.map(|_| &self.discard_focus.handle);
        let Some(layer) = asked.or_else(|| self.focus_handle(self.stack.top()?.id)).cloned() else { return };
        let near = window.focus_lost_restore_target(cx).filter(|near| layer.contains(near, window));
        window.focus(&near.unwrap_or(layer), cx);
        window.defer(cx, |window, _| window.refresh()); // (GPUI draws nothing for a focus that moves here)
    }

    pub fn set_dirty(&mut self, id: OverlayId, dirty: bool, cx: &mut Context<Self>) {
        if self.stack.is_open(id) && self.stack.is_dirty(id) != dirty {
            self.stack.set_dirty(id, dirty);
            cx.notify();
        }
    }

    /// As its owner draws it: nothing is drawn again for it.
    pub(crate) fn set_held(&mut self, id: OverlayId, held: bool) {
        self.stack.set_held(id, held);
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

    /// Closes a layer whose work is saved, unless a layer above it holds a draft.
    pub fn commit(&mut self, id: OverlayId, window: &mut Window, cx: &mut Context<Self>) -> CommitOutcome {
        self.change(Some(id), window, cx, |stack| stack.commit(id))
    }

    /// Takes out this one layer, whatever it holds, and nothing above it: its owner is done with it, or
    /// was dropped while it was open. The focus moves only if it was in there, to somewhere that is
    /// still drawn. (One the user leaves: [`Self::request_close`], which asks about a draft.)
    pub fn dismiss(&mut self, id: OverlayId, window: &mut Window, cx: &mut Context<Self>) {
        let above = self.stack.position(id).and_then(|i| self.stack.layers.get(i + 1)).map(|l| l.id);
        let asked = self.stack.discard;
        let (Some(layer), Some(gone)) = (self.stack.dismiss(id), self.focus.remove(&id)) else { return };
        if asked.is_some() {
            if self.stack.discard.is_none() {
                if let Some(handle) = self.discard_focus.restore.take() {
                    let target = if handle.is_rendered(window) && !gone.handle.contains(&handle, window) {
                        Some(handle)
                    } else {
                        gone.restore.clone().filter(|h| h.is_rendered(window) && !gone.handle.contains(h, window)).or_else(|| self.stack.top().and_then(|top| self.focus_handle(top.id).cloned()))
                    };
                    if let Some(target) = target {
                        window.focus(&target, cx);
                    }
                }
            } else if self.discard_focus.restore.as_ref().is_some_and(|h| !h.is_rendered(window) || gone.handle.contains(h, window)) {
                self.discard_focus.restore =
                    gone.restore.clone().filter(|h| h.is_rendered(window) && !gone.handle.contains(h, window)).or_else(|| self.stack.top().and_then(|top| self.focus_handle(top.id).cloned()));
            }
        }
        if let Some(above) = above.and_then(|id| self.focus.get_mut(&id)) {
            above.restore = gone.restore;
        } else if self.stack.discard.is_none() && window.focused(cx).is_none_or(|f| !f.is_rendered(window) || gone.handle.contains(&f, window)) {
            let restore = gone.restore.filter(|h| h.is_rendered(window) && !gone.handle.contains(h, window));
            if let Some(handle) = restore.or_else(|| self.focus_handle(self.stack.top()?.id).cloned()) {
                window.focus(&handle, cx);
            }
        }
        cx.emit(OverlayEvent::Closed { id, kind: layer.kind, committed: false });
        cx.notify();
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
                let target = self.discard_focus.restore.take().filter(|h| h.is_rendered(window)).or_else(|| self.stack.top().and_then(|top| self.focus_handle(top.id).cloned()));
                if let Some(handle) = target {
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

    use super::{CommitOutcome::*, EscapeOutcome::*, OverlayKind::*, *};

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
        for kind in [Modal, Sheet, Confirm, Palette, Menu] {
            let mut stack = OverlayStack::default();
            let id = stack.open(kind);
            stack.set_dirty(id, true);
            stack.set_dirty(id, false); // edited back to what was saved
            assert_eq!(stack.escape(), Closed(id));
        }
    }

    #[test]
    fn a_layer_that_is_held_is_left_by_nobody_but_its_owner() {
        let mut stack = OverlayStack::default();
        let (page, form) = (stack.open(Sheet), stack.open(Modal));
        stack.set_dirty(form, true);
        stack.set_held(form, true);
        assert_eq!((stack.escape(), stack.request_close(form), stack.request_close(page)), (Held(form), Held(form), Held(form)));
        assert_eq!((stack.layers().len(), stack.discard_prompt()), (2, None), "and nothing is asked");
        // what is over it is left as ever
        let over = stack.open(Confirm);
        assert_eq!((stack.escape(), stack.escape()), (Closed(over), Held(form)));
        stack.set_held(form, false);
        assert_eq!(stack.escape(), ConfirmDiscard(form));
        stack.set_held(form, true); // while the question is there
        assert_eq!((stack.confirm_discard(), stack.discard_prompt(), stack.is_open(form)), (None, None, true));
        assert_eq!(stack.commit(form), Committed);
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

    #[test]
    fn a_form_is_not_committed_over_a_row_still_being_edited() {
        let mut stack = OverlayStack::default();
        let form = stack.open(Modal);
        let row = stack.open(InlineEdit);
        stack.set_dirty(row, true);
        assert_eq!(stack.commit(form), BlockedByChild(row));
        assert!(stack.is_open(form) && stack.is_dirty(row));
        assert_eq!(stack.commit(row), Committed);
        // A row opened and not typed in has nothing to lose.
        stack.open(InlineEdit);
        assert_eq!(stack.commit(form), Committed);
        assert!(stack.layers().is_empty());
        assert_eq!(stack.commit(form), NotOpen);
    }

    #[test]
    fn a_layer_whose_owner_is_gone_takes_its_question_with_it() {
        let mut stack = OverlayStack::default();
        let form = stack.open(Modal);
        let row = stack.open(InlineEdit);
        stack.set_dirty(row, true);
        assert_eq!(stack.request_close(form), ConfirmDiscard(form));
        assert!(stack.dismiss(row).is_some());
        assert_eq!(stack.discard_prompt(), None);
        assert_eq!(stack.escape(), Closed(form));
    }

    /// Every sequence of 5 operations over up to 3 layers. Escape touches the topmost layer only,
    /// and a draft is lost only by "Discard", or with the very layer that was committed, cancelled
    /// or replaced as an inline edit, or whose owner went away.
    #[test]
    fn no_sequence_loses_a_draft_silently() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Op {
            Open(OverlayKind),
            Dirty(usize),
            Hold(usize),
            Escape,
            Close(usize),
            Discard,
            Commit(usize),
            Dismiss(usize),
        }
        const OPS: [Op; 15] = [
            Op::Open(Modal),
            Op::Open(InlineEdit),
            Op::Dirty(0),
            Op::Dirty(1),
            Op::Dirty(2),
            Op::Hold(0),
            Op::Hold(1),
            Op::Escape,
            Op::Close(0),
            Op::Close(1),
            Op::Discard,
            Op::Commit(0),
            Op::Commit(1),
            Op::Dismiss(0),
            Op::Dismiss(1),
        ];

        let (mut reached, mut commits) = (HashSet::new(), HashSet::new());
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
                        Op::Dirty(i) | Op::Hold(i) | Op::Close(i) | Op::Commit(i) | Op::Dismiss(i) if at(i).is_none() => continue,
                        Op::Dirty(i) => {
                            stack.set_dirty(at(i).unwrap(), true);
                            None
                        }
                        Op::Hold(i) => {
                            stack.set_held(at(i).unwrap(), true);
                            None
                        }
                        Op::Close(i) => Some(stack.request_close(at(i).unwrap())),
                        Op::Escape => Some(stack.escape()),
                        Op::Discard => {
                            stack.confirm_discard();
                            None
                        }
                        Op::Commit(i) => {
                            let outcome = stack.commit(at(i).unwrap());
                            match outcome {
                                BlockedByChild(child) => {
                                    assert!(before.is_dirty(child) && Some(child) > at(i), "{path:?} {op:?}");
                                    assert_eq!((stack.layers(), stack.discard), (before.layers(), before.discard), "{path:?} {op:?}");
                                }
                                Committed => assert_eq!(stack.layers(), &before.layers()[..i], "{path:?} {op:?}"),
                                NotOpen => panic!("{path:?} {op:?}"),
                            }
                            commits.insert(std::mem::discriminant(&outcome));
                            None
                        }
                        Op::Dismiss(i) => {
                            stack.dismiss(at(i).unwrap());
                            let others: Vec<Overlay> = before.layers().iter().copied().filter(|l| Some(l.id) != at(i)).collect();
                            assert_eq!(stack.layers(), others, "{path:?} {op:?}");
                            None
                        }
                    };
                    let path: Vec<Op> = path.iter().copied().chain([op]).collect();
                    stack.check();
                    for lost in before.layers().iter().filter(|l| l.dirty && !stack.is_open(l.id)) {
                        let meant = match op {
                            Op::Discard => before.discard_prompt().is_some(),
                            Op::Commit(i) | Op::Dismiss(i) => at(i) == Some(lost.id),
                            Op::Close(i) => at(i) == Some(lost.id) && lost.kind == InlineEdit,
                            Op::Escape | Op::Open(InlineEdit) => before.top() == Some(lost) && lost.kind == InlineEdit,
                            _ => false,
                        };
                        assert!(meant, "{path:?} lost {lost:?}");
                    }
                    for kept in before.layers().iter().filter(|l| l.held && !stack.is_open(l.id)) {
                        let by_its_owner = matches!(op, Op::Commit(_) | Op::Dismiss(_)) || op == Op::Open(InlineEdit) && kept.kind == InlineEdit;
                        assert!(by_its_owner, "{path:?} left {kept:?}");
                    }
                    if op == Op::Escape {
                        let kept = before.layers().len().saturating_sub(1);
                        assert_eq!(stack.layers().get(..kept), before.layers().get(..kept), "{path:?} changed a layer below the top");
                        assert_eq!(outcome == Some(Unhandled), before.layers().is_empty(), "{path:?}");
                    }
                    if let Some(outcome) = outcome {
                        reached.insert(std::mem::discriminant(&outcome));
                    }
                    if op == Op::Discard
                        && let Some(asked) = before.discard_prompt()
                    {
                        assert_eq!(stack.is_open(asked), before.layers().iter().any(|l| l.held && l.id >= asked), "{path:?}");
                        assert_eq!(stack.discard_prompt(), None, "{path:?}");
                    }
                    next.push((stack, path));
                }
            }
            frontier = next;
        }
        assert_eq!((reached.len(), commits.len()), (6, 2), "some outcomes were never exercised");
    }
}
