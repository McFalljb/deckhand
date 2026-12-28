//! `deckhand-ui`: the design system (`deckhand-kit`) as a script sees it.
//!
//! Every component takes colours, sizes and spacing by the theme's names, never by value. Those that
//! cover the window (dialogs, sheets, the palette), those that take part in its Escape order and those
//! that draw past their own place (a dropdown's list, a tooltip: GPUI draws them last, over everything
//! and clipped by nothing) are for the window's own panels: a mod's module does not have them, so
//! importing one fails.

mod controls;
mod shells;
mod states;

pub(crate) use states::{Layer, OpenSelects, WindowOverlays};

use std::{
    ops::Deref,
    sync::{Arc, LazyLock},
};

use gpui_kit::{AnyElement, App, Div, ExternalPaths, Hsla, InteractiveElement as _, IntoElement, ParentElement, Pixels, Point, SharedString, Stateful, StyleRefinement, Styled, Window};
use gpui_shell::{
    ArgumentDescriptor, ArgumentSchema, COMPONENT_REGISTRY_API_VERSION, ComponentArgument, ComponentCallback, ComponentCallbackArgument, ComponentDescriptor, ComponentMaterializer, ComponentPayload,
    ComponentRegistry, ConstructorDescriptor, DraggedPaths, FrozenComponentRegistry, MaterializeRequest, MethodDescriptor,
    anyhow::{self, Context as _},
};

use crate::inspect;

/// The module a script imports them from.
pub(crate) const MODULE: &str = "deckhand-ui";

/// What a panel can build, and (`for_mods`) what a mod can.
pub(crate) fn registry(for_mods: bool) -> FrozenComponentRegistry {
    static PANELS: LazyLock<FrozenComponentRegistry> = LazyLock::new(|| build(false));
    static MODS: LazyLock<FrozenComponentRegistry> = LazyLock::new(|| build(true));
    if for_mods { MODS.clone() } else { PANELS.clone() }
}

fn build(for_mods: bool) -> FrozenComponentRegistry {
    let mut registry = ComponentRegistry::new(COMPONENT_REGISTRY_API_VERSION, MODULE).expect("the module's name is free");
    states::register(&mut registry, for_mods);
    for component in controls::all(for_mods).into_iter().chain(shells::all(for_mods)) {
        registry.register(component).expect("the components are well formed");
    }
    registry.freeze().expect("the components are well formed")
}

// ---- declaring one ----

/// A constructor's or a method's arguments, as recorded.
struct Recorded(Vec<ComponentArgument>);

fn record(arguments: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    Ok(ComponentPayload::new(Recorded(arguments.to_vec())))
}

type Arg = ArgumentDescriptor;
type Build = fn(Built) -> anyhow::Result<AnyElement>;

fn component(name: &'static str, docs: &'static str, arguments: Vec<Arg>, methods: Vec<MethodDescriptor>, build: Build) -> ComponentDescriptor {
    let materializer = Materializer { name, arguments: arguments.iter().map(Arg::name).collect(), build };
    ComponentDescriptor::new(name, Arc::new(materializer)).with_constructors(vec![ConstructorDescriptor::new(name, arguments, record)]).with_methods(methods).with_documentation(docs)
}

fn method(name: &'static str, docs: &'static str, arguments: Vec<Arg>) -> MethodDescriptor {
    MethodDescriptor::new(name, arguments, record).with_documentation(docs)
}

fn text(name: &'static str) -> Arg {
    Arg::new(name, ArgumentSchema::String)
}

fn number(name: &'static str) -> Arg {
    Arg::new(name, ArgumentSchema::Number)
}

fn element(name: &'static str) -> Arg {
    Arg::new(name, ArgumentSchema::Element)
}

fn texts(name: &'static str) -> Arg {
    Arg::new(name, ArgumentSchema::Array(Box::new(ArgumentSchema::String)))
}

fn state(name: &'static str, kind: &'static str) -> Arg {
    Arg::new(name, ArgumentSchema::Entity(kind))
}

