//! Tier 1: controls. Each is a thin, opinionated face on a `gpui_component` control, so behaviour
//! (focus, accessibility, editing) is the library's and the look is one set of tokens.
//!
//! `Checkbox`, `Switch` and `Tooltip` need no opinion beyond the theme and are the library's own.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

pub use gpui_kit::component::{Icon, IconName, IndexPath, checkbox::Checkbox, switch::Switch, tooltip::Tooltip};
use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, Entity, EntityId, FocusHandle, Focusable as _, Global, HighlightStyle, Hitbox, Hsla, IntoElement, Keystroke, ParentElement, Pixels,
    RenderOnce, ScrollHandle, SharedString, Styled, StyledText, Subscription, Window,
    base::{self as gc_base, TestSupportExt as _, TestTextExt as _},
    component::{
        self as gc, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, Size, WindowExt as _,
        button::{ButtonCustomVariant, ButtonVariants as _},
        h_flex,
        input::{EditorState, GutterStyle, InputState, Replace, Search, TextareaState},
        notification::Notification,
        scroll::ScrollableElement as _,
        select::SelectState,
        v_flex,
    },
    div, point,
    prelude::*,
    px, relative,
};

use crate::{
    code::{
        CODE_CONTEXT, CodeCommand, CodeTools, RunCode, TEXT_CONTEXT,
        settings::{EditorSettings, indent_of},
    },
    theme::{Color, KitThemeExt as _, StatusTokens},
};

/// The row owns the wash, not its panels. A page stacked over Work needs the same opaque
/// backing to hide the previous header. Lock both to GPUI's clock, even if the page opens later.
#[derive(IntoElement)]
pub struct ChromeGround;

impl RenderOnce for ChromeGround {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::{Animation, AnimationExt as _};
        window.use_state(cx, |window, cx| (cx.observe_window_visibility(window, |_, _, _, cx| cx.notify()), cx.observe_window_activation(window, |_, _, cx| cx.notify())));
        let kit = cx.kit();
        let palette = kit.theme.palette(kit.appearance);
        let (panel, accent) = (palette.bg.panel.hsla(), palette.accent.primary.hsla());
        let ground = div().absolute().inset_0().size_full();
        let paint = move |ground: Div, phase: f32| {
            let tint = 0.06 - 0.05 * (phase * std::f32::consts::TAU).cos();
            let top = panel.blend(accent.opacity(0.085)).blend(accent.opacity(tint));
            ground.bg(gpui_kit::linear_gradient(180., gpui_kit::linear_color_stop(top, 0.), gpui_kit::linear_color_stop(panel, 1.)))
        };
        if !window.is_visible() || !window.is_window_active() {
            return paint(ground, 0.).into_any_element();
        }
        let breath = Animation::new(std::time::Duration::from_secs(10)).repeat_synced().with_steps(90);
        ground.with_animation("chrome", breath, paint).into_any_element()
    }
}

/// Clip to the same curve that carries the hairline. Paint it last, without adding a hitbox
/// or subtracting a border from the bounds of the surface or its drag targets.
pub fn pane_frame(body: Div, cx: &App) -> Div {
    let (radius, line) = (cx.kit().radius_md(), cx.kit().palette().border.subtle.hsla());
    let rim = gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut rim = gpui_kit::outline(bounds, line, gpui_kit::BorderStyle::Solid);
            rim.corner_radii = gpui_kit::Corners { top_left: radius, top_right: radius, ..Default::default() };
            rim.border_widths.bottom = px(0.);
            window.paint_quad(rim);
        },
    );
    div().relative().size_full().min_h_0().min_w_0().child(body.rounded_t(radius).overflow_hidden()).child(rim.absolute().inset_0().size_full())
}

/// The places a dragged tab can land in one pane. A refused edge is not a center drop.
#[derive(Clone, Copy, Default)]
pub struct PaneDrop {
    pub center: bool,
    pub horizontal: bool,
    pub vertical: bool,
}

impl PaneDrop {
    /// The outer quarters split, the middle joins. In a corner the proportionally nearer edge wins.
    /// Painting and releasing both use the current pointer, not the last mouse-move event.
    pub fn target(self, bounds: Bounds<Pixels>, at: gpui_kit::Point<Pixels>) -> Option<(&'static str, Bounds<Pixels>)> {
        if bounds.is_empty() || !bounds.contains(&at) {
            return None;
        }
        let x = (at.x - bounds.left()) / bounds.size.width;
        let y = (at.y - bounds.top()) / bounds.size.height;
        let (dx, dy) = (x.min(1. - x), y.min(1. - y));
        let mut half = bounds;
        if dx.min(dy) > 0.25 {
            self.center.then_some(("center", bounds))
        } else if dx <= dy {
            half.size.width = bounds.size.width * 0.5;
            if x > 0.5 {
                half.origin.x = bounds.center().x;
            }
            self.horizontal.then_some((if x > 0.5 { "right" } else { "left" }, half))
        } else {
            half.size.height = bounds.size.height * 0.5;
            if y > 0.5 {
                half.origin.y = bounds.center().y;
            }
            self.vertical.then_some((if y > 0.5 { "down" } else { "up" }, half))
        }
    }

