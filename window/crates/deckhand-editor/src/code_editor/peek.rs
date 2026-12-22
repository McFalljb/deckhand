//! The changes since HEAD in the editor: the marks beside the lines, from one to the next, and the
//! popover on one: what was there before, to put it back or to stage it.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use deckhand_kit::{Button, ControlSize, IconButton, IconName, KitThemeExt as _};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{GutterColumn, GutterDecoration, InputHitArea, OverviewRulerDecoration, OverviewRulerLane, RopeExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, EventEmitter, Focusable as _, Hsla, MouseButton, MouseDownEvent, SharedString, Window, anchored, deferred, div, point, px};

use super::CodeEditorView;
use crate::git_marks::{self, GitBase, GitMark, GitMarkKind, git_marks, lines_of};

/// The marks are worked out again this long after the last change (EDITOR_DIFF_DELAY).
const MARKS_DELAY: Duration = Duration::from_millis(250);
/// Of what was removed, the popover shows so many lines at most.
const OLD_LINES_MAX: usize = 500;
/// And so many at once.
const LINES_SEEN: usize = 12;

pub enum CodeEditorEvent {
    /// The user stages the change at the caret, or takes it out of the index: the file's text there is to
    /// be `now`, if it is still `was`.
    Index { was: String, now: String },
}

impl EventEmitter<CodeEditorEvent> for CodeEditorView {}

impl CodeEditorView {
    /// The file as git has it; None: no marks (it is in no repository, is new, or is no text there).
    pub fn set_git(&mut self, base: Option<GitBase>, cx: &mut Context<Self>) {
        if self.base.as_deref() != base.as_ref() {
            self.base = base.map(Arc::new);
            self.marks_now(Duration::ZERO, cx);
        }
    }

    /// Whether changes can be gone to: git has the file.
    pub fn has_git(&self) -> bool {
        self.base.is_some()
    }

    pub(super) fn marks_later(&mut self, cx: &mut Context<Self>) {
        self.close_peek(cx);
        self.marks_now(MARKS_DELAY, cx);
    }

    fn marks_now(&mut self, after: Duration, cx: &mut Context<Self>) {
        let Some(base) = self.base.clone() else {
            self.marks_task = None;
            self.peek = None;
            if !self.marks.is_empty() {
                self.marks.clear();
                self.show_marks(cx);
            }
            return;
        };
        let text = self.shown.clone();
        let wait = cx.background_executor().timer(after);
        self.marks_task = Some(cx.spawn(async move |this, cx| {
            wait.await;
            let of = text.clone();
            let marks = cx.background_executor().spawn(async move { git_marks(&base, &text.to_string()) }).await;
            let _ = this.update(cx, |this, cx| {
                // (staged, or committed: the popover is of the same lines, if they are a change still)
                let open = this.peek.and_then(|ix| this.marks.get(ix)).map(|m| m.lines.clone());
                this.peek = open.and_then(|lines| marks.iter().position(|m| m.lines == lines));
                (this.marks, this.marked) = (marks, of);
                this.show_marks(cx);
                cx.notify();
            });
        }));
    }

    pub(super) fn show_marks(&mut self, cx: &mut Context<Self>) {
        let marks: Vec<(Range<usize>, Hsla)> = {
            let status = &cx.theme().highlight_theme.style.status;
            let color = |mark: &GitMark| {
                let color = match mark.kind {
                    GitMarkKind::Added => status.created(cx),
                    GitMarkKind::Modified => status.modified(cx),
                    GitMarkKind::Removed => status.deleted(cx),
                };
                if mark.staged { color.opacity(0.4) } else { color }
            };
            self.marks.iter().map(|m| (m.bytes(&self.marked), color(m))).collect()
        };
        self.gutter.set(marks.iter().map(|(r, c)| GutterDecoration::new(r.clone()).with_color(*c)).collect(), cx);
        self.ruler.set(marks.into_iter().map(|(r, c)| OverviewRulerDecoration::new(r).with_lane(OverviewRulerLane::Left).with_color(c)).collect(), cx);
    }

    // ---- one change ----

    /// The marks are of the text that is here: what is done to one is done to the lines the user sees.
    fn marks_hold(&self) -> bool {
        self.marked == self.shown
    }

    /// The change the popover is on, else the one at the caret.
    fn change_here(&self, cx: &Context<Self>) -> Option<usize> {
        let row = self.cursor(cx).0 - 1;
        self.marks_hold().then(|| self.peek.or_else(|| self.marks.iter().position(|m| m.is_at(row)))).flatten()
    }

    /// The change whose popover is open.
    pub fn peeked(&self) -> Option<&GitMark> {
        self.marks.get(self.peek?)
    }