fn one_of(name: &'static str, names: &'static [&'static str]) -> Arg {
    Arg::new(name, ArgumentSchema::Enum(names))
}

fn optional(argument: Arg) -> Arg {
    Arg::new(argument.name(), ArgumentSchema::Optional(Box::new(argument.schema().clone())))
}

/// `name(value?)`: on when called with nothing.
fn switch(name: &'static str, docs: &'static str) -> MethodDescriptor {
    method(name, docs, vec![optional(Arg::new("on", ArgumentSchema::Boolean))])
}

// `disabled`, `selected` and `on_click` are the runtime's own: it takes them when a component declares
// them, and hands them over by [`MaterializeRequest::disabled`] and the like rather than as methods.

fn disabled() -> MethodDescriptor {
    method("disabled", "Whether it takes no input.", vec![Arg::new("on", ArgumentSchema::Boolean)])
}

fn selected() -> MethodDescriptor {
    method("selected", "Whether it is the chosen one.", vec![Arg::new("on", ArgumentSchema::Boolean)])
}

fn handler(name: &'static str, signature: &'static str, docs: &'static str) -> MethodDescriptor {
    method(name, docs, vec![Arg::new("handler", ArgumentSchema::Callback(signature))])
}

fn on_click() -> MethodDescriptor {
    handler("on_click", "(event: ClickEvent, cx: Context) => void", "Runs when it is clicked, or pressed with the keyboard.")
}

// ---- building one ----

struct Materializer {
    name: &'static str,
    /// Its constructor's.
    arguments: Vec<&'static str>,
    build: Build,
}

impl ComponentMaterializer for Materializer {
    fn materialize(&self, mut request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let made = request.payload().clone();
        let calls = request.methods().map(|call| (call.name(), call.payload().clone())).collect();
        let said = Said { made, calls };
        let inspected = inspect::capture(self.name, &self.arguments, &mut request, &said);
        Ok(inspect::noted(inspected, (self.build)(Built { request, said })?))
    }
}

/// One component a script described.
struct Built<'a> {
    request: MaterializeRequest<'a>,
    said: Said,
}

/// What it was made with, and the methods it called.
pub(crate) struct Said {
    made: ComponentPayload,
    calls: Vec<(&'static str, ComponentPayload)>,
}

impl Deref for Built<'_> {
    type Target = Said;

    fn deref(&self) -> &Said {
        &self.said
    }
}

fn arguments(payload: &ComponentPayload) -> &[ComponentArgument] {
    payload.downcast_ref::<Recorded>().map_or(&[], |recorded| &recorded.0)
}

/// An argument, or what an optional one holds.
fn given(arguments: &[ComponentArgument], index: usize) -> Option<&ComponentArgument> {
    match arguments.get(index)? {
        ComponentArgument::Optional(inner) => inner.as_deref(),
        argument => Some(argument),
    }
}

fn as_text(argument: Option<&ComponentArgument>) -> Option<SharedString> {
    match argument? {
        ComponentArgument::String(text) | ComponentArgument::Enum(text) => Some(text.clone().into()),
        _ => None,
    }
}

fn as_number(argument: Option<&ComponentArgument>) -> Option<f32> {
    match argument? {
        ComponentArgument::Number(number) => Some(*number as f32),
        _ => None,
    }
}

fn as_texts(argument: Option<&ComponentArgument>) -> Vec<SharedString> {
    match argument {
        Some(ComponentArgument::Array(items)) => items.iter().filter_map(|item| as_text(Some(item))).collect(),
        _ => Vec::new(),
    }
}

impl Said {
    fn arg(&self, index: usize) -> Option<&ComponentArgument> {
        given(arguments(&self.made), index)
    }

    /// The constructor's argument, which its schema made sure of.
    pub fn arg_text(&self, index: usize) -> SharedString {
        as_text(self.arg(index)).unwrap_or_default()
    }

    /// The last call of a method: a later one wins.
    fn call(&self, name: &str) -> Option<&[ComponentArgument]> {
        self.calls.iter().rev().find(|(called, _)| *called == name).map(|(_, payload)| arguments(payload))
    }

