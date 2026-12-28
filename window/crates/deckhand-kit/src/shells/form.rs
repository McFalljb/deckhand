use std::{marker::PhantomData, rc::Rc};

use gpui_kit::{
    AnyElement, App, Div, ElementId, Entity, FocusHandle, FontWeight, IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce, Role, SharedString, Styled, Window, anchored,
    base::FocusTrapElement as _,
    component::{IconName, h_flex, input::Enter, v_flex},
    deferred, div,
    prelude::*,
    px,
};

use crate::{
    area::header_bar,
    overlay::{CONTEXT, CommitOutcome, DismissOverlay, EscapeOutcome, OverlayId, Overlays},
    primitives::{Button, ButtonVariant, ControlSize, IconButton, ScrollArea, read},
    theme::KitThemeExt as _,
};

type SubmitHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Where an overlay's card sits.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Dock {
    Center(Pixels),
    /// Against the right edge, full height.
    Right,
    /// Centred, near the top: the palette.
    Top,
    /// Its corner at this point of the window, with nothing darkened around it: a menu.
    At(Point<Pixels>),
}

/// The three standard AppKit window buttons and their side margins.
pub const TRAFFIC_LIGHTS_WIDTH: Pixels = px(84.);
const CONFIRM_WIDTH: Pixels = px(400.);

/// Only a centered dialog wide enough to reach the buttons needs extra space above it.
pub fn dialog_vertical_margin(window: &Window, width: Pixels, margin: Pixels) -> Pixels {
    if cfg!(target_os = "macos") && !window.is_fullscreen() && window.viewport_size().width - width < TRAFFIC_LIGHTS_WIDTH * 2. {
        margin.max(px(32.)) // 14pt inset + button + gap
    } else {
        margin
    }
}

/// An open overlay's scrim, focus trap and Escape around `card`. The topmost form also carries
/// "Discard changes?" while it is being asked.
pub(crate) fn overlay_layer(overlays: &Entity<Overlays>, id: OverlayId, dock: Dock, label: SharedString, card: Div, window: &Window, cx: &App) -> Option<AnyElement> {
    let state = overlays.read(cx);
    let handle = state.focus_handle(id)?.clone();
    let stack = state.stack();
    let depth = stack.layers().iter().position(|l| l.id == id)?;
    let topmost = !stack.layers()[depth + 1..].iter().any(|l| l.kind != crate::OverlayKind::InlineEdit);
    let discard = (topmost && stack.discard_prompt().is_some()).then(|| discard_question(overlays, state.discard_focus_handle(), cx));

    let (scrim, spacing) = (cx.kit().palette().bg.overlay, cx.kit().spacing().xl);
    let (dismiss, outside, elsewhere) = (overlays.clone(), overlays.clone(), overlays.clone());
    let margin = px(cx.kit().spacing().sm);
    let viewport = window.viewport_size();
    let layer = div()
        .id(ElementId::NamedInteger("overlay".into(), depth as u64))
        .relative()
        .w(viewport.width)
        .h(viewport.height)
        .occlude()
        .flex()
        .when(!matches!(dock, Dock::At(_)), |this| this.bg(scrim.hsla()))
        .map(|this| match dock {
            Dock::Center(width) => this.items_center().justify_center().py(dialog_vertical_margin(window, width, px(spacing))).px(if viewport.width < px(640.) { margin } else { px(spacing) }),
            Dock::Right => this.justify_end(),
            Dock::Top => this.justify_center().items_start().pt(px(96.)),
            Dock::At(_) => this,
        })
        .key_context(CONTEXT)
        .on_action(move |_: &DismissOverlay, window, cx| {
            if let EscapeOutcome::Held(_) = dismiss.update(cx, |overlays, cx| overlays.escape(window, cx)) {
                cx.propagate(); // a terminal in it takes the key
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            outside.update(cx, |overlays, cx| overlays.request_close(id, window, cx));
        })
        .map(|this| match dock {
            // the right button beside a menu closes it too
            Dock::At(at) => this
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    elsewhere.update(cx, |overlays, cx| overlays.request_close(id, window, cx));
                })
                .child(anchored().position(at).snap_to_window_with_margin(margin).child(trapped(
                    "card",
                    card.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation()),
                    &handle,
                    Role::Menu,
                    label,
                ))),
            _ => this.child(trapped("card", card, &handle, Role::Dialog, label)),
        })
        .children(discard);
    // Placed in the window, so it covers all of it from wherever its owner renders it.
    Some(deferred(anchored().position(Point::default()).child(layer)).with_priority(depth + 1).into_any_element())
}