    pub fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let Some((_, area)) = self.target(bounds, window.mouse_position()) else { return };
        let kit = cx.kit();
        let accent = kit.palette().accent.primary.hsla();
        let mark = gpui_kit::fill(area.dilate(-px(kit.spacing().xs)), accent.opacity(0.18)).corner_radii(kit.radius_md()).border_widths(px(kit.spacing().xxs)).border_color(accent.opacity(0.85));
        window.paint_quad(mark);
    }
}

/// Whether a scene's script plays in this process: only then is anything noted for it to find.
static SCRIPTED: AtomicBool = AtomicBool::new(false);

/// From now on scripts find what is [`seen`] and read what is [`read`]. The script driver calls it before
/// anything is drawn. There is no way to it from a panel or a mod, nor to what is noted.
pub fn show_scripts() {
    SCRIPTED.store(true, Ordering::Relaxed);
}

pub fn scripted() -> bool {
    SCRIPTED.load(Ordering::Relaxed)
}

thread_local! {
    static LAST_TOAST: Cell<SharedString> = Cell::default();
}

/// What the toast says that came last, while one is there; "": none is. For a script.
pub fn shown_toast(window: &mut Window, cx: &mut App) -> SharedString {
    if window.notifications(cx).is_empty() {
        return SharedString::default();
    }
    let text = LAST_TOAST.take();
    LAST_TOAST.set(text.clone());
    text
}

/// Text that a script can read in the window (`assert_drawn`): what a control says goes through this, but
/// for what is the control's own name.
pub fn read(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    if scripted() { text.clone().test_text(text).into_any_element() } else { text.into_any_element() }
}

/// An element that a script can find by its id or its label, and click.
pub fn seen(element: impl Element<PrepaintState = Option<Hitbox>> + InteractiveElement) -> AnyElement {
    if scripted() { element.test_support().into_any_element() } else { element.into_any_element() }
}

pub(crate) type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The three heights controls come in: 24, 28 and 34 px.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ControlSize {
    Sm,
    #[default]
    Md,
    Lg,
}

/// The library's step for a control's icon and insets; its height is [`ControlSize::height`].
impl From<ControlSize> for Size {
    fn from(size: ControlSize) -> Self {
        match size {
            ControlSize::Sm => Size::XSmall,
            ControlSize::Md => Size::Small,
            ControlSize::Lg => Size::Medium,
        }
    }
}

impl ControlSize {
    pub fn height(self) -> Pixels {
        px(match self {
            Self::Sm => 24.,
            Self::Md => 28.,
            Self::Lg => 34.,
        })
    }

    fn text(self, cx: &App) -> Pixels {
        let t = cx.kit().typography();
        px(if self == Self::Sm { t.xs } else { t.md })
    }
}

/// What a badge, pill or toast is saying.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    Info,
}

