//! A long list of one-line rows under headings that fold: what a search found. Only the rows on screen
//! are drawn, however many there are.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use gpui_kit::{
    AnyElement, App, Context, ElementId, EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, IntoElement, KeyDownEvent, ParentElement, Render, ScrollStrategy, SharedString,
    StrikethroughStyle, Styled, StyledText, UniformListScrollHandle, Window,
    component::{Icon, IconName, Sizable as _, h_flex, scroll::ScrollableElement as _},
    div,
    prelude::*,
    px, uniform_list,
};

use crate::{
    primitives::{Badge, ControlSize, IconButton, Tone},
    theme::KitThemeExt as _,
    tree::same_key,
};

const ROW: f32 = 24.;
/// The column of a row's `lead`: a line number of five digits.
const LEAD: f32 = 36.;
/// How far a level is moved in, and how many are.
const LEVEL: f32 = 12.;
const DEEPEST: usize = 6;
const GROUP: &str = "list-row";

#[derive(Clone, Default)]
pub struct ListRow {
    /// Its own among all rows, headings too.
    pub id: SharedString,
    pub label: SharedString,
    /// The parts of the label that matched, in bytes.
    pub spans: Vec<Range<usize>>,
    /// Muted, after the label: the folder of a file.
    pub detail: Option<SharedString>,
    /// Before the label, in the code font: a line number.
    pub lead: Option<SharedString>,
    pub icon: Option<Icon>,
    /// How many levels it is moved in: what it is a part of is over it.
    pub depth: usize,
    /// The rows after it, up to the next one, are in it. A click folds them away.
    pub heading: bool,
    /// How many there are of what it stands for.
    pub count: Option<usize>,
    /// What is to be there instead of the first span, which is struck out.
    pub with: Option<SharedString>,
    /// It has the list's buttons ([`RowList::set_buttons`]).
    pub acts: bool,
    /// It is left out of what is done to the others: drawn as it is, muted. A heading is so by what is in it.
    pub off: bool,
    /// Muted, at the row's end, and never cut: how long ago it was.
    pub trail: Option<SharedString>,
}

