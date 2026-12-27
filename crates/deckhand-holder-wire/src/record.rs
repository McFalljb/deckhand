//! What the holder says about a child, about itself and about the core it watches. JSON, and it only grows: a
//! reader ignores fields it doesn't know, and a field that came later is optional.

use serde::{Deserialize, Serialize};

use crate::launch::{Kind, Size};
use crate::limits::{LABEL_MAX, end_of};

/// One child. Sent for each when a core attaches, and again when its process, its program or its input changed. What the
/// core did itself is no news: `CONFIRM`, `RESIZE`, and how much of its own `INPUT` was accepted, which is all that wasn't
/// refused. Neither is where a terminal's last output begins. After a `Code::InputFull` some is `written` before there is
/// room, and that is news.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildRecord {
    /// As the launch had it.
    pub label: String,
    pub process: Process,
    /// Its first process, once it runs. It stays here when that has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<Program>,
    pub input: Input,
    /// Where the output that is still held begins.
    pub output_base: u64,
    /// So far any core was sent its output. What it asked in that is answered already, or never will be: a terminal that is
    /// drawn from it once more doesn't answer it again.
    #[serde(default, skip_serializing_if = "is_none_yet")]
    pub told: u64,
    /// End of the retained stderr stream. An ended stdio record may precede both streams on the link.
    #[serde(default, skip_serializing_if = "is_none_yet")]
    pub errors_end: u64,
    /// How long ago it was started, so that a new core doesn't start the clock again.
    pub age_ms: u64,
    /// A terminal's size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// A holder that took over from a failed upgrade holds it, and isn't its parent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adopted: bool,
}

impl ChildRecord {
    /// Whether a child of this kind can be so. What a holder says of a child is asked this at both ends of the wire, and
    /// what it hands over too.
    pub fn check(&self, kind: Kind) -> Result<(), &'static str> {
        let Self { process, input, output_base, told, .. } = self;
        if self.label.len() > LABEL_MAX {
            return Err("a label that is too long");
        }
        if self.size.is_some_and(|s| !s.fits()) || self.size.is_some() != (kind == Kind::Terminal) {
            return Err("a size that isn't a terminal's");
        }
        let started = matches!(process, Process::Running | Process::Ended { .. });
        if self.program.is_some() != started || self.program.is_some_and(|p| p.pid <= 1) {
            return Err("a child without its process");
        }
        // Nothing is known of its end yet, so it may as well be here
        let out_end = if let Process::Ended { out_end, .. } = process { out_end } else { output_base };
        if out_end < output_base || end_of(*out_end, 0).is_none() {
            return Err("output that ends before it begins, or beyond any stream");
        }
        if end_of(*told, 0).is_none() || matches!(process, Process::Ended { out_end, .. } if told > out_end) {
            return Err("more was sent of its output than there is");
        }
        let right = match input.state {
            InputState::Open => matches!(process, Process::Starting | Process::Running) && input.written <= input.accepted,
            InputState::Closed => input.written == input.accepted,
            InputState::Broken => input.written <= input.accepted,
        };
        if !right || end_of(input.accepted, 0).is_none() {
            return Err("input that doesn't add up");
        }
        if end_of(self.errors_end, 0).is_none() || (kind != Kind::Stdio && self.errors_end != 0) {
            return Err("invalid stderr position");
        }
        if kind == Kind::Service && (input.state, input.accepted, *out_end, *told) != (InputState::Broken, 0, 0, 0) {
            return Err("a stream that a service doesn't have");
        }
        Ok(())
    }
}

/// A process: its id, and when it was born, as the system counts it. The two together are never used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub pid: i32,
    pub born: u64,
    /// What it ran when it was started. An `exec` changes neither its id nor its birth, but this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<File>,
}

/// A program's file, by the numbers of its device and of itself there: a path can name another one by now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub device: u64,
    pub inode: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Process {
    /// Not yet known whether the program runs.
    Starting,
    Running,
    /// It never ran. `errno` is the system's reason.
    Failed {
        step: Step,
        errno: i32,
    },
    /// The first process has ended. Neither code nor signal: how is not known. Its own output ends at `out_end`,
    /// even if something it started still writes; the holder passes on nothing after it.
    Ended {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<i32>,
        out_end: u64,
    },
}

/// What a start failed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// No descriptor, terminal or process was left.
    Prepare,
    /// A service's log.
    Log,
    /// A service's lock. `EWOULDBLOCK` means that it runs already.
    Lock,
    Folder,
    Program,
    /// It took too long, was killed, and is certain never to have run.
    Time,
}

/// A child's input. `accepted` bytes will be written, `written` ones are in the pipe; neither means read. Text that only
/// an idle shell gets isn't counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    pub state: InputState,
    pub accepted: u64,
    pub written: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputState {
    /// Also when its end was asked for and the rest is still being written: the core knows what it asked.
    Open,
    /// All that was accepted is written, and the end too.
    Closed,
    /// The child reads no more; it may live on. A service never has any input.
    Broken,
}

/// The holder itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolderRecord {
    pub pid: i32,
    /// Rises with every change of the holder's code. A core offers an older one an upgrade, never a newer one.
    pub revision: u32,
    /// How the last core left. (One that became a newer version left no word, so that one reads [`After::Crash`] here.)
    pub after: After,
    /// Why the last upgrade ended with the old holder's copy taking over. It is never upgraded again, and ends with
    /// its children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_failed: Option<String>,
    /// Whether its children go on without a core, as it was told last (`KEEP`). Left out if they do.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub keeps_sessions: bool,
}

// (for a field that a holder of before didn't have)
pub(crate) fn yes() -> bool {
    true
}
pub(crate) fn is_yes(it: &bool) -> bool {
    *it
}
pub(crate) fn is_none_yet(count: &u64) -> bool {
    *count == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum After {
    /// There was none.
    Nothing,
    Goodbye,
    /// It went without a word.
    Crash,
    /// The holder replaced itself.
    Upgrade,
}

/// How the watch over the core stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Supervision {
    pub attached: bool,
    /// Cores in a row that failed.
    pub failures: u32,
    /// It starts none any more.
    pub gave_up: bool,
    /// The core before this one is installed too, and can be asked for.
    pub previous: bool,
}

/// What is in front in a terminal, as far as the system knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Front {
    /// The process group in front; 0: not known.
    pub group: i32,
    /// It is the child's own group, so nothing the child started is in front.
    pub own: bool,
    /// The child's first process still runs the file it was started with ([`Program::file`]). False if that isn't known.
    pub same_program: bool,
    /// Keys come one by one, as a shell wants them at its prompt.
    pub line_editing: bool,
}
