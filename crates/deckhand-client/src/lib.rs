//! One link to the core, for every program of Deckhand's that isn't the window or a browser: the CLI with its hooks, MCP
//! server and status line, and the plugin host with its workers and `deckhand do`.
//!
//! ```no_run
//! # use std::time::{Duration, Instant};
//! # use deckhand_client::{Answer, Client, Place};
//! # use deckhand_protocol::command::desk::StateGet;
//! let until = Instant::now() + Duration::from_secs(5);
//! let mut core = Client::connect(Place::of_this_program(None)?, until)?;
//! match core.call(StateGet { select: None, after: None }, until)? {
//!     Answer::Done(done) => println!("{} sessions", done.reply.sessions.len()),
//!     Answer::Refused(refusal) => println!("{refusal}"),
//!     Answer::Asks(question) => println!("The user has to agree first: {}", question.summary),
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What there is
//! `until` is always a moment (`Instant`).
//! - [`Place::of_this_program`]: where the core is and who asks it, as Deckhand said it to this program. Or a [`Place`] made by
//!   hand, with a [`Who`].
//! - [`Client::connect`], [`Client::welcome`]: a link, who this program is on it, and which commands it has.
//! - [`Client::call`], or [`Client::call_any`] for a command that is known only when the program runs: an [`Answer`], or
//!   [`Unanswered`] with its [`Fate`] (what is known) and its [`Why`]. [`Done::whole`]: the reply as one piece of JSON.
//! - [`Client::wait_on`]: goes on with an [`Answer::Asks`].
//! - [`Client::listen`], [`Client::next_event`]: what happens, each a [`Heard`]. [`Client::forget_events`]: only what happens from
//!   now on. [`Client::news_seen`]: for an agent's part.
//! - [`Client::over`]: whether the core lets this program in no more, and why.
//! - [`Client::stopper`]: a [`Stopper`], with which another thread ends a wait.
//!
//! # What it promises
//! It holds the client's side of the promises at the head of `deckhand_protocol::message`, so whoever uses it needs to know
//! none of them.
//!
//! 1. **One request at a time, and each has exactly one end:** a reply, a refusal, or [`Unanswered`], which says what is known
//!    of it. **An end that has come is told,** whatever became of the link, and also if only its text is missing. A question to
//!    the user isn't an end ([`Answer::Asks`]): take it up with [`Client::wait_on`], or leave it. The token with which one could
//!    agree to it stays in here.
//! 2. **Nothing is sent twice.** If the link is lost, a new one of the same run is made, once, and the core says what became of
//!    the request. If it never ran ([`Fate::NotRun`]), whoever asked may ask again. This crate never does. Another core in the
//!    same place is asked nothing ([`Why::AnotherCore`]).
//! 3. **What time is given is a moment,** so a wait that is taken up again doesn't grow, and a core that never stops sending
//!    can't draw it out. Whoever has no time left sends nothing. A command that isn't over by then is cancelled, and its end is
//!    waited for a second longer ([`Fate::Stopped`]). A question isn't cancelled: the user's yes still counts when they are back
//!    at their desk. [`Stopper::stop`] does the same before its time.
//! 4. **What is large comes whole or not at all** ([`LongText`]), and nobody has to know of channels.
//! 5. **Events come in their order** ([`Client::next_event`]), also those that arrive in the middle of a call. So many wait here;
//!    the others are asked for again once there is room. If the core hasn't got them any more, that is said ([`Heard::Missed`]).
//!    None goes missing in silence.
//! 6. **A core that lets this program in no more says why, once and for every later call.** Whoever lives long and is let in
//!    again, like a plugin that was switched on again, makes a new [`Client`]. Events that came before are still given, so whoever
//!    may do nothing more for one looks at [`Client::over`] first.
//! 7. **Whatever isn't of the protocol ends the wait at once** and the link with it, with a sentence that says so.
//! 8. A token is in no error, and in nothing that is printed with `{:?}`. What the core refuses is said in its own words.
//!
//! It blocks and has no threads. Whoever wants to wait for two things at a time has a thread for each, with a [`Client`] of
//! its own.

mod answer;
mod client;
mod events;
mod place;
mod run;
mod stop;
mod wire;

pub use answer::{Answer, Done, Fate, LongText, Question, Unanswered, Why};
pub use client::{CANCEL_WAIT, Client};
pub use events::Heard;
pub use place::{Place, SOCKET, TOKEN, Who};
pub use stop::Stopper;
