//! A change that is asked as if it only looked, and a program that changes something which `launch` didn't make.
use deckhand_core::{
    engine::io::{
        Outside,
        git::{Ask, Change, Git, Repository},
    },
    launch::Run,
};
use deckhand_files::program;

fn looks(git: &dyn Git, of: &Repository) {
    git.ask(of, &Ask::new(Change::Rm, ["--", "a"]), 100).unwrap();
}
fn runs(outside: &mut dyn Outside, made: program::Run) {
    outside.run(&Run(made)).unwrap();
}

fn main() {}
