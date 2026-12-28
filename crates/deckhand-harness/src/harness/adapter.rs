//! What Deckhand has to know of a coding agent's program to start it and to speak with it. Each has an adapter, in a domain above this
//! one, and whoever puts the core together names it in `AllAbove`.
//!
//! **What is so for every start of a harness is data (`Facts`). What it can't do is a value there, with its reason in words,** and
//! whoever wants it is refused with that before anything has begun. Six things are done by functions, and each has one caller:
//!
//! | | | Asked by |
//! |---|---|---|
//! | `facts` | what is always so | everybody here |
//! | `plan` | the arguments of one start. It is pure: the same is always the same | `start`, `restarts` |
//! | `check_installation` | whether the parts of Deckhand that it needs are there | `looks`, on a worker |
//! | `find` | which conversations are on the disk. It only looks, on a worker | `looks`; the history (`sessions`) |
//! | `act` | gives a prompt, interrupts, reloads. It acts, once | `tell` |
//! | `needs` | whether one of its agents needs what is offered | `needs` in `mod.rs` |

use std::{collections::BTreeMap, fmt, time::Duration};

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Reporter,
    agent::Confinement,
    command::agents::{Applies, OfferKind, Support},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    text::{HarnessId, Line, Text, Wall},
    version::Release,
    view::ExtensionRow,
};
use serde::{Deserialize, Serialize};

use super::{Accounts, Applied, Flags, Has, Installs, Models, Program, Tools, Wish};
use crate::{
    activity::Account,
    engine::{
        Cx, On,
        io::{Outside, files::Files},
    },
    model::{Model, place::Place},
};

/// Evidence of the last complete answer of a conversation kept by a native channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retained {
    pub owner: AgentId,
    pub writer: ChildKey,
    pub revision: u64,
    pub answer: [u8; 32],
    pub folder: Place,
    pub account: Place,
}

/// Evidence for the native channel, from the same checked request that launched the child.
pub struct Opening<'a> {
    /// A native channel can need the catalogue at thread start or resume, not in argv.
    pub library: Option<&'a super::LaunchInputs<'a>>,
    pub talk: &'a super::Talk,
    pub parent: Option<&'a Retained>,
    pub resolved_home: Option<&'a Place>,
    pub one_shot: bool,
}