/// Something that can be done to a row. It is shown on the row that is pointed at, and on the selected one.
#[derive(Clone)]
pub struct RowButton {
    pub id: SharedString,
    pub icon: Icon,
    pub label: SharedString,
    /// What does the same to the selected row, as `keys.json` writes it.
    pub key: SharedString,
    /// Only on the rows that are left out, or only on the others.
    pub off: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RowListEvent {
    /// A row was clicked, or chosen with Enter. `aside`: with ⌘.
    Open { id: SharedString, aside: bool },
    /// The button `button` of a row was pressed, or its key.
    Act { id: SharedString, button: SharedString },
}

/// Keep it as an entity and render it as a child: it fills the space there is.
pub struct RowList {
    label: SharedString,
    rows: Vec<ListRow>,
    buttons: Vec<RowButton>,
    folded: HashSet<SharedString>,
    /// The rows that are not folded away, by their places in `rows`; and where each of them is in this.
    shown: Vec<usize>,
    places: HashMap<SharedString, usize>,
    selected: Option<SharedString>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<RowListEvent> for RowList {}

impl Focusable for RowList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RowList {
    /// `label` is what a screen reader calls it.
    pub fn new(label: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            label: label.into(),
            rows: Vec::new(),
            buttons: Vec::new(),
            folded: HashSet::new(),
            shown: Vec::new(),
            places: HashMap::new(),
            selected: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Other rows. What was folded or selected stays so, if it is still there.
    pub fn set_rows(&mut self, rows: Vec<ListRow>, cx: &mut Context<Self>) {
        self.rows = rows;
        self.count_off_from(0);
        self.shown.clear();
        self.places.clear();
        self.show_from(0);
        if self.selected.as_ref().is_some_and(|id| !self.places.contains_key(id)) {
            self.selected = None;
        }
        cx.notify();
    }

    /// More rows, after those there are.
    pub fn append(&mut self, rows: Vec<ListRow>, cx: &mut Context<Self>) {
        let from = self.rows.len();
        self.rows.extend(rows);
        self.count_off_from(from);
        self.show_from(from);
        cx.notify();
    }

    /// What can be done to each row that `acts`.
    pub fn set_buttons(&mut self, buttons: Vec<RowButton>, cx: &mut Context<Self>) {
        self.buttons = buttons;
        cx.notify();
    }

    /// Leaves a row out, or takes it back in; a heading: all that is in it.
    pub fn set_off(&mut self, id: &SharedString, off: bool, cx: &mut Context<Self>) {
        let Some(at) = self.rows.iter().position(|row| row.id == *id) else { return };
        let end = if self.rows[at].heading { self.part(at).end } else { at + 1 };
        for row in &mut self.rows[at..end] {
            row.off = off && row.acts;
        }
        self.count_off(self.part(at));
        cx.notify();
    }

    /// Takes a row away, or a heading with all that is in it. The next one is selected then. A heading's
    /// count goes down, and it goes with its last row.
    pub fn remove(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let Some(at) = self.rows.iter().position(|row| row.id == *id) else { return };
        let part = self.part(at);
        let gone = if self.rows[at].heading || (part.len() == 2 && self.rows[part.start].heading) { part.clone() } else { at..at + 1 };
        let next = self
            .selected
            .as_ref()
            .filter(|id| self.rows[gone.clone()].iter().any(|row| row.id == **id))
            .map(|_| self.rows.get(gone.end).or(gone.start.checked_sub(1).and_then(|at| self.rows.get(at))).map(|row| row.id.clone()));
        let whole = gone == part;
        self.rows.drain(gone);
        if !whole {
            let head = &mut self.rows[part.start];
            head.count = head.count.map(|count| count.saturating_sub(1));
            self.count_off(part.start..part.end - 1);
        }
        let rows = std::mem::take(&mut self.rows);
        self.set_rows(rows, cx);
        if let Some(next) = next {
            self.select(next, cx);
        }
    }

    /// The heading a row is under, or is, with all that is in it.
    fn part(&self, at: usize) -> Range<usize> {
        let start = self.rows[..=at].iter().rposition(|row| row.heading).unwrap_or(0);
        let end = self.rows[at + 1..].iter().position(|row| row.heading).map_or(self.rows.len(), |next| at + 1 + next);
        start..end
    }

    /// A heading is left out when all is that is in it. (With nothing there that `acts`, it is as it was said.)
    fn count_off(&mut self, part: Range<usize>) {
        let Some((head, rows)) = self.rows[part].split_first_mut() else { return };
        if head.heading && rows.iter().any(|row| row.acts) {
            head.off = head.acts && rows.iter().filter(|row| row.acts).all(|row| row.off);
        }
    }

    fn count_off_from(&mut self, from: usize) {
        let mut at = from;
        while at < self.rows.len() {
            let part = self.part(at);
            at = part.end;
            self.count_off(part);
        }
    }

    fn show_from(&mut self, from: usize) {
        let mut hidden = self.rows[..from].iter().rev().find(|row| row.heading).is_some_and(|row| self.folded.contains(&row.id));
        for (at, row) in self.rows.iter().enumerate().skip(from) {
            if row.heading {
                hidden = self.folded.contains(&row.id);
            }
            if row.heading || !hidden {
                self.places.insert(row.id.clone(), self.shown.len());
                self.shown.push(at);
            }
        }
        debug_assert!(self.places.len() == self.shown.len(), "two rows have one id");
    }

    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    pub fn select(&mut self, id: Option<SharedString>, cx: &mut Context<Self>) {
        self.selected = id;
        if let Some(place) = self.place() {
            self.scroll.scroll_to_item(place, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn place(&self) -> Option<usize> {
        self.places.get(self.selected.as_ref()?).copied()
    }

    /// Selects the row after the selected one, or before it, around the ends; headings only with
    /// `headings`. Which it is now; None: there is no such row, or all are folded away.
    pub fn step(&mut self, forward: bool, headings: bool, cx: &mut Context<Self>) -> Option<SharedString> {
        let count = self.shown.len();
        let mut at = self.place();
        for _ in 0..count {
            let next = match at {
                Some(at) => (at + if forward { 1 } else { count - 1 }) % count,
                None => {
                    if forward {
                        0
                    } else {
                        count - 1
                    }
                }
            };
            at = Some(next);
            let row = &self.rows[self.shown[next]];
            if headings || !row.heading {
                let id = row.id.clone();
                self.select(Some(id.clone()), cx);
                return Some(id);
            }
        }
        None
    }

    /// Folds a heading's rows away, or shows them again.
    pub fn fold(&mut self, id: &SharedString, folded: bool, cx: &mut Context<Self>) {
        if if folded { self.folded.insert(id.clone()) } else { self.folded.remove(id) } {
            let rows = std::mem::take(&mut self.rows);
            self.set_rows(rows, cx);
        }
    }

    /// Folds every heading, or none.
    pub fn fold_all(&mut self, folded: bool, cx: &mut Context<Self>) {
        self.folded = if folded { self.rows.iter().filter(|row| row.heading).map(|row| row.id.clone()).collect() } else { HashSet::new() };
        let rows = std::mem::take(&mut self.rows);
        self.set_rows(rows, cx);
    }

    /// Opens a row; a heading folds or unfolds.
    fn open(&mut self, id: &SharedString, aside: bool, cx: &mut Context<Self>) {
        let Some(place) = self.places.get(id) else { return };
        let heading = self.rows[self.shown[*place]].heading;
        self.selected = Some(id.clone());
        cx.notify();
        if heading {
            self.fold(id, !self.folded.contains(id), cx);
        } else {
            cx.emit(RowListEvent::Open { id: id.clone(), aside });
        }
    }

    /// Opens the selected row, or without one the first.
    pub fn open_selected(&mut self, aside: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.selected.clone().or_else(|| self.step(true, false, cx)) {
            self.open(&id, aside, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (key, mods) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let button = self.place().map(|place| &self.rows[self.shown[place]]).and_then(|row| Some((row, self.buttons_of(row).find(|button| same_key(&button.key, &event.keystroke))?)));
        if let Some((row, button)) = button {
            cx.emit(RowListEvent::Act { id: row.id.clone(), button: button.id.clone() });
            return cx.stop_propagation();
        }
        if mods.modified() && !(key == "enter" && mods.number_of_modifiers() == 1 && mods.platform) {
            return;
        }
        let heading = self.place().map(|place| self.rows[..=self.shown[place]].iter().rev().find(|row| row.heading).map(|row| row.id.clone()));
        match (key, heading) {
            ("up", _) => drop(self.step(false, true, cx)),
            ("down", _) => drop(self.step(true, true, cx)),
            ("enter", _) => self.open_selected(mods.platform, cx),
            ("left", Some(Some(heading))) => {
                self.fold(&heading, true, cx);
                self.select(Some(heading), cx);
            }
            ("right", Some(Some(heading))) => self.fold(&heading, false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn buttons_of<'a>(&'a self, row: &ListRow) -> impl Iterator<Item = &'a RowButton> + use<'a> {
        let (acts, off) = (row.acts, row.off);
        self.buttons.iter().filter(move |button| acts && button.off == off)
    }

    fn row(&self, place: usize, cx: &Context<Self>) -> AnyElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let row = &self.rows[self.shown[place]];
        let selected = self.selected.as_ref() == Some(&row.id);
        let id = row.id.clone();
        let matched = HighlightStyle { color: Some(p.accent.text.hsla()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let muted = p.text.muted.hsla();
        let label = match (&row.with, row.spans.first()) {
            _ if row.off => StyledText::new(row.label.clone()),
            (Some(with), Some(old)) => {
                let ((gone, under), (new, over)) = (Tone::Danger.colors(cx), Tone::Success.colors(cx));
                let struck = StrikethroughStyle { thickness: px(1.), color: Some(gone.hsla()) };
                let old_look = HighlightStyle { color: Some(gone.hsla()), background_color: Some(under.hsla()), strikethrough: Some(struck), ..Default::default() };
                let new_look = HighlightStyle { color: Some(new.hsla()), background_color: Some(over.hsla()), ..Default::default() };
                let text = format!("{}{with}{}", &row.label[..old.end], &row.label[old.end..]);
                StyledText::new(text).with_highlights([(old.clone(), old_look), (old.end..old.end + with.len(), new_look)].into_iter().filter(|(span, _)| !span.is_empty()).collect::<Vec<_>>())
            }
            _ => StyledText::new(row.label.clone()).with_highlights(row.spans.iter().cloned().map(|span| (span, matched)).collect::<Vec<_>>()),
        };
        let mut said = row.label.to_string();
        match &row.with {
            _ if row.off => said.push_str(", left out"),
            Some(with) => said.push_str(&format!(", replaced with {with}")),
            None => {}
        }
        // (over the row's own end: a list has no width to keep free for them)
        let ground = if selected { p.bg.selected } else { p.bg.hover }.over(p.bg.panel).hsla();
        let buttons: Vec<_> = self
            .buttons_of(row)
            .map(|button| {
                let (id, act) = (row.id.clone(), button.id.clone());
                let pressed = cx.listener(move |_, _: &gpui_kit::ClickEvent, _, cx| {
                    cx.stop_propagation(); // the row under it opens
                    cx.emit(RowListEvent::Act { id: id.clone(), button: act.clone() });
                });
                IconButton::new(button.id.clone(), button.icon.clone(), button.label.clone()).size(ControlSize::Sm).on_click(pressed)
            })
            .collect();
        h_flex()
            .id(ElementId::Name(row.id.clone()))
            .group(GROUP)
            .relative()
            .h(px(ROW))
            .w_full()
            .rounded(cx.kit().radius_sm())
            .px(px(s.sm))
            .pl(px(s.sm + LEVEL * row.depth.min(DEEPEST) as f32))
            .gap(px(s.xs))
            .text_size(px(t.sm))
            .cursor_pointer()
            .role(gpui_kit::Role::ListBoxOption)
            .aria_label(said)
            .when(row.off, |this| this.text_color(muted))
            .aria_selected(selected)
            .map(|this| if selected { this.bg(p.bg.selected.hsla()) } else { this.hover(|style| style.bg(p.bg.hover.hsla())) })
            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.open(&id, event.modifiers().platform, cx);
            }))
            .when(row.heading, |this| {
                let folded = self.folded.contains(&row.id);
                this.child(Icon::new(if folded { IconName::ChevronRight } else { IconName::ChevronDown }).xsmall().text_color(muted)).font_weight(FontWeight::MEDIUM)
            })
            .children(row.icon.clone().map(|icon| icon.xsmall().text_color(muted)))
            .children(row.lead.clone().map(|lead| div().flex_none().min_w(px(LEAD)).text_right().pr(px(s.xs)).text_size(px(t.xs)).font_family(t.mono_family.clone()).text_color(muted).child(lead)))
            // the name of a file stays whole, and its folder gives way; a line of text is all there is
            .child(
                div().min_w_0().truncate().when(row.detail.is_none(), |this| this.flex_1()).when(row.lead.is_some(), |this| this.font_family(t.mono_family.clone()).text_size(px(t.xs))).child(label),
            )
            .children(row.detail.clone().map(|detail| div().flex_1().min_w_0().truncate().text_size(px(t.xs)).font_weight(FontWeight::NORMAL).text_color(muted).child(detail)))
            .children(row.count.map(Badge::count))
            .children(row.trail.clone().map(|trail| div().flex_none().text_size(px(t.xs)).text_color(muted).child(trail)))
            .when(!buttons.is_empty(), |this| {
                let shown = h_flex().absolute().right_0().top_0().h_full().px(px(s.xs)).rounded(cx.kit().radius_sm()).bg(ground).children(buttons);
                this.child(shown.when(!selected, |this| this.invisible().group_hover(GROUP, |style| style.visible())))
            })
            .into_any_element()
    }
}

impl Render for RowList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list =
            uniform_list("rows", self.shown.len(), cx.processor(move |this, range: Range<usize>, _, cx| range.filter(|at| *at < this.shown.len()).map(|at| this.row(at, cx)).collect::<Vec<_>>()))
                .track_scroll(&self.scroll)
                .size_full();
        div()
            .id("row-list")
            .relative()
            .size_full()
            .role(gpui_kit::Role::ListBox)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(list)
            .vertical_scrollbar(&self.scroll)
    }
}
