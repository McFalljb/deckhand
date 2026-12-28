//! The window's session with the core. It owns the one link that the window has: the socket, what is asked over it, the copy of
//! the views, the terminals that are shown, and coming back after a loss. No screen sees a frame, and none chooses a link.
//!
//! ```no_run
//! # #[cfg(unix)]
//! # {
//! # use deckhand_session::{Door, LinkIs, News, Session};
//! # fn draws(_: Option<&deckhand_protocol::view::Views>) {}
//! # fn some_door() -> Door { unimplemented!() }
//! let (wake, woken) = std::sync::mpsc::channel();
//! let mut session = Session::new(some_door(), move || drop(wake.send(())));
//! session.start();
//! while woken.recv().is_ok() {
//!     while let Some(news) = session.news() {
//!         match news {
//!             News::Views(_) => draws(session.views()),
//!             News::Link(LinkIs::Ended(why)) => println!("{why}"),
//!             _ => {}
//!         }
//!     }
//! }
//! # }
//! ```
//!
//! # What its owner does
//! It has one owner, on one thread, and nothing here ever waits for the socket. When `wake` was called, the owner takes
//! [`Session::news`] until there is none. **What it doesn't take isn't read
//! from the socket either,** so nothing piles up. Each piece of news is dealt with before the next one is taken: at that moment
//! [`Session::views`] shows exactly what there was when it came, and a terminal's bytes count as read. (Whoever shows many changes of
//! the views as one keeps the questions and the ends until then: the views show no less by that time.)
//!
//! # What it promises
//! It holds the client's side of the promises at the head of `deckhand_protocol::message`.
//!
//! 1. **Each [`Session::ask`] has one [`News::Ended`],** however long it takes and whatever becomes of the link. It comes once the
//!    views show what it speaks of, with all the texts that belong to it. A question to the user ([`News::Asks`]) is no end.
//!    When the core refuses this build (`client_outdated`, `core_outdated`, `window_too_old`), it comes after the next `start`.
//! 2. **Nothing is done twice.** After a lost link the core is asked what became of each request, and only what it says never ran
//!    is sent again. What nobody can tell is [`End::Unknown`]. A yes or a no to a question is only for the link that it was given
//!    on.
//! 3. **While the link isn't [`LinkIs::Live`] the views are the last ones, and nothing is asked:** it ends as [`End::NotRun`]. On a
//!    new link the views come whole before any answer that waited, and before `Live`.
//! 4. **What is typed is typed once, in its order, or its owner hears how much wasn't** ([`InTerminal::NotTyped`]). What was under
//!    way when a link was lost goes on where the core has it, if it is the same program that still takes it. Nothing is taken
//!    while there is no link. When the session ends or a terminal is detached without one, nothing of it goes out later.
//! 5. **It comes back by itself:** a little later each time, at most six times a minute. [`LinkIs::Ended`] says why it doesn't any
//!    more. Then only [`Session::start`] dials.
//! 6. The core's last word is heard, also if nothing could be sent any more. After `close_window` it never dials again.
//! 7. The token goes to nobody that the [`Door`]'s check hasn't passed, and is read anew for each link.
//!
//! Elsewhere than on Unix only [`End`] and [`WhyNot`] are there, for the window's shell.

mod in_terminal;
#[cfg(unix)]
mod io;
#[cfg(unix)]
mod redial;
#[cfg(unix)]
mod requests;
#[cfg(unix)]
mod session;
#[cfg(unix)]
mod terminals;

use deckhand_protocol::{command::automation::PluginState, error::Refusal, json::Typed, plugin::PluginBundle, settings::PanelSource, view::Views};

/// All files of a local UI package, in the order announced by the core.
#[derive(Clone, Debug)]
pub struct ModCode {
    pub bundle: PluginBundle,
    pub code: Vec<String>,
}

/// A placement entry belongs to the selection that requested its delivery. Drop
/// it on deselection even mid-stream; a later choice needs a fresh descriptor.
/// Ordinary destinations and the bytes being verified are unchanged.
pub fn retain_selected(bundle: &mut PluginBundle, views: &Views) {
    let spec = &mut bundle.manifest;
    let (Some(panes), Some(slots)) = (&mut spec.panes, &spec.panel_overrides) else { return };
    let look = views.settings.as_ref().and_then(|s| s.ui_look.as_ref()).map(|l| l.get());
    panes.retain(|pane| {
        let Some(slot) = slots.iter().find(|s| s.pane == pane.id) else { return true };
        matches!(look.and_then(|l|l.panels.get(&slot.panel)),Some(PanelSource::Plugin(pin)) if pin.plugin==bundle.plugin && pin.package==bundle.package && pane.id==pin.pane)
    });
}

/// The displayed package can be awaiting review while a different, approved version runs.
/// Check the grant again wherever views and delivered files meet, including after batching.
pub fn plugin_is_live(bundle: &PluginBundle, views: &Views) -> bool {
    let Some(row) = views.plugins.as_ref().and_then(|all| all.0.get(&bundle.plugin)).map(|v| &v.about) else { return false };
    bundle.local
        && bundle.plugin.machine.is_none()
        && bundle.plugin == bundle.manifest.id
        && row.plugin == bundle.plugin
        && row.approved == Some(bundle.package)
        && row.generation == Some(bundle.generation)
        && row.capabilities == bundle.capabilities
        && bundle.manifest.capabilities == bundle.capabilities
        && row.archived != Some(true)
        && (row.state == PluginState::WaitingForReview || (row.state == PluginState::Running && row.package == bundle.package))
        && views.settings.as_ref().is_none_or(|s| s.plugins_on && !s.plugins_paused)
}

pub use in_terminal::InTerminal;
#[cfg(unix)]
pub use io::{Door, Waits};
#[cfg(unix)]
pub use session::{Called, LinkIs, News, Over, Seen, Session, Tell};

/// How a command ended.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// `texts`: what the reply only names, by its field there: a document's text, an image. `None`: it was lost on the way, and
    /// never comes again. Ask anew for it.
    Done {
        reply: Typed,
        texts: Vec<(&'static str, Option<Vec<u8>>)>,
    },
    /// It is done, by this or before it, and its answer isn't there any more.
    AlreadyDone,
    Refused(Refusal),
    /// It did nothing, and never will.
    NotRun(WhyNot),
    /// It may have been done, all or in part. Show that, and never send it again without the user.
    Unknown(Option<Refusal>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNot {
    /// The link isn't live.
    Offline,
    /// It is larger than the core takes.
    TooLarge,
    /// Too many wait already.
    TooMany,
    /// It was a yes or a no to a question, and its link was lost before the core had it.
    LinkLost,
}
