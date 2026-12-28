//! The command palette: type a few letters of anything Deckhand can do.

use std::ops::Range;

use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight, IntoElement, ParentElement, Render, ScrollStrategy, SharedString, Styled, Subscription, UniformListScrollHandle,
    Window,
    component::{
        h_flex,
        input::{Enter, InputEvent, InputState, MoveDown, MoveUp},
        scroll::ScrollableElement as _,
    },
    div,
    prelude::*,
    px, uniform_list,
};

use crate::{
    actions::ActionSpec,
    fuzzy::{FuzzyMatch, fuzzy_match},
    overlay::{CommitOutcome, OverlayEvent, OverlayId, OverlayKind, Overlays},
    primitives::{EmptyState, HighlightedText, Kbd, SearchInput, read, seen},
    shells::overlay_layer,
    theme::KitThemeExt as _,
};

/// A row, and a heading over some.
const ROW: f32 = 32.;
/// At the start of what is typed: it is a symbol's name that follows.
const SYMBOL: char = '@';

/// One thing the palette can do or open.
#[derive(Clone, PartialEq, Debug)]
pub struct PaletteItem {
    pub id: SharedString,
    pub label: SharedString,
    /// The heading it is listed under.
    pub section: SharedString,
    /// Muted, after the label: a path, a current value.
    pub detail: Option<SharedString>,
    /// In keystroke syntax, as [`Kbd`] takes it.
    pub shortcut: Option<SharedString>,
    /// Shown, but it cannot run now.
    pub disabled: bool,
    /// Listed whatever is typed: the way on when nothing matches.
    pub always: bool,
    /// It was found for what is typed, by whoever offers it: it stays in its place among the others that
    /// were, before what the palette finds itself. The parts of the label that matched, in bytes.
    pub found: Option<Vec<Range<usize>>>,
}

impl PaletteItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, section: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), section: section.into(), detail: None, shortcut: None, disabled: false, always: false, found: None }
    }
}

impl From<&ActionSpec> for PaletteItem {
    fn from(action: &ActionSpec) -> Self {
        Self { shortcut: action.default_shortcut.map(Into::into), ..Self::new(action.id, action.label, action.category.label()) }
    }
}

/// The items a query leaves, grouped: `(section, [(index into items, spans to highlight)])`.
pub type Ranked = Vec<(SharedString, Vec<(usize, Vec<Range<usize>>)>)>;

/// What was found elsewhere first; then the best match, and sections in the order of their best match; everything in its given order
/// for an empty query.
pub fn rank(items: &[PaletteItem], query: &str) -> Ranked {
    let matched = |item: &PaletteItem| match &item.found {
        Some(spans) => Some(FuzzyMatch { score: i32::MAX, spans: spans.clone() }),
        None => fuzzy_match(query, &item.label).or_else(|| item.always.then(FuzzyMatch::default)),
    };
    let mut found: Vec<(usize, FuzzyMatch)> = items.iter().enumerate().filter_map(|(i, item)| Some((i, matched(item)?))).collect();
    // Of equal matches the shorter label is the closer one. The sort is stable for the rest.
    if !query.trim().is_empty() {
        found.sort_by_key(|(i, m)| (std::cmp::Reverse(m.score), if items[*i].found.is_some() { 0 } else { items[*i].label.len() }));
    }
    let mut out: Ranked = Vec::new();
    for (i, m) in found {
        let section = &items[i].section;
        match out.iter_mut().find(|(name, _)| name == section) {
            Some((_, rows)) => rows.push((i, m.spans)),
            None => out.push((section.clone(), vec![(i, m.spans)])),
        }
    }
    out
}

/// Where the list draws an item, counting every section's heading as a row too.
fn drawn_index(ranked: &Ranked, item: usize) -> Option<usize> {
    let mut heading = 0;
    for (_, rows) in ranked {
        if let Some(row) = rows.iter().position(|(i, _)| *i == item) {
            return Some(heading + 1 + row);
        }
        heading += 1 + rows.len();
    }
    None
}

/// An item, by its index, and its spans; or else a section's heading.
type Drawn<'a> = Result<(usize, &'a [Range<usize>]), &'a SharedString>;

