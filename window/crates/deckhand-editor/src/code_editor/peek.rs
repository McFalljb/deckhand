//! The changes since HEAD in the editor: the marks beside the lines, what is not staged and, paler, what
//! is; from one to the next, and the popover on one: what was there before, to put it back or to stage it.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use deckhand_kit::code::same_text;
use deckhand_kit::{ControlSize, IconButton, IconName, KitThemeExt as _};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{GutterColumn, GutterDecoration, InputHitArea, OverviewRulerDecoration, OverviewRulerLane, RopeExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Focusable as _, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, SharedString, Window, anchored, deferred, div, point, px};

use super::{CodeEditorView, EditorEvent};
use crate::git_marks::{self, GitBase, GitMark, GitMarkKind, git_marks};

/// The marks are worked out again this long after the last change (EDITOR_DIFF_DELAY).
const MARKS_DELAY: Duration = Duration::from_millis(250);
/// Of what was removed, the popover shows so many lines at most.
const OLD_LINES_MAX: usize = 500;
/// And so many at once.
const LINES_SEEN: usize = 12;
/// The mark of removed lines reaches so far above and below where they were (GUTTER_BOUNDARY_MARK_HEIGHT in
/// gpui-base).
const REMOVED_HALF: Pixels = px(4.); // kit-lint-allow: no-raw-size (where the editor draws it)
const NO_GIT: &str = "Git has no earlier text of this file";