    /// Goes to the change after the caret, or before it, and shows what was there; round past the ends.
    pub fn step_change(&mut self, back: bool, cx: &mut Context<Self>) {
        let n = self.marks.len();
        if n == 0 {
            self.note = Some(if self.base.is_some() { "No changes since the last commit" } else { "Git has no earlier text of this file" }.into());
            return cx.notify();
        }
        let row = self.cursor(cx).0 - 1;
        let ix = match (self.peek, back) {
            (Some(ix), false) => (ix + 1) % n,
            (Some(ix), true) => (ix + n - 1) % n,
            (None, false) => self.marks.iter().position(|m| m.lines.start > row).unwrap_or(0),
            (None, true) => self.marks.iter().rposition(|m| m.lines.start < row && !m.lines.contains(&row)).unwrap_or(n - 1),
        };
        self.go_to(self.marks[ix].lines.start + 1, 1, cx);
        self.note = None;
        self.peek = self.marks_hold().then_some(ix);
        cx.notify();
    }

    pub(super) fn close_peek(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.peek.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Puts HEAD's lines back where the change is. An edit like any other: ⌘Z takes it back.
    pub fn revert_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((base, ix)) = self.base.clone().zip(self.change_here(cx)) else { return self.no_change(cx) };
        if self.editor.read(cx).is_composing() || self.doc.read(cx).sync().readonly() {
            return;
        }
        let op = git_marks::revert(&base, &self.shown.to_string(), &self.marks[ix]);
        self.close_peek(cx);
        self.editor.update(cx, |e, cx| {
            e.set_selected_range(op.at..op.end(), cx);
            e.replace(op.ins, window, cx);
            e.set_selected_range(op.at..op.at, cx);
        });
        self.absorb(None, window, cx);
    }

    /// Stages the change as it is here, saved or not; one that is staged goes out of the index.
    pub fn stage_change(&mut self, cx: &mut Context<Self>) {
        let Some((base, ix)) = self.base.clone().zip(self.change_here(cx)) else { return self.no_change(cx) };
        match (&base.index, git_marks::stage(&base, &self.shown.to_string(), &self.marks, ix)) {
            (Some(was), Some(now)) => cx.emit(CodeEditorEvent::Index { was: was.clone(), now }),
            _ => {
                self.note = Some("Git's index does not have this file: stage it in Changes".into());
                cx.notify();
            }
        }
    }

    fn no_change(&mut self, cx: &mut Context<Self>) {
        self.note = Some("There is no change at the cursor".into());
        cx.notify();
    }

    // ---- the popover ----

    /// A press on a mark opens its popover, and closes it again; it is no press on the text.
    pub(super) fn press_mark(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.editor.read(cx).hit_test(event.position).filter(|_| event.button == MouseButton::Left) else { return };
        let (InputHitArea::Gutter { column: Some(GutterColumn::Decorations), .. }, Some(row)) = (hit.area, hit.row) else { return };
        // where lines were removed at the end of a change, the change is meant
        let on = |m: &GitMark| m.lines.contains(&row);
        let Some(ix) = self.marks.iter().position(on).or_else(|| self.marks.iter().position(|m| m.is_at(row))).filter(|_| self.marks_hold()) else { return };
        cx.stop_propagation();
        self.peek = (self.peek != Some(ix)).then_some(ix);
        cx.notify();
    }

