use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ElementId, Entity, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    component::{Icon, h_flex, input::InputState, v_flex},
    div,
    prelude::*,
    px,
};

use crate::{
    fuzzy::fuzzy_match,
    primitives::{Button, EmptyState, HighlightedText, ScrollArea, SearchInput, StatusPill, Tone, read},
    theme::KitThemeExt as _,
};

/// A page of the settings.
#[derive(Clone)]
pub struct SettingsNavItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<Icon>,
    /// Words that find it besides its label: the settings on it, and what people call them.
    pub keywords: SharedString,
}

impl SettingsNavItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), icon: None, keywords: SharedString::default() }
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn keywords(mut self, keywords: impl Into<SharedString>) -> Self {
        self.keywords = keywords.into();
        self
    }
}

/// The pages a search leaves, in their usual order so the list does not jump about while typing,
/// each with the parts of its label to highlight. A keyword must appear as it is typed; a label
/// matches loosely.
pub fn filter_settings(items: &[SettingsNavItem], query: &str) -> Vec<(usize, Vec<std::ops::Range<usize>>)> {
    let words = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match fuzzy_match(query, &item.label) {
            Some(found) => Some((i, found.spans)),
            None => item.keywords.to_lowercase().contains(&words).then(|| (i, Vec::new())),
        })
        .collect()
}

type NavHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// Settings: a flat, searchable list of pages, one page, and a sentence saying what it applies to.
#[derive(IntoElement)]
pub struct SettingsShell {
    id: ElementId,
    items: Vec<SettingsNavItem>,
    selected: SharedString,
    on_select: Option<NavHandler>,
    search: Entity<InputState>,
    scope: Option<SharedString>,
    dirty: bool,
    actions: Vec<AnyElement>,
    page: Vec<AnyElement>,
}

impl SettingsShell {
    pub fn new(id: impl Into<ElementId>, items: Vec<SettingsNavItem>, selected: impl Into<SharedString>, search: &Entity<InputState>) -> Self {
        Self { id: id.into(), items, selected: selected.into(), on_select: None, search: search.clone(), scope: None, dirty: false, actions: Vec::new(), page: Vec::new() }
    }

    pub fn on_select(mut self, handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Where these settings apply: "On this Mac, for every project."
    pub fn scope(mut self, scope: impl Into<SharedString>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    /// The page holds changes that are not applied yet.
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl ParentElement for SettingsShell {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.page.extend(elements);
    }
}

impl RenderOnce for SettingsShell {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s, radius) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing(), cx.kit().radius_sm());
        let found = filter_settings(&self.items, &self.search.read(cx).value());
        let title = self.items.iter().find(|item| item.id == self.selected).map(|item| item.label.clone()).unwrap_or_default();
        let nothing = found.is_empty();
        let nav = found.into_iter().map(|(i, spans)| {
            let item = self.items[i].clone();
            let selected = item.id == self.selected;
            let (id, handler) = (item.id.clone(), self.on_select.clone());
            let ink = if selected { p.text.primary } else { p.text.secondary };
            h_flex()
                .id(ElementId::Name(item.id.clone()))
                .w_full()
                .h(px(30.))
                .px(px(s.sm))
                .gap(px(s.sm))
                .rounded(radius)
                .text_color(ink.hsla())
                .role(gpui_kit::Role::Tab)
                .aria_label(item.label.clone())
                .aria_selected(selected)
                .map(|this| if selected { this.bg(p.bg.selected.hsla()).font_weight(FontWeight::MEDIUM) } else { this.hover(|style| style.bg(p.bg.hover.hsla())) })
                .children(item.icon)
                .child(HighlightedText::new(item.label, spans))
                .when_some(handler, |this, handler| this.cursor_pointer().on_click(move |_, window, cx| handler(&id, window, cx)))
        });
        h_flex()
            .id(self.id)
            .size_full()
            .items_stretch()
            .bg(p.bg.base.hsla())
            .text_color(p.text.primary.hsla())
            .text_size(px(t.md))
            .child(
                v_flex()
                    .flex_none()
                    .w(px(232.))
                    .h_full()
                    .bg(p.bg.panel.hsla())
                    .border_r_1()
                    .border_color(p.border.subtle.hsla())
                    .child(div().flex_none().p(px(s.md)).child(SearchInput::new(&self.search).accessibility_label("Search settings")))
                    .child(if nothing {
                        EmptyState::new("No matching settings").into_any_element()
                    } else {
                        ScrollArea::new("settings-nav").child(v_flex().px(px(s.sm)).pb(px(s.sm)).gap(px(s.xxs)).children(nav)).into_any_element()
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        h_flex()
                            .flex_none()
                            .px(px(s.xl))
                            .pt(px(s.lg))
                            .pb(px(s.md))
                            .gap(px(s.sm))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(s.xxs))
                                    .child(div().text_size(px(t.xl)).font_weight(FontWeight::SEMIBOLD).child(read(title)))
                                    .when_some(self.scope, |this, scope| this.child(div().text_size(px(t.sm)).text_color(p.text.muted.hsla()).child(scope))),
                            )
                            .when(self.dirty, |this| this.child(StatusPill::new(Tone::Warning, "Unsaved changes")))
                            .children(self.actions),
                    )
                    .child(ScrollArea::new("settings-page").child(v_flex().px(px(s.xl)).pb(px(s.xl)).gap(px(s.xl)).children(self.page))),
            )
    }
}

