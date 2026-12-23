//! The states a panel keeps for its fields, tables and layers, made in `init` and passed to their
//! component at every render. A handler is given to the component, so it is always the last render's.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use deckhand_kit::{
    ACTIONS, CodeEditor, CommandPalette, CommitOutcome, ContextMenu, DataTable, InlineEditEvent, InlineEditRow, LeaveList, ListRow, MenuEvent, MenuItem, OverlayEvent, OverlayId, OverlayKind,
    Overlays, PaletteEvent, PaletteItem, RowButton, RowList, RowListEvent, Select, SelectOption, TableCell, TableColumn, TableRow, TreeScroll, primitives::SelectOptions, shells::DataTableState,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EntityInputHandler as _, FocusHandle, Focusable as _, Global, IntoElement, RenderOnce, Subscription, WeakEntity, Window, WindowId,
    component::{
        input::{EditorMode, EditorState, InputMode, InputState, TextareaMode, TextareaState},
        select::SelectEvent,
        table::TableEvent,
    },
    point, px,
};
use gpui_shell::{ComponentDataValue, ComponentRegistry, DraggedPaths, ScriptView, StateDescriptor, StateMethodDescriptor};

use super::*;

/// Each window's overlays, for the layers a script opens.
#[derive(Default)]
pub(crate) struct WindowOverlays(HashMap<WindowId, WeakEntity<Overlays>>);

impl Global for WindowOverlays {}

impl WindowOverlays {
    pub fn set(&mut self, window: WindowId, overlays: &Entity<Overlays>) {
        self.0.retain(|_, one| one.upgrade().is_some());
        self.0.insert(window, overlays.downgrade());
    }

    /// `overlays` are closed with their shell; another shell of the window may have its own by now.
    pub fn remove(&mut self, window: WindowId, overlays: &Entity<Overlays>) {
        if self.0.get(&window).is_some_and(|one| *one == overlays.downgrade()) {
            self.0.remove(&window);
        }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.0.len()
    }
}

/// The layers a script closed itself, until who listens has heard of it.
#[derive(Default)]
struct ClosedByScript(HashSet<(EntityId, OverlayId)>);

impl Global for ClosedByScript {}

/// `change`, which a script asked for, of `overlays`. The layers it closes, the panel's own and those
/// over them, no user closed, though it may be in the handler of a click.
fn by_script<R>(overlays: &Entity<Overlays>, cx: &mut App, change: impl FnOnce(&mut Overlays, &mut Context<Overlays>) -> R) -> R {
    let before: Vec<OverlayId> = overlays.read(cx).stack().layers().iter().map(|layer| layer.id).collect();
    let out = overlays.update(cx, change);
    let stack = overlays.read(cx).stack();
    let closed: Vec<_> = before.into_iter().filter(|id| !stack.is_open(*id)).map(|id| (overlays.entity_id(), id)).collect();
    if !closed.is_empty() {
        cx.default_global::<ClosedByScript>().0.extend(closed.iter().copied());
        // after their `Closed`, which is on its way already
        cx.defer(move |cx| cx.default_global::<ClosedByScript>().0.retain(|one| !closed.contains(one)));
    }
    out
}

/// The dropdowns on screen whose list is open, by their [`Drawn`], and the window of each.
#[derive(Default)]
pub(crate) struct OpenSelects(HashMap<EntityId, WindowId>);

impl Global for OpenSelects {}

impl OpenSelects {
    pub fn has(&self, window: WindowId) -> bool {
        self.0.values().any(|own| *own == window)
    }

    fn note(drawn: EntityId, window: Option<WindowId>, cx: &mut App) {
        if cx.try_global::<OpenSelects>().and_then(|open| open.0.get(&drawn)).copied() == window {
            return;
        }
        let open = &mut cx.default_global::<OpenSelects>().0;
        match window {
            Some(window) => drop(open.insert(drawn, window)),
            None => drop(open.remove(&drawn)),
        }
    }
}

/// It is there for as long as its [`DrawnSelect`] is drawn.
struct Drawn;

/// A `Select` that is in [`OpenSelects`] while it is drawn and open. Its state alone would not do: a
/// panel that is hidden keeps it, open as it was.
#[derive(IntoElement)]
pub(super) struct DrawnSelect {
    pub slot: SelectSlot,
    pub select: Select,
}

impl RenderOnce for DrawnSelect {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let SelectSlot { state, button, .. } = self.slot;
        // element state goes when the element is no longer drawn, and stays while a cached parent is
        window.use_keyed_state(("open-select", state.entity_id()), cx, |window, cx| {
            let (window, own) = (window.window_handle().window_id(), cx.entity_id());
            // it does not say whether it is open, but its list has the keyboard then, and not its button
            let follow = move |state: &Entity<SelectOptions>, cx: &mut App| {
                let open = state.focus_handle(cx) != button;
                OpenSelects::note(own, open.then_some(window), cx);
            };
            follow(&state, cx); // (it may come back open)
            cx.observe(&state, move |_, state, cx| follow(&state, cx)).detach();
            cx.on_release(move |_, cx| OpenSelects::note(own, None, cx)).detach();
            Drawn
        });
        self.select
    }
}

/// What a component draws over the window now, wherever it is described.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Layer {
    /// A dialog, deferred with this priority.
    Over(usize),
    /// The list of a dropdown.
    Popup,
}

