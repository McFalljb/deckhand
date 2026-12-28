//! The catalogue: what an agent gets (`docs/plans/rust-core-rewrite.md` §3.14 B). One entry for each command an agent may
//! use, and every text and schema an agent reads is made from it: the CLI's commands and help, the native tools of each
//! harness, skills, next steps. Nothing about a command is said a second time anywhere.
//!
//! | To find | Look in |
//! |---|---|
//! | what of a command an agent gets | [`offer`], [`Entry`], and the rows in `table` |
//! | how an agent names and gives the arguments | [`Arg`], [`given`] |
//! | the native tools, and which of them each harness gets | [`tools`] |
//! | how a text names a command, a tool or an argument, and who can be told it | [`names`] |
//! | what Deckhand's MCP server tells an agent's harness | [`mcp`] |
//! | what `deckhand help` prints | [`help`] |
//! | what stands in the answer to each command, and whose words those are | [`replies`] |
//! | what the CLI does by itself, without the core | [`Own`] |
//!
//! **An agent gives flat arguments:** each has one name and one plain value, the same name as a flag (`--timeout-ms`) and
//! in a tool's schema (`timeout_ms`). `Arg::into` says where in the command it goes. So no agent has to write
//! `{"at": {"kind": "selector", "selector": "ref=e12"}}`, and the CLI, MCP and Pi make the same command by one function,
//! [`given::command`].
//!
//! Whether a command can start a program isn't said here but in its row of the authority table, by which the core
//! refuses it to an agent without a shell. So the tools and the core can't disagree.
//!
//! What is left out of an entry fails: a new command without a row in `table` doesn't compile, and `gen::catalogue`
//! holds each entry against the command's own type, for `deckhand-gen` and for the tests.

pub(crate) mod args;
pub mod given;
pub mod help;
pub mod mcp;
pub mod names;
pub mod replies;
mod table;
pub mod tools;

use std::{collections::BTreeMap, time::Duration};

use serde_json::Value;

use crate::{
    authority::{Agents, Effect, Row, row},
    command::{Command, CommandName},
    error::ErrorCode,
    json::Typed,
};

/// What agents get of a command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Offer {
    Agents(Entry),
    /// It has no command and no tool: an agent's integration sends it for the agent, a script of `deckhand do`, or another command has it done.
    Integration,
    /// No row of the authority table lets an agent.
    Never,
}

/// Everything that is said of a command to agents, besides `CommandName::about`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    pub does: Does,
    /// In the order in which the help shows them. Those that are given by their place come in that order.
    pub args: &'static [Arg],
    /// What stands behind the command's words in an example that works: `tab_7 ref=e12`.
    pub example: &'static str,
    /// How many bytes one answer has at most, as text and as JSON. The rest is asked for with a cursor: with the command's
    /// own `after`, or with that of whoever shows the answer. **It is for what [`Does::Reads`].** The answer to anything else
    /// is shown whole, however long it is: to ask for the rest would do it again. A refusal has no more than this either way.
    pub budget: u32,
    pub goes_on: GoesOn,
    /// How many seconds whoever sends it waits for the answer, if the command itself wasn't given a time ([`patience`]).
    pub waits: u32,
    /// The rows of this list are told until somebody says that they were read: those with a number up to that of the last one,
    /// which is in this field. Whoever shows the answer says it, of what was shown (`news.seen`). So all of such an answer is
    /// shown at once, and there is no next page of it.
    pub confirms: Option<(&'static str, &'static str)>,
    /// What is said with an answer in which this field is *yes*, by its path: where an agent would go on wrong otherwise.
    pub then: Option<(&'static str, &'static str)>,
    /// It is a tool of its own in every harness, besides being a command.
    pub native: bool,
    /// What it is refused with that other commands aren't. What any command can answer is in `EVERYWHERE`.
    pub errors: &'static [ErrorCode],
    /// What to know about when and how to use it, each as whole sentences. Here another command may be named: whoever
    /// hasn't got that one isn't told the sentence.
    pub advice: &'static [&'static str],
}

/// How whoever reads a list gets what isn't in the answer. It is the command's own type that says it, and that is the same for
/// all of them: `after` is in a reply only if there is more now, and `next` says where to ask again later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoesOn {
    /// The answer has all there is.
    No,
    /// With the reply's `after` as the command's, for as long as there is one.
    After,
    /// The same. And what isn't there yet comes behind the `next` that every answer has.
    AfterAndNext,
}