impl Tone {
    /// Its ink and the tint that goes under it.
    pub fn colors(self, cx: &App) -> (Color, Color) {
        let p = cx.kit().palette();
        let StatusTokens { success, success_subtle, warning, warning_subtle, danger, danger_subtle, info, info_subtle, .. } = p.status;
        match self {
            Self::Neutral => (p.text.secondary, p.bg.subtle),
            Self::Accent => (p.accent.text, p.accent.subtle),
            Self::Success => (success, success_subtle),
            Self::Warning => (warning, warning_subtle),
            Self::Danger => (danger, danger_subtle),
            Self::Info => (info, info_subtle),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ButtonVariant {
    /// The one action a surface is for.
    Primary,
    #[default]
    Secondary,
    /// No fill until pointed at: toolbars and rows.
    Ghost,
    /// Destroys something.
    Danger,
    /// An accent tint, for a secondary action worth noticing.
    Subtle,
}

enum ButtonMark {
    Glyph(Icon),
    Pi,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    accessibility_label: Option<SharedString>,
    icon: Option<ButtonMark>,
    variant: ButtonVariant,
    size: ControlSize,
    disabled: bool,
    selected: bool,
    loading: bool,
    tooltip: Option<SharedString>,
    focus: Option<FocusHandle>,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            accessibility_label: None,
            icon: None,
            variant: ButtonVariant::default(),
            size: ControlSize::default(),
            disabled: false,
            selected: false,
            loading: false,
            tooltip: None,
            focus: None,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(ButtonMark::Glyph(icon.into()));
        self
    }

    pub fn pi_mark(mut self) -> Self {
        self.icon = Some(ButtonMark::Pi);
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn primary(self) -> Self {
        self.variant(ButtonVariant::Primary)
    }

    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    pub fn danger(self) -> Self {
        self.variant(ButtonVariant::Danger)
    }

    pub fn subtle(self) -> Self {
        self.variant(ButtonVariant::Subtle)
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Working on it: shows a spinner and takes no clicks.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Uses a focus handle its owner keeps, so the button can be focused again after it was away.
    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = self.size.text(cx);
        let p = cx.kit().palette();
        // The library paints a custom variant's resting fill at 20%, which is `accent.subtle`.
        let own = ButtonCustomVariant::new(cx).color(p.accent.primary.into()).foreground(p.text.on_accent.into()).hover(p.accent.hover.into()).active(p.accent.active.into());
        let in_area = self.variant == ButtonVariant::Primary && cx.kit().area().is_some();
        let subtle = ButtonCustomVariant::new(cx).color(p.accent.primary.into()).foreground(p.accent.text.into()).hover(p.accent.subtle.into()).active(p.accent.subtle.into());
        gc::button::Button::new(self.id)
            .map(|b| match self.variant {
                ButtonVariant::Primary if in_area => b.custom(own),
                ButtonVariant::Primary => b.primary(),
                ButtonVariant::Secondary => b.secondary(),
                ButtonVariant::Ghost => b.ghost(),
                ButtonVariant::Danger => b.danger(),
                ButtonVariant::Subtle => b.custom(subtle),
            })
            .when(in_area && !self.disabled, |b| b.bg(p.accent.primary.hsla()))
            .with_size(self.size)
            .h(self.size.height())
            .when(self.label.is_none(), |b| b.w(self.size.height()))
            .text_size(text)
            .map(|b| match self.icon {
                // The library's icon slot is a mask. Keep the name and spinner when using a colour image instead.
                Some(ButtonMark::Pi) if !self.loading => {
                    b.child(crate::pi_mark(self.size.into())).when_some(self.label, |b, label| b.accessibility_label(label.clone()).child(div().min_w_0().truncate().child(label)))
                }
                Some(ButtonMark::Glyph(icon)) => b.icon(icon).when_some(self.label, |b, label| b.label(label)),
                _ => b.when_some(self.label, |b, label| b.label(label)),
            })
            .when_some(self.accessibility_label, |b, label| b.accessibility_label(label))
            .when_some(self.tooltip, |b, tooltip| b.tooltip(tooltip))
            .when_some(self.focus, |b, handle| b.track_focus(&handle))
            .when_some(self.on_click, |b, handler| b.on_click(move |event, window, cx| handler(event, window, cx)))
            .disabled(self.disabled)
            .selected(self.selected)
            .loading(self.loading)
    }
}

/// A square button with only an icon. Its label is what a screen reader and the tooltip say.
pub struct IconButton;

impl IconButton {
    #[expect(clippy::new_ret_no_self, reason = "an icon button is a Button, configured")]
    pub fn new(id: impl Into<ElementId>, icon: impl Into<Icon>, label: impl Into<SharedString>) -> Button {
        let label = label.into();
        let mut button = Button::new(id).ghost().icon(icon).tooltip(label.clone());
        button.accessibility_label = Some(label);
        button
    }
}

/// A shape as well as a tint for the selected row. Absolute so selection never moves text.
pub fn selection_mark(cx: &App) -> Div {
    let (p, s) = (cx.kit().palette(), cx.kit().spacing());
    div().absolute().left_0().top(px(s.xs)).bottom(px(s.xs)).w(px(s.xxs)).rounded_full().bg(p.accent.text.hsla())
}

/// A short count or word beside a title.
#[derive(IntoElement)]
pub struct Badge {
    text: SharedString,
    tone: Tone,
}

impl Badge {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), tone: Tone::Neutral }
    }

    /// A count, `99+` past 99.
    pub fn count(n: usize) -> Self {
        Self::new(if n > 99 { "99+".to_string() } else { n.to_string() })
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let number = self.text.trim_end_matches('+');
        let digits = !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit());
        tinted(self.tone, cx).rounded(cx.kit().radius_sm()).when(digits, |this| this.font_family(cx.kit().typography().mono_family.clone())).child(read(self.text))
    }
}

/// A state, as a dot and a word: "Running", "Needs you". The word is required: colour alone does
/// not say what a dot means.
#[derive(IntoElement)]
pub struct StatusPill {
    text: SharedString,
    tone: Tone,
}

impl StatusPill {
    pub fn new(tone: Tone, text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), tone }
    }
}

impl RenderOnce for StatusPill {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (ink, _) = self.tone.colors(cx);
        tinted(self.tone, cx).rounded(cx.kit().radius_md()).child(div().size(px(6.)).rounded_full().bg(ink.hsla())).child(read(self.text))
    }
}

fn tinted(tone: Tone, cx: &App) -> Div {
    let (ink, tint) = tone.colors(cx);
    let xs = cx.kit().typography().xs;
    h_flex().flex_none().h(px(18.)).px(px(6.)).gap(px(5.)).bg(tint.hsla()).text_color(ink.hsla()).text_size(px(xs)).font_weight(gpui_kit::FontWeight::MEDIUM)
}

/// A single-line field over an [`InputState`] its owner keeps.
#[derive(IntoElement)]
pub struct Input {
    state: Entity<InputState>,
    label: Option<SharedString>,
    prefix: Option<AnyElement>,
    size: ControlSize,
    disabled: bool,
    invalid: bool,
    clearable: bool,
}

impl Input {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self { state: state.clone(), label: None, prefix: None, size: ControlSize::default(), disabled: false, invalid: false, clearable: false }
    }

    /// What a screen reader calls it; the placeholder when not set.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.prefix = Some(prefix.into_any_element());
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Outlines it as holding a value that cannot be saved. Say why beside it.
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }
}

impl RenderOnce for Input {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = self.size.text(cx);
        let p = cx.kit().palette();
        gc::input::Input::new(&self.state)
            .with_size(self.size)
            .map(|i| Styled::h(i, self.size.height())) // (its own `h` is for several lines)
            .bg(p.bg.input.hsla())
            .text_size(text)
            .when(self.invalid, |i| i.border_color(p.status.danger.hsla()))
            .when_some(self.label, |i, label| i.aria_label(label))
            .when_some(self.prefix, |i, prefix| i.prefix(prefix))
            .cleanable(self.clearable)
            .disabled(self.disabled)
    }
}

