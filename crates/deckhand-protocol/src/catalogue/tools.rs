//! The native tools: what an agent can call without a shell. They exist only where a call is better than a command: it
//! waits for long, asks the user, carries a text to another agent, or gives back a picture. Everything else is the CLI's.
//!
//! | Tool | In |
//! |---|---|
//! | nine commands, those whose entry is `native` | every harness |
//! | `deckhand_read`, `deckhand_run` | where the agent's shell is off, or can't reach Deckhand |
//! | `bg_shell`, `bg_control`, `workflow` | Pi, which runs them itself. The first two only where the shell is on |

use std::collections::BTreeMap;

use super::{
    Arg, Does,
    Takes::{Json, Long, Number, Path, Text, Word},
    args::{may, must, on},
    given::{self, Edge, Named},
};
use crate::{
    authority::{Effect, row},
    command::{Command, CommandName, agents::ImageData},
    error::{ErrorCode, Refusal},
    json,
    text::HarnessId,
};

/// No harness is given more. Half of the bytes that v1 allowed itself for Antigravity, which drops what is over its own limit
/// without a word.
pub const TOOLS_MAX: usize = 12;
/// The names, descriptions and schemas of all of a profile's tools together, as JSON.
pub const DEFINITIONS_BYTES_MAX: usize = 16 << 10;

/// The harnesses that Deckhand knows by themselves, and any other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    Pi,
    Claude,
    Codex,
    Antigravity,
    Copilot,
    /// One that speaks ACP.
    Other,
}

impl Harness {
    pub const ALL: &'static [Self] = &[Self::Pi, Self::Claude, Self::Codex, Self::Antigravity, Self::Copilot, Self::Other];

    pub fn of(harness: &HarnessId) -> Self {
        match harness.as_str() {
            "pi" => Self::Pi,
            "claude" => Self::Claude,
            "codex" => Self::Codex,
            "antigravity" => Self::Antigravity,
            "copilot" => Self::Copilot,
            _ => Self::Other,
        }
    }
    /// What the harness puts before a tool's own name when it shows it to its model. `None`: nobody has seen yet what this
    /// one does, and its adapter finds out.
    pub const fn prefix(self) -> Option<&'static str> {
        match self {
            Self::Pi => Some(""),
            // (of a plugin's server: the plugin's name, and then the server's)
            Self::Claude => Some("mcp__plugin_deckhand_deckhand__"),
            Self::Codex => Some("mcp__deckhand__"),
            Self::Antigravity | Self::Copilot | Self::Other => None,
        }
    }
}

/// Which tools an agent is offered. What its policy or its role keeps from it is left out of these (`Profile::offered`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    pub harness: Harness,
    /// Whether it has a shell in which `deckhand` works. Not if the user switched its shell off, and not if its sandbox
    /// keeps the shell from Deckhand's socket.
    pub shell: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// The command of the same name.
    Command(CommandName),
    /// `deckhand_read`: one command of the CLI that only reads.
    Read,
    /// `deckhand_run`: any other one that starts no program.
    Run,
    Local(Local),
}

/// `harness_local`: tools that run in the harness itself, so there is no command for them. Only Pi has any. Its extension
/// does what is said here, and reports the tasks they start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    BgShell,
    BgControl,
    Workflow,
}

impl Profile {
    pub fn all() -> impl Iterator<Item = Self> {
        Harness::ALL.iter().flat_map(|harness| [true, false].map(|shell| Self { harness: *harness, shell }))
    }

    pub fn tools(self) -> Vec<Tool> {
        let native = CommandName::ALL.iter().filter(|command| command.entry().is_some_and(|entry| entry.native));
        let mut tools: Vec<_> = native.map(|command| Tool::Command(*command)).collect();
        if !self.shell {
            tools.extend([Tool::Read, Tool::Run]);
        }
        if self.harness == Harness::Pi {
            let local = [Local::BgShell, Local::BgControl, Local::Workflow];
            tools.extend(local.into_iter().filter(|local| self.shell || !local.starts_programs()).map(Tool::Local));
        }
        tools
    }

