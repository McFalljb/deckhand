//! How a core ends that nothing went wrong in: all of it is told apart here, and nowhere else.
//!
//! | | Who wants it | The window | What runs |
//! |---|---|---|---|
//! | `Quit` | the user | closes, and doesn't come back | goes on, if it is to be kept |
//! | `StopAll` | the user | the same | ends, and the session holder after it |
//! | `Signal` | the system, or whoever runs `kill` | comes back, and has a core started | goes on, as after `Quit` |
//! | `Rest` | nobody has needed it for `limits::REST` | isn't there | there is nothing |
//! | `Successor` | another version was chosen, and takes over | comes back, to that one | goes on, whatever is to be kept |
//!
//! Whoever else is connected is told nothing: a link that ends without a word says that the core has stopped
//! (`deckhand_protocol::message`, 6).
//!
//! From the commit on that says so, this core takes no message any more ([`Core::turn`]), whatever comes in the same round.
//!
//! **Whether something is to be kept, the holder knows** (`above::Terminals::says_whether_to_keep`), and that is all that it goes by. That
//! something couldn't be stored lets go of no program.

use deckhand_holder_wire::{Moment, message::Leave};
use deckhand_protocol::{
    command::desk::{DocDecision, UnsavedFate},
    error::{ErrorCode, Refusal},
    message::{CallWhat, CloseWindow},
    text::Line,
};

use super::{Core, Cx, Setup, io::Lasts, links::Closes, on};
use crate::limits::REST;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Quit,
    StopAll,
    Signal,
    Rest,
    Successor,
}
impl Ending {
    /// What the session holder is told. `None`: no goodbye, since a core goes on.
    pub fn leave(self) -> Option<Leave> {
        match self {
            Self::Quit | Self::Signal | Self::Rest => Some(Leave::Stay),
            Self::StopAll => Some(Leave::EndAll),
            Self::Successor => None,
        }
    }
    /// Why the window closes, if it does.
    fn closes_window(self) -> Option<&'static str> {
        match self {
            Self::Quit => Some("Deckhand quits."),
            Self::StopAll => Some("Deckhand quits, and everything that it runs ends."),
            Self::Signal | Self::Rest | Self::Successor => None,
        }
    }
    fn why(self) -> &'static str {
        match self {
            Self::Quit => "the user quits",
            Self::StopAll => "the user quits and stops everything",
            Self::Signal => "the system tells it to",
            Self::Rest => "nobody has needed it for a while",
            Self::Successor => "another core takes over",
        }
    }
}

/// For the command `quit`: Deckhand ends as soon as this is stored and answered. Refused while a document has text that isn't
/// saved and that the user hasn't let go of. What they typed last can still be in the window, and nobody knows of it here: ask
/// that first, as a tab does before it closes.
pub fn quit(cx: &mut Cx<'_>, unsaved: &[DocDecision]) -> Result<(), Refusal> {
    end(cx, unsaved, Ending::Quit)
}
/// The same for *Quit and stop all sessions*. End the services first, by their own commands: the holder only tells a program to
/// end, and kills it a moment later.
pub fn stop_all(cx: &mut Cx<'_>, unsaved: &[DocDecision]) -> Result<(), Refusal> {
    end(cx, unsaved, Ending::StopAll)
}
fn end(cx: &mut Cx<'_>, unsaved: &[DocDecision], how: Ending) -> Result<(), Refusal> {
    let all = (cx.model.above().texts.unsaved)(cx.model);
    for doc in all {
        if (cx.model.above().texts.decided)(cx, doc, unsaved)? == UnsavedFate::Save {
            return Err(Refusal::new(ErrorCode::UnsavedChanges, "Something is still to be saved."));
        }
    }
    cx.turn.ends = Some(how);
    Ok(())
}