/// An [`Input`] that filters what is under it. Escape is left to the overlay around it.
pub struct SearchInput;

impl SearchInput {
    #[expect(clippy::new_ret_no_self, reason = "a search field is an Input, configured")]
    pub fn new(state: &Entity<InputState>) -> Input {
        Input::new(state).prefix(Icon::new(IconName::Search).xsmall()).clearable(true)
    }
}

/// A multi-line field over a [`TextareaState`] its owner keeps.
#[derive(IntoElement)]
pub struct TextArea {
    state: Entity<TextareaState>,
    label: Option<SharedString>,
    height: Pixels,
    disabled: bool,
}

impl TextArea {
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self { state: state.clone(), label: None, height: px(96.), disabled: false }
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for TextArea {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let kit = cx.kit();
        gc::input::Textarea::new(&self.state)
            .h(self.height)
            .bg(kit.palette().bg.input.hsla())
            .text_size(px(kit.typography().md))
            .when_some(self.label, |t, label| t.aria_label(label))
            .disabled(self.disabled)
    }
}

/// Whether each code editor wraps: the library sets that and does not say it. And what has it follow
/// [`EditorSettings`] as long as it is there.
#[derive(Default)]
struct SoftWraps(HashMap<EntityId, (bool, Option<Subscription>)>);

impl Global for SoftWraps {}

/// A text of many lines edited as code, over an [`EditorState`] its owner keeps ([`Self::state`]):
/// line numbers, folding, colours by language, find, and a toolbar with Wrap, Find and where the caret is.
#[derive(IntoElement)]
pub struct CodeEditor {
    state: Entity<EditorState>,
    label: Option<SharedString>,
    /// None: all the room there is.
    height: Option<Pixels>,
    toolbar: bool,
    disabled: bool,
    readonly: bool,
}

impl CodeEditor {
    pub fn new(state: &Entity<EditorState>) -> Self {
        Self { state: state.clone(), label: None, height: Some(px(240.)), toolbar: true, disabled: false, readonly: false }
    }

    /// The state of a text in `language`, by the name of its grammar ("markdown", "toml"; "": plain text). It
    /// is shown as [`EditorSettings`] has it, now and when that changes; `wrap`: but for this, which the place says.
    pub fn state(language: &str, value: impl Into<SharedString>, wrap: Option<bool>, window: &mut Window, cx: &mut App) -> Entity<EditorState> {
        let (language, value) = (grammar(language), value.into());
        let own = EditorSettings::of(cx).clone();
        let on = wrap.unwrap_or(own.wraps(&language));
        let state = cx.new(|cx| {
            let state = EditorState::new(window, cx).language(language).line_number(own.line_numbers).folding(true).indent_guides(own.indent_guides);
            state.soft_wrap(on).tab_size(own.indent(indent_of(&value))).default_value(value)
        });
        Self::note_wrap(&state, on, cx);
        let (editor, was) = (state.downgrade(), RefCell::new(own));
        let follows = window.observe_global::<EditorSettings>(cx, move |window, cx| {
            let now = EditorSettings::of(cx).clone();
            let was = was.replace(now.clone());
            if let Some(state) = editor.upgrade() {
                let language = state.read(cx).language_name();
                // (one that was turned over here stays, unless that is what changed)
                if wrap.is_none() && now.wraps(&language) != was.wraps(&language) {
                    Self::set_soft_wrap(&state, now.wraps(&language), window, cx);
                }
                state.update(cx, |state, cx| {
                    state.set_line_number(now.line_numbers, window, cx);
                    state.set_indent_guides(now.indent_guides, window, cx);
                });
                Self::follow_indent(&state, cx);
            }
        });
        if let Some(noted) = cx.default_global::<SoftWraps>().0.get_mut(&state.entity_id()) {
            noted.1 = Some(follows);
        }
        state
    }

    /// Puts another text in its place.
    pub fn set_value(state: &Entity<EditorState>, value: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let value: SharedString = value.into();
        state.update(cx, |state, cx| state.set_value(value, window, cx));
        Self::follow_indent(state, cx);
    }

    /// It indents as its text does, else as the settings say.
    fn follow_indent(state: &Entity<EditorState>, cx: &mut App) {
        let indent = EditorSettings::of(cx).indent(indent_of(&state.read(cx).value()));
        state.update(cx, |state, cx| state.set_tab_size(indent, cx));
    }

    /// Colours the text as another language.
    pub fn set_language(state: &Entity<EditorState>, language: &str, cx: &mut App) {
        let language = grammar(language);
        state.update(cx, |state, cx| state.set_highlighter(language, cx));
    }

    pub fn soft_wrap(state: &Entity<EditorState>, cx: &App) -> bool {
        // (the library's default is to wrap)
        cx.try_global::<SoftWraps>().and_then(|all| all.0.get(&state.entity_id())).is_none_or(|(on, _)| *on)
    }

    pub fn set_soft_wrap(state: &Entity<EditorState>, on: bool, window: &mut Window, cx: &mut App) {
        Self::note_wrap(state, on, cx);
        state.update(cx, |state, cx| state.set_soft_wrap(on, window, cx));
    }