impl Layer {
    pub fn of(name: &str, request: &mut MaterializeRequest<'_>, said: &Said) -> Option<Self> {
        let state = said.arg(0);
        match name {
            "FormModal" | "FormSheet" | "ConfirmModal" => {
                let (overlays, open) = request.with_state(state?, |slot: &OverlaySlot| (slot.overlays.clone(), *slot.open.borrow())).ok()?;
                request.with_window_app(|_, cx| Ok(overlays.read(cx).stack().layers().iter().position(|layer| Some(layer.id) == open))).ok()?
            }
            "CommandPalette" => {
                let palette = request.with_state(state?, |slot: &PaletteSlot| slot.palette.clone()).ok()?;
                request
                    .with_window_app(|window, cx| {
                        let overlays = overlays(window, cx).map_err(anyhow::Error::msg)?;
                        Ok(overlays.read(cx).stack().layers().iter().rposition(|layer| layer.kind == OverlayKind::Palette).filter(|_| palette.read(cx).is_open()))
                    })
                    .ok()?
            }
            "ContextMenu" => {
                let menu = request.with_state(state?, |slot: &MenuSlot| slot.menu.clone()).ok()?;
                request
                    .with_window_app(|window, cx| {
                        let overlays = overlays(window, cx).map_err(anyhow::Error::msg)?;
                        Ok(overlays.read(cx).stack().layers().iter().rposition(|layer| layer.kind == OverlayKind::Menu).filter(|_| menu.read(cx).is_open()))
                    })
                    .ok()?
            }
            "Select" => {
                let (state, button) = request.with_state(state?, |slot: &SelectSlot| (slot.state.clone(), slot.button.clone())).ok()?;
                return request.with_window_app(|_, cx| Ok(state.focus_handle(cx) != button)).ok()?.then_some(Self::Popup);
            }
            _ => None,
        }
        // (as `overlay_layer` in the kit has it)
        .map(|depth| Self::Over(depth + 1))
    }
}

fn overlays(window: &Window, cx: &App) -> Result<Entity<Overlays>, String> {
    cx.try_global::<WindowOverlays>().and_then(|all| all.0.get(&window.window_handle().window_id())?.upgrade()).ok_or_else(|| "this window has no overlays".into())
}

pub(super) type Slot = Rc<RefCell<Option<Handler>>>;

/// Of what only a press or a key brings about.
fn tell(slot: &Slot, arguments: &[ComponentCallbackArgument], window: &mut Window, cx: &mut App) {
    let handler = slot.borrow().clone();
    if let Some(handler) = handler {
        handler.call(arguments, window, cx);
    }
}

#[derive(Clone)]
pub(super) struct SelectSlot {
    pub state: Entity<SelectOptions>,
    /// What has the keyboard while its list is closed.
    button: FocusHandle,
    pub on_change: Slot,
    _subscription: Rc<Subscription>,
}

#[derive(Clone)]
pub(super) struct TableSlot {
    pub state: Entity<DataTableState>,
    pub on_select: Slot,
    pub on_open: Slot,
    _subscription: Rc<Subscription>,
}

#[derive(Clone)]
pub(super) struct RowListSlot {
    pub list: Entity<RowList>,
    pub on_open: Slot,
    pub on_act: Slot,
    _subscription: Rc<Subscription>,
}

#[derive(Clone)]
pub(super) struct InlineEditSlot {
    pub row: Entity<InlineEditRow>,
    pub on_save: Slot,
    _subscription: Rc<Subscription>,
}

#[derive(Clone)]
pub(super) struct PaletteSlot {
    pub palette: Entity<CommandPalette>,
    pub on_run: Slot,
    pub on_aside: Slot,
    pub on_type: Slot,
    _subscriptions: Rc<[Subscription; 2]>,
}

#[derive(Clone)]
pub(super) struct MenuSlot {
    pub menu: Entity<ContextMenu>,
    pub on_run: Slot,
    _subscriptions: Rc<[Subscription; 2]>,
}

/// The keyboard of a tree's rows, where they are, and what is dragged with a chosen one.
#[derive(Clone)]
pub(super) struct TreeSlot {
    pub focus: FocusHandle,
    pub scroll: TreeScroll,
    pub dragged: Rc<RefCell<DraggedPaths>>,
    _subscriptions: Rc<[Subscription; 2]>,
}

#[derive(Clone)]
pub(super) struct OverlaySlot {
    pub overlays: Entity<Overlays>,
    kind: OverlayKind,
    pub open: Rc<RefCell<Option<OverlayId>>>,
    pub on_close: Slot,
    view: Option<WeakEntity<ScriptView>>,
    _subscriptions: Rc<[Subscription; 2]>,
    _owner: Entity<LayerOwner>,
}

/// Closes a layer when the panel that opened it is gone (a hot reload): nothing would draw it, and it
/// would still take Escape.
struct LayerOwner;

// ---- values ----

fn arg(args: &[ComponentDataValue], index: usize) -> &ComponentDataValue {
    args.get(index).unwrap_or(&ComponentDataValue::Null)
}

fn string(value: &ComponentDataValue, what: &str) -> anyhow::Result<SharedString> {
    match value {
        ComponentDataValue::String(text) => Ok(text.clone().into()),
        _ => anyhow::bail!("{what} must be a string"),
    }
}

fn list<'a>(value: &'a ComponentDataValue, what: &str) -> anyhow::Result<&'a [ComponentDataValue]> {
    match value {
        ComponentDataValue::Array(items) => Ok(items),
        _ => anyhow::bail!("{what} must be a list"),
    }
}

/// An object's field; `Null` where it is left out.
fn field<'a>(value: &'a ComponentDataValue, name: &str) -> &'a ComponentDataValue {
    match value {
        ComponentDataValue::Object(fields) => fields.iter().find(|(key, _)| key == name).map_or(&ComponentDataValue::Null, |(_, value)| value),
        _ => &ComponentDataValue::Null,
    }
}

fn optional_string(value: &ComponentDataValue, what: &str) -> anyhow::Result<Option<SharedString>> {
    if let ComponentDataValue::Null = value { Ok(None) } else { string(value, what).map(Some) }
}

const NOTHING: anyhow::Result<ComponentDataValue> = Ok(ComponentDataValue::Null);

fn reads<T: std::any::Any + Clone>(name: &'static str, signature: &'static str, read: impl Fn(&T, &App) -> ComponentDataValue + Send + Sync + 'static) -> StateMethodDescriptor {
    StateMethodDescriptor::new::<T>(name, signature, move |state, _, _, cx| Ok(read(state, cx))).with_readonly(true)
}

// ---- the states ----

fn initial(arguments: &[ComponentArgument], index: usize) -> SharedString {
    as_text(given(arguments, index)).unwrap_or_default()
}

