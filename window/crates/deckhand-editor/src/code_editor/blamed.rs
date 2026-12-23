//! Who wrote the lines: behind the one the caret is in, or beside every line. What it says is of the text as it
//! is, saved or not: the moment that changes it goes, and it is asked for again once the typing stops.
//!
//! Both are laid out by the text in the same draw, so they stay with their lines while it scrolls.

use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use deckhand_kit::{KitThemeExt as _, Tooltip};
use gpui_kit::component::input::RopeExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, AvailableSpace, Bounds, Context, Div, ElementId, MouseButton, Pixels, Point, SharedString, Stateful, WeakEntity, Window, canvas, div, point, px};

use super::{CodeEditorView, EditorEvent, ago};
use crate::blame::{Blame, BlameCommit, Blames};

/// After the last change of the text, before who wrote it is asked for again.
const BLAME_DELAY: Duration = Duration::from_millis(400);
/// The column beside the lines, in letters: "Ada Lovelace  11mo"; and how wide one is, of its height.
const COLUMN: f32 = 24.;
const LETTER: f32 = 0.6;

impl CodeEditorView {
    /// Shows who wrote the lines, or no more.
    pub fn show_blame(&mut self, blames: Blames, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.blames, blames) != blames {
            self.ask_blame(Duration::ZERO, cx);
            cx.notify();
        }
    }

    pub fn blames(&self) -> Blames {
        self.blames
    }

    /// What was asked for by [`EditorEvent::Blame`], of the text with the number `of`. One that is of another
    /// text by now is let go.
    pub fn set_blame(&mut self, blame: Option<Blame>, of: u64, cx: &mut Context<Self>) {
        if self.blames != Blames::Off && self.doc.read(cx).sync().text_id() == of {
            self.blame = blame.map(|blame| (Rc::new(blame), of));
            cx.notify();
        }
    }

    /// Git has other commits: it is asked for again, and what there is stays until then.
    pub fn blame_moved(&mut self, cx: &mut Context<Self>) {
        self.ask_blame(Duration::ZERO, cx);
    }

    /// The text is another.
    pub(super) fn blame_later(&mut self, cx: &mut Context<Self>) {
        self.blame = None;
        self.ask_blame(BLAME_DELAY, cx);
    }

    fn ask_blame(&mut self, after: Duration, cx: &mut Context<Self>) {
        if self.blames == Blames::Off {
            (self.blame, self.blame_task) = (None, None);
            return;
        }
        let wait = cx.background_executor().timer(after);
        self.blame_task = Some(cx.spawn(async move |this, cx| {
            wait.await;
            let _ = this.update(cx, |_, cx| cx.emit(EditorEvent::Blame));
        }));
    }

    /// Of the text that is here.
    fn blame_now(&self, cx: &App) -> Option<Rc<Blame>> {
        let doc = self.doc.read(cx).sync();
        // (while an input method composes here the document may be further on)
        self.blame.as_ref().filter(|(_, of)| *of == doc.text_id() && !doc.has_remote(self.view)).map(|(blame, _)| blame.clone())
    }

    /// What it says of the line the caret is in, while it shows that.
    pub fn blamed_here(&self, cx: &App) -> Option<SharedString> {
        let blame = self.blame_now(cx).filter(|_| self.blames == Blames::Line)?;
        let row = self.at.0.0 - 1;
        blame.lines.get(row)?;
        Some(blame.at(row).map_or_else(|| "Not committed yet".into(), |commit| format!("{} · {} · {}", commit.author, ago(commit.at), commit.subject).into()))
    }

    /// Behind the caret's line.
    pub(super) fn blame_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = self.blamed_here(cx)?;
        let row = self.at.0.0 - 1;
        let commit = self.blame_now(cx)?.at(row).cloned();
        let end = self.shown.line_end_offset(row);
        let (editor, view) = (self.editor.downgrade(), cx.weak_entity());
        Some(over(move |bounds, _, cx| {
            let editor = editor.upgrade()?;
            let editor = editor.read(cx);
            let (at, line, seen) = (editor.range_to_bounds(&(end..end))?, editor.line_height()?, editor.text_bounds()?);
            let left = at.right() + px(cx.kit().spacing().xxl);
            // (what of the text is scrolled off to the left is under the line numbers)
            let text = seen.left() - editor.scroll_offset().x + editor.line_number_width();
            if left < text || left >= bounds.right() {
                return None;
            }
            let said = said(("blame-line", row), commit.as_ref(), view, cx).h(line).max_w(bounds.right() - left);
            Some(vec![(point(left, at.top()), said.child(div().truncate().child(words)).into_any_element())])
        }))
    }

    /// Beside the lines: who made a commit and how long ago, where its lines start.
    pub(super) fn blame_column(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.blames != Blames::All {
            return None;
        }
        let (editor, view) = (self.editor.downgrade(), cx.weak_entity());
        let kit = cx.kit();
        let width = px(kit.typography().xs * LETTER * COLUMN); // kit-lint-allow: no-raw-size (so many letters)
        let column = div().relative().flex_none().h_full().w(width).overflow_hidden().border_r_1().border_color(kit.palette().border.subtle.hsla());
        let rows = self.blame_now(cx).map(|blame| {
            over(move |bounds, _, cx| {
                let editor = editor.upgrade()?;
                let editor = editor.read(cx);
                let (rows, line) = (editor.visible_row_range()?, editor.line_height()?);
                let seen = starts(&blame, rows.filter_map(|row| Some((row, editor.row_bounds(row)?.top())))); // (none: it is folded)
                let gap = px(cx.kit().spacing().sm);
                let said = |(row, commit, top): (usize, &BlameCommit, Pixels)| {
                    let row = said(("blame-row", row), Some(commit), view.clone(), cx).h(line).w(width).px(gap).gap(gap);
                    let row = row.child(div().flex_1().min_w_0().truncate().child(SharedString::from(commit.author.clone()))).child(div().flex_none().child(age(commit.at)));
                    (point(bounds.left(), top), row.into_any_element())
                };
                Some(seen.into_iter().map(said).collect())
            })
        });
        Some(column.children(rows).into_any_element())
    }
}