    fn run(state: &Entity<EditorState>, tools: &Entity<CodeTools>, command: CodeCommand, window: &mut Window, cx: &mut App) {
        match command {
            CodeCommand::ToggleWrap => {
                let on = !Self::soft_wrap(state, cx);
                Self::set_soft_wrap(state, on, window, cx);
            }
            // (from the search's own field too, which is not in the library's editor)
            CodeCommand::Find | CodeCommand::Replace => state.update(cx, |state, cx| state.open_search(command == CodeCommand::Replace, cx)),
            CodeCommand::FindNext | CodeCommand::FindPrevious => state.update(cx, |state, cx| {
                if command == CodeCommand::FindNext {
                    state.next_search_match(cx)
                } else {
                    state.previous_search_match(cx)
                };
                cx.notify();
            }),
            _ => {
                tools.update(cx, |tools, cx| tools.run(command, window, cx));
            }
        }
    }

    fn note_wrap(state: &Entity<EditorState>, on: bool, cx: &mut App) {
        let id = state.entity_id();
        let noted = &mut cx.default_global::<SoftWraps>().0;
        if let Some(noted) = noted.get_mut(&id) {
            noted.0 = on;
        } else {
            noted.insert(id, (on, None));
            cx.observe_release(state, move |_, cx| {
                cx.default_global::<SoftWraps>().0.remove(&id);
            })
            .detach();
        }
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Its height, the toolbar's included.
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Takes the room its parent gives it, in place of a height.
    pub fn fill(mut self) -> Self {
        self.height = None;
        self
    }

    pub fn toolbar(mut self, toolbar: bool) -> Self {
        self.toolbar = toolbar;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Takes no edits, and can still be read, searched and copied from.
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.readonly = readonly;
        self
    }
}

fn grammar(language: &str) -> SharedString {
    if language.is_empty() { "text".into() } else { language.to_owned().into() }
}

/// What the toolbar of a [`CodeEditor`] says of its text.
#[derive(Clone, PartialEq)]
struct CodeStatus {
    language: SharedString,
    wrap: bool,
    /// The caret's line and column, from 1.
    at: (u32, u32),
}

impl CodeStatus {
    fn of(state: &Entity<EditorState>, cx: &App) -> Self {
        let editor = state.read(cx);
        let at = editor.cursor_position();
        Self { language: editor.language_name(), wrap: CodeEditor::soft_wrap(state, cx), at: (at.line + 1, at.character + 1) }
    }
}

impl RenderOnce for CodeEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (state, disabled) = (self.state, self.disabled);
        if disabled && state.read(cx).search_session().is_active() {
            state.update(cx, |state, cx| state.close_search(cx));
        }
        // whoever draws this draws it again when what the toolbar says has changed
        let status = window.use_keyed_state(("code-editor", state.entity_id()), cx, |_, cx| {
            cx.observe(&state, |status: &mut CodeStatus, state, cx| {
                let now = CodeStatus::of(&state, cx);
                if *status != now {
                    *status = now;
                    cx.notify();
                }
            })
            .detach();
            CodeStatus::of(&state, cx)
        });
        let tools = window.use_keyed_state(("code-tools", state.entity_id()), cx, |_, cx| CodeTools::new(&state, cx));
        let CodeStatus { language, wrap, at: (line, column) } = status.read(cx).clone();
        let kit = cx.kit();
        let (p, s, t, radius) = (kit.palette(), kit.spacing(), kit.typography(), kit.radius_md());
        let style = &cx.theme().highlight_theme.style;
        let mut gutter = GutterStyle::default();
        if let Some(color) = style.editor_line_number {
            gutter = gutter.with_line_number_color(color);
        }
        if let Some(color) = style.editor_active_line_number {
            gutter = gutter.with_active_line_number_color(color);
        }
        let toolbar = self.toolbar.then(|| {
            let (wrapped, found) = (state.clone(), state.clone());
            h_flex()
                .flex_none()
                .w_full()
                .gap(px(s.xs))
                .px(px(s.xs))
                .py(px(s.xxs))
                .border_b_1()
                .border_color(p.border.subtle.hsla())
                .bg(p.bg.panel.hsla())
                .text_size(px(t.xs))
                .text_color(p.text.muted.hsla())
                .child(
                    Button::new("code-wrap")
                        .label("Wrap")
                        .ghost()
                        .size(ControlSize::Sm)
                        .selected(wrap)
                        .disabled(disabled)
                        .on_click(move |_, window, cx| Self::set_soft_wrap(&wrapped, !wrap, window, cx)),
                )
                .child(Button::new("code-find").label("Find").ghost().size(ControlSize::Sm).disabled(disabled).on_click(move |_, _, cx| found.update(cx, |state, cx| state.open_search(false, cx))))
                .child(div().flex_1())
                .child(Badge::new(language))
                .child(div().flex_none().child(format!("Ln {line}, Col {column}")))
        });
        let focused = state.focus_handle(cx).is_focused(window);
        let (ran, pressed) = (state.clone(), tools.clone());
        v_flex()
            .id(("code-editor-box", state.entity_id()))
            .key_context(CODE_CONTEXT)
            .map(|this| {
                if disabled {
                    // the library's own editor would open its search
                    return this.capture_action(|_: &Search, _, cx| cx.stop_propagation()).capture_action(|_: &Replace, _, cx| cx.stop_propagation());
                }
                this.on_action(move |RunCode(command): &RunCode, window, cx| Self::run(&ran, &tools, *command, window, cx))
            })
            .w_full()
            .map(|this| match self.height {
                Some(height) => this.h(height),
                None => this.h_full().min_h_0(),
            })
            .overflow_hidden()
            .rounded(radius)
            .border_1()
            .border_color(if focused { p.border.focus.hsla() } else { p.border.strong.hsla() })
            .bg(p.bg.input.hsla())
            .children(toolbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .key_context(TEXT_CONTEXT)
                    .when(!disabled, |text| {
                        text.capture_key_down(move |event, window, cx| {
                            if pressed.update(cx, |tools, cx| tools.surround(&event.keystroke, window, cx)) {
                                cx.stop_propagation();
                            }
                        })
                    })
                    .child(
                        gc::input::Editor::new(&state)
                            .h(relative(1.))
                            .bordered(false)
                            .rounded_none()
                            .bg(p.bg.input.hsla())
                            .gutter_style(gutter)
                            .when_some(self.label, |editor, label| editor.aria_label(label))
                            .disabled(disabled)
                            .readonly(self.readonly),
                    ),
            )
    }
}

