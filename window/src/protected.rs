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
//! What a mod asks the user to type or to pick ([`ModPrompt`]) is one of these prompts too: the text goes
//! to the mod only when the user sends it, and no panel sees a key of it.
//!
//! Inspect UI ([`crate::inspect`]) is drawn over the content too, under the badges and the prompt.
//!
//! The provenance badges ([`ProtectedHostLayer::set_origin_labels`]) are drawn after every deferred
//! layer of the content too, under the prompt.
//!
//! Its colours are a shipped theme's, never the active one, which a user file or a mod may have made
//! unreadable. `ctrl-alt-shift-escape` ([`ProtectedEvent::EmergencyReset`]) is read before any keymap,
//! prompt up or not.

use std::{
    cell::RefCell,
    collections::VecDeque,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_kit::theme::{ActiveTheme, DEFAULT_THEME, DeckhandTheme, Palette, ThemeAppearance, ThemeRegistry};
use deckhand_protocol::{
    authority::AcceptToken,
    caller::Caller,
    command::{
        Command,
        automation::{PluginApprove, PluginDisable, PluginPromptReply, PluginRevert, PromptKind},
        desk::{ConfirmAccept, ConfirmCancel, Quit},
    },
    id::AskId,
    plugin::PluginCapability as Cap,
    text::{PROMPT_BYTES_MAX, PromptLine},
    version::OrNew,
    which::{OnePlugin, OrAll},
};
use deckhand_shown::questions::{Question, Review as ModReview, Ticket};
use gpui_kit::{
    AnyElement, AnyView, App, BackGestureEvent, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FileDropEvent, FocusHandle, Focusable, FontWeight, Hitbox,
    HitboxBehavior, Hsla, KeyDownEvent, KeyUpEvent, Keystroke, LongPressEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseEvent, MouseExitEvent, MouseMoveEvent,
    MousePressureEvent, MouseUpEvent, PinchEvent, Pixels, Point, PromptLevel, PromptResponse, Role, ScrollEvent, ScrollHandle, Subscription, TouchDragEvent, UTF16Selection, WeakEntity, Window,
    canvas, deferred, div, point, prelude::*, px,
};
use serde_json::Value;

use crate::inspect::InspectUi;

/// How long a prompt shows before it can be answered: a click or key already on its way when it
/// appeared, or aimed at the prompt it replaced, is not an answer to it.
pub const ARM_DELAY: Duration = Duration::from_millis(500);
/// A held reset chord is one reset.
const RESET_REPEAT: Duration = Duration::from_secs(1);
/// GPUI draws deferred layers in rounds, each one's nested layers in the next, and allows this many
/// (it panics past them). What is last in the last round is over everything the content can draw.
pub const DEFERRED_ROUNDS: usize = 10;
const CARD_WIDTH: f32 = 540.;
const MARGIN: f32 = 16.;
/// A mod's question and its placeholder, in characters.
const MOD_PROMPT_TEXT_MAX: usize = 240;
const ITEM_HEIGHT: f32 = 28.;
const LIST_HEIGHT: f32 = 10. * ITEM_HEIGHT;

// ---- what is asked ----

/// Where something comes from, as the host knows it. Never built from what a script says of itself.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Origin {
    Bundled,
    UserOverride,
    /// A mod, by its id.
    Mod(String),
    /// Another machine, by its host name.
    Remote(String),
    Caller(String),
}

impl Origin {
    pub fn label(&self) -> String {
        match self {
            Self::Bundled => "Bundled".into(),
            Self::Caller(who) => one_line(who),
            Self::UserOverride => "User Override".into(),
            Self::Mod(id) => format!("Third-Party Mod: {}", one_line(id)),
            Self::Remote(host) => format!("Remote: {}", one_line(host)),
        }
    }
}

/// A question as the core authenticated it, with this window's own attribution where it applies.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Confirmation {
    ticket: Ticket,
    id: AskId,
    summary: String,
    caller: String,
    class: String,
    origin: Origin,
    token: Option<AcceptToken>,
    may_cancel: bool,
}

/// A plugin can ask for text, a choice, or a yes without any text input.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ModPrompt {
    ticket: Ticket,
    request_id: AskId,
    pub mod_id: String,
    pub prompt: String,
    pub wants: Wants,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Wants {
    Confirm,
    Text { placeholder: String },
    OneOf(Vec<String>),
}

impl Wants {
    /// The items to pick from, by their index, that every word of `filter` is in.
    fn matching(&self, filter: &str) -> Vec<usize> {
        let Wants::OneOf(items) = self else { return Vec::new() };
        let filter = filter.to_lowercase();
        let has = |item: &String| filter.split_whitespace().all(|word| item.to_lowercase().contains(word));
        items.iter().enumerate().filter(|(_, item)| has(item)).map(|(i, _)| i).collect()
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
    /// The command that waits for the answer, which ends the core too. None: only the window closes.
    pub then: Option<Value>,
}

/// What Deckhand asks about its own background core, or the session holder.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CoreQuestion {
    /// The core stopped this often in a row, and the one from before the last update is there.
    KeepsStopping { crashes: i64 },
    /// The user wants that one back, though this one runs, with this many programs that end with it.
    GoBack { ends: usize },
    /// A session holder from another build runs, with this many sessions.
    OtherHolder { pid: i64, sessions: i64 },
}