pub trait Harness: Sync {
    fn facts(&self) -> &'static Facts;
    /// Wait for any adapter data that must be loaded before looking for the program.
    fn before_start(&self, _cx: &Cx<'_>) -> Result<Option<On<()>>, Refusal> {
        Ok(None)
    }
    /// All that is this harness's own of a start. The program, its folder and its token aren't: `start` adds them.
    fn plan(&self, ready: &Ready<'_>) -> Result<Own, Refusal>;
    /// Compose a verified delivery with this adapter's own options. Never silently omit a required mount.
    fn plan_with_library(&self, _ready: &Ready<'_>, _inputs: &super::LaunchInputs<'_>) -> Result<Own, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "This adapter cannot deliver the prepared library."))
    }
    /// A release with only a plain terminal gets no token, integration or automated typing. Say why at start.
    fn plain_terminal(&self, _way: &Way) -> Option<&'static str> {
        None
    }
    /// Some programs must resume in the very folder in which they started.
    fn check_resume(&self, _folder: &Place, _chat: &Conversation) -> Result<(), Refusal> {
        Ok(())
    }
    /// Reserve any native channel in the launch unit, before output can arrive.
    fn open_for(&self, _cx: &mut Cx<'_>, _agent: AgentId, _it: &super::Started, _opening: Opening<'_>) -> Result<(), Refusal> {
        Ok(())
    }
    /// Pin the program's account variable to the folder checked by the launch worker.
    fn pins_home(&self, _way: &Way) -> bool {
        false
    }
    /// Only inherited flags may be omitted, and only when the adapter can say why this is safe.
    fn skip_saved_flags(&self, _way: &Way, _flags: &[String]) -> Option<&'static str> {
        None
    }
    /// None for disk discovery; an error if this adapter requires a retained record and lacks one.
    fn retained(&self, _model: &Model, _wish: &Wish, _home: &Place) -> Result<Option<Retained>, Refusal> {
        Ok(None)
    }
    /// A native handshake can hold the first prompt even after the program starts.
    fn ready(&self, _model: &Model, _agent: AgentId, _what: &Do) -> Can {
        Can::Yes
    }
    /// Which tools and models it has, for what profiles say of them. (Until its adapter says that, nobody can tell.)
    fn has(&self) -> Has<'static> {
        Has { words: &[], tools: None, models: Models::Any }
    }
    /// Refuse a start that would silently lack its integration. Like `find`, this only looks, on a worker.
    fn check_installation(&self, _files: &mut dyn Files, _data: &Place, _installed: Option<&str>) -> Result<(), Refusal> {
        Ok(())
    }
    /// The flags of earlier runs may not grant permission on this one.
    fn fresh_permissions(&self) -> bool {
        false
    }
    /// What the worker must know about this launch before it reads any settings.
    fn preparation(&self, _: &Model, _: &[String]) -> Option<Preparation> {
        None
    }
    /// Per-launch settings, never saved as choices. Runs on the same worker that verifies the account.
    fn prepare(&self, _: &mut dyn Outside, _: &Place, _: &Place, _: &Preparation) -> Prepared {
        Prepared::default()
    }
    /// Read-only names and switches. Never the configuration of a server.
    fn lists(&self, _: &mut dyn Outside, _: &Place) -> Result<Lists, Refusal> {
        Ok(Lists::default())
    }
    /// `home`: the folder of the account.
    fn find(&self, outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found;
    /// Only `tell` calls it, and has asked before whether that can be. What came of it comes. For one that is at work by then, and can
    /// only do it later, that is `not_now`: every other refusal lasts.
    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal>;
    /// Delivers an agent's held startup prompt (`sessions.first`) ahead of any later parked prompt.
    fn first_prompt(&self, cx: &mut Cx<'_>, agent: AgentId, text: Text) -> Result<On<()>, Refusal> {
        self.act(cx, agent, Do::Prompt(text))
    }
    /// Whether an agent of its harness needs this, and whether only a new start helps it. **A stand-in:** whoever sees that files or
    /// versions change says it.
    #[allow(unused_variables, reason = "the names say what each is given")]
    fn needs(&self, model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
        None
    }
    /// Optional Deckhand extensions this harness offers, in manifest order, for `SettingsView`.
    #[allow(unused_variables, reason = "the names say what each is given")]
    fn extensions(&self, model: &Model) -> Vec<ExtensionRow> {
        vec![]
    }
    /// Turns one optional Deckhand extension on or off (`agent.extension`).
    #[allow(unused_variables, reason = "the names say what each is given")]
    fn set_extension(&self, cx: &mut Cx<'_>, extension: &Line, on: bool) -> Result<(), Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, format!("{} has no optional Deckhand extensions.", self.facts().name)))
    }
    /// Adapter-owned isolation, instruction filename, and library delivery capabilities for `agent.capabilities`.
    fn capabilities(&self) -> Capabilities {
        Capabilities { isolation: if self.facts().accounts.is_some() { Support::Partly } else { Support::No }, isolation_note: None, instructions: &[], library: &[] }
    }
}

/// Static capabilities owned by each adapter (derived from the actual adapter and its library exporter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub isolation: Support,
    pub isolation_note: Option<&'static str>,
    pub instructions: &'static [&'static str],
    pub library: &'static [LibraryCap],
}

/// One library delivery row owned by an adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryCap {
    pub kind: &'static str,
    pub can: &'static [&'static str],
    pub applies: Applies,
    pub managed_elsewhere: bool,
    pub note: Option<&'static str>,
}
/// (There is one of each harness.)
impl PartialEq for dyn Harness {
    fn eq(&self, other: &Self) -> bool {
        self.facts().harness == other.facts().harness
    }
}
impl fmt::Debug for dyn Harness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.facts().harness)
    }
}