    /// Every call of a method, in order.
    fn calls<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s [ComponentArgument]> {
        self.calls.iter().filter(move |(called, _)| *called == name).map(|(_, payload)| arguments(payload))
    }

    pub fn text(&self, name: &str) -> Option<SharedString> {
        as_text(given(self.call(name)?, 0))
    }

    fn number(&self, name: &str) -> Option<f32> {
        as_number(given(self.call(name)?, 0))
    }

    fn on(&self, name: &str) -> bool {
        self.call(name).is_some_and(|arguments| !matches!(given(arguments, 0), Some(ComponentArgument::Boolean(false))))
    }
}

impl Built<'_> {
    /// Its state's adapter value.
    fn state<T: Clone + 'static>(&self, index: usize) -> anyhow::Result<T> {
        self.request.with_state(self.arg(index).context("it has no state")?, T::clone)
    }

    /// The elements a method was given, one per call, in order.
    fn elements(&mut self, name: &str) -> anyhow::Result<Vec<AnyElement>> {
        let (request, said) = (&mut self.request, &self.said);
        said.calls(name).map(|arguments| request.resolve_element(arguments.first().context("no element")?)).collect()
    }

    fn element(&mut self, name: &str) -> anyhow::Result<Option<AnyElement>> {
        Ok(self.elements(name)?.pop())
    }

    fn handler(&self, name: &'static str) -> anyhow::Result<Option<Handler>> {
        let Some(argument) = self.call(name).and_then(|arguments| arguments.first()) else { return Ok(None) };
        Ok(Some(Handler { name, callback: self.request.resolve_callback(argument)? }))
    }

    /// Runs `body` with what the script said and the app.
    fn themed<R>(&mut self, body: impl FnOnce(&Said, &App) -> R) -> anyhow::Result<R> {
        let said = &self.said;
        self.request.with_window_app(|_, cx| Ok(body(said, cx)))
    }

    /// Gives `element` the script's own styles (`flex_1()`, `w(…)`) and children.
    fn finish<E: Styled + ParentElement + IntoElement + 'static>(self, element: E) -> anyhow::Result<AnyElement> {
        self.request.finish(element)
    }

    /// For a component with no box of its own to style: puts it in one.
    fn finish_in_box(self, element: impl IntoElement) -> anyhow::Result<AnyElement> {
        self.request.finish(gpui_kit::div().child(element))
    }
}

/// A script's function, to call from an event.
#[derive(Clone)]
struct Handler {
    name: &'static str,
    callback: ComponentCallback,
}

impl Handler {
    /// Of a press or a key: what it calls is the user's to ask for (`gpui_shell::in_user_gesture`).
    fn call(&self, arguments: &[ComponentCallbackArgument], window: &mut Window, cx: &mut App) {
        self.callback.invoke_by_user_and_report_with(self.name, arguments, window, cx);
    }

    /// Of what a script did itself.
    fn call_unasked(&self, arguments: &[ComponentCallbackArgument], window: &mut Window, cx: &mut App) {
        self.callback.invoke_and_report_with(self.name, arguments, window, cx);
    }

    fn text(&self, text: &SharedString, window: &mut Window, cx: &mut App) {
        self.call(&[ComponentCallbackArgument::String(text.to_string())], window, cx);
    }
}

// ---- the theme's names ----

/// Files that are dropped on it: rows of a tree, or the Finder's.
fn files_dropped() -> MethodDescriptor {
    handler(
        "on_drop",
        "(paths: string[], copy: boolean, cx: Context) => void",
        "Runs when files are dropped on it, of a tree or of the Finder. It is tinted while they are over it. `copy`: they are the Finder's, or ⌥ was held.",
    )
}

/// The Work strip's internal drag convention (work/model.js). Never interpret a Finder path as a tab.
fn dragged_tab(dragged: &DraggedPaths) -> Option<u64> {
    let [path] = dragged.paths() else { return None };
    path.to_str()?.strip_prefix("/deckhand-tab/")?.split_once('/')?.0.parse().ok()
}

