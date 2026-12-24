//! Plays a scene script (`DECKHAND_SCRIPT=FILE`, `tests/scripts/*.txt`) in the window: the Odin
//! window's `src/autotest.odin`, whose header describes every step. Test builds only.
//!
//! [`Driver`] owns the script's order, waits, retries, commands, variables, counts and log.
//! Everything that is the window's goes through [`ScriptHost`]. [`Driver::tick`] never blocks: it
//! runs steps until one has to wait and says when to call it again; [`spawn`] does that on GPUI's
//! foreground executor. Without a script there is no driver, so nothing is ever scheduled.
//!
//! A node's KEYPATH names elements by their ids from the outside in, `a/b`; `row:*` is any id that starts
//! with that. The last part may be what a screen reader says of it instead, in quotes: `sessions/"Alpha*"`.
//!
//! The log lines are what the scene runner reads: `ASSERT FAILED` or `TIMEOUT` for every failure,
//! `done: N asserts, M failed` at the end. Exit status: 0, or 1 if anything failed.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use deckhand_core_client::env::{Env, Hook};
use gpui_kit::{App, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, Task, point, px};
use serde_json::Value;

/// How long a step waits for the element it clicks.
const ELEMENT_WAIT: Duration = Duration::from_secs(5);
/// How long the core may take to answer a command, and then to finish a long-running one (or the
/// command's own `timeout_ms` and [`FINISH_MARGIN`], when that is longer).
const RESULT_WAIT: Duration = Duration::from_secs(10);
const FINISH_WAIT: Duration = Duration::from_secs(120);
const FINISH_MARGIN: Duration = Duration::from_secs(10);
/// A shot is taken once the raised window drew this many frames and this long passed, and after
/// `SHOT_MAX` anyway.
const SHOT_FRAMES: u64 = 3;
const SHOT_MIN: Duration = Duration::from_millis(150);
const SHOT_MAX: Duration = Duration::from_secs(1);
const RERUN_PAUSE: Duration = Duration::from_millis(100);
/// Between two looks at something a step waits for.
const FRAME: Duration = Duration::from_millis(16);

// ---- the script ----

#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    /// From 1.
    pub number: usize,
    pub text: String,
    pub step: Step,
}

/// A line, parsed. Text that may hold variables (`$tab`) is kept as written.
#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Wait(Duration),
    Eventually(Duration),
    WaitFor {
        text: String,
        timeout: Duration,
    },
    WaitState {
        path: String,
        want: String,
        timeout: Duration,
    },
    WaitResult {
        path: String,
        want: String,
        timeout: Duration,
    },
    WaitExit(Duration),
    Command {
        caller: ScriptCaller,
        json: String,
        background: bool,
    },
    AwaitBackground(Duration),
    Key {
        name: String,
        modifiers: Modifiers,
    },
    Type(String),
    Paste(String),
    Click {
        at: Point<Pixels>,
        count: usize,
    },
    Drag {
        from: Point<Pixels>,
        to: Point<Pixels>,
        shift: bool,
        held: bool,
    },
    Scroll {
        dy: f32,
        at: Point<Pixels>,
    },
    Node {
        gesture: Gesture,
        target: String,
    },
    ScrollNode {
        target: String,
        dy: f32,
    },
    /// An `assert_*` or `hittest`: what `eventually` tries again.
    Check {
        verb: String,
        rest: String,
    },
    Shot(String),
    ReplaceInFile(String),
    ResultFile(String),
    StateJson(String),
    Dump(String),
    ViewFile {
        selector: String,
        name: String,
    },
    Quit {
        /// `quit_window`: a separate core runs on.
        keep_core: bool,
    },
    /// Any other step: the window's own ([`ScriptHost::step`]).
    Host {
        verb: String,
        rest: String,
    },
    /// A line that cannot be read. It fails when it is reached, as the Odin window's does.
    Bad(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gesture {
    Click,
    DoubleClick,
    RightClick,
    Hover,
}

/// Who a script's command comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptCaller {
    /// `command`
    Script,
    /// `ui_command`: the user.
    Ui,
    /// `control_command`: an agent with a control token.
    Control,
    /// `pi_command`: the first tab of the session on screen.
    Panel(u64),
}

/// Blank lines and `#` comments are left out.
pub fn parse(source: &str) -> Vec<Line> {
    let lines = source.lines().enumerate().map(|(i, text)| (i + 1, text.trim()));
    lines.filter(|(_, text)| !text.is_empty() && !text.starts_with('#')).map(|(number, text)| Line { number, text: text.to_string(), step: parse_step(text) }).collect()
}

fn parse_step(text: &str) -> Step {
    let (verb, rest) = split(text);
    step_of(verb, rest).unwrap_or_else(|| Step::Bad(format!("cannot read {text:?}")))
}

/// A node's key path and what follows it. Its last part may be a label in quotes, spaces and all.
pub fn split_path(text: &str) -> (&str, &str) {
    let text = text.trim();
    let space = text.find(' ').unwrap_or(text.len());
    let end = match text.find('"').filter(|at| *at < space) {
        Some(at) => text[at + 1..].find('"').map_or(text.len(), |n| at + n + 2),
        None => space,
    };
    (&text[..end], text[end..].trim_start())
}

/// The first word and what follows it.
fn split(text: &str) -> (&str, &str) {
    text.split_once(' ').unwrap_or((text, ""))
}

