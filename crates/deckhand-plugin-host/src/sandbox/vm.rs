//! One engine with its limits: every call into it, and every call out of it.
//!
//! **Jumps.** When memory runs out, guard.c leaves the engine with a `longjmp` to `dh_js_run`. Rust allows that
//! only over frames in which nothing waits to be dropped. There are just two kinds of them here:
//! - what [`Vm::engine`] runs inside `dh_js_run`: its closure is `Copy`, so it owns nothing;
//! - the engine's callbacks (`on_…`): they keep what they own in [`State`], and hold none of it while they call
//!   the engine.
//!
//! After such a jump the engine is dead. `dh_js_run` then runs nothing any more, so a value that is dropped later
//! can't touch it, and `dh_js_free` frees its memory block by block.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::time::Instant;

use deckhand_protocol::command::Command;
use serde_json::json;

use super::command;
use super::ffi::{self, Context, Guard, Raw, Runtime};
use super::{Budget, Host, Manifest, NoReply};

const PRELUDE: &str = include_str!("prelude.js");
const PRELUDE_NAME: &str = "deck:prelude";

/// Of the thread's stack. The smallest that a thread gets by default is 512 KiB (macOS).
const STACK_BYTES: usize = 256 * 1024;
/// `JS_INTERRUPT_COUNTER_INIT` in quickjs.c.
const STEPS_PER_POLL: u64 = 100;
/// A command, or a script's result.
pub const MAX_JSON_BYTES: usize = 256 * 1024;
pub const MAX_LOG_LINE: usize = 4096;
/// For each script, load or event.
pub const MAX_LOG_TOTAL: usize = 256 * 1024;
pub const MAX_ERROR_BYTES: usize = 2048;
/// Of an error's stack, before the frames that aren't the script's are left out.
const MAX_STACK_TEXT: usize = 16 * 1024;

/// Why the engine was stopped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    Steps,
    Time,
    Memory,
    /// The host panicked. The panic goes on once the engine is left.
    Panic,
}

impl Stop {
    pub fn text(self) -> &'static str {
        match self {
            Stop::Steps => "instruction budget exceeded",
            Stop::Time => "execution deadline exceeded",
            Stop::Memory => "memory limit exceeded",
            Stop::Panic => "the host failed",
        }
    }
}

/// A step didn't come to its end. Why is in [`State`]: its error, or its stop.
#[derive(Debug)]
pub struct Halt;

/// A promise rejected with no handler yet. Holds both values. What bounds their number is the engine's memory.
struct Rejection {
    promise: Raw,
    reason: Raw,
    order: usize,
}

/// What the engine's callbacks work on. They get it as a shared reference while others exist, hence the cells.
struct State {
    budget: Budget,
    /// Set while the engine runs.
    host: Cell<Option<NonNull<dyn Host>>>,
    started: Cell<Instant>,
    steps: Cell<u64>,
    /// Stays for the rest of the run, and `Memory` for good.
    stop: Cell<Option<Stop>>,
    /// The first one of the run. Never empty.
    error: RefCell<Option<String>>,
    /// By the promise's address: a script can have very many, and handling one must not search them all.
    rejected: RefCell<HashMap<u64, Rejection>>,
    rejections: Cell<usize>,
    log_bytes: Cell<usize>,
    /// What the last command came to, until it is in the engine.
    answer: RefCell<String>,
    panic: RefCell<Option<Box<dyn Any + Send>>>,
    /// prelude.js's `{loaded, dispatch}`, held for a worker's later events.
    driver: Cell<Raw>,
}

impl State {
    fn begin(&self, host: &mut dyn Host) {
        let host: NonNull<dyn Host + '_> = NonNull::from(host);
        // SAFETY: only the lifetime changes. `Vm::enter` clears it before its borrow of the host ends.
        self.host.set(Some(unsafe { std::mem::transmute::<NonNull<dyn Host + '_>, NonNull<dyn Host + 'static>>(host) }));
        self.started.set(Instant::now());
        self.steps.set(0);
        self.stop.set(None);
        self.log_bytes.set(0);
    }

    fn check_time(&self) {
        if self.stop.get().is_none() && self.started.get().elapsed() > self.budget.time {
            self.stop.set(Some(Stop::Time));
        }
    }

