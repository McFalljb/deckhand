//! Inspect UI: the user points at a part of Deckhand's own window, says what should change, and an agent's
//! session gets it. [`InspectRecorder`] knows what is on screen; this has the toolbar, the pick, the comment
//! and the session's queue of them.
//!
//! It is drawn over all that the content draws, dialogs and menus too, and under a [`crate::protected`]
//! prompt, which also gets every input first. What it takes of the pointer it takes before the content
//! hears of it: a pick presses nothing and closes no menu, and neither does the toolbar, whose controls
//! are pressed from here ([`InspectUi::control`]).

use std::{cell::RefCell, path::Path, rc::Rc};

use deckhand_kit::{Button, ControlSize, KitThemeExt as _, TextArea, Tone};
use deckhand_shell::{InspectRecorder, InspectedNode, Shell};
use gpui_kit::component::input::{Enter, InputEvent, TextareaState};
use gpui_kit::{
    AnyElement, App, AvailableSpace, BackGestureEvent, Bounds, Context, CursorStyle, Div, Empty, Entity, EventEmitter, FileDropEvent, FocusHandle, Hitbox, HitboxBehavior, LongPressEvent, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseEvent, MouseMoveEvent, MousePressureEvent, MouseUpEvent, PinchEvent, Pixels, Point, ScrollEvent, SharedString, Size, Subscription,
    TouchDragEvent, WeakEntity, Window, canvas, div, point, prelude::*, px, size,
};
use serde_json::{Value, json};

use crate::protected::{DEFERRED_ROUNDS, ProtectedHostLayer, on_top};
use crate::surfaces::{Comment, Surfaces};

/// What the user types, in bytes (COMMENT_TEXT_MAX, src/core/comments.odin).
const TEXT_MAX: usize = 2000;
/// A drag shorter than this is a click.
const DRAG_MIN: f32 = 4.;
/// The toolbar let go this near to an edge goes to it.
const SNAP: f32 = 32.;
/// The window's own buttons, from its top left corner.
const WINDOW_BUTTONS: Size<f32> = Size { width: 84., height: 38. };
/// The toolbar is not at the very top while the user is asked something.
const ASKED_TOP: f32 = 84.;
/// Letters of a session's title and of a comment in the lists.
const TITLE_MAX: usize = 32;
const LINE_MAX: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// The window works as ever.
    Navigate,
    Annotate,
    Region,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Popover {
    Choose,
    Review,
}

/// What the comment being written is on.
enum Draft {
    /// `inspect_comment` without its session and its text.
    New(Value),
    /// The comment with this id.
    Edit(u64),
}

struct Composer {
    draft: Draft,
    title: String,
    /// It opens beside this.
    near: Bounds<Pixels>,
    field: Entity<TextareaState>,
    /// What had the keyboard before.
    focus_before: Option<FocusHandle>,
    _events: Subscription,
}

/// A command whose answer changes something here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Flight {
    Draft,
    Session,
}

/// What a control does.
type Press = Rc<dyn Fn(&mut InspectUi, &mut Window, &mut Context<InspectUi>)>;

/// Where a control was drawn last.
struct Control {
    name: String,
    place: Bounds<Pixels>,
    /// The part of the window that shows it: less than all of it in a list that scrolls.
    mask: Bounds<Pixels>,
    /// None: it is disabled.
    press: Option<Press>,
}

/// Where the toolbar and what is open beside it were drawn.
#[derive(Default)]
struct Chrome {
    bar: Bounds<Pixels>,
    card: Option<Bounds<Pixels>>,
    /// What the toolbar is dragged by.
    grip: Bounds<Pixels>,
    /// Where the comment is written.
    field: Option<Bounds<Pixels>>,
    controls: Vec<Control>,
}

impl Chrome {
    fn has(&self, at: Point<Pixels>) -> bool {
        self.bar.contains(&at) || self.card.is_some_and(|card| card.contains(&at))
    }

    /// The control there that can be pressed.
    fn control(&self, at: Point<Pixels>) -> Option<(&str, &Press)> {
        let control = self.controls.iter().find(|control| control.place.contains(&at) && control.mask.contains(&at))?;
        Some((&control.name, control.press.as_ref()?))
    }
}

pub enum InspectEvent {
    /// The user's command. With a ticket its answer goes to [`InspectUi::answered`].
    Send {
        command: Value,
        ticket: Option<u64>,
    },
    Say(Tone, SharedString),
}

pub struct InspectUi {
    shell: Entity<Shell>,
    layer: WeakEntity<ProtectedHostLayer>,
    /// The comments and what the agents do. None: a picture's window.
    surfaces: Option<Entity<Surfaces>>,
    open: bool,
    mode: Mode,
    mini: bool,
    /// Where the toolbar is in the room there is, from 0 to 1: at an edge it stays at any size.
    place: Point<f32>,
    /// From the toolbar's corner to the pointer that drags it.
    drag: Option<Point<Pixels>>,
    /// Option is down.
    option: bool,
    hover: Option<InspectedNode>,
    /// Where the drag began and where it is.
    region: Option<(Point<Pixels>, Point<Pixels>)>,
    /// A press was taken here: its moves and its release are too. `passing`: the content's.
    captured: bool,
    passing: bool,
    /// The control a press began on.
    pressed: Option<String>,
    composer: Option<Composer>,
    popover: Option<Popover>,
    /// Who gets the comments (0: nobody yet), and whom the user chose last.
    session: u64,
    remembered: u64,
    /// [`Shell::ui_generation`] when the session was last told something.
    baseline: u64,
    flight: Option<(u64, Flight)>,
    last_ticket: u64,
    /// Waiting for `view.full` from a new core: the shell still holds the previous core's views until it lands.
    stale_views: bool,
    chrome: Rc<RefCell<Chrome>>,
    /// Has the keyboard while nothing else does: else nobody would hear of Option.
    focus: FocusHandle,
    _events: [Subscription; 3],
}

impl EventEmitter<InspectEvent> for InspectUi {}

