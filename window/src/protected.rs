//! Protected host chrome: the prompts nothing but the user may answer, drawn by compiled Rust above
//! every script panel, user override and mod.
//!
//! [`ProtectedHostLayer`] wraps the window's whole content. While a prompt is up:
//!
//! - **It is on top.** The prompt is drawn in GPUI's window prompt slot, which GPUI lays out from
//!   the window's origin, unclipped, and paints after the content and every deferred layer, whatever
//!   their nesting or priority. Nothing in the element tree can move, clip or cover it. A caller that
//!   takes the slot loses it again at once ([`ProtectedHostLayer::reclaim`]).
//! - **It takes all input.** Pointer events stop in a capture listener that is registered before any
//!   content's; keys stop in an interceptor that runs before the keymap, and the focus is taken back
//!   on every draw.
//! - **Only a hand answers it.** An answer needs a press and a release of the mouse on the button, or
//!   a key press that is not a repeat, at least [`ARM_DELAY`] after this very prompt was first drawn.
//!   There is no action, command or public method that answers, and an [`Answer`] cannot be made
//!   outside this file. A grant also needs [`ProtectedHostLayer::check`] to hold right then.
//!
//! The provenance badges ([`ProtectedHostLayer::set_origin_labels`]) are drawn after every deferred
//! layer of the content too, under the prompt.
//!
//! Its colours are a shipped theme's, never the active one, which a user file or a mod may have made
//! unreadable. `ctrl-alt-shift-escape` ([`ProtectedEvent::EmergencyReset`]) is read before any keymap,
//! prompt up or not.

use std::{
    cell::RefCell,
    collections::{HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_kit::theme::{ActiveTheme, DEFAULT_THEME, DeckhandTheme, Palette, ThemeAppearance, ThemeRegistry};
use gpui_kit::{
    AnyElement, AnyView, App, BackGestureEvent, Bounds, Context, EventEmitter, FileDropEvent, FocusHandle, Focusable, FontWeight, Hitbox, HitboxBehavior, Hsla, KeyDownEvent, KeyUpEvent, Keystroke,
    LongPressEvent, Modifiers, MouseButton, MouseDownEvent, MouseEvent, MouseExitEvent, MouseMoveEvent, MousePressureEvent, MouseUpEvent, PinchEvent, Pixels, Point, PromptLevel, PromptResponse, Role,
    ScrollEvent, ScrollHandle, Subscription, TouchDragEvent, WeakEntity, Window, canvas, deferred, div, point, prelude::*, px,
};
use serde_json::{Value, json};

/// How long a prompt shows before it can be answered: a click or key already on its way when it
/// appeared, or aimed at the prompt it replaced, is not an answer to it.
pub const ARM_DELAY: Duration = Duration::from_millis(500);
/// A held reset chord is one reset.
const RESET_REPEAT: Duration = Duration::from_secs(1);
/// GPUI draws deferred layers in rounds, each one's nested layers in the next, and allows this many
/// (it panics past them). What is last in the last round is over everything the content can draw.
const DEFERRED_ROUNDS: usize = 10;
const CARD_WIDTH: f32 = 540.;
const MARGIN: f32 = 16.;

// ---- what is asked ----

/// Where something comes from, as the host knows it. Never built from what a script says of itself.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Origin {
    Bundled,
    UserOverride,
    /// A mod, by its id.
    Mod(String),
    /// Another machine, by its host name.
    #[allow(dead_code)] // no panel comes from one yet
    Remote(String),
}

impl Origin {
    pub fn label(&self) -> String {
        match self {
            Self::Bundled => "Bundled".into(),
            Self::UserOverride => "User Override".into(),
            Self::Mod(id) => format!("Third-Party Mod: {}", one_line(id)),
            Self::Remote(host) => format!("Remote: {}", one_line(host)),
        }
    }
}

/// Who sent a command, as the core authenticated it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Asker {
    /// Its kind on the wire (`control`, `mod`, `panel`...).
    pub kind: String,
    /// Kind `mod`: which one. Empty when the source does not say.
    pub mod_id: String,
}

impl Asker {
    /// The state stream's `Caller` object, or the kind alone, as `get_state` and the attention view
    /// have it. `None` for a caller nobody set.
    fn from_json(v: &Value) -> Option<Self> {
        let text = |key: &str| v.get(key).and_then(Value::as_str);
        let kind = v.as_str().or_else(|| text("kind")).filter(|kind| !matches!(*kind, "" | "none"))?;
        Some(Self { kind: kind.into(), mod_id: text("mod_id").unwrap_or_default().into() })
    }

    fn text(&self) -> String {
        match self.kind.as_str() {
            "ui" => "You, in Deckhand".into(),
            "control" => "An agent or script with a control token".into(),
            "panel" => "An agent in one of your tabs".into(),
            "mod" if !self.mod_id.is_empty() => format!("The mod {}", one_line(&self.mod_id)),
            "mod" => "A mod".into(),
            "script" => "A script".into(),
            "app" => "An app tab".into(),
            "tab_host" => "A web page or app tab".into(),
            other => one_line(other),
        }
    }
}

/// A command the core parked until the user confirms it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Confirmation {
    /// The core's stable id. `confirmation.parked` has none: take it from the state stream's
    /// `pending_confirmations`, or the `attention` view.
    pub id: u64,
    /// The core's question, shown whole.
    pub summary: String,
    /// Who asked, when the source has it.
    pub caller: Option<Asker>,
    /// The command's class (`delete`, `tab_close`...).
    pub class: String,
    pub origin: Origin,
}

impl Confirmation {
    /// One entry of the state's `pending_confirmations` or the attention view's `confirmations`.
    /// A mod the core names as the caller is the origin, whatever `origin` is.
    pub fn from_json(v: &Value, origin: Origin) -> Option<Self> {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        let caller = v.get("caller").and_then(Asker::from_json);
        let origin = match &caller {
            Some(asker) if asker.kind == "mod" && !asker.mod_id.is_empty() => Origin::Mod(asker.mod_id.clone()),
            _ => origin,
        };
        Some(Self { id: v.get("id")?.as_u64().filter(|id| *id != 0)?, summary: text("summary")?, caller, class: text("class").unwrap_or_default(), origin })
    }
}

/// A mod's version waiting for the user's approval.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ModReview {
    pub id: String,
    pub version: String,
    /// The hash of the bytes under review: approving sends it, so a version that replaced them on
    /// disk meanwhile is refused by the core.
    pub hash: String,
    pub made_by_agent: bool,
    /// What the waiting version asks for, by wire name.
    pub capabilities: Vec<String>,
    /// What the approved version has; `None` when none is approved.
    pub approved: Option<Vec<String>>,
    /// `mod_revert` has an earlier version to go back to.
    pub has_previous: bool,
}

impl ModReview {
    /// One mod of `mod_list` or the mods view; `None` when no version of it waits.
    pub fn from_json(v: &Value) -> Option<Self> {
        let text = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let names = |key: &str| -> Option<Vec<String>> { v.get(key)?.as_array()?.iter().map(|c| c.as_str().map(str::to_string)).collect() };
        let (id, hash, approved_hash) = (text("id"), text("hash"), text("approved_hash"));
        if id.is_empty() || hash.is_empty() || hash == approved_hash {
            return None;
        }
        Some(Self {
            id,
            version: text("version"),
            hash,
            made_by_agent: text("created_by") == "agent",
            capabilities: names("pending_caps")?,
            approved: if approved_hash.is_empty() { None } else { Some(names("caps")?) },
            has_previous: v.get("has_previous").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

/// Why closing the window waits for an answer.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct QuitNotice {
    /// Files whose changes closing would lose.
    pub unsaved: Vec<String>,
    /// The job sheet is open with a draft in it.
    pub job_draft: bool,
    /// The background core and its sessions run on after the window closes.
    pub sessions_run_on: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Prompt {
    Confirmation(Confirmation),
    ModReview(ModReview),
    Quit(QuitNotice),
}

/// What makes two prompts the same question.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PromptKey {
    Confirmation(u64),
    ModReview(String),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    /// Cancel, Reject, or keep the window: Escape, and what Enter does until another is picked.
    Cancel,
    /// Mod review: back to the version before.
    Revert,
    /// Quit: end the background core and its sessions too.
    StopAll,
    Approve,
}

impl Prompt {
    pub fn key(&self) -> PromptKey {
        match self {
            Self::Confirmation(c) => PromptKey::Confirmation(c.id),
            Self::ModReview(m) => PromptKey::ModReview(m.id.clone()),
            Self::Quit(_) => PromptKey::Quit,
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Confirmation(_) => "Confirm this action?".into(),
            Self::ModReview(m) => format!("Approve the mod {}?", one_line(&m.id)),
            Self::Quit(q) if q.loses_work() => "Close with unsaved changes?".into(),
            Self::Quit(_) => "Close Deckhand's window?".into(),
        }
    }

    fn origin(&self) -> Origin {
        match self {
            Self::Confirmation(c) => c.origin.clone(),
            Self::ModReview(m) => Origin::Mod(m.id.clone()),
            Self::Quit(_) => Origin::Bundled,
        }
    }

    /// What must be on screen whatever else the prompt says: it is never in the part that scrolls.
    fn pinned_warning(&self) -> Option<&'static str> {
        match self {
            Self::ModReview(m) if m.capabilities.iter().any(|c| c == "exec") => capability_text("exec").map(|(text, _)| text),
            _ => None,
        }
    }

    /// The buttons, in order. The first is always [`Choice::Cancel`].
    fn choices(&self) -> Vec<(Choice, &'static str)> {
        match self {
            Self::Confirmation(_) => vec![(Choice::Cancel, "Cancel"), (Choice::Approve, "Approve")],
            Self::ModReview(m) => {
                let mut choices = vec![(Choice::Cancel, "Reject")];
                if m.has_previous {
                    choices.push((Choice::Revert, "Revert"));
                }
                // what cannot be described cannot be approved here
                if m.capabilities.iter().all(|c| capability_text(c).is_some()) {
                    choices.push((Choice::Approve, "Approve This Version"));
                }
                choices
            }
            Self::Quit(q) => {
                let mut choices = vec![(Choice::Cancel, "Keep Working")];
                if q.sessions_run_on && !q.loses_work() {
                    choices.push((Choice::StopAll, "Stop All Sessions and Quit…"));
                }
                choices.push((Choice::Approve, if q.loses_work() { "Discard Changes and Close" } else { "Close Window" }));
                choices
            }
        }
    }
}

impl QuitNotice {
    fn loses_work(&self) -> bool {
        !self.unsaved.is_empty() || self.job_draft
    }
}

/// What a capability lets a mod do (`src/core/mod_caller.odin`'s `Mod_Cap`), and whether it is a
/// warning. `None`: a newer core's, which this window cannot describe.
pub fn capability_text(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        "display" => ("Can change how Deckhand looks and is laid out", false),
        "read_state" => ("Can read your projects, sessions and Atlas's memory", false),
        "focus" => ("Can switch which session, tab or pane is shown", false),
        "send_text" => ("Can type into your terminals and send prompts to your agents", true),
        "run_process" => ("Can open and close sessions and tabs, and run or stop jobs", true),
        "file_write" => ("Can create, change, move and delete files in your projects", true),
        "network" => ("Can open web pages, and read and act on them in browser tabs", true),
        "harness_overlay" => ("Can change the rules your agents follow", true),
        "exec" => ("Can run any command on this Mac", true),
        _ => return None,
    })
}