    /// Those that this agent may use at all. `may` is asked about each: for a command `authority::offers`, for its rights.
    /// `deckhand_read` and `deckhand_run` aren't for Deckhand's own helpers and read-only jobs (§3.14 C).
    pub fn offered(self, may: impl Fn(Tool) -> bool) -> Vec<Tool> {
        self.tools().into_iter().filter(|tool| may(*tool)).collect()
    }

    /// How a text for this agent names a command: as a tool, as this harness shows it, or as a line for its shell or for
    /// `deckhand_run`. `given`: its tools, as they are registered. `None` for what it can't do: it is the user's, it isn't
    /// among its tools, or it starts a program and this agent's shell is off.
    pub fn says(self, command: CommandName, given: &[Tool]) -> Option<String> {
        let entry = command.entry()?;
        let tool = |tool| given.contains(&tool).then(|| self.shows(tool));
        let line = format!("`deckhand {}`", command.words());
        match (entry.native, self.shell) {
            (true, _) => tool(Tool::Command(command)),
            (false, true) => Some(line),
            (false, false) if by_line(command) => {
                let reads = if entry.does == Does::Reads { tool(Tool::Read) } else { None };
                Some(format!("{} with {line}", reads.or_else(|| tool(Tool::Run))?))
            }
            (false, false) => None,
        }
    }
    /// What this agent can do about a refusal. `given`: as for `says`.
    pub fn next_step(self, code: ErrorCode, given: &[Tool]) -> String {
        code.next_step().text(|command| self.says(command, given))
    }

    /// A tool's name as the agent sees it in its list.
    pub fn shows(self, tool: Tool) -> String {
        match self.harness.prefix() {
            Some(prefix) => format!("`{prefix}{}`", tool.name()),
            None => format!("Deckhand's tool `{}`", tool.name()),
        }
    }
}

impl Tool {
    pub fn name(self) -> String {
        match self {
            Self::Command(command) => command.tool_name(),
            Self::Read => "deckhand_read".into(),
            Self::Run => "deckhand_run".into(),
            Self::Local(Local::BgShell) => "bg_shell".into(),
            Self::Local(Local::BgControl) => "bg_control".into(),
            Self::Local(Local::Workflow) => "workflow".into(),
        }
    }
    pub const fn about(self) -> &'static str {
        match self {
            Self::Command(command) => command.about(),
            Self::Read => "Run one `deckhand` command that only reads: pages, apps, files, your mail, notes, the desk. It changes nothing but what counts as read. `deckhand help` lists the commands.",
            Self::Run => "Run one `deckhand` command that changes something: act in pages and apps, show files, arrange tabs. It can't start programs. `deckhand help` lists the commands.",
            Self::Local(Local::BgShell) => {
                "Start something that goes on beside your work: a command, a watch on what one prints, or a timer. You are told when it ends or matches, and `wait` waits for it, so never sleep or look again and again."
            }
            Self::Local(Local::BgControl) => "List what you started with `bg_shell`, or stop one of it.",
            Self::Local(Local::Workflow) => "Run several agents by a plan: one after the other, side by side, or one for each item. For a single agent use `agent_start`.",
        }
    }
    pub fn args(self) -> &'static [Arg] {
        const LINE: Arg = must("command", Long, "one command, as you would type it in a shell: `deckhand browser read tab_7`");
        const INPUT: Arg = may("input", Long, "a long text, which a `-` in the command stands for", "nothing");
        const TASK: Arg = must("id", Text, "a task's id, like `task_3`");
        match self {
            Self::Command(command) => command.entry().map_or(&[], |entry| entry.args),
            Self::Read | Self::Run => const { &[LINE, INPUT] },
            Self::Local(Local::BgShell) => {
                const {
                    &[
                        must("command", Long, "a shell command").one_of(STARTS),
                        TASK.about("watch what this running command prints, instead of starting one").one_of(STARTS),
                        must("after_ms", Number, "a timer: you are woken once after so many milliseconds. Only for what no command can see").one_of(STARTS),
                        may("prompt", Long, "with `after_ms`: what you are to do then", "you are only woken"),
                        may("watch", Text, "tell you of each line that matches this JavaScript regular expression. `.*` is every line", "only its end is told"),
                        on("detached", "it is a server that is to go on: you don't wait for its end", "you count as working until it ends"),
                        may("folder", Path, "where it runs", "your own folder"),
                        on("elsewhere", "another program does the work, like Docker or a build on a server, so it may be quiet here for long", "you are told when nothing happens in it any more"),
                        may("timeout_ms", Number, "a `command` is stopped after so many milliseconds. With `id` only the watch ends then, and the command goes on", "it runs until it ends"),
                    ]
                }
            }
            Self::Local(Local::BgControl) => {
                const {
                    &[
                        must("action", Word(&["list", "stop"]), "`list` what runs and what ended last, or `stop` one"),
                        TASK.about("with `stop`: which one, like `task_3`").may("only `list` works"),
                        on("watch_only", "with `stop`: end only the watch, and leave the command running", "the command and all it started are ended"),
                    ]
                }
            }
            Self::Local(Local::Workflow) => {
                const {
                    &[
                        must(
                            "steps",
                            Json,
                            "a list of `{\"agent\": a profile, \"prompt\": what it is to do}`. In a prompt `{previous}` stands for the result of the step before. A list in the list runs side by side",
                        ),
                        may("prompt", Long, "what all of it is about, for `{task}` in the steps", "the steps say it"),
                        may("folder", Path, "where the agents work", "your own folder"),
                        on("worktrees", "give each of those that run side by side a checkout of its own", "they share the folder"),
                    ]
                }
            }
        }
    }
    pub const fn starts_programs(self) -> bool {
        match self {
            Self::Command(command) => row(command).can_start_programs(),
            Self::Read | Self::Run => false,
            Self::Local(local) => local.starts_programs(),
        }
    }
}
const STARTS: &str = "`command`, `id` or `after_ms`";