    fn fail(&self, why: &str) {
        let why = if why.is_empty() { "(empty exception)" } else { why };
        self.error.borrow_mut().get_or_insert_with(|| why.to_owned());
    }

    /// Runs `work` with the host. A panic of the host must not cross the engine's C frames, so it waits here.
    fn with_host<T>(&self, work: impl FnOnce(&mut dyn Host) -> T) -> Result<T, String> {
        if let Some(stop) = self.stop.get() {
            return Err(stop.text().into());
        }
        let mut host = self.host.get().expect("a script runs only inside Vm::enter");
        // SAFETY: `Vm::enter` borrows the host for as long as this is set, and nothing else uses it meanwhile: the
        // host can't call back into the engine, whose one owner is borrowed too.
        let host = unsafe { host.as_mut() };
        catch_unwind(AssertUnwindSafe(|| work(host))).map_err(|panic| {
            self.panic.replace(Some(panic));
            self.stop.set(Some(Stop::Panic));
            Stop::Panic.text().into()
        })
    }

    /// What became of a script's command, as prelude.js reads it. An error: it is too large, or the script is stopped.
    fn call(&self, command: &[u8]) -> Result<String, String> {
        if command.len() > MAX_JSON_BYTES {
            return Err("the command exceeds 256 KiB".into());
        }
        let ended = match command::read(command) {
            Ok(command) => self.send(command)?,
            Err(refusal) => Err(refusal.into()),
        };
        Ok(match ended {
            Ok(reply) => [r#"{"reply":"#, &reply, "}"].concat(),
            Err(NoReply { code, message }) => json!({ "refusal": { "code": code, "message": message } }).to_string(),
        })
    }

    fn send(&self, command: Command) -> Result<Result<String, NoReply>, String> {
        // (it asks the user, whose time to answer isn't the script's)
        let waits = matches!(command, Command::PluginPrompt(_));
        self.check_time();
        let asked = Instant::now();
        let ended = self.with_host(|host| host.call(command, self.started.get() + self.budget.time));
        if waits {
            self.started.set(self.started.get() + asked.elapsed());
        }
        self.check_time();
        ended
    }

    fn log(&self, line: &[u8]) {
        // one line, with nothing in it that a terminal would act on
        let line: String = clipped(line, MAX_LOG_LINE).chars().map(|c| if c.is_control() && c != '\t' { ' ' } else { c }).collect();
        self.log_bytes.set(self.log_bytes.get() + line.len() + 1);
        if self.log_bytes.get() <= MAX_LOG_TOTAL {
            // a host that failed has its panic kept, and a stopped script has no more to say
            let _ = self.with_host(|host| host.log(&line));
        }
    }
}

/// At most `limit` bytes of the engine's text, ending between two characters. The engine writes half a character as
/// three bytes that aren't UTF-8: each run of them is one U+FFFD.
fn clipped(text: &[u8], limit: usize) -> String {
    let mut end = text.len().min(limit);
    while end < text.len() && end > 0 && text[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    let mut out = String::with_capacity(end);
    let mut broken = false;
    for chunk in text[..end].utf8_chunks() {
        if !chunk.valid().is_empty() {
            out.push_str(chunk.valid());
            broken = false;
        }
        if !chunk.invalid().is_empty() && !broken {
            out.push(char::REPLACEMENT_CHARACTER);
            broken = true;
        }
    }
    out
}

/// `text` with the NUL at its end that the engine's parsers want.
fn terminated(text: &str) -> Vec<u8> {
    [text.as_bytes(), b"\0"].concat()
}

// ---- called by the engine ---------------------------------------------------------------------------------------
// Nothing that would have to be dropped may live in these while they call the engine: see the top.

/// # Safety
/// `js` is a context of a [`Vm`] that is alive for `'a`.
unsafe fn state_of<'a>(js: *mut Context) -> &'a State {
    // SAFETY: `Vm::open` set it to its `State`, which it keeps for longer than the engine.
    unsafe { &*ffi::JS_GetContextOpaque(js).cast::<State>() }
}

/// Every hundred steps or so, also in long built-ins and the parser. Anything but 0 stops the script, and it can't catch that.
unsafe extern "C" fn on_poll(_js: *mut Context, state: *mut c_void) -> c_int {
    // SAFETY: `Vm::open` passed its `State`, which it keeps for longer than the engine.
    let state = unsafe { &*state.cast::<State>() };
    state.steps.set(state.steps.get() + STEPS_PER_POLL);
    if state.stop.get().is_none() && state.steps.get() > state.budget.steps {
        state.stop.set(Some(Stop::Steps));
    }
    state.check_time();
    state.stop.get().is_some().into()
}

unsafe extern "C" fn on_rejection(js: *mut Context, promise: Raw, reason: Raw, handled: bool, _: *mut c_void) {
    // SAFETY: the engine calls this with its own context and values that live.
    unsafe {
        let state = state_of(js);
        if handled {
            let rejection = state.rejected.borrow_mut().remove(&promise.data);
            if let Some(Rejection { promise, reason, .. }) = rejection {
                ffi::JS_FreeValue(js, promise);
                ffi::JS_FreeValue(js, reason);
            }
        } else {
            let order = state.rejections.replace(state.rejections.get() + 1);
            let rejection = Rejection { promise: ffi::JS_DupValue(js, promise), reason: ffi::JS_DupValue(js, reason), order };
            let before = state.rejected.borrow_mut().insert(promise.data, rejection);
            assert!(before.is_none(), "a promise that is held here can't be another one, or reject twice");
        }
    }
}

/// `host.call(json)`
unsafe extern "C" fn on_call(js: *mut Context, _this: Raw, count: c_int, args: *mut Raw) -> Raw {
    // SAFETY: the engine passes its own context and `count` arguments. The text it gives stays until it is freed.
    unsafe {
        let state = state_of(js);
        let Some(command) = text_argument(count, args) else { return throw(js, new_string(js, "expected a command's JSON")) };
        let mut len = 0;
        let text = ffi::JS_ToCStringLen2(js, &mut len, command, false);
        if text.is_null() {
            return Raw::EXCEPTION;
        }
        let ok = answer(state, std::slice::from_raw_parts(text.cast(), len));
        ffi::JS_FreeCString(js, text);
        // The answer is in the engine before anything else runs there: `JS_NewError` may run the script (the value of
        // Error.stackTraceLimit), which may send the next command.
        let answer = new_string(js, &*state.answer.as_ptr());
        state.answer.take();
        if ok { answer } else { throw(js, answer) }
    }
}

/// Leaves what the command came to in `state.answer`. False: it is an error.
fn answer(state: &State, command: &[u8]) -> bool {
    let answer = state.call(command);
    let ok = answer.is_ok();
    state.answer.replace(answer.unwrap_or_else(|why| why));
    ok
}

/// `host.log(line)`
unsafe extern "C" fn on_log(js: *mut Context, _this: Raw, count: c_int, args: *mut Raw) -> Raw {
    // SAFETY: as in `on_call`.
    unsafe {
        let state = state_of(js);
        // before the engine makes a copy of the line: a full log must not cost memory
        let Some(line) = text_argument(count, args).filter(|_| state.log_bytes.get() < MAX_LOG_TOTAL) else { return Raw::UNDEFINED };
        let mut len = 0;
        let text = ffi::JS_ToCStringLen2(js, &mut len, line, false);
        if text.is_null() {
            return Raw::EXCEPTION;
        }
        state.log(std::slice::from_raw_parts(text.cast(), len));
        ffi::JS_FreeCString(js, text);
        Raw::UNDEFINED
    }
}

/// The first argument, if it is a string: turning anything else into one would run the script.
///
/// # Safety
/// `args` holds `count` values.
unsafe fn text_argument(count: c_int, args: *mut Raw) -> Option<Raw> {
    // SAFETY: there is a first one.
    (count > 0).then(|| unsafe { *args }).filter(|value| value.is_string())
}

/// # Safety
/// `js` is alive, and `text` isn't changed by the engine.
unsafe fn new_string(js: *mut Context, text: &str) -> Raw {
    // SAFETY: the engine copies `len` bytes.
    unsafe { ffi::JS_NewStringLen(js, text.as_ptr().cast(), text.len()) }
}

/// Throws an `Error`. Takes `message`.
///
/// # Safety
/// `js` is alive, and `message` is a value of it.
unsafe fn throw(js: *mut Context, message: Raw) -> Raw {
    // SAFETY: the error is new, and `JS_Throw` takes it.
    unsafe {
        let error = ffi::JS_NewError(js);
        ffi::JS_SetPropertyStr(js, error, c"message".as_ptr(), message);
        ffi::JS_Throw(js, error)
    }
}

// ---- calls into the engine --------------------------------------------------------------------------------------

/// An engine, its limits and what a run leaves for the next one.
pub struct Vm {
    guard: *mut Guard,
    js: *mut Context,
    rt: *mut Runtime,
    state: Rc<State>,
}

/// A value of the engine that is freed when it is dropped.
pub struct Owned<'vm> {
    vm: &'vm Vm,
    raw: Raw,
}

impl Owned<'_> {
    /// Gives it away: the engine, or `State`, frees it now.
    fn into_raw(self) -> Raw {
        let raw = self.raw;
        std::mem::forget(self);
        raw
    }