impl InspectUi {
    pub fn new(shell: Entity<Shell>, layer: WeakEntity<ProtectedHostLayer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (this, this_window) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != this_window || event.keystroke.key != "escape" || event.keystroke.modifiers != Modifiers::default() {
                return;
            }
            if this.update(cx, |this, cx| this.on_escape(window, cx)).unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        let active = cx.observe_window_activation(window, |this, _, cx| this.interrupt(cx));
        let reloaded = cx.observe(&shell, |this, _, cx| this.changed(cx));
        Self {
            shell,
            layer,
            surfaces: None,
            open: false,
            mode: Mode::Navigate,
            mini: false,
            place: point(0.5, 1.),
            drag: None,
            option: false,
            hover: None,
            region: None,
            captured: false,
            passing: false,
            pressed: None,
            composer: None,
            popover: None,
            session: 0,
            remembered: 0,
            baseline: 0,
            flight: None,
            last_ticket: 0,
            stale_views: false,
            chrome: Rc::default(),
            focus: cx.focus_handle(),
            _events: [keys, active, reloaded],
        }
    }

    pub fn set_surfaces(&mut self, surfaces: Entity<Surfaces>, cx: &mut Context<Self>) {
        cx.observe(&surfaces, |this, _, cx| this.changed(cx)).detach();
        self.surfaces = Some(surfaces);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The keyboard is its own.
    pub fn is_composing(&self) -> bool {
        self.composer.is_some()
    }

    /// What it shows of the core may have changed.
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        if self.open {
            cx.notify();
        }
    }