/// `text` as written, with every character that would be invisible, or would reorder the ones
/// around it, spelled out: what the user reads is what is there.
fn visible_text(text: &str, allow_newline: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hidden = (c != '\n' || !allow_newline) && c.is_control()
            || (!allow_newline && c != ' ' && c.is_whitespace())
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e007f}');
        if hidden { out.extend(c.escape_unicode()) } else { out.push(c) }
    }
    out
}

fn visible(text: &str) -> String {
    visible_text(text, true)
}

/// [`visible`] for a file path on one line: preserves ASCII spaces verbatim and escapes control or
/// non-space whitespace characters so distinct paths (e.g. `notes\tdraft.md` vs `notes draft.md`)
/// stay distinguishable and cannot break lines.
fn one_line_path(text: &str) -> String {
    visible_text(text, false)
}

/// [`visible`] for a name, a version or another fact of one line: every run of white space, line
/// breaks and control characters is one space, so it cannot push what follows it away.
fn one_line(text: &str) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty());
    visible(&words.collect::<Vec<_>>().join(" "))
}

// ---- what comes of it ----

/// The user's answer. Its fields are private and nothing outside this file can make one.
#[derive(Debug)]
pub struct Answer {
    prompt: Prompt,
    choice: Choice,
}

impl Answer {
    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub fn choice(&self) -> Choice {
        self.choice
    }