impl CoreQuestion {
    /// What there is to know before the answer: always what ends.
    fn said(&self) -> Vec<String> {
        const UNTIL: &str = "That core is used until you install another version.";
        let ends = |n: usize| match n {
            0 => "Any terminal or agent that the session holder does not keep ends.".into(),
            1 => "1 terminal or agent is not kept by the session holder: it ends.".into(),
            n => format!("{n} terminals and agents are not kept by the session holder: they end."),
        };
        match self {
            Self::KeepsStopping { crashes } => {
                let often = if *crashes > 0 { format!(" ({} in a row)", count(*crashes, "time")) } else { String::new() };
                vec![format!("Deckhand's background core keeps stopping{often}. The one from before the last update can take over what the session holder keeps."), ends(0), UNTIL.into()]
            }
            Self::GoBack { ends: n } => {
                // (the core takes new ones while it waits for its jobs, and nobody can count those before)
                vec![
                    "What the session holder keeps goes to the core from before the last update.".into(),
                    format!("{} So does any other that you start before it switches.", ends(*n)),
                    format!("Running jobs get two minutes to end, then they stop. {UNTIL}"),
                ]
            }
            Self::OtherHolder { sessions, .. } => vec![
                format!("A session holder from another build of Deckhand is running, with {}. Stopping it ends them.", count(*sessions, "session")),
                "If you keep it, they run on there. Deckhand then runs without a session holder: tabs you open now stop when Deckhand quits.".into(),
            ],
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct LookPicker {
    pub current: Option<deckhand_protocol::settings::UiLook>,
    pub recovery: bool,
    pub options: Vec<deckhand_shell::LookOption>,
    pub rows: Wants,
}

/// The proposal as the core showed it and the precise decision that is up for review.
#[derive(Clone, PartialEq, Debug)]
pub struct ProposalReview {
    pub core: deckhand_shown::CoreIs,
    pub row: deckhand_protocol::command::library::ProposalRow,
    pub command: Command,
    pub by: deckhand_shell::Origin,
    pub request: Option<u64>,
}

impl ProposalReview {
    fn action(&self) -> &'static str {
        match &self.command {
            Command::ProposalApprove(_) => "Approve",
            Command::ProposalDismiss(it) if it.remember == Some(true) => "Dismiss and Remember",
            Command::ProposalDismiss(_) => "Dismiss Once",
            _ => unreachable!("only a proposal decision is reviewed"),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Prompt {
    Proposal(Box<ProposalReview>),
    Look(Box<LookPicker>),
    Confirmation(Confirmation),
    ModReview(Ticket, ModReview),
    ModPrompt(ModPrompt),
    Quit(QuitNotice),
    Core(CoreQuestion),
}

/// What makes two prompts the same question.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PromptKey {
    Proposal,
    Look,
    Confirmation(AskId),
    ModReview(String),
    ModPrompt(AskId),
    Quit,
    Core(std::mem::Discriminant<CoreQuestion>),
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
    /// Of a mod's prompt: that item of its list.
    Item(usize),
}

impl Prompt {
    pub fn of(ticket: Ticket, what: &Question, origin: Origin) -> Self {
        match what {
            Question::Confirm(id, by, ask) => {
                let caller = match by {
                    Caller::UserHere {} => origin.label(),
                    Caller::UserInBrowser { device } => format!("Paired browser {device}"),
                    Caller::UserElsewhere { machine } => format!("User on {machine}"),
                    Caller::Plugin { plugin } => format!("The plugin {plugin}"),
                    Caller::Agent { agent, .. } => format!("Agent {agent}"),
                    Caller::Sandboxed { session, .. } => format!("Sandboxed agent in {session}"),
                    Caller::Script {} => "A script".into(),
                    Caller::App { tab } => format!("App in {tab}"),
                    Caller::TabHost { tab } => format!("Page or app in {tab}"),
                    Caller::Core {} => "Deckhand's core".into(),
                };
                let origin = match by {
                    Caller::Plugin { plugin } => Origin::Mod(plugin.to_string()),
                    Caller::UserElsewhere { machine } => Origin::Remote(machine.to_string()),
                    Caller::UserHere {} => origin,
                    _ => Origin::Caller(caller.clone()),
                };
                let class = match &ask.command {
                    OrNew::Known(name) => name.as_str().to_owned(),
                    OrNew::New(name) => name.clone(),
                };
                let mut summary = ask.summary.to_string();
                if let Some(detail) = &ask.detail {
                    summary.push('\n');
                    summary.push_str(detail.as_str());
                }
                Self::Confirmation(Confirmation { ticket, id: *id, summary, caller, class, origin, token: ask.token.clone(), may_cancel: ask.may_cancel })
            }
            Question::Plugin(id, ask) => {
                let wants = match ask.wants {
                    PromptKind::Confirm => Wants::Confirm,
                    PromptKind::Text => Wants::Text { placeholder: ask.placeholder.as_ref().map(ToString::to_string).unwrap_or_default() },
                    PromptKind::Choice => Wants::OneOf(ask.items.iter().flatten().map(ToString::to_string).collect()),
                };
                Self::ModPrompt(ModPrompt { ticket, request_id: *id, mod_id: ask.plugin.to_string(), prompt: ask.question.to_string(), wants })
            }
            Question::Review(m) => Self::ModReview(ticket, m.clone()),
        }
    }
    pub fn ticket(&self) -> Option<Ticket> {
        match self {
            Self::Confirmation(c) => Some(c.ticket),
            Self::ModPrompt(p) => Some(p.ticket),
            Self::ModReview(t, _) => Some(*t),
            Self::Quit(_) | Self::Core(_) | Self::Look(_) | Self::Proposal(_) => None,
        }
    }
    fn input(&self) -> Option<&Wants> {
        match self {
            Self::ModPrompt(p) if p.wants != Wants::Confirm => Some(&p.wants),
            Self::Look(p) => Some(&p.rows),
            _ => None,
        }
    }

    pub fn key(&self) -> PromptKey {
        match self {
            Self::Proposal(_) => PromptKey::Proposal,
            Self::Look(_) => PromptKey::Look,
            Self::Confirmation(c) => PromptKey::Confirmation(c.id),
            Self::ModReview(_, m) => PromptKey::ModReview(m.id.to_string()),
            Self::ModPrompt(p) => PromptKey::ModPrompt(p.request_id),
            Self::Quit(_) => PromptKey::Quit,
            Self::Core(q) => PromptKey::Core(std::mem::discriminant(q)),
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Proposal(_) => "Review Atlas proposal".into(),
            Self::Look(_) => "Appearance & UI · Choose one change".into(),
            Self::Confirmation(_) => "Confirm this action?".into(),
            Self::ModReview(_, m) if m.held.is_some() && m.approved.is_some() => format!("Turn the mod {} on again?", one_line(&m.id.to_string())),
            Self::ModReview(_, m) => format!("Approve the mod {}?", one_line(&m.id.to_string())),
            Self::ModPrompt(p) => format!("[mod:{}] {}", short(&p.mod_id), short(&p.prompt)),
            Self::Quit(q) if q.loses_work() => "Close with unsaved changes?".into(),
            Self::Quit(_) => "Close Deckhand's window?".into(),
            Self::Core(CoreQuestion::KeepsStopping { .. } | CoreQuestion::GoBack { .. }) => "Use the previous background core?".into(),
            Self::Core(CoreQuestion::OtherHolder { .. }) => "Stop the other session holder?".into(),
        }
    }

    pub(crate) fn origin(&self) -> Origin {
        match self {
            Self::Proposal(review) => crate::app::origin_of(review.by.clone()),
            Self::Confirmation(c) => c.origin.clone(),
            Self::ModReview(_, m) => Origin::Mod(m.id.to_string()),
            Self::ModPrompt(p) => Origin::Mod(p.mod_id.clone()),
            Self::Quit(_) | Self::Core(_) | Self::Look(_) => Origin::Bundled,
        }
    }

    /// What must be on screen whatever else the prompt says: it is never in the part that scrolls.
    fn pinned_warning(&self) -> Option<&'static str> {
        match self {
            Self::ModReview(_, m) if m.capabilities.contains(&Cap::Exec) => Some(capability_text(Cap::Exec).0),
            Self::ModReview(_, m) if m.capabilities.contains(&Cap::Service) => Some(capability_text(Cap::Service).0),
            Self::ModReview(_, m) if m.capabilities.contains(&Cap::UiOverride) => Some(capability_text(Cap::UiOverride).0),
            Self::Look(p) if p.recovery && !p.options.is_empty() => Some("A new selection leaves recovery. Restart to load personal UI files."),
            Self::Look(p) if p.options.is_empty() => Some("Only reset is available until Deckhand can verify the current look."),
            _ => None,
        }
    }

    /// The buttons, in order. The first is always [`Choice::Cancel`].
    fn choices(&self) -> Vec<(Choice, &'static str)> {
        match self {
            Self::Proposal(review) => vec![(Choice::Cancel, "Cancel"), (Choice::Approve, review.action())],
            Self::Confirmation(c) => {
                let mut choices = vec![(Choice::Cancel, if c.may_cancel { "Cancel" } else { "Dismiss" })];
                if c.token.is_some() {
                    choices.push((Choice::Approve, "Approve"));
                }
                choices
            }
            Self::ModReview(_, m) => {
                let mut choices = vec![(Choice::Cancel, if m.held.is_some() { "Keep It Off" } else { "Reject" })];
                if m.has_previous {
                    choices.push((Choice::Revert, "Revert"));
                }
                choices.push((Choice::Approve, "Approve This Version"));
                choices
            }
            Self::Look(_) => vec![(Choice::Cancel, "Cancel")],
            Self::ModPrompt(p) => match p.wants {
                Wants::Confirm => vec![(Choice::Cancel, "Cancel"), (Choice::Approve, "Yes")],
                Wants::Text { .. } => vec![(Choice::Cancel, "Cancel"), (Choice::Approve, "OK")],
                Wants::OneOf(_) => vec![(Choice::Cancel, "Cancel")],
            },
            Self::Quit(q) => {
                let mut choices = vec![(Choice::Cancel, "Keep Working")];
                if q.sessions_run_on && !q.loses_work() {
                    choices.push((Choice::StopAll, "Stop All Sessions and Quit…"));
                }
                choices.push((Choice::Approve, if q.loses_work() { "Discard Changes and Close" } else { "Close Window" }));
                choices
            }
            Self::Core(q) => match q {
                CoreQuestion::KeepsStopping { .. } | CoreQuestion::GoBack { .. } => vec![(Choice::Cancel, "Not Now"), (Choice::Approve, "Use Previous Core")],
                CoreQuestion::OtherHolder { .. } => vec![(Choice::Cancel, "Keep It Running"), (Choice::Approve, "Stop It and Start a New One")],
            },
        }
    }

    /// Closing the window again answers it: nothing is lost by that.
    fn closes_again(&self) -> bool {
        matches!(self, Self::Quit(q) if !q.loses_work())
    }

    /// Whether `choice` is an answer to it.
    fn takes(&self, choice: Choice) -> bool {
        match (choice, self) {
            (Choice::Item(i), _) => matches!(self.input(), Some(Wants::OneOf(items)) if i < items.len()),
            _ => self.choices().iter().any(|(own, _)| *own == choice),
        }
    }
}

impl QuitNotice {
    fn loses_work(&self) -> bool {
        !self.unsaved.is_empty() || self.job_draft
    }
}

/// Exhaustive over the protocol: adding a capability needs a description here first.
fn capability_text(name: Cap) -> (&'static str, bool) {
    match name {
        Cap::Display => ("Can change how Deckhand looks and is laid out", false),
        Cap::ReadState => ("Can read your projects, sessions and Atlas's memory", false),
        Cap::Focus => ("Can switch which session, tab or pane is shown", false),
        Cap::SendText => ("Can type into your terminals and send prompts to your agents", true),
        Cap::RunProcess => ("Can open and close sessions and tabs, and run or stop jobs", true),
        Cap::FileWrite => ("Can create, change, move and delete files in your projects", true),
        Cap::Network => ("Can open web pages, and read and act on them in browser tabs", true),
        Cap::HarnessRules => ("Can change the rules your agents follow", true),
        Cap::Exec => ("Can run any command on this Mac", true),
        Cap::UiOverride => ("Can replace the status_bar on this Mac if you select it", true),
        Cap::Service => ("Can keep a program running on this Mac", true),
    }
}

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

/// [`one_line`] of what a mod wrote, no longer than the core lets it be: the buttons keep their place.
fn short(text: &str) -> String {
    one_line(&text.chars().take(MOD_PROMPT_TEXT_MAX).collect::<String>())
}

// ---- what comes of it ----

/// The user's answer. Its fields are private and nothing outside this file can make one.
#[derive(Debug)]
pub struct Answer {
    prompt: Prompt,
    choice: Choice,
    /// What the user typed into a [`ModPrompt`].
    typed: String,
}

impl Answer {
    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub fn choice(&self) -> Choice {
        self.choice
    }

    /// Keep submitted text until delivery is known. A filter is never a reply.
    pub fn reply(&self) -> Option<String> {
        (self.choice == Choice::Approve && !self.typed.is_empty() && matches!(&self.prompt, Prompt::ModPrompt(ModPrompt { wants: Wants::Text { .. }, .. }))).then(|| self.typed.clone())
    }

    /// A grant always names the exact question or package reviewed, never a command supplied by a panel.
    pub fn command(&self) -> Option<Command> {
        Some(match (&self.prompt, self.choice) {
            (Prompt::Confirmation(c), Choice::Approve) => ConfirmAccept { ask: c.id, token: c.token.clone()? }.into(),
            (Prompt::Confirmation(c), Choice::Cancel) if c.may_cancel => ConfirmCancel { ask: c.id }.into(),
            (Prompt::ModReview(_, m), Choice::Approve) => PluginApprove { plugin: m.id.clone(), package: m.hash }.into(),
            (Prompt::ModReview(_, m), Choice::Revert) => PluginRevert { plugin: m.id.clone(), restore_data: None }.into(),
            (Prompt::ModReview(_, m), Choice::Cancel) if m.approved.is_none() && m.held.is_none() => PluginDisable { which: OrAll::This(OnePlugin { plugin: m.id.clone() }) }.into(),
            (Prompt::ModPrompt(p), choice) => {
                let value = match (choice, &p.wants) {
                    (Choice::Approve, Wants::Text { .. }) => Some(PromptLine::new(&self.typed).expect("bounded one-line input")),
                    (Choice::Item(i), Wants::OneOf(items)) => Some(PromptLine::new(items.get(i)?).expect("a Line fits a PromptLine")),
                    _ => None,
                };
                PluginPromptReply { prompt: p.request_id, accepted: choice != Choice::Cancel, value }.into()
            }
            (Prompt::Quit(_), Choice::StopAll) => Quit { stop_sessions: Some(true), unsaved: None }.into(),
            _ => return None,
        })
    }
}

#[derive(Debug)]
pub enum ProtectedEvent {
    Answered(Box<Answer>),
    /// `ctrl-alt-shift-escape`: go back to the bundled UI, whatever the user's or a mod's does.
    EmergencyReset,
    /// What is held of the modifiers now, wherever the keyboard is: not while a prompt is up.
    Held(Modifiers),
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
    first_drawn: Option<Instant>,
    bounds: Bounds<Pixels>,
    mask: Bounds<Pixels>,
    hitbox: Hitbox,
    card: Bounds<Pixels>,
    /// [`Prompt::pinned_warning`]'s.
    warning: Option<Bounds<Pixels>>,
    /// It says that there is more to scroll to.
    more: bool,
    buttons: Vec<(Choice, Bounds<Pixels>)>,
    /// The items of a [`ModPrompt`], also those scrolled out of sight.
    items: Vec<(Choice, Bounds<Pixels>)>,
}

/// The one line of a [`ModPrompt`]: the answer, or what its list is filtered by.
#[derive(Default)]
struct Typed {
    text: String,
    /// A byte of `text`.
    caret: usize,
    /// What an input method is composing at the caret.
    marked: String,
    /// The item that Enter takes, of those that match.
    row: usize,
    /// A key went down in it: one that repeats is meant for it from then on.
    touched: bool,
}

impl Typed {
    /// One line: a line break is a space, and no other control character goes in.
    fn line(&self, text: &str) -> String {
        let mut line = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let c = match c {
                '\r' => {
                    chars.next_if_eq(&'\n');
                    ' '
                }
                '\n' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
                c if c.is_control() => continue,
                c => c,
            };
            if self.text.len() + line.len() + c.len_utf8() > PROMPT_BYTES_MAX {
                break;
            }
            line.push(c);
        }
        line
    }
    fn insert(&mut self, text: &str) {
        self.marked.clear();
        let line = self.line(text);
        self.text.insert_str(self.caret, &line);
        self.caret += line.len();
    }

    fn before(&self) -> usize {
        self.text[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn after(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    /// Takes out what is between the caret and `to`.
    fn erase(&mut self, to: usize) {
        let range = self.caret.min(to)..self.caret.max(to);
        self.caret = range.start;
        self.text.replace_range(range, "");
    }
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
    inspect: Option<Entity<InspectUi>>,
    focus: FocusHandle,
    /// What had the focus when the first prompt came up, and gets it back after the last.
    focus_before: Option<FocusHandle>,
    look: Arc<DeckhandTheme>,
    labels: Vec<OriginLabel>,
    /// The first is on screen. A new one waits its turn: it never replaces what is being read.
    queue: VecDeque<Pending>,
    last_serial: u64,
    selected: usize,
    typed: Typed,
    /// A reconnect hides the prompt, not the reply. Only this ticket can take it back.
    paused: Option<(Ticket, Typed)>,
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
            inspect: None,
            focus: cx.focus_handle(),
            focus_before: None,
            look: ThemeRegistry::shipped(DEFAULT_THEME).expect("the default look ships").clone(),
            labels: Vec::new(),
            queue: VecDeque::new(),
            last_serial: 0,
            selected: 0,
            typed: Typed::default(),
            paused: None,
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

    /// Over the content and under every prompt from now on. The pointer is asked for there first, after a prompt.
    pub fn set_inspect(&mut self, inspect: Entity<InspectUi>, cx: &mut Context<Self>) {
        self.inspect = Some(inspect);
        cx.notify();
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

    /// Asks whether the window may close. Closing again while it says only that the sessions run on is its
    /// Close Window.
    pub fn ask_to_close(&mut self, notice: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        if self.armed(cx).is_some_and(|p| p.prompt == notice && p.prompt.closes_again()) {
            return self.answer(Choice::Approve, window, cx);
        }
        self.open(notice, window, cx);
    }

    /// Takes a question back: it was answered elsewhere, or no longer applies.
    pub fn dismiss(&mut self, key: &PromptKey, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.retain(|p| p.prompt.key() != *key);
        self.shown_changed(window, cx);
    }

    /// Takes back what was asked about the core: another may answer by now, with other programs.
    pub fn dismiss_core(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.retain(|p| !matches!(p.prompt, Prompt::Core(_)));
        self.shown_changed(window, cx);
    }

    /// Reconcile only the core's questions, preserving local prompts, queue order and unchanged input.
    pub fn sync(&mut self, mut prompts: Vec<Prompt>, reconnecting: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        if let Some(Prompt::ModPrompt(p)) = self.queue.front().map(|first| &first.prompt)
            && matches!(p.wants, Wants::Text { .. })
            && !self.typed.text.is_empty()
            && !prompts.iter().any(|q| q.ticket() == Some(p.ticket))
        {
            self.paused = Some((p.ticket, std::mem::take(&mut self.typed)));
        }
        if let Some((ticket, _)) = &self.paused
            && let Some(i) = prompts.iter().position(|p| p.ticket() == Some(*ticket))
        {
            prompts[..=i].rotate_right(1);
        }

        let n = self.queue.len();
        self.queue.retain(|p| p.prompt.ticket().is_none() || prompts.iter().any(|q| q.key() == p.prompt.key()));
        if n != self.queue.len() {
            self.shown_changed(window, cx);
        }
        for prompt in prompts {
            self.open(prompt, window, cx);
        }
        if !reconnecting && let Some((ticket, mut typed)) = self.paused.take() {
            if !self.queue.iter().any(|entry| entry.prompt.ticket() == Some(ticket)) {
                return Some(typed.text);
            }
            if self.queue.front().and_then(|first| first.prompt.ticket()) == Some(ticket) {
                typed.marked.clear();
                typed.touched = false;
                self.typed = typed;
            } else {
                self.paused = Some((ticket, typed));
            }
        }
        None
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
        let painted = self.painted.borrow();
        let painted = painted.as_ref()?;
        painted.buttons.iter().chain(&painted.items).find(|(own, _)| *own == choice).map(|(_, bounds)| bounds.center())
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
            self.typed = Typed::default();
            if let Some((ticket, _)) = &self.paused
                && self.queue.front().and_then(|first| first.prompt.ticket()) == Some(*ticket)
                && let Some((_, mut typed)) = self.paused.take()
            {
                typed.marked.clear();
                typed.touched = false;
                self.typed = typed;
            }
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
        let drawn = painted.as_ref().filter(|p| p.serial == current.serial)?.first_drawn?;
        (cx.background_executor().now().duration_since(drawn) >= ARM_DELAY).then_some(current)
    }

    fn button_at(&self, position: Point<Pixels>) -> Option<Choice> {
        let painted = self.painted.borrow();
        let painted = painted.as_ref()?;
        let items = painted.items.iter().filter(|_| self.scroll.bounds().contains(&position));
        painted.buttons.iter().chain(items).find(|(_, b)| b.contains(&position)).map(|(c, _)| *c)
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
        self.pressed = None;
        let hovered = self.button_at(event.position);
        if self.hovered != hovered {
            self.hovered = hovered;
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.pressed = None;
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
        let Some(current) = self.armed(cx).filter(|_| !event.is_held || self.typed.touched) else { return };
        if let Some(prompt) = current.prompt.input() {
            let prompt = prompt.clone();
            return self.on_prompt_key(&prompt, event, window, cx);
        }
        // (the menus see no key while a prompt is up)
        if current.prompt.closes_again() && crate::menubar::quits(&event.keystroke, cx) {
            return self.answer(Choice::Approve, window, cx);
        }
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
            _ => match pending_action(key).map(|action| action.id) {
                Some("cancel_pending") => self.answer(Choice::Cancel, window, cx),
                Some("confirm_pending") => self.answer(choices[self.selected].0, window, cx),
                _ => {}
            },
        }
    }

    /// A key for what a mod asks: it types, moves in the list, or answers.
    fn on_prompt_key(&mut self, prompt: &Wants, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.typed.touched = true;
        let Keystroke { key, modifiers, key_char } = &event.keystroke;
        let (key, plain, secondary) = (key.as_str(), *modifiers == Modifiers::default(), *modifiers == Modifiers::secondary_key(cx));
        let found = prompt.matching(&self.typed.text);
        let picks = matches!(prompt, Wants::OneOf(_));
        let page = LIST_HEIGHT as usize / ITEM_HEIGHT as usize - 1;
        let (last, row) = (found.len().saturating_sub(1), self.typed.row);
        let moved = match key {
            "up" if plain => Some(if row == 0 { last } else { row - 1 }),
            "tab" if *modifiers == Modifiers::shift() => Some(if row == 0 { last } else { row - 1 }),
            "down" | "tab" if plain => Some(if row >= last { 0 } else { row + 1 }),
            "pageup" if plain => Some(row.saturating_sub(page)),
            "pagedown" if plain => Some((row + page).min(last)),
            "home" if plain => Some(0),
            "end" if plain => Some(last),
            _ => None,
        };
        if let Some(row) = moved.filter(|_| picks) {
            return self.show_row(row, cx);
        }
        let was = self.typed.text.len();
        match key {
            // (one that repeats was for something else)
            "escape" | "enter" if event.is_held || !plain => return,
            "escape" => return self.answer(Choice::Cancel, window, cx),
            "enter" if picks => return found.get(row).into_iter().for_each(|i| self.answer(Choice::Item(*i), window, cx)),
            "enter" => return self.answer(Choice::Approve, window, cx),
            "v" if secondary => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.typed.insert(&text);
                }
            }
            "backspace" if secondary => self.typed.erase(0),
            "backspace" if plain => self.typed.erase(self.typed.before()),
            "delete" if plain => self.typed.erase(self.typed.after()),
            "left" if plain => self.typed.caret = self.typed.before(),
            "right" if plain => self.typed.caret = self.typed.after(),
            "home" | "up" if plain => self.typed.caret = 0,
            "end" | "down" if plain => self.typed.caret = self.typed.text.len(),
            "left" if secondary => self.typed.caret = 0,
            "right" if secondary => self.typed.caret = self.typed.text.len(),
            _ if !modifiers.control && !modifiers.platform && !modifiers.function => self.typed.insert(key_char.as_deref().unwrap_or_default()),
            _ => {}
        }
        if self.typed.text.len() != was {
            self.show_row(0, cx); // another list
        }
        cx.notify();
    }

    /// The row that Enter takes, on screen.
    fn show_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.typed.row = row;
        let (top, height) = (px(row as f32 * ITEM_HEIGHT), self.scroll.bounds().size.height);
        let y = (-self.scroll.offset().y).min(top).max(top + px(ITEM_HEIGHT) - height).max(px(0.));
        self.scroll.set_offset(point(px(0.), -y));
        cx.notify();
    }

    /// What an input method does to the text of a [`ModPrompt`], once it takes any.
    fn compose(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Typed)) {
        if self.armed(cx).is_some_and(|p| p.prompt.input().is_some()) {
            let was = self.typed.text.len();
            change(&mut self.typed);
            if self.typed.text.len() != was {
                self.show_row(0, cx);
            }
            cx.notify();
        }
    }

    /// The one way a prompt is answered, called only for the two input events above.
    fn answer(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.typed.marked.is_empty() || self.armed(cx).is_none_or(|p| !p.prompt.takes(choice)) {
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
        let typed = std::mem::take(&mut self.typed).text;
        cx.emit(ProtectedEvent::Answered(Box::new(Answer { prompt, choice, typed })));
        self.shown_changed(window, cx);
    }
}

/// Edges may touch (GPUI's `is_contained_within` does not let them).
fn within(inner: &Bounds<Pixels>, outer: &Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() && inner.top() >= outer.top() && inner.right() <= outer.right() && inner.bottom() <= outer.bottom()
}

/// Only fixed physical keys name these actions. Neither the keymap nor a script dispatches them.
pub(crate) fn pending_action(key: &str) -> Option<&'static deckhand_kit::ActionSpec> {
    deckhand_kit::action(match key {
        "escape" => "cancel_pending",
        "enter" | "space" => "confirm_pending",
        _ => return None,
    })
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

/// `element`, deferred again in each of `rounds`, the last of its round but for a higher priority.
pub fn on_top(element: AnyElement, rounds: usize, priority: usize) -> AnyElement {
    (0..rounds).fold(element, |element, _| deferred(element).with_priority(priority).into_any_element())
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
                gate::<MouseExitEvent>(&layer, window, |layer, _, _, _| layer.pressed = None);
                gate::<PinchEvent>(&layer, window, |_, _, _, _| {});
                gate::<LongPressEvent>(&layer, window, |_, _, _, _| {});
                gate::<TouchDragEvent>(&layer, window, |_, _, _, _| {});
                gate::<BackGestureEvent>(&layer, window, |_, _, _, _| {});
                gate::<FileDropEvent>(&layer, window, |_, _, _, _| {});
            },
        );
        let palette = self.look.palette(appearance(window, cx));
        let labels = self.labels.iter().map(|label| {
            let (panel, own) = (label.panel, label.origin == Origin::UserOverride);
            // a panel's buttons are at its top: the badge of one the user changed is out of their way
            let corner = div().absolute().top(panel.top()).left(panel.left()).w(panel.size.width).h(panel.size.height).flex().justify_end();
            let compact = own && panel.size.width < px(100.);
            let s = &self.look.spacing;
            corner.when(own, |this| this.items_end()).when(!own, |this| this.items_start()).p(px(if compact { s.xxs } else { s.xs })).child(origin_badge(&label.origin, &self.look, palette, compact))
        });
        // The last child, in every round: it is drawn after whatever the content defers, however deep and at
        // any priority.
        let labels = (!self.labels.is_empty()).then(|| {
            let badges = div().absolute().top_0().left_0().size_full().children(labels).into_any_element();
            on_top(badges, DEFERRED_ROUNDS, usize::MAX)
        });
        let drawn = self.after_draw.clone().map(|f| canvas(|_, _, _| {}, move |_, _, window, cx| f(window, cx)).absolute());
        div()
            .size_full()
            .relative()
            .capture_key_down(cx.listener(Self::take_key))
            .capture_key_up(cx.listener(Self::take_key_up))
            .on_modifiers_changed(cx.listener(|_, event: &ModifiersChangedEvent, _, cx| cx.emit(ProtectedEvent::Held(event.modifiers))))
            .when_some(self.inspect.clone(), |this, inspect| this.on_modifiers_changed(move |event, window, cx| inspect.update(cx, |inspect, cx| inspect.on_modifiers(event, window, cx))))
            .child(gates.absolute())
            .children(self.inspect.clone())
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
fn origin_badge(origin: &Origin, look: &DeckhandTheme, palette: &Palette, compact: bool) -> impl IntoElement + use<> {
    let (ink, tint) = match origin {
        Origin::Bundled => (palette.status.success, palette.status.success_subtle),
        Origin::UserOverride => (palette.status.info, palette.status.info_subtle),
        Origin::Mod(_) | Origin::Caller(_) => (palette.status.warning, palette.status.warning_subtle),
        Origin::Remote(_) => (palette.accent.text, palette.accent.subtle),
    };
    // the tint is see-through: over a ground of its own, so a panel cannot show through and hide it
    let ground = tint.over(palette.bg.elevated);
    let t = &look.typography;
    let badge = div().flex_none().py(px(1.)).rounded(px(look.radius.sm)).bg(ground.hsla()).text_color(ink.hsla()).font_weight(FontWeight::MEDIUM);
    if compact {
        badge.px(px(1.)).text_size(px(10.)).line_height(px(t.sm)).text_center().child(origin.label().replace(' ', "\n"))
    } else {
        badge.px(px(look.spacing.xs + look.spacing.xxs)).text_size(px(t.xs)).child(origin.label())
    }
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

/// What macOS hands to a text field instead of a key: a dead key, an input method's word. The other keys
/// type in [`ProtectedHostLayer::on_prompt_key`], where nothing else hears them.
impl EntityInputHandler for ProtectedOverlay {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, cx: &mut Context<Self>) -> Option<UTF16Selection> {
        let marked = self.layer.upgrade()?.read(cx).typed.marked.encode_utf16().count();
        Some(UTF16Selection { range: marked..marked, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.layer.upgrade()?.read(cx).typed.marked.encode_utf16().count();
        (marked > 0).then_some(0..marked)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.layer.update(cx, |layer, cx| layer.compose(cx, |typed| typed.marked.clear())).ok();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.layer.update(cx, |layer, cx| layer.compose(cx, |typed| typed.insert(text))).ok();
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.layer.update(cx, |layer, cx| layer.compose(cx, |typed| typed.marked = typed.line(text))).ok();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, field: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(field)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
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

        let asked = prompt.input();
        let buttons = prompt.choices().into_iter().enumerate().map(|(i, (choice, label))| {
            let (selected, hovered, pressed) =
                (if asked.is_some() { choice == Choice::Approve } else { i == layer_state.selected }, layer_state.hovered == Some(choice), layer_state.pressed == Some((serial, choice)));
            let just_close = choice == Choice::Approve && matches!(prompt, Prompt::Quit(q) if !q.loses_work() && q.then.is_none());
            let danger = choice != Choice::Cancel && asked.is_none() && !just_close;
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
                // (a script finds it once it can be pressed)
                .map(|b| if armed { deckhand_kit::seen(b) } else { b.into_any_element() })
        });

        let guard = {
            let (painted, layer) = (painted.clone(), self.layer.clone());
            let record = painted.clone();
            canvas(
                move |bounds, window, _| {
                    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
                    let mut painted = painted.borrow_mut();
                    let first_drawn = painted.as_ref().filter(|p| p.serial == serial).and_then(|p| p.first_drawn);
                    *painted = Some(Painted {
                        serial,
                        first_drawn,
                        bounds,
                        mask: window.content_mask().bounds,
                        hitbox,
                        card: Bounds::default(),
                        warning: None,
                        more: false,
                        buttons: Vec::new(),
                        items: Vec::new(),
                    });
                },
                move |_, _, _, cx| {
                    let mut painted = record.borrow_mut();
                    if let Some(p) = painted.as_mut().filter(|p| p.serial == serial && p.first_drawn.is_none()) {
                        p.first_drawn = Some(cx.background_executor().now());
                        // the buttons light up when they start to work
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(ARM_DELAY).await;
                            layer.update(cx, |_, cx| cx.notify()).ok();
                        })
                        .detach();
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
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

        let field = asked.map(|p| {
            let (typed, (entity, focus)) = (&layer_state.typed, (cx.entity(), self.focus.clone()));
            let (label, hint) = match p {
                Wants::Text { placeholder } => (prompt.title(), short(placeholder)),
                Wants::Confirm => unreachable!("no input field"),
                Wants::OneOf(_) => ("Filter".into(), "Type to filter".into()),
            };
            let (before, after) = typed.text.split_at(typed.caret);
            let line = |text: String| div().whitespace_nowrap().child(text);
            let tail = if typed.text.is_empty() && typed.marked.is_empty() { line(hint).text_color(palette.text.muted.hsla()) } else { line(visible_text(after, false)) };
            div()
                .id("mod-prompt-field")
                .role(Role::TextInput)
                .aria_label(label)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .h(px(32.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(palette.border.focus.hsla())
                .bg(palette.bg.base.hsla())
                // the caret stays in sight: what does not fit before it goes out on the left
                .child(div().flex().min_w_0().justify_end().overflow_hidden().child(line(visible_text(before, false))).child(line(visible_text(&typed.marked, false)).underline()))
                .child(div().flex_none().w(px(1.)).h(px(16.)).bg(palette.text.primary.hsla()))
                .child(div().flex_1().min_w_0().overflow_hidden().child(tail))
                .child(canvas(|_, _, _| {}, move |bounds, _, window, cx| window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx)).absolute().top_0().left_0().size_full())
        });
        let items = asked.and_then(|p| if let Wants::OneOf(items) = p { Some((p, items)) } else { None }).map(|(p, items)| {
            let found = p.matching(&layer_state.typed.text);
            let none = found.is_empty().then(|| div().h(px(ITEM_HEIGHT)).text_color(palette.text.muted.hsla()).child("Nothing matches"));
            let rows = found.into_iter().enumerate().map(|(row, i)| {
                let (choice, record) = (Choice::Item(i), painted.clone());
                let (selected, hovered) = (row == layer_state.typed.row, layer_state.hovered == Some(choice));
                let text = one_line(&items[i]);
                div()
                    .id(("mod-prompt-item", i))
                    .role(Role::ListBoxOption)
                    .aria_label(text.clone())
                    .aria_selected(selected)
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(ITEM_HEIGHT))
                    .px(px(8.))
                    .rounded(px(4.))
                    .when(hovered, |el| el.bg(palette.bg.hover.hsla()))
                    .when(selected, |el| el.bg(palette.accent.subtle.hsla()))
                    .child(div().min_w_0().truncate().child(text))
                    .child(on_prepaint(move |bounds, _, _| {
                        if let Some(p) = record.borrow_mut().as_mut() {
                            p.items.push((choice, bounds));
                        }
                    }))
            });
            div().flex().flex_col().w_full().children(none).children(rows)
        });

        let viewport = window.viewport_size();
        let margin = px(MARGIN);
        let width = (viewport.width - margin * 2.).clamp(px(0.), px(CARD_WIDTH));
        let top = deckhand_kit::dialog_vertical_margin(window, width, margin);
        let padding = px(18.);
        let card = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(width)
            .max_h((viewport.height - top - margin).max(px(0.)))
            // Take the extra clearance out of the card padding, never the scrollable review.
            .px(padding)
            .py(padding - (top - margin) * 0.5)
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
                    .child(origin_badge(&prompt.origin(), &look, palette, false)),
            )
            .children(warning)
            .children(field)
            .child(
                div()
                    .id("protected-body")
                    .flex_1()
                    .min_h_0()
                    .when(items.is_some(), |el| el.role(Role::ListBox).max_h(px(LIST_HEIGHT)))
                    .overflow_y_scroll()
                    .track_scroll(&layer_state.scroll)
                    .children(items)
                    .child(body(prompt, &look, palette)),
            )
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
            .pt(top - margin)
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

fn count(n: i64, of: &str) -> String {
    format!("{n} {of}{}", if n == 1 { "" } else { "s" })
}

fn body(prompt: &Prompt, look: &DeckhandTheme, palette: &Palette) -> impl IntoElement + use<> {
    let secondary = palette.text.secondary.hsla();
    let fact = |name: &'static str, value: String| {
        div().flex().gap(px(8.)).child(div().flex_none().w(px(84.)).text_color(secondary).child(name)).child(div().flex_1().min_w_0().child(deckhand_kit::read(value)))
    };
    let column = div().flex().flex_col().gap(px(8.)).w_full();
    match prompt {
        Prompt::Proposal(review) => {
            let row = &review.row;
            let scope = match &review.command {
                Command::ProposalApprove(it) => it.scope.as_ref().unwrap_or(&row.scope),
                _ => &row.scope,
            };
            let scope = match scope {
                OrAll::All(_) => "Every project".into(),
                OrAll::This(which) => serde_json::to_string(which).expect("a scope is JSON"),
            };
            let reason = match &review.command {
                Command::ProposalDismiss(it) => it.reason.as_ref(),
                _ => None,
            };
            column
                .child(fact("Proposal", row.proposal.to_string()))
                .child(fact("Kind", one_line(row.kind.as_str())))
                .children(reason.map(|text| fact("Reason", one_line(text.as_str()))))
                .child(fact("Change", one_line(row.summary.as_str())))
                .child(fact("Scope", visible(&scope)))
                .children(row.target.iter().map(|target| fact("Target", one_line(target.as_str()))))
                .children(row.command.iter().map(|command| {
                    fact(
                        "Runs",
                        match command {
                            OrNew::Known(name) => name.as_str().into(),
                            OrNew::New(name) => one_line(name),
                        },
                    )
                }))
                .children(row.preview.iter().map(|preview| fact("Preview", visible(preview.as_str()))))
                .children(row.conflict.iter().chain(&row.room).map(|warning| fact("Warning", one_line(warning.as_str()))))
        }
        Prompt::Confirmation(c) => column
            .child(div().w_full().p(px(10.)).rounded(px(6.)).bg(palette.bg.base.hsla()).child(deckhand_kit::read(visible(&c.summary))))
            .child(fact("Asked by", one_line(&c.caller)))
            .when(!c.class.is_empty(), |el| el.child(fact("Kind", one_line(&c.class).replace('_', " ")))),
        Prompt::ModReview(_, m) => {
            // the worst first
            let mut names = m.capabilities.clone();
            names.sort_by_key(|name| (*name != Cap::Exec, !capability_text(*name).1));
            let caps = names.into_iter().map(|name| {
                let (text, warns) = capability_text(name);
                let new = m.approved.as_ref().is_some_and(|approved| !approved.contains(&name));
                let ink = if name == Cap::Exec {
                    palette.status.danger
                } else if warns {
                    palette.status.warning
                } else {
                    palette.text.primary
                };
                let id = format!("{name:?}{}", if new { " · new" } else { "" });
                div().w_full().child(div().text_color(ink.hsla()).child(deckhand_kit::read(text))).child(div().text_size(px(11.)).text_color(secondary).child(id))
            });
            let version = if m.version.is_empty() { "The one you approved".into() } else { one_line(&m.version) };
            column
                .children(m.held.as_ref().map(|why| fact("It is off", one_line(why))))
                .child(fact("Version", version))
                .children(m.panel_overrides.iter().map(|s| {
                    let description = s.description.as_ref().map(|d| format!(" · {d}")).unwrap_or_default();
                    fact("Override", format!("{} · {} · {}{description}", s.panel, s.pane, s.title)).text_color(palette.status.warning.hsla())
                }))
                .children(m.themes.iter().map(|t| fact("Theme", format!("{} · {}", t.id, t.title))))
                .children(m.layouts.iter().map(|l| fact("Layout", format!("{} · {}", l.id, l.title))))
                .when(!m.panel_overrides.is_empty() || !m.themes.is_empty() || !m.layouts.is_empty(), |el| {
                    el.child(deckhand_kit::read("Approval does not change the window. Choose each look in Settings → Appearance."))
                })
                .when(!m.version.is_empty(), |el| el.child(fact("Made by", if m.made_by_agent { "An agent" } else { "You, or someone you got it from" }.into())))
                .child(fact("Hash", m.hash.to_string()).font_family(look.typography.mono_family.clone()).text_size(px(11.)))
                .child(div().pt(px(6.)).font_weight(FontWeight::MEDIUM).child(if m.capabilities.is_empty() { "It asks for nothing." } else { "It asks for:" }))
                .children(caps)
        }
        Prompt::ModPrompt(_) | Prompt::Look(_) => column, // the question is the title
        Prompt::Quit(q) => column
            .when(!q.unsaved.is_empty(), |el| el.child("These files have unsaved changes. Closing now loses them:").children(q.unsaved.iter().map(|f| div().pl(px(10.)).child(one_line_path(f)))))
            .when(q.job_draft, |el| el.child("The job you are writing is not saved. Closing now loses it."))
            .when(q.sessions_run_on, |el| el.child(deckhand_kit::read("Your sessions keep running: Deckhand's background core keeps your sessions and jobs going after the window closes."))),
        Prompt::Core(q) => column.children(q.said()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use std::collections::HashSet;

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
                    ProtectedEvent::Held(_) => return,
                    ProtectedEvent::EmergencyReset => ProtectedEvent::EmergencyReset,
                    ProtectedEvent::Answered(a) => ProtectedEvent::Answered(Box::new(Answer { prompt: a.prompt.clone(), choice: a.choice, typed: a.typed.clone() })),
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

        /// Each character a key of its own.
        fn types(&mut self, text: &str) {
            for c in text.chars() {
                let keystroke = Keystroke { key: if c == ' ' { "space".into() } else { c.to_lowercase().to_string() }, key_char: Some(c.into()), modifiers: Modifiers::default() };
                self.send(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false });
            }
        }

        /// The commands of what was answered since the last call.
        fn commands(&mut self) -> Vec<Option<Value>> {
            self.events.borrow_mut().drain(..).filter_map(|e| if let ProtectedEvent::Answered(a) = e { Some(a.command().map(|c| serde_json::to_value(c).unwrap())) } else { None }).collect()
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
            ticket: Ticket(id),
            id: AskId::here(id),
            token: Some(serde_json::from_value(json!("f".repeat(32))).unwrap()),
            may_cancel: true,
            summary: "Mod tidy asks: move ~/notes to the Trash?".into(),
            caller: "The plugin tidy".into(),
            class: "delete".into(),
            origin: Origin::Mod("tidy".into()),
        }
    }

    fn review() -> ModReview {
        ModReview {
            id: "tidy".parse().unwrap(),
            version: "1.2".into(),
            hash: "ab".repeat(32).parse().unwrap(),
            made_by_agent: true,
            capabilities: vec![Cap::Display, Cap::Exec],
            themes: vec![],
            layouts: vec![],
            panel_overrides: vec![],
            approved: Some(vec![Cap::Display]),
            has_previous: true,
            held: None,
        }
    }

    fn mod_prompt(wants: Wants) -> Prompt {
        Prompt::ModPrompt(ModPrompt { ticket: Ticket(9), request_id: AskId::here(9), mod_id: "tidy".into(), prompt: "Which branch?".into(), wants })
    }

    fn prompts() -> [Prompt; 4] {
        let typed = mod_prompt(Wants::Text { placeholder: "main".into() });
        [Prompt::Confirmation(confirmation(7)), Prompt::ModReview(Ticket(1), review()), typed, Prompt::Quit(QuitNotice { sessions_run_on: true, ..Default::default() })]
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
            rig.open(Prompt::ModReview(Ticket(1), review()));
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
            rig.open(Prompt::ModReview(Ticket(1), ModReview { has_previous: false, ..review() }));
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
        rig.down(approve);
        rig.send(MouseMoveEvent { position: cancel, pressed_button: Some(MouseButton::Left), ..Default::default() });
        rig.up(approve);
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
        assert_eq!(rig.answers(), [(PromptKey::Confirmation(AskId::here(1)), Choice::Approve)]);
    }

    /// No action, by any name GPUI can build one from, answers a prompt.
    #[test]
    fn no_action_answers_a_prompt() {
        let mut rig = rig(false);
        rig.open(Prompt::ModReview(Ticket(1), review()));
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
        assert_eq!(rig.answers(), [(PromptKey::Confirmation(AskId::here(1)), Choice::Approve)]);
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
        rig.open(Prompt::ModReview(Ticket(1), review()));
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
        let sync = |rig: &mut Rig, ids: &[u64]| rig.with(|l, window, cx| l.sync(ids.iter().map(|id| Prompt::Confirmation(confirmation(*id))).collect(), false, window, cx));
        sync(&mut rig, &[1, 2]);
        rig.open(Prompt::Quit(QuitNotice::default()));
        rig.arm();
        sync(&mut rig, &[1, 2, 3]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(AskId::here(1))), "a new one never takes the place of what is read");
        rig.key("escape");
        assert_eq!(rig.answers(), [(PromptKey::Confirmation(AskId::here(1)), Choice::Cancel)], "the same again did not start it afresh");
        rig.key("escape");
        assert_eq!(rig.answers(), [], "the next one has its own delay");
        sync(&mut rig, &[2, 3]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(AskId::here(2))));
        // 2 was answered on another machine; 1's answer got lost
        sync(&mut rig, &[1, 3]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Quit));
        rig.with(|l, window, cx| l.dismiss(&PromptKey::Quit, window, cx));
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(AskId::here(3))));
        sync(&mut rig, &[1]);
        assert_eq!(shown(&mut rig), Some(PromptKey::Confirmation(AskId::here(1))));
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
        let _gpu = crate::metal_tests::gpu_shared();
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
        let _gpu = crate::metal_tests::gpu_shared();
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

    /// The user's own changed panel says so where it has no buttons; anybody else's at its top.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_badge_of_the_users_own_panel_is_at_its_bottom() {
        let _gpu = crate::metal_tests::gpu_shared();
        let panel = Bounds { origin: point(px(100.), px(60.)), size: size(px(400.), px(200.)) };
        let shot = |panel, origin: Option<Origin>| {
            let cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
            let mut rig = rig_in(cx, false, false, SIZE);
            rig.with(|l, _, cx| l.set_origin_labels(origin.into_iter().map(|origin| OriginLabel { origin, panel }).collect(), cx));
            rig.cx.capture_screenshot(rig.window).unwrap()
        };
        let none = shot(panel, None);
        let scale = none.width() as f32 / SIZE.0;
        let row = |y: Pixels| (f32::from(y) * scale) as u32;
        // the rows a badge is drawn in, from the panel's top
        let rows = |origin| {
            let with = shot(panel, Some(origin));
            let rows: Vec<u32> = (0..with.height()).filter(|y| (0..with.width()).any(|x| with.get_pixel(x, *y) != none.get_pixel(x, *y))).collect();
            (rows[0], rows[rows.len() - 1])
        };
        let (own, other) = (rows(Origin::UserOverride), rows(Origin::Mod("tidy".into())));
        assert!(own.0 > row(panel.bottom() - px(30.)) && own.1 < row(panel.bottom()), "{own:?}");
        assert!(other.0 >= row(panel.top()) && other.1 < row(panel.top() + px(30.)), "{other:?}");

        // The collapsed Bridge must still identify an override without painting into the next pane.
        let rail = Bounds { size: size(px(48.), panel.size.height), ..panel };
        let with = shot(rail, Some(Origin::UserOverride));
        let mut changed = 0;
        for (x, y, pixel) in with.enumerate_pixels() {
            if pixel != none.get_pixel(x, y) {
                assert!((row(rail.left())..row(rail.right())).contains(&x), "badge escaped the rail at {x}");
                changed += 1;
            }
        }
        assert!(changed > 100);
    }

    // ---- what it says ----

    /// 64 bytes of line breaks in the version push nothing down, and the worst a mod can do shows
    /// without scrolling however long the list is.
    #[test]
    fn a_mods_own_words_cannot_hide_what_it_may_do() {
        let drawn = |version: &str| {
            let mut rig = rig_in(HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), false, true, (640., 300.));
            rig.open(Prompt::ModReview(Ticket(1), ModReview { version: version.to_owned(), capabilities: Cap::ALL.to_vec(), ..review() }));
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
        assert_eq!(Origin::Mod("ti\n\ndy".into()).label(), "Third-Party Mod: ti dy");
        let pinned = |capabilities: &[Cap]| Prompt::ModReview(Ticket(1), ModReview { capabilities: capabilities.to_vec(), ..review() }).pinned_warning();
        assert_eq!([pinned(Cap::ALL), pinned(&[Cap::Network])], [Some("Can run any command on this Mac"), None]);
        assert!(pinned(&[Cap::Service]).is_some());
        assert!(pinned(&[Cap::UiOverride]).is_some());
    }

    #[test]
    fn a_mods_confirmation_names_the_mod_the_core_authenticated() {
        let read = |by| {
            let ask = serde_json::from_value(json!({"command":"agent.account.add","summary":"Sign in?","may_cancel":true})).unwrap();
            Prompt::of(Ticket(1), &Question::Confirm(AskId::here(1), by, ask), Origin::UserOverride)
        };
        let plugin = read(Caller::Plugin { plugin: "tidy".parse().unwrap() });
        assert_eq!(plugin.origin().label(), "Third-Party Mod: tidy");
        assert_eq!(plugin.choices(), [(Choice::Cancel, "Cancel")], "no token");
        assert_eq!(read(Caller::UserHere {}).origin(), Origin::UserOverride);
        assert_eq!(read(Caller::Script {}).origin().label(), "A script");
    }

    #[test]
    fn every_capability_of_the_core_is_described_and_an_unknown_one_cannot_be_approved() {
        for &cap in Cap::ALL {
            assert!(!capability_text(cap).0.is_empty());
        }
        assert!(serde_json::from_value::<Cap>(json!("telepathy")).is_err());
        assert_eq!(Prompt::ModReview(Ticket(1), review()).choices().into_iter().map(|(c, _)| c).collect::<Vec<_>>(), [Choice::Cancel, Choice::Revert, Choice::Approve]);
    }

    fn reply(accepted: bool, value: Option<&str>) -> Option<Value> {
        let mut reply = json!({"type": "plugin.prompt_reply", "prompt": "ask_9", "accepted": accepted});
        if let Some(value) = value {
            reply["value"] = value.into();
        }
        Some(reply)
    }

    /// Every key of the answer stays in the prompt, and only the user's Enter or click sends it.
    #[cfg(target_os = "macos")] // (its keys are the Mac's)
    #[test]
    fn what_a_mod_asks_for_is_typed_here_and_sent_as_typed() {
        let typed = |rig: &mut Rig| rig.with(|l, _, _| (l.typed.text.clone(), l.typed.caret));
        let mut rig = rig(false);
        rig.cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("/v2\n\u{1b}x".into())));
        rig.key_down("x->x", true);
        rig.open(mod_prompt(Wants::Text { placeholder: "main".into() }));
        rig.seen();
        rig.types("early");
        rig.key("enter");
        rig.arm();
        rig.key_down("x->x", true);
        assert_eq!((typed(&mut rig), rig.answers()), ((String::new(), 0), vec![]), "not meant for it");