    /// `ui_dir`: where the window's own panels are.
    pub fn toggle(&mut self, ui_dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return self.close(window, cx);
        }
        InspectRecorder::set_active(true, window, cx);
        self.open = true;
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        self.baseline = self.generation(cx);
        self.session = match self.remembered {
            0 => default_session(&self.view("sessions", cx), &self.view("workspaces", cx), ui_dir),
            // (it closed: comments meant for it go to no other that the user did not choose)
            chosen => self.row(chosen, cx).map_or(0, |_| chosen),
        };
        self.popover = (self.session == 0).then_some(Popover::Choose);
        cx.notify();
    }

    /// The toolbar's place and the session the user chose are there the next time.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        InspectRecorder::set_active(false, window, cx);
        self.end_draft(window, cx);
        self.interrupt(cx);
        if self.focus.is_focused(window) {
            window.blur(cx);
        }
        (self.open, self.mode, self.mini, self.popover, self.flight) = (false, Mode::Navigate, false, None, None);
        *self.chrome.borrow_mut() = Chrome::default();
        cx.notify();
    }

    /// The window is on another core, whose sessions and comments have the same numbers and are others.
    pub fn other_core(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.session, self.remembered, self.flight, self.stale_views) = (0, 0, None, true);
        self.end_draft(window, cx);
        self.interrupt(cx);
        self.popover = self.open.then_some(Popover::Choose);
        self.baseline = self.generation(cx);
        self.changed(cx);
    }

    /// A view stream message landed: a `view.full` clears stale views from a previous core.
    pub fn views_updated(&mut self, full: bool, cx: &mut Context<Self>) {
        if full {
            self.stale_views = false;
        }
        self.changed(cx);
    }

    /// A prompt came up or the window went to the back: what the pointer was doing is over.
    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        let had = self.drag.take().is_some() | self.region.take().is_some() | self.hover.take().is_some() | std::mem::take(&mut self.option);
        (self.captured, self.passing, self.pressed) = (false, false, None);
        if had {
            cx.notify();
        }
    }

    // ---- what there is ----

    fn view(&self, name: &str, cx: &App) -> Value {
        if self.stale_views {
            return Value::Null;
        }
        self.shell.read(cx).views().get(name).map(|view| view.value.clone()).unwrap_or_default()
    }

    fn row(&self, session: u64, cx: &App) -> Option<Value> {
        sessions(&self.view("sessions", cx)).find(|row| row["id"] == session).cloned()
    }

    fn generation(&self, cx: &App) -> u64 {
        self.shell.read(cx).ui_generation()
    }

    fn asked(&self, cx: &App) -> bool {
        self.layer.upgrade().is_some_and(|layer| layer.read(cx).is_active())
    }

    fn comments(&self, cx: &App) -> Vec<Comment> {
        self.surfaces.as_ref().map(|surfaces| surfaces.read(cx).comments_of(self.session)).unwrap_or_default()
    }

    fn status(&self, linked: bool, cx: &App) -> &'static str {
        if self.generation(cx) > self.baseline {
            return "UI reloaded";
        }
        if !linked {
            return "Not linked";
        }
        self.surfaces.as_ref().map_or("Linked", |surfaces| surfaces.read(cx).agents_of(self.session))
    }

    fn picks(&self) -> bool {
        !self.mini && (self.mode != Mode::Navigate || self.option)
    }

    /// Something is open that is to be finished first.
    fn locked(&self) -> bool {
        self.composer.is_some() || self.popover.is_some() || self.flight.is_some()
    }

    // ---- input ----

    /// True: the key was for this.
    fn on_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open || self.asked(cx) {
            return false;
        }
        cx.notify();
        self.pressed = None;
        if self.flight.is_some() {
            return true;
        }
        if self.region.is_some() || self.drag.is_some() {
            self.interrupt(cx);
            self.captured = true; // the button is still down
        } else if self.popover.is_some() {
            self.show_popover(None, window, cx);
        } else if self.composer.is_some() {
            self.end_draft(window, cx);
        } else {
            let shell = self.shell.read(cx);
            if self.mode == Mode::Navigate && (shell.select_open(cx) || !shell.overlays().read(cx).stack().layers().is_empty()) {
                return false;
            }
            self.close(window, cx);
        }
        true
    }

    /// The layer hears of it for this, wherever the keyboard is.
    pub fn on_modifiers(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.asked(cx) {
            return;
        }
        let option = event.modifiers.alt && !self.mini && !self.locked();
        if self.option == option {
            return;
        }
        self.option = option;
        if self.mode == Mode::Navigate && self.region.is_none() {
            self.point_at(window.mouse_position(), window, cx);
        }
        cx.notify();
    }

    /// Marks what a click here would pick.
    fn point_at(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let marks = self.picks() && self.mode != Mode::Region && !self.locked() && !self.chrome.borrow().has(at);
        let hover = marks.then(|| cx.global::<InspectRecorder>().hit_in(at, window)).flatten();
        if self.hover != hover {
            self.hover = hover;
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.passing = false;
        if self.flight.is_some() {
            self.captured = true;
            return true;
        }
        let chrome = self.chrome.borrow();
        if chrome.has(event.position) {
            // the content must not hear of this either: a menu closes at a press outside it, and a button
            // that is pressed takes the keyboard
            if chrome.field.is_some_and(|field| field.contains(&event.position)) {
                return false;
            }
            self.captured = true;
            if event.button == MouseButton::Left {
                self.drag = chrome.grip.contains(&event.position).then(|| event.position - chrome.bar.origin);
                self.pressed = chrome.control(event.position).map(|(name, _)| name.into());
            }
            return true;
        }
        drop(chrome);
        self.option = event.modifiers.alt && !self.mini;
        if !self.locked() && !self.picks() {
            self.passing = true;
            return false;
        }
        self.captured = true;
        if event.button == MouseButton::Left && !self.locked() {
            if self.mode == Mode::Annotate {
                self.pick(event.position, None, window, cx);
            } else {
                (self.region, self.hover) = (Some((event.position, event.position)), None);
                cx.notify();
            }
        }
        true
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.pressed_button.is_none() {
            if self.drag.is_some() || self.region.is_some() {
                self.interrupt(cx); // it was let go where nobody told
            }
            (self.captured, self.passing, self.pressed) = (false, false, None);
        }
        if self.passing {
            return false;
        }
        if self.drag.is_some() {
            self.move_bar(event.position, false, window, cx);
            return true;
        }
        if let Some((_, now)) = &mut self.region {
            *now = event.position;
            cx.notify();
            return true;
        }
        if self.captured || self.flight.is_some() {
            return true;
        }
        self.option = event.modifiers.alt && !self.mini;
        self.point_at(event.position, window, cx);
        !self.chrome.borrow().has(event.position) && (self.locked() || self.picks())
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if std::mem::take(&mut self.passing) {
            return false;
        }
        let (captured, pressed) = (std::mem::take(&mut self.captured), self.pressed.take());
        let press = self.chrome.borrow().control(event.position).filter(|(name, _)| pressed.as_deref() == Some(*name)).map(|(_, press)| press.clone());
        if let Some(press) = press {
            press(self, window, cx);
            return true;
        }
        if self.drag.is_some() {
            self.move_bar(event.position, true, window, cx);
            self.drag = None;
            return true;
        }
        if let Some((start, _)) = self.region.take() {
            cx.notify();
            let area = between(start, event.position, window.viewport_size());
            let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
            if w.min(h) >= DRAG_MIN {
                self.pick(area.center(), Some(area), window, cx);
            } else if self.mode == Mode::Navigate && w.max(h) < DRAG_MIN {
                self.pick(start, None, window, cx);
            }
            return true;
        }
        captured
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.holds(event.position)
    }

    /// The pointer is over the content, which gets nothing of it now.
    fn holds(&self, at: Point<Pixels>) -> bool {
        self.flight.is_some() || !self.chrome.borrow().has(at) && (self.locked() || self.picks())
    }

    fn move_bar(&mut self, to: Point<Pixels>, release: bool, window: &Window, cx: &mut Context<Self>) {
        let (Some(grab), margin) = (self.drag, cx.kit().spacing().sm) else { return };
        let (bar, room) = (self.chrome.borrow().bar.size, window.viewport_size());
        let along = |to: Pixels, grab: Pixels, bar: Pixels, room: Pixels| fraction(f32::from(to - grab) - margin, f32::from(room - bar) - 2. * margin, release);
        self.place = point(along(to.x, grab.x, bar.width, room.width), along(to.y, grab.y, bar.height, room.height));
        cx.notify();
    }

    // ---- a comment ----

    /// The comment on what is at `at`, or on `region`, whose middle that is.
    fn pick(&mut self, at: Point<Pixels>, region: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = cx.global::<InspectRecorder>().hit_in(at, window) else { return };
        let comment = comment_on(&node, region, window.viewport_size());
        let title = format!("{} › {}", node.component, if region.is_some() { "Region" } else { name_of(&node) });
        let near = region.unwrap_or(node.bounds);
        self.hover = region.is_none().then_some(node);
        self.compose(Draft::New(comment), title, near, "", window, cx);
    }

    fn compose(&mut self, draft: Draft, title: String, near: Bounds<Pixels>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| TextareaState::new(window, cx).placeholder("Comment for the agent…").default_value(text.to_string()).submit_on_enter(true).context_menu(false));
        let events = cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify());
        let focus_before = window.focused(cx);
        field.update(cx, |field, cx| {
            field.set_selected_range(text.len()..text.len(), cx);
            field.focus(window, cx);
        });
        self.composer = Some(Composer { draft, title, near, field, focus_before, _events: events });
        self.option = false;
        cx.notify();
    }

    /// Saved or not, it goes, and the keyboard is where it was.
    fn end_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = self.composer.take() else { return };
        self.hover = None;
        window.focus(&composer.focus_before.unwrap_or_else(|| self.focus.clone()), cx);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(composer) = self.composer.as_ref().filter(|_| self.flight.is_none() && self.popover.is_none()) else { return };
        let value = composer.field.read(cx).value();
        let text = cut(value.trim(), TEXT_MAX);
        if text.is_empty() {
            return;
        }
        let command = match &composer.draft {
            Draft::Edit(id) => json!({ "type": "comment_edit", "comment_id": id, "text": text }),
            Draft::New(_) if self.row(self.session, cx).is_none() => {
                self.popover = Some(Popover::Choose);
                return cx.notify();
            }
            Draft::New(comment) => {
                let mut comment = comment.clone();
                (comment["session"], comment["text"]) = (self.session.into(), text.into());
                comment
            }
        };
        self.send(command, Flight::Draft, cx);
    }

    /// The draft stays until the core took it.
    fn send(&mut self, command: Value, flight: Flight, cx: &mut Context<Self>) {
        self.last_ticket += 1;
        self.flight = Some((self.last_ticket, flight));
        cx.emit(InspectEvent::Send { command, ticket: Some(self.last_ticket) });
        cx.notify();
    }

    /// The core's answer: the id of what it made, or None when it refused, which the user was told.
    pub fn answered(&mut self, ticket: u64, made: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, flight)) = self.flight.take_if(|(own, _)| *own == ticket) else { return };
        cx.notify();
        match (flight, made) {
            (_, None) => {}
            (Flight::Draft, Some(_)) => self.end_draft(window, cx),
            (Flight::Session, Some(0)) => cx.emit(InspectEvent::Say(Tone::Danger, "No session was created".into())),
            (Flight::Session, Some(session)) => self.choose(session, window, cx),
        }
    }

    // ---- the session ----

    fn choose(&mut self, session: u64, window: &mut Window, cx: &mut Context<Self>) {
        (self.session, self.remembered) = (session, session);
        self.baseline = self.generation(cx);
        self.show_popover(None, window, cx);
    }

    fn show_popover(&mut self, popover: Option<Popover>, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = popover;
        if let (None, Some(composer)) = (popover, &self.composer) {
            composer.field.update(cx, |field, cx| field.focus(window, cx)); // it is back on screen
        } else if self.composer.is_none() {
            self.hover = None;
        }
        cx.notify();
    }

    fn start_session(&mut self, project: u64, cx: &mut Context<Self>) {
        self.session = 0; // a refusal must not leave Save with the one before
        match new_session(project, &self.view("settings", cx)) {
            Some(command) => self.send(command, Flight::Session, cx),
            None => cx.emit(InspectEvent::Say(Tone::Danger, "No coding agent is installed: Settings › Harnesses says how to get one".into())),
        }
        cx.notify();
    }

    fn send_now(&mut self, cx: &mut Context<Self>) {
        self.baseline = self.generation(cx);
        cx.emit(InspectEvent::Send { command: json!({ "type": "comments_send_now", "session": self.session }), ticket: None });
        cx.notify();
    }

    fn edit(&mut self, comment: &Comment, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let near = self.chrome.borrow().bar;
        self.compose(Draft::Edit(comment.id), "Edit comment".into(), near, &comment.text, window, cx);
    }

    // ---- drawing ----

    /// `button`, which does `press`. The pointer presses it from [`Self::on_mouse_down`] and
    /// [`Self::on_mouse_up`], as nothing else hears of that; its own click is the keyboard's and VoiceOver's.
    fn control(&self, name: impl std::fmt::Display, button: Button, enabled: bool, cx: &Context<Self>, press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Div {
        let (name, press): (_, Press) = (name.to_string(), Rc::new(press));
        let own = press.clone();
        let button = button.disabled(!enabled).on_click(cx.listener(move |this, _, window, cx| own(this, window, cx)));
        let press = enabled.then_some(press);
        self.placed(button, move |chrome, place, mask| chrome.controls.push(Control { name, place, mask, press }))
    }

    /// `child`, told of where it is drawn.
    fn placed(&self, child: impl IntoElement, tell: impl FnOnce(&mut Chrome, Bounds<Pixels>, Bounds<Pixels>) + 'static) -> Div {
        let chrome = self.chrome.clone();
        let place = canvas(move |place, window, _| tell(&mut chrome.borrow_mut(), place, window.content_mask().bounds), |_, _, _, _| {});
        div().relative().child(child).child(place.absolute().inset_0())
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let (p, s) = (cx.kit().palette(), cx.kit().spacing());
        let row = self.row(self.session, cx);
        let count = row.as_ref().and_then(|row| row["comments"].as_u64()).unwrap_or(0);
        let line = || div().flex().items_center().gap(px(s.xs));
        let handle = div().px(px(s.xs)).cursor(CursorStyle::OpenHand).text_color(p.text.muted.hsla()).child("⠿");
        let handle = self.placed(handle, |chrome, place, _| chrome.grip = place).flex_none();
        let bar = surface(cx).p(px(s.xs)).gap(px(s.xs));
        if self.mini {
            let expand = self.control("expand", Button::new("inspect-expand").primary().label(format!("Inspect · {count} ▴")), true, cx, |this, _, cx| {
                this.mini = false;
                cx.notify();
            });
            return bar.child(line().child(handle).child(expand));
        }

        let (locked, composing, flying) = (self.locked(), self.composer.is_some(), self.flight.is_some());
        let shown = if self.option && self.mode == Mode::Navigate { Mode::Annotate } else { self.mode };
        let modes = [("inspect-navigate", "Navigate", Mode::Navigate), ("inspect-annotate", "Annotate", Mode::Annotate), ("inspect-region", "Region", Mode::Region)].map(|(id, label, mode)| {
            self.control(label, Button::new(id).ghost().when(shown == mode, Button::primary).label(label), !locked, cx, move |this, _, cx| {
                (this.mode, this.hover, this.option) = (mode, None, false);
                cx.notify();
            })
        });
        let collapse = self.control("collapse", Button::new("inspect-collapse").ghost().label("−").tooltip("Collapse"), !locked, cx, |this, _, cx| {
            (this.mini, this.mode, this.hover) = (true, Mode::Navigate, None);
            cx.notify();
        });
        let done = self.control("done", Button::new("inspect-done").ghost().label("Done"), !composing && !flying, cx, Self::close);

        let status = self.status(row.is_some(), cx);
        let caption = row.as_ref().map_or("Choose session".into(), |row| title_of(row, TITLE_MAX));
        let caption = if row.is_some() || status == "UI reloaded" { format!("{caption} · {status} ▾") } else { format!("{caption} ▾") };
        let editing = matches!(&self.composer, Some(Composer { draft: Draft::Edit(_), .. }));
        let target = Button::new("inspect-session").label(caption).tooltip("Which session gets the comments").selected(self.popover == Some(Popover::Choose));
        let target = self.control("session", target, !editing && !flying, cx, |this, window, cx| this.flip(Popover::Choose, window, cx));
        let machine = row.as_ref().and_then(|row| row["machine"].as_u64()).filter(|machine| *machine != 0);
        let review = machine.map_or(format!("Review ({count})"), |no| {
            let workspaces = self.view("workspaces", cx);
            let name = rows(&workspaces, "machines").find(|one| one["no"] == no).and_then(|one| one["name"].as_str()).map(String::from);
            name.map_or("Review remotely".into(), |name| format!("Review on {name}"))
        });
        let review = Button::new("inspect-review").label(review).selected(self.popover == Some(Popover::Review));
        let review = self.control("review", review, machine.is_none() && !composing && !flying, cx, |this, window, cx| this.flip(Popover::Review, window, cx));
        let sends = !composing && !flying && row.is_some() && (machine.is_some() || count > 0);
        let send = self.control("send", Button::new("inspect-send").when(sends, Button::primary).label("Send now"), sends, cx, |this, _, cx| this.send_now(cx));

        let gap = || div().flex_1();
        bar.child(line().child(handle).children(modes).child(gap()).child(collapse).child(done)).child(line().child(target).child(gap()).child(review).child(send))
    }

    fn flip(&mut self, popover: Popover, window: &mut Window, cx: &mut Context<Self>) {
        self.show_popover((self.popover != Some(popover)).then_some(popover), window, cx);
    }

    fn composer(&self, composer: &Composer, cx: &Context<Self>) -> Div {
        let (p, s, t) = (cx.kit().palette(), cx.kit().spacing(), cx.kit().typography());
        let (width, height, flying) = (t.md * 32., t.md * 6., self.flight.is_some());
        let empty = composer.field.read(cx).value().trim().is_empty();
        let cancel = self.control("cancel", Button::new("inspect-cancel").ghost().label("Cancel"), !flying, cx, Self::end_draft);
        let save = self.control("save", Button::new("inspect-save").primary().label("Save").loading(flying), !empty, cx, |this, _, cx| this.save(cx));
        // (Shift+Enter is another line, and the field's; what it leaves to nobody it would be given as text)
        let enter = cx.listener(|this, _: &Enter, _, cx| this.save(cx));
        let field = TextArea::new(&composer.field).height(px(height)).accessibility_label("Comment for the agent").disabled(flying);
        surface(cx)
            .w(px(width))
            .p(px(s.md))
            .gap(px(s.sm))
            .child(div().truncate().text_color(p.text.secondary.hsla()).child(composer.title.clone()))
            .child(self.placed(field, |chrome, place, _| chrome.field = Some(place)).on_action(enter))
            .child(div().flex().justify_end().gap(px(s.sm)).child(cancel).child(save))
    }

    fn list(&self, popover: Popover, cx: &Context<Self>) -> Vec<AnyElement> {
        let (p, s) = (cx.kit().palette(), cx.kit().spacing());
        let entry = |id: (&'static str, u64), label: String| Button::new(id).ghost().label(label);
        let ready = self.flight.is_none();
        let mut all: Vec<AnyElement> = Vec::new();
        match popover {
            Popover::Choose => {
                for row in sessions(&self.view("sessions", cx)) {
                    let id = row["id"].as_u64().unwrap_or(0);
                    let choose = entry(("inspect-to", id), title_of(row, LINE_MAX)).selected(id == self.session);
                    all.push(self.control(format!("to {id}"), choose, ready, cx, move |this, window, cx| this.choose(id, window, cx)).into_any_element());
                }
                for project in projects(&self.view("workspaces", cx)) {
                    let id = project["id"].as_u64().unwrap_or(0);
                    let start = entry(("inspect-new", id), format!("New session in {}", short(&project_name(project), TITLE_MAX)));
                    all.push(self.control(format!("new {id}"), start, ready, cx, move |this, _, cx| this.start_session(id, cx)).into_any_element());
                }
            }
            Popover::Review => {
                for comment in self.comments(cx) {
                    let (id, what, text) = (comment.id, short(&comment.what, LINE_MAX), short(&comment.text, LINE_MAX));
                    let edit = Button::new(("inspect-edit", id)).size(ControlSize::Sm).label("Edit");
                    let edit = self.control(format!("edit {id}"), edit, true, cx, move |this, window, cx| this.edit(&comment, window, cx));
                    let delete = Button::new(("inspect-delete", id)).size(ControlSize::Sm).ghost().label("Delete");
                    let delete = self.control(format!("delete {id}"), delete, true, cx, move |_, _, cx| {
                        cx.emit(InspectEvent::Send { command: json!({ "type": "comment_delete", "comment_id": id }), ticket: None });
                    });
                    let words = div().flex_1().flex().flex_col().child(text).child(div().text_color(p.text.muted.hsla()).child(what));
                    let row = div().flex().flex_none().items_center().gap(px(s.sm)).px(px(s.sm)).py(px(s.xs));
                    all.push(row.child(words).child(edit).child(delete).into_any_element());
                }
            }
        }
        // (a long list scrolls, its rows are as high as ever)
        let mut all: Vec<AnyElement> = all.into_iter().map(|row| div().flex().flex_col().flex_none().child(row).into_any_element()).collect();
        if all.is_empty() {
            let none = if popover == Popover::Choose { if self.stale_views { "Loading sessions…" } else { "No sessions or projects" } } else { "No comments" };
            all.push(div().p(px(s.sm)).text_color(p.text.muted.hsla()).child(none).into_any_element());
        }
        all
    }
}

impl Render for InspectUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return Empty.into_any_element();
        }
        let (this, asked) = (cx.weak_entity(), self.asked(cx));
        // (before the content's own, so that it is asked first)
        let gates = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                gate(&this, window, Self::on_mouse_down);
                gate(&this, window, Self::on_mouse_move);
                gate(&this, window, Self::on_mouse_up);
                gate(&this, window, Self::on_scroll);
                gate::<MousePressureEvent>(&this, window, |this, _, window, _| this.holds(window.mouse_position()));
                gate::<PinchEvent>(&this, window, |this, _, window, _| this.holds(window.mouse_position()));
                gate::<LongPressEvent>(&this, window, |this, _, window, _| this.holds(window.mouse_position()));
                gate::<TouchDragEvent>(&this, window, |this, _, window, _| this.holds(window.mouse_position()));
                gate::<BackGestureEvent>(&this, window, |this, _, window, _| this.holds(window.mouse_position()));
                gate::<FileDropEvent>(&this, window, |this, _, window, _| this.holds(window.mouse_position()));
            },
        );

        let (p, s) = (cx.kit().palette(), cx.kit().spacing());
        let room = window.viewport_size();
        let area = self.region.map(|(start, now)| between(start, now, room));
        let drafted = self.composer.as_ref().filter(|composer| matches!(composer.draft, Draft::New(_))).map(|composer| composer.near);
        let marked = area.or(drafted).or(self.hover.as_ref().map(|node| node.bounds)).filter(|_| self.popover.is_none());
        let outline = marked.map(|at| div().w(at.size.width).h(at.size.height).border_2().border_color(p.status.warning.hsla()).bg(p.status.warning_subtle.hsla()).into_any_element());
        let named = self.hover.as_ref().filter(|_| !self.locked()).map(|node| {
            let text = if node.label.is_empty() { format!("{} › {}", node.component, node.role) } else { format!("{} › {} · {}", node.component, node.role, short(&node.label, LINE_MAX)) };
            (surface(cx).px(px(s.sm)).py(px(s.xs)).border_color(p.status.warning.hsla()).child(text).into_any_element(), node.bounds)
        });
        let bar = self.toolbar(cx).into_any_element();
        let list = self.popover.map(|popover| {
            let rows = self.list(popover, cx);
            surface(cx).id("inspect-list").items_stretch().overflow_y_scroll().p(px(s.xs)).gap(px(s.xxs)).children(rows)
        });
        let composer = self.composer.as_ref().filter(|_| self.popover.is_none()).map(|composer| (self.composer(composer, cx).into_any_element(), composer.near));
        let (margin, place, chrome, crosshair) = (s.sm, self.place, self.chrome.clone(), self.picks() && !self.locked());
        let lay = move |_, window: &mut Window, cx: &mut App| {
            let under = window.insert_hitbox(Bounds { origin: Point::default(), size: room }, HitboxBehavior::Normal);
            let mut drawn: Vec<AnyElement> = Vec::new();
            *chrome.borrow_mut() = Chrome::default(); // (what is drawn says where it is)
            let mut put = |mut element: AnyElement, at: &dyn Fn(Size<Pixels>) -> Point<Pixels>, window: &mut Window, cx: &mut App| {
                let size = element.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
                let bounds = Bounds { origin: at(size), size };
                element.prepaint_at(bounds.origin, window, cx);
                drawn.push(element);
                bounds
            };
            if let (Some(outline), Some(at)) = (outline, marked) {
                put(outline, &|_| at.origin, window, cx);
            }
            // (over the name, so laid after it, but measured first)
            let mut bar = bar;
            let bar_size = bar.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
            let bar_bounds = Bounds { origin: bar_at(place, bar_size, room, margin, asked), size: bar_size };
            if let Some((name, near)) = named {
                put(name, &|size| beside(near, size, bar_bounds, room, margin), window, cx);
            }
            put(bar, &|_| bar_bounds.origin, window, cx);
            let card = if let Some(list) = list {
                let (above, below) = (f32::from(bar_bounds.top()), f32::from(room.height - bar_bounds.bottom()));
                let height = (above.max(below) - 2. * margin).max(0.);
                let width = (f32::from(room.width) - 2. * margin).max(0.);
                let list = list.max_h(px(height)).max_w(px(width)).into_any_element();
                let at = |size: Size<Pixels>| {
                    let y = if below > above { f32::from(bar_bounds.bottom()) + margin } else { above - margin - f32::from(size.height) };
                    inside(point(bar_bounds.left(), px(y)), size, room, margin)
                };
                Some(put(list, &at, window, cx))
            } else {
                composer.map(|(card, near)| put(card, &|size| beside(near, size, bar_bounds, room, margin), window, cx))
            };
            let mut chrome = chrome.borrow_mut();
            (chrome.bar, chrome.card) = (bar_bounds, card);
            (under, drawn)
        };
        let paint = move |_, (under, drawn): (Hitbox, Vec<AnyElement>), window: &mut Window, cx: &mut App| {
            if crosshair {
                window.set_cursor_style(CursorStyle::Crosshair, &under);
            }
            for mut element in drawn {
                element.paint(window, cx);
            }
        };
        // under the badges that say whose a panel is, which are in the last round
        let over = on_top(canvas(lay, paint).absolute().inset_0().into_any_element(), DEFERRED_ROUNDS - 1, usize::MAX - 1);
        // (of no size, so that no click gives it the keyboard)
        div().absolute().inset_0().child(div().absolute().track_focus(&self.focus)).child(gates.absolute()).child(over).into_any_element()
    }
}