/// A card that keeps Tab, clicks and scrolling to itself.
fn trapped(id: &'static str, card: Div, handle: &FocusHandle, role: Role, label: SharedString) -> impl IntoElement {
    card.occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).focus_trap(id, handle).role(role).aria_label(label)
}

fn discard_question(overlays: &Entity<Overlays>, handle: &FocusHandle, cx: &App) -> AnyElement {
    let (keep, discard) = (overlays.clone(), overlays.clone());
    let title = SharedString::from("Discard changes?");
    let card = confirm_card(
        title.clone(),
        "What you changed here has not been saved.".into(),
        Button::new("discard-keep").label("Keep editing").size(ControlSize::Lg).on_click(move |_, window, cx| {
            keep.update(cx, |overlays, cx| overlays.escape(window, cx));
        }),
        Button::new("discard-confirm").label("Discard").danger().size(ControlSize::Lg).on_click(move |_, window, cx| {
            discard.update(cx, |overlays, cx| overlays.confirm_discard(window, cx));
        }),
        cx,
    );
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(cx.kit().palette().bg.overlay.hsla())
        // A click outside the question answers nothing: it must not reach the form's own scrim.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(trapped("discard", card, handle, Role::Dialog, title))
        .into_any_element()
}

/// A raised surface: modals, sheets and the palette.
pub(crate) fn card(cx: &App) -> Div {
    let p = cx.kit().palette();
    v_flex()
        .bg(p.bg.elevated.hsla())
        .text_color(p.text.primary.hsla())
        .text_size(px(cx.kit().typography().md))
        .border_1()
        .border_color(p.border.default.hsla())
        .shadow(vec![p.elevation.low.to_box_shadow(), p.elevation.high.to_box_shadow()])
        .overflow_hidden()
}

fn confirm_card(title: SharedString, message: SharedString, cancel: Button, confirm: Button, cx: &App) -> Div {
    let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
    card(cx)
        .w(CONFIRM_WIDTH)
        .max_w_full()
        .rounded(cx.kit().radius_lg())
        .p(px(s.lg))
        .gap(px(s.sm))
        .child(div().text_size(px(t.lg)).font_weight(FontWeight::SEMIBOLD).child(read(title)))
        .child(div().text_color(p.text.secondary.hsla()).child(read(message)))
        .child(h_flex().justify_end().gap(px(s.sm)).pt(px(s.md)).child(cancel).child(confirm))
}

/// Which form shell a [`FormLayer`] is.
pub trait FormPlacement: 'static {
    #[doc(hidden)]
    const RIGHT: bool;
    #[doc(hidden)]
    const WIDTH: f32;
}

pub enum Centered {}

impl FormPlacement for Centered {
    const RIGHT: bool = false;
    const WIDTH: f32 = 520.;
}

pub enum Docked {}

impl FormPlacement for Docked {
    const RIGHT: bool = true;
    const WIDTH: f32 = 440.;
}

/// A form to finish or leave before anything else.
pub type FormModal = FormLayer<Centered>;
/// A longer form beside the page it is about.
pub type FormSheet = FormLayer<Docked>;

/// Title, scrolling body, and a footer that says whether there is anything to lose. Open it with
/// `overlays.open(OverlayKind::Modal | Sheet, …)`, say when it holds a draft with
/// `overlays.set_dirty`, and end a successful submit with `overlays.commit`. Every other way out
/// (Escape, ×, Cancel, a click outside) asks before it drops a draft. While a row inside it is being
/// edited and holds a draft, the form cannot be submitted: what it saved would be without it.
///
/// [`Self::frameless`] leaves the title, the padding and the footer out, for what has nothing to submit.
#[derive(IntoElement)]
pub struct FormLayer<P: FormPlacement> {
    overlays: Entity<Overlays>,
    id: OverlayId,
    title: SharedString,
    description: Option<SharedString>,
    body: Vec<AnyElement>,
    footer: Option<AnyElement>,
    submit_label: SharedString,
    submit_disabled: bool,
    submitting: bool,
    on_submit: Option<SubmitHandler>,
    width: Pixels,
    height: Option<Pixels>,
    frameless: bool,
    held: bool,
    placement: PhantomData<P>,
}