/// Settings that belong together, in one card. Without a title or description it is the card alone.
#[derive(IntoElement)]
pub struct SettingsGroup {
    title: SharedString,
    description: Option<SharedString>,
    rows: Vec<AnyElement>,
}

impl SettingsGroup {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), description: None, rows: Vec::new() }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
}

impl ParentElement for SettingsGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

impl RenderOnce for SettingsGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s, radius) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing(), cx.kit().radius_md());
        let rows = self.rows.into_iter().enumerate().map(|(i, row)| div().when(i > 0, |this| this.border_t_1().border_color(p.border.subtle.hsla())).child(row));
        v_flex()
            .w_full()
            .max_w(px(820.))
            .gap(px(s.sm))
            .when(!self.title.is_empty() || self.description.is_some(), |this| {
                this.child(
                    v_flex()
                        .gap(px(s.xxs))
                        .text_size(px(t.sm))
                        .when(!self.title.is_empty(), |this| this.child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.text.secondary.hsla()).child(read(self.title))))
                        .when_some(self.description, |this, text| this.child(div().text_color(p.text.muted.hsla()).child(read(text)))),
                )
            })
            .child(v_flex().rounded(radius).border_1().border_color(p.border.subtle.hsla()).bg(p.bg.elevated.hsla()).shadow(vec![p.elevation.low.to_box_shadow()]).children(rows))
    }
}

/// One setting: what it is, what it does, and its control, which is as wide as it says: give a text
/// field a width.
#[derive(IntoElement)]
pub struct SettingRow {
    id: ElementId,
    label: SharedString,
    description: Option<SharedString>,
    error: Option<SharedString>,
    on_revert: Option<crate::primitives::ClickHandler>,
    control: AnyElement,
}

impl SettingRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self { id: id.into(), label: label.into(), description: None, error: None, on_revert: None, control: control.into_any_element() }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Why its value was refused, and what to do.
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// Marks it as changed and not applied, with a way back.
    pub fn on_revert(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_revert = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let note = |text: SharedString, color: crate::Color| div().text_size(px(t.sm)).text_color(color.hsla()).child(read(text));
        h_flex()
            .id(self.id)
            .w_full()
            .min_h(px(46.))
            .px(px(s.lg))
            .py(px(s.sm + s.xxs))
            .flex_wrap()
            .gap_x(px(s.lg))
            .gap_y(px(s.sm))
            .child(
                v_flex()
                    .flex_1()
                    // Allow the controls to wrap as a unit before the label becomes a column of letters.
                    .flex_basis(px(t.md * 10.))
                    .min_w_0()
                    .gap(px(s.xxs))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(p.text.primary.hsla()).child(read(self.label)))
                    .when_some(self.description, |this, text| this.child(note(text, p.text.muted)))
                    .when_some(self.error, |this, text| this.child(note(text, p.status.danger))),
            )
            .child(
                h_flex()
                    .max_w_full()
                    .flex_wrap()
                    .gap(px(s.sm))
                    .when_some(self.on_revert, |this, handler| this.child(Button::new("revert").label("Revert").ghost().on_click(move |event, window, cx| handler(event, window, cx))))
                    .child(self.control),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_labels_loosely_and_keywords_literally_in_page_order() {
        let items = [
            SettingsNavItem::new("appearance", "Appearance").keywords("theme look dark light font"),
            SettingsNavItem::new("sessions", "Sessions & Files").keywords("folder chats"),
            SettingsNavItem::new("keyboard", "Keyboard").keywords("shortcuts keys"),
        ];
        let ids = |query| filter_settings(&items, query).into_iter().map(|(i, _)| items[i].id.to_string()).collect::<Vec<_>>();
        assert_eq!(ids(""), ["appearance", "sessions", "keyboard"]);
        assert_eq!(ids("Theme"), ["appearance"]);
        assert_eq!(ids("sf"), ["sessions"]);
        assert_eq!(ids("ke"), ["keyboard"]);
        assert!(ids("zzz").is_empty());
        assert_eq!(filter_settings(&items, "key")[0].1.first(), Some(&(0..3)));
    }
}