impl Local {
    pub const fn starts_programs(self) -> bool {
        match self {
            Self::BgShell | Self::BgControl => true,
            Self::Workflow => false,
        }
    }
}

/// Whether these two tools take it. The core refuses such an agent a command that starts a program, too, whichever way it
/// asks. One that only may start one is left to the core.
fn by_line(command: CommandName) -> bool {
    row(command).effect != Effect::Programs
}

/// What came of a line for `deckhand_read` or `deckhand_run`: the command to send, as the calling agent.
pub fn line(tool: Tool, line: &str, input: Option<&str>, edge: &impl Edge) -> Result<Command, Refusal> {
    let typed = given::split(line)?;
    let Some((named, rest)) = given::find(&typed) else {
        return Err(Refusal::new(ErrorCode::UnknownCommand, format!("There is no command “{}”.", json::short(line))));
    };
    let Named::Command(command) = named else {
        return Err(Refusal::new(ErrorCode::UserOnly, format!("`deckhand {}` needs a shell, and yours is off or can't reach Deckhand.", named.words())));
    };
    let entry = command.entry().expect("`find` knows only those with one");
    let refuse = |why: &str| Err(Refusal::new(ErrorCode::UserOnly, format!("`deckhand {}` {why}", command.words())));
    if !by_line(command) {
        return refuse("starts a program, and your shell is off.");
    }
    if tool == Tool::Read && entry.does != Does::Reads {
        return Err(Refusal::new(ErrorCode::BadArguments, format!("`deckhand {}` changes something, and this tool only reads. The one for that is `deckhand_run`, if you have it.", command.words())));
    }
    let given = given::words(entry.args, rest, &WithInput { edge, input })?;
    given::command(command, given, edge)
}

/// The same place, with the text that came along as the standard input.
struct WithInput<'a, E> {
    edge: &'a E,
    input: Option<&'a str>,
}
impl<E: Edge> Edge for WithInput<'_, E> {
    fn whole(&self, path: &str) -> String {
        self.edge.whole(path)
    }
    fn input(&self) -> Result<String, String> {
        self.input.map(Into::into).ok_or_else(|| "A `-` stands for `input`, and there is none.".into())
    }
    fn picture(&self, path: &str) -> Result<ImageData, String> {
        self.edge.picture(path)
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        self.edge.folder(path)
    }
}