/// One choice of a [`Select`].
#[derive(Clone, PartialEq, Debug)]
pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: label.into() }
    }
}

impl gc::searchable_list::SearchableListItem for SelectOption {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }
}

pub type SelectOptions = SelectState<Vec<SelectOption>>;

/// A dropdown over a [`SelectOptions`] its owner keeps, which emits the library's `SelectEvent`.
#[derive(IntoElement)]
pub struct Select {
    state: Entity<SelectOptions>,
    label: Option<SharedString>,
    placeholder: Option<SharedString>,
    size: ControlSize,
    disabled: bool,
}

impl Select {
    pub fn new(state: &Entity<SelectOptions>) -> Self {
        Self { state: state.clone(), label: None, placeholder: None, size: ControlSize::default(), disabled: false }
    }

    /// The state for `options`, with `value` chosen when it is one of them.
    pub fn state(options: Vec<SelectOption>, value: Option<&str>, window: &mut Window, cx: &mut App) -> Entity<SelectOptions> {
        let chosen = value.and_then(|v| options.iter().position(|o| o.value == v)).map(|row| IndexPath::default().row(row));
        cx.new(|cx| SelectState::new(options, chosen, window, cx))
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = self.size.text(cx);
        gc::select::Select::new(&self.state)
            .with_size(self.size)
            .h(self.size.height())
            .bg(cx.kit().palette().bg.input.hsla())
            .text_size(text)
            .when_some(self.label, |s, label| s.accessibility_label(label))
            .when_some(self.placeholder, |s, placeholder| s.placeholder(placeholder))
            .disabled(self.disabled)
    }
}

type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// One of a few views of the same place.
#[derive(IntoElement)]
pub struct Tabs {
    id: ElementId,
    labels: Vec<SharedString>,
    selected: usize,
    segmented: bool,
    on_select: Option<SelectHandler>,
}

impl Tabs {
    pub fn new(id: impl Into<ElementId>, labels: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        Self { id: id.into(), labels: labels.into_iter().map(Into::into).collect(), selected: 0, segmented: false, on_select: None }
    }

    pub fn selected(mut self, index: usize) -> Self {
        self.selected = index;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        gc::tab::TabBar::new(self.id)
            .map(|bar| if self.segmented { bar.segmented() } else { bar.underline() })
            .small()
            .selected_index(self.selected)
            .children(self.labels.into_iter().map(|label| gc::tab::Tab::new().label(label)))
            .when_some(self.on_select, |bar, handler| bar.on_click(move |index, window, cx| handler(index, window, cx)))
    }
}

/// A mode switch: [`Tabs`] in one track, for two to four short words.
pub struct SegmentedControl;

impl SegmentedControl {
    #[expect(clippy::new_ret_no_self, reason = "a segmented control is Tabs, configured")]
    pub fn new(id: impl Into<ElementId>, labels: impl IntoIterator<Item = impl Into<SharedString>>) -> Tabs {
        Tabs { segmented: true, ..Tabs::new(id, labels) }
    }
}

/// The pages of a place, in its header ([`crate::header_bar`]) and as high as that: the one that is shown
/// has a line on the header's own edge. A page can have a count, of what waits in it.
#[derive(IntoElement)]
pub struct HeaderTabs {
    id: ElementId,
    pages: Vec<(SharedString, usize)>,
    selected: Option<usize>,
    on_select: Option<SelectHandler>,
}

impl HeaderTabs {
    /// Each page's name, and its count: 0 for none.
    pub fn new(id: impl Into<ElementId>, pages: impl IntoIterator<Item = (SharedString, usize)>) -> Self {
        Self { id: id.into(), pages: pages.into_iter().collect(), selected: None, on_select: None }
    }