    pub fn is_undefined(&self) -> bool {
        self.raw.is_undefined()
    }
}

impl Drop for Owned<'_> {
    fn drop(&mut self) {
        self.vm.free(self.raw);
    }
}

impl Vm {
    /// Fails when the memory isn't enough for an empty engine.
    pub fn open(budget: Budget) -> Result<Vm, String> {
        let state = Rc::new(State {
            budget,
            host: Cell::new(None),
            started: Cell::new(Instant::now()),
            steps: Cell::new(0),
            stop: Cell::new(None),
            error: RefCell::default(),
            rejected: RefCell::default(),
            rejections: Cell::new(0),
            log_bytes: Cell::new(0),
            answer: RefCell::default(),
            panic: RefCell::default(),
            driver: Cell::new(Raw::UNDEFINED),
        });
        let data = Rc::as_ptr(&state).cast_mut().cast();
        // SAFETY: `data` lives in the `Rc` until after `dh_js_free`, and the callbacks only share it.
        unsafe {
            let guard = ffi::dh_js_new(budget.memory_bytes, STACK_BYTES, on_poll, data);
            if guard.is_null() {
                return Err(Stop::Memory.text().into());
            }
            let (js, rt) = (ffi::dh_js_context(guard), ffi::dh_js_runtime(guard));
            ffi::JS_SetContextOpaque(js, data);
            ffi::JS_SetHostPromiseRejectionTracker(rt, on_rejection, data);
            Ok(Vm { guard, js, rt, state })
        }
    }

