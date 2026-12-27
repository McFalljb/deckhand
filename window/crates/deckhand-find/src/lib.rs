//! Finding things in a project of this Mac: its files by their names, and text in them. Everything here
//! reads the disk and takes its time: never on the window's thread. What the core hides ([`Guard`]) is
//! neither listed nor read. What a search found can be replaced ([`replace`]): only that writes.

pub mod files;
pub mod guard;
pub mod replace;
pub mod score;
pub mod search;
pub mod symbols;
#[cfg(all(test, unix))]
#[path = "../../tests/time_budget.rs"]
mod time_budget;

pub use files::list;
pub use guard::{Account, Agent, Guard, Places, is_secret_name, pi_dir, real_path, same_file};
pub use replace::{Edit, Job, Plan, gate, stage};
pub use search::{Found, Hit, Query, search};
pub use symbols::{Symbol, symbols};

/// Whether nobody waits for the answer any more. It is asked often, from several threads.
pub type Stop<'a> = dyn Fn() -> bool + Sync + 'a;