/// What a command changes. In order: each does more than the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Does {
    /// Nothing that lasts and nothing that anybody else notices, whatever its arguments are. `READS_AND_MORE` do a little
    /// more than read, for the caller alone.
    Reads,
    /// Only what is on the user's screen. It closes nothing and leaves the keyboard where it is.
    Shows,
    /// Something in a page or an app in a tab, where the user can watch, take over and stop it.
    ActsInTab,
    Changes,
}

/// What reads, and does something else for its caller alone. Each says so itself: a message that is read whole counts as
/// read, a `wait` takes the place of the caller's own earlier one, and what a page says is kept from the first look on.
pub const READS_AND_MORE: &[CommandName] = &[CommandName::AgentInbox, CommandName::Wait, CommandName::BrowserConsole, CommandName::BrowserNetwork];

impl Does {
    /// Whether an agent may do it without its harness asking the user each time: what reads or shows, and what it does in a
    /// page or an app, where the user can step in. Deckhand's own rules hold either way.
    pub const fn unasked(self) -> bool {
        !matches!(self, Self::Changes)
    }
}

/// What an answer has at most, unless its entry says otherwise.
pub const ANSWER_BYTES: u32 = 8 << 10;
/// The same for what an agent asked for to read it: a page, an old chat, a report.
pub const READING_BYTES: u32 = 24 << 10;

impl Entry {
    /// What the command takes as its `after` for what comes behind this answer, if there is more now.
    pub fn after(&self, reply: &Typed) -> Option<Value> {
        // (`next` of a list that doesn't grow: `notice.list`, until that is called `after`, too)
        let names: &[&str] = match self.goes_on {
            GoesOn::No => &[],
            GoesOn::After => &["after", "next"],
            GoesOn::AfterAndNext => &["after"],
        };
        names.iter().find_map(|name| field_of(reply, name))
    }
    /// What is said with this answer (`Entry::then`).
    pub fn said_with(&self, reply: &Typed) -> Option<&'static str> {
        let (yes, text) = self.then?;
        (field_of(reply, yes)? == true).then_some(text)
    }
}
fn field_of(reply: &Typed, path: &str) -> Option<Value> {
    let (name, rest) = path.split_once('.').map_or((path, None), |(name, rest)| (name, Some(rest)));
    let field = reply.read::<BTreeMap<String, Typed>>().ok()?.remove(name)?;
    rest.map_or_else(|| field.read().ok(), |rest| field_of(&field, rest))
}

/// How long whoever sends a command waits for its answer: a little longer than whoever does it takes, so that their answer
/// comes first. The CLI and the MCP server both go by this.
pub fn patience(command: &Command) -> Duration {
    const ON_THE_WAY: Duration = Duration::from_secs(5);
    let given = match command {
        Command::BrowserWait(it) => it.timeout_ms,
        Command::AppCall(it) => it.timeout_ms,
        Command::Wait(it) => it.timeout_ms,
        Command::AskUser(it) => it.timeout_ms,
        _ => None,
    };
    let usual = command.name().entry().map_or(WAITS, |entry| entry.waits);
    given.map_or(Duration::from_secs(usual.into()), |ms| Duration::from_millis(ms.get().into()).min(Duration::from_secs(FOR_USER.into())) + ON_THE_WAY)
}
/// In seconds, for most commands.
pub const WAITS: u32 = 30;
/// For what the user is asked: they can be away for days.
pub const FOR_USER: u32 = 7 * 24 * 60 * 60;

/// What any command can be refused with.
pub const EVERYWHERE: &[ErrorCode] = {
    use ErrorCode::*;
    &[
        BadArguments,
        NotFound,
        WrongKind,
        Stale,
        NotPermitted,
        OutOfReach,
        UserOnly,
        GivenLess,
        Unattended,
        SwitchedOff,
        Declined,
        Timeout,
        Cancelled,
        Gone,
        RateLimited,
        TooLarge,
        MachineOffline,
        Internal,
    ]
};