    /// Out of memory: nothing runs in it any more.
    pub fn is_dead(&self) -> bool {
        self.state.stop.get() == Some(Stop::Memory)
    }

    /// One entry into the engine under a fresh budget: `body`, then the queued jobs, then what is still rejected.
    /// (Jobs left by a run that was stopped go before those of the next one, after its body and on its budget.) The error is never empty.
    pub fn enter<T>(&mut self, host: &mut dyn Host, body: impl FnOnce(&Vm) -> Result<T, Halt>) -> Result<T, String> {
        if self.is_dead() {
            return Err(Stop::Memory.text().into());
        }
        let state = &*self.state;
        state.begin(host);
        // SAFETY: the engine is idle. It may have run on another part of the stack before.
        unsafe { ffi::JS_UpdateStackTop(self.rt) };
        let done = body(self);
        self.run_jobs();
        self.report_rejections();
        state.check_time();
        state.host.set(None);
        let error = state.error.take();
        self.check();
        if let Some(panic) = state.panic.take() {
            resume_unwind(panic);
        }
        match (state.stop.get(), error) {
            (None, None) => Ok(done.expect("a step that halts says why")),
            (None, Some(error)) => Err(error),
            (Some(Stop::Memory), _) => Err(Stop::Memory.text().into()),
            // and where it was, when the engine could still say ("InternalError: interrupted" and its frames)
            (Some(stop), error) => Err(error.as_deref().and_then(|error| error.split_once('\n')).map_or(stop.text().into(), |(_, frames)| format!("{}\n{frames}", stop.text()))),
        }
    }

    /// What holds whenever the engine is left.
    fn check(&self) {
        let state = &*self.state;
        assert!(state.host.get().is_none(), "the host is used only while the engine runs");
        assert!(state.rejected.borrow().is_empty(), "a rejection is reported in its own run");
        assert!(state.answer.borrow().is_empty() || self.is_dead(), "an answer stays only until it is in the engine");
    }

