//! The window's session with the core. It owns the one link that the window has: the socket, what is asked over it, the copy of
//! the views, the terminals that are shown, and coming back after a loss. No screen sees a frame, and none chooses a link.
//!
//! ```no_run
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

mod in_terminal;
mod io;
mod redial;
mod requests;
mod session;
mod terminals;

pub use in_terminal::InTerminal;
pub use io::{Door, Waits};
pub use requests::{End, WhyNot};
pub use session::{Called, LinkIs, News, Over, Seen, Session, Tell};
