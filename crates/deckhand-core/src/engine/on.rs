//! What can be waited for: `cx.wait(on::work(…), step)` for the request, `cx.begin(on::work(…), step)` for nobody.

use std::{any::Any, fmt, marker::PhantomData, time::Duration};

use deckhand_protocol::{
    authority::row,
    caller::Caller,
    command::{
        Command, CommandArgs,
        CommandName::{self, *},
        desk::Done,
    },
    error::Refusal,
    id::TabId,
    json::Typed,
    message::{CallWhat, Final, TabCall},
};

use super::io::{Effect, Job, LinkId, Pool, Work};
use crate::{limits::CALL_WAIT, model::place::Place};

/// Something that comes later, or doesn't. `C` is what comes.
#[must_use]
pub struct On<C> {
    pub(super) what: What,
    pub(super) at_most: Duration,
    comes: PhantomData<fn() -> C>,
}

pub(super) type Read = fn(Final) -> Result<Box<dyn Any>, Refusal>;
pub(super) enum What {
    /// The answer of a client.
    Call { to: To, what: CallWhat, read: Read, effect: Effect },
    /// The end of a job.
    Job { job: Box<dyn Job>, pool: Pool, effect: Effect },
    /// The end of a save, which is there in the same turn.
    Save { to: Place, text: Box<dyn AsRef<[u8]>> },
    /// The end of another command.
    Command(Command),
    /// `Cx::end`.
    Word,
}
impl What {
    pub fn effect(&self) -> Effect {
        match self {
            Self::Call { effect, .. } | Self::Job { effect, .. } => *effect,
            Self::Save { .. } => Effect::Writes,
            // (it says so itself)
            Self::Command(_) | Self::Word => Effect::Looks,
        }
    }
}
pub(super) enum To {
    Window,
    Link(LinkId),
}
impl fmt::Debug for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Call { what, .. } => write!(f, "{what:?}"),
            Self::Job { job, .. } => job.fmt(f),
            Self::Save { to, .. } => write!(f, "save {to:?}"),
            Self::Command(command) => write!(f, "{}", command.name()),
            Self::Word => f.write_str("word"),
        }
    }
}

fn on<C>(what: What, at_most: Duration) -> On<C> {
    On { what, at_most, comes: PhantomData }
}

/// This machine's window does a command in one of its tabs, or looks something up there. Its reply comes.
pub fn window<C: CommandArgs>(tab: TabId, command: C) -> On<C::Reply>
where
    C::Reply: 'static,
{
    let effect = if only_looks(C::NAME) { Effect::Looks } else { Effect::Acts };
    // (`Cx` says whose it is)
    let read: Read = |answer| answer.read::<C>().map(|reply| Box::new(reply) as Box<dyn Any>);
    on(What::Call { to: To::Window, what: CallWhat::Tab(TabCall { tab, by: Caller::Core {}, command: command.into() }), read, effect }, CALL_WAIT)
}
/// A client does something that only it can. `to`: the window if left out.
pub fn call(to: Option<LinkId>, what: CallWhat) -> On<Done> {
    let effect = effect(&what);
    let read: Read = |answer| match answer {
        Final::Ok(_) => Ok(Box::new(Done {})),
        Final::Refused(refused) => Err(refused.refusal),
    };
    on(What::Call { to: to.map_or(To::Window, To::Link), what, read, effect }, CALL_WAIT)
}
/// A worker does it, and what it made comes.
pub fn work<W: Work>(work: W) -> On<W::Made> {
    on(What::Job { job: Box::new(work), pool: W::POOL, effect: W::EFFECT }, W::AT_MOST)
}
/// A file of the user's is written, right after what was done so far is stored. How it went comes at once, in the same turn.
pub fn save(to: &Place, text: impl AsRef<[u8]> + 'static) -> On<()> {
    on(What::Save { to: to.clone(), text: Box::new(text) }, Duration::ZERO)
}
/// A command that was stored, like a proposal that the user approves. It is done as the caller's own, just as if they had
/// sent it now: by their rights, for what it is about now, and after a question if something would be lost. Its reply comes.
/// Only a request waits for one.
pub fn command(command: Command) -> On<Typed> {
    on(What::Command(command), Duration::ZERO)
}
/// Whatever a domain says with `Cx::end`.
pub fn word<C>(at_most: Duration) -> On<C> {
    on(What::Word, at_most)
}

/// Of the commands that a window does for a tab, those that change nothing. Another one counts as acting.
const fn only_looks(command: CommandName) -> bool {
    matches!(command, BrowserTabs | BrowserRead | BrowserScreenshot | BrowserWait | BrowserConsole | BrowserNetwork | AppList | AppEvents | AppScreenshot | DocState)
}
/// What would be wrong to do twice acts. What only shows something isn't, and copying a text again changes nothing.
fn effect(what: &CallWhat) -> Effect {
    use CallWhat as W;
    match what {
        W::Tab(call) if only_looks(call.command.name()) => Effect::Looks,
        W::Tab(_) | W::OpenOutside(_) | W::Prompt(_) | W::Interrupt(_) | W::Panel(_) => Effect::Acts,
        W::CopyText(_) | W::CopySecret(_) | W::CopySelection(_) | W::Reveal(_) | W::GoTo(_) | W::Notify(_) | W::LookAgain(_) => Effect::Looks,
        W::ShowSetup(_) | W::ShowJobForm(_) | W::CloseWindow(_) | W::SetTitle(_) | W::Reload(_) => Effect::Looks,
    }
}

/// What a table says of a command and what this list says of it fit together.
const _: () = {
    let mut i = 0;
    while i < CommandName::ALL.len() {
        let command = CommandName::ALL[i];
        assert!(!only_looks(command) || row(command).act.is_none() && !row(command).lasts(), "a command that changes something only looks");
        i += 1;
    }
};
