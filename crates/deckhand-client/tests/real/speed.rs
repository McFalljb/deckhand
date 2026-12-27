//! How long it takes. Not a check: a machine that is busy has no fault. The stand-in is never built without debug
//! assertions, so, with it and these tests built alike:
//! `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo nextest run --release -p deckhand-client --run-ignored only --no-capture
//! -E 'test(=speed::speed)'`

use std::{
    env,
    process::Command,
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Place, SOCKET, TOKEN as TOKEN_NAME};

use crate::rig::{CLOSE, Core, TOKEN, close, done, soon};

/// The median, and what 95 of 100 are faster than.
fn times(count: usize, mut each: impl FnMut()) -> [Duration; 2] {
    let one = |_| {
        let before = Instant::now();
        each();
        before.elapsed()
    };
    let mut all: Vec<_> = (0..count).map(one).collect();
    all.sort_unstable();
    [all[count / 2], all[count * 95 / 100]]
}

#[test]
#[ignore = "measures: how fast calls are"]
fn speed() {
    let mut core = Core::new();
    core.plans(CLOSE, done());
    let mut client = core.client();
    println!("a call on a ready link: {:?}", times(2000, || assert!(matches!(client.call(close(1), soon()), Ok(Answer::Done(_))))));
    println!("hello and one call:     {:?}", times(500, || assert!(matches!(core.client().call(close(1), soon()), Ok(Answer::Done(_))))));
    let program = |test: &'static str| {
        let mut program = Command::new(env::current_exe().unwrap());
        program.args(["--exact", test, "--ignored", "--quiet"]).env(SOCKET, core.place().socket).env(TOKEN_NAME, TOKEN);
        move || assert!(program.output().unwrap().status.success())
    };
    println!("the same as a program:  {:?}", times(200, program("speed::one_call")));
    println!("a program that does nothing: {:?}", times(200, program("speed::nothing")));
}
/// What a hook does, as a program of its own: where the core is, its environment says.
#[test]
#[ignore = "measures: `speed` starts it"]
fn one_call() {
    let mut client = Client::connect(Place::of_this_program(None).unwrap(), soon()).unwrap();
    assert!(matches!(client.call(close(1), soon()), Ok(Answer::Done(_))));
}
#[test]
#[ignore = "measures: `speed` starts it"]
fn nothing() {}