/// Asks `handle` whether an event of the pointer is taken here, before any of the content's listeners.
fn gate<E: MouseEvent>(this: &WeakEntity<InspectUi>, window: &mut Window, handle: fn(&mut InspectUi, &E, &mut Window, &mut Context<InspectUi>) -> bool) {
    let this = this.clone();
    window.on_mouse_event(move |event: &E, phase, window, cx| {
        if phase.capture() && this.update(cx, |this, cx| this.open && handle(this, event, window, cx)).unwrap_or(false) {
            window.prevent_default();
            cx.stop_propagation();
        }
    });
}

/// A raised box that keeps the pointer from what is behind it.
fn surface(cx: &App) -> Div {
    let kit = cx.kit();
    let (p, t) = (kit.palette(), kit.typography());
    div()
        .occlude()
        .flex()
        .flex_col()
        .rounded(kit.radius_lg())
        .border_1()
        .border_color(p.border.strong.hsla())
        .bg(p.bg.elevated.hsla())
        .shadow(vec![p.elevation.medium.to_box_shadow()])
        .text_size(px(t.md))
        .text_color(p.text.primary.hsla())
}

// ---- places ----

/// How far along `room` something at `at` is.
fn fraction(at: f32, room: f32, snap: bool) -> f32 {
    if room <= 0. {
        return 0.5;
    }
    if snap && at.min(room - at) < SNAP {
        return if at < room / 2. { 0. } else { 1. };
    }
    (at / room).clamp(0., 1.)
}