    /// Below the change, or above it where there is no room.
    pub(super) fn popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ix, base) = (self.peek?, self.base.as_ref()?);
        let mark = self.marks.get(ix)?;
        let (left, above, below, width) = {
            let editor = self.editor.read(cx);
            let rows = editor.visible_row_range()?;
            let last = mark.lines.end.max(mark.lines.start + 1) - 1;
            let row = editor.row_bounds(last.min(rows.end.saturating_sub(1)).min(self.marked.lines_len() - 1))?;
            if mark.lines.start >= rows.end || last < rows.start {
                return None; // scrolled away
            }
            let text = self.marked.line_start_offset(mark.lines.start.min(self.marked.lines_len() - 1));
            let left = editor.range_to_bounds(&(text..text)).map_or(row.left(), |b| b.left().max(row.left()));
            let below = if mark.kind == GitMarkKind::Removed && mark.lines.start < self.marked.lines_len() { row.top() } else { row.bottom() };
            let above = editor.row_bounds(mark.lines.start.max(rows.start)).map_or(below, |first| first.top());
            (left, above, below, row.right() - left)
        };
        let old = &lines_of(&base.head)[mark.old.clone()];
        let kit = cx.kit();
        let (p, spacing, typography, radius) = (kit.palette().clone(), kit.spacing().clone(), kit.typography().clone(), kit.radius_md());
        let what = match mark.kind {
            GitMarkKind::Added => "Added",
            GitMarkKind::Modified => "Changed",
            GitMarkKind::Removed => "Removed",
        };
        let n = self.marks.len();
        let place_of: SharedString = if n > 1 { format!("{} of {n}", ix + 1).into() } else { SharedString::default() };
        let staged = mark.staged;
        let tool = |id: &'static str, icon: IconName, label: &'static str, act: fn(&mut Self, &mut Window, &mut Context<Self>), cx: &mut Context<Self>| {
            IconButton::new(id, icon, label).size(ControlSize::Sm).on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle(cx), cx);
                act(this, window, cx);
            }))
        };
        let revert = tool("peek-revert", IconName::Undo2, "Put the old lines back", |this, window, cx| this.revert_change(window, cx), cx).disabled(self.doc.read(cx).sync().readonly());
        let stage: Button = if staged {
            tool("peek-stage", IconName::Minus, "Unstage this change", |this, _, cx| this.stage_change(cx), cx)
        } else {
            tool("peek-stage", IconName::Plus, "Stage this change", |this, _, cx| this.stage_change(cx), cx)
        };
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing.xxs))
            .pl(px(spacing.md))
            .pr(px(spacing.xs))
            .py(px(spacing.xxs))
            .text_size(px(typography.sm))
            .child(div().text_color(p.text.primary.hsla()).child(if staged { format!("{what}, staged") } else { what.to_owned() }))
            .child(div().flex_1().pl(px(spacing.xs)).text_color(p.text.muted.hsla()).child(place_of))
            .child(revert)
            .when(base.index.is_some(), |row| row.child(stage))
            .when(n > 1, |row| {
                row.child(tool("peek-previous", IconName::ChevronUp, "Previous change", |this, _, cx| this.step_change(true, cx), cx)).child(tool(
                    "peek-next",
                    IconName::ChevronDown,
                    "Next change",
                    |this, _, cx| this.step_change(false, cx),
                    cx,
                ))
            })
            .child(tool(
                "peek-close",
                IconName::Close,
                "Close",
                |this, _, cx| {
                    this.close_peek(cx);
                },
                cx,
            ));
        let more = old.len().saturating_sub(OLD_LINES_MAX);
        let lines = old.iter().take(OLD_LINES_MAX).map(|line| div().whitespace_nowrap().child(SharedString::from(if line.is_empty() { " ".to_owned() } else { line.replace('\t', "    ") })));
        let body = div()
            .id("peek-old")
            .overflow_scroll()
            .max_h(px(typography.mono * typography.line_height * LINES_SEEN as f32)) // kit-lint-allow: no-raw-size (so many lines of it, then it scrolls)
            .line_height(px(typography.mono * typography.line_height))
            .px(px(spacing.md))
            .py(px(spacing.xs))
            .border_t_1()
            .border_color(p.border.subtle.hsla())
            .bg(p.status.danger_subtle.hsla())
            .font_family(typography.mono_family.clone())
            .text_size(px(typography.mono))
            .text_color(p.text.primary.hsla())
            .children(lines)
            .when(more > 0, |body| body.child(div().text_color(p.text.muted.hsla()).child(format!("{more} more lines"))));
        let panel = div()
            .id("change-peek")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(spacing.xxl) * 8.) // kit-lint-allow: no-raw-size (its row of buttons and what they are about)
            .max_w(width - px(spacing.lg))
            .bg(p.bg.elevated.hsla())
            .border_1()
            .border_color(p.border.default.hsla())
            .rounded(radius)
            .shadow(vec![p.elevation.medium.to_box_shadow()])
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // (a press on a mark opens and closes it by itself)
                let on_a_mark = this.editor.read(cx).hit_test(event.position).is_some_and(|hit| matches!(hit.area, InputHitArea::Gutter { column: Some(GutterColumn::Decorations), .. }));
                if !on_a_mark {
                    this.close_peek(cx);
                }
            }))
            .child(head)
            .when(!old.is_empty(), |panel| panel.child(body));
        let line = px(typography.mono * typography.line_height);
        let height = ControlSize::Sm.height() + line * old.len().min(LINES_SEEN) as f32 + px(spacing.lg);
        let up = below + height > window.viewport_size().height;
        let (corner, at) = if up { (Anchor::BottomLeft, above) } else { (Anchor::TopLeft, below) };
        Some(deferred(anchored().anchor(corner).position(point(left, at)).snap_to_window_with_margin(px(spacing.sm)).child(panel)).into_any_element())
    }
}