impl CodeEditorView {
    /// The file as git has it; None: no marks (it is in no repository, is new, or is no text there). After a
    /// change was staged it is what git has since.
    pub fn set_git(&mut self, base: Option<GitBase>, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.staging) {
            cx.notify();
        }
        if self.git.as_deref() != base.as_ref() {
            self.git = base.map(Arc::new);
            self.marks_now(Duration::ZERO, cx);
        }
    }

    /// How many lines were added, changed and removed since HEAD. None: not worked out for this text yet.
    pub fn git_counts(&self) -> Option<[usize; 3]> {
        self.base.as_ref().filter(|_| self.marks_hold()).map(|_| self.counts)
    }

    /// Whether changes can be gone to: git has the file.
    pub fn has_git(&self) -> bool {
        self.git.is_some()
    }

    pub(super) fn marks_later(&mut self, cx: &mut Context<Self>) {
        self.end_press("The text has changed since: look at the change again", cx);
        self.close_peek(cx);
        self.marks_now(MARKS_DELAY, cx);
    }

    /// The marks a held button is of are no more: it does nothing when it is let go, and this is why.
    fn end_press(&mut self, why: &'static str, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.pressed) {
            self.note = Some(why.into());
            cx.notify();
        }
    }

    fn marks_now(&mut self, after: Duration, cx: &mut Context<Self>) {
        let Some(base) = self.git.clone() else {
            self.end_press(NO_GIT, cx);
            (self.marks_task, self.base, self.peek) = (None, None, None);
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
            let (of, git) = (text.clone(), base.clone());
            let (marks, counts) = cx
                .background_executor()
                .spawn(async move {
                    let text = text.to_string();
                    let marks = git_marks(&base, &text);
                    let counts = git_marks::counts(&base, &text, &marks);
                    (marks, counts)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // (staged, or committed: the popover is of the same lines, if they are a change still)
                let open = this.peeked().map(|m| (m.lines.clone(), m.staged));
                this.peek = open.and_then(|(lines, staged)| {
                    let at = |same: bool| marks.iter().position(|m| m.lines == lines && (m.staged == staged) == same);
                    at(true).or_else(|| at(false))
                });
                (this.marks, this.counts, this.marked, this.base) = (marks, counts, of, Some(git));
                this.made += 1;
                this.end_press(git_marks::STAGED_SINCE, cx);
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
            // (the later ones are painted over the others)
            let of = |staged: bool| self.marks.iter().filter(move |m| m.staged == staged);
            of(true).chain(of(false)).map(|m| (m.bytes(&self.marked), color(m))).collect()
        };
        self.gutter.set(marks.iter().map(|(r, c)| GutterDecoration::new(r.clone()).with_color(*c)).collect(), cx);
        self.ruler.set(marks.into_iter().map(|(r, c)| OverviewRulerDecoration::new(r).with_lane(OverviewRulerLane::Left).with_color(c)).collect(), cx);
    }

    // ---- one change ----

    /// The marks are of the text that is here: what is done to one is done to the lines the user sees.
    fn marks_hold(&self) -> bool {
        same_text(&self.marked, &self.shown)
    }

    /// The change that is meant at line `row`: what is not staged is on top of what is. `edge`: a press is not
    /// on all of the line, but at the top of that one, where lines were removed, or on none's.
    fn mark_at(&self, row: usize, edge: Option<Option<usize>>) -> Option<usize> {
        let on = |at: &Range<usize>| edge.is_none_or(|edge| at.contains(&row) || at.is_empty() && edge == Some(at.start));
        // (one that removed lines is at both it was between)
        let at = |at: &Range<usize>| at.contains(&row) || at.is_empty() && (row == at.start || row + 1 == at.start);
        let marks = self.marks.iter().enumerate().map(|(ix, m)| (ix, m, m.drawn(&self.marked)));
        marks.filter(|(_, m, drawn)| at(drawn) || at(&m.lines)).min_by_key(|(_, m, drawn)| (!on(drawn), m.staged)).map(|(ix, ..)| ix)
    }

    /// The marks are of what git has, and no change is being staged.
    fn may_stage(&self) -> bool {
        !self.staging && self.base.as_ref().zip(self.git.as_ref()).is_some_and(|(seen, now)| Arc::ptr_eq(seen, now))
    }

    /// The change the popover is on, else the one at the caret.
    fn change_here(&self, cx: &Context<Self>) -> Option<usize> {
        let row = self.cursor(cx).0 - 1;
        self.marks_hold().then(|| self.peek.or_else(|| self.mark_at(row, None))).flatten()
    }

    /// The change whose popover is open.
    pub fn peeked(&self) -> Option<&GitMark> {
        self.marks.get(self.peek?)
    }

    /// Goes to the change after the caret, or before it, and shows what was there; round past the ends.
    pub fn step_change(&mut self, back: bool, cx: &mut Context<Self>) {
        let n = self.marks.len();
        if n == 0 {
            self.note = Some(if self.has_git() { "No changes since the last commit" } else { NO_GIT }.into());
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
        self.pressed = false;
        let open = self.peek.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Puts the index's lines back where the change is, or HEAD's without one. An edit like any other: ⌘Z
    /// takes it back.
    pub fn revert_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((base, ix)) = self.base.clone().zip(self.change_here(cx)) else { return self.no_change(cx) };
        if self.editor.read(cx).is_composing() || self.doc.read(cx).sync().readonly() {
            return;
        }
        if self.marks[ix].staged {
            self.note = Some("This change is staged: unstage it first".into());
            return cx.notify();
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
        if base.index.is_none() {
            self.note = Some("Git's index does not have this file: stage it in Changes".into());
            return cx.notify();
        }
        if !self.may_stage() {
            self.note = Some("What is staged is being read again: try again in a moment".into());
            return cx.notify();
        }
        (self.staging, self.note) = (true, None);
        cx.notify();
        cx.emit(EditorEvent::Stage { base, text: self.shown.clone(), mark: self.marks[ix].clone() });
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
        let edge = self.editor.read(cx).row_bounds(row).and_then(|line| {
            let near = |y| (event.position.y - y).abs() <= REMOVED_HALF;
            if near(line.top()) { Some(row) } else { near(line.bottom()).then_some(row + 1) }
        });
        let Some(ix) = self.mark_at(row, Some(edge)).filter(|_| self.marks_hold()) else { return };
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
            // (what was removed behind the last line is at that one)
            let first = mark.lines.start.min(self.marked.lines_len() - 1);
            let last = mark.lines.end.max(first + 1) - 1;
            let row = editor.row_bounds(last.min(rows.end.saturating_sub(1)))?;
            if first >= rows.end || last < rows.start {
                return None; // scrolled away
            }
            let text = self.marked.line_start_offset(first);
            let left = editor.range_to_bounds(&(text..text)).map_or(row.left(), |b| b.left().max(row.left()));
            let below = if mark.lines.is_empty() && mark.lines.start < self.marked.lines_len() { row.top() } else { row.bottom() };
            let above = editor.row_bounds(first.max(rows.start)).map_or(below, |first| first.top());
            (left, above, below, row.right() - left)
        };
        let old = base.before(mark.staged).split('\n').skip(mark.old.start).take(mark.old.len().min(OLD_LINES_MAX));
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
        let changed_since = staged && self.marks.iter().any(|m| !m.staged && m.index.start < mark.index.end && mark.index.start < m.index.end);
        let made = self.made;
        let tool = |id: &'static str, icon: IconName, label: &'static str, off: bool, act: fn(&mut Self, &mut Window, &mut Context<Self>), cx: &mut Context<Self>| {
            let button = IconButton::new(id, icon, label).size(ControlSize::Sm).disabled(off).on_click(cx.listener(move |this, _, window, cx| {
                if (this.made, this.peek) != (made, Some(ix)) {
                    return; // (others came since it was drawn: `end_press` said so)
                }
                window.focus(&this.focus_handle(cx), cx);
                act(this, window, cx);
            }));
            div()
                .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, _| this.pressed = !off && event.button == MouseButton::Left))
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, _| {
                    let key = &event.keystroke;
                    this.pressed = !off && !key.modifiers.modified() && matches!(&*key.key, "enter" | "space");
                }))
                .child(button)
        };
        let back = if staged { "Unstage it first to put the old lines back" } else { "Put the old lines back" };
        let revert = tool("peek-revert", IconName::Undo2, back, staged || self.doc.read(cx).sync().readonly(), |this, window, cx| this.revert_change(window, cx), cx);
        let (icon, label) = if staged { (IconName::Minus, "Unstage this change") } else { (IconName::Plus, "Stage this change") };
        // (one that is held stays, to say why not when it is let go)
        let stage = tool("peek-stage", icon, label, !self.may_stage() && !self.pressed, |this, _, cx| this.stage_change(cx), cx);
        // (a press that began on other marks finds no button of its own)
        let head = div()
            .id(SharedString::from(format!("change-{made}-{ix}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(spacing.xxs))
            .pl(px(spacing.md))
            .pr(px(spacing.xs))
            .py(px(spacing.xxs))
            .text_size(px(typography.sm))
            .child(div().text_color(p.text.primary.hsla()).child(match (staged, changed_since) {
                (false, _) => what.to_owned(),
                (_, false) => format!("{what}, staged"),
                (_, true) => format!("{what}, staged, then changed again"),
            }))
            .child(div().flex_1().pl(px(spacing.xs)).text_color(p.text.muted.hsla()).child(place_of))
            .child(revert)
            .when(base.index.is_some(), |row| row.child(stage))
            .when(n > 1, |row| {
                row.child(tool("peek-previous", IconName::ChevronUp, "Previous change", false, |this, _, cx| this.step_change(true, cx), cx)).child(tool(
                    "peek-next",
                    IconName::ChevronDown,
                    "Next change",
                    false,
                    |this, _, cx| this.step_change(false, cx),
                    cx,
                ))
            })
            .child(tool(
                "peek-close",
                IconName::Close,
                "Close",
                false,
                |this, _, cx| {
                    this.close_peek(cx);
                },
                cx,
            ));
        let more = mark.old.len().saturating_sub(OLD_LINES_MAX);
        let lines = old
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .map(|line| div().whitespace_nowrap().child(SharedString::from(if line.is_empty() { " ".to_owned() } else { line.replace('\t', "    ") })));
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
            .when(!mark.old.is_empty(), |panel| panel.child(body));
        let line = px(typography.mono * typography.line_height);
        let height = ControlSize::Sm.height() + line * mark.old.len().min(LINES_SEEN) as f32 + px(spacing.lg);
        let up = below + height > window.viewport_size().height;
        let (corner, at) = if up { (Anchor::BottomLeft, above) } else { (Anchor::TopLeft, below) };
        Some(deferred(anchored().anchor(corner).position(point(left, at)).snap_to_window_with_margin(px(spacing.sm)).child(panel)).into_any_element())
    }
}
