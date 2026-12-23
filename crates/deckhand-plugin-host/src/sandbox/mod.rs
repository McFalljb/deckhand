//! The JavaScript engine: its binding, memory guard, prelude and budgets. It runs a script for `deckhand do`
//! ([`run_script`]) and a plugin's worker ([`Worker`]).
//!
//! What holds, whatever the script does:
//! - **It reaches the outside only through its [`Host`]**, behind `deck.*` (prelude.js). The engine is built without
//!   os, std or a module loader, `import` finds nothing, and `eval` and the `Function` constructors throw, so only
//!   the source given here ever runs. The host gets one JSON command on one line, never other text.
//! - **Memory:** a hard cap. The first allocation past it ends the engine (guard.c).
//! - **Time:** a step budget and a deadline for each script, load or event, looked at in script code, long
//!   built-ins, the parser and queued jobs alike. The script can't catch either: a run that passed one fails, even if
//!   the script finished. The user's time to answer a prompt doesn't count.
//! - **What is copied out of the engine** is cut to its limit first, and nothing is kept but the run's one error.
//!
//! It runs on the caller's thread and needs 256 KiB of its stack, and what the host takes.

#![cfg_attr(not(test), expect(dead_code, reason = "`worker` and `run_do` are its users"))]

mod command;
mod ffi;
#[cfg(test)]
mod tests;
mod vm;

use std::time::Duration;

use vm::{MAX_JSON_BYTES, Vm};

/// What one engine may use. Time and steps count anew for each script, load and event.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub memory_bytes: usize,
    /// Calls and turns of a loop, about.
    pub steps: u64,
    pub time: Duration,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { memory_bytes: 16 * 1024 * 1024, steps: 100_000_000, time: Duration::from_secs(5) }
    }
}

/// The outside, as a script reaches it. If it panics, the script is stopped and the panic goes on to the caller.
pub trait Host {
    /// Sends one command, a JSON object on one line, and waits for its reply's JSON. `Err`: why it couldn't be sent.
    fn call(&mut self, command: &str) -> Result<String, String>;
    /// A line of the script's log, without control characters but tabs.
    fn log(&mut self, line: &str);
}

/// Runs `source` as the body of an async function, so `await` and `return` work at its top level. Gives the JSON of what
/// it returns (`null` for undefined), or its error. `name` is what the error calls the file.
pub fn run_script(source: &str, name: &str, args: &[String], budget: Budget, host: &mut dyn Host) -> Result<String, String> {
    run_script_in(&mut Vm::open(budget)?, source, name, args, host)
}

fn run_script_in(vm: &mut Vm, source: &str, name: &str, args: &[String], host: &mut dyn Host) -> Result<String, String> {
    vm.enter(host, |vm| {
        vm.install_prelude("script", args, None)?;
        // all on the first line, so that the error's line numbers are the file's
        let shebang = if source.starts_with("#!") { "//" } else { "" };
        let script = vm.eval_script(&format!("(async () => {{\"use strict\";{shebang}{source}\n}})"), name)?;
        let promise = vm.call(&script, [])?;
        vm.run_jobs();
        let Some(result) = vm.settled(&promise)? else {
            return Err(vm.fail("the script waits for a promise that nothing will settle"));
        };
        if result.is_undefined() {
            return Ok("null".into());
        }
        let json = vm.to_json(&result)?;
        if json.is_undefined() {
            return Err(vm.fail("the script's result has no JSON form"));
        }
        match vm.text(&json, MAX_JSON_BYTES) {
            Some((json, true)) => Ok(json),
            _ => Err(vm.fail("the script's result exceeds 256 KiB")),
        }
    })
}

/// A plugin's `worker/main.js`: run once as a module, then once for each event it listens for.
pub struct Worker {
    vm: Vm,
    events: Option<Vec<String>>,
}

impl Worker {
    /// `events`: what the plugin's manifest declares, names or prefixes ending in `*`. `None`: it declares none, and hears
    /// everything it listens for. Fails when the source doesn't parse, throws or passes a limit.
    pub fn load(source: &str, name: &str, events: Option<Vec<String>>, budget: Budget, host: &mut dyn Host) -> Result<Worker, String> {
        let mut vm = Vm::open(budget)?;
        vm.enter(host, |vm| {
            vm.install_prelude("mod", &[], events.as_deref())?;
            let end = vm.eval_module(source, name, true)?.expect("it was to run");
            vm.run_jobs();
            if vm.settled(&end)?.is_none() {
                return Err(vm.fail("the worker's top level waits for a promise that nothing will settle while it loads"));
            }
            vm.drive(c"loaded", []).map(drop)
        })?;
        Ok(Worker { vm, events })
    }

    /// Runs the handlers of one event (its JSON object), and of `action` if the event is `mod.action`. Gives whether
    /// any ran, or the first error: a handler that threw or rejected, or a limit. An event that isn't declared runs none.
    pub fn dispatch(&mut self, event: &str, json: &str, action: &str, host: &mut dyn Host) -> Result<bool, String> {
        if !is_declared(self.events.as_deref(), event) {
            return Ok(false);
        }
        self.vm.enter(host, |vm| {
            let ran = vm.drive(c"dispatch", [&vm.string(event)?, &vm.parse_json(json)?, &vm.string(action)?])?;
            Ok(vm.number(&ran)? > 0)
        })
    }

    /// Whether it ran out of memory: every later event fails. Load the same source again.
    pub fn is_dead(&self) -> bool {
        self.vm.is_dead()
    }
}

/// Whether a worker gets the event: its manifest declares it, or it goes to its own plugin alone. prelude.js refuses a
/// `deck.on` for any other; this holds whatever the worker did to its engine.
pub fn is_declared(events: Option<&[String]>, event: &str) -> bool {
    let Some(events) = events else { return true };
    matches!(event, "mod.action" | "mod.exec.done") || events.iter().any(|declared| declared.strip_suffix('*').map_or(declared == event, |prefix| event.starts_with(prefix)))
}

/// Whether `source` parses as a worker and imports nothing. Runs none of it.
pub fn check_syntax(source: &str, name: &str) -> Result<(), String> {
    struct NoHost;
    impl Host for NoHost {
        fn call(&mut self, _: &str) -> Result<String, String> {
            Err("not available".into())
        }
        fn log(&mut self, _: &str) {}
    }
    Vm::open(Budget::default())?.enter(&mut NoHost, |vm| vm.eval_module(source, name, false).map(drop))
}