/// `focus()`, for panels alone: a mod that takes the keyboard reads what is typed elsewhere.
fn focus<T: std::any::Any + Clone>(for_mods: bool, focus: impl Fn(&T, &mut Window, &mut App) + Send + Sync + 'static) -> Option<StateMethodDescriptor> {
    let method = StateMethodDescriptor::new::<T>("focus", "(): void", move |state, _, window, cx| {
        focus(state, window, cx);
        NOTHING
    });
    (!for_mods).then_some(method)
}

fn input(for_mods: bool) -> StateDescriptor {
    type S = Entity<InputState>;
    StateDescriptor::new("InputState", "InputState", vec![optional(text("placeholder")), optional(text("value"))], move |arguments, window, cx| {
        let (placeholder, value) = (initial(arguments, 0), initial(arguments, 1));
        Ok(Box::new(cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value).context_menu(!for_mods))))
    })
    .with_documentation("The text of an `Input` or a `SearchInput`.")
    .with_methods(
        [
            reads::<S>("value", "(): string", |state, cx| ComponentDataValue::String(state.read(cx).value().to_string())),
            StateMethodDescriptor::new::<S>("set_value", "(value: string): void", |state, args, window, cx| {
                let value = string(arg(args, 0), "the value")?;
                state.update(cx, |state, cx| state.set_value(value, window, cx));
                NOTHING
            }),
            StateMethodDescriptor::new::<S>("select_start", "(length: number): void", |state, args, window, cx| {
                let ComponentDataValue::Number(length) = arg(args, 0) else { anyhow::bail!("select_start(length) takes a number") };
                // (as an input method does it: the field has no other way to have a part of it selected)
                state.update(cx, |state, cx| {
                    let (text, length) = (state.value(), length.max(0.) as usize);
                    let all = text.encode_utf16().count();
                    state.replace_and_mark_text_in_range(Some(0..all), &text, Some(0..length.min(all)), window, cx);
                    state.unmark_text(window, cx);
                });
                NOTHING
            }),
        ]
        .into_iter()
        .chain(focus::<S>(for_mods, |state, window, cx| state.update(cx, |state, cx| state.focus(window, cx))))
        .chain((!for_mods).then(|| {
            StateMethodDescriptor::new::<S>("select_all", "(): void", |state, _, window, cx| {
                state.update(cx, |state, cx| state.select_all(window, cx));
                NOTHING
            })
        }))
        .collect(),
    )
    .with_input_events::<InputMode>()
}

fn text_area(for_mods: bool) -> StateDescriptor {
    type S = Entity<TextareaState>;
    StateDescriptor::new("TextAreaState", "TextAreaState", vec![optional(text("placeholder")), optional(text("value"))], move |arguments, window, cx| {
        let (placeholder, value) = (initial(arguments, 0), initial(arguments, 1));
        Ok(Box::new(cx.new(|cx| TextareaState::new(window, cx).placeholder(placeholder).default_value(value).context_menu(!for_mods))))
    })
    .with_documentation("The text of a `TextArea`.")
    .with_methods(
        [
            reads::<S>("value", "(): string", |state, cx| ComponentDataValue::String(state.read(cx).value().to_string())),
            StateMethodDescriptor::new::<S>("set_value", "(value: string): void", |state, args, window, cx| {
                let value = string(arg(args, 0), "the value")?;
                state.update(cx, |state, cx| {
                    state.set_value(value, window, cx);
                    // as a field of one line does it: one goes on where the text ends
                    let end = state.value().len();
                    state.set_selected_range(end..end, cx);
                });
                NOTHING
            }),
        ]
        .into_iter()
        .chain(focus::<S>(for_mods, |state, window, cx| state.update(cx, |state, cx| state.focus(window, cx))))
        .collect(),
    )
    .with_input_events::<TextareaMode>()
}

fn code_editor() -> StateDescriptor {
    type S = Entity<EditorState>;
    let wrap = optional(Arg::new("wrap", ArgumentSchema::Boolean));
    let arguments = vec![optional(text("language")), optional(text("placeholder")), optional(text("value")), wrap];
    StateDescriptor::new("CodeEditorState", "CodeEditorState", arguments, |arguments, window, cx| {
        let language = as_text(given(arguments, 0)).unwrap_or("markdown".into());
        let wrap = if let Some(ComponentArgument::Boolean(on)) = given(arguments, 3) { Some(*on) } else { None };
        let state = CodeEditor::state(&language, initial(arguments, 2), wrap, window, cx);
        state.update(cx, |state, cx| state.set_placeholder(initial(arguments, 1), window, cx));
        Ok(Box::new(state))
    })
    .with_documentation("The text of a `CodeEditor`, and how it is shown: `CodeEditorState.new(\"toml\", \"Placeholder\", \"a = 1\")`. Markdown when no language is said, plain text for \"\". It looks as Settings has the editors (`ui.editor`); `wrap` says whether long lines wrap whatever is set there.")
    .with_methods(
        [
            reads::<S>("value", "(): string", |state, cx| ComponentDataValue::String(state.read(cx).value().to_string())),
            StateMethodDescriptor::new::<S>("set_value", "(value: string): void", |state, args, window, cx| {
                let value = string(arg(args, 0), "the value")?;
                CodeEditor::set_value(state, value, window, cx);
                NOTHING
            }),
            StateMethodDescriptor::new::<S>("set_language", "(language: string): void", |state, args, _, cx| {
                CodeEditor::set_language(state, &string(arg(args, 0), "the language")?, cx);
                NOTHING
            }),
            reads::<S>("soft_wrap", "(): boolean", |state, cx| ComponentDataValue::Boolean(CodeEditor::soft_wrap(state, cx))),
            StateMethodDescriptor::new::<S>("set_soft_wrap", "(on: boolean): void", |state, args, window, cx| {
                CodeEditor::set_soft_wrap(state, *arg(args, 0) == ComponentDataValue::Boolean(true), window, cx);
                NOTHING
            }),
        ]
        .into_iter()
        .chain(focus::<S>(false, |state, window, cx| state.update(cx, |state, cx| state.focus(window, cx))))
        .collect(),
    )
    .with_input_events::<EditorMode>()
}