/// One argument, as an agent gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arg {
    pub name: &'static str,
    pub takes: Takes,
    pub many: Many,
    /// The CLI takes it by its place, without its name: `deckhand tab close tab_7`.
    pub by_place: bool,
    pub need: Need,
    /// What it is, as a part of a sentence.
    pub about: &'static str,
    /// Where in the command it goes: `text`, `at.selector`, or `any[].task` for one item of a list for each value.
    pub into: &'static str,
    /// What is said beside it there: `kind` is `selector`.
    pub beside: Option<(&'static str, &'static str)>,
    /// It goes only with one of these other arguments, and with that word of it if there is one: `("place", "tab")`. Its text
    /// and the refusal say so. No schema does: some harnesses flatten conditions between arguments, or drop them. With
    /// `Need::Must` it is needed there.
    pub with: &'static [(&'static str, &'static str)],
    /// A path that says what it is by a name. Not `.`, `..`, `~` or `/`: nobody puts away the folder they are in by mistake.
    pub from_outside: bool,
    /// What the standard input has for it is taken as it came. Of any other text the end of its last line is left out:
    /// whoever types or pipes a message doesn't mean that.
    pub whole: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Need {
    Must,
    /// It may be left out, and this is what happens then: "your own session".
    May(&'static str),
    /// One of several that say the same thing, of which one has to be given. All of them have the same words here, which
    /// name them: "`selector`, or `x` and `y`".
    OneOf(&'static str),
    /// It is this, unless the agent says something else.
    Usually(&'static str),
}

/// What kind of value it is, for a command line, on which everything is a text. The command's own type says the rest:
/// which words there are, what an id looks like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Takes {
    /// A short text: an id, one of a few words, or whatever else its own type holds it to.
    Text,
    /// A name, a title: one line. One with breaks is made one.
    Line,
    /// Of a file or folder. Whoever takes the command from the agent makes it a whole one, from the folder the agent is in.
    Path,
    /// A long one. On a command line `-` stands for what is on its standard input.
    Long,
    Number,
    /// A whole number from this to that. Only for what isn't a command of the core: such a one has a type for it.
    Between(u32, u32),
    /// A day (`2026-12-24`), or a time (`2026-12-24T09:30:00+01:00`). Without a zone it is UTC.
    Time,
    /// Yes or no: `--on`, `--on=false`.
    Truth,
    /// It is given or not, and stands for this JSON.
    Mark(&'static str),
    /// Any JSON. A text that isn't any stands for itself.
    Json,
    /// An object of one line for each of these fields, or only a text for the first, which is needed.
    TextOr(&'static [&'static str]),
    /// Numbers with these names. On a command line with commas between them.
    Numbers(&'static [&'static str]),
    /// The path of a picture. Whoever takes the command from the agent reads the file and sends what is in it.
    Picture,
    /// The path of a folder, whose files are sent.
    Folder,
    /// One of these words. Only for what isn't a command of the core: such a one has a type for it.
    Word(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Many {
    One,
    /// Several ids or words. On a command line with commas between them.
    Commas,
    /// Several texts. On a command line each with its flag, or all that are left if it goes by its place.
    Again,
    /// One text. By its place on a command line, all words that are left.
    Rest,
}

/// Fields of commands that no agent gives, and why. One that isn't here has to have an `Arg`. With a `=`: one kind of it.
pub const NOT_GIVEN: &[(&str, &str)] = &[
    ("generation", "only the window stamps an action with the generation of its provider"),
    ("size", "only a client that shows panes knows it"),
    ("unsaved", "the user decides that, in the window that shows them the text"),
    ("press", "an integration says it of what the user pressed in its panel"),
    ("losing", "the user decides that, in the window that shows them the text"),
    ("losing_work", "the user decides that, in the window that shows them the agent"),
    ("replacing", "the user decides that, in the window that shows them both texts"),
    ("placement", "nothing can be started in a sandbox yet"),
    ("rights", "a profile says what an agent started with it may do"),
    ("flags", "only the user and their scripts give a harness more flags: with them it starts other programs, and asks less"),
    ("launch_revision", "what starts an agent for its integration fills it in"),
    ("use_default_for_now", "the user decides that, when what their project chose can't be read"),
    ("copy", "it is for the user's clipboard"),
    ("required_tools", "a profile names them"),
    ("group", "for a client in which somebody types"),
    ("seen", "whoever shows the news to the agent fills it in"),
    ("attach", "for a client that keeps the document's text up to date"),
    ("interactive", "for a client that keeps the document's text up to date"),
    ("target.doc", "for a client that has typed text of it which isn't sent yet"),
    ("target.for_tab", "for a client that keeps the document's text up to date"),
    ("target.kind=doc", "for a client that has typed text of it which isn't sent yet"),
    ("generated", "for a window, into which the user drops a file"),
    ("unless", "for a client that keeps the list"),
    ("bar.action", "only a plugin has actions that a click could run"),
    ("set.kind=fallback", "only the user sets it"),
    ("set.kind=skip_permissions", "only the user sets it"),
    ("set.kind=use", "only the user sets it"),
    ("set.on", "only the user sets it"),
    ("setting.name=keep_sessions", "only the user sets it"),
    ("setting.name=tidy_projects", "only the user sets it"),
    ("setting.name=atlas_notifications", "only the user sets it"),
    ("setting.name=notifications", "only the user sets it"),
    ("setting.name=close_confirm", "only the user sets it"),
    ("setting.name=stall_minutes", "only the user sets it"),
    ("setting.name=subagent_hours", "only the user sets it"),
    ("owner.kind=unknown", "nobody gives a note to nobody"),
];

/// Every command that agents may use, with what they get of it.
pub fn commands() -> impl Iterator<Item = (CommandName, Entry)> {
    CommandName::ALL.iter().filter_map(|command| Some((*command, command.entry()?)))
}

/// What agents get of this command.
pub const fn offer(command: CommandName) -> Offer {
    table::of(command)
}

impl CommandName {
    /// The entry, if agents may use it.
    pub const fn entry(self) -> Option<Entry> {
        match offer(self) {
            Offer::Agents(entry) => Some(entry),
            Offer::Integration | Offer::Never => None,
        }
    }
    /// The words by which the CLI knows it: `agent mail-cancel`. Made from its name, so that there is no second one.
    pub fn words(self) -> String {
        match self {
            Self::StateGet => "state".into(),
            _ => self.as_str().replace('.', " ").replace('_', "-"),
        }
    }
    /// Its name as a tool: `agent_start`. No name of a command has a `.` where another has a `_`.
    pub fn tool_name(self) -> String {
        self.as_str().replace('.', "_")
    }
}

impl Row {
    /// Whether it can start a program that the caller chose. An agent without a shell is refused it, whichever way it asks.
    pub const fn can_start_programs(&self) -> bool {
        matches!(self.effect, Effect::Programs | Effect::MayStartPrograms)
    }
}

/// What the CLI does by itself: the core has no command for it, and need not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    Do,
    Shot,
    Diagnostics,
}

impl Own {
    pub const ALL: &'static [Self] = &[Self::Do, Self::Shot, Self::Diagnostics];

    pub const fn word(self) -> &'static str {
        match self {
            Self::Do => "do",
            Self::Shot => "shot",
            Self::Diagnostics => "diagnostics",
        }
    }
    pub const fn about(self) -> &'static str {
        match self {
            Self::Do => "Run a JavaScript file that uses Deckhand, for many steps in one go.",
            Self::Shot => "Take a picture of Deckhand's window, or of one panel.",
            Self::Diagnostics => "Show the last lines of Deckhand's own logs, without secrets.",
        }
    }
    pub const fn starts_programs(self) -> bool {
        matches!(self, Self::Do)
    }
    pub const fn entry(self) -> Entry {
        table::own(self)
    }
}