/// Whom Deckhand can start: each adapter of a coding agent's program. They stand above this domain, which asks here for the one that a
/// wish names. One of `engine::above::Above::others`. Whoever puts a core together makes it, and only this domain sees who is in it.
pub struct AllAbove {
    adapters: &'static [&'static dyn Harness],
    publish: Option<fn(&mut Cx<'_>)>,
}
impl AllAbove {
    pub const fn new(adapters: &'static [&'static dyn Harness]) -> Self {
        Self { adapters, publish: None }
    }
    /// Cores with a library publish their roots whenever Setup or the account list changes.
    pub const fn with_roots(mut self, publish: fn(&mut Cx<'_>)) -> Self {
        self.publish = Some(publish);
        self
    }
    pub(super) fn publish_roots(cx: &mut Cx<'_>) {
        if let Some(publish) = cx.model.given::<Self>().publish {
            publish(cx);
        }
    }
}

/// What is so of a harness, whoever starts it and however.
pub struct Facts {
    /// Its `HarnessId`.
    pub harness: &'static str,
    /// What the user calls it.
    pub name: &'static str,
    /// The name of its program's file.
    pub program: &'static str,
    /// Where it can be, and what says which release it is.
    pub installs: &'static Installs,
    /// Where it keeps everything if no account says otherwise, from the user's home folder.
    pub home: &'static str,
    /// Overrides the home only for programs that inherit the user's environment. Accounts carry their own variable.
    pub home_var: Option<&'static str>,
    /// How it can be run. The first is taken that is as wished, and that the installed release has.
    pub ways: &'static [Way],
    pub flags: &'static Flags,
    /// `None`: it has only the one that is in its home.
    pub accounts: Option<&'static Accounts>,
    /// How a text is typed for it. `None`: Deckhand never does (`Cans::prompt` has the reason in words).
    pub types: Option<&'static Types>,
}
/// How a text gets into the line in which the user writes to it: always as one paste, and then a key that sends it off.
#[derive(Debug, PartialEq)]
pub struct Types {
    /// With one of these as its first sign a text is a command there.
    pub commands: &'static [char],
    /// A word that begins like this does more than say something, as a file's name after `@` would attach that file. Of two parts: how
    /// it begins, and which signs can follow. `None`: any that isn't a space.
    pub words: &'static [(&'static str, Option<&'static [char]>)],
    /// What stands before and after a pasted text.
    pub paste: [&'static str; 2],
    pub enter: &'static str,
    /// So long after it has read the paste. Sooner some take the key for a part of that.
    pub rests: Duration,
    /// Its hooks begin only with its first prompt. So until then it is enough that its own terminal has said that it is idle (OSC 7501),
    /// and not that it says nothing. **Only for a harness of which recorded output shows that it never says so in a dialog of its start,**
    /// like whether a folder is trusted or how to sign in: Enter would answer that.
    pub begins_silent: bool,
}
/// One way to run it.
#[derive(Debug, PartialEq)]
pub struct Way {
    /// Somebody can sit at it. Else Deckhand reads what it prints.
    pub terminal: bool,
    /// The first release that has this way.
    pub from: Release,
    pub reporter: Reporter,
    pub can: Cans,
}
/// What can be had of an agent that runs in this way.
#[derive(Debug, PartialEq)]
pub struct Cans {
    // when it starts
    pub goes_on: Can,
    pub copies: Can,
    /// `NotYet`: it takes one once it runs, and whoever starts it has it until then (`Begun::prompt`).
    pub first_prompt: Can,
    pub model: Can,
    pub thinking: Can,
    // while it runs
    pub prompt: Can,
    pub interrupt: Can,
    pub reload: Can,
    pub rename: Can,
    /// It goes on with another model.
    pub switch: Can,
}
/// In words for the user, as a whole sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Can {
    Yes,
    /// It will be able to, by itself.
    NotYet(&'static str),
    No(&'static str),
}
impl Can {
    pub(super) fn or_refused(self) -> Result<(), Refusal> {
        match self {
            Self::Yes => Ok(()),
            Self::NotYet(why) => Err(Refusal::new(ErrorCode::NotNow, why)),
            Self::No(why) => Err(Refusal::new(ErrorCode::Unsupported, why)),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Preparation {
    pub flags: Vec<String>,
    pub installation: Option<Place>,
    pub status_line: bool,
    pub restricted: bool,
}
#[derive(Clone, Default, PartialEq)]
pub struct Prepared {
    /// Bundled Claude roles for starts without a staged library. Never a user choice.
    pub bundled_agents: Option<String>,
    pub flags: Vec<String>,
    pub sets: BTreeMap<String, Option<String>>,
    pub warnings: Vec<Line>,
    pub permission_mode: Option<Line>,
    /// Same preparation evaluated with `--setting-sources project,local`, used when staged delivery adds it.
    pub managed_only: Option<Box<Prepared>>,
}
// Neither flags nor environment values belong in logs.
impl fmt::Debug for Preparation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Preparation")
    }
}
impl fmt::Debug for Prepared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Prepared")
    }
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lists {
    pub plugins: BTreeMap<String, bool>,
    pub servers: BTreeMap<String, Option<String>>,
}

/// What an adapter goes by: the wish, and what was found and decided about it.
pub struct Ready<'a> {
    pub model: &'a Model,
    /// With the model, how much it thinks and the flags that all of that comes to.
    pub wish: &'a Wish,
    /// Who said the first two of these. **What is `From::Before` nobody has said now:** an agent that goes on can have another model by then
    /// than the one that it was started with, and an adapter can leave that to its program.
    pub applied: &'a Applied,
    pub way: &'static Way,
    pub program: &'a Program,
    /// `None`: this harness has no accounts. **What tells its program which one it is by a variable, whoever starts it sets:** an adapter
    /// says it only where that is an argument (`Accounts::var`).
    pub account: Option<&'a Account>,
    /// What it is given with the start. (One that it takes only later isn't here.)
    pub prompt: Option<&'a Text>,
    /// The discovered transcript file on disk when resuming an existing conversation (`Talk::GoesOn`).
    pub conversation_file: Option<&'a Place>,
    /// It is to be kept from this, and is to have no shell if that says so. If the harness can't, the adapter needn't say it: what it
    /// says in `Own` is compared.
    pub confine: Confinement,
    pub shell: bool,
    /// Which tools it gets, by its profile. `None`: whatever it has. (What the two above take away isn't here.)
    pub tools: Option<&'a Tools>,
    /// A name for a conversation that nobody ever had, for a harness that lets others choose it: a UUID.
    pub fresh: &'a str,
    /// Deckhand's data folder, where the installed core has its programs and integrations.
    pub data: &'a Place,
    /// The running core's own installation folder, even while another version is chosen.
    pub installed: Option<&'a str>,
}
pub struct Own {
    /// No secret is in them: every program of the user's can read them.
    pub args: Vec<String>,
    /// A variable that it is given, or that it mustn't have.
    pub sets: BTreeMap<String, Option<String>>,
    /// The conversation that will run in it. `None`: the harness chooses the name itself, and the first report says it.
    pub conversation: Option<ConversationId>,
    /// What it is kept from, started like that.
    pub confinement: Confinement,
    /// It can run commands.
    pub shell: bool,
}

/// What can be wanted of an agent that runs.
#[derive(Clone, PartialEq)]
pub enum Do {
    Prompt(Text),
    Interrupt,
    /// It reads its settings and extensions once more.
    Reload,
    Rename(Line),
    Model(Line),
}

pub enum Which<'a> {
    One(&'a ConversationId),
    All,
}
/// What is on the disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub them: Vec<Conversation>,
    /// An error: something couldn't be looked at. **So one that isn't among `them` may be there all the same.**
    pub whole: Result<(), Refusal>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub conversation: ConversationId,
    /// The verified transcript, when the harness resumes by path.
    pub file: Option<Place>,
    /// Where its agent worked.
    pub folder: Option<Place>,
    pub began: Option<Wall>,
}

/// All that a core knows.
pub(super) fn all(model: &Model) -> &'static [&'static dyn Harness] {
    model.given::<AllAbove>().adapters
}
/// The adapter of a harness.
pub fn of(model: &Model, harness: &HarnessId) -> Result<&'static dyn Harness, Refusal> {
    let its = all(model).iter().find(|it| it.facts().harness == harness.as_str());
    its.copied().ok_or_else(|| Refusal::new(ErrorCode::Unsupported, format!("This Deckhand can't start {harness}.")))
}
pub(super) fn id(harness: &dyn Harness) -> HarnessId {
    harness.facts().harness.parse().expect("a harness has a name that is one")
}
