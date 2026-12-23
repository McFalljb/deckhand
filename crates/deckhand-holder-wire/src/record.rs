//! What the holder says about a child, about itself and about the core it watches. JSON, and it only grows: a
//! reader ignores fields it doesn't know, and a field that came later is optional.

use serde::{Deserialize, Serialize};

use crate::launch::Size;
use crate::limits::end_of;

/// One child. Sent for each when a core attaches, and again on every change.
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
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        if self.size.is_some_and(|s| !s.fits()) {
            return Err("a size no terminal has");
        }
        numbers_fit(&self.process, &self.input, self.output_base, 0)
    }
}

/// Whether a child's numbers can be true together. What a holder says about a child and what it hands over are both
/// asked this. `held`: how many bytes of output are there from `output_base` on. A record doesn't say, so there it is 0.
pub(crate) fn numbers_fit(process: &Process, input: &Input, output_base: u64, held: usize) -> Result<(), &'static str> {
    let output_end = end_of(output_base, held).ok_or("output that no stream reaches")?;
    if end_of(input.accepted, 0).is_none() {
        return Err("input that no stream reaches");
    }
    if input.written > input.accepted {
        return Err("more input written than accepted");
    }
    match *process {
        Process::Ended { out_end, .. } if out_end < output_end || end_of(out_end, 0).is_none() => Err("an end before the output's"),
        _ => Ok(()),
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
    /// It took too long, and was killed.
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
    /// How the last core left.
    pub after: After,
    /// Why the last upgrade ended with the old holder's copy taking over. It is never upgraded again, and ends with
    /// its children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_failed: Option<String>,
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