/// The commands whose first word is `name`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Group {
    pub name: &'static str,
    /// What it is about, for whoever may use anything of it. It says nothing of what only some of them may do.
    pub is: &'static str,
    /// What can be done with it, each told to whoever may use that command.
    pub does: &'static [(&'static str, CommandName)],
}
const fn group(name: &'static str, is: &'static str, does: &'static [(&'static str, CommandName)]) -> Group {
    Group { name, is, does }
}

/// The groups of commands, under a heading for several. `deckhand help` is too long with every command in it, so it shows
/// these, and the commands of one when that is asked for.
pub const GROUPS: &[(&str, &[Group])] = {
    use CommandName::*;
    &[
        (
            "Your work",
            &[
                group("state", "what is on the desk, and what waits for the user", &[]),
                group("agent", "other agents", &[("start one", AgentStart), ("write to one", AgentSend), ("see what one does", AgentStatus), ("answer", AgentReply)]),
                group("wait", "until what you started ends, or an answer comes", &[]),
                group("ask-user", "ask the user, and wait for the answer", &[]),
                group("action-item", "questions that can wait for the user, while you go on", &[]),
                group("browser", "web pages, each in a tab", &[("open", BrowserOpen), ("read", BrowserRead), ("act", BrowserClick), ("take pictures", BrowserScreenshot)]),
                group("app", "programs that draw into a tab", &[("open", AppOpen), ("call", AppCall), ("see", AppScreenshot)]),
                group("comment", "what the user noted on pages, apps and code", &[]),
                group("file", "files", &[("show the user one", FileShow), ("find", FileFind), ("move", FileMove), ("trash", FileTrash)]),
                group("memory", "notes of earlier agents, and old chats", &[]),
                group("skill", "the skills agents are offered", &[]),
                group("do", "many steps in one go", &[]),
            ],
        ),
        (
            "The desk",
            &[
                group("project", "the projects on the desk", &[]),
                group("session", "the sessions on the desk", &[]),
                group("conversation", "old and open conversations", &[]),
                group("tab", "the tabs of a session", &[]),
                group("pane", "the parts of a session, side by side", &[]),
                group("shell", "a shell in a tab", &[]),
                group("terminal", "what is typed into a shell", &[]),
                group("doc", "files in an editor", &[]),
                group("changes", "what git says has changed", &[]),
                group("worktree", "the checkouts of a repository", &[]),
                group("dock", "Dry Docks: folders with files of several places", &[]),
                group("view", "what the window shows", &[]),
                group("file-tree", "the tree of files in the window", &[]),
            ],
        ),
        (
            "What runs by itself",
            &[
                group("job", "work that is done by itself, and what came of it", &[]),
                group("service", "programs that Deckhand keeps running", &[]),
                group("plugin", "the plugins", &[]),
                group("atlas", "Deckhand's own agent", &[]),
            ],
        ),
        (
            "Deckhand itself",
            &[
                group("notice", "the bell", &[]),
                group("library", "what all harnesses are given", &[("instructions", LibraryInstructions), ("tools", LibraryTools), ("templates", LibraryTemplateSave)]),
                group("ledger", "what was changed", &[("list", LedgerList), ("undo", LedgerUndo)]),
                group("proposal", "changes that agents propose", &[]),
                group("usage", "the limits of each account", &[]),
                group("request", "your own requests that still run", &[]),
                group("confirm", "your own requests that wait for the user's yes", &[]),
                group("setting", "how Deckhand looks", &[]),
                group("setup", "what Deckhand knows of the login shell", &[]),
                group("shot", "a picture of Deckhand's window", &[]),
                group("diagnostics", "Deckhand's own logs", &[]),
                group("help", "the commands, and one with its arguments", &[]),
                group("quit", "quit Deckhand", &[]),
            ],
        ),
    ]
};