fn step_of(verb: &str, rest: &str) -> Option<Step> {
    let args: Vec<&str> = rest.split_whitespace().collect();
    let num = |i: usize| -> Option<f32> { args.get(i)?.parse().ok() };
    let at = |i: usize| -> Option<Point<Pixels>> { Some(point(px(num(i)?), px(num(i + 1)?))) };
    let ms = |text: &str| text.parse::<f32>().ok().filter(|ms| ms.is_finite() && *ms >= 0.).map(|ms| Duration::from_secs_f32(ms / 1000.));
    let ms_or = |default: u64| if args.is_empty() { Some(Duration::from_millis(default)) } else { ms(args[0]) };
    // MS PATH VALUE
    let timed = || {
        let (time, pair) = split(rest);
        let (path, want) = split(pair.trim());
        Some((ms(time)?, path.to_string(), want.to_string())).filter(|(_, path, _)| !path.is_empty())
    };
    let command = |caller, background| Some(Step::Command { caller, json: rest.to_string(), background });
    let node = |gesture| (!args.is_empty()).then(|| Step::Node { gesture, target: rest.to_string() });
    match verb {
        "wait" => Some(Step::Wait(ms(rest.trim())?)),
        "eventually" => Some(Step::Eventually(ms_or(10_000)?)),
        "waitfor" => {
            let (text, timeout) = match rest.rsplit_once(' ').and_then(|(text, last)| Some((text, ms(last)?))) {
                Some((text, timeout)) if !text.is_empty() => (text, timeout),
                _ => (rest, Duration::from_secs(30)),
            };
            Some(Step::WaitFor { text: text.to_string(), timeout })
        }
        "waitstate" => timed().map(|(timeout, path, want)| Step::WaitState { path, want, timeout }),
        "waitresult" => timed().map(|(timeout, path, want)| Step::WaitResult { path, want, timeout }),
        "waitexit" => Some(Step::WaitExit(ms_or(60_000)?)),
        "command" => command(ScriptCaller::Script, false),
        "ui_command" => command(ScriptCaller::Ui, false),
        "control_command" => command(ScriptCaller::Control, false),
        // whose tab it is, is known when it runs
        "pi_command" => command(ScriptCaller::Panel(0), false),
        "pi_command_bg" => command(ScriptCaller::Panel(0), true),
        "await_bg" => Some(Step::AwaitBackground(ms(args.first()?)?)),
        "key" => {
            let mut modifiers = Modifiers::default();
            for word in &args[1.min(args.len())..] {
                match *word {
                    "shift" => modifiers.shift = true,
                    "ctrl" => modifiers.control = true,
                    "alt" => modifiers.alt = true,
                    "cmd" => modifiers.platform = true,
                    _ => {}
                }
            }
            Some(Step::Key { name: args.first()?.to_string(), modifiers })
        }
        "type" => Some(Step::Type(rest.to_string())),
        "paste" => Some(Step::Paste(rest.replace("\\n", "\n"))),
        "click" => Some(Step::Click { at: at(0)?, count: 1 }),
        "clicks" => Some(Step::Click { at: at(1)?, count: num(0)? as usize }),
        "drag" => Some(Step::Drag { from: at(0)?, to: at(2)?, shift: args.get(4) == Some(&"shift"), held: args.last() == Some(&"held") }),
        "scroll" => Some(Step::Scroll { dy: num(0)?, at: at(1)? }),
        "clicknode" => node(Gesture::Click),
        "dblclicknode" => node(Gesture::DoubleClick),
        "rclicknode" => node(Gesture::RightClick),
        "hovernode" => node(Gesture::Hover),
        "scrollnode" => Some(Step::ScrollNode { target: args.first()?.to_string(), dy: num(1)? }),
        "shot" => Some(Step::Shot(args.first()?.to_string())),
        "replace_in_file" => Some(Step::ReplaceInFile(rest.to_string())),
        "result_file" => Some(Step::ResultFile(args.first()?.to_string())),
        "state_json" => Some(Step::StateJson(args.first()?.to_string())),
        "dump" => Some(Step::Dump(args.first()?.to_string())),
        "view_file" => Some(Step::ViewFile { selector: args.first()?.to_string(), name: args.get(1)?.to_string() }),
        "app_open" => {
            let mut argv: Vec<String> = args.iter().map(ToString::to_string).collect();
            let program = argv.first_mut()?;
            if program.contains('/') {
                *program = std::env::current_dir().ok()?.join(&*program).display().to_string();
            }
            Some(Step::Command { caller: ScriptCaller::Script, json: serde_json::json!({ "type": "new_app_tab", "argv": argv }).to_string(), background: false })
        }
        // the user's: an agent opens no files
        "web_open" => {
            let url = if rest.contains("://") { rest.to_string() } else { format!("file://$cwd/{rest}") };
            Some(Step::Command { caller: ScriptCaller::Ui, json: format!(r#"{{"type":"browser_open","session":$session,"url":"{url}"}}"#), background: false })
        }
        "quit" => Some(Step::Quit { keep_core: false }),
        "quit_window" => Some(Step::Quit { keep_core: true }),
        _ if is_check(verb) => Some(Step::Check { verb: verb.into(), rest: rest.into() }),
        _ => Some(Step::Host { verb: verb.into(), rest: rest.into() }),
    }
}

/// `script_is_check`. The app-tab asserts (`assert_app_log`...) are steps: `eventually` does not cover them.
fn is_check(verb: &str) -> bool {
    let name = verb.strip_prefix("assert_").unwrap_or("");
    let tested = name.strip_prefix("not_").unwrap_or(name);
    matches!(verb, "hittest" | "web_assert" | "page_assert" | "annot_assert" | "agent_assert")
        || matches!(tested, "file" | "drawn" | "md" | "files" | "screen") // assert_not_* too
        || matches!(
            name,
            "image_textures" | "opened" | "menurows" | "revealed" | "toast" | "clipboard" | "notice" | "rows" | "link" | "drawn_selection" | "selection" | "pane_selection"
                | "pane_cols" | "in_window" | "under" | "window" | "menu" | "state" | "view" | "result" | "finished" | "ui_diag" | "tip" | "node" | "no_node" | "palette" | "focused" | "shot_pixel"
        )
}

/// The window's steps that act where the last layout put something: they wait for a frame drawn
/// after the last input.
fn reads_layout(step: &Step) -> bool {
    match step {
        Step::Node { .. } | Step::ScrollNode { .. } => true,
        Step::Host { verb, .. } => matches!(verb.as_str(), "clickid" | "rclickid" | "hover" | "dragid" | "clickmenu" | "clickmd" | "clicktext" | "dragnode" | "dropnode" | "divider" | "sweep"),
        _ => false,
    }
}

/// Steps after which what is laid out may be out of date.
fn is_input(step: &Step) -> bool {
    match step {
        Step::Key { .. } | Step::Type(_) | Step::Paste(_) | Step::Click { .. } | Step::Drag { .. } | Step::Scroll { .. } | Step::Node { .. } | Step::ScrollNode { .. } | Step::Command { .. } => true,
        Step::Host { verb, .. } => {
            reads_layout(step)
                || matches!(
                    verb.as_str(),
                    "clickcell"
                        | "mousecell"
                        | "drop"
                        | "menu"
                        | "menu_key"
                        | "ime_press"
                        | "ime_mark"
                        | "ime_commit"
                        | "ime_key"
                        | "resize"
                        | "window"
                        | "system_appearance"
                        | "toast_clear"
                        | "jobs_ui"
                        | "jobs_clock"
                        | "window_active"
                        | "copy"
                )
        }
        _ => false,
    }
}

/// The key a script's name means, in GPUI's names. Letters and digits are themselves.
fn key_named(name: &str) -> Option<&str> {
    Some(match name {
        "enter" | "tab" | "backspace" | "escape" | "up" | "down" | "left" | "right" | "pageup" | "pagedown" | "home" | "end" | "space" | "delete" | "f1" | "f2" | "f5" | "f12" => name,
        "comma" => ",",
        "slash" => "/",
        "period" => ".",
        "semicolon" => ";",
        "quote" => "'",
        "lbracket" => "[",
        "rbracket" => "]",
        "backslash" => "\\",
        "equal" => "=",
        "minus" => "-",
        "grave" => "`",
        _ if matches!(name.as_bytes(), [b'a'..=b'z' | b'0'..=b'9']) => name,
        _ => return None,
    })
}

/// The value at a dotted path, as text: strings bare, `#` the length of the list before it.
pub fn json_path(value: Option<&Value>, path: &str) -> String {
    let Some(mut v) = value else { return "<invalid json>".into() };
    for part in path.split('.') {
        let next = match v {
            Value::Array(list) if part == "#" => return list.len().to_string(),
            Value::Object(map) if part == "#" => return map.len().to_string(),
            _ if part == "#" => return "<not a list>".into(),
            Value::Object(map) => map.get(part),
            Value::Array(list) => part.parse::<usize>().ok().and_then(|i| list.get(i)),
            _ => None,
        };
        let Some(next) = next else { return "<missing>".into() };
        v = next;
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_f64() => n.as_f64().unwrap_or_default().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        Value::Array(_) | Value::Object(_) => "<object>".into(),
    }
}

// ---- the window ----

/// Where a script's click on a node lands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NodePoint {
    pub at: Point<Pixels>,
    /// It shows, and takes a click, only once the pointer is on it.
    pub veiled: bool,
}

#[allow(dead_code)] // the real window has none of the later ones yet
pub enum HostStep {
    Done,
    /// Done, and it was an assertion that held.
    Held,
    /// Its element is not laid out yet, and why: tried again for up to 5 s, then failed.
    Missing(String),
    /// Still waiting for something of its own: call it again next frame. It keeps its own deadline.
    Again,
    Failed(String),
    Unknown,
}

/// The window a script plays in. A KEYPATH and its Nth match are the Odin window's
/// (`src/autotest.odin`, "the live Lua tree"). A click, key or paste must go the way a real one does.
pub trait ScriptHost {
    /// The clock of the executor that runs [`spawn`].
    fn now(&self) -> Instant;
    fn log(&mut self, line: &str) {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        println!("[autotest {:.3}] {line}", since.as_secs_f64());
    }
    /// Frames the window drew so far.
    fn frames_drawn(&self) -> u64;
    /// Has the window draw one more.
    fn request_frame(&mut self);

    /// `get_state`'s data, with what the steps before did in it.
    fn state(&mut self) -> Value;
    /// The view the window has of the core's under this selector, as the core wrote it.
    fn view(&mut self, selector: &str) -> Option<String>;
    /// The visible text of the terminal with the keyboard.
    fn screen_text(&mut self) -> String;
    /// Every text the last frame drew.
    fn drawn_texts(&mut self) -> Vec<String>;
    /// The texts under the Nth node laid out at KEYPATH, `|`-joined; `None` without such a node.
    /// `assert_node` reads both that and no text as `-`.
    fn node_texts(&mut self, keypath: &str, nth: usize) -> Option<String>;
    /// Its centre, when a click there reaches it; else why not.
    fn node_point(&mut self, keypath: &str, nth: usize) -> Result<NodePoint, String>;
    /// Whether a right click there would open a menu of the system's: that one stands on the user's own
    /// screen, though the window is out of sight, and waits for them.
    fn has_system_menu(&mut self, _at: Point<Pixels>) -> bool {
        false
    }
    /// A variable the state does not hold: `datadir`, `projrow0`...
    fn var(&mut self, _name: &str) -> Option<String> {
        None
    }
    /// Whether the shown tab's process runs.
    fn child_running(&mut self) -> bool;

    fn key(&mut self, keystroke: Keystroke);
    fn event(&mut self, event: PlatformInput);
    /// ⌘V of `text`, never the system's pasteboard.
    fn paste(&mut self, text: &str);

    /// Sends the core a command as `caller`; the id its result comes under.
    fn submit(&mut self, caller: ScriptCaller, command: &Value) -> u64;
    /// Its result (`write_result`'s JSON), once it came.
    fn take_result(&mut self, id: u64) -> Option<Value>;
    /// A pending one's finished result, once it came: before its result was taken, too.
    fn take_finished(&mut self, id: u64) -> Option<Value>;

    /// Brings the window forward for a shot, without the focus.
    fn raise(&mut self) {}
    fn capture(&mut self, png: &Path) -> Result<(), String>;

    /// A check the driver does not make itself: what it found, or what is wrong. `None`: not one
    /// this window has.
    fn check(&mut self, _verb: &str, _rest: &str) -> Option<Result<String, String>> {
        None
    }
    fn step(&mut self, _verb: &str, _rest: &str) -> HostStep {
        HostStep::Unknown
    }
}

// ---- the run ----

/// When to call [`Driver::tick`] again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Next {
    /// After the next frame.
    Frame,
    At(Instant),
    /// Once what this turn did has gone its way: GPUI puts off much of it (a command that a key sends) to
    /// the end of the turn.
    Turn,
    /// Never: the script asks the window to quit with this exit status, without confirmation.
    Quit {
        status: i32,
        keep_core: bool,
    },
    /// Never: the script ended without a `quit`. The window stays.
    End,
}

enum Wait {
    Until(Instant),
    Text { text: String, until: Instant },
    State { path: String, want: String, until: Instant },
    Exit { until: Instant },
    Result { id: u64, background: bool, finish: Duration, until: Instant },
    Finished { id: u64, until: Instant },
    Shot { name: String, frames: u64, since: Instant },
}

/// How a step went.
enum Ran {
    Done,
    /// It waits: `Driver::wait` says for what.
    Waits,
    /// The same line again.
    Again,
    /// Its element is not there, and why.
    Missing(String),
    Failed(String),
    Quit {
        keep_core: bool,
    },
}

pub struct Driver {
    path: PathBuf,
    lines: Vec<Line>,
    /// `result_file`, `state_json` and shots go to `build/` in it.
    out: PathBuf,
    fail_fast: bool,
    step_file: Option<PathBuf>,
    next: usize,
    /// The line at `next` was started already.
    retrying: bool,
    /// ...and its element is waited for until then.
    element_until: Option<Instant>,
    eventually_until: Option<Instant>,
    wait: Option<Wait>,
    /// The last `command` line, which `waitresult` runs again, and when that gives up.
    command_line: Option<usize>,
    rerun_until: Option<(usize, Instant)>,
    /// The last input: its text, and the frames drawn before it.
    input: Option<(String, u64)>,
    background: Option<u64>,
    background_until: Option<Instant>,
    last_result: Option<Value>,
    last_finished: Option<Value>,
    last_created: u64,
    prev_created: u64,
    last_token: String,
    asserts: usize,
    failures: usize,
    stopped: Option<Next>,
}

impl Driver {
    /// The script the environment names; `None` without one, or when it cannot be read.
    pub fn from_env(env: &Env) -> Option<Self> {
        let path = env.hook_lookup(Hook::Script).filter(|path| !path.is_empty())?;
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(e) => {
                eprintln!("autotest: cannot read {path}: {e}");
                return None;
            }
        };
        let mut driver = Self::new(path, &source);
        driver.fail_fast = env.get("DECKHAND_SCRIPT_FAIL_FAST").as_deref() == Some("1");
        driver.step_file = env.get("DECKHAND_SCRIPT_STEP").filter(|file| !file.is_empty()).map(PathBuf::from);
        Some(driver)
    }

    pub fn new(path: impl Into<PathBuf>, source: &str) -> Self {
        Self {
            path: path.into(),
            lines: parse(source),
            out: PathBuf::new(),
            fail_fast: false,
            step_file: None,
            next: 0,
            retrying: false,
            element_until: None,
            eventually_until: None,
            wait: None,
            command_line: None,
            rerun_until: None,
            input: None,
            background: None,
            background_until: None,
            last_result: None,
            last_finished: None,
            last_created: 0,
            prev_created: 0,
            last_token: String::new(),
            asserts: 0,
            failures: 0,
            stopped: None,
        }
    }

    /// Runs steps until one has to wait, or the script is over.
    pub fn tick(&mut self, host: &mut dyn ScriptHost) -> Next {
        loop {
            if let Some(stopped) = self.stopped {
                return stopped;
            }
            if let Some(wait) = self.wait.take()
                && let Some(next) = self.go_on_waiting(wait, host)
            {
                return next;
            }
            if self.stopped.is_some() {
                continue;
            }
            let Some(line) = self.lines.get(self.next).cloned() else {
                self.stopped = Some(Next::End);
                continue;
            };
            if !std::mem::replace(&mut self.retrying, true) {
                host.log(&line.text);
                self.element_until = None;
                self.write_step(&line, "");
            }
            let mut ran = self.run(&line, host);
            if let Ran::Missing(why) = ran {
                let now = host.now();
                ran = if now < *self.element_until.get_or_insert(now + ELEMENT_WAIT) { Ran::Again } else { Ran::Failed(why) };
            }
            if let Ran::Again = ran {
                host.request_frame();
                return Next::Frame;
            }
            // but for `waitresult`, which moved back to its command
            self.retrying = self.lines[self.next].number != line.number;
            if !self.retrying {
                self.next += 1;
            }
            match ran {
                Ran::Failed(why) => self.fail(&line, &why, host),
                Ran::Quit { keep_core } => {
                    host.log(&format!("done: {} asserts, {} failed", self.asserts, self.failures));
                    self.stopped = Some(self.quit(keep_core));
                }
                Ran::Done => return Next::Turn,
                Ran::Waits | Ran::Again | Ran::Missing(_) => {}
            }
        }
    }

    fn quit(&self, keep_core: bool) -> Next {
        Next::Quit { status: i32::from(self.failures > 0), keep_core }
    }

    /// Counts a failure and logs it with a marker the scene runner looks for. With fail-fast it
    /// ends the script, without a `done:` line: that means a script that ran to its end.
    fn fail(&mut self, line: &Line, why: &str, host: &mut dyn ScriptHost) {
        self.failures += 1;
        let marked = why.starts_with("ASSERT FAILED") || why.starts_with("TIMEOUT");
        host.log(&if marked { why.to_string() } else { format!("ASSERT FAILED {why}") });
        if self.fail_fast {
            let (path, text) = (self.path.display(), &line.text);
            host.log(&format!("ASSERT FAILED (stopped at line {} of {path}; fail fast): {text} ({} asserts, {} failed)", line.number, self.asserts, self.failures));
            self.write_step(line, "   (failed; stopped)");
            self.wait = None;
            self.stopped = Some(self.quit(false));
        }
    }

    /// Where a run that hangs or is killed was.
    fn write_step(&self, line: &Line, note: &str) {
        if let Some(file) = &self.step_file {
            fs::write(file, format!("{}:{}: {}{note}\n", self.path.display(), line.number, line.text)).ok();
        }
    }

    /// What the step before waits for: when to look again, or `None` once it is over.
    fn go_on_waiting(&mut self, wait: Wait, host: &mut dyn ScriptHost) -> Option<Next> {
        let now = host.now();
        let failed = match &wait {
            Wait::Until(until) if now < *until => {
                let until = *until;
                self.wait = Some(wait);
                return Some(Next::At(until));
            }
            Wait::Until(_) => None,
            Wait::Text { text, until } => {
                if host.screen_text().contains(text.as_str()) {
                    host.log(&format!("found {text}"));
                    None
                } else if now >= *until {
                    Some(format!("TIMEOUT waiting for {text}"))
                } else {
                    return self.look_again(wait);
                }
            }
            Wait::State { path, want, until } => {
                let got = json_path(Some(&host.state()), path);
                if got == *want {
                    host.log(&format!("state reached: {path} = {got}"));
                    // the frame that lays it out comes before the next step reads the layout
                    self.input = Some((String::new(), host.frames_drawn()));
                    None
                } else if now >= *until {
                    Some(format!("TIMEOUT waiting for {path} = {want:?} (got {got:?})"))
                } else {
                    return self.look_again(wait);
                }
            }
            Wait::Exit { until } => {
                let running = host.child_running();
                if running && now < *until {
                    return self.look_again(wait);
                }
                host.log(&format!("child exited: {}", !running));
                None
            }
            Wait::Result { id, background, finish, until } => match host.take_result(*id) {
                Some(result) => {
                    self.take_result(*id, result, *background, *finish, host);
                    None
                }
                None if now >= *until => Some(format!("TIMEOUT waiting for the result of request {id} ({RESULT_WAIT:?})")),
                None => return self.look_again(wait),
            },
            Wait::Finished { id, until } => match host.take_finished(*id) {
                Some(result) => {
                    self.take_finished(*id, result, host);
                    None
                }
                None if now >= *until => Some(format!("TIMEOUT waiting for request {id} to finish")),
                None => return self.look_again(wait),
            },
            Wait::Shot { name, frames, since } => {
                let waited = now.duration_since(*since);
                let drawn = host.frames_drawn() >= frames + SHOT_FRAMES && waited >= SHOT_MIN;
                if !drawn && waited < SHOT_MAX {
                    host.request_frame();
                    return self.look_again(wait);
                }
                self.shoot(name, host).err()
            }
        };
        if let Some(why) = failed {
            // the line that started the wait
            let line = self.lines[self.next - 1].clone();
            self.fail(&line, &why, host);
        } else if self.wait.is_some() {
            // a result that is pending: now its finish
            return Some(Next::Frame);
        }
        None
    }

    fn look_again(&mut self, wait: Wait) -> Option<Next> {
        self.wait = Some(wait);
        Some(Next::Frame)
    }

    fn take_result(&mut self, id: u64, result: Value, background: bool, finish: Duration, host: &mut dyn ScriptHost) {
        host.log(&format!("result {id} {result}"));
        if let Some(created) = result["created_id"].as_u64().filter(|id| *id != 0) {
            self.prev_created = std::mem::replace(&mut self.last_created, created);
        }
        if let Some(token) = result.pointer("/needs_confirmation/token").and_then(Value::as_str) {
            self.last_token = token.to_string();
        }
        if result["pending"] == true {
            if background {
                (self.background, self.background_until) = (Some(id), None);
            } else {
                self.wait = Some(Wait::Finished { id, until: host.now() + finish });
            }
        }
        self.last_result = Some(result);
    }

    fn take_finished(&mut self, id: u64, result: Value, host: &mut dyn ScriptHost) {
        host.log(&format!("finished {id} {result}"));
        // one its first result did not have yet (a tab host's answer)
        if let Some(created) = result["created_id"].as_u64().filter(|id| *id != 0 && *id != self.last_created) {
            self.prev_created = std::mem::replace(&mut self.last_created, created);
        }
        self.last_finished = Some(result);
    }

    fn run(&mut self, line: &Line, host: &mut dyn ScriptHost) -> Ran {
        let now = host.now();
        if let Step::Check { verb, rest } = &line.step {
            let checked = self.check(verb, rest, host);
            if checked.is_err() && self.eventually_until.is_some_and(|until| now < until) {
                return Ran::Again;
            }
            self.asserts += 1;
            return match checked {
                Ok(found) => {
                    host.log(&format!("assert ok: {found}"));
                    Ran::Done
                }
                Err(why) => Ran::Failed(format!("ASSERT FAILED {why}")),
            };
        }
        self.eventually_until = None;
        // The same line again is not held back: two equal clicks are a double-click.
        if reads_layout(&line.step) && self.input.as_ref().is_some_and(|(text, frames)| *text != line.text && host.frames_drawn() <= *frames) {
            return Ran::Again;
        }
        let frames = host.frames_drawn();
        let ran = self.act(line, now, host);
        if is_input(&line.step) && !matches!(ran, Ran::Missing(_)) {
            self.input = Some((line.text.clone(), frames));
        }
        ran
    }

    fn act(&mut self, line: &Line, now: Instant, host: &mut dyn ScriptHost) -> Ran {
        let mut wait = |wait| {
            self.wait = Some(wait);
            Ran::Waits
        };
        match &line.step {
            Step::Wait(time) => return wait(Wait::Until(now + *time)),
            Step::Eventually(time) => self.eventually_until = Some(now + *time),
            Step::WaitFor { text, timeout } => return wait(Wait::Text { text: text.clone(), until: now + *timeout }),
            Step::WaitState { path, want, timeout } => {
                let want = self.expand(want, host);
                self.wait = Some(Wait::State { path: path.clone(), want, until: now + *timeout });
                return Ran::Waits;
            }
            Step::WaitExit(timeout) => return wait(Wait::Exit { until: now + *timeout }),
            Step::WaitResult { path, want, timeout } => return self.wait_result(path, want, *timeout, now, host),
            Step::Command { caller, json, background } => return self.command(*caller, json, *background, now, host),
            Step::AwaitBackground(timeout) => {
                let Some(id) = self.background else { return Ran::Failed("await_bg: no pi_command_bg".into()) };
                let until = *self.background_until.get_or_insert(now + *timeout);
                match host.take_finished(id) {
                    Some(result) => self.take_finished(id, result, host),
                    None if now < until => return Ran::Again,
                    None => {
                        self.background = None;
                        return Ran::Failed("TIMEOUT waiting for the pi_command_bg command".into());
                    }
                }
                self.background = None;
            }
            Step::Key { name, modifiers } => return press(name, *modifiers, host),
            Step::Type(text) => {
                for c in text.chars() {
                    let key = if c == ' ' { "space".to_string() } else { c.to_lowercase().to_string() };
                    let modifiers = Modifiers { shift: c.is_uppercase(), ..Modifiers::default() };
                    host.key(Keystroke { modifiers, key, key_char: Some(c.to_string()) });
                }
            }
            Step::Paste(text) => host.paste(text),
            Step::Click { at, count } => click(*at, MouseButton::Left, *count, Modifiers::default(), host),
            Step::Drag { from, to, shift, held } => {
                let modifiers = Modifiers { shift: *shift, ..Modifiers::default() };
                host.event(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: *from, modifiers, click_count: 1, first_mouse: false }));
                for i in 1..=8 {
                    let position = *from + (*to - *from) * (i as f32 / 8.);
                    host.event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: held.then_some(MouseButton::Left), modifiers }));
                }
                host.event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: *to, modifiers, click_count: 1 }));
            }
            Step::Scroll { dy, at } => scroll(*at, *dy, host),
            Step::Node { gesture, target } => return self.node(*gesture, target, host),
            Step::ScrollNode { target, dy } => match host.node_point(target, 0) {
                Ok(node) => scroll(node.at, *dy, host),
                Err(why) => return Ran::Missing(format!("scrollnode {why}")),
            },
            Step::Shot(name) => {
                host.raise();
                host.request_frame();
                self.wait = Some(Wait::Shot { name: name.clone(), frames: host.frames_drawn(), since: now });
                return Ran::Waits;
            }
            Step::ReplaceInFile(rest) => {
                let rest = self.expand(rest, host);
                let (path, pair) = split(rest.trim());
                let (old, new) = pair.split_once('|').unwrap_or((pair, ""));
                // bytes: the file may be an image
                let mut data = fs::read(path).unwrap_or_default();
                let Some(at) = data.windows(old.len().max(1)).position(|bytes| bytes == old.as_bytes()) else {
                    return Ran::Failed(format!("replace_in_file: not found: {old}"));
                };
                data.splice(at..at + old.len(), new.bytes());
                if let Err(e) = fs::write(path, data) {
                    return Ran::Failed(format!("replace_in_file: {path}: {e}"));
                }
            }
            Step::ResultFile(name) => {
                let text = self.last_result.as_ref().map(Value::to_string).unwrap_or_default();
                return self.write_out(&format!("{name}.json"), &text);
            }
            Step::StateJson(name) => {
                let text = host.state().to_string();
                return self.write_out(&format!("{name}.json"), &text);
            }
            Step::Dump(name) => return self.write_out(&format!("{name}.txt"), &host.screen_text()),
            Step::ViewFile { selector, name } => {
                let Some(text) = host.view(selector) else { return Ran::Failed(format!("view_file: no view {selector}")) };
                return self.write_out(&format!("{name}.json"), &text);
            }
            Step::Quit { keep_core } => return Ran::Quit { keep_core: *keep_core },
            Step::Host { verb, rest } => {
                let rest = self.expand(rest, host);
                return match host.step(verb, &rest) {
                    HostStep::Done => Ran::Done,
                    HostStep::Held => {
                        self.asserts += 1;
                        Ran::Done
                    }
                    HostStep::Missing(why) => Ran::Missing(format!("{verb} {why}")),
                    HostStep::Again => Ran::Again,
                    HostStep::Failed(why) => Ran::Failed(why),
                    // a typo, or a step this window does not have, never passes for one that ran
                    HostStep::Unknown => Ran::Failed(format!("unknown script step {verb:?}")),
                };
            }
            Step::Bad(why) => return Ran::Failed(why.clone()),
            Step::Check { .. } => unreachable!("run() makes the checks"),
        }
        Ran::Done
    }

    fn command(&mut self, caller: ScriptCaller, json: &str, background: bool, now: Instant, host: &mut dyn ScriptHost) -> Ran {
        let command: Value = match serde_json::from_str(&self.expand(json, host)) {
            Ok(command) => command,
            Err(e) => return Ran::Failed(format!("command parse error: {e}")),
        };
        self.command_line = Some(self.next);
        let caller = match caller {
            ScriptCaller::Panel(_) => ScriptCaller::Panel(shown_session(&host.state()).and_then(|s| s["tabs"][0]["id"].as_u64()).unwrap_or(0)),
            other => other,
        };
        let own = match command["type"].as_str() {
            Some("app_call" | "browser_page_wait" | "claude_wait_idle" | "pi_wait_idle") => command["timeout_ms"].as_u64().filter(|ms| *ms > 0),
            _ => None,
        };
        let finish = own.map_or(FINISH_WAIT, |ms| FINISH_WAIT.max(Duration::from_millis(ms) + FINISH_MARGIN));
        let id = host.submit(caller, &command);
        self.wait = Some(Wait::Result { id, background, finish, until: now + RESULT_WAIT });
        Ran::Waits
    }

    /// Runs the command before it again until its result has `want`: only one that just reads.
    fn wait_result(&mut self, path: &str, want: &str, timeout: Duration, now: Instant, host: &mut dyn ScriptHost) -> Ran {
        let (want, got) = (self.expand(want, host), json_path(self.last_result.as_ref(), path));
        if got == want {
            host.log(&format!("result reached: {path} = {got}"));
            self.rerun_until = None;
            return Ran::Done;
        }
        let before = self.command_line.and_then(|i| match &self.lines[i].step {
            Step::Command { json, .. } => serde_json::from_str::<Value>(&self.expand(json, host)).ok().map(|command| (i, json_path(Some(&command), "type"))),
            _ => None,
        });
        let kind = before.as_ref().map(|(_, kind)| kind.as_str()).unwrap_or_default();
        if !matches!(kind, "changes_list" | "editor_state" | "list_worktrees" | "app_events" | "session_info" | "get_state" | "job_list") {
            return Ran::Failed(format!("waitresult: {kind:?} is not a read-only command (it would run again)"));
        }
        let until = match self.rerun_until {
            Some((line, until)) if line == self.next => until,
            _ => now + timeout,
        };
        if now >= until {
            self.rerun_until = None;
            return Ran::Failed(format!("TIMEOUT waiting for {path} = {want:?} in the result (got {got:?})"));
        }
        self.rerun_until = Some((self.next, until));
        self.next = before.expect("it has a type").0;
        self.wait = Some(Wait::Until(now + RERUN_PAUSE));
        Ran::Waits
    }

    /// `KEYPATH [N] [cmd|shift]`
    fn node(&mut self, gesture: Gesture, target: &str, host: &mut dyn ScriptHost) -> Ran {
        let target = self.expand(target, host);
        let (path, more) = split_path(&target);
        if path.is_empty() {
            return Ran::Failed("usage: KEYPATH [N]".into()); // a variable may have been empty
        }
        let words: Vec<&str> = more.split_whitespace().collect();
        let modifiers = Modifiers { platform: words.last() == Some(&"cmd"), shift: words.last() == Some(&"shift"), ..Default::default() };
        let nth = words.first().and_then(|n| n.parse().ok()).unwrap_or(0);
        let node = match host.node_point(path, nth) {
            Ok(node) => node,
            Err(why) => return Ran::Missing(why),
        };
        if gesture == Gesture::Hover || node.veiled {
            host.event(PlatformInput::MouseMove(MouseMoveEvent { position: node.at, pressed_button: None, modifiers: Modifiers::default() }));
        }
        match gesture {
            Gesture::Hover => {}
            _ if node.veiled => return Ran::Missing(format!("{target}: still hidden with the pointer on it")),
            Gesture::Click => click(node.at, MouseButton::Left, 1, modifiers, host),
            Gesture::DoubleClick => click(node.at, MouseButton::Left, 2, modifiers, host),
            Gesture::RightClick if host.has_system_menu(node.at) => return Ran::Failed(format!("rclicknode {target}: its menu is the system's, which a script never opens")),
            Gesture::RightClick => click(node.at, MouseButton::Right, 1, Modifiers::default(), host),
        }
        Ran::Done
    }

    /// Makes a check: what it found, or what is wrong.
    fn check(&mut self, verb: &str, rest: &str, host: &mut dyn ScriptHost) -> Result<String, String> {
        // PATH TEXT, of which `eventually` may see several readings
        let has = |found: bool, want: bool, what: String| if found == want { Ok(what) } else { Err(format!("{what}: it does{}", if found { "" } else { " not" })) };
        match verb {
            "assert_state" | "assert_result" | "assert_finished" => {
                let (path, want) = split(rest.trim());
                let want = self.expand(want, host);
                let got = match verb {
                    "assert_state" => json_path(Some(&host.state()), path),
                    "assert_result" => json_path(self.last_result.as_ref(), path),
                    _ => json_path(self.last_finished.as_ref(), path),
                };
                if got == want { Ok(format!("{path} = {got}")) } else { Err(format!("{path}: got {got:?}, want {want:?}")) }
            }
            "assert_view" => {
                let rest = self.expand(rest, host);
                let (selector, want) = split(rest.trim());
                if host.view(selector).is_some_and(|text| text.contains(want)) { Ok(format!("view {selector} has {want}")) } else { Err(format!("view {selector} has no {want}")) }
            }
            // `X Y RRGGBB`: a pixel of the picture an `app_screenshot` or a `browser_screenshot` ended with, give or take 8
            "assert_shot_pixel" => {
                let path = json_path(self.last_finished.as_ref(), "data.path");
                let picture = image::open(&path).map_err(|e| format!("the screenshot {path:?}: {e}"))?.into_rgb8();
                let wrong = || "assert_shot_pixel X Y RRGGBB".to_string();
                let [x, y, want] = rest.split_whitespace().collect::<Vec<_>>()[..] else { return Err(wrong()) };
                let (Ok(x), Ok(y), Ok(want)) = (x.parse(), y.parse(), u32::from_str_radix(want, 16)) else { return Err(wrong()) };
                let got = picture.get_pixel_checked(x, y).ok_or("it is not that large")?.0;
                let near = got.iter().zip(&want.to_be_bytes()[1..]).all(|(got, want)| got.abs_diff(*want) <= 8);
                if near { Ok(format!("{x},{y} is {got:02x?}")) } else { Err(format!("{x},{y} is {got:02x?}, want {want:06x}")) }
            }
            // `has|not result|finished PATH TEXT`: a part of the value there; of the whole answer, if that is a list
            "agent_assert" => {
                let mut words = rest.trim().splitn(4, ' ');
                let (Some(want @ ("has" | "not")), Some(of @ ("result" | "finished")), Some(path), Some(text)) = (words.next(), words.next(), words.next(), words.next()) else {
                    return Err("agent_assert has|not result|finished PATH TEXT".into());
                };
                let answer = if of == "result" { &self.last_result } else { &self.last_finished }.as_ref();
                let got = match json_path(answer, path) {
                    got if got == "<object>" => answer.map(Value::to_string).unwrap_or_default(),
                    got => got,
                };
                let text = self.expand(text, host);
                if got == "<missing>" || got == "<invalid json>" {
                    return Err(format!("{of} {path} is not there: {}", answer.map(Value::to_string).unwrap_or_default()));
                }
                has(got.contains(&text), want == "has", format!("{of} {path} {got:?} has {text:?}"))
            }
            "assert_screen" | "assert_not_screen" => has(host.screen_text().contains(rest), verb == "assert_screen", format!("{verb} {rest:?}")),
            "assert_drawn" | "assert_not_drawn" => has(host.drawn_texts().iter().any(|t| t.contains(rest)), verb == "assert_drawn", format!("{verb} {rest:?}")),
            "assert_file" | "assert_not_file" => {
                let rest = self.expand(rest, host);
                let (path, text) = split(rest.trim());
                let bytes = fs::read(path).unwrap_or_default();
                has(String::from_utf8_lossy(&bytes).contains(text), verb == "assert_file", format!("{verb} {path} {text:?}"))
            }
            "assert_node" => {
                let rest = self.expand(rest, host);
                let (path, more) = split_path(&rest);
                // N only when texts follow it: a node may just say "3"
                let (nth, want) = match more.split_once(' ').and_then(|(n, texts)| Some((n.parse::<usize>().ok()?, texts))) {
                    Some((nth, texts)) if !texts.is_empty() => (nth, texts),
                    _ => (0, more),
                };
                let got = host.node_texts(path, nth).filter(|texts| !texts.is_empty()).unwrap_or_else(|| "-".into());
                if got == want { Ok(format!("node {path} {nth} = {got:?}")) } else { Err(format!("node {path} {nth}: got {got:?}, want {want:?}")) }
            }
            "assert_no_node" => {
                let path = self.expand(rest.trim(), host);
                if host.node_texts(&path, 0).is_none() { Ok(format!("no node {path}")) } else { Err(format!("node {path} is laid out")) }
            }
            _ => {
                let rest = self.expand(rest, host);
                match host.check(verb, &rest) {
                    Some(checked) => checked.map_err(|why| format!("{verb}: {why}")),
                    None => {
                        self.eventually_until = None; // it will not become one
                        Err(format!("unknown script step {verb:?}"))
                    }
                }
            }
        }
    }

    fn write_out(&self, name: &str, text: &str) -> Ran {
        let path = self.out.join("build").join(name);
        let written = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(&path, text));
        written.map_or_else(|e| Ran::Failed(format!("{}: {e}", path.display())), |()| Ran::Done)
    }

    fn shoot(&self, name: &str, host: &mut dyn ScriptHost) -> Result<(), String> {
        let png = self.out.join("build/shots").join(format!("{name}.png"));
        fs::create_dir_all(png.parent().expect("it is in build/shots")).map_err(|e| format!("shot {name}: {e}"))?;
        host.capture(&png).map_err(|why| format!("shot {name}: {why}"))?;
        if let Ran::Failed(why) = self.write_out(&format!("{name}.txt"), &host.screen_text()) {
            return Err(why);
        }
        host.log(&format!("captured {name}"));
        Ok(())
    }

    /// `$tab`, `$last`... in a line, by what is true now. An unknown one stays as written.
    fn expand(&self, text: &str, host: &mut dyn ScriptHost) -> String {
        if !text.contains('$') {
            return text.to_string();
        }
        let state = host.state();
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            // The longest name wins, whatever follows it: `$tabs` is `$tab` and an s.
            let end = after.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(after.len());
            let digits = end + after[end..].find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len() - end);
            let named = std::iter::once(digits).chain((1..=end).rev()).find_map(|n| Some((n, self.var(&after[..n], &state, host)?)));
            match named {
                Some((n, value)) => {
                    out.push_str(&value);
                    rest = &after[n..];
                }
                None => {
                    out.push('$');
                    rest = after;
                }
            }
        }
        out + rest
    }

    fn var(&self, name: &str, state: &Value, host: &mut dyn ScriptHost) -> Option<String> {
        let id = |v: &Value| v.as_u64().unwrap_or(0).to_string();
        let session = shown_session(state);
        let of_session = |f: &dyn Fn(&Value) -> String| Some(session.map_or_else(|| "0".to_string(), f));
        Some(match name {
            "last" => self.last_created.to_string(),
            "prev" => self.prev_created.to_string(),
            "token" => self.last_token.clone(),
            "project" => id(&state["selected_project"]),
            "session" => id(&state["current_session"]),
            "tab" => return of_session(&|s| id(&s["active_tab"])),
            "pitab" => return of_session(&|s| id(&s["tabs"][0]["id"])),
            "pisession" => session.and_then(|s| s["pi_session_id"].as_str()).unwrap_or_default().to_string(),
            "homesess" => id(&state["home"]["session"]),
            "hometab" => id(&state["home"]["tab_id"]),
            "chats" => id(state["projects"].as_array().and_then(|all| all.iter().find(|p| p["group"] == "chats")).map_or(&Value::Null, |p| &p["id"])),
            "homedir" => std::env::home_dir()?.display().to_string(),
            "notesdir" => state["settings"]["home_dir"].as_str().unwrap_or_default().to_string(),
            "cwd" => std::env::current_dir().ok()?.display().to_string(),
            _ => {
                let at = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
                let (kind, n) = (&name[..at], name[at..].parse::<usize>());
                let nth = |list: &Value| n.clone().ok().and_then(|n| list.get(n).cloned());
                let pane = || session?["panes"].as_array()?.iter().find(|p| p["slot"].as_u64() == n.clone().ok().map(|n| n as u64)).cloned();
                return match kind {
                    "job" => nth(&state["jobs"])?["id"].as_str().map(str::to_string),
                    "open" => nth(&state["open_sessions"]).map(|s| id(&s["id"])),
                    "strip" => nth(&session?["tabs"]).map(|t| id(&t["id"])),
                    "pane" => pane().map(|p| id(&p["id"])),
                    "ptab" => pane().map(|p| id(&p["active_tab"])),
                    _ => host.var(name),
                };
            }
        })
    }
}