impl<P: FormPlacement> FormLayer<P> {
    pub fn new(overlays: &Entity<Overlays>, id: OverlayId, title: impl Into<SharedString>) -> Self {
        Self {
            overlays: overlays.clone(),
            id,
            title: title.into(),
            description: None,
            body: Vec::new(),
            footer: None,
            submit_label: "Save".into(),
            submit_disabled: false,
            submitting: false,
            on_submit: None,
            width: px(P::WIDTH),
            height: None,
            frameless: false,
            held: false,
            placement: PhantomData,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Something at the footer's start: a "Delete…" button, a link.
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// The verb on the primary button: "Create job", not "OK".
    pub fn submit_label(mut self, label: impl Into<SharedString>) -> Self {
        self.submit_label = label.into();
        self
    }

    pub fn submit_disabled(mut self, disabled: bool) -> Self {
        self.submit_disabled = disabled;
        self
    }

    pub fn submitting(mut self, submitting: bool) -> Self {
        self.submitting = submitting;
        self
    }

    /// Runs on the primary button, on Enter in a field, and on ⌘Enter in a text area; never while a
    /// layer above the form holds a draft.
    pub fn on_submit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// A modal's height, up to the window's. Without one a form is as tall as its body, and a frameless
    /// modal follows the window. A sheet is always as tall as the window.
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// The children alone, from edge to edge: no header, padding or footer, and no scrolling but their
    /// own. The title still names it to a screen reader. Escape, a click outside, "Discard changes?" and
    /// Enter work as in any form.
    pub fn frameless(mut self, frameless: bool) -> Self {
        self.frameless = frameless;
        self
    }

    /// The user cannot leave it now: not by Escape, ×, Cancel or a click outside. Say why in it. Escape is
    /// then for what has the keyboard, such as a terminal.
    pub fn held(mut self, held: bool) -> Self {
        self.held = held;
        self
    }
}

impl<P: FormPlacement> ParentElement for FormLayer<P> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

impl<P: FormPlacement> RenderOnce for FormLayer<P> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        self.overlays.update(cx, |overlays, _| overlays.set_held(id, self.held));
        let stack = self.overlays.read(cx).stack();
        let (dirty, blocked) = (stack.is_dirty(id), stack.dirty_child(id).is_some());
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let leave = || {
            let overlays = self.overlays.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                overlays.update(cx, |overlays, cx| overlays.request_close(id, window, cx));
            }
        };
        let submit = self.on_submit.filter(|_| !self.submit_disabled && !self.submitting).map(|submit| {
            let overlays = self.overlays.clone();
            // Asked when it runs: the draft may be newer than what is drawn.
            Rc::new(move |window: &mut Window, cx: &mut App| {
                if overlays.read(cx).stack().dirty_child(id).is_none() {
                    submit(window, cx);
                }
            })
        });
        let viewport = window.viewport_size().height;
        let height = self.height.or_else(|| self.frameless.then(|| (viewport - px(96.)).clamp(px(420.), px(780.))));
        let card = card(cx)
            .w(self.width)
            .max_w_full()
            .map(|this| if P::RIGHT { this.h_full().rounded_l(cx.kit().radius_lg()) } else { this.when_some(height, |this, height| this.h(height)).max_h_full().rounded(cx.kit().radius_lg()) })
            // A single-line field leaves Enter to the form. An inline edit inside it takes its own.
            .when_some(submit.clone(), |this, submit| this.on_action(move |_: &Enter, window, cx| submit(window, cx)));
        let card = if self.frameless {
            card.child(div().size_full().flex().flex_col().min_h_0().children(self.body))
        } else {
            let status = match (blocked, dirty) {
                (true, _) => "Save or cancel the open edit first",
                (false, true) => "Unsaved changes",
                (false, false) => "",
            };

            let header = header_bar(Some(p.bg.panel), cx)
                .items_start()
                .gap(px(s.sm))
                .px(px(s.lg))
                .py(px(s.md))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(s.xxs))
                        .child(div().text_size(px(t.lg)).font_weight(FontWeight::SEMIBOLD).child(read(self.title.clone())))
                        .when_some(self.description, |this, text| this.child(div().text_size(px(t.sm)).text_color(p.text.muted.hsla()).child(read(text)))),
                )
                .child(IconButton::new("form-close", IconName::Close, "Close").disabled(self.held).on_click(leave()));
            let body = v_flex().w_full().gap(px(s.lg)).p(px(s.lg)).children(self.body);
            let footer = h_flex()
                .flex_none()
                .gap(px(s.sm))
                .px(px(s.lg))
                .py(px(s.md))
                .bg(p.bg.panel.hsla())
                .border_t_1()
                .border_color(p.border.subtle.hsla())
                .children(self.footer)
                .child(div().flex_1().text_size(px(t.sm)).text_color(p.status.warning.hsla()).child(status))
                .child(Button::new("form-cancel").label("Cancel").size(ControlSize::Lg).disabled(self.held).on_click(leave()))
                .child(
                    Button::new("form-submit")
                        .label(self.submit_label)
                        .primary()
                        .size(ControlSize::Lg)
                        .disabled(self.submit_disabled || blocked)
                        .loading(self.submitting)
                        .when_some(submit, |b, submit| b.on_click(move |_, window, cx| submit(window, cx))),
                );
            card.child(header)
                // A sheet's body fills it; a modal is as tall as its body until the window runs out.
                .child(if P::RIGHT {
                    ScrollArea::new("form-body").child(body).into_any_element()
                } else {
                    div().id("form-body").when(self.height.is_some(), |this| this.flex_1()).min_h_0().overflow_y_scroll().child(body).into_any_element()
                })
                .child(footer)
        };
        div().absolute().children(overlay_layer(&self.overlays, id, if P::RIGHT { Dock::Right } else { Dock::Center(self.width) }, self.title, card, window, cx))
    }
}