/// What is drawn there.
fn drawn_at(ranked: &Ranked, mut place: usize) -> Option<Drawn<'_>> {
    for (section, rows) in ranked {
        if place == 0 {
            return Some(Err(section));
        }
        if let Some((item, spans)) = rows.get(place - 1) {
            return Some(Ok((*item, spans)));
        }
        place -= 1 + rows.len();
    }
    None
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PaletteEvent {
    /// The user chose this item; the palette has closed. `aside`: with ⌘.
    Run { id: SharedString, aside: bool },
    /// The user typed: this is what is there now.
    Typed(SharedString),
}

/// Keep it as an entity at the window's root and render it as a child: it draws only while open.
pub struct CommandPalette {
    items: Vec<PaletteItem>,
    ranked: Ranked,
    /// An index into `items`.
    selected: Option<usize>,
    query: Entity<InputState>,
    overlays: Entity<Overlays>,
    open: Option<OverlayId>,
    /// Its items are found for what is typed: Enter waits for them.
    asks: bool,
    /// The items are of what was typed before.
    stale: bool,
    /// Enter was pressed meanwhile; with ⌘?
    entered: Option<bool>,
    scroll: UniformListScrollHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    pub fn new(items: Vec<PaletteItem>, overlays: &Entity<Overlays>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search or run a command"));
        let typed = cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                (this.stale, this.entered) = (this.asks, None);
                this.refresh(cx);
                cx.emit(PaletteEvent::Typed(this.query.read(cx).value()));
            }
        });
        let closed = cx.subscribe(overlays, |this, _, OverlayEvent::Closed { id, .. }: &OverlayEvent, cx| {
            if this.open == Some(*id) {
                this.open = None;
                cx.notify();
            }
        });
        let released = cx.on_release_in(window, |this, window, cx| {
            if let Some(id) = this.open {
                this.overlays.update(cx, |overlays, cx| overlays.dismiss(id, window, cx));
            }
        });
        let mut this = Self {
            items,
            ranked: Vec::new(),
            selected: None,
            query,
            overlays: overlays.clone(),
            open: None,
            asks: false,
            stale: false,
            entered: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: [typed, closed, released],
        };
        this.refresh(cx);
        this
    }

    /// What its field says while it is empty.
    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.into();
        self.query.update(cx, |query, cx| query.set_placeholder(text, window, cx));
    }

    /// Its items are found anew for each thing that is typed ([`PaletteEvent::Typed`]), so Enter waits for
    /// the ones of what is there: [`Self::settle`] says they have come.
    pub fn asks(mut self) -> Self {
        self.asks = true;
        self
    }

    /// Replaces what it offers. The query stays.
    pub fn set_items(&mut self, items: Vec<PaletteItem>, cx: &mut Context<Self>) {
        self.items = items;
        self.refresh(cx);
    }

    /// Offers more, after what there is.
    pub fn append(&mut self, items: Vec<PaletteItem>, cx: &mut Context<Self>) {
        self.items.extend(items);
        self.refresh(cx);
    }

    /// The items are those of what is typed now: the Enter that waited for them runs.
    pub fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stale = false;
        if let Some(aside) = self.entered.take() {
            self.enter(aside, window, cx);
        }
    }

    fn enter(&mut self, aside: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.stale {
            self.entered = Some(aside);
        } else if let Some(id) = self.selected().map(|item| item.id.clone()) {
            self.run(&id, aside, window, cx);
        }
    }

    /// As if it was typed; the caret is after it.
    pub fn set_query(&mut self, text: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.into();
        self.query.update(cx, |query, cx| {
            let end = text.len();
            query.set_value(text, window, cx);
            query.set_selected_range(end..end, cx);
        });
        (self.stale, self.entered) = (self.asks, None);
        self.refresh(cx);
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The item Enter would run.
    pub fn selected(&self) -> Option<&PaletteItem> {
        self.selected.map(|i| &self.items[i])
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open() {
            return;
        }
        self.open = Some(self.overlays.update(cx, |overlays, cx| overlays.open(OverlayKind::Palette, window, cx)));
        self.query.update(cx, |query, cx| {
            query.set_value("", window, cx);
            query.focus(window, cx);
        });
        (self.stale, self.entered) = (self.asks, None);
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let typed = self.query.read(cx).value();
        self.ranked = rank(&self.items, typed.strip_prefix(SYMBOL).unwrap_or(&typed));
        let first = self.enabled().next();
        self.select(first, cx);
    }

    /// Selects an item and reveals its row; without one, the top of the list.
    fn select(&mut self, item: Option<usize>, cx: &mut Context<Self>) {
        self.selected = item;
        let place = item.and_then(|i| drawn_index(&self.ranked, i)).unwrap_or(0);
        // (with the first of a section its heading comes too)
        self.scroll.scroll_to_item(if matches!(drawn_at(&self.ranked, place.saturating_sub(1)), Some(Err(_))) { place - place.min(1) } else { place }, ScrollStrategy::Nearest);
        self.scroll.scroll_to_item(place, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The items Enter can run, top to bottom.
    fn enabled(&self) -> impl Iterator<Item = usize> + '_ {
        self.ranked.iter().flat_map(|(_, rows)| rows).map(|(i, _)| *i).filter(|&i| !self.items[i].disabled)
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let rows: Vec<usize> = self.enabled().collect();
        let Some(at) = rows.iter().position(|&i| Some(i) == self.selected) else { return };
        let next = rows[(at + if forward { 1 } else { rows.len() - 1 }) % rows.len()];
        self.select(Some(next), cx);
    }

    /// Runs an item by its id, if it is still offered: the items may have been replaced since the
    /// row that was clicked was drawn.
    fn run(&mut self, item: &SharedString, aside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open else { return };
        if !self.items.iter().any(|i| i.id == *item && !i.disabled) {
            return;
        }
        if self.overlays.update(cx, |overlays, cx| overlays.commit(open, window, cx)) == CommitOutcome::Committed {
            self.open = None;
            cx.emit(PaletteEvent::Run { id: item.clone(), aside });
            cx.notify();
        }
    }

    fn row(&self, place: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let (p, t, s, radius) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing(), cx.kit().radius_md());
        let (i, spans) = match drawn_at(&self.ranked, place)? {
            Ok(row) => row,
            Err(section) => {
                let heading = h_flex().h(px(ROW)).items_end().px(px(s.sm)).pb(px(s.xs)).text_size(px(t.xs)).font_weight(FontWeight::SEMIBOLD).text_color(p.text.muted.hsla());
                return Some(heading.child(read(section.clone())).into_any_element());
            }
        };
        let (item, selected) = (&self.items[i], self.selected == Some(i));
        let id = item.id.clone();
        let row = h_flex()
            .id(ElementId::Name(item.id.clone()))
            .h(px(ROW))
            .w_full()
            .px(px(s.sm))
            .gap(px(s.sm))
            .rounded(radius)
            .role(gpui_kit::Role::ListBoxOption)
            .aria_label(item.label.clone())
            .aria_selected(selected)
            .map(|this| match (item.disabled, selected) {
                (true, _) => this.opacity(0.5),
                (_, true) => this.relative().bg(p.bg.selected.hsla()).child(crate::selection_mark(cx)),
                _ => this.hover(|style| style.bg(p.bg.hover.hsla())),
            })
            .when(!item.disabled, |this| this.cursor_pointer().on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| this.run(&id, event.modifiers().platform, window, cx))))
            .child(div().min_w_0().truncate().when(selected, |this| this.font_weight(FontWeight::SEMIBOLD)).child(HighlightedText::new(item.label.clone(), spans.to_vec())))
            .child(div().flex_1().min_w_0().truncate().text_size(px(t.sm)).text_color(p.text.muted.hsla()).children(item.detail.clone().map(read)))
            .children(item.shortcut.clone().map(Kbd::new));
        Some(seen(row))
    }
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(id) = self.open else { return div().absolute() };
        let (p, s) = (cx.kit().palette(), cx.kit().spacing());
        let count = self.ranked.iter().map(|(_, rows)| 1 + rows.len()).sum::<usize>();
        let card = crate::shells::card(cx)
            .w(px(620.))
            .max_w_full()
            .h(px(440.))
            .max_h_full()
            .rounded(cx.kit().radius_lg())
            // Before the field sees them: there they would move its caret.
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.step(true, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.step(false, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, enter: &Enter, window, cx| this.enter(enter.secondary, window, cx)))
            .child(div().flex_none().p(px(s.md)).bg(p.bg.panel.hsla()).border_b_1().border_color(p.border.subtle.hsla()).child(SearchInput::new(&self.query).size(crate::ControlSize::Lg)))
            .child(if count == 0 {
                if self.stale {
                    EmptyState::new("Searching…").into_any_element()
                } else {
                    EmptyState::new("No matches").description("Try a shorter name or clear the search.").into_any_element()
                }
            } else {
                let rows = uniform_list("palette-results", count, cx.processor(|this, range: Range<usize>, _, cx| range.filter_map(|place| this.row(place, cx)).collect::<Vec<_>>()));
                div().relative().flex_1().min_h_0().px(px(s.sm)).pb(px(s.sm)).child(rows.track_scroll(&self.scroll).size_full()).vertical_scrollbar(&self.scroll).into_any_element()
            });
        div().absolute().children(overlay_layer(&self.overlays, id, crate::shells::Dock::Top, "Command palette".into(), card, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::ACTIONS;

    fn labels(items: &[PaletteItem], ranked: &Ranked) -> Vec<String> {
        ranked.iter().flat_map(|(_, rows)| rows).map(|(i, _)| items[*i].label.to_string()).collect()
    }

    #[test]
    fn an_empty_query_lists_everything_once_by_section() {
        let items: Vec<PaletteItem> = ACTIONS.iter().map(Into::into).collect();
        let ranked = rank(&items, "  ");
        assert_eq!(labels(&items, &ranked).len(), items.len());
        let mut sections: Vec<_> = ranked.iter().map(|(name, _)| name.clone()).collect();
        sections.sort();
        sections.dedup();
        assert_eq!(sections.len(), ranked.len());
    }

    #[test]
    fn a_row_is_drawn_after_the_headings_above_it() {
        let item = |id: &str, section: &str| PaletteItem::new(id.to_string(), id.to_string(), section.to_string());
        let items = [item("a", "One"), item("b", "Two"), item("c", "One"), item("d", "Two"), item("e", "Three")];
        // One, a, c, Two, b, d, Three, e
        let ranked = rank(&items, "");
        assert_eq!([0, 1, 2, 3, 4].map(|i| drawn_index(&ranked, i)), [Some(1), Some(4), Some(2), Some(5), Some(7)]);
        assert_eq!(drawn_index(&ranked, 9), None);
        let drawn: Vec<String> = (0..9).map_while(|place| drawn_at(&ranked, place)).map(|row| row.map_or_else(|heading| heading.to_string(), |(i, _)| items[i].id.to_string())).collect();
        assert_eq!(drawn, ["One", "a", "c", "Two", "b", "d", "Three", "e"]);
    }

    #[test]
    fn what_is_always_there_is_last_when_it_does_not_match() {
        let row = |id: &'static str, always| PaletteItem { always, ..PaletteItem::new(id, id, "One") };
        let items = [row("Browse", true), row("site", false), row("desk", false)];
        assert_eq!(labels(&items, &rank(&items, "site")), ["site", "Browse"]);
        assert_eq!(labels(&items, &rank(&items, "zzz")), ["Browse"]);
    }

    #[test]
    fn what_was_found_elsewhere_keeps_its_order_and_comes_first() {
        let found = |id: &'static str| PaletteItem { found: Some(Vec::from([0..1, 2..3])), ..PaletteItem::new(id, id, "Files") };
        let items = [PaletteItem::new("site", "site", "Projects"), found("longer.rs"), found("b.rs")];
        let ranked = rank(&items, "site");
        assert_eq!(labels(&items, &ranked), ["longer.rs", "b.rs", "site"]);
        assert_eq!(ranked[0].1[0].1, [0..1, 2..3]);
        assert_eq!(labels(&items, &rank(&items, "x")), ["longer.rs", "b.rs"]);
    }

    #[test]
    fn a_query_puts_the_best_action_first() {
        let items: Vec<PaletteItem> = ACTIONS.iter().map(Into::into).collect();
        for (query, best) in [("nst", "New shell tab"), ("split right", "Split pane right"), ("zoom pane", "Zoom pane"), ("quit", "Quit Deckhand")] {
            assert_eq!(labels(&items, &rank(&items, query))[0], best, "{query}");
        }
        assert!(rank(&items, "zzzz").is_empty());
    }
}