/// The open session on screen.
fn shown_session(state: &Value) -> Option<&Value> {
    let current = state["current_session"].as_u64().filter(|id| *id != 0)?;
    state["open_sessions"].as_array()?.iter().find(|s| s["id"].as_u64() == Some(current))
}

fn press(name: &str, modifiers: Modifiers, host: &mut dyn ScriptHost) -> Ran {
    let alone = match name {
        "lcmd" => Modifiers { platform: true, ..modifiers },
        "shift" | "rshift" => Modifiers { shift: true, ..modifiers },
        _ => {
            let Some(key) = key_named(name) else { return Ran::Failed(format!("key: unknown key {name:?}")) };
            let typed = !modifiers.control && !modifiers.alt && !modifiers.platform;
            let key_char = match key {
                "space" => Some(" ".to_string()),
                _ if key.len() == 1 && modifiers.shift => Some(key.to_uppercase()),
                _ if key.len() == 1 => Some(key.to_string()),
                _ => None,
            };
            host.key(Keystroke { modifiers, key: key.to_string(), key_char: key_char.filter(|_| typed) });
            return Ran::Done;
        }
    };
    for modifiers in [alone, modifiers] {
        host.event(PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, capslock: Default::default() }));
    }
    Ran::Done
}

fn click(position: Point<Pixels>, button: MouseButton, count: usize, modifiers: Modifiers, host: &mut dyn ScriptHost) {
    host.event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }));
    for click_count in 1..=count {
        host.event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }));
        host.event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count }));
    }
}