    /// None while something else of the place is shown.
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    /// Runs on every press, on that of the page that is shown too.
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for HeaderTabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let (selected, of) = (self.selected, self.pages.len());
        let ring = BoxShadow { color: p.border.focus.hsla(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: true };
        gc_base::Tabs::new(self.id).flex().h_full().children(self.pages.into_iter().enumerate().map(|(i, (name, count))| {
            let handler = self.on_select.clone();
            let (on, ring) = (Some(i) == selected, ring.clone());
            let said = if count > 0 { SharedString::from(format!("{name}, {count}")) } else { name.clone() };
            gc_base::Tab::new(i)
                .selected(on)
                .set_position(i + 1, of)
                .accessibility_label(said)
                .relative()
                .flex_none()
                .h_full()
                .px(px(s.sm))
                .gap(px(s.xs))
                .text_size(px(t.md))
                .whitespace_nowrap()
                .text_color(if on { p.accent.text } else { p.text.secondary }.hsla())
                .when(on, |this| this.font_weight(gpui_kit::FontWeight::MEDIUM))
                .when(!on, |this| this.hover(|style| style.text_color(p.text.primary.hsla())))
                .focus_visible(move |style| style.shadow(vec![ring]))
                .child(name)
                .when(count > 0, |this| this.child(Badge::count(count).tone(Tone::Warning)))
                .when(on, |this| this.child(div().absolute().bottom_0().left(px(s.sm)).right(px(s.sm)).h(px(2.)).bg(p.accent.primary.hsla())))
                .when_some(handler, |this, handler| this.on_click(move |_, window, cx| handler(&i, window, cx)))
        }))
    }
}

/// A shortcut as this OS writes it, from keystroke syntax: `shift-cmd-n`, or a chord with a space
/// between its strokes. Text that is not a keystroke shows as it is.
#[derive(IntoElement)]
pub struct Kbd {
    keys: SharedString,
}

impl Kbd {
    pub fn new(keys: impl Into<SharedString>) -> Self {
        Self { keys: keys.into() }
    }

    /// The glyphs of one stroke (`⇧⌘N`).
    pub fn format(stroke: &str, cx: &App) -> Option<String> {
        Keystroke::parse_with_os(stroke, cx.platform_info().os).ok().map(|k| gc::kbd::Kbd::format(&k))
    }
}

impl RenderOnce for Kbd {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.kit().palette();
        let (ink, fill, edge, text, radius) = (p.text.secondary, p.bg.subtle, p.border.default, cx.kit().typography().xs, cx.kit().radius_sm());
        let strokes: Vec<String> = self.keys.split_whitespace().map(|stroke| Self::format(stroke, cx).unwrap_or_else(|| stroke.to_string())).collect();
        h_flex().flex_none().gap(px(3.)).children(strokes.into_iter().map(move |stroke| {
            h_flex().h(px(18.)).min_w(px(18.)).px(px(4.)).justify_center().rounded(radius).border_1().border_color(edge.hsla()).bg(fill.hsla()).text_color(ink.hsla()).text_size(px(text)).child(stroke)
        }))
    }
}

/// A hairline between groups.
#[derive(IntoElement)]
pub struct Divider {
    vertical: bool,
    accent: bool,
}

impl Divider {
    pub fn horizontal() -> Self {
        Self { vertical: false, accent: false }
    }

    pub fn vertical() -> Self {
        Self { vertical: true, accent: false }
    }

    /// The line that marks what is in front, beside or under it: two pixels, in the accent.
    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }
}

impl RenderOnce for Divider {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.kit().palette();
        let (ink, width) = if self.accent { (p.accent.primary, px(2.)) } else { (p.border.subtle, px(1.)) };
        div().flex_none().bg(ink.hsla()).map(|d| if self.vertical { d.w(width).h_full() } else { d.h(width).w_full() })
    }
}

/// What a list or page shows when it has nothing: what belongs here, and the way to add it.
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Option<Icon>,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { icon: None, title: title.into(), description: None, action: None }
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(s.sm))
            .p(px(s.xl))
            .when_some(self.icon, |this, icon| this.child(div().p(px(s.sm)).rounded(cx.kit().radius_lg()).bg(p.bg.subtle.hsla()).child(icon.large().text_color(p.text.secondary.hsla()))))
            .child(div().text_center().text_size(px(t.lg)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(p.text.primary.hsla()).child(read(self.title)))
            .when_some(self.description, |this, text| this.child(div().max_w(px(360.)).text_center().text_size(px(t.sm)).text_color(p.text.secondary.hsla()).child(read(text))))
            .when_some(self.action, |this, action| this.child(div().pt(px(s.xs)).child(action)))
    }
}

/// A vertical scroll area with the theme's scrollbar. It fills the space its parent gives it.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    handle: Option<ScrollHandle>,
    reveal: Option<usize>,
    children: Vec<AnyElement>,
}

impl ScrollArea {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), handle: None, reveal: None, children: Vec::new() }
    }

    /// Scroll it from outside: keep the handle, and reveal a child with it.
    pub fn track(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// Brings this child (from 0) into view, when it is another one than at the last draw: the chosen
    /// row of a list that is stepped through with the keyboard. The user scrolls on from there.
    pub fn reveal(mut self, child: Option<usize>) -> Self {
        self.reveal = child;
        self
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| (ScrollHandle::new(), None));
        let (own, shown) = state.read(cx).clone();
        let handle = self.handle.unwrap_or(own);
        if shown != self.reveal {
            state.update(cx, |state, _| state.1 = self.reveal);
            self.reveal.into_iter().for_each(|child| handle.scroll_to_item(child));
        }
        div().relative().flex_1().size_full().min_h_0().child(div().id(self.id).size_full().overflow_y_scroll().track_scroll(&handle).children(self.children)).vertical_scrollbar(&handle)
    }
}