fn select() -> StateDescriptor {
    StateDescriptor::new("SelectState", "SelectState", vec![texts("values"), optional(texts("labels")), optional(text("value"))], |arguments, window, cx| {
        let (values, labels) = (as_texts(given(arguments, 0)), as_texts(given(arguments, 1)));
        if !labels.is_empty() && labels.len() != values.len() {
            return Err(format!("SelectState has {} values and {} labels", values.len(), labels.len()));
        }
        let options = values.iter().enumerate().map(|(i, value)| SelectOption::new(value.clone(), labels.get(i).unwrap_or(value).clone())).collect();
        let state = Select::state(options, as_text(given(arguments, 2)).as_deref(), window, cx);
        let button = state.focus_handle(cx);
        let on_change = Slot::default();
        let told = on_change.clone();
        let subscription = window.subscribe(&state, cx, move |_, SelectEvent::Confirm(value), window, cx| {
            if let Some(value) = value {
                tell(&told, &[ComponentCallbackArgument::String(value.to_string())], window, cx);
            }
        });
        Ok(Box::new(SelectSlot { state, button, on_change, _subscription: Rc::new(subscription) }))
    })
    .with_documentation("The options of a `Select` and the chosen one: `SelectState.new([\"a\", \"b\"], [\"First\", \"Second\"], \"a\")`.")
    .with_methods(vec![
        reads::<SelectSlot>("value", "(): string | null", |slot, cx| slot.state.read(cx).selected_value().map_or(ComponentDataValue::Null, |value| ComponentDataValue::String(value.to_string()))),
        StateMethodDescriptor::new::<SelectSlot>("set_value", "(value: string): void", |slot, args, window, cx| {
            let value = string(arg(args, 0), "the value")?;
            slot.state.update(cx, |state, cx| state.set_selected_value(&value, window, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<SelectSlot>("set_options", "(options: { value: string; label: string }[]): void", |slot, args, window, cx| {
            let options = list(arg(args, 0), "the options")?.iter().map(|one| Ok(SelectOption::new(string(field(one, "value"), "a value")?, string(field(one, "label"), "a label")?)));
            let options = options.collect::<anyhow::Result<Vec<_>>>()?;
            slot.state.update(cx, |state, cx| state.set_items(options, window, cx));
            NOTHING
        }),
    ])
}

fn table() -> StateDescriptor {
    let widths = Arg::new("widths", ArgumentSchema::Array(Box::new(ArgumentSchema::Number)));
    StateDescriptor::new("TableState", "TableState", vec![texts("columns"), widths, optional(texts("numeric"))], |arguments, window, cx| {
        let (names, numeric) = (as_texts(given(arguments, 0)), as_texts(given(arguments, 2)));
        let Some(ComponentArgument::Array(widths)) = given(arguments, 1) else { return Err("TableState expects the columns' widths".into()) };
        if widths.len() != names.len() {
            return Err(format!("TableState has {} columns and {} widths", names.len(), widths.len()));
        }
        let columns = names.iter().zip(widths).map(|(name, width)| {
            let column = TableColumn::new(name.clone(), px(as_number(Some(width)).unwrap_or_default()));
            if numeric.contains(name) { column.numeric() } else { column }
        });
        let state = DataTable::state(columns.collect(), Vec::new(), window, cx);
        let (on_select, on_open) = (Slot::default(), Slot::default());
        let told = (on_select.clone(), on_open.clone());
        let subscription = window.subscribe(&state, cx, move |state, event: &TableEvent, window, cx| {
            let (slot, row) = match event {
                TableEvent::SelectRow(row) => (&told.0, *row),
                TableEvent::DoubleClickedRow(row) => (&told.1, *row),
                _ => return,
            };
            if let Some(id) = state.read(cx).delegate().row(row).map(|row| row.id.to_string()) {
                tell(slot, &[ComponentCallbackArgument::String(id)], window, cx);
            }
        });
        Ok(Box::new(TableSlot { state, on_select, on_open, _subscription: Rc::new(subscription) }))
    })
    .with_documentation("The rows, order and selection of a `DataTable`. `numeric` names the columns to align right.")
    .with_methods(vec![
        StateMethodDescriptor::new::<TableSlot>("set_rows", "(rows: { id: string; cells: (string | { text: string; sort: number })[] }[]): void", |slot, args, _, cx| {
            let cell = |cell: &ComponentDataValue| match (cell, field(cell, "sort")) {
                (ComponentDataValue::String(text), _) => Ok(TableCell::from(text.clone())),
                (_, ComponentDataValue::Number(sort)) => Ok(TableCell::number(*sort, string(field(cell, "text"), "a cell's text")?)),
                _ => anyhow::bail!("a cell must be a string or {{text, sort}}"),
            };
            let row = |row: &ComponentDataValue| {
                let cells = list(field(row, "cells"), "a row's cells")?.iter().map(cell).collect::<anyhow::Result<Vec<_>>>()?;
                Ok(TableRow::new(string(field(row, "id"), "a row's id")?, cells))
            };
            let rows = list(arg(args, 0), "the rows")?.iter().map(row).collect::<anyhow::Result<Vec<_>>>()?;
            DataTable::set_rows(&slot.state, rows, cx);
            NOTHING
        }),
        StateMethodDescriptor::new::<TableSlot>("set_empty", "(text: string): void", |slot, args, _, cx| {
            DataTable::set_empty(&slot.state, string(arg(args, 0), "the text")?, cx);
            NOTHING
        }),
    ])
}

fn list_row(one: &ComponentDataValue) -> anyhow::Result<ListRow> {
    let label = string(field(one, "label"), "a row's label")?;
    let spans = match field(one, "at") {
        ComponentDataValue::Null => Vec::new(),
        at => spans(at, &label)?,
    };
    Ok(ListRow {
        id: string(field(one, "id"), "a row's id")?,
        label,
        spans,
        detail: optional_string(field(one, "detail"), "a row's detail")?,
        lead: optional_string(field(one, "lead"), "a row's lead")?,
        icon: optional_string(field(one, "icon"), "a row's icon")?.map(|name| icon(&name)),
        depth: if let ComponentDataValue::Number(depth) = field(one, "depth") { *depth as usize } else { 0 },
        heading: *field(one, "heading") == ComponentDataValue::Boolean(true),
        count: if let ComponentDataValue::Number(count) = field(one, "count") { Some(*count as usize) } else { None },
        with: optional_string(field(one, "with"), "what a row's match is replaced with")?,
        acts: *field(one, "acts") == ComponentDataValue::Boolean(true),
        off: *field(one, "off") == ComponentDataValue::Boolean(true),
        trail: optional_string(field(one, "trail"), "a row's trail")?,
    })
}

fn row_button(one: &ComponentDataValue) -> anyhow::Result<RowButton> {
    Ok(RowButton {
        id: string(field(one, "id"), "a button's id")?,
        icon: icon(&string(field(one, "icon"), "a button's icon")?),
        label: string(field(one, "label"), "a button's label")?,
        key: string(field(one, "key"), "a button's key")?,
        off: *field(one, "off") == ComponentDataValue::Boolean(true),
    })
}

fn row_list() -> StateDescriptor {
    const ROWS: &str = "(rows: { id: string; label: string; at?: readonly number[]; detail?: string; lead?: string; icon?: string; depth?: number; heading?: boolean; count?: number; with?: string; acts?: boolean; off?: boolean; trail?: string }[]): void";
    let rows = |args: &[ComponentDataValue]| list(arg(args, 0), "the rows")?.iter().map(list_row).collect::<anyhow::Result<Vec<_>>>();
    let id = |id: Option<&SharedString>| id.map_or(ComponentDataValue::Null, |id| ComponentDataValue::String(id.to_string()));
    StateDescriptor::new("RowListState", "RowListState", vec![text("label")], |arguments, window, cx| {
        let list = cx.new(|cx| RowList::new(initial(arguments, 0), cx));
        let on_open = Slot::default();
        let on_act = Slot::default();
        let (told, acted) = (on_open.clone(), on_act.clone());
        let subscription = window.subscribe(&list, cx, move |_, event, window, cx| match event {
            RowListEvent::Open { id, aside } => tell(&told, &[ComponentCallbackArgument::String(id.to_string()), ComponentCallbackArgument::Boolean(*aside)], window, cx),
            RowListEvent::Act { id, button } => tell(&acted, &[id, button].map(|text| ComponentCallbackArgument::String(text.to_string())), window, cx),
        });
        Ok(Box::new(RowListSlot { list, on_open, on_act, _subscription: Rc::new(subscription) }))
    })
    .with_documentation("The rows of a `RowList`, which of them is selected and which headings are folded. The rows after a `heading` are in it; `at` is the part of the label that matched, in bytes; `lead` is a line number; `depth` moves it in. `with` is to be there instead of that part, which is struck out. A row that `acts` has the list's buttons (`set_buttons`: `key` does the same to the selected row, `off` is one for the rows that are left out); `off` leaves it out, `set_off` too, of a heading all that is in it. `remove` takes a row away, or a heading with all that is in it.")
    .with_methods(vec![
        StateMethodDescriptor::new::<RowListSlot>("set_rows", ROWS, move |slot, args, _, cx| {
            let rows = rows(args)?;
            slot.list.update(cx, |list, cx| list.set_rows(rows, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<RowListSlot>("append", ROWS, move |slot, args, _, cx| {
            let rows = rows(args)?;
            slot.list.update(cx, |list, cx| list.append(rows, cx));
            NOTHING
        }),
        reads::<RowListSlot>("selected", "(): string | null", move |slot, cx| id(slot.list.read(cx).selected())),
        StateMethodDescriptor::new::<RowListSlot>("select", "(id: string | null): void", |slot, args, _, cx| {
            let id = optional_string(arg(args, 0), "a row's id")?;
            slot.list.update(cx, |list, cx| list.select(id, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<RowListSlot>("step", "(by: number, headings?: boolean): string | null", move |slot, args, _, cx| {
            let ComponentDataValue::Number(by) = arg(args, 0) else { anyhow::bail!("a step is 1 or -1") };
            let headings = *arg(args, 1) == ComponentDataValue::Boolean(true);
            Ok(id(slot.list.update(cx, |list, cx| list.step(*by > 0., headings, cx)).as_ref()))
        }),
        StateMethodDescriptor::new::<RowListSlot>("open_selected", "(aside?: boolean): void", |slot, args, _, cx| {
            let aside = *arg(args, 0) == ComponentDataValue::Boolean(true);
            slot.list.update(cx, |list, cx| list.open_selected(aside, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<RowListSlot>("set_buttons", "(buttons: { id: string; icon: string; label: string; key: string; off?: boolean }[]): void", |slot, args, _, cx| {
            let buttons = list(arg(args, 0), "the buttons")?.iter().map(row_button).collect::<anyhow::Result<Vec<_>>>()?;
            slot.list.update(cx, |list, cx| list.set_buttons(buttons, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<RowListSlot>("set_off", "(id: string, off: boolean): void", |slot, args, _, cx| {
            let (id, off) = (string(arg(args, 0), "a row's id")?, *arg(args, 1) == ComponentDataValue::Boolean(true));
            slot.list.update(cx, |list, cx| list.set_off(&id, off, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<RowListSlot>("remove", "(id: string): void", |slot, args, _, cx| {
            let id = string(arg(args, 0), "a row's id")?;
            slot.list.update(cx, |list, cx| list.remove(&id, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<RowListSlot>("fold_all", "(folded: boolean): void", |slot, args, _, cx| {
            let folded = *arg(args, 0) == ComponentDataValue::Boolean(true);
            slot.list.update(cx, |list, cx| list.fold_all(folded, cx));
            NOTHING
        }),
    ])
}

fn inline_edit() -> StateDescriptor {
    StateDescriptor::new("InlineEditState", "InlineEditState", vec![text("label"), text("value")], |arguments, window, cx| {
        let (label, value, overlays) = (initial(arguments, 0), initial(arguments, 1), overlays(window, cx)?);
        let row = cx.new(|cx| InlineEditRow::new(label, value, &overlays, window, cx));
        let on_save = Slot::default();
        let told = on_save.clone();
        let subscription = window.subscribe(&row, cx, move |_, InlineEditEvent::Saved(value), window, cx| tell(&told, &[ComponentCallbackArgument::String(value.to_string())], window, cx));
        Ok(Box::new(InlineEditSlot { row, on_save, _subscription: Rc::new(subscription) }))
    })
    .with_documentation("A named value that is edited where it is shown, by an `InlineEditRow`. `cancel()` ends the edit, unsaved, and leaves what is open over it.")
    .with_methods(vec![
        reads::<InlineEditSlot>("value", "(): string", |slot, cx| ComponentDataValue::String(slot.row.read(cx).value().to_string())),
        StateMethodDescriptor::new::<InlineEditSlot>("set_value", "(value: string): void", |slot, args, _, cx| {
            let value = string(arg(args, 0), "the value")?;
            slot.row.update(cx, |row, cx| row.set_value(value, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<InlineEditSlot>("edit", "(): void", |slot, _, window, cx| {
            slot.row.update(cx, |row, cx| row.edit(window, cx));
            NOTHING
        }),
        // (unsaved, and whatever is open over it stays)
        StateMethodDescriptor::new::<InlineEditSlot>("cancel", "(): void", |slot, _, window, cx| {
            slot.row.update(cx, |row, cx| row.dismiss(window, cx));
            NOTHING
        }),
    ])
}

/// The panel being made hears of `layer`'s end, however that came: nothing else would have it draw then.
fn redrawn_once_closed<T: 'static>(layer: &Entity<T>, is_open: fn(&T) -> bool, cx: &mut App) -> Subscription {
    let (view, was_open) = (gpui_shell::current_view().map(|view| view.downgrade()), Cell::new(false));
    cx.observe(layer, move |layer, cx| {
        let open = is_open(layer.read(cx));
        if was_open.replace(open)
            && !open
            && let Some(view) = &view
        {
            view.update(cx, |view, cx| view.refresh(cx)).ok();
        }
    })
}

fn menu() -> StateDescriptor {
    StateDescriptor::new("MenuState", "MenuState", vec![], |_, window, cx| {
        let overlays = overlays(window, cx)?;
        let menu = cx.new(|cx| ContextMenu::new(&overlays, window, cx));
        let on_run = Slot::default();
        let told = on_run.clone();
        let subscription = window.subscribe(&menu, cx, move |_, MenuEvent::Run(id), window, cx| tell(&told, &[ComponentCallbackArgument::String(id.to_string())], window, cx));
        let closed = redrawn_once_closed(&menu, ContextMenu::is_open, cx);
        Ok(Box::new(MenuSlot { menu, on_run, _subscriptions: Rc::new([subscription, closed]) }))
    })
    .with_documentation("What a `ContextMenu` shows, and where: `open(items, x, y)` with a point of the window, as a press says it.")
    .with_methods(vec![
        StateMethodDescriptor::new::<MenuSlot>(
            "open",
            "(items: { id: string; label: string; icon?: string; shortcut?: string; checked?: boolean; disabled?: boolean; danger?: boolean; separated?: boolean }[], x: number, y: number): void",
            |slot, args, window, cx| {
                let item = |one: &ComponentDataValue| {
                    let on = |name| *field(one, name) == ComponentDataValue::Boolean(true);
                    let mut item = MenuItem::new(string(field(one, "id"), "an item's id")?, string(field(one, "label"), "an item's label")?);
                    item.icon = optional_string(field(one, "icon"), "an item's icon")?.map(|name| format!("icons/{name}.svg").into());
                    item.shortcut = optional_string(field(one, "shortcut"), "an item's shortcut")?;
                    (item.checked, item.disabled, item.danger, item.separated) = (on("checked"), on("disabled"), on("danger"), on("separated"));
                    Ok(item)
                };
                let items = list(arg(args, 0), "the items")?.iter().map(item).collect::<anyhow::Result<Vec<_>>>()?;
                let (ComponentDataValue::Number(x), ComponentDataValue::Number(y)) = (arg(args, 1), arg(args, 2)) else { anyhow::bail!("a menu opens at a point: open(items, x, y)") };
                slot.menu.update(cx, |menu, cx| menu.open(items, point(px(*x as f32), px(*y as f32)), window, cx));
                NOTHING
            },
        ),
        reads::<MenuSlot>("is_open", "(): boolean", |slot, cx| ComponentDataValue::Boolean(slot.menu.read(cx).is_open())),
    ])
}

fn tree() -> StateDescriptor {
    StateDescriptor::new("TreeState", "TreeState", vec![], |_, window, cx| {
        let focus = cx.focus_handle();
        // its cursor shows only while it has the keyboard
        let view = gpui_shell::current_view().map(|view| view.downgrade());
        let redraw = move |cx: &mut App| {
            if let Some(view) = &view {
                view.update(cx, |view, cx| view.refresh(cx)).ok();
            }
        };
        let left = redraw.clone();
        let subscriptions = [window.on_focus_in(&focus, cx, move |_, cx| redraw(cx)), window.on_focus_out(&focus, cx, move |_, _, cx| left(cx))];
        Ok(Box::new(TreeSlot { focus, scroll: TreeScroll::default(), dragged: Rc::new(RefCell::new(DraggedPaths::new(Vec::new()))), _subscriptions: Rc::new(subscriptions) }))
    })
    .with_documentation("The keyboard of a `TreeList`. `leave()` gives it back to the tab on screen; `set_dragged()` says what goes with a chosen row that is dragged (`TreeRow.new`).")
    .with_methods(vec![
        StateMethodDescriptor::new::<TreeSlot>("focus", "(): void", |slot, _, window, cx| {
            window.focus(&slot.focus, cx);
            NOTHING
        }),
        StateMethodDescriptor::new::<TreeSlot>("is_focused", "(): boolean", |slot, _, window, _| Ok(ComponentDataValue::Boolean(slot.focus.is_focused(window)))).with_readonly(true),
        StateMethodDescriptor::new::<TreeSlot>("leave", "(): void", |_, _, _, cx| {
            cx.defer(|cx| cx.dispatch_action(&LeaveList));
            NOTHING
        }),
        reads::<TreeSlot>("bounds", "(): { scrolled: number; x: number; y: number; width: number; height: number }", |slot, _| {
            let bounds = slot.scroll.bounds();
            let sides = [("scrolled", slot.scroll.offset()), ("x", bounds.origin.x), ("y", bounds.origin.y), ("width", bounds.size.width), ("height", bounds.size.height)];
            ComponentDataValue::Object(sides.map(|(side, at)| (side.into(), ComponentDataValue::Number(f64::from(f32::from(at))))).into())
        }),
        StateMethodDescriptor::new::<TreeSlot>("reveal", "(row: number): void", |slot, args, _, _| {
            let ComponentDataValue::Number(row) = arg(args, 0) else { anyhow::bail!("reveal(row) takes a row's place") };
            slot.scroll.reveal(row.max(0.) as usize);
            NOTHING
        }),
        StateMethodDescriptor::new::<TreeSlot>("set_dragged", "(paths: string[]): void", |slot, args, _, _| {
            let paths = list(arg(args, 0), "the paths")?.iter().map(|path| Ok(string(path, "a path")?.to_string().into())).collect::<anyhow::Result<Vec<_>>>()?;
            slot.dragged.replace(DraggedPaths::new(paths));
            NOTHING
        }),
    ])
}

fn palette() -> StateDescriptor {
    StateDescriptor::new("PaletteState", "PaletteState", vec![optional(text("placeholder")), optional(one_of("items", &["asks"]))], |arguments, window, cx| {
        let overlays = overlays(window, cx)?;
        let asks = as_text(given(arguments, 1)).is_some();
        let palette = cx.new(|cx| {
            let palette = CommandPalette::new(if asks { Vec::new() } else { ACTIONS.iter().map(PaletteItem::from).collect() }, &overlays, window, cx);
            if asks { palette.asks() } else { palette }
        });
        if let Some(placeholder) = as_text(given(arguments, 0)) {
            palette.update(cx, |palette, cx| palette.set_placeholder(placeholder, window, cx));
        }
        let (on_run, on_aside, on_type) = (Slot::default(), Slot::default(), Slot::default());
        let told = (on_run.clone(), on_aside.clone(), on_type.clone());
        let subscription = window.subscribe(&palette, cx, move |_, event, window, cx| match event {
            PaletteEvent::Run { id, aside } => tell(if *aside && told.1.borrow().is_some() { &told.1 } else { &told.0 }, &[ComponentCallbackArgument::String(id.to_string())], window, cx),
            PaletteEvent::Typed(text) => tell(&told.2, &[ComponentCallbackArgument::String(text.to_string())], window, cx),
        });
        let closed = redrawn_once_closed(&palette, CommandPalette::is_open, cx);
        Ok(Box::new(PaletteSlot { palette, on_run, on_aside, on_type, _subscriptions: Rc::new([subscription, closed]) }))
    })
    .with_documentation(
        "What a `CommandPalette` offers: every action, until `set_items` says otherwise. `placeholder` is what its field says while it is empty; an `always` item is listed whatever is typed. With `asks` its items are found anew for what is typed (`on_type`): those have `at`, the parts of the label that matched, in bytes, two numbers each, and stay in their order before what the palette finds; Enter waits for `settle`.",
    )
    .with_methods(vec![
        StateMethodDescriptor::new::<PaletteSlot>("open", "(): void", |slot, _, window, cx| {
            slot.palette.update(cx, |palette, cx| palette.open(window, cx));
            NOTHING
        }),
        reads::<PaletteSlot>("is_open", "(): boolean", |slot, cx| ComponentDataValue::Boolean(slot.palette.read(cx).is_open())),
        StateMethodDescriptor::new::<PaletteSlot>("set_query", "(text: string): void", |slot, args, window, cx| {
            let text = string(arg(args, 0), "the text")?;
            slot.palette.update(cx, |palette, cx| palette.set_query(text, window, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<PaletteSlot>("set_items", ITEMS, |slot, args, _, cx| {
            let items = palette_items(args)?;
            slot.palette.update(cx, |palette, cx| palette.set_items(items, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<PaletteSlot>("append", ITEMS, |slot, args, _, cx| {
            let items = palette_items(args)?;
            slot.palette.update(cx, |palette, cx| palette.append(items, cx));
            NOTHING
        }),
        StateMethodDescriptor::new::<PaletteSlot>("settle", "(): void", |slot, _, window, cx| {
            slot.palette.update(cx, |palette, cx| palette.settle(window, cx));
            NOTHING
        }),
    ])
}

const ITEMS: &str = "(items: { id: string; label: string; section: string; detail?: string; shortcut?: string; disabled?: boolean; always?: boolean; at?: readonly number[] }[]): void";

fn palette_items(args: &[ComponentDataValue]) -> anyhow::Result<Vec<PaletteItem>> {
    let item = |one: &ComponentDataValue| {
        let mut item = PaletteItem::new(string(field(one, "id"), "an item's id")?, string(field(one, "label"), "an item's label")?, string(field(one, "section"), "an item's section")?);
        item.detail = optional_string(field(one, "detail"), "an item's detail")?;
        item.shortcut = optional_string(field(one, "shortcut"), "an item's shortcut")?;
        item.disabled = *field(one, "disabled") == ComponentDataValue::Boolean(true);
        item.always = *field(one, "always") == ComponentDataValue::Boolean(true);
        item.found = match field(one, "at") {
            ComponentDataValue::Null => None,
            at => Some(spans(at, &item.label)?),
        };
        Ok(item)
    };
    list(arg(args, 0), "the items")?.iter().map(item).collect()
}

/// Pairs of numbers: where each part of `label` starts and ends, in bytes.
fn spans(at: &ComponentDataValue, label: &str) -> anyhow::Result<Vec<Range<usize>>> {
    let ends = list(at, "a label's `at`")?
        .iter()
        .map(|end| if let ComponentDataValue::Number(end) = end { Ok(*end as usize) } else { anyhow::bail!("a label's `at` is of numbers") })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let spans: Vec<_> = ends.chunks(2).map(|pair| pair[0]..pair.get(1).copied().unwrap_or(usize::MAX)).collect();
    anyhow::ensure!(spans.iter().all(|span| label.get(span.clone()).is_some()) && spans.is_sorted_by(|a, b| a.end <= b.start), "a label's `at` is where parts of it start and end, in bytes, in order");
    Ok(spans)
}

fn overlay() -> StateDescriptor {
    StateDescriptor::new("OverlayState", "OverlayState", vec![one_of("kind", &["modal", "sheet"])], |arguments, window, cx| {
        let overlays = overlays(window, cx)?;
        let kind = if initial(arguments, 0) == "sheet" { OverlayKind::Sheet } else { OverlayKind::Modal };
        let (open, on_close) = (Rc::new(RefCell::new(None)), Slot::default());
        let view = gpui_shell::current_view().map(|view| view.downgrade());
        let own = (open.clone(), on_close.clone(), view.clone());
        let subscription = window.subscribe(&overlays, cx, move |overlays, OverlayEvent::Closed { id, committed, .. }, window, cx| {
            if *own.0.borrow() == Some(*id) {
                own.0.replace(None);
                if let Some(view) = &own.2 {
                    view.update(cx, |view, cx| view.refresh(cx)).ok();
                }
                let Some(handler) = own.1.borrow().clone() else { return };
                let arguments = [ComponentCallbackArgument::Boolean(*committed)];
                if cx.try_global::<ClosedByScript>().is_some_and(|closed| closed.0.contains(&(overlays.entity_id(), *id))) {
                    handler.call_unasked(&arguments, window, cx);
                } else {
                    handler.call(&arguments, window, cx);
                }
            }
        });
        // the panel draws the layer, so whatever happens to it (Escape's question, its end) is drawn
        // only when the panel is — and only while this layer is open, so another panel's overlay never
        // redraws closed ones
        let (open_for_redraw, view_for_redraw) = (open.clone(), view.clone());
        let redraw = cx.observe(&overlays, move |_, cx| {
            if open_for_redraw.borrow().is_some()
                && let Some(view) = &view_for_redraw
            {
                view.update(cx, |view, cx| view.refresh(cx)).ok();
            }
        });
        let owner = cx.new(|_| LayerOwner);
        let left = (open.clone(), overlays.downgrade());
        cx.observe_release_in(&owner, window, move |_, window, cx| {
            let open = left.0.take();
            if let Some(id) = open {
                left.1.update(cx, |overlays, cx| overlays.dismiss(id, window, cx)).ok();
            }
        })
        .detach();
        Ok(Box::new(OverlaySlot { overlays, kind, open, on_close, view, _subscriptions: Rc::new([subscription, redraw]), _owner: owner }))
    })
    .with_documentation("Whether a `FormModal`, `FormSheet` or `ConfirmModal` is open. Escape, Cancel and a click outside close it, and ask first when it is dirty; so does `close()`, with every layer over it. `dismiss()` ends this one alone and asks nothing.")
    .with_methods(vec![
        StateMethodDescriptor::new::<OverlaySlot>("open", "(): void", |slot, _, window, cx| {
            if slot.open.borrow().is_none() {
                let id = slot.overlays.update(cx, |overlays, cx| overlays.open(slot.kind, window, cx));
                slot.open.replace(Some(id));
                if let Some(view) = &slot.view {
                    view.update(cx, |view, cx| view.refresh(cx)).ok();
                }
            }
            NOTHING
        }),
        reads::<OverlaySlot>("is_open", "(): boolean", |slot, _| ComponentDataValue::Boolean(slot.open.borrow().is_some())),
        StateMethodDescriptor::new::<OverlaySlot>("set_dirty", "(dirty: boolean): void", |slot, args, _, cx| {
            let (dirty, open) = (*arg(args, 0) == ComponentDataValue::Boolean(true), *slot.open.borrow());
            if let Some(id) = open {
                slot.overlays.update(cx, |overlays, cx| overlays.set_dirty(id, dirty, cx));
            }
            NOTHING
        }),
        StateMethodDescriptor::new::<OverlaySlot>("close", "(): void", |slot, _, window, cx| {
            let open = *slot.open.borrow();
            if let Some(id) = open {
                by_script(&slot.overlays, cx, |overlays, cx| overlays.request_close(id, window, cx));
            }
            NOTHING
        }),
        // (this layer alone and with no question, where `close` takes those over it too)
        StateMethodDescriptor::new::<OverlaySlot>("dismiss", "(): void", |slot, _, window, cx| {
            let open = *slot.open.borrow();
            if let Some(id) = open {
                by_script(&slot.overlays, cx, |overlays, cx| overlays.dismiss(id, window, cx));
            }
            NOTHING
        }),
        StateMethodDescriptor::new::<OverlaySlot>("commit", "(): boolean", |slot, _, window, cx| {
            let open = *slot.open.borrow();
            let done = open.is_some_and(|id| by_script(&slot.overlays, cx, |overlays, cx| overlays.commit(id, window, cx)) == CommitOutcome::Committed);
            Ok(ComponentDataValue::Boolean(done))
        }),
    ])
}

pub(super) fn register(registry: &mut ComponentRegistry, for_mods: bool) {
    let mut states = vec![input(for_mods), text_area(for_mods)];
    if !for_mods {
        states.extend([code_editor(), select()]);
    }
    states.push(table());
    if !for_mods {
        states.extend([row_list(), inline_edit(), palette(), menu(), tree(), overlay()]);
    }
    for state in states {
        registry.register_state(state).expect("the states are well formed");
    }
}