    /// Runs `call` where running out of memory is caught. That ends the engine, and it runs nothing any more.
    /// `call` is a call into the engine or a few: nothing in it may own anything (see the top).
    fn engine<R: Copy, F: FnOnce() -> R + Copy>(&self, call: F) -> Result<R, Halt> {
        unsafe extern "C" fn run<R: Copy, F: FnOnce() -> R + Copy>(data: *mut c_void) {
            let data = data.cast::<(F, Option<R>)>();
            // SAFETY: `data` is the pair below, which nobody else uses meanwhile.
            unsafe { (*data).1 = Some(((*data).0)()) }
        }
        let mut data = (call, None);
        // SAFETY: the guard lives as long as `self`. `run` gets the types it was made for.
        if !unsafe { ffi::dh_js_run(self.guard, run::<R, F>, (&raw mut data).cast()) } {
            self.state.stop.set(Some(Stop::Memory));
            return Err(Halt);
        }
        Ok(data.1.expect("it ran to its end"))
    }

    /// The same for a call that gives a value. An exception is the run's error.
    fn value(&self, call: impl FnOnce() -> Raw + Copy) -> Result<Owned<'_>, Halt> {
        let raw = self.engine(call)?;
        if raw.is_exception() {
            return Err(self.take_exception());
        }
        Ok(Owned { vm: self, raw })
    }

    fn free(&self, raw: Raw) {
        let js = self.js;
        // SAFETY: the caller owned this one reference. Nothing is done with it when the engine is dead.
        let _ = self.engine(move || unsafe { ffi::JS_FreeValue(js, raw) });
    }

    fn pending_exception(&self) -> Result<Owned<'_>, Halt> {
        let js = self.js;
        // SAFETY: gives the exception away.
        let raw = self.engine(move || unsafe { ffi::JS_GetException(js) })?;
        Ok(Owned { vm: self, raw })
    }

    /// Makes the pending exception the run's error, unless it has one already.
    fn take_exception(&self) -> Halt {
        match self.pending_exception() {
            Ok(thrown) => self.fail_with(&thrown),
            Err(halt) => halt,
        }
    }

    /// Makes what was thrown the run's error, unless it has one already.
    fn fail_with(&self, thrown: &Owned) -> Halt {
        if self.state.error.borrow().is_none() {
            self.state.fail(&self.error_text(thrown));
        }
        Halt
    }

    pub fn fail(&self, why: &str) -> Halt {
        self.state.fail(why);
        Halt
    }

    /// "TypeError: message", and the script's own stack frames.
    fn error_text(&self, thrown: &Owned) -> String {
        let mut out = self.text(thrown, MAX_ERROR_BYTES).map_or("uncaught exception".into(), |(text, _)| text);
        let error = thrown.raw;
        // SAFETY: `thrown` holds the value. Making its text may have ended the engine, which then isn't asked.
        let is_error = self.engine(move || unsafe { ffi::JS_IsError(error) }).unwrap_or(false);
        let stack = if is_error { self.stack_text(thrown) } else { None };
        for frame in stack.iter().flat_map(|stack| stack.lines()).map(str::trim) {
            if !frame.is_empty() && !frame.contains(PRELUDE_NAME) && !frame.contains("(native)") {
                out.push_str("\n    ");
                out.push_str(frame);
            }
        }
        clipped(out.as_bytes(), MAX_ERROR_BYTES)
    }

    fn stack_text(&self, thrown: &Owned) -> Option<String> {
        let (js, error) = (self.js, thrown.raw);
        // SAFETY: `thrown` holds the object.
        let raw = self.engine(move || unsafe { ffi::JS_GetPropertyStr(js, error, c"stack".as_ptr()) }).ok()?;
        if raw.is_exception() {
            self.pending_exception().ok()?; // the script's own `stack` threw: the error is still `thrown`
            return None;
        }
        let stack = Owned { vm: self, raw };
        if stack.raw.is_string() { self.text(&stack, MAX_STACK_TEXT).map(|(text, _)| text) } else { None }
    }

    /// The value as text: its first `limit` bytes, so that no more is ever copied, and whether that is all of it.
    /// `None`: it has no text, or making it threw.
    pub fn text(&self, value: &Owned, limit: usize) -> Option<(String, bool)> {
        let (js, raw) = (self.js, value.raw);
        let (text, len) = self
            .engine(move || {
                let mut len = 0;
                // SAFETY: `value` holds the value.
                let text = unsafe { ffi::JS_ToCStringLen2(js, &mut len, raw, false) };
                (text, len)
            })
            .ok()?;
        if text.is_null() {
            self.pending_exception().ok()?;
            return None;
        }
        // SAFETY: the engine gave `len` bytes, which stay until they are freed below.
        let out = clipped(unsafe { std::slice::from_raw_parts(text.cast(), len) }, limit);
        // SAFETY: freed once.
        let _ = self.engine(move || unsafe { ffi::JS_FreeCString(js, text) });
        Some((out, len <= limit))
    }

    /// Runs the promise jobs that the script queued, until none is left or it is stopped.
    pub fn run_jobs(&self) {
        let rt = self.rt;
        while self.state.stop.get().is_none() {
            // SAFETY: the engine writes the job's context, always the one there is.
            match self.engine(move || unsafe { ffi::JS_ExecutePendingJob(rt, &mut ptr::null_mut()) }) {
                Ok(0) => return,
                Ok(ran) if ran < 0 => _ = self.take_exception(),
                _ => {}
            }
        }
    }

    /// The first rejection that nothing handled is the run's error, unless it has one already.
    fn report_rejections(&self) {
        if self.state.stop.get().is_none() {
            let first = self.state.rejected.borrow().values().min_by_key(|rejection| rejection.order).map(|rejection| rejection.reason);
            if let Some(reason) = first {
                let js = self.js;
                // SAFETY: the table holds it until here. Its text may run the script, which may handle it.
                let _ = self.value(move || unsafe { ffi::JS_DupValue(js, reason) }).map(|reason| self.fail_with(&reason));
            }
        }
        self.drop_rejections();
    }

    fn drop_rejections(&self) {
        for Rejection { promise, reason, .. } in self.state.rejected.take().into_values() {
            self.free(promise);
            self.free(reason);
        }
    }

    /// Compiles `source`, and runs it if it is a script.
    fn eval(&self, source: &str, name: &str, flags: c_int) -> Result<Owned<'_>, Halt> {
        let (js, text, name) = (self.js, terminated(source), terminated(name));
        let (text, len, name) = (text.as_ptr().cast(), source.len(), name.as_ptr().cast());
        // SAFETY: both texts end with a NUL and stay until the call is over.
        self.value(move || unsafe { ffi::JS_Eval(js, text, len, name, flags) })
    }

    pub fn eval_script(&self, source: &str, name: &str) -> Result<Owned<'_>, Halt> {
        self.eval(source, name, ffi::EVAL_SCRIPT)
    }

    /// Parses a module and finds what it imports, which is an error: there is no loader. `run`: runs it too, and gives
    /// the promise of its end.
    pub fn eval_module(&self, source: &str, name: &str, run: bool) -> Result<Option<Owned<'_>>, Halt> {
        let js = self.js;
        // not freed here: it belongs to its context
        let module = self.eval(source, name, ffi::EVAL_PARSE_MODULE)?.into_raw();
        // SAFETY: it only looks at the module.
        if self.engine(move || unsafe { ffi::JS_ResolveModule(js, module) })? != 0 {
            return Err(self.take_exception());
        }
        if !run {
            return Ok(None);
        }
        // SAFETY: gives the module to the engine.
        self.value(move || unsafe { ffi::JS_EvalFunction(js, module) }).map(Some)
    }

    pub fn call<const N: usize>(&self, function: &Owned, args: [&Owned; N]) -> Result<Owned<'_>, Halt> {
        let (js, function, args) = (self.js, function.raw, args.map(|arg| arg.raw));
        self.value(move || {
            let mut args = args;
            // SAFETY: the caller holds the function and every argument, and the engine takes none of them.
            unsafe { ffi::JS_Call(js, function, Raw::UNDEFINED, N as c_int, args.as_mut_ptr()) }
        })
    }

    pub fn string(&self, text: &str) -> Result<Owned<'_>, Halt> {
        let js = self.js;
        // SAFETY: the engine copies it.
        self.value(move || unsafe { new_string(js, text) })
    }

    pub fn parse_json(&self, json: &str) -> Result<Owned<'_>, Halt> {
        let (js, text, len) = (self.js, terminated(json), json.len());
        let text = text.as_ptr().cast();
        // SAFETY: the text ends with a NUL and stays until the call is over.
        self.value(move || unsafe { ffi::JS_ParseJSON(js, text, len, c"json".as_ptr()) })
    }

    /// The value's JSON, or undefined.
    pub fn to_json(&self, value: &Owned) -> Result<Owned<'_>, Halt> {
        let (js, raw) = (self.js, value.raw);
        // SAFETY: `value` holds it.
        self.value(move || unsafe { ffi::JS_JSONStringify(js, raw, Raw::UNDEFINED, Raw::UNDEFINED) })
    }

    /// What the promise came to, `None` while it waits. A rejection is the run's error.
    pub fn settled(&self, promise: &Owned) -> Result<Option<Owned<'_>>, Halt> {
        let (js, raw) = (self.js, promise.raw);
        // SAFETY: `promise` holds it, for both calls.
        let state = self.engine(move || unsafe { ffi::JS_PromiseState(js, raw) })?;
        if state == ffi::PROMISE_PENDING {
            return Ok(None);
        }
        // SAFETY: see above.
        let result = self.value(move || unsafe { ffi::JS_PromiseResult(js, raw) })?;
        if state == ffi::PROMISE_FULFILLED { Ok(Some(result)) } else { Err(self.fail_with(&result)) }
    }

    /// Installs prelude.js: the `deck` global, and its driver for [`Vm::drive`]. Without a `manifest` it is a script.
    pub fn install_prelude(&self, args: &[String], manifest: Option<&Manifest>) -> Result<(), Halt> {
        let js = self.js;
        let prelude = self.eval_script(PRELUDE, PRELUDE_NAME)?;
        // SAFETY: a new object, or an exception.
        let host = self.value(move || unsafe { ffi::JS_NewObject(js) })?;
        self.add_function(&host, c"call", on_call)?;
        self.add_function(&host, c"log", on_log)?;
        let (events, handlers) = manifest.map_or((None, &[][..]), |it| (it.events.as_deref(), &it.handlers));
        let mode = if manifest.is_some() { "worker" } else { "script" };
        let options = self.parse_json(&json!({ "mode": mode, "args": args, "events": events, "handlers": handlers }).to_string())?;
        self.state.driver.set(self.call(&prelude, [&host, &options])?.into_raw());
        Ok(())
    }

    fn add_function(&self, object: &Owned, name: &'static CStr, function: ffi::Function) -> Result<(), Halt> {
        let (js, object) = (self.js, object.raw);
        // SAFETY: the function has the signature of its kind (0), and the object takes it.
        let set = self.engine(move || unsafe { ffi::JS_SetPropertyStr(js, object, name.as_ptr(), ffi::JS_NewCFunction2(js, function, name.as_ptr(), 1, 0, 0)) })?;
        if set < 0 { Err(self.take_exception()) } else { Ok(()) }
    }

    /// Calls a function of prelude.js's driver.
    pub fn drive<const N: usize>(&self, function: &'static CStr, args: [&Owned; N]) -> Result<Owned<'_>, Halt> {
        let (js, driver) = (self.js, self.state.driver.get());
        // SAFETY: `State` holds the driver until the engine is freed.
        let function = self.value(move || unsafe { ffi::JS_GetPropertyStr(js, driver, function.as_ptr()) })?;
        self.call(&function, args)
    }

    pub fn number(&self, value: &Owned) -> Result<i32, Halt> {
        let (js, raw) = (self.js, value.raw);
        let (failed, number) = self.engine(move || {
            let mut number = 0;
            // SAFETY: `value` holds it.
            let failed = unsafe { ffi::JS_ToInt32(js, &mut number, raw) } < 0;
            (failed, number)
        })?;
        if failed { Err(self.take_exception()) } else { Ok(number) }
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        self.drop_rejections();
        self.free(self.state.driver.get());
        let dead = self.is_dead();
        // SAFETY: freed once, and no `Owned` is left, since each borrows this.
        let leaked = unsafe { ffi::dh_js_free(self.guard) };
        // The memory is free now either way, so a release build goes on.
        debug_assert!(leaked == 0 || dead, "the engine left {leaked} bytes");
    }
}

#[cfg(test)]
impl Vm {
    pub fn steps(&self) -> u64 {
        self.state.steps.get()
    }

    /// The most the engine held at once.
    pub fn peak_bytes(&self) -> usize {
        // SAFETY: the guard lives as long as `self`.
        unsafe { ffi::dh_js_peak(self.guard) }
    }
}