fn scroll(position: Point<Pixels>, dy: f32, host: &mut dyn ScriptHost) {
    host.event(PlatformInput::Scroll(ScrollEvent { position, delta: ScrollDelta::Lines(point(0., dy)), ..Default::default() }));
}

/// Plays the script on the foreground executor. `tick` calls [`Driver::tick`] with a host made of
/// the window as it is then; what it returns last (`Quit` or `End`) is its own to carry out, and
/// ends the task. Call it only with a [`Driver`]: without one nothing should run.
pub fn spawn(mut driver: Driver, cx: &App, mut tick: impl FnMut(&mut Driver, &mut App) -> Next + 'static) -> Task<()> {
    cx.spawn(async move |cx| {
        loop {
            let pause = match cx.update(|cx| (tick(&mut driver, cx), cx.background_executor().now())) {
                (Next::Frame, _) => FRAME,
                (Next::Turn, _) => Duration::ZERO,
                (Next::At(at), now) => at.saturating_duration_since(now),
                (Next::Quit { .. } | Next::End, _) => return,
            };
            cx.background_executor().timer(pause).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

    use gpui_kit::{HeadlessAppContext, NoopTextSystem};
    use serde_json::json;

    use super::*;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    fn scene(name: &str) -> Vec<Line> {
        parse(&fs::read_to_string(repo().join("tests/scripts").join(name)).unwrap())
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// The steps there are: a scene that has another is wrong, or this list is out of date.
    #[rustfmt::skip]
    const STEPS: &[&str] = &[
        "act_assert", "act_clipboard", "agent_assert", "annot_assert", "annot_drag", "annot_key", "annot_move", "app_click", "app_display_fps", "app_drag", "app_hover", "app_keydown",
        "app_leave", "app_mark", "app_mouse", "app_open", "app_square", "app_stats", "app_waitframe", "app_waitlog", "app_waitring", "app_waitstatus", "assert_app_dimmed",
        "assert_app_hover", "assert_app_log", "assert_app_moved", "assert_app_pixel", "assert_app_surfaces", "assert_apps_freed", "assert_clipboard", "assert_display_link", "assert_drawn",
        "assert_drawn_selection", "assert_file", "assert_files", "assert_finished", "assert_focused", "assert_image_textures", "assert_in_window", "assert_link", "assert_md", "assert_menu",
        "assert_menurows", "assert_no_node", "assert_node", "assert_not_app_log", "assert_not_drawn", "assert_not_file", "assert_not_files", "assert_not_md", "assert_not_screen",
        "assert_notice", "assert_opened", "assert_palette", "assert_pane_cols", "assert_pane_selection", "assert_result", "assert_revealed", "assert_rows", "assert_screen",
        "assert_selection", "assert_shot_pixel", "assert_state", "assert_tip", "assert_toast", "assert_ui_diag", "assert_under", "assert_view", "assert_window", "atlas", "attach_window",
        "await_bg", "beeps", "click", "clickcell", "clickid", "clickmd", "clickmenu", "clicknode", "clicks", "clicktext", "clipboard_clear", "command", "control_command", "copy",
        "core_loop", "cpu_begin", "cpu_end", "dblclicknode", "deactivate", "detach_window", "divider", "dock_quit", "drag", "dragid", "dragnode", "dropnode", "dump", "eventually", "frames",
        "hide", "hittest", "hover", "hovernode", "idle", "ime_commit", "ime_key", "ime_mark", "ime_press", "jobs_clock", "key", "lights", "menu", "menu_key", "menubar_dump", "minimize",
        "mousecell", "page_assert", "page_crash", "page_menu", "page_rclick", "panels", "paste", "pi_command", "pi_command_bg", "pick_folder", "quit", "quit_window", "rclickid",
        "rclicknode", "replace_in_file", "resize", "restore", "result_file", "revealed_clear", "scene_views", "screen_hashes", "scroll", "scrollnode", "shot", "state", "state_json",
        "sweep", "system_appearance", "thread_command", "toast_clear", "tree_dump", "type", "ui_command", "unhide", "view_file", "wait", "waitexit", "waitfor", "waitresult", "waitstate",
        "wakes", "web_assert", "web_click", "web_comment", "web_js", "web_keydown", "web_mark", "web_mouse", "web_open", "web_pixel", "web_scroll", "web_stats", "web_title",
        "web_waitpaint", "window", "window_active",
    ];

    /// The scenes run unchanged: every line of every one is a step there is, read without an error.
    #[test]
    fn reads_every_scene() {
        let (mut scenes, mut steps, mut unknown) = (0, 0, Vec::new());
        for entry in fs::read_dir(repo().join("tests/scripts")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            let lines = parse(&source);
            assert_eq!(lines.len(), source.lines().filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).count());
            for line in &lines {
                let (verb, _) = split(&line.text);
                if !STEPS.contains(&verb) {
                    unknown.push(format!("{}:{}", path.file_name().unwrap().display(), line.text));
                }
                assert!(!matches!(line.step, Step::Bad(_)), "{}:{}: {:?}", path.display(), line.number, line.step);
            }
            scenes += 1;
            steps += lines.len();
        }
        // that scene is about a step that does not exist
        assert_eq!(unknown, ["fail-fast-bogus.txt:dragtab 9 centre 7"]);
        assert!(scenes > 150 && steps > 8000, "{scenes} scenes, {steps} steps");
    }

    #[test]
    fn reads_representative_scenes() {
        let text = |s: &str| s.to_string();
        let click = |target: &str| Step::Node { gesture: Gesture::Click, target: text(target) };
        let key = |name: &str, modifiers| Step::Key { name: text(name), modifiers };
        let cmd = Modifiers { platform: true, ..Default::default() };
        for (file, line, want) in [
            ("agent.txt", "wait 1000", Step::Wait(ms(1000))),
            ("agent.txt", "key j cmd", key("j", cmd)),
            ("agent.txt", "waitfor pi-desk env: 10000", Step::WaitFor { text: text("pi-desk env:"), timeout: ms(10_000) }),
            ("agent.txt", "eventually", Step::Eventually(ms(10_000))),
            ("agent.txt", "assert_result error not allowed for this caller", Step::Check { verb: text("assert_result"), rest: text("error not allowed for this caller") }),
            ("agent.txt", "shot agent/open", Step::Shot(text("agent/open"))),
            ("agent.txt", "type atlas model", Step::Type(text("atlas model"))),
            ("fail-fast-bogus.txt", "dragtab 9 centre 7", Step::Host { verb: text("dragtab"), rest: text("9 centre 7") }),
            ("fail-fast-bogus.txt", "quit", Step::Quit { keep_core: false }),
        ] {
            let lines = scene(file);
            let found = lines.iter().find(|l| l.text == line).unwrap_or_else(|| panic!("{file} has no line {line:?}"));
            assert_eq!(found.step, want, "{file}: {line}");
        }
        // one of each of the rest, in the scene that has it
        for (file, is) in [
            ("panes-drag.txt", (|s| matches!(s, Step::Host { verb, .. } if verb == "divider" || verb == "dragtab")) as fn(&Step) -> bool),
            ("worktrees-1.txt", |s| matches!(s, Step::Command { caller: ScriptCaller::Ui | ScriptCaller::Script | ScriptCaller::Panel(_), background: false, .. })),
            ("codex-1.txt", |s| matches!(s, Step::WaitState { .. } | Step::WaitFor { .. })),
            ("dead-tab.txt", |s| matches!(s, Step::Check { .. })),
            ("update.txt", |s| matches!(s, Step::Node { .. })),
        ] {
            assert!(scene(file).iter().any(|l| is(&l.step)), "{file}");
        }
        assert_eq!(parse_step("clicknode row:a 2 shift"), click("row:a 2 shift"));
        assert_eq!(parse_step("waitstate 500 a.b two words"), Step::WaitState { path: text("a.b"), want: text("two words"), timeout: ms(500) });
        assert_eq!(parse_step("waitfor 42"), Step::WaitFor { text: text("42"), timeout: ms(30_000) }, "a lone number is the text");
        let argv = std::env::current_dir().unwrap().join("build/fake-app").display().to_string();
        let open = json!({"type": "new_app_tab", "argv": [argv, "--exit", "75"]}).to_string();
        assert_eq!(parse_step("app_open build/fake-app --exit 75"), Step::Command { caller: ScriptCaller::Script, json: open, background: false });
        for bad in ["wait soon", "click 4", "waitstate 5", "key", "clicknode", "app_open", "dump", "view_file tools"] {
            assert!(matches!(parse_step(bad), Step::Bad(_)), "{bad}");
        }
        assert_eq!(parse("\n  # a comment\n\n wait 5 \n")[0].number, 4);
    }

    /// The core's answer to a command: its result, then what it finishes with, after so many ticks.
    type Answer = (Value, Option<(u64, Value)>);

    /// A window of plain values. Each tick draws a frame and takes 16 ms.
    struct Mock {
        now: Instant,
        ticks: u64,
        state: Value,
        screen: String,
        nodes: HashMap<&'static str, String>,
        answers: HashMap<&'static str, Vec<Answer>>,
        sent: Vec<(ScriptCaller, Value)>,
        results: HashMap<u64, Value>,
        finished: HashMap<u64, (u64, Value)>,
        input: Vec<String>,
        log: Vec<String>,
        shots: Vec<PathBuf>,
        /// Runs before each tick.
        world: fn(&mut Mock),
    }

    impl Mock {
        fn new(state: Value) -> Self {
            Self {
                now: Instant::now(),
                ticks: 0,
                state,
                screen: String::new(),
                nodes: HashMap::new(),
                answers: HashMap::new(),
                sent: Vec::new(),
                results: HashMap::new(),
                finished: HashMap::new(),
                input: Vec::new(),
                log: Vec::new(),
                shots: Vec::new(),
                world: |_| {},
            }
        }

        /// Plays `driver` to its end.
        fn play(&mut self, driver: &mut Driver) -> Next {
            for _ in 0..100_000 {
                (self.world)(self);
                match driver.tick(self) {
                    Next::Frame => self.now += FRAME,
                    Next::Turn => {}
                    Next::At(at) => {
                        assert!(at > self.now, "it asks to be called again at once");
                        self.now = at;
                    }
                    over => return over,
                }
                self.ticks += 1;
            }
            panic!("the script does not end: {:?}", self.log);
        }

        fn failures(&self) -> Vec<&str> {
            self.log.iter().map(String::as_str).filter(|l| l.contains("ASSERT FAILED") || l.starts_with("TIMEOUT")).collect()
        }
    }

    impl ScriptHost for Mock {
        fn now(&self) -> Instant {
            self.now
        }
        fn log(&mut self, line: &str) {
            self.log.push(line.to_string());
        }
        fn frames_drawn(&self) -> u64 {
            self.ticks
        }
        fn request_frame(&mut self) {}
        fn state(&mut self) -> Value {
            self.state.clone()
        }
        fn view(&mut self, selector: &str) -> Option<String> {
            (selector == "tools").then(|| r#"{"items":["notes"]}"#.into())
        }
        fn screen_text(&mut self) -> String {
            self.screen.clone()
        }
        fn drawn_texts(&mut self) -> Vec<String> {
            self.nodes.values().cloned().collect()
        }
        fn node_texts(&mut self, keypath: &str, _: usize) -> Option<String> {
            self.nodes.get(keypath).cloned()
        }
        fn node_point(&mut self, keypath: &str, nth: usize) -> Result<NodePoint, String> {
            let veiled = keypath == "row/more" && !self.input.iter().any(|i| i.starts_with("move"));
            if self.nodes.contains_key(keypath) { Ok(NodePoint { at: point(px(10.), px(20.)), veiled }) } else { Err(format!("no node {keypath} {nth} laid out")) }
        }
        fn var(&mut self, name: &str) -> Option<String> {
            (name == "datadir").then(|| "/data".into())
        }
        fn child_running(&mut self) -> bool {
            self.ticks < 5
        }
        fn key(&mut self, k: Keystroke) {
            self.input.push(format!("key {} {:?}", k.unparse(gpui_kit::OperatingSystem::Mac), k.key_char.unwrap_or_default()));
        }
        fn event(&mut self, event: PlatformInput) {
            self.input.push(match event {
                PlatformInput::MouseDown(e) => format!("down {:?} x{}", e.button, e.click_count),
                PlatformInput::MouseUp(e) => format!("up {:?} x{}", e.button, e.click_count),
                PlatformInput::MouseMove(_) => "move".into(),
                PlatformInput::ModifiersChanged(e) => format!("modifiers cmd={}", e.modifiers.platform),
                _ => "other".into(),
            });
        }
        fn paste(&mut self, text: &str) {
            self.input.push(format!("paste {text:?}"));
        }
        fn submit(&mut self, caller: ScriptCaller, command: &Value) -> u64 {
            self.sent.push((caller, command.clone()));
            let id = self.sent.len() as u64;
            let answers = self.answers.get_mut(command["type"].as_str().unwrap()).unwrap();
            let (result, finished) = if answers.len() > 1 { answers.remove(0) } else { answers[0].clone() };
            self.results.insert(id, result);
            if let Some((after, finished)) = finished {
                self.finished.insert(id, (self.ticks + after, finished));
            }
            id
        }
        fn take_result(&mut self, id: u64) -> Option<Value> {
            self.results.remove(&id)
        }
        fn take_finished(&mut self, id: u64) -> Option<Value> {
            if self.finished.get(&id)?.0 > self.ticks {
                return None;
            }
            self.finished.remove(&id).map(|(_, result)| result)
        }
        fn capture(&mut self, png: &Path) -> Result<(), String> {
            self.shots.push(png.to_path_buf());
            Ok(())
        }
        fn check(&mut self, verb: &str, rest: &str) -> Option<Result<String, String>> {
            (verb == "assert_toast").then(|| if rest == "Saved" { Ok("toast".into()) } else { Err("no toast".into()) })
        }
        fn step(&mut self, verb: &str, rest: &str) -> HostStep {
            match (verb, rest) {
                ("menu", _) => HostStep::Done,
                ("assert_app_log", _) => HostStep::Held,
                ("app_waitframe", _) if self.ticks.is_multiple_of(10) => HostStep::Done,
                ("app_waitframe", _) => HostStep::Again,
                ("clickid", _) => HostStep::Missing("no element".into()),
                _ => HostStep::Unknown,
            }
        }
    }

    fn state() -> Value {
        json!({
            "selected_project": 3, "current_session": 8, "home": {"session": 5, "tab_id": 6, "open": false},
            "projects": [{"id": 3}, {"id": 4, "group": "chats"}], "jobs": [{"id": "nightly"}],
            "open_sessions": [
                {"id": 5, "tabs": [{"id": 6}], "active_tab": 6},
                {"id": 8, "pi_session_id": "s-8", "tabs": [{"id": 20}, {"id": 21}], "active_tab": 21, "panes": [{"id": 0, "slot": 0, "active_tab": 20}, {"id": 9, "slot": 1, "active_tab": 21}]}
            ],
            "settings": {"home_dir": "/notes", "scale": 1.5}, "ready": false
        })
    }

    #[test]
    fn plays_a_scene() {
        let dir = std::env::temp_dir().join(format!("deckhand-autotest-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let note = dir.join("note.txt");
        fs::write(&note, "one two two").unwrap();
        let script = format!(
            r#"
# comments and blank lines are nothing
wait 300
waitstate 2000 ready true
waitfor $ ready
command {{"type":"new_shell_tab","session_id":$session}}
assert_result ok true
assert_result created_id $last
ui_command {{"type":"close_tab","tab_id":$last}}
assert_result needs_confirmation.by user
ui_command {{"type":"close_tab","tab_id":$last,"confirm":"$token"}}
pi_command {{"type":"browser_shot","tab_id":$tab}}
assert_finished data.path /shot.png
pi_command_bg {{"type":"browser_shot","tab_id":$tab}}
await_bg 5000
control_command {{"type":"job_list"}}
waitresult 3000 data.# 2
clicknode row/more
clicknode row/open
dblclicknode row/open
rclicknode row/open
key comma cmd
key a shift
key lcmd
type Hi é
paste a\nb
eventually 3000
assert_node late 3
assert_node gone -
assert_node blank -
assert_no_node gone
assert_drawn ree
assert_state open_sessions.# 2
assert_state settings.scale 1.5
assert_screen ready
assert_toast Saved
menu palette
assert_app_log title
app_waitframe
waitexit
replace_in_file {note} two|2
assert_file {note} one 2 two
assert_not_file {note} three
shot sub/one
state_json state
result_file result
dump screen
assert_view tools "items":["notes"]
view_file tools view
quit_window
"#,
            note = note.display()
        );
        let mut host = Mock::new(state());
        host.nodes = HashMap::from([("row/open", "Open".into()), ("row/more", "…".into()), ("blank", String::new())]);
        host.world = |m| {
            if m.ticks == 30 {
                m.state["ready"] = json!(true);
            }
            if m.ticks == 40 {
                m.screen = "$ ready".into();
            }
            if m.input.iter().any(|i| i.starts_with("paste")) {
                m.nodes.insert("late", "3".into());
                m.nodes.insert("tree", "a tree".into());
            }
        };
        let ok = json!({"ok": true});
        let pending = json!({"ok": true, "pending": true});
        let shot = json!({"ok": true, "data": {"path": "/shot.png"}});
        host.answers = HashMap::from([
            ("new_shell_tab", vec![(json!({"ok": true, "created_id": 22}), None)]),
            ("close_tab", vec![(json!({"ok": false, "needs_confirmation": {"token": "tk", "summary": "Close?", "by": "user", "id": 1}}), None), (ok.clone(), None)]),
            ("browser_shot", vec![(pending, Some((7, shot)))]),
            ("job_list", vec![(json!({"ok": true, "data": [1]}), None), (json!({"ok": true, "data": [1]}), None), (json!({"ok": true, "data": [1, 2]}), None)]),
        ]);
        let mut driver = Driver::new("scene.txt", &script);
        driver.out = dir.clone();
        let over = host.play(&mut driver);
        assert_eq!(host.failures(), Vec::<&str>::new());
        assert_eq!(over, Next::Quit { status: 0, keep_core: true });
        assert_eq!(host.log.last().unwrap(), "done: 17 asserts, 0 failed");
        assert_eq!(driver.tick(&mut host), over, "it stays over");

        let sent = |i: usize| (host.sent[i].0, host.sent[i].1.to_string());
        assert_eq!(sent(0), (ScriptCaller::Script, json!({"type": "new_shell_tab", "session_id": 8}).to_string()));
        assert_eq!(sent(1), (ScriptCaller::Ui, json!({"type": "close_tab", "tab_id": 22}).to_string()));
        assert_eq!(sent(2), (ScriptCaller::Ui, json!({"type": "close_tab", "tab_id": 22, "confirm": "tk"}).to_string()));
        assert_eq!(sent(3), (ScriptCaller::Panel(20), json!({"type": "browser_shot", "tab_id": 21}).to_string()));
        assert_eq!(host.sent[5..].iter().map(|s| s.0).collect::<Vec<_>>(), [ScriptCaller::Control; 3], "asked again until it had two");

        let click = |button: &str, n: usize| ["move".to_string()].into_iter().chain((1..=n).flat_map(|i| [format!("down {button} x{i}"), format!("up {button} x{i}")])).collect::<Vec<_>>();
        // the pointer comes onto the veiled node first, and the click once it shows
        let clicks = [vec!["move".to_string()], click("Left", 1), click("Left", 1), click("Left", 2), click("Right", 1)].concat();
        assert_eq!(host.input[..clicks.len()], clicks);
        assert_eq!(
            host.input[clicks.len()..],
            ["key cmd-, \"\"", "key shift-a \"A\"", "modifiers cmd=true", "modifiers cmd=false", "key shift-h \"H\"", "key i \"i\"", "key space \" \"", "key é \"é\"", "paste \"a\\nb\""]
        );
        assert_eq!(host.shots, [dir.join("build/shots/sub/one.png")]);
        assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(dir.join("build/state.json")).unwrap()).unwrap(), host.state);
        assert!(fs::read_to_string(dir.join("build/result.json")).unwrap().contains("[1,2]"));
        assert_eq!(fs::read_to_string(dir.join("build/screen.txt")).unwrap(), "$ ready");
        assert_eq!(fs::read_to_string(dir.join("build/view.json")).unwrap(), r#"{"items":["notes"]}"#);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Every way a step can fail is counted and logged with a marker, and the run goes on.
    #[test]
    fn failures_are_marked_and_set_the_exit_status() {
        let mut host = Mock::new(state());
        host.answers = HashMap::from([("close_tab", vec![(json!({"ok": true, "pending": true}), None)])]);
        let script = "assert_state ready true
eventually 200
assert_state ready true
assert_state ready true
waitfor nothing 100
waitstate 100 ready true
clicknode nowhere
clicknode $token
hovernode $token
assert_node nowhere text
clickid nowhere
command {nope
command {\"type\":\"close_tab\"}
waitresult 100 ok false
await_bg 10
assert_app_log ok
assert_toast Lost
assert_nonsense 1
assert_view tools other
view_file nothing view
frobnicate
wait soon
key f99
quit";
        let started = host.now;
        assert_eq!(host.play(&mut Driver::new("s", script)), Next::Quit { status: 1, keep_core: false });
        let failures = host.failures();
        let want = [
            "ASSERT FAILED ready: got \"false\", want \"true\"",
            "ASSERT FAILED ready: got \"false\", want \"true\"",
            "ASSERT FAILED ready: got \"false\", want \"true\"",
            "TIMEOUT waiting for nothing",
            "TIMEOUT waiting for ready = \"true\" (got \"false\")",
            "ASSERT FAILED no node nowhere 0 laid out",
            "ASSERT FAILED usage: KEYPATH [N]",
            "ASSERT FAILED usage: KEYPATH [N]",
            "ASSERT FAILED node nowhere 0: got \"-\", want \"text\"",
            "ASSERT FAILED clickid no element",
            "ASSERT FAILED command parse error:",
            "TIMEOUT waiting for request 1 to finish",
            "ASSERT FAILED waitresult: \"close_tab\" is not a read-only command",
            "ASSERT FAILED await_bg: no pi_command_bg",
            "ASSERT FAILED assert_toast: no toast",
            "ASSERT FAILED unknown script step \"assert_nonsense\"",
            "ASSERT FAILED view tools has no other",
            "ASSERT FAILED view_file: no view nothing",
            "ASSERT FAILED unknown script step \"frobnicate\"",
            "ASSERT FAILED cannot read \"wait soon\"",
            "ASSERT FAILED key: unknown key \"f99\"",
        ];
        assert_eq!(failures.len(), want.len(), "{failures:#?}");
        for (got, want) in failures.iter().zip(want) {
            assert!(got.starts_with(want), "{got} is not {want}");
        }
        assert_eq!(host.log.last().unwrap(), "done: 7 asserts, 21 failed");
        // eventually, the two waits, two missing elements, the command that never finishes
        let least = ms(200 + 100 + 100) + ELEMENT_WAIT * 2 + FINISH_WAIT;
        let took = host.now.duration_since(started);
        assert!(took >= least && took < least + ms(500), "{took:?}, at least {least:?}");
    }

    /// The two edits `markdown.txt` makes to an image, whose bytes are not UTF-8.
    #[test]
    fn replaces_bytes_in_a_binary_file() {
        let file = std::env::temp_dir().join(format!("deckhand-autotest-{}.png", std::process::id()));
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0bIDAT\x78\x9c\xff\xfeIDAT\xae\x42\x60\x82";
        fs::write(&file, png).unwrap();
        let play = |edit: &str| {
            let mut host = Mock::new(state());
            host.play(&mut Driver::new("s", &format!("replace_in_file {} {edit}", file.display())));
            host.failures().join("\n")
        };
        assert_eq!(play("IDAT|JUNK"), "");
        assert_eq!(fs::read(&file).unwrap(), b"\x89PNG\r\n\x1a\n\0\0\0\x0bJUNK\x78\x9c\xff\xfeIDAT\xae\x42\x60\x82", "the first one only");
        assert_eq!(play("JUNK|IDAT"), "");
        assert_eq!(fs::read(&file).unwrap(), png);
        assert_eq!([play("NONE|x"), play("|x")], ["ASSERT FAILED replace_in_file: not found: NONE", "ASSERT FAILED replace_in_file: not found: "]);
        assert_eq!(fs::read(&file).unwrap(), png);
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn fail_fast_stops_at_the_first_failure() {
        let dir = std::env::temp_dir().join(format!("deckhand-autotest-ff-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let bogus = repo().join("tests/scripts/fail-fast-bogus.txt");
        let (path, step) = (bogus.to_str().unwrap(), dir.join("step"));
        let mut driver = Driver::from_env(&Env::fixed(true, &[("DECKHAND_SCRIPT", path), ("DECKHAND_SCRIPT_FAIL_FAST", "1"), ("DECKHAND_SCRIPT_STEP", step.to_str().unwrap())])).unwrap();
        let mut host = Mock::new(state());
        assert_eq!(host.play(&mut driver), Next::Quit { status: 1, keep_core: false });
        assert_eq!(
            host.log[2..],
            ["ASSERT FAILED unknown script step \"dragtab\"".to_string(), format!("ASSERT FAILED (stopped at line 4 of {path}; fail fast): dragtab 9 centre 7 (0 asserts, 1 failed)")]
        );
        assert_eq!(fs::read_to_string(&step).unwrap(), format!("{path}:4: dragtab 9 centre 7   (failed; stopped)\n"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_script_no_driver() {
        for env in
            [Env::fixed(true, &[]), Env::fixed(true, &[("DECKHAND_SCRIPT", "")]), Env::fixed(true, &[("DECKHAND_SCRIPT", "/nowhere/at/all.txt")]), Env::fixed(false, &[("DECKHAND_SCRIPT", "x")])]
        {
            assert!(Driver::from_env(&env).is_none());
        }
        assert_eq!(Mock::new(state()).play(&mut Driver::new("s", "wait 5")), Next::End);
    }

    #[test]
    fn variables_and_paths_read_the_state() {
        let (mut host, driver) = (Mock::new(state()), Driver::new("s", ""));
        for (text, want) in [
            ("$project $session $tab $pitab $pisession", "3 8 21 20 s-8"),
            ("$homesess $hometab $chats $notesdir", "5 6 4 /notes"),
            ("$job0 $open0 $open1 $strip1 $pane1 $ptab0 $datadir/x", "nightly 5 8 21 9 20 /data/x"),
            ("$job7 $deploy $ 5$ $tabs", "$job7 $deploy $ 5$ 21s"),
        ] {
            assert_eq!(driver.expand(text, &mut host), want);
        }
        host.state["current_session"] = json!(0);
        assert_eq!(driver.expand("$session $tab $pisession.", &mut host), "0 0 .");
        for (path, want) in [
            ("open_sessions.#", "2"),
            ("open_sessions.1.tabs.0.id", "20"),
            ("open_sessions.9", "<missing>"),
            ("ready", "false"),
            ("ready.#", "<not a list>"),
            ("home", "<object>"),
            ("settings.scale", "1.5"),
        ] {
            assert_eq!(json_path(Some(&host.state), path), want, "{path}");
        }
        assert_eq!(json_path(None, "ok"), "<invalid json>");
    }

    /// On the real executor: a wait is one timer, not a poll, and the task ends with the script.
    /// What a key sends is sent at the end of the turn, and what a view changes is drawn after it: every
    /// step sees what the one before did.
    #[test]
    fn a_step_ends_the_turn() {
        let mut host = Mock::new(state());
        let mut driver = Driver::new("s", "key a\nassert_state nothing <missing>\nquit");
        assert_eq!(driver.tick(&mut host), Next::Turn);
        assert!(!host.log.iter().any(|line| line.contains("assert")), "{:?}", host.log);
        assert_eq!(driver.tick(&mut host), Next::Turn);
        assert_eq!(driver.tick(&mut host), Next::Quit { status: 0, keep_core: false });
    }

    #[test]
    fn spawns_on_the_foreground_executor() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _task = cx.update(|cx| {
            let (seen, mut host) = (seen.clone(), Mock::new(state()));
            spawn(Driver::new("s", "wait 60000\nquit"), cx, move |driver, cx| {
                host.now = cx.background_executor().now();
                let next = driver.tick(&mut host);
                seen.borrow_mut().push(next);
                next
            })
        });
        cx.run_until_parked();
        cx.advance_clock(ms(59_000));
        cx.run_until_parked();
        assert!(matches!(seen.borrow()[..], [Next::At(_)]), "{:?}", seen.borrow());
        cx.advance_clock(ms(1_000));
        cx.run_until_parked();
        assert_eq!(seen.borrow()[1..], [Next::Quit { status: 0, keep_core: false }]);
    }
}