/// Where what agents get of a command contradicts its row: every command that a row lets an agent use has an entry, and no
/// other; what is said to change nothing has a row that says so too; and an entry has a budget.
pub const fn mistake(row: &Row, offer: &Offer) -> Option<&'static str> {
    let may = !matches!(row.agents, Agents::Never);
    match offer {
        Offer::Never if may => Some("agents may use it, so they get an entry"),
        Offer::Never => None,
        Offer::Integration | Offer::Agents(_) if !may => Some("no row lets an agent use it"),
        Offer::Integration => None,
        Offer::Agents(entry) if entry.budget < 1 << 10 => Some("an answer needs some room"),
        Offer::Agents(entry) if entry.budget != ANSWER_BYTES && !matches!(entry.does, Does::Reads) => Some("only what is read has a budget of its own"),
        Offer::Agents(entry) => {
            // (of what is an agent's own, reading may change what counts as read)
            let own = matches!(row.agents, Agents::Itself) && matches!(row.effect, Effect::Lasts) && matches!(entry.does, Does::Reads);
            let quiet = row.act.is_none() && (matches!(row.effect, Effect::None) || own);
            if quiet || matches!(entry.does, Does::Changes) { None } else { Some("its row says that it changes something") }
        }
    }
}
/// With one there, this doesn't compile.
const _: () = {
    let mut i = 0;
    while i < CommandName::ALL.len() {
        let command = CommandName::ALL[i];
        if let Some(why) = mistake(&row(command), &offer(command)) {
            panic!("{}", why);
        }
        i += 1;
    }
};