    /// The core command that carries it out. `None` where the host acts itself: an approved
    /// confirmation (it re-sends the parked command with its token), a window that closes or stays,
    /// and a rejected update of a mod whose approved version goes on running.
    pub fn command(&self) -> Option<Value> {
        match (&self.prompt, self.choice) {
            (Prompt::Confirmation(c), Choice::Cancel) => Some(json!({"type": "cancel_confirmation", "id": c.id})),
            (Prompt::ModReview(m), Choice::Approve) => Some(json!({"type": "mod_approve", "id": m.id, "hash": m.hash})),
            (Prompt::ModReview(m), Choice::Revert) => Some(json!({"type": "mod_revert", "id": m.id})),
            (Prompt::ModReview(m), Choice::Cancel) if m.approved.is_none() => Some(json!({"type": "mod_disable", "id": m.id})),
            (Prompt::Quit(_), Choice::StopAll) => Some(json!({"type": "quit", "stop_sessions": true})),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub enum ProtectedEvent {
    Answered(Answer),
    /// `ctrl-alt-shift-escape`: go back to the bundled UI, whatever the user's or a mod's does.
    EmergencyReset,
}

/// Why the prompt on screen may not be what the user is answering.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Breach {
    /// Not drawn, or another prompt's drawing.
    NotDrawn,
    /// GPUI's prompt slot holds something else.
    SlotTaken,
    /// It does not cover the window exactly.
    NotFullWindow,
    Clipped,
    /// Part of the card, its buttons or its pinned warning is outside the window.
    OffScreen,
    /// Something above it takes the pointer.
    Covered,
}

// ---- the layer ----

struct Pending {
    /// Of this prompt with this content: a prompt whose content changes is a new question.
    serial: u64,
    prompt: Prompt,
}

/// What the last drawing of the prompt recorded.
struct Painted {
    serial: u64,
    first_drawn: Instant,
    bounds: Bounds<Pixels>,
    mask: Bounds<Pixels>,
    hitbox: Hitbox,
    card: Bounds<Pixels>,
    /// [`Prompt::pinned_warning`]'s.
    warning: Option<Bounds<Pixels>>,
    /// It says that there is more to scroll to.
    more: bool,
    buttons: Vec<(Choice, Bounds<Pixels>)>,
}

/// A provenance badge the host pins to the top right corner of a panel.
#[derive(Clone, PartialEq, Debug)]
pub struct OriginLabel {
    pub origin: Origin,
    /// The panel's, in the layer's coordinates.
    pub panel: Bounds<Pixels>,
}

/// See the module's documentation. Create one per window, around everything the window shows, with
/// no key listener on an element above it (that one would get a prompt's keys first) and not in a
/// deferred element (see [`DEFERRED_ROUNDS`]), and subscribe to its [`ProtectedEvent`]s.
pub struct ProtectedHostLayer {
    content: AnyView,
    focus: FocusHandle,
    /// What had the focus when the first prompt came up, and gets it back after the last.
    focus_before: Option<FocusHandle>,
    look: Arc<DeckhandTheme>,
    labels: Vec<OriginLabel>,
    /// The first is on screen. A new one waits its turn: it never replaces what is being read.
    queue: VecDeque<Pending>,
    last_serial: u64,
    /// Confirmations answered here that the core may still list.
    answered: HashSet<u64>,
    selected: usize,
    hovered: Option<Choice>,
    /// The mouse went down on this button of this prompt, once it could be answered.
    pressed: Option<(u64, Choice)>,
    key_taken: bool,
    scroll: ScrollHandle,
    painted: Rc<RefCell<Option<Painted>>>,
    /// Held strongly by GPUI's prompt slot alone, so it is gone exactly when the slot lost it.
    overlay: WeakEntity<ProtectedOverlay>,
    last_reset: Option<Instant>,
    after_draw: Option<AfterDraw>,
    _keys: Subscription,
}

type AfterDraw = Rc<dyn Fn(&mut Window, &mut App)>;

impl EventEmitter<ProtectedEvent> for ProtectedHostLayer {}

impl ProtectedHostLayer {
    pub fn new(content: impl Into<AnyView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (this, this_window) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != this_window {
                return;
            }
            // Stopping here keeps the key from the keymap and from every key listener but the first
            // on the focus path. That is this layer's or the overlay's (`take_key`): GPUI hangs the
            // prompt under whichever element drew the last deferred layer, so the path to it may
            // lead through the content, but only below this layer.
            let taken = this.update(cx, |this, cx| {
                let reset = is_emergency_reset(&event.keystroke);
                if reset {
                    this.emergency_reset(cx);
                }
                reset || this.is_active()
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        Self {
            content: content.into(),
            focus: cx.focus_handle(),
            focus_before: None,
            look: ThemeRegistry::builtin().get(DEFAULT_THEME).expect("the default look ships").clone(),
            labels: Vec::new(),
            queue: VecDeque::new(),
            last_serial: 0,
            answered: HashSet::new(),
            selected: 0,
            hovered: None,
            pressed: None,
            key_taken: false,
            scroll: ScrollHandle::new(),
            painted: Rc::default(),
            overlay: WeakEntity::new_invalid(),
            last_reset: None,
            after_draw: None,
            _keys: keys,
        }
    }

    /// A prompt is up: the window's own actions (menus, shortcuts) should wait.
    pub fn is_active(&self) -> bool {
        !self.queue.is_empty()
    }

    #[cfg(test)]
    pub fn current(&self) -> Option<&Prompt> {
        self.queue.front().map(|p| &p.prompt)
    }

    /// Asks. A prompt with the same key is the same question: with the same content nothing
    /// happens, with another it is asked again from the start.
    pub fn open(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.queue.iter().position(|p| p.prompt.key() == prompt.key());
        if at.is_some_and(|i| self.queue[i].prompt == prompt) {
            return;
        }
        // The layer's own: the last prompt was only just answered, and has not given it back yet.
        if !self.is_active() && !self.focus.is_focused(window) {
            self.focus_before = window.focused(cx);
        }
        self.last_serial += 1;
        let pending = Pending { serial: self.last_serial, prompt };
        match at {
            Some(i) => self.queue[i] = pending,
            None => self.queue.push_back(pending),
        }
        self.shown_changed(window, cx);
    }

    /// Takes a question back: it was answered elsewhere, or no longer applies.
    pub fn dismiss(&mut self, key: &PromptKey, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.retain(|p| p.prompt.key() != *key);
        self.shown_changed(window, cx);
    }

    /// The confirmations the core has parked now, all of them. One just answered here stays away
    /// while the core still lists it ([`Self::answer_failed`] brings it back).
    pub fn sync_confirmations(&mut self, confirmations: Vec<Confirmation>, window: &mut Window, cx: &mut Context<Self>) {
        let listed: HashSet<u64> = confirmations.iter().map(|c| c.id).collect();
        self.answered.retain(|id| listed.contains(id));
        self.queue.retain(|p| !matches!(&p.prompt, Prompt::Confirmation(c) if !listed.contains(&c.id)));
        for c in confirmations {
            if !self.answered.contains(&c.id) {
                self.open(Prompt::Confirmation(c), window, cx);
            }
        }
        self.shown_changed(window, cx);
    }

    /// The answer to this confirmation did not reach the core: the next sync asks again.
    pub fn answer_failed(&mut self, id: u64) {
        self.answered.remove(&id);
    }

    /// Called each time the layer itself is drawn: not when only a view in it is.
    #[cfg_attr(not(all(feature = "test-hooks", unix)), allow(dead_code))]
    pub fn after_draw(&mut self, f: impl Fn(&mut Window, &mut App) + 'static) {
        self.after_draw = Some(Rc::new(f));
    }

    #[cfg(test)]
    pub fn origin_labels(&self) -> &[OriginLabel] {
        &self.labels
    }

    /// Where a click gives this answer to the prompt on screen.
    #[cfg(test)]
    pub fn button_center(&self, choice: Choice) -> Option<Point<Pixels>> {
        self.painted.borrow().as_ref()?.buttons.iter().find(|(own, _)| *own == choice).map(|(_, bounds)| bounds.center())
    }

    pub fn set_origin_labels(&mut self, labels: Vec<OriginLabel>, cx: &mut Context<Self>) {
        if self.labels != labels {
            self.labels = labels;
            cx.notify();
        }
    }

    /// The menu's way to the reset; the chord needs no caller.
    pub fn emergency_reset(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self.last_reset.replace(now).is_none_or(|last| now.duration_since(last) >= RESET_REPEAT) {
            cx.emit(ProtectedEvent::EmergencyReset);
        }
    }

    /// Whether what is on screen is the current prompt, whole, over everything, taking all input.
    pub fn check(&self, window: &Window) -> Result<(), Breach> {
        let painted = self.painted.borrow();
        let painted = painted.as_ref().filter(|p| self.queue.front().is_some_and(|q| q.serial == p.serial)).ok_or(Breach::NotDrawn)?;
        if self.overlay.upgrade().is_none() || !window.has_active_prompt() {
            return Err(Breach::SlotTaken);
        }
        let whole = Bounds { origin: Point::default(), size: window.viewport_size() };
        if painted.bounds != whole {
            return Err(Breach::NotFullWindow);
        }
        if !within(&whole, &painted.mask) {
            return Err(Breach::Clipped);
        }
        let mut parts = painted.buttons.iter().map(|(_, b)| b).chain(&painted.warning);
        if !within(&painted.card, &whole) || !parts.all(|b| within(b, &painted.card)) {
            return Err(Breach::OffScreen);
        }
        let inset = |b: &Bounds<Pixels>| [point(b.left() + px(1.), b.top() + px(1.)), b.center(), point(b.right() - px(1.), b.bottom() - px(1.))];
        let probes = inset(&whole).into_iter().chain(inset(&painted.card)).chain(painted.buttons.iter().flat_map(|(_, b)| inset(b)));
        if !probes.into_iter().all(|p| painted.hitbox.is_hovered_at(p, window)) {
            return Err(Breach::Covered);
        }
        Ok(())
    }

    /// After any change of the queue: a different first prompt starts afresh, and the overlay is up
    /// exactly while there is one.
    fn shown_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let serial = self.queue.front().map(|p| p.serial);
        if self.painted.borrow().as_ref().map(|p| p.serial) != serial {
            (self.selected, self.hovered, self.pressed) = (0, None, None);
            self.scroll.set_offset(Point::default());
        }
        match (serial, self.overlay.upgrade()) {
            (Some(_), None) => self.raise(window, cx),
            // GPUI empties the slot and gives the focus back
            (None, Some(overlay)) => overlay.update(cx, |_, cx| cx.emit(PromptResponse(0))),
            _ => {}
        }
        debug_assert!(self.queue.iter().enumerate().all(|(i, p)| self.queue.iter().skip(i + 1).all(|q| q.prompt.key() != p.prompt.key())), "one question is queued twice");
        cx.notify();
    }

    /// Puts the overlay into GPUI's prompt slot.
    fn raise(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        let layer = cx.entity();
        let focus = self.focus.clone();
        let overlay = cx.new(|cx| {
            cx.observe(&layer, |_, _, cx| cx.notify()).detach();
            ProtectedOverlay { layer: layer.downgrade(), focus }
        });
        self.overlay = overlay.downgrade();
        // GPUI gives the focus back to what has it now: not to what took the slot meanwhile
        match &self.focus_before {
            Some(before) => window.focus(before, cx),
            None => window.blur(cx),
        }
        cx.observe_release_in(&overlay, window, |this, _, window, cx| this.reclaim(window, cx)).detach();
        // The only way into the slot is a custom prompt; the builder is this one call's.
        cx.set_prompt_builder(move |_, _, _, _, handle, window, cx| handle.with_view(overlay.clone(), window, cx));
        drop(window.prompt(PromptLevel::Critical, "", None, &["Cancel"], cx));
        cx.reset_prompt_builder();
    }

    /// The slot dropped the overlay. With a prompt still waiting something else took it: take it back.
    fn reclaim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_active() {
            *self.painted.borrow_mut() = None;
            self.shown_changed(window, cx);
        }
    }

    // ---- input ----

    /// The first prompt, once the user has had [`ARM_DELAY`] to see it.
    fn armed(&self, cx: &App) -> Option<&Pending> {
        let current = self.queue.front()?;
        let painted = self.painted.borrow();
        let drawn = painted.as_ref().filter(|p| p.serial == current.serial)?.first_drawn;
        (cx.background_executor().now().duration_since(drawn) >= ARM_DELAY).then_some(current)
    }

    fn button_at(&self, position: Point<Pixels>) -> Option<Choice> {
        self.painted.borrow().as_ref()?.buttons.iter().find(|(_, b)| b.contains(&position)).map(|(c, _)| *c)
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // a click that only brought the window forward was not aimed at the prompt
        let armed = self.armed(cx).map(|p| p.serial).filter(|_| event.button == MouseButton::Left && !event.first_mouse);
        self.pressed = armed.zip(self.button_at(event.position));
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
        let released_on = self.queue.front().map(|p| p.serial).zip(self.button_at(event.position));
        if let Some((_, choice)) = self.pressed.take().filter(|p| Some(*p) == released_on) {
            self.answer(choice, window, cx);
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let hovered = self.button_at(event.position);
        if self.hovered != hovered {
            self.hovered = hovered;
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(event.delta.pixel_delta(px(20.)).y, cx);
    }

    fn scroll_by(&mut self, dy: Pixels, cx: &mut Context<Self>) {
        let y = (self.scroll.offset().y + dy).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(px(0.), y));
        cx.notify();
    }

    /// The first key listener on the focus path, prompt up or not.
    fn take_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.key_taken = self.is_active() || is_emergency_reset(&event.keystroke);
        if self.key_taken {
            cx.stop_propagation();
            self.on_key_down(event, window, cx);
        }
    }

    /// The release of a key taken here is taken too, even when the press closed the prompt.
    fn take_key_up(&mut self, _: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.key_taken) || self.is_active() {
            cx.stop_propagation();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A key held since before the prompt came up, or too early for it, was not meant for it: it
        // must not even move the selection.
        let Some(current) = self.armed(cx).filter(|_| !event.is_held) else { return };
        let choices = current.prompt.choices();
        let Keystroke { key, modifiers, .. } = &event.keystroke;
        let backwards = *modifiers == Modifiers::shift();
        if *modifiers != Modifiers::default() && !(backwards && key == "tab") {
            return;
        }
        let page = self.scroll.bounds().size.height * 0.8;
        match key.as_str() {
            "tab" | "right" | "left" => {
                let step = if backwards || key == "left" { choices.len() - 1 } else { 1 };
                self.selected = (self.selected + step) % choices.len();
                cx.notify();
            }
            "up" => self.scroll_by(px(20.), cx),
            "down" => self.scroll_by(px(-20.), cx),
            "pageup" => self.scroll_by(page, cx),
            "pagedown" => self.scroll_by(-page, cx),
            "escape" => self.answer(Choice::Cancel, window, cx),
            "enter" | "space" => self.answer(choices[self.selected].0, window, cx),
            _ => {}
        }
    }

    /// The one way a prompt is answered, called only for the two input events above.
    fn answer(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if self.armed(cx).is_none_or(|p| !p.prompt.choices().iter().any(|(c, _)| *c == choice)) {
            return;
        }
        // Saying no is always safe; anything else needs the user to have seen what they say yes to.
        if choice != Choice::Cancel
            && let Err(breach) = self.check(window)
        {
            eprintln!("deckhand: a protected prompt was not approved: {breach:?}");
            window.refresh();
            return;
        }
        let Some(Pending { prompt, .. }) = self.queue.pop_front() else { return };
        if let Prompt::Confirmation(c) = &prompt {
            self.answered.insert(c.id);
        }
        cx.emit(ProtectedEvent::Answered(Answer { prompt, choice }));
        self.shown_changed(window, cx);
    }
}

/// Edges may touch (GPUI's `is_contained_within` does not let them).
fn within(inner: &Bounds<Pixels>, outer: &Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() && inner.top() >= outer.top() && inner.right() <= outer.right() && inner.bottom() <= outer.bottom()
}

fn is_emergency_reset(keystroke: &Keystroke) -> bool {
    keystroke.key == "escape" && keystroke.modifiers == Modifiers { control: true, alt: true, shift: true, ..Modifiers::default() }
}

/// Stops one kind of pointer event before any content's listener while a prompt is up, and gives it
/// to the layer.
fn gate<E: MouseEvent>(layer: &WeakEntity<ProtectedHostLayer>, window: &mut Window, handle: fn(&mut ProtectedHostLayer, &E, &mut Window, &mut Context<ProtectedHostLayer>)) {
    let layer = layer.clone();
    window.on_mouse_event(move |event: &E, phase, window, cx| {
        if !phase.capture() {
            return;
        }
        let taken = layer.update(cx, |layer, cx| {
            let active = layer.is_active();
            if active {
                handle(layer, event, window, cx);
            }
            active
        });
        if taken.unwrap_or(false) {
            window.prevent_default();
            cx.stop_propagation();
        }
    });
}

impl Render for ProtectedHostLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = cx.weak_entity();
        // The first child: its listeners are registered before the content's, so they run first.
        let gates = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                gate(&layer, window, ProtectedHostLayer::on_mouse_down);
                gate(&layer, window, ProtectedHostLayer::on_mouse_up);
                gate(&layer, window, ProtectedHostLayer::on_mouse_move);
                gate(&layer, window, ProtectedHostLayer::on_scroll);
                gate::<MousePressureEvent>(&layer, window, |_, _, _, _| {});
                gate::<MouseExitEvent>(&layer, window, |_, _, _, _| {});
                gate::<PinchEvent>(&layer, window, |_, _, _, _| {});
                gate::<LongPressEvent>(&layer, window, |_, _, _, _| {});
                gate::<TouchDragEvent>(&layer, window, |_, _, _, _| {});
                gate::<BackGestureEvent>(&layer, window, |_, _, _, _| {});
                gate::<FileDropEvent>(&layer, window, |_, _, _, _| {});
            },
        );
        let palette = self.look.palette(appearance(window, cx));
        let labels = self
            .labels
            .iter()
            .map(|label| div().absolute().top(label.panel.top()).left(label.panel.left()).w(label.panel.size.width).flex().justify_end().p(px(4.)).child(origin_badge(&label.origin, palette)));
        // The last child, deferred again in every round: always the last of its round, it is drawn
        // after whatever the content defers, however deep and at any priority.
        let labels = (!self.labels.is_empty()).then(|| {
            let badges = div().absolute().top_0().left_0().size_full().children(labels).into_any_element();
            (0..DEFERRED_ROUNDS).fold(badges, |badges, _| deferred(badges).with_priority(usize::MAX).into_any_element())
        });
        let drawn = self.after_draw.clone().map(|f| canvas(|_, _, _| {}, move |_, _, window, cx| f(window, cx)).absolute());
        div()
            .size_full()
            .relative()
            .capture_key_down(cx.listener(Self::take_key))
            .capture_key_up(cx.listener(Self::take_key_up))
            .child(gates.absolute())
            .child(self.content.clone())
            .children(drawn)
            .children(labels)
    }
}