/// One question with two answers. Confirming closes it, then runs `on_confirm`.
#[derive(IntoElement)]
pub struct ConfirmModal {
    overlays: Entity<Overlays>,
    id: OverlayId,
    title: SharedString,
    message: SharedString,
    confirm_label: SharedString,
    cancel_label: SharedString,
    danger: bool,
    on_confirm: Option<SubmitHandler>,
}

impl ConfirmModal {
    /// `title` asks the question; `message` says what will happen.
    pub fn new(overlays: &Entity<Overlays>, id: OverlayId, title: impl Into<SharedString>, message: impl Into<SharedString>) -> Self {
        Self { overlays: overlays.clone(), id, title: title.into(), message: message.into(), confirm_label: "Confirm".into(), cancel_label: "Cancel".into(), danger: false, on_confirm: None }
    }

    /// The verb that answers yes: "Delete job".
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm_label = label.into();
        self
    }

    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel_label = label.into();
        self
    }

    /// Confirming destroys something.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn on_confirm(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ConfirmModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let (cancel, confirm, on_confirm) = (self.overlays.clone(), self.overlays.clone(), self.on_confirm);
        let card = confirm_card(
            self.title.clone(),
            self.message,
            Button::new("confirm-cancel").label(self.cancel_label).size(ControlSize::Lg).on_click(move |_, window, cx| {
                cancel.update(cx, |overlays, cx| overlays.request_close(id, window, cx));
            }),
            Button::new("confirm-ok").label(self.confirm_label).variant(if self.danger { ButtonVariant::Danger } else { ButtonVariant::Primary }).size(ControlSize::Lg).on_click(
                move |_, window, cx| {
                    let outcome = confirm.update(cx, |overlays, cx| overlays.commit(id, window, cx));
                    if let (CommitOutcome::Committed, Some(on_confirm)) = (outcome, &on_confirm) {
                        on_confirm(window, cx);
                    }
                },
            ),
            cx,
        );
        div().absolute().children(overlay_layer(&self.overlays, id, Dock::Center(CONFIRM_WIDTH), self.title, card, window, cx))
    }
}