struct TabDrops {
    handler: Handler,
    allowed: std::collections::HashMap<u64, deckhand_kit::PaneDrop>,
    bounds: std::cell::Cell<gpui_kit::Bounds<Pixels>>,
    hover: std::cell::Cell<Option<deckhand_kit::PaneDrop>>,
}

impl TabDrops {
    fn from_panel(built: &Built) -> anyhow::Result<Option<Self>> {
        let Some(handler) = built.handler("on_tab_drop")? else { return Ok(None) };
        let mut allowed = std::collections::HashMap::<u64, deckhand_kit::PaneDrop>::new();
        for (i, group) in built.call("on_tab_drop").unwrap().iter().skip(1).enumerate() {
            let ComponentArgument::Array(ids) = group else { continue };
            for id in ids {
                let ComponentArgument::Number(id) = id else { continue };
                let zones = allowed.entry(*id as u64).or_default();
                match i {
                    0 => zones.center = true,
                    1 => zones.horizontal = true,
                    _ => zones.vertical = true,
                }
            }
        }
        Ok(Some(Self { handler, allowed, bounds: Default::default(), hover: Default::default() }))
    }
}

/// Files and internal tabs share one GPUI drag type and must have a single drop listener.
fn takes_files(mut element: Stateful<Div>, handler: Option<Handler>, tabs: Option<TabDrops>, tint: Hsla, shows: impl Fn(&Window) -> bool + Clone + 'static) -> Stateful<Div> {
    if handler.is_none() && tabs.is_none() {
        return element;
    }
    let tabs = tabs.map(std::rc::Rc::new);
    if let Some(target) = tabs.clone() {
        element = element.child(
            gpui_kit::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    target.bounds.set(bounds);
                    // Only the hovered frame sets this. Leaving or cancelling a drag clears the tint.
                    if let Some(zones) = target.hover.take() {
                        zones.paint(bounds, window, cx);
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        );
    }
    let hover = tabs.clone();
    let outside = handler.clone();
    let tell = |handler: &Handler, paths: &[std::path::PathBuf], copy: bool, window: &mut Window, cx: &mut App| {
        // (the box the rows are in would hear of it too)
        cx.stop_propagation();
        let paths = paths.iter().map(|path| ComponentCallbackArgument::String(path.to_string_lossy().into_owned())).collect();
        handler.call(&[ComponentCallbackArgument::Array(paths), ComponentCallbackArgument::Boolean(copy)], window, cx);
    };
    let tinted = move |style: StyleRefinement, window: &Window| if shows(window) { style.bg(tint) } else { style };
    let same = tinted.clone();
    if let Some(outside) = outside {
        element =
            element.drag_over::<ExternalPaths>(move |style, _, window, _| same(style, window)).on_drop(move |dragged: &ExternalPaths, window, cx| tell(&outside, dragged.paths(), true, window, cx));
    }
    let files = handler.is_some();
    element
        .drag_over::<DraggedPaths>(move |style, dragged, window, _| {
            if let Some(target) = &hover
                && let Some(id) = dragged_tab(dragged)
            {
                target.hover.set(target.allowed.get(&id).copied());
                return style;
            }
            if files { tinted(style, window) } else { style }
        })
        .on_drop(move |dragged: &DraggedPaths, window, cx| {
            if let Some(target) = &tabs
                && let Some(id) = dragged_tab(dragged)
            {
                cx.stop_propagation();
                if let Some(zones) = target.allowed.get(&id)
                    && let Some((zone, _)) = zones.target(target.bounds.get(), window.mouse_position())
                {
                    target.handler.call(&[ComponentCallbackArgument::Number(id as f64), ComponentCallbackArgument::String(zone.into())], window, cx);
                }
            } else if let Some(handler) = &handler {
                tell(handler, dragged.paths(), window.modifiers().alt, window, cx);
            }
        })
}

/// Has `element` take what is dragged in from outside of the window, and show that it does.
fn takes_from_outside(element: Stateful<Div>, handler: Option<Handler>, tint: Hsla) -> Stateful<Div> {
    let Some(handler) = handler else { return element };
    element.drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(tint)).on_drop(move |dragged: &ExternalPaths, window, cx| {
        cx.stop_propagation();
        let (folders, files): (Vec<_>, Vec<_>) = dragged.paths().iter().partition(|path| path.is_dir());
        let said = |paths: Vec<&std::path::PathBuf>| ComponentCallbackArgument::Array(paths.iter().map(|path| ComponentCallbackArgument::String(path.to_string_lossy().into_owned())).collect());
        handler.call(&[said(folders), said(files)], window, cx);
    })
}