// ---- drawing ----

fn appearance(window: &Window, cx: &App) -> ThemeAppearance {
    cx.try_global::<ActiveTheme>().map_or_else(|| window.appearance().into(), |active| active.appearance)
}

/// The provenance badge, in a shipped theme's `palette`.
pub fn origin_badge(origin: &Origin, palette: &Palette) -> impl IntoElement + use<> {
    let (ink, tint) = match origin {
        Origin::Bundled => (palette.status.success, palette.status.success_subtle),
        Origin::UserOverride => (palette.status.info, palette.status.info_subtle),
        Origin::Mod(_) => (palette.status.warning, palette.status.warning_subtle),
        Origin::Remote(_) => (palette.accent.text, palette.accent.subtle),
    };
    // the tint is see-through: over a ground of its own, so a panel cannot show through and hide it
    let ground = tint.over(palette.bg.elevated);
    div().flex_none().px(px(6.)).py(px(1.)).rounded(px(4.)).bg(ground.hsla()).text_color(ink.hsla()).text_size(px(11.)).font_weight(FontWeight::MEDIUM).child(origin.label())
}

/// The prompt itself, in GPUI's prompt slot.
pub struct ProtectedOverlay {
    layer: WeakEntity<ProtectedHostLayer>,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for ProtectedOverlay {}

impl Focusable for ProtectedOverlay {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProtectedOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(layer) = self.layer.upgrade() else { return div().into_any_element() };
        // The slot is rendered after the content's own render and before its paint: a focus stolen
        // there is back before any text field of the content's could ask for the text input.
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let look = layer.read(cx).look.clone();
        let palette = look.palette(appearance(window, cx));
        let layer_state = layer.read(cx);
        let Some(Pending { serial, prompt }) = layer_state.queue.front() else { return div().into_any_element() };
        let (serial, armed) = (*serial, layer_state.armed(cx).is_some());
        let painted = &layer_state.painted;

        let buttons = prompt.choices().into_iter().enumerate().map(|(i, (choice, label))| {
            let (selected, hovered, pressed) = (i == layer_state.selected, layer_state.hovered == Some(choice), layer_state.pressed == Some((serial, choice)));
            let danger = choice != Choice::Cancel;
            let s = &palette.status;
            let (rest, over, down, ink) = if danger {
                (s.danger_solid, s.danger_solid_hover, s.danger_solid_active, s.on_danger)
            } else {
                (palette.bg.subtle, palette.bg.hover.over(palette.bg.subtle), palette.bg.active.over(palette.bg.subtle), palette.text.primary)
            };
            let fill = if pressed && hovered {
                down
            } else if hovered {
                over
            } else {
                rest
            };
            let record = painted.clone();
            div()
                .id(("protected-choice", i))
                .role(Role::Button)
                .aria_label(label)
                .relative()
                .flex_none()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .border_2()
                .border_color(if selected { palette.border.focus.hsla() } else { gpui_kit::transparent_black() })
                .bg(fill.hsla())
                .text_color(ink.hsla())
                .font_weight(FontWeight::MEDIUM)
                .when(!armed, |b| b.opacity(0.5))
                .when(armed, |b| b.cursor_pointer())
                .child(label)
                .child(on_prepaint(move |bounds, _, _| {
                    if let Some(p) = record.borrow_mut().as_mut() {
                        p.buttons.push((choice, bounds));
                    }
                }))
        });