fn bar_at(place: Point<f32>, bar: Size<Pixels>, room: Size<Pixels>, margin: f32, asked: bool) -> Point<Pixels> {
    let along = |part: f32, bar: Pixels, room: Pixels| margin + part * (f32::from(room - bar) - 2. * margin).max(0.);
    let (x, mut y) = (along(place.x, bar.width, room.width), along(place.y, bar.height, room.height));
    if x < WINDOW_BUTTONS.width {
        y = y.max(WINDOW_BUTTONS.height);
    }
    if asked {
        y = y.max(ASKED_TOP);
    }
    point(px(x), px(y))
}

/// `at`, moved so that all of it is in the window.
fn inside(at: Point<Pixels>, size: Size<Pixels>, room: Size<Pixels>, margin: f32) -> Point<Pixels> {
    let along = |at: Pixels, size: Pixels, room: Pixels| px(f32::from(at).min(f32::from(room - size) - margin).max(margin));
    point(along(at.x, size.width, room.width), along(at.y, size.height, room.height))
}

/// Under `near`, or over it, or on it when it fills the window; never on the toolbar where there is
/// another place.
fn beside(near: Bounds<Pixels>, size: Size<Pixels>, bar: Bounds<Pixels>, room: Size<Pixels>, margin: f32) -> Point<Pixels> {
    let gap = px(margin);
    let tries = [near.bottom() + gap, near.top() - size.height - gap, near.top() + gap, bar.top() - size.height - gap, bar.bottom() + gap];
    let whole = Bounds { origin: Point::default(), size: room };
    let mut places = tries.into_iter().map(|y| point(inside(point(near.left(), y), size, room, margin).x, y));
    let free = |at: &Point<Pixels>| {
        let own = Bounds { origin: *at, size };
        own.top() >= whole.top() && own.bottom() <= whole.bottom() && !own.intersects(&bar)
    };
    places.find(free).unwrap_or_else(|| inside(near.origin, size, room, margin))
}

