//! What the simulator does to each domain of the core, and what must stay true of it.

mod acp;
mod acp_harness;
mod activity;
mod agents;
mod atlas;
mod children;
mod claude;
mod comments;
mod docs;
mod faults;
mod harness;
mod jobs;
mod ledger;
mod library;
mod machines;
mod mail;
mod memory;
mod people;
mod pi;
mod plugins;
mod scripts;
mod services;
mod sessions;
mod settings;
mod tabhost;
mod updates;
mod usage;
mod viewer;
mod web;
mod workspace;

use crate::lane::AnyLane;

/// A lane's line here gives it its place in every mixed run, its own runs, and a test of its name.
macro_rules! lanes {
    ($( $name:ident: $lane:ident; )*) => {
        pub const NAMES: &[&str] = &[$( stringify!($name) ),*];
        /// All of them, each as new, by their names: in which order they stand here changes no run.
        pub fn lanes() -> Vec<(&'static str, Box<dyn AnyLane>)> {
            let mut all: Vec<(_, Box<dyn AnyLane>)> = vec![$( (stringify!($name), Box::<$name::$lane>::default()) ),*];
            all.sort_by_key(|(name, _)| *name);
            all
        }
        #[cfg(test)]
        mod tests {
            $( #[test]
            fn $name() {
                crate::suite::of_lane(stringify!($name)).unwrap_or_else(|why| panic!("{why}"));
            } )*
        }
    };
}
lanes! {
    scripts: Scripts;
    faults: Faults;
    people: People;
    children: Children;
    activity: Activity;
    ledger: Changes;
    machines: Machines;
    pi: Pi;
    sessions: Sessions;
}
/// These are in the runs of every lane.
pub const ALWAYS: &[&str] = &["faults", "people"];

#[cfg(test)]
mod all_together {
    use crate::suite::{PARTS, mixed, pinned};

    fn part(part: u64) {
        mixed(part).unwrap_or_else(|why| panic!("{why}"));
    }
    #[test]
    fn first() {
        part(0);
    }
    #[test]
    fn second() {
        part(1);
    }
    #[test]
    fn third() {
        part(2);
    }
    #[test]
    fn fourth() {
        part(3);
        assert_eq!(PARTS, 4, "each part has a test here");
    }
    #[test]
    fn what_broke_once() {
        pinned().unwrap_or_else(|why| panic!("{why}"));
    }
}
