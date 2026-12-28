//! Tier 2: whole pages and forms, laid out by the design system so a panel only says what is in them.

use deckhand_kit::{
    Area, AreaScope, Badge, ConfirmModal, Crumb, DataTable, Density, EmptyState, FormModal, FormSheet, HeaderTabs, InspectorPanel, InspectorSection, ListDetailShell, SettingRow, SettingsGroup,
    SettingsNavItem, SettingsShell, TreeList, TreeRow, WorkspacePage, enter_area, header_bar, held_list,
};
use gpui_kit::{AppContext as _, Entity, component::input::InputState, div, prelude::*, px};
use gpui_shell::{ComponentCallbackArgument, ComponentDescriptor, DraggedPaths, DraggedPathsPreview, MethodDescriptor};

use super::{
    controls::{boxed, spacing_methods},
    states::{InlineEditSlot, MenuSlot, OverlaySlot, PaletteSlot, RowListSlot, TableSlot, TreeSlot},
    *,
};

const AREAS: &[&str] = &["none", "atlas", "dock"];

fn action(docs: &'static str) -> MethodDescriptor {
    method("action", docs, vec![element("element")])
}

fn description(docs: &'static str) -> MethodDescriptor {
    method("description", docs, vec![text("text")])
}

fn form_methods() -> Vec<MethodDescriptor> {
    vec![
        description("A sentence under the title."),
        method("footer_action", "Something at the footer's start: a \"Delete…\" button, a link.", vec![element("element")]),
        method("submit_label", "The verb on the primary button: \"Create job\", not \"OK\".", vec![text("label")]),
        switch("submit_disabled", "The form cannot be sent as it is. Say why in it."),
        switch("submitting", "It has been sent and not answered."),
        method("width", "Its width in pixels.", vec![number("pixels")]),
        method("height", "Explicit height in pixels. A sheet is always as tall as the window.", vec![number("pixels")]),
        switch("frameless", "Edge-to-edge modal without the default header, padding or Cancel/Submit footer."),
        switch("held", "The user cannot leave it now: not by Escape, ×, Cancel or a click outside. Say why in it. Escape is then for what has the keyboard, such as a terminal."),
        handler("on_submit", "(cx: Context) => void", "Runs on the primary button, on Enter in a field and on ⌘Enter in a text area. End a successful one with `state.commit()`."),
        handler("on_close", "(committed: boolean, cx: Context) => void", "Runs when it closes: `true` after `state.commit()`, `false` when the user left it."),
    ]
}

/// Nothing while its state is closed. The two forms are one type with a parameter the kit keeps to itself.
macro_rules! form {
    ($form:ident) => {
        |mut built| {
            let slot = built.state::<OverlaySlot>(0)?;
            slot.on_close.replace(built.handler("on_close")?);
            let footer = built.element("footer_action")?;
            let open = *slot.open.borrow();
            let children = built.request.take_children()?;
            let Some(id) = open else { return built.finish(div().absolute()) };
            let mut this = $form::new(&slot.overlays, id, built.arg_text(1))
                .submit_disabled(built.on("submit_disabled"))
                .submitting(built.on("submitting"))
                .frameless(built.on("frameless"))
                .held(built.on("held"))
                .children(children);
            if let Some(text) = built.text("description") {
                this = this.description(text);
            }
            if let Some(footer) = footer {
                this = this.footer(footer);
            }
            if let Some(label) = built.text("submit_label") {
                this = this.submit_label(label);
            }
            if let Some(width) = built.number("width") {
                this = this.width(px(width));
            }
            if let Some(height) = built.number("height") {
                this = this.height(px(height));
            }
            if let Some(handler) = built.handler("on_submit")? {
                this = this.on_submit(move |window, cx| handler.call(&[], window, cx));
            }
            built.finish(div().absolute().child(this))
        }
    };
}