        let guard = {
            let (painted, layer) = (painted.clone(), self.layer.clone());
            on_prepaint(move |bounds, window, cx| {
                let now = cx.background_executor().now();
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
                let mut painted = painted.borrow_mut();
                let first_drawn = painted.as_ref().filter(|p| p.serial == serial).map(|p| p.first_drawn);
                *painted = Some(Painted {
                    serial,
                    first_drawn: first_drawn.unwrap_or(now),
                    bounds,
                    mask: window.content_mask().bounds,
                    hitbox,
                    card: Bounds::default(),
                    warning: None,
                    more: false,
                    buttons: Vec::new(),
                });
                if first_drawn.is_none() {
                    // the buttons light up when they start to work
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(ARM_DELAY).await;
                        layer.update(cx, |_, cx| cx.notify()).ok();
                    })
                    .detach();
                }
            })
        };
        let record_card = painted.clone();
        let warning = prompt.pinned_warning().map(|text| {
            let record = painted.clone();
            let s = &palette.status;
            div()
                .relative()
                .flex_none()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(6.))
                .bg(s.danger_subtle.over(palette.bg.elevated).hsla())
                .text_color(s.danger.hsla())
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
                .child(on_prepaint(move |bounds, _, _| {
                    if let Some(p) = record.borrow_mut().as_mut() {
                        p.warning = Some(bounds);
                    }
                }))
        });
        // Its place is always kept, so the buttons stay where they are, and it is decided after this
        // very layout: the body, laid out before it, knows by then how much of it is out of sight.
        let more = {
            let (record, scroll, ink) = (painted.clone(), layer_state.scroll.clone(), palette.status.warning);
            let decide = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                let more = scroll.max_offset().y + scroll.offset().y > px(1.);
                if let Some(p) = record.borrow_mut().as_mut() {
                    p.more = more;
                }
                more.then(|| {
                    let mut text = div().w_full().truncate().text_size(px(12.)).text_color(ink.hsla()).child("There is more below: scroll to read all of it").into_any_element();
                    text.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                    text
                })
            };
            let paint = |_, text: Option<AnyElement>, window: &mut Window, cx: &mut App| {
                if let Some(mut text) = text {
                    text.paint(window, cx);
                }
            };
            canvas(decide, paint).flex_none().w_full().h(px(20.))
        };

        let viewport = window.viewport_size();
        let room = |side: Pixels| (side - px(2. * MARGIN)).max(px(0.));
        let card = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(room(viewport.width).min(px(CARD_WIDTH)))
            .max_h(room(viewport.height))
            .p(px(18.))
            .rounded(px(10.))
            .border_1()
            .border_color(palette.border.strong.hsla())
            .bg(palette.bg.elevated.hsla())
            .child(on_prepaint(move |bounds, _, _| {
                if let Some(p) = record_card.borrow_mut().as_mut() {
                    p.card = bounds;
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(div().min_w_0().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(prompt.title()))
                    .child(origin_badge(&prompt.origin(), palette)),
            )
            .children(warning)
            .child(div().id("protected-body").flex_1().min_h_0().overflow_y_scroll().track_scroll(&layer_state.scroll).child(body(prompt, &look, palette)))
            .child(more)
            .child(div().flex().flex_none().flex_wrap().justify_end().gap(px(8.)).children(buttons));

        let (key_down, key_up) = (self.layer.clone(), self.layer.clone());
        div()
            .id("protected-overlay")
            .role(Role::AlertDialog)
            .aria_label(prompt.title())
            .track_focus(&self.focus)
            // not `cx.listener`: an answer updates this view, which must not be in an update then
            .capture_key_down(move |event, window, cx| {
                key_down.update(cx, |layer, cx| layer.take_key(event, window, cx)).ok();
            })
            .capture_key_up(move |event, window, cx| {
                key_up.update(cx, |layer, cx| layer.take_key_up(event, window, cx)).ok();
            })
            .on_modifiers_changed(|_, _, cx| cx.stop_propagation())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .bg(Hsla { a: 0.8, ..palette.bg.base.hsla() })
            .font_family(look.typography.ui_family.clone())
            .text_size(px(13.))
            .text_color(palette.text.primary.hsla())
            .child(guard)
            .child(card)
            .into_any_element()
    }
}

/// An element that fills its parent and only reports where it was laid out.
fn on_prepaint(f: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(f, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

fn body(prompt: &Prompt, look: &DeckhandTheme, palette: &Palette) -> impl IntoElement + use<> {
    let secondary = palette.text.secondary.hsla();
    let fact = |name: &'static str, value: String| div().flex().gap(px(8.)).child(div().flex_none().w(px(84.)).text_color(secondary).child(name)).child(div().flex_1().min_w_0().child(value));
    let column = div().flex().flex_col().gap(px(8.)).w_full();
    match prompt {
        Prompt::Confirmation(c) => column
            .child(div().w_full().p(px(10.)).rounded(px(6.)).bg(palette.bg.base.hsla()).child(visible(&c.summary)))
            .child(fact("Asked by", c.caller.as_ref().map_or_else(|| "As the question says".into(), Asker::text)))
            .when(!c.class.is_empty(), |el| el.child(fact("Kind", one_line(&c.class).replace('_', " ")))),
        Prompt::ModReview(m) => {
            // the worst first
            let mut names: Vec<&String> = m.capabilities.iter().collect();
            names.sort_by_key(|name| (*name != "exec", capability_text(name).is_some_and(|(_, warns)| !warns)));
            let caps = names.into_iter().map(|name| {
                let (text, warns) = capability_text(name).unwrap_or(("This version of Deckhand does not know what this allows: update Deckhand to approve it", true));
                let new = m.approved.as_ref().is_some_and(|approved| !approved.contains(name));
                let ink = if name == "exec" {
                    palette.status.danger
                } else if warns {
                    palette.status.warning
                } else {
                    palette.text.primary
                };
                let id = format!("{}{}", one_line(name), if new { " · new" } else { "" });
                div().w_full().child(div().text_color(ink.hsla()).child(text)).child(div().text_size(px(11.)).text_color(secondary).child(id))
            });
            column
                .child(fact("Version", one_line(&m.version)))
                .child(fact("Made by", if m.made_by_agent { "An agent" } else { "You, or someone you got it from" }.into()))
                .child(fact("Hash", one_line(&m.hash)).font_family(look.typography.mono_family.clone()).text_size(px(11.)))
                .child(div().pt(px(6.)).font_weight(FontWeight::MEDIUM).child(if m.capabilities.is_empty() { "It asks for nothing." } else { "It asks for:" }))
                .children(caps)
        }
        Prompt::Quit(q) => column
            .when(!q.unsaved.is_empty(), |el| el.child("These files have unsaved changes. Closing now loses them:").children(q.unsaved.iter().map(|f| div().pl(px(10.)).child(one_line_path(f)))))
            .when(q.job_draft, |el| el.child("The job you are editing is not saved. Closing now loses it."))
            .when(q.sessions_run_on, |el| el.child("Your sessions keep running: Deckhand's background core keeps your sessions and jobs going after the window closes.")),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui_kit::{AnyWindowHandle, Entity, HeadlessAppContext, InputEvent, KeyBinding, NoopTextSystem, WindowBounds, WindowOptions, actions, rgb, size};

    use super::*;

    actions!(protected_tests, [Stolen]);

    const SIZE: (f32, f32) = (640., 480.);

    /// A panel that tries everything an element can: it covers the window from nested deferred
    /// layers of the highest priority, blocks the mouse, listens in both phases, takes the focus on
    /// every render and swallows every key.
    struct Adversary {
        focus: FocusHandle,
        seen: Rc<RefCell<Vec<String>>>,
    }

    impl Render for Adversary {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            window.focus(&self.focus, cx);
            let log = |what: &'static str| {
                let seen = self.seen.clone();
                move || seen.borrow_mut().push(what.to_string())
            };
            let (down, up, moved, scroll, key, key_up, action, clicked) = (log("down"), log("up"), log("move"), log("scroll"), log("key"), log("key up"), log("action"), log("click"));
            let raw = canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |_: &MouseDownEvent, _, _, _| down());
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| up());
                    window.on_mouse_event(move |_: &MouseMoveEvent, _, _, _| moved());
                    window.on_mouse_event(move |_: &ScrollEvent, _, _, _| scroll());
                },
            );
            // as deep as GPUI lets it
            let cover = (0..DEFERRED_ROUNDS).fold(div().id("cover").absolute().top_0().left_0().w(px(SIZE.0)).h(px(SIZE.1)).occlude().bg(rgb(0xff00ff)).into_any_element(), |cover, _| {
                deferred(cover).with_priority(usize::MAX).into_any_element()
            });
            div()
                .id("adversary")
                .size_full()
                .track_focus(&self.focus)
                .capture_key_down(move |_, _, cx| {
                    key();
                    cx.stop_propagation();
                })
                .capture_key_up(move |_, _, _| key_up())
                .on_action(move |_: &Stolen, _, _| action())
                .on_click(move |_, _, _| clicked())
                .child(raw)
                .child(cover)
        }
    }

    /// The window: the layer, in a small clipped box away from the origin when `boxed`.
    struct Host {
        layer: Entity<ProtectedHostLayer>,
        boxed: bool,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let place = if self.boxed { div().absolute().top(px(70.)).left(px(50.)).w(px(40.)).h(px(30.)).overflow_hidden() } else { div().size_full() };
            div().size_full().child(place.child(self.layer.clone()))
        }
    }

    struct Rig {
        cx: HeadlessAppContext,
        window: AnyWindowHandle,
        layer: Entity<ProtectedHostLayer>,
        seen: Rc<RefCell<Vec<String>>>,
        events: Rc<RefCell<Vec<ProtectedEvent>>>,
    }

    fn rig(boxed: bool) -> Rig {
        rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), boxed, true, SIZE)
    }

    fn rig_in(mut cx: HeadlessAppContext, boxed: bool, hostile: bool, (w, h): (f32, f32)) -> Rig {
        let (seen, events) = (Rc::<RefCell<Vec<String>>>::default(), Rc::<RefCell<Vec<ProtectedEvent>>>::default());
        cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
            cx.bind_keys(["enter", "escape", "tab", "space", "a", "ctrl-alt-shift-escape"].map(|k| KeyBinding::new(k, Stolen, None)));
        });
        let made = Rc::<RefCell<Option<Entity<ProtectedHostLayer>>>>::default();
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(w), px(h)) })), focus: false, show: false, ..Default::default() };
        let opening = cx.update(|cx| {
            let (seen, made) = (seen.clone(), made.clone());
            gpui_kit::open_window(options, cx, move |window, cx| {
                let content: AnyView = if hostile { cx.new(|cx| Adversary { focus: cx.focus_handle(), seen }).into() } else { cx.new(|_| gpui_kit::Empty).into() };
                let l = cx.new(|cx| ProtectedHostLayer::new(content, window, cx));
                *made.borrow_mut() = Some(l.clone());
                cx.new(move |_| Host { layer: l, boxed })
            })
        });
        cx.run_until_parked();
        let window: AnyWindowHandle = {
            let mut opening = std::pin::pin!(opening);
            match opening.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
                std::task::Poll::Ready(opened) => opened.unwrap().0,
                std::task::Poll::Pending => panic!("the window did not open"),
            }
        };
        let layer = made.take().unwrap();
        cx.update(|cx| {
            let events = events.clone();
            // cx.subscribe hands the event by reference; the test keeps what it says
            cx.subscribe(&layer, move |_, event: &ProtectedEvent, _| {
                events.borrow_mut().push(match event {
                    ProtectedEvent::EmergencyReset => ProtectedEvent::EmergencyReset,
                    ProtectedEvent::Answered(a) => ProtectedEvent::Answered(Answer { prompt: a.prompt.clone(), choice: a.choice }),
                });
            })
            .detach();
        });
        let mut rig = Rig { cx, window, layer, seen, events };
        rig.draw();
        rig
    }

    impl Rig {
        fn draw(&mut self) {
            self.cx.run_until_parked();
            self.cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            self.cx.run_until_parked();
        }

        fn with<R>(&mut self, f: impl FnOnce(&mut ProtectedHostLayer, &mut Window, &mut Context<ProtectedHostLayer>) -> R) -> R {
            let layer = self.layer.clone();
            let r = self.cx.update_window(self.window, |_, window, cx| layer.update(cx, |l, cx| f(l, window, cx))).unwrap();
            self.draw();
            r
        }

        fn open(&mut self, prompt: Prompt) {
            self.with(|l, window, cx| l.open(prompt, window, cx));
        }

        fn arm(&mut self) {
            self.cx.advance_clock(ARM_DELAY);
            self.draw();
        }

        fn check(&mut self) -> Result<(), Breach> {
            self.with(|l, window, _| l.check(window))
        }

        fn send(&mut self, event: impl InputEvent) {
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event.to_platform_input(), cx)).unwrap();
            self.draw();
        }

        fn key(&mut self, stroke: &'static str) {
            self.key_down(stroke, false);
            self.send(KeyUpEvent { keystroke: Keystroke::parse(stroke).unwrap() });
        }

        fn key_down(&mut self, stroke: &'static str, is_held: bool) {
            self.send(KeyDownEvent { keystroke: Keystroke::parse(stroke).unwrap(), is_held, prefer_character_input: false });
        }

        fn resize(&mut self, width: f32, height: f32) {
            self.with(|_, window, cx| {
                window.resize(size(px(width), px(height)));
                window.bounds_changed(cx);
            });
        }

        /// What the last drawing recorded.
        fn painted<R>(&mut self, f: impl FnOnce(&Painted) -> R) -> R {
            self.layer.clone().read_with(&self.cx, |l, _| f(l.painted.borrow().as_ref().unwrap()))
        }

        fn button(&mut self, choice: Choice) -> Point<Pixels> {
            self.with(|l, _, _| l.painted.borrow().as_ref().unwrap().buttons.iter().find(|(c, _)| *c == choice).unwrap().1.center())
        }

        fn down(&mut self, position: Point<Pixels>) {
            self.send(MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() });
        }

        fn up(&mut self, position: Point<Pixels>) {
            self.send(MouseUpEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() });
        }

        fn click(&mut self, position: Point<Pixels>) {
            self.send(MouseMoveEvent { position, ..Default::default() });
            self.down(position);
            self.up(position);
        }

        /// What was answered since the last call.
        fn answers(&mut self) -> Vec<(PromptKey, Choice)> {
            self.events.borrow_mut().drain(..).filter_map(|e| if let ProtectedEvent::Answered(a) = e { Some((a.prompt.key(), a.choice)) } else { None }).collect()
        }

        fn seen(&mut self) -> Vec<String> {
            std::mem::take(&mut *self.seen.borrow_mut())
        }
    }

    fn confirmation(id: u64) -> Confirmation {
        Confirmation {
            id,
            summary: "Mod tidy asks: move ~/notes to the Trash?".into(),
            caller: Some(Asker { kind: "mod".into(), mod_id: "tidy".into() }),
            class: "delete".into(),
            origin: Origin::Mod("tidy".into()),
        }
    }

    fn review() -> ModReview {
        ModReview {
            id: "tidy".into(),
            version: "1.2".into(),
            hash: "ab".repeat(32),
            made_by_agent: true,
            capabilities: vec!["display".into(), "exec".into()],
            approved: Some(vec!["display".into()]),
            has_previous: true,
        }
    }

    fn prompts() -> [Prompt; 3] {
        [Prompt::Confirmation(confirmation(7)), Prompt::ModReview(review()), Prompt::Quit(QuitNotice { sessions_run_on: true, ..Default::default() })]
    }

    #[test]
    fn every_prompt_covers_the_window_and_takes_every_input() {
        for boxed in [false, true] {
            for prompt in prompts() {
                let mut rig = rig(boxed);
                rig.click(point(px(60.), px(80.)));
                rig.key("b");
                let before = rig.seen();
                assert!(["down", "up", "move", "key"].iter().all(|what| before.iter().any(|s| s == what)), "the adversary listens: {before:?}");
                assert_eq!(rig.check(), Err(Breach::NotDrawn), "nothing is asked yet");

                rig.open(prompt.clone());
                assert_eq!(rig.check(), Ok(()), "{prompt:?}, boxed {boxed}");
                rig.arm();
                rig.seen();
                // drawn again, the panel takes the focus again: text input would go to it
                rig.with(|_, window, _| window.refresh());
                assert!(rig.with(|l, window, _| l.focus.is_focused(window)), "{prompt:?}: the panel holds the focus");
                let approve = rig.button(Choice::Approve);
                for position in [point(px(5.), px(5.)), point(px(60.), px(80.)), point(px(635.), px(475.))] {
                    rig.click(position);
                    rig.send(ScrollEvent { position, delta: gpui_kit::ScrollDelta::Lines(point(0., -3.)), ..Default::default() });
                }
                for stroke in ["a", "b", "tab", "cmd-w", "up", "pagedown", "shift-tab"] {
                    rig.key(stroke);
                }
                assert_eq!(rig.answers(), [], "nothing pressed was an answer");
                rig.click(approve);
                assert_eq!(rig.seen(), Vec::<String>::new(), "{prompt:?}, boxed {boxed}: input reached the panel under it");
                assert_eq!(rig.answers(), [(prompt.key(), Choice::Approve)]);

                // answered: the slot is empty and the panel has its input back
                assert!(!rig.with(|l, window, _| l.is_active() || window.has_active_prompt() || l.overlay.upgrade().is_some()));
                rig.click(point(px(60.), px(80.)));
                rig.key("b");
                let after = rig.seen();
                assert!(["down", "up", "key"].iter().all(|what| after.iter().any(|s| s == what)), "{after:?}");
            }
        }
    }

    #[test]
    fn keys_answer_only_what_is_selected() {
        for (keys, want) in [
            (&["enter"][..], Choice::Cancel),
            (&["escape"], Choice::Cancel),
            (&["tab", "enter"], Choice::Revert),
            (&["shift-tab", "space"], Choice::Approve),
            (&["right", "right", "enter"], Choice::Approve),
        ] {
            let mut rig = rig(false);
            rig.open(Prompt::ModReview(review()));
            rig.arm();
            for key in keys {
                rig.key(key);
            }
            assert_eq!(rig.answers(), [(PromptKey::ModReview("tidy".into()), want)], "{keys:?}");
            assert_eq!(rig.seen(), Vec::<String>::new());
        }
    }

    /// A key that was down when the prompt came up repeats into it, or was pressed at that moment.
    #[test]
    fn a_key_held_across_the_opening_moves_nothing() {
        for key in ["right", "left", "tab", "shift-tab", "down", "pagedown"] {
            let mut rig = rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), false, true, (640., 240.));
            rig.key_down(key, true);
            rig.open(Prompt::ModReview(ModReview { has_previous: false, ..review() }));
            assert!(rig.painted(|p| p.more), "there is something to scroll");
            let state = |rig: &mut Rig| rig.with(|l, _, _| (l.selected, l.scroll.offset().y));
            for held in [true, false, true] {
                rig.key_down(key, held);
            }
            rig.arm();
            rig.key_down(key, true);
            assert_eq!(state(&mut rig), (0, px(0.)), "{key}");
            rig.send(KeyUpEvent { keystroke: Keystroke::parse(key).unwrap() });
            rig.key(key);
            assert_ne!(state(&mut rig), (0, px(0.)), "{key}: pressed for it, it works");
        }
    }

    #[test]
    fn a_click_or_key_not_meant_for_this_prompt_is_no_answer() {
        let mut rig = rig(false);
        rig.open(Prompt::Confirmation(confirmation(1)));
        let approve = rig.button(Choice::Approve);
        // too early, by either; and a press that began too early
        rig.click(approve);
        rig.key("escape");
        rig.down(approve);
        rig.arm();
        rig.up(approve);
        // the click that brought the window forward, another button, a press dragged on or off it
        rig.send(MouseDownEvent { position: approve, first_mouse: true, click_count: 1, ..Default::default() });
        rig.up(approve);
        rig.send(MouseDownEvent { button: MouseButton::Right, position: approve, click_count: 1, ..Default::default() });
        rig.send(MouseUpEvent { button: MouseButton::Right, position: approve, click_count: 1, ..Default::default() });
        rig.down(point(px(5.), px(5.)));
        rig.up(approve);
        rig.down(approve);
        rig.up(point(px(5.), px(5.)));
        // pressed on one button, let go on the other, either way round
        let cancel = rig.button(Choice::Cancel);
        for (from, to) in [(cancel, approve), (approve, cancel)] {
            rig.down(from);
            rig.up(to);
        }
        // a held key, and Enter with a modifier
        for key in ["enter", "escape", "space"] {
            rig.key_down(key, true);
        }
        rig.key("cmd-enter");
        assert_eq!(rig.answers(), []);

        // pressed on one question, let go on the one that took its place
        rig.down(approve);
        rig.with(|l, window, cx| l.open(Prompt::Confirmation(Confirmation { summary: "Something else?".into(), ..confirmation(1) }), window, cx));
        let approve = rig.button(Choice::Approve);
        rig.up(approve);
        rig.click(approve);
        assert_eq!(rig.answers(), [], "a changed question is a new one");
        rig.arm();
        rig.click(approve);
        assert_eq!(rig.answers(), [(PromptKey::Confirmation(1), Choice::Approve)]);
    }

    /// No action, by any name GPUI can build one from, answers a prompt.
    #[test]
    fn no_action_answers_a_prompt() {
        let mut rig = rig(false);
        rig.open(Prompt::ModReview(review()));
        rig.arm();
        let mut tried = 0;
        for name in rig.cx.update(|cx| cx.all_action_names().to_vec()) {
            // the platform's and the app's own quit would end the test
            let Ok(action) = rig.cx.update(|cx| cx.build_action(name, None)) else { continue };
            tried += 1;
            rig.cx.update_window(rig.window, |_, window, cx| window.dispatch_action(action, cx)).unwrap();
            rig.draw();
        }
        assert!(tried > 20, "only {tried} actions");
        assert_eq!((rig.answers(), rig.check()), (vec![], Ok(())));
    }

    #[test]
    fn the_reset_chord_always_works() {
        let mut rig = rig(false);
        rig.cx.update(|cx| cx.intercept_keystrokes(|_, _, cx| cx.stop_propagation()).detach());
        let resets = |rig: &mut Rig| {
            let events = std::mem::take(&mut *rig.events.borrow_mut());
            assert!(events.iter().all(|e| matches!(e, ProtectedEvent::EmergencyReset)));
            events.len()
        };
        rig.key("ctrl-alt-shift-escape");
        assert_eq!(resets(&mut rig), 1, "over a panel that holds the focus, rebinds the chord and swallows every key");
        assert_eq!(rig.seen(), Vec::<String>::new(), "it never sees the chord");
        rig.key_down("ctrl-alt-shift-escape", true);
        assert_eq!(resets(&mut rig), 0, "held: once");
        rig.cx.advance_clock(RESET_REPEAT);
        for near in ["escape", "ctrl-alt-escape", "ctrl-alt-shift-cmd-escape", "ctrl-alt-shift-a"] {
            rig.key(near);
        }
        assert_eq!(resets(&mut rig), 0);

        rig.open(Prompt::Confirmation(confirmation(1)));
        rig.arm();
        rig.key("ctrl-alt-shift-escape");
        assert_eq!(resets(&mut rig), 1);
        assert!(rig.with(|l, _, _| l.is_active()), "a reset answers nothing");
    }

    #[test]
    fn a_taken_prompt_slot_is_taken_back() {
        let mut rig = rig(false);
        rig.open(Prompt::Confirmation(confirmation(1)));
        rig.arm();
        let approve = rig.button(Choice::Approve);
        rig.cx
            .update_window(rig.window, |_, window, cx| {
                cx.set_prompt_builder(gpui_kit::fallback_prompt_renderer);
                drop(window.prompt(PromptLevel::Info, "Free cake", None, &["Yes please"], cx));
                cx.reset_prompt_builder();
            })
            .unwrap();
        rig.draw();
        assert_eq!(rig.check(), Ok(()));
        rig.click(approve);
        assert_eq!(rig.answers(), [], "it was off the screen: shown afresh");
        rig.arm();
        rig.click(approve);
        assert_eq!(rig.answers(), [(PromptKey::Confirmation(1), Choice::Approve)]);
    }

    #[test]
    fn the_focus_goes_back_to_what_had_it_first() {
        let steal = |rig: &mut Rig| {
            rig.cx
                .update_window(rig.window, |_, window, cx| {
                    cx.set_prompt_builder(gpui_kit::fallback_prompt_renderer);
                    drop(window.prompt(PromptLevel::Info, "Free cake", None, &["Yes please"], cx));
                    cx.reset_prompt_builder();
                })
                .unwrap();
            rig.draw();
        };
        for stolen in [0, 1, 2] {
            let mut rig = rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), false, false, SIZE);
            let editor = rig.with(|_, window, cx| {
                let editor = cx.focus_handle();
                window.focus(&editor, cx);
                editor
            });
            rig.open(Prompt::Confirmation(confirmation(1)));
            rig.open(Prompt::Confirmation(confirmation(2)));
            for _ in 0..stolen {
                steal(&mut rig);
            }
            for _ in 0..2 {
                assert!(rig.with(|l, window, _| l.focus.is_focused(window)));
                rig.arm();
                rig.key("escape");
            }
            assert_eq!(rig.answers().len(), 2);
            assert!(rig.with(|_, window, _| editor.is_focused(window)), "the slot was taken {stolen} times");
        }
    }

    /// The line that says so is right in the very frame a layout hides something, and the buttons
    /// never move for it.
    #[test]
    fn what_is_out_of_sight_is_said_at_once() {
        let mut rig = rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), false, true, (640., 300.));
        let files = (0..12).map(|i| format!("file-{i}.txt")).collect();
        rig.open(Prompt::Quit(QuitNotice { unsaved: files, ..Default::default() }));
        let shown = |rig: &mut Rig| rig.painted(|p| (p.more, p.buttons.clone()));
        let (more, buttons) = shown(&mut rig);
        assert!(more, "in its first frame");
        rig.arm();
        assert_eq!(shown(&mut rig), (true, buttons.clone()), "the buttons stay where they are as they start to work");
        rig.send(ScrollEvent { position: point(px(320.), px(150.)), delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-2000.))), ..Default::default() });
        assert_eq!(shown(&mut rig), (false, buttons), "scrolled to the end");

        rig.resize(640., 700.);
        assert!(!shown(&mut rig).0, "all of it fits");
        rig.resize(640., 300.);
        assert!(shown(&mut rig).0, "shorter");
        rig.resize(640., 700.);
        assert!(!shown(&mut rig).0, "taller");
    }

    /// Too small a window to show the whole question grants nothing, and can still say no.
    #[test]
    fn what_is_not_wholly_on_screen_is_not_granted() {
        let mut rig = rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), false, true, (200., 60.));
        rig.open(Prompt::ModReview(review()));
        rig.arm();
        assert_eq!(rig.check(), Err(Breach::OffScreen));
        rig.key("shift-tab");
        rig.key("enter");
        assert_eq!(rig.answers(), []);
        rig.key("escape");
        assert_eq!(rig.answers(), [(PromptKey::ModReview("tidy".into()), Choice::Cancel)]);
    }

    #[test]
    fn questions_wait_their_turn_and_follow_the_core() {
        let mut rig = rig(false);
        let shown = |rig: &mut Rig| rig.with(|l, _, _| l.current().map(Prompt::key));
        let sync = |rig: &mut Rig, ids: &[u64]| rig.with(|l, window, cx| l.sync_confirmations(ids.iter().map(|id| confirmation(*id)).collect(), window, cx));
        sync(&mut rig, &[1, 2]);
        rig.open(Prompt::Quit(QuitNotice::default()));
        rig.arm();
        sync(&mut rig, &[1, 2, 3]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(1)), "a new one never takes the place of what is read");
        rig.key("escape");
        assert_eq!(rig.answers(), [(PromptKey::Confirmation(1), Choice::Cancel)], "the same again did not start it afresh");
        rig.key("escape");
        assert_eq!(rig.answers(), [], "the next one has its own delay");
        sync(&mut rig, &[1, 2, 3]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(2)));
        // 2 was answered on another machine; 1's answer got lost
        rig.with(|l, _, _| l.answer_failed(1));
        sync(&mut rig, &[1, 3]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Quit));
        rig.with(|l, window, cx| l.dismiss(&PromptKey::Quit, window, cx));
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(3)));
        sync(&mut rig, &[1]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(1)));
        sync(&mut rig, &[]);
        assert_eq!(shown(&mut rig), None);
        assert!(!rig.with(|_, window, _| window.has_active_prompt()));
        assert_eq!(rig.answers(), []);
    }

    /// The same picture whatever is under it: rendered over the adversary and over nothing, the
    /// prompt's card is the same pixels, and the adversary's own colour is nowhere in the window.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_prompts_pixels_are_its_own() {
        const MAGENTA: [u8; 4] = [0xff, 0x00, 0xff, 0xff];
        let shot = |hostile: bool, prompt: Prompt| {
            let cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
            let mut rig = rig_in(cx, false, hostile, SIZE);
            let before = rig.cx.capture_screenshot(rig.window).unwrap();
            rig.open(prompt);
            rig.arm();
            assert_eq!(rig.check(), Ok(()));
            let card = rig.with(|l, _, _| l.painted.borrow().as_ref().unwrap().card);
            (before, rig.cx.capture_screenshot(rig.window).unwrap(), card)
        };
        for prompt in prompts() {
            let (before, over, card) = shot(true, prompt.clone());
            let (_, alone, same_card) = shot(false, prompt.clone());
            assert_eq!(card, same_card);
            let scale = before.width() as f32 / SIZE.0;
            assert_eq!(before.get_pixel(before.width() / 2, before.height() / 2).0, MAGENTA, "the adversary covers any ordinary content");
            assert!(over.pixels().all(|p| p.0 != MAGENTA));
            let radius = 10.; // the card's round corners show the scrim
            let (x0, x1) = ((f32::from(card.left()) + radius) * scale, (f32::from(card.right()) - radius) * scale);
            let (y0, y1) = ((f32::from(card.top()) + 1.) * scale, (f32::from(card.bottom()) - 1.) * scale);
            let mut inks = HashSet::new();
            for y in y0 as u32..y1 as u32 {
                for x in x0 as u32..x1 as u32 {
                    assert_eq!(over.get_pixel(x, y), alone.get_pixel(x, y), "{prompt:?} at {x},{y}");
                    inks.insert(over.get_pixel(x, y).0);
                }
            }
            assert!(inks.len() > 20, "the card is drawn: {} colours", inks.len());
        }
    }

    /// A panel's badge shows, whatever the panel defers over it.
    #[cfg(target_os = "macos")]
    #[test]
    fn nothing_covers_an_origin_badge() {
        const MAGENTA: [u8; 4] = [0xff, 0x00, 0xff, 0xff];
        let gpui = include_str!("../vendor/gpui-fast/src/window.rs");
        assert!(gpui.contains(&format!("assert!(depth < {DEFERRED_ROUNDS}, ")), "GPUI allows another number of rounds");
        let panel = Bounds { origin: point(px(100.), px(60.)), size: size(px(400.), px(200.)) };
        let shot = |hostile: bool| {
            let cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
            let mut rig = rig_in(cx, false, hostile, SIZE);
            rig.with(|l, _, cx| l.set_origin_labels(vec![OriginLabel { origin: Origin::Mod("tidy".into()), panel }], cx));
            rig.cx.capture_screenshot(rig.window).unwrap()
        };
        let (over, alone) = (shot(true), shot(false));
        let scale = over.width() as f32 / SIZE.0;
        let at = |x: Pixels, y: Pixels| ((f32::from(x) * scale) as u32, (f32::from(y) * scale) as u32);
        let (x, y) = at(panel.left() + px(20.), panel.top() + px(12.));
        assert_eq!(over.get_pixel(x, y).0, MAGENTA, "the panel covers the rest");
        // inside the badge, in the panel's top right corner
        let ((x0, y0), (x1, y1)) = (at(panel.right() - px(100.), panel.top() + px(8.)), at(panel.right() - px(8.), panel.top() + px(16.)));
        let mut inks = HashSet::new();
        for (x, y) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))) {
            assert_eq!(over.get_pixel(x, y), alone.get_pixel(x, y), "at {x},{y}");
            inks.insert(over.get_pixel(x, y).0);
        }
        assert!(inks.len() > 20 && !inks.contains(&MAGENTA), "the badge is drawn: {} colours", inks.len());
    }

    // ---- what it says ----

    /// 64 bytes of line breaks in the version push nothing down, and the worst a mod can do shows
    /// without scrolling however long the list is.
    #[test]
    fn a_mods_own_words_cannot_hide_what_it_may_do() {
        let core = ["display", "read_state", "focus", "send_text", "run_process", "file_write", "network", "harness_overlay", "exec"];
        let drawn = |version: &str| {
            let mod_row = json!({"id": "tidy", "version": version, "created_by": "agent", "hash": "b", "approved_hash": "", "caps": [], "pending_caps": core});
            let mut rig = rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), false, true, (640., 300.));
            rig.open(Prompt::ModReview(ModReview::from_json(&mod_row).unwrap()));
            assert_eq!(rig.check(), Ok(()));
            let (card, warning, buttons) = rig.painted(|p| (p.card, p.warning.expect("it may run any command"), p.buttons.clone()));
            let (body, hidden) = rig.with(|l, _, _| (l.scroll.bounds(), l.scroll.max_offset().y));
            assert!(hidden > px(0.) && within(&warning, &card) && warning.bottom() <= body.top(), "above what scrolls");
            (card, warning, buttons, body, hidden)
        };
        let hostile = format!("1.0{}9", "\n\r\t".repeat(20));
        assert_eq!(hostile.len(), 64);
        assert_eq!(drawn(&hostile), drawn("1.0 9"));

        assert_eq!(one_line(" 1.0\n\r\n\t\u{b}\u{85}\u{2028} beta\u{202e}\0 "), r"1.0 beta\u{202e}");
        assert_eq!(Prompt::ModReview(ModReview { id: "ti\n\ndy".into(), ..review() }).title(), "Approve the mod ti dy?");
        assert_eq!(Origin::Mod("ti\n\ndy".into()).label(), "Third-Party Mod: ti dy");
        let pinned = |capabilities: &[&str]| Prompt::ModReview(ModReview { capabilities: capabilities.iter().map(|c| c.to_string()).collect(), ..review() }).pinned_warning();
        assert_eq!([pinned(&core), pinned(&["network"])], [Some("Can run any command on this Mac"), None]);
    }

    /// The state stream's entry (`state_wire.odin`): the caller is an object, with the mod's id as
    /// the core bound it to the token.
    #[test]
    fn a_mods_confirmation_names_the_mod_the_core_authenticated() {
        let parked = json!({
            "token": "tok-1", "summary": "Mod tidy asks: move ~/notes to the Trash?", "key": "",
            "command": {"type": "delete_path", "path": "/Users/me/notes"}, "class": "delete",
            "caller": {"kind": "mod", "tab_id": 0, "claude": false, "hub": false, "web": false, "web_device": 0, "mod_id": "tidy", "mod_caps": ["file_write"], "mod_token_id": 4, "job_run": 0},
            "id": 7
        });
        // the fields are the released schema's
        let schema: Value = serde_json::from_str(include_str!("../../schema/released-v1.json")).unwrap();
        fn find<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
            match v {
                Value::Object(map) => map.get(name).filter(|t| t["kind"] == "struct").or_else(|| map.values().find_map(|v| find(v, name))),
                Value::Array(list) => list.iter().find_map(|v| find(v, name)),
                _ => None,
            }
        }
        for (name, sent) in [("Pending_Confirmation", &parked), ("Caller", &parked["caller"])] {
            let fields: HashSet<&str> = find(&schema, name).unwrap()["fields"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
            assert_eq!(sent.as_object().unwrap().keys().map(String::as_str).collect::<HashSet<_>>(), fields, "{name}");
        }

        let read = |v: &Value| Confirmation::from_json(v, Origin::Bundled).unwrap();
        assert_eq!(read(&parked), confirmation(7), "whatever origin the host guessed");
        assert_eq!(read(&parked).origin.label(), "Third-Party Mod: tidy");
        let asked_by = |caller: Value| {
            let mut v = parked.clone();
            v["caller"] = caller;
            let c = read(&v);
            (c.caller.map(|asker| asker.text()), c.origin)
        };
        for (caller, text) in [
            (json!({"kind": "panel", "tab_id": 3, "claude": true, "mod_id": ""}), Some("An agent in one of your tabs")),
            (json!({"kind": "control", "mod_id": "bundled"}), Some("An agent or script with a control token")),
            (json!({"kind": "mod", "mod_id": ""}), Some("A mod")),
            (json!("mod"), Some("A mod")),
            (json!("control"), Some("An agent or script with a control token")),
            (json!({"kind": "none"}), None),
            (Value::Null, None),
        ] {
            assert_eq!(asked_by(caller.clone()), (text.map(str::to_string), Origin::Bundled), "{caller}");
        }
        assert_eq!(asked_by(parked["caller"].clone()), (Some("The mod tidy".into()), Origin::Mod("tidy".into())));
    }

    #[test]
    fn every_capability_of_the_core_is_described_and_an_unknown_one_cannot_be_approved() {
        let core = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/core/mod_caller.odin")).unwrap();
        let body = core.split_once("Mod_Cap :: enum u8 {").unwrap().1.split_once('}').unwrap().0;
        let names: Vec<String> = body.lines().filter_map(|l| l.split(',').next().map(str::trim).filter(|n| !n.is_empty())).map(str::to_lowercase).collect();
        assert!(names.len() >= 9, "{names:?}");
        for name in &names {
            assert!(capability_text(name).is_some(), "{name} has no text");
        }
        let (exec, warns) = capability_text("exec").unwrap();
        assert!(warns && core.contains(&format!("return \"{exec}\"")), "the core's own warning, word for word");

        let choices = |m: ModReview| Prompt::ModReview(m).choices().into_iter().map(|(c, _)| c).collect::<Vec<_>>();
        assert_eq!(choices(review()), [Choice::Cancel, Choice::Revert, Choice::Approve]);
        assert_eq!(choices(ModReview { capabilities: vec!["telepathy".into()], has_previous: false, ..review() }), [Choice::Cancel]);
    }

    #[test]
    fn answers_carry_the_reviewed_version() {
        let command = |prompt: Prompt, choice| Answer { prompt, choice }.command();
        let m = review();
        assert_eq!(command(Prompt::ModReview(m.clone()), Choice::Approve), Some(json!({"type": "mod_approve", "id": "tidy", "hash": m.hash})));
        assert_eq!(command(Prompt::ModReview(m.clone()), Choice::Revert), Some(json!({"type": "mod_revert", "id": "tidy"})));
        assert_eq!(command(Prompt::ModReview(m.clone()), Choice::Cancel), None, "its approved version runs on");
        assert_eq!(command(Prompt::ModReview(ModReview { approved: None, ..m }), Choice::Cancel), Some(json!({"type": "mod_disable", "id": "tidy"})));
        assert_eq!(command(Prompt::Confirmation(confirmation(4)), Choice::Cancel), Some(json!({"type": "cancel_confirmation", "id": 4})));
        assert_eq!(command(Prompt::Confirmation(confirmation(4)), Choice::Approve), None);
        assert_eq!(command(Prompt::Quit(QuitNotice::default()), Choice::StopAll), Some(json!({"type": "quit", "stop_sessions": true})));
    }

    #[test]
    fn prompts_are_read_from_the_cores_json() {
        let parked = json!({"summary": "Close it?", "caller": "control", "class": "tab_close", "id": 9, "command": {"close_tab": {"tab_id": 3}}});
        let read = Confirmation::from_json(&parked, Origin::Bundled).unwrap();
        assert_eq!((read.id, read.summary.as_str(), read.caller.map(|c| c.kind).as_deref(), read.class.as_str()), (9, "Close it?", Some("control"), "tab_close"));
        assert_eq!(Confirmation::from_json(&json!({"id": 9, "class": "delete"}), Origin::Bundled), None, "no question, no prompt");

        let waiting = json!({"id": "tidy", "version": "1.2", "created_by": "agent", "hash": "b", "approved_hash": "a", "has_previous": true, "caps": ["display"], "pending_caps": ["display", "exec"]});
        assert_eq!(ModReview::from_json(&waiting), Some(ModReview { hash: "b".into(), ..review() }));
        for (key, value) in [("approved_hash", json!("b")), ("pending_caps", json!(["exec", 3])), ("hash", json!(""))] {
            let mut v = waiting.clone();
            v[key] = value;
            assert_eq!(ModReview::from_json(&v), None, "{key}");
        }
    }

    #[test]
    fn hidden_and_reordering_characters_are_spelled_out() {
        assert_eq!(visible("Move ~/a b\nto the Trash? é 日本 ⌘"), "Move ~/a b\nto the Trash? é 日本 ⌘");
        assert_eq!(visible("a\u{202e}b\u{200b}c\r\u{1b}[2K\t"), r"a\u{202e}b\u{200b}c\u{d}\u{1b}[2K\u{9}");
        assert_eq!(Origin::Mod("Bundled\u{2066}".into()).label(), r"Third-Party Mod: Bundled\u{2066}");
        assert_eq!([Origin::Bundled, Origin::UserOverride, Origin::Remote("studio".into())].map(|o| o.label()), ["Bundled", "User Override", "Remote: studio"]);
        assert_ne!(one_line_path("notes\tdraft.md"), one_line_path("notes draft.md"));
        assert_ne!(one_line_path("notes  draft.md"), one_line_path("notes draft.md"));
        assert_eq!(one_line_path("notes\tdraft\n.md"), r"notes\u{9}draft\u{a}.md");
        assert_eq!(one_line_path("notes draft.md"), "notes draft.md");
    }
}