/// From one corner to the other, no further than the window.
fn between(a: Point<Pixels>, b: Point<Pixels>, room: Size<Pixels>) -> Bounds<Pixels> {
    let within = |at: Point<Pixels>| point(at.x.max(Pixels::ZERO).min(room.width), at.y.max(Pixels::ZERO).min(room.height));
    let (a, b) = (within(a), within(b));
    Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y)))
}

// ---- words ----

/// The first `max` bytes, less a letter that is not whole.
fn cut(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// One line of at most `max` letters.
fn short(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// Its root and, more than anything, its end: that is what was picked.
fn short_path(path: &str) -> String {
    if path.len() <= 104 {
        return path.into();
    }
    format!("{}…{}", cut(path, 37), &path[path.ceil_char_boundary(path.len() - 64)..])
}

fn name_of(node: &InspectedNode) -> &str {
    if node.label.is_empty() { &node.role } else { &node.label }
}

/// `inspect_comment` on it, but for the session and the text. Each part is cut as the core cuts it
/// (`inspect_what`), and the file is named as the core reads it: `user/…` is in the user's folder, and
/// `mods/<id>/…` in the mod's `ui`.
fn comment_on(node: &InspectedNode, region: Option<Bounds<Pixels>>, room: Size<Pixels>) -> Value {
    let file = match node.file.strip_prefix("mods/").and_then(|rest| rest.split_once("/ui/")) {
        Some((id, rest)) => format!("mods/{id}/{rest}"),
        None if node.provider.starts_with("user:") => format!("user/{}", node.file),
        None => node.file.to_string(),
    };
    let whole = |length: Pixels| f32::from(length) as i32;
    let region = region.map(|r| format!("region={},{},{},{}", whole(r.origin.x), whole(r.origin.y), whole(r.size.width), whole(r.size.height)));
    let (label, visible) = if region.is_some() { ("Region", "") } else { (node.label.as_ref(), node.visible.as_ref()) };
    json!({
        "type": "inspect_comment", "component": cut(&node.component, 56), "provider": cut(&node.provider, 36), "file": cut(&file, 128), "path": short_path(&node.path),
        "role": cut(&node.role, 20), "label": cut(label, 48), "visible": cut(visible, 56), "props": cut(region.as_ref().unwrap_or(&node.props), 60),
        "client": "native", "width": whole(room.width), "height": whole(room.height),
    })
}

// ---- the core's views ----

fn rows<'a>(view: &'a Value, list: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    view[list].as_array().into_iter().flatten()
}

/// The open ones that have an agent to tell.
fn sessions(view: &Value) -> impl Iterator<Item = &Value> {
    rows(view, "open").filter(|row| row["agent"] != "files")
}

/// This Mac's that a session can start in.
fn projects(view: &Value) -> impl Iterator<Item = &Value> {
    rows(view, "items").filter(|p| p["id"].as_u64().is_some_and(|id| id != 0) && p["machine"].as_u64().unwrap_or(0) == 0 && p["missing"] != true && p["group"] != "chats")
}

fn title_of(row: &Value, max: usize) -> String {
    if row["home"] == true {
        return "Atlas".into();
    }
    let title = row["title"].as_str().filter(|title| !title.is_empty()).unwrap_or("Session");
    format!("{} · #{}", short(title, max), row["id"])
}

fn project_name(project: &Value) -> String {
    ["name", "label"].into_iter().filter_map(|key| project[key].as_str()).find(|name| !name.is_empty()).unwrap_or("this project").into()
}

/// `inspect_default` in the core: the session on screen, else the last one of the project these panels are
/// from, else the last one.
fn default_session(view: &Value, workspaces: &Value, ui_dir: &Path) -> u64 {
    if let Some(row) = sessions(view).find(|row| row["id"] == view["current"]) {
        return row["id"].as_u64().unwrap_or(0);
    }
    let holds = |p: &&Value| p["cwd"].as_str().is_some_and(|cwd| !cwd.is_empty() && ui_dir.starts_with(cwd));
    let project = projects(workspaces).filter(holds).max_by_key(|p| p["cwd"].as_str().map_or(0, str::len)).map(|p| &p["id"]);
    let last = |row: &&Value| (project.is_some_and(|id| row["project"] == *id), row["shown_at"].as_u64().unwrap_or(0));
    sessions(view).max_by_key(last).and_then(|row| row["id"].as_u64()).unwrap_or(0)
}

/// `inspect_new_session` in the core: the harness used last if it is one that takes comments, else the
/// first of them that is installed.
fn new_session(project: u64, settings: &Value) -> Option<Value> {
    let installed = |id: &&str| rows(settings, "harnesses").any(|one| one["id"] == *id && one["installed"] == true);
    let order = ["pi", "claude", "codex"];
    let last = order.into_iter().filter(|id| settings["last_harness"] == *id);
    let harness = last.chain(order).find(installed)?;
    Some(if harness == "pi" { json!({ "type": "new_chat", "project_id": project }) } else { json!({ "type": "new_claude_session", "project_id": project, "harness": harness }) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    impl InspectUi {
        /// The control, if the last frame has it.
        pub fn place_of(&self, control: &str) -> Option<Bounds<Pixels>> {
            self.chrome.borrow().controls.iter().find(|own| own.name == control).map(|own| own.place)
        }

        pub fn bar(&self) -> Bounds<Pixels> {
            self.chrome.borrow().bar
        }

        /// The tool, what is open over the window, who gets the comments and what the toolbar says of them.
        pub fn said(&self, cx: &App) -> (String, &'static str, u64, &'static str) {
            let open = match (&self.composer, self.popover) {
                (_, Some(Popover::Choose)) => "choose",
                (_, Some(Popover::Review)) => "review",
                (Some(_), None) => "draft",
                _ => "",
            };
            (format!("{:?}", self.mode), open, self.session, self.status(self.row(self.session, cx).is_some(), cx))
        }

        pub fn hovered(&self) -> Option<String> {
            self.hover.as_ref().map(|node| node.path.clone())
        }
    }

    #[test]
    fn the_toolbar_goes_to_an_edge_and_stays_in_the_window() {
        assert_eq!([(20., true), (20., false), (580., true), (300., true), (-50., false), (900., false)].map(|(at, snap)| fraction(at, 600., snap)), [0., 20. / 600., 1., 0.5, 0., 1.]);
        assert_eq!(fraction(10., 0., true), 0.5, "no room to be anywhere");
        let bar = size(px(400.), px(70.));
        for (w, h) in [(1200., 800.), (500., 300.), (300., 60.)] {
            let room = size(px(w), px(h));
            for place in [point(0., 0.), point(0.5, 1.), point(1., 1.), point(0.3, 0.7)] {
                let own = Bounds { origin: bar_at(place, bar, room, 8., false), size: bar };
                assert!(own.left() >= px(8.) && own.top() >= px(8.), "{own:?}");
                assert!(own.right() <= px(f32::max(w - 8., 408.)) && own.bottom() <= px(f32::max(h - 8., 38. + 70.)), "{own:?} in {w}×{h}");
            }
        }
        let room = size(px(1200.), px(800.));
        assert_eq!(bar_at(point(0., 0.), bar, room, 8., false).y, px(38.), "beside the window's buttons it is under them");
        assert_eq!(bar_at(point(1., 0.), bar, room, 8., false).y, px(8.));
        assert_eq!(bar_at(point(1., 0.), bar, room, 8., true).y, px(84.));
    }

    // Wherever the pick and the toolbar are, the comment is whole and leaves the toolbar free.
    #[test]
    fn a_comment_opens_beside_the_pick_and_never_on_the_toolbar() {
        let (room, card) = (size(px(900.), px(600.)), size(px(416.), px(130.)));
        let (mut under, mut over) = (0, 0);
        for bar_y in [8., 250., 522.] {
            let bar = at(250., bar_y, 400., 70.);
            for x in [0., 300., 880.] {
                for y in [0., 100., 300., 560.] {
                    for (w, h) in [(20., 20.), (400., 200.), (900., 600.)] {
                        let near = at(x, y, w, h);
                        let own = Bounds { origin: beside(near, card, bar, room, 8.), size: card };
                        assert!(own.left() >= px(8.) && own.right() <= px(892.) && own.top() >= px(0.) && own.bottom() <= px(600.), "{own:?}");
                        assert!(!own.intersects(&bar), "{near:?}: {own:?} on {bar:?}");
                        under += usize::from(own.top() >= near.bottom());
                        over += usize::from(own.bottom() <= near.top());
                    }
                }
            }
        }
        assert!(under > 0 && over > 0);
    }

    #[test]
    fn a_comment_says_what_the_core_can_keep() {
        let node = InspectedNode {
            bounds: at(10., 20., 30., 40.),
            component: "deckhand.work".into(),
            provider: "user:work".into(),
            file: "panels/work/main.js".into(),
            path: "é/".repeat(60),
            role: "button".into(),
            label: "é".repeat(60).into(),
            visible: "Run".into(),
            props: "disabled=false selected=false".into(),
            is_container: false,
        };
        let room = size(px(900.), px(600.));
        let said = comment_on(&node, None, room);
        assert_eq!((&said["label"], &said["visible"], &said["props"]), (&json!("é".repeat(24)), &json!("Run"), &json!("disabled=false selected=false")));
        let path = said["path"].as_str().unwrap();
        assert!(path.len() <= 104 && path.starts_with("é/") && path.ends_with("é/") && path.contains('…'), "{path}");
        assert_eq!((&said["width"], &said["height"], &said["client"], &said["file"]), (&json!(900), &json!(600), &json!("native"), &json!("user/panels/work/main.js")));
        let of_mod = InspectedNode { provider: "mod:tidy".into(), file: "mods/tidy/ui/main.js".into(), ..node.clone() };
        assert_eq!(comment_on(&of_mod, None, room)["file"], "mods/tidy/main.js", "the core puts it in the mod's ui folder");
        let said = comment_on(&node, Some(at(1.6, 2., 30.4, 40.)), room);
        assert_eq!((&said["label"], &said["visible"], &said["props"]), (&json!("Region"), &json!(""), &json!("region=1,2,30,40")));
    }

    #[test]
    fn comments_go_to_the_session_on_screen_or_the_last_of_this_project() {
        let row = |id: u64, project: u64, agent: &str, shown: u64| json!({ "id": id, "project": project, "agent": agent, "shown_at": shown });
        let view = |current: u64, open: &[Value]| json!({ "current": current, "open": open });
        let all = [row(1, 1, "pi", 10), row(2, 1, "claude", 20), row(3, 2, "pi", 90), row(4, 1, "files", 99)];
        let work = json!({ "items": [{ "id": 1, "machine": 0, "cwd": "/src/deckhand" }, { "id": 2, "machine": 0, "cwd": "/src" }, { "id": 3, "machine": 0, "cwd": "" }, { "id": 4, "machine": 7, "cwd": "/src/deckhand/window" }] });
        let ui = Path::new("/src/deckhand/window/defaults");
        assert_eq!(default_session(&view(1, &all), &work, ui), 1);
        assert_eq!(default_session(&view(4, &all), &work, ui), 2, "a Files session has nobody to tell");
        assert_eq!(default_session(&view(0, &all), &work, Path::new("/Applications/Deckhand.app")), 3);
        assert_eq!(default_session(&view(4, &all[3..]), &work, ui), 0);

        let settings = |last: &str, there: &[&str]| json!({ "last_harness": last, "harnesses": there.iter().map(|id| json!({ "id": id, "installed": true })).collect::<Vec<_>>() });
        assert_eq!(new_session(5, &settings("claude", &["pi", "claude"])), Some(json!({ "type": "new_claude_session", "project_id": 5, "harness": "claude" })));
        assert_eq!(new_session(5, &settings("copilot", &["copilot", "pi"])), Some(json!({ "type": "new_chat", "project_id": 5 })));
        assert_eq!(new_session(5, &settings("agy", &["copilot", "agy"])), None);
    }
}