/// A list of `[id, label, …]` rows.
fn text_rows(argument: Option<&ComponentArgument>) -> Vec<Vec<SharedString>> {
    match argument {
        Some(ComponentArgument::Array(rows)) => rows.iter().map(|row| as_texts(Some(row))).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn all(for_mods: bool) -> Vec<ComponentDescriptor> {
    let mut all = vec![
        component("SettingsGroup", "Settings that belong together, in one card: its children are `SettingRow`s.", vec![text("title")], vec![description("What they are about.")], |mut built| {
            let mut this = SettingsGroup::new(built.arg_text(0)).children(built.request.take_children()?);
            if let Some(text) = built.text("description") {
                this = this.description(text);
            }
            built.finish_in_box(this)
        }),
        component(
            "SettingRow",
            "One setting: what it is, what it does, and its control.",
            vec![text("id"), text("label"), element("control")],
            vec![
                description("What it does."),
                method("error", "Why its value was refused, and what to do.", vec![text("text")]),
                handler("on_revert", "(cx: Context) => void", "Marks it as changed and not applied, with a way back."),
            ],
            |mut built| {
                let control = built.said.arg(2).cloned().context("SettingRow has no control")?;
                let control = built.request.resolve_element(&control)?;
                let mut this = SettingRow::new(built.arg_text(0), built.arg_text(1), control).error(built.text("error"));
                if let Some(text) = built.text("description") {
                    this = this.description(text);
                }
                if let Some(handler) = built.handler("on_revert")? {
                    this = this.on_revert(move |_, window, cx| handler.call(&[], window, cx));
                }
                built.finish_in_box(this)
            },
        ),
        component(
            "DataTable",
            "Rows and columns over a `TableState`: click a header to sort, arrows to move the selection.",
            vec![state("state", "TableState"), text("label")],
            vec![
                method("density", "How tall its rows are.", vec![one_of("density", &["compact", "regular", "comfortable"])]),
                handler("on_select", "(id: string, cx: Context) => void", "Runs when a row is chosen."),
                handler("on_open", "(id: string, cx: Context) => void", "Runs on a double click."),
            ],
            |built| {
                let slot = built.state::<TableSlot>(0)?;
                slot.on_select.replace(built.handler("on_select")?);
                slot.on_open.replace(built.handler("on_open")?);
                let density = match built.text("density").as_deref() {
                    Some("compact") => Density::Compact,
                    Some("comfortable") => Density::Comfortable,
                    _ => Density::Regular,
                };
                let this = DataTable::new(&slot.state, built.arg_text(1)).density(density);
                built.finish(div().size_full().child(this))
            },
        ),
    ];
    if for_mods {
        return all;
    }
    all.extend([
        component(
            "HeldList",
            "What there is to choose from while a key is held, over the window. It takes neither the keyboard nor the mouse, so whoever hears the key moves the choice.",
            vec![text("label")],
            vec![
                switch("open", "It is there. Without this it is nothing at all."),
                method(
                    "option",
                    "The next thing to choose: its name for a screen reader, what is drawn, and whether it is the one chosen.",
                    vec![text("label"), element("content"), Arg::new("chosen", ArgumentSchema::Boolean)],
                ),
            ],
            |mut built| {
                if !built.on("open") {
                    return built.finish(div().absolute());
                }
                let mut options = Vec::new();
                for call in built.said.calls("option") {
                    let content = built.request.resolve_element(call.get(1).context("an option has no content")?)?;
                    options.push((as_text(given(call, 0)).unwrap_or_default(), content, matches!(given(call, 2), Some(ComponentArgument::Boolean(true)))));
                }
                let label = built.arg_text(0);
                let list = built.request.with_window_app(|window, cx| Ok(held_list(label, options, window, cx)))?;
                built.finish(div().absolute().child(list))
            },
        ),
        component(
            "Area",
            "A column in the colours of a part of Deckhand that has its own: `atlas` is violet, `dock` green. Say it once around the place (a page, a dialog): its header, primary buttons, chosen rows and accents follow. \
             `none` is as if it were not there.",
            vec![one_of("name", AREAS)],
            vec![],
            |mut built| {
                let area = Area::ALL.into_iter().find(|area| built.arg_text(0) == area.name());
                // what is in it is made here, and drawn later: both are done in the area
                let was = built.themed(|_, cx| enter_area(area, cx))?;
                let children = built.request.take_children();
                built.themed(|_, cx| enter_area(was, cx))?;
                built.finish(AreaScope::new(area).children(children?))
            },
        ),
        component("HeaderBar", "The bar at the top of a place: a row with a line under it, tinted in an `Area`.", vec![], spacing_methods(), |built| boxed(built, |_, cx| header_bar(None, cx))),
        component(
            "HeaderTabs",
            "The pages of a place, in its `HeaderBar`. Give each its name, and how much waits in it: 0 for nothing.",
            vec![text("id"), texts("names"), optional(Arg::new("counts", ArgumentSchema::Array(Box::new(ArgumentSchema::Number))))],
            vec![
                method("index", "The one that is shown, from 0; -1 while none of them is.", vec![number("index")]),
                handler("on_select", "(index: number, cx: Context) => void", "Runs when one is pressed, the one that is shown too."),
            ],
            |built| {
                let counts: Vec<usize> = match built.arg(2) {
                    Some(ComponentArgument::Array(counts)) => counts.iter().map(|count| as_number(Some(count)).unwrap_or_default().max(0.) as usize).collect(),
                    _ => Vec::new(),
                };
                let pages = as_texts(built.arg(1)).into_iter().enumerate().map(|(i, name)| (name, counts.get(i).copied().unwrap_or_default()));
                let mut this = HeaderTabs::new(built.arg_text(0), pages).selected(built.number("index").filter(|index| *index >= 0.).map(|index| index as usize));
                if let Some(handler) = built.handler("on_select")? {
                    this = this.on_select(move |index, window, cx| handler.call(&[ComponentCallbackArgument::Number(*index as f64)], window, cx));
                }
                built.finish(div().flex().flex_none().h_full().child(this))
            },
        ),
        component(
            "RowList",
            "A long list of one-line rows over a `RowListState`, under headings that fold. ↑ and ↓ move the selection, Enter opens it. It fills the space there is and draws only what is on screen.",
            vec![state("state", "RowListState")],
            vec![
                handler("on_open", "(id: string, aside: boolean, cx: Context) => void", "Runs when a row is clicked, or chosen with Enter. `aside`: with ⌘."),
                handler("on_act", "(id: string, button: string, cx: Context) => void", "Runs when a button of a row is pressed, or its key."),
            ],
            |built| {
                let slot = built.state::<RowListSlot>(0)?;
                slot.on_open.replace(built.handler("on_open")?);
                slot.on_act.replace(built.handler("on_act")?);
                built.finish(div().size_full().child(slot.list))
            },
        ),
        component(
            "WorkspacePage",
            "A page: where you are, its modes and actions, the work, and an optional rail on the right.",
            vec![text("id"), texts("path")],
            vec![
                method("top_bar", "A `HeaderBar` of the page's own, in place of the path and all that is beside it.", vec![element("element")]),
                method("status", "A `StatusPill` after the path.", vec![element("element")]),
                method("modes", "The mode switcher: a `SegmentedControl`.", vec![element("element")]),
                action("A button at the end of the header. More than one is allowed."),
                method("right_rail", "What is beside the work, and its width in pixels.", vec![element("element"), number("width")]),
                handler("on_crumb", "(index: number, cx: Context) => void", "Runs when a step of the path before the last is clicked."),
            ],
            |mut built| {
                let handler = built.handler("on_crumb")?;
                let path = as_texts(built.arg(1));
                let last = path.len().saturating_sub(1);
                let path = path.into_iter().enumerate().map(|(i, label)| match handler.clone() {
                    Some(handler) if i < last => Crumb::new(label).on_click(move |_, window, cx| handler.call(&[ComponentCallbackArgument::Number(i as f64)], window, cx)),
                    _ => Crumb::new(label),
                });
                let mut this = WorkspacePage::new(built.arg_text(0), path);
                if let Some(header) = built.element("top_bar")? {
                    this = this.header(header);
                }
                if let Some(status) = built.element("status")? {
                    this = this.status(status);
                }
                if let Some(modes) = built.element("modes")? {
                    this = this.modes(modes);
                }
                for action in built.elements("action")? {
                    this = this.action(action);
                }
                let width = built.call("right_rail").and_then(|call| as_number(given(call, 1)));
                if let (Some(rail), Some(width)) = (built.element("right_rail")?, width) {
                    this = this.right_rail(rail, px(width));
                }
                this = this.children(built.request.take_children()?);
                built.finish(crate::shell::workspace_frame().child(this))
            },
        ),
        component(
            "ListDetailShell",
            "A list, and the thing chosen in it. The divider between them drags. With an `InputState` there is a search field over the list.",
            vec![text("id"), text("title"), optional(state("search", "InputState"))],
            vec![
                method("count", "How many things are in the list.", vec![number("count")]),
                action("A button beside the list's title: \"New job\"."),
                method("filter", "A control under the search field.", vec![element("element")]),
                method("row", "The next row of the list.", vec![element("element")]),
                method("empty_list", "What it says without rows: whether a filter hides them, or there are none.", vec![text("title"), optional(text("description"))]),
                method("detail", "The chosen thing.", vec![element("element")]),
                method("empty_detail", "What it says with nothing chosen.", vec![text("title"), optional(text("description"))]),
                method("list_width", "The list's width in pixels, and how far it can be dragged.", vec![number("width"), number("min"), number("max")]),
            ],
            |mut built| {
                fn empty(call: &[ComponentArgument]) -> EmptyState {
                    let this = EmptyState::new(as_text(given(call, 0)).unwrap_or_default());
                    match as_text(given(call, 1)) {
                        Some(text) => this.description(text),
                        None => this,
                    }
                }
                let mut this = ListDetailShell::new(built.arg_text(0), built.arg_text(1));
                if let Some(count) = built.number("count") {
                    this = this.count(count.max(0.) as usize);
                }
                if built.arg(2).is_some() {
                    this = this.search(&built.state::<Entity<InputState>>(2)?);
                }
                if let Some(call) = built.call("empty_list") {
                    this = this.empty_list(empty(call));
                }
                if let Some(call) = built.call("empty_detail") {
                    this = this.empty_detail(empty(call));
                }
                if let Some([width, min, max]) = built.call("list_width") {
                    let pixels = |argument| px(as_number(Some(argument)).unwrap_or_default());
                    this = this.list_width(pixels(width), pixels(min)..pixels(max));
                }
                for action in built.elements("action")? {
                    this = this.action(action);
                }
                for filter in built.elements("filter")? {
                    this = this.filter(filter);
                }
                for row in built.elements("row")? {
                    this = this.row(row);
                }
                this = this.detail(built.element("detail")?);
                built.finish(div().size_full().child(this))
            },
        ),
        component(
            "SettingsShell",
            "Settings: a flat, searchable list of pages, one page (its children), and a sentence saying what it applies to. A page is `[id, label, icon?, keywords?]`.",
            vec![text("id"), Arg::new("pages", ArgumentSchema::Array(Box::new(ArgumentSchema::Array(Box::new(ArgumentSchema::String))))), text("page"), state("search", "InputState")],
            vec![
                method("scope", "Where these settings apply: \"On this Mac, for every project.\"", vec![text("text")]),
                switch("dirty", "The page holds changes that are not applied yet."),
                action("A button in the page's header."),
                handler("on_select", "(page: string, cx: Context) => void", "Runs when another page is chosen."),
            ],
            |mut built| {
                let pages = text_rows(built.arg(1)).into_iter().filter_map(|row| {
                    let mut item = SettingsNavItem::new(row.first()?.clone(), row.get(1)?.clone());
                    if let Some(name) = row.get(2).filter(|name| !name.is_empty()) {
                        item = item.icon(icon(name));
                    }
                    Some(match row.get(3) {
                        Some(words) => item.keywords(words.clone()),
                        None => item,
                    })
                });
                let search = built.state::<Entity<InputState>>(3)?;
                let mut this = SettingsShell::new(built.arg_text(0), pages.collect(), built.arg_text(2), &search).dirty(built.on("dirty"));
                if let Some(text) = built.text("scope") {
                    this = this.scope(text);
                }
                if let Some(handler) = built.handler("on_select")? {
                    this = this.on_select(move |page, window, cx| handler.text(page, window, cx));
                }
                for action in built.elements("action")? {
                    this = this.action(action);
                }
                this = this.children(built.request.take_children()?);
                built.finish(div().size_full().child(this))
            },
        ),
        component(
            "FormModal",
            "A form to finish or leave before anything else, drawn while its `OverlayState` is open.",
            vec![state("state", "OverlayState"), text("title")],
            form_methods(),
            form!(FormModal),
        ),
        component(
            "FormSheet",
            "A longer form beside the page it is about, drawn while its `OverlayState` is open.",
            vec![state("state", "OverlayState"), text("title")],
            form_methods(),
            form!(FormSheet),
        ),
        component(
            "ConfirmModal",
            "One question with two answers. `title` asks it; `message` says what will happen. Never for what the core asks to confirm: the window draws that itself.",
            vec![state("state", "OverlayState"), text("title"), text("message")],
            vec![
                method("confirm_label", "The verb that answers yes: \"Delete job\".", vec![text("label")]),
                method("cancel_label", "The other answer.", vec![text("label")]),
                switch("danger", "Confirming destroys something."),
                handler("on_confirm", "(cx: Context) => void", "Runs after yes; it has closed."),
                handler("on_close", "(committed: boolean, cx: Context) => void", "Runs when it closes: `true` after yes."),
            ],
            |built| {
                let slot = built.state::<OverlaySlot>(0)?;
                slot.on_close.replace(built.handler("on_close")?);
                let open = *slot.open.borrow();
                let Some(id) = open else { return built.finish(div().absolute()) };
                let mut this = ConfirmModal::new(&slot.overlays, id, built.arg_text(1), built.arg_text(2));
                if let Some(label) = built.text("confirm_label") {
                    this = this.confirm_label(label);
                }
                if let Some(label) = built.text("cancel_label") {
                    this = this.cancel_label(label);
                }
                if built.on("danger") {
                    this = this.danger();
                }
                if let Some(handler) = built.handler("on_confirm")? {
                    this = this.on_confirm(move |window, cx| handler.call(&[], window, cx));
                }
                built.finish(div().absolute().child(this))
            },
        ),
        component(
            "InlineEditRow",
            "A named value that is edited where it is shown: Enter saves, Escape puts the old value back.",
            vec![state("state", "InlineEditState")],
            vec![handler("on_save", "(value: string, cx: Context) => void", "Runs when the user saves another value.")],
            |built| {
                let slot = built.state::<InlineEditSlot>(0)?;
                slot.on_save.replace(built.handler("on_save")?);
                built.finish_in_box(slot.row)
            },
        ),
        component(
            "CommandPalette",
            "Everything there is to run, searched by name. Draw it at the end of an overlay panel: it shows while its state is open.",
            vec![state("state", "PaletteState")],
            vec![
                handler("on_run", "(id: string, cx: Context) => void", "Runs with the chosen item's id; it has closed. For an action: `run(id)`."),
                handler("on_aside", "(id: string, cx: Context) => void", "Runs instead of `on_run` when the item is chosen with ⌘, to open it beside what is there."),
                handler("on_type", "(text: string, cx: Context) => void", "Runs with what is typed, at each change by the user."),
            ],
            |built| {
                let slot = built.state::<PaletteSlot>(0)?;
                slot.on_run.replace(built.handler("on_run")?);
                slot.on_aside.replace(built.handler("on_aside")?);
                slot.on_type.replace(built.handler("on_type")?);
                built.finish_in_box(slot.palette)
            },
        ),
        component(
            "ContextMenu",
            "A menu at the pointer: what can be done with the thing that was pressed. Draw it anywhere in the panel: it shows while its state is open.",
            vec![state("state", "MenuState")],
            vec![handler("on_run", "(id: string, cx: Context) => void", "Runs with the chosen item's id; the menu has closed.")],
            |built| {
                let slot = built.state::<MenuSlot>(0)?;
                slot.on_run.replace(built.handler("on_run")?);
                built.finish_in_box(slot.menu)
            },
        ),
        component(
            "DropArea",
            "Its children, with files to be dropped anywhere on them, over what the window draws there too. It fills the space there is.",
            vec![text("id")],
            vec![
                files_dropped(),
                method("on_tab_drop", "For internal tab drags: tab IDs allowed to join the center, split left/right, or split up/down. Only an allowed destination is highlighted and runs the handler.", vec![
                    Arg::new("handler", ArgumentSchema::Callback("(tab: number, zone: 'center' | 'left' | 'right' | 'up' | 'down', cx: Context) => void")),
                    Arg::new("center", ArgumentSchema::Array(Box::new(ArgumentSchema::Number))),
                    Arg::new("horizontal", ArgumentSchema::Array(Box::new(ArgumentSchema::Number))),
                    Arg::new("vertical", ArgumentSchema::Array(Box::new(ArgumentSchema::Number))),
                ]),
                handler("on_outside", "(folders: string[], files: string[], cx: Context) => void", "Instead of `on_drop`: runs when what the Finder has is dropped on it. The window's own rows and tabs are not for it."),
            ],
            |mut built| {
                let (dropped, outside) = (built.handler("on_drop")?, built.handler("on_outside")?);
                if dropped.is_some() && outside.is_some() {
                    // (both would take the same files, which ends the program)
                    return built.finish(div().child("DropArea takes on_drop or on_outside, not both"));
                }
                let tint = built.themed(|_, cx| drop_tint(cx).opacity(0.5))?;
                let over = takes_files(div().id(built.arg_text(0)).absolute().inset_0(), dropped, TabDrops::from_panel(&built)?, tint, |_| true);
                let over = takes_from_outside(over, outside, tint);
                let children = built.request.take_children()?;
                built.finish(div().relative().size_full().children(children).child(over))
            },
        ),
        component(
            "TreeList",
            "The box around the rows of a tree, which has the keyboard for all of them. It fills the space there is.",
            vec![state("state", "TreeState"), text("label")],
            vec![
                method("rows", "How many rows there are; its children are those from `first` on, a page of them.", vec![number("count"), number("first")]),
                handler("on_range", "(first: number, end: number, cx: Context) => void", "Runs when rows are in view that are not among its children, with those that are in view: draw a page around them."),
                method("keys", "The shortcuts it takes from the window's own while it has the keyboard: `[\"cmd-n\", \"cmd-backspace\"]`.", vec![texts("keys")]),
                handler("on_key", "(key: string, typed: string, cx: Context) => void", "Runs for every key while the list has the keyboard, `down` or `shift-cmd-z`, with what it types, if anything. The Edit menu's items come as their keys. While a field in the list has it, only `escape` comes."),
                handler("on_menu", "(x: number, y: number, cx: Context) => void", "Runs when the right button is pressed beside the rows, with the place in the window."),
                files_dropped(),
            ],
            |mut built| {
                let slot = built.state::<TreeSlot>(0)?;
                let mut this = TreeList::new("tree", &slot.focus, &slot.scroll, built.arg_text(1)).keys(as_texts(built.call("keys").and_then(|call| given(call, 0))).join(" "));
                if let Some(handler) = built.handler("on_key")? {
                    this = this.on_key(move |key, typed, window, cx| handler.call(&[key, typed].map(|text| ComponentCallbackArgument::String(text.into())), window, cx));
                }
                if let Some(handler) = built.handler("on_menu")? {
                    this = this.on_menu(at_point(handler));
                }
                let dropped = built.handler("on_drop")?;
                let mut count = 0;
                if let Some(rows) = built.call("rows") {
                    let rows = [0, 1].map(|at| as_number(given(rows, at)).unwrap_or_default().max(0.) as usize);
                    count = rows[0];
                    this = this.rows(rows[0], rows[1]);
                }
                if let Some(handler) = built.handler("on_range")? {
                    this = this.on_range(move |rows, window, cx| handler.call_unasked(&[rows.start, rows.end].map(|row| ComponentCallbackArgument::Number(row as f64)), window, cx));
                }
                let tint = built.themed(|_, cx| drop_tint(cx))?;
                let scroll = slot.scroll.clone(); // (a row says by itself that it takes them)
                let this = this.dress(move |this| takes_files(this, dropped, None, tint, move |window| scroll.is_under_rows(window.mouse_position(), count))).children(built.request.take_children()?);
                built.finish(div().flex_1().min_h_0().w_full().child(this))
            },
        ),
        component(
            "TreeRow",
            "One file or folder of a tree, 24 px high: a chevron, its icon, its name, git's word on it, and `⋯` while it is pointed at. `chosen`, its list's state: dragged, all that `set_dragged()` says goes with it.",
            vec![text("id"), text("name"), text("icon"), optional(state("chosen", "TreeState"))],
            vec![
                method("folder", "It is a folder, open or not.", vec![Arg::new("open", ArgumentSchema::Boolean)]),
                method("depth", "How many folders it is in.", vec![number("depth")]),
                method("ink", "The colour of its name and its letter by meaning: git's.", vec![one_of("ink", INKS)]),
                method("note", "Muted, after its name: where it is.", vec![text("text")]),
                method("letter", "Git's letter for it.", vec![text("letter")]),
                switch("dot", "Something in it changed."),
                selected(),
                switch("cursor", "The keyboard is on it."),
                switch("faded", "Git ignores it, or it was cut."),
                switch("busy", "Shows that its work is running."),
                method("field", "What is in the place of its name: an `Input` for another.", vec![element("element")]),
                method("drag", "It can be dragged, as this path.", vec![text("path")]),
                on_click(),
                handler("on_menu", "(x: number, y: number, cx: Context) => void", "Runs when its right button or its `⋯` is pressed, with the place in the window."),
                files_dropped(),
            ],
            |mut built| {
                let mut this = TreeRow::new(built.arg_text(0), built.arg_text(1), icon(&built.arg_text(2)))
                    .depth(built.number("depth").unwrap_or_default().max(0.) as usize)
                    .selected(built.request.selected())
                    .dot(built.on("dot"))
                    .cursor(built.on("cursor"))
                    .faded(built.on("faded"))
                    .busy(built.on("busy"));
                if built.call("folder").is_some() {
                    this = this.folder(built.on("folder"));
                }
                if let Some(name) = built.text("ink") {
                    this = this.ink(built.themed(|_, cx| ink(&name, cx))?);
                }
                if let Some(note) = built.text("note") {
                    this = this.note(note);
                }
                if let Some(letter) = built.text("letter") {
                    this = this.letter(letter);
                }
                if let Some(field) = built.element("field")? {
                    this = this.field(field);
                }
                if let Some(handler) = built.handler("on_menu")? {
                    this = this.on_menu(at_point(handler));
                }
                let (click, dropped) = (built.request.on_click(), built.handler("on_drop")?);
                let chosen = match built.arg(3) {
                    Some(tree) => Some(built.request.with_state(tree, |slot: &TreeSlot| slot.dragged.borrow().clone())?),
                    None => None,
                };
                let dragged = chosen.or_else(|| Some(DraggedPaths::new(vec![built.text("drag")?.to_string().into()]))).filter(|dragged| !dragged.paths().is_empty());
                let tint = built.themed(|_, cx| drop_tint(cx))?;
                built.finish_in_box(this.dress(move |this| {
                    let this = this
                        .when_some(click, |this, click| this.on_click(move |event, window, cx| click.invoke(event, window, cx)))
                        .when_some(dragged, |this, dragged| this.on_drag(dragged, |paths, from, _, cx| cx.new(|_| DraggedPathsPreview::new(paths, from))));
                    takes_files(this, dropped, None, tint, |_| true)
                }))
            },
        ),
        component(
            "InspectorPanel",
            "Facts and controls about what is selected, in sections that fold.",
            vec![text("id"), text("title")],
            vec![
                method(
                    "section",
                    "The next section: its id, its title and what is in it. `badge` is a count or a word beside the title.",
                    vec![text("id"), text("title"), element("content"), optional(text("badge")), optional(one_of("start", &["open", "closed"]))],
                ),
                handler("on_close", "(cx: Context) => void", "Shows a close button."),
            ],
            |mut built| {
                let mut this = InspectorPanel::new(built.arg_text(0), built.arg_text(1));
                if let Some(handler) = built.handler("on_close")? {
                    this = this.on_close(move |_, window, cx| handler.call(&[], window, cx));
                }
                for call in built.said.calls("section") {
                    let content = built.request.resolve_element(call.get(2).context("a section has no content")?)?;
                    let mut section = InspectorSection::new(as_text(given(call, 0)).unwrap_or_default(), as_text(given(call, 1)).unwrap_or_default()).child(content);
                    if let Some(badge) = as_text(given(call, 3)) {
                        section = section.badge(Badge::new(badge));
                    }
                    if as_text(given(call, 4)).as_deref() == Some("closed") {
                        section = section.collapsed();
                    }
                    this = this.section(section);
                }
                built.finish(div().size_full().child(this))
            },
        ),
    ]);
    all
}