fn drop_tint(cx: &App) -> Hsla {
    use deckhand_kit::KitThemeExt as _;
    cx.kit().palette().accent.subtle.hsla()
}

/// Tells a handler where in the window it was pressed.
fn at_point(handler: Handler) -> impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static {
    move |at, window, cx| handler.call(&[at.x, at.y].map(|side| ComponentCallbackArgument::Number(f32::from(side).into())), window, cx)
}

const SPACES: &[&str] = &["none", "xxs", "xs", "sm", "md", "lg", "xl", "xxl"];
const TONES: &[&str] = &["neutral", "accent", "success", "warning", "danger", "info"];
const INKS: &[&str] = &["primary", "secondary", "muted", "link", "accent", "success", "warning", "danger", "info"];
const SIZES: &[&str] = &["sm", "md", "lg"];
const TEXT_SIZES: &[&str] = &["xs", "sm", "md", "lg", "xl"];
const VARIANTS: &[&str] = &["primary", "secondary", "ghost", "danger", "subtle"];

fn space(name: &str, cx: &App) -> gpui_kit::Pixels {
    use deckhand_kit::KitThemeExt as _;
    let s = cx.kit().spacing();
    gpui_kit::px(match name {
        "xxs" => s.xxs,
        "xs" => s.xs,
        "sm" => s.sm,
        "md" => s.md,
        "lg" => s.lg,
        "xl" => s.xl,
        "xxl" => s.xxl,
        _ => 0.,
    })
}

fn tone(name: &str) -> deckhand_kit::Tone {
    use deckhand_kit::Tone;
    match name {
        "accent" => Tone::Accent,
        "success" => Tone::Success,
        "warning" => Tone::Warning,
        "danger" => Tone::Danger,
        "info" => Tone::Info,
        _ => Tone::Neutral,
    }
}

pub(crate) fn tone_named(name: &str) -> Option<deckhand_kit::Tone> {
    TONES.contains(&name).then(|| tone(name))
}

fn ink(name: &str, cx: &App) -> deckhand_kit::Color {
    use deckhand_kit::KitThemeExt as _;
    let p = cx.kit().palette();
    match name {
        "primary" => p.text.primary,
        "secondary" => p.text.secondary,
        "muted" => p.text.muted,
        "link" => p.text.link,
        name => tone(name).colors(cx).0,
    }
}

fn text_size(name: &str, cx: &App) -> gpui_kit::Pixels {
    use deckhand_kit::KitThemeExt as _;
    let t = cx.kit().typography();
    gpui_kit::px(match name {
        "xs" => t.xs,
        "sm" => t.sm,
        "lg" => t.lg,
        "xl" => t.xl,
        _ => t.md,
    })
}

fn control_size(name: Option<SharedString>) -> deckhand_kit::ControlSize {
    use deckhand_kit::ControlSize;
    match name.as_deref() {
        Some("sm") => ControlSize::Sm,
        Some("lg") => ControlSize::Lg,
        _ => ControlSize::Md,
    }
}

/// An icon by its file's name in `assets/icons` (ours first, then the library's).
pub(crate) fn icon(name: &str) -> deckhand_kit::Icon {
    deckhand_kit::Icon::default().path(format!("icons/{name}.svg"))
}

/// What is drawn where something could not be.
pub(crate) fn problem(title: impl Into<SharedString>, why: impl Into<SharedString>) -> AnyElement {
    deckhand_kit::EmptyState::new(title).icon(icon("triangle-alert")).description(why).into_any_element()
}