impl Core {
    /// Whoever has it live ends it then: [`Self::end`].
    pub fn ending(&self) -> Option<Ending> {
        self.ending
    }
    /// What the holder has to know with the goodbye, if there is no link just now: the setting can have changed since the last one.
    pub fn keeps_sessions(&self) -> bool {
        (self.model.above().keeping.keeps_sessions)(&self.model)
    }
    /// Text that is only here, and would be lost with this core.
    pub fn has_unsaved(&self) -> bool {
        !(self.model.above().texts.unsaved)(&self.model).is_empty()
    }
    /// A worker does something that shouldn't be cut short, or is about to. Or something is still to be stored: the next core wouldn't
    /// know of it.
    pub fn is_at_work(&self) -> bool {
        self.life.acting().next().is_some() || self.is_owed_something()
    }
    /// All of that is cancelled that isn't yet, and whoever asked for it hears so.
    pub fn interrupts_work(&mut self) {
        for wait in self.life.acting().collect::<Vec<_>>() {
            self.stop(wait, Refusal::new(ErrorCode::Interrupted, "Another version of Deckhand takes over, and this took too long."));
        }
    }
    /// What it knows of the versions can change while it serves.
    pub fn learns(&mut self, changes: impl FnOnce(&mut Setup)) {
        let mut setup = self.model.engine.setup().clone();
        changes(&mut setup);
        if setup != *self.model.engine.setup() {
            // (an error is a mistake in there, and the next turn says so again)
            let _ = self.news(None, |cx| {
                *cx.model.engine.setup.change(&()).expect("a core was set up") = setup;
                (cx.model.above().terminals.says_whether_to_keep)(cx);
            });
        }
    }
    /// Its last turn. What is said now is all that is still to leave, and the holder hears its goodbye after it.
    pub fn end(&mut self, how: Ending) {
        // (another one can have been asked for in the same moment)
        self.ending = Some(how);
        let unsaved = (self.model.above().texts.unsaved)(&self.model).len();
        let window = if self.model.engine.window().is_some() { ", but for what its window hasn't sent yet" } else { "" };
        self.io.note(&format!("this core ends, since {}. {unsaved} documents have text that isn't in their files{window}", how.why()));
        if self.is_owed_something() && self.pay(Lasts::PowerCut).is_err() {
            self.io.note("what has happened last can't be stored, and the next core doesn't know of it");
        }
        if let Some(why) = how.closes_window() {
            let what = CallWhat::CloseWindow(CloseWindow { why: Line::new(why).expect("a line") });
            // (an error of this one's own: then the window only finds nobody here any more)
            let _ = self.news(None, |cx| _ = cx.begin(on::call(None, what), Closes));
        }
        self.life.ends();
    }
    /// After [`Self::end`], if programs go on: what their terminals show is kept, and the next core shows it again. `Some`: ask again
    /// once a job has ended, or then at the latest. Nothing else is begun any more, and nothing is stored: the holder has had its goodbye.
    pub fn keeps_screens(&mut self) -> Option<Moment> {
        let goes_on = self.ending == Some(Ending::Successor) || self.ending != Some(Ending::StopAll) && self.keeps_sessions();
        let mut until = None;
        if goes_on {
            // (an error is a mistake in there, and then the next core shows less)
            let _ = self.news(None, |cx| until = (cx.model.above().terminals.keeps_screens)(cx));
        }
        until
    }
    /// Something has happened that the store lacks, or the holder is to be told of it only then.
    pub(super) fn is_owed_something(&self) -> bool {
        self.model.owes() || !self.held.is_empty()
    }
    /// After every turn, so nothing has to say that it isn't needed any more.
    pub(super) fn look_whether_it_rests(&mut self) {
        let now = self.io.now();
        let is_needed = self.life.is_needed() || self.is_owed_something() || self.model.keeps_awake(now);
        self.rests = if is_needed { None } else { self.rests.or(Some(now.mono)) };
    }
    pub(super) fn has_rested(&self) -> bool {
        self.rests.is_some_and(|since| since.after(REST) <= self.io.now().mono)
    }
}