/// The small title over a group, with an optional count and actions at its end.
#[derive(IntoElement)]
pub struct SectionHeader {
    title: SharedString,
    count: Option<usize>,
    actions: Vec<AnyElement>,
}

impl SectionHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), count: None, actions: Vec::new() }
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for SectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        h_flex()
            .w_full()
            .min_h(px(28.))
            .flex_none()
            .flex_wrap()
            .gap_x(px(s.sm))
            .child(div().min_w_0().max_w_full().whitespace_normal().text_size(px(t.sm)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(p.text.secondary.hsla()).child(read(self.title)))
            .when_some(self.count, |this, n| this.child(Badge::count(n)))
            .child(div().flex_1())
            .children(self.actions)
    }
}

/// A fact: its name, then its value.
#[derive(IntoElement)]
pub struct KeyValueRow {
    key: SharedString,
    value: AnyElement,
    mono: bool,
    stacked: bool,
}

impl KeyValueRow {
    pub fn new(key: impl Into<SharedString>, value: impl IntoElement) -> Self {
        Self { key: key.into(), value: value.into_any_element(), mono: false, stacked: false }
    }

    /// Sets the value in the code font: paths, ids, hashes.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Puts the name over the value: for a column too narrow for both.
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }
}

impl RenderOnce for KeyValueRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let key = div().flex_none().text_color(p.text.muted.hsla()).child(read(self.key));
        let (row, key) = if self.stacked { (v_flex().gap(px(s.xxs)), key.text_size(px(t.xs))) } else { (h_flex().items_start().gap(px(s.md)), key.w(px(112.))) };
        // (in a column its share of the length is its height, which is its own)
        row.w_full().py(px(s.xs)).text_size(px(t.sm)).child(key).child(
            div()
                .map(|this| if self.stacked { this.w_full() } else { this.flex_1() })
                .min_w_0()
                .text_color(p.text.primary.hsla())
                .when(self.mono, |this| this.font_family(t.mono_family.clone()))
                .child(self.value),
        )
    }
}

/// A line of text with some byte ranges in the accent ink: search results.
#[derive(IntoElement)]
pub struct HighlightedText {
    text: SharedString,
    spans: Vec<Range<usize>>,
}

impl HighlightedText {
    /// `spans` as [`crate::fuzzy_match`] returns them.
    pub fn new(text: impl Into<SharedString>, spans: Vec<Range<usize>>) -> Self {
        Self { text: text.into(), spans }
    }
}

impl RenderOnce for HighlightedText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink: Hsla = cx.kit().palette().accent.text.into();
        let style = HighlightStyle { color: Some(ink), font_weight: Some(gpui_kit::FontWeight::SEMIBOLD), ..Default::default() };
        let text = StyledText::new(self.text.clone()).with_highlights(self.spans.into_iter().map(move |span| (span, style)));
        if scripted() { text.test_text(self.text).into_any_element() } else { text.into_any_element() }
    }
}

/// A passing message in the window's corner. Anything that needs an answer is a dialog instead.
pub struct Toast {
    message: SharedString,
    note: Notification,
    goes: bool,
}

impl Toast {
    pub fn new(tone: Tone, message: impl Into<SharedString>) -> Self {
        let message = message.into();
        let note = match tone {
            Tone::Success => Notification::success(message.clone()),
            Tone::Warning => Notification::warning(message.clone()),
            Tone::Danger => Notification::error(message.clone()),
            Tone::Neutral | Tone::Accent | Tone::Info => Notification::info(message.clone()),
        };
        // (its message is drawn by the library, where no script can read it)
        let said = message.clone();
        let note = if scripted() { note.message("").content(move |_, _, _| read(said.clone())) } else { note };
        // An error stays until it is read.
        let goes = tone != Tone::Danger;
        Self { message, note: note.autohide(goes), goes }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.note = self.note.title(title);
        self
    }

    /// A button that does something about it, once. It goes by itself as any other of its tone does.
    pub fn action(mut self, label: impl Into<SharedString>, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let (label, on_click) = (label.into(), Rc::new(on_click));
        self.note = self.note.action(move |_, _, cx| {
            let on_click = on_click.clone();
            let pressed = cx.listener(move |note: &mut Notification, _: &gpui_kit::ClickEvent, window, cx| {
                note.dismiss(window, cx);
                on_click(window, cx);
            });
            gpui_kit::component::button::Button::new("toast-action").label(label.clone()).on_click(pressed)
        });
        self.note = self.note.autohide(self.goes);
        self
    }

    /// It takes the place of the one before with this name.
    pub fn named(mut self, name: &'static str) -> Self {
        self.note = self.note.id1::<Self>(name);
        self
    }

    /// Whether it goes by itself: an error does not.
    pub fn goes(mut self, goes: bool) -> Self {
        self.goes = goes;
        self.note = self.note.autohide(goes);
        self
    }

    /// Shows it. The window's root must be the library's `Root` (`gpui_kit::open_window` does this).
    pub fn show(self, window: &mut Window, cx: &mut App) {
        if scripted() {
            println!("[autotest] toast: {}", self.message);
            LAST_TOAST.set(self.message);
        }
        window.push_notification(self.note, cx);
    }
}