/// Of the rows that are seen, each with its place, those where the lines of a commit start; the first too.
fn starts<T>(blame: &Blame, rows: impl Iterator<Item = (usize, T)>) -> Vec<(usize, &BlameCommit, T)> {
    let mut before = None;
    let mut starts = Vec::new();
    for (row, place) in rows {
        let hash = blame.at(row).map(|commit| &commit.hash);
        if before != Some(hash)
            && let Some(commit) = blame.at(row)
        {
            starts.push((row, commit, place));
        }
        before = Some(hash);
    }
    starts
}

/// Words about a commit, dimmed. More of them come up under the mouse, and a click shows the commit.
fn said(id: impl Into<ElementId>, commit: Option<&BlameCommit>, view: WeakEntity<CodeEditorView>, cx: &App) -> Stateful<Div> {
    let (p, t) = (cx.kit().palette(), cx.kit().typography());
    let (muted, ink) = (p.text.muted.hsla(), p.text.primary.hsla());
    let words = div().id(id).flex().items_center().whitespace_nowrap().text_size(px(t.xs)).text_color(muted);
    let Some(commit) = commit else { return words };
    let (own, short) = (commit.clone(), commit.hash.get(..8).unwrap_or(&commit.hash));
    let more = SharedString::from(format!("{}\n{} · {} · {short}\nClick to show the commit", commit.subject, commit.author, ago(commit.at)));
    words
        .cursor_pointer()
        .hover(move |style| style.text_color(ink))
        .role(gpui_kit::Role::Link)
        .aria_label(more.clone())
        .tooltip(move |window, cx| Tooltip::new(more.clone()).build(window, cx))
        // (it is no press on the text under it)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |_, cx| cx.emit(EditorEvent::Commit(own.clone())));
        })
}

/// Elements at places in the window, which `lays` knows once what was drawn before them is laid out.
fn over(lays: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<Vec<(Point<Pixels>, AnyElement)>> + 'static) -> AnyElement {
    let place = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let mut all = lays(bounds, window, cx).unwrap_or_default();
        for (at, one) in &mut all {
            one.prepaint_as_root(*at, AvailableSpace::min_size(), window, cx);
        }
        all
    };
    let paint = |_: Bounds<Pixels>, all: Vec<(Point<Pixels>, AnyElement)>, window: &mut Window, cx: &mut App| all.into_iter().for_each(|(_, mut one)| one.paint(window, cx));
    canvas(place, paint).absolute().inset_0().size_full().into_any_element()
}

/// "3mo": the column has no room for more.
fn age(at: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    match (now - at).max(0) / 60 {
        0 => "now".into(),
        m @ ..60 => format!("{m}m"),
        m @ ..1440 => format!("{}h", m / 60),
        m @ ..86400 => format!("{}d", m / 1440),
        m @ ..525_600 => format!("{}mo", m / 43200),
        m => format!("{}y", m / 525_600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_names_a_commit_where_its_lines_start() {
        let commit = |hash: &str| BlameCommit { hash: hash.into(), ..BlameCommit::default() };
        let blame = Blame { commits: vec![commit("a"), commit("b")], lines: vec![Some(0), Some(0), None, Some(0), Some(1), Some(1)] };
        let named = |rows: &[usize]| starts(&blame, rows.iter().map(|row| (*row, ()))).into_iter().map(|(row, commit, ())| (row, &*commit.hash)).collect::<Vec<_>>();
        assert_eq!(named(&[0, 1, 2, 3, 4, 5, 6]), [(0, "a"), (3, "a"), (4, "b")]);
        assert_eq!(named(&[1]), [(1, "a")], "the first that is seen says whose it is");
        assert_eq!(named(&[2, 3]), [(3, "a")]);
        // (the others are folded)
        assert_eq!(named(&[0, 5]), [(0, "a"), (5, "b")], "what is seen of a commit is named, wherever its lines start");
        assert_eq!(named(&[0, 3]), [(0, "a")]);
    }
}