        rig.types("Fix é x");
        for (key, text, caret) in [
            ("backspace", "Fix é ", 7),
            ("left", "Fix é ", 6),
            ("left", "Fix é ", 4),
            ("delete", "Fix  ", 4),
            ("home", "Fix  ", 0),
            ("delete", "ix  ", 0),
            ("backspace", "ix  ", 0),
            ("end", "ix  ", 4),
            ("cmd-v", "ix  /v2 x", 9),
            ("ctrl-a", "ix  /v2 x", 9),
            ("cmd-w", "ix  /v2 x", 9),
            ("cmd-enter", "ix  /v2 x", 9),
        ] {
            rig.key(key);
            assert_eq!(typed(&mut rig), (text.into(), caret), "{key}");
        }
        rig.key_down("backspace", true);
        assert_eq!(typed(&mut rig).0, "ix  /v2 ", "one held down goes on");
        rig.key_down("enter", true);
        assert_eq!(rig.commands(), [], "but none answers");
        rig.key("enter");
        assert_eq!(rig.commands(), [reply(true, Some("ix  /v2 "))]);
        assert_eq!(rig.seen(), Vec::<String>::new(), "the panel under it heard nothing");

        // the buttons, and Escape; nothing typed is an answer too
        for (choice, want) in [(Some(Choice::Approve), reply(true, Some(""))), (Some(Choice::Cancel), reply(false, None)), (None, reply(false, None))] {
            rig.open(mod_prompt(Wants::Text { placeholder: String::new() }));
            rig.arm();
            assert_eq!(typed(&mut rig).0, "", "the next one starts empty");
            match choice.map(|choice| rig.button(choice)) {
                Some(position) => rig.click(position),
                None => {
                    rig.types("secret");
                    rig.key("escape");
                }
            }
            assert_eq!(rig.commands(), [want]);
        }
    }

    /// An input method's text goes where the caret is, and what it composes is not the answer yet.
    #[test]
    fn an_input_method_types_into_a_mods_prompt_only() {
        let mut rig = rig(false);
        let ime = |rig: &mut Rig, mark: bool, text: &str| {
            let overlay = rig.with(|l, _, _| l.overlay.upgrade().unwrap());
            rig.cx
                .update_window(rig.window, |_, window, cx| {
                    overlay.update(cx, |o, cx| if mark { o.replace_and_mark_text_in_range(None, text, None, window, cx) } else { o.replace_text_in_range(None, text, window, cx) })
                })
                .unwrap();
            rig.draw();
            rig.with(|l, _, _| (l.typed.text.clone(), l.typed.marked.clone()))
        };
        rig.open(mod_prompt(Wants::Text { placeholder: String::new() }));
        assert_eq!(ime(&mut rig, false, "x"), Default::default(), "too early");
        rig.arm();
        rig.types("ab");
        rig.key("left");
        let marked = ime(&mut rig, true, &"日\n".repeat(20000)).1;
        assert!(marked.len() <= PROMPT_BYTES_MAX - 2 && !marked.contains('\n'));
        rig.key("enter");
        assert!(rig.commands().is_empty());
        assert_eq!(ime(&mut rig, true, "に"), ("ab".into(), "に".into()));
        assert_eq!(ime(&mut rig, false, "日"), ("a日b".into(), String::new()));
        rig.key("enter");
        assert_eq!(rig.commands(), [reply(true, Some("a日b"))]);
        rig.open(Prompt::ModReview(Ticket(1), review()));
        rig.arm();
        assert_eq!(ime(&mut rig, false, "x"), Default::default(), "nothing is typed there");
    }

    #[cfg(target_os = "macos")] // (its keys are the Mac's)
    #[test]
    fn an_item_is_picked_by_key_filter_or_click() {
        let items: Vec<String> = (0..40).map(|i| format!("Branch {i}")).chain(["fix/\u{202e}Login".into()]).collect();
        let row = |rig: &mut Rig| rig.with(|l, _, _| l.typed.row);
        let mut rig = rig(false);
        let ask = |rig: &mut Rig| {
            rig.open(mod_prompt(Wants::OneOf(items.clone())));
            rig.arm();
        };
        for (keys, item) in [
            (&["enter"][..], "Branch 0"),
            (&["down", "tab", "up", "enter"], "Branch 1"),
            (&["up", "enter"], "fix/\u{202e}Login"),
            (&["up", "down", "enter"], "Branch 0"),
            (&["pagedown", "enter"], "Branch 9"),
            (&["end", "home", "shift-tab", "enter"], "fix/\u{202e}Login"),
        ] {
            ask(&mut rig);
            keys.iter().for_each(|key| rig.key(key));
            assert_eq!(rig.commands(), [reply(true, Some(item))], "{keys:?}");
        }

        ask(&mut rig);
        rig.key("down");
        rig.types("3 bRANCH");
        assert_eq!(row(&mut rig), 0, "another list starts at its top");
        let shown = |rig: &mut Rig| rig.painted(|p| p.items.iter().map(|(c, _)| *c).collect::<Vec<_>>());
        let third = [3, 13, 23, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39].map(Choice::Item);
        assert_eq!(shown(&mut rig), third);
        rig.key("down");
        rig.key("enter");
        assert_eq!(rig.commands(), [reply(true, Some("Branch 13"))]);

        ask(&mut rig);
        rig.types("nothing like it");
        rig.key("enter");
        assert_eq!((shown(&mut rig), rig.commands()), (vec![], vec![]), "there is nothing to send");
        rig.key("cmd-backspace");
        // the row that Enter takes is in sight, and what is not cannot be clicked
        rig.key("end");
        let (list, last, first) = rig.with(|l, _, _| (l.scroll.bounds(), l.button_center(Choice::Item(40)).unwrap(), l.button_center(Choice::Item(0)).unwrap()));
        assert!(list.contains(&last) && !list.contains(&first));
        rig.click(first);
        assert_eq!(rig.commands(), []);
        rig.click(last);
        assert_eq!(rig.commands(), [reply(true, Some("fix/\u{202e}Login"))], "as the mod has it");

        for cancel in [true, false] {
            ask(&mut rig);
            if cancel {
                let position = rig.button(Choice::Cancel);
                rig.click(position);
            } else {
                rig.key("escape");
            }
            assert_eq!(rig.commands(), [reply(false, None)]);
        }
        assert_eq!(rig.seen(), Vec::<String>::new());
    }

    #[test]
    fn what_a_mod_asks_is_named_after_the_mod_on_one_line() {
        let asked = Prompt::ModPrompt(ModPrompt { ticket: Ticket(9), request_id: AskId::here(9), mod_id: "ti\ndy".into(), prompt: "Allow\r\n\n\u{202e}all\u{7}?".into(), wants: Wants::Confirm });
        assert_eq!((asked.title().as_str(), asked.origin().label().as_str()), (r"[mod:ti dy] Allow \u{202e}all ?", "Third-Party Mod: ti dy"));
        assert_eq!(asked.key(), PromptKey::ModPrompt(AskId::here(9)));

        // however long it is, it can be answered in the least window
        let mut rig = rig(false);
        let long = "W".repeat(5000);
        rig.open(Prompt::ModPrompt(ModPrompt { ticket: Ticket(9), request_id: AskId::here(9), mod_id: "tidy".into(), prompt: long.clone(), wants: Wants::OneOf(vec![long; 64]) }));
        assert_eq!(rig.check(), Ok(()));
    }

    #[test]
    fn a_held_mod_is_turned_on_again_as_the_user_approved_it() {
        let of = |state: &str, approved: &str| {
            let row = json!({"plugin":"tidy","name":"Tidy","version":"2.0","state":state,"package":"b".repeat(64),"approved":approved.repeat(64),"capabilities":["display"],"asks_for":["display","exec"],"errors":3,"last_error":"boom","by_agent":true});
            ModReview::of(&serde_json::from_value(row).unwrap())
        };
        let m = of("quarantined", "a").unwrap();
        assert_eq!((m.hash.to_string(), m.version.as_str(), &m.capabilities, m.has_previous), ("a".repeat(64), "", &vec![Cap::Display], false));
        assert!(m.held.as_ref().unwrap().contains("boom"));
        let p = Prompt::ModReview(Ticket(1), m);
        assert_eq!(p.title(), "Turn the mod tidy on again?");
        assert_eq!(command(p.clone(), Choice::Approve), Some(json!({"type":"plugin.approve","plugin":"tidy","package":"a".repeat(64)})));
        assert_eq!(command(p, Choice::Cancel), None);
        let m = of("disabled", "b").unwrap();
        assert_eq!((m.version.as_str(), m.made_by_agent), ("2.0", true));
        assert_eq!(of("running", "b"), None);
    }

    fn command(prompt: Prompt, choice: Choice) -> Option<Value> {
        Answer { prompt, choice, typed: String::new() }.command().map(|c| serde_json::to_value(c).unwrap())
    }

    #[test]
    fn answers_carry_the_reviewed_version() {
        let p = Prompt::ModReview(Ticket(1), review());
        assert_eq!(command(p.clone(), Choice::Approve), Some(json!({"type":"plugin.approve","plugin":"tidy","package":review().hash})));
        assert_eq!(command(p.clone(), Choice::Revert), Some(json!({"type":"plugin.revert","plugin":"tidy"})));
        assert_eq!(command(p, Choice::Cancel), None);
        assert_eq!(command(Prompt::ModReview(Ticket(1), ModReview { approved: None, ..review() }), Choice::Cancel), Some(json!({"type":"plugin.disable","which":{"plugin":"tidy"}})));
        let p = Prompt::Confirmation(confirmation(4));
        assert_eq!(command(p.clone(), Choice::Cancel), Some(json!({"type":"confirm.cancel","ask":"ask_4"})));
        assert_eq!(command(p, Choice::Approve), Some(json!({"type":"confirm.accept","ask":"ask_4","token":"f".repeat(32)})));
        assert_eq!(command(Prompt::Quit(QuitNotice::default()), Choice::StopAll), Some(json!({"type": "quit", "stop_sessions": true})));
    }

    // Whatever ends or replaces a core ends what the session holder does not keep. It is said, and not done by default.
    #[test]
    fn a_question_about_the_core_says_what_ends() {
        for (question, says) in [
            (CoreQuestion::KeepsStopping { crashes: 6 }, "Any terminal or agent that the session holder does not keep ends."),
            (CoreQuestion::GoBack { ends: 0 }, "Any terminal or agent that the session holder does not keep ends."),
            (CoreQuestion::GoBack { ends: 1 }, "1 terminal or agent is not kept by the session holder: it ends."),
            (CoreQuestion::GoBack { ends: 3 }, "3 terminals and agents are not kept by the session holder: they end."),
            (CoreQuestion::OtherHolder { pid: 1, sessions: 2 }, "with 2 sessions. Stopping it ends them."),
        ] {
            let said = question.said().join("\n");
            assert!(said.contains(says) && !said.contains("still running"), "{said}");
            // a count is of now, and the switch may take two minutes
            assert_eq!(said.contains("any other that you start before it switches"), matches!(question, CoreQuestion::GoBack { .. }), "{said}");
            assert_eq!(Prompt::Core(question).choices()[0].0, Choice::Cancel);
        }
    }

    #[test]
    fn prompts_are_read_from_the_cores_json() {
        let mut rig = rig(false);
        let make = |wants: &str| {
            let p = serde_json::from_value(json!({"plugin":"tidy","question":"Allow?","wants":wants})).unwrap();
            Prompt::of(Ticket(1), &Question::Plugin(AskId::here(9), p), Origin::Bundled)
        };
        assert!(make("text").input().is_some());
        assert!(make("confirm").input().is_none());
        for (keys, yes) in [(&["enter"][..], false), (&["right", "enter"], true)] {
            rig.open(make("confirm"));
            rig.arm();
            rig.types("x");
            for key in keys {
                rig.key(key);
            }
            assert_eq!(rig.commands(), [reply(yes, None)]);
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
