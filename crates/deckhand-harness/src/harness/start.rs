//! From what somebody wishes to a program that runs. **Whoever wants an agent, the user, another agent, a job or Atlas, says it with a
//! `Wish`, and nobody else makes a `LaunchPlan` of one.**
//!
//! ```text
//! let looks = harness::looks(cx, &wish)?;          // refuses what can be known now
//! cx.wait(on::work(looks), Step { … })             // a worker finds the program and the conversation
//! let facts = harness::effective_launch(cx, &wish, &saw)?;
//! // Gather, stage and verify for those facts. In the handoff turn, repeat the choice:
//! let begun = harness::start_prepared(cx, &wish, &saw, &facts, &inputs)?;
//! ```
//!
//! | Refused, in this order | |
//! |---|---|
//! | no adapter; a sandbox | `unsupported`, `no_sandbox` |
//! | the harness can't do it | `unsupported`, in its adapter's words |
//! | a flag that is Deckhand's to give, or that whoever starts it may not | `bad_arguments` |
//! | what was chosen there can't be read | `choices_unreadable` |
//! | the account isn't there | `not_found`, or `project_choice_gone` if the project chose it |
//! | a newer Deckhand has written a record of this agent | `core_outdated` |
//! | somebody else has the conversation, or may have it: `started` | `still_running`, `busy` |
//! | it would be on another account by now than when it was looked for. Nobody tries that again by themselves: `Looks::same_account` | `not_now` |
//! | what was looked for was something else: its conversation, or its own last program, is another one by now | `stale` |
//! | its program isn't there, or too old | `not_installed`. If it couldn't be looked for everywhere, `busy` |
//! | the conversation isn't on the disk | `gone`. If it couldn't be looked for everywhere, why |
//! | it may not be there | as `policy` says it |
//! | it can't be kept to what its starter gives it | `cant_narrow` |
//! | it doesn't have a tool that it needs | `missing_tools` |
//! | the holder can't now | as `launch` says it |
//!
//! **One agent starts again** in the same way, with `restarts` in the step: its old program is ended first, as two would write into one
//! conversation. So nothing is ended before all of that was asked.

use std::{collections::BTreeMap, fmt, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    launch::{Role, Size},
};
use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Placement},
    catalogue::tools::{self, Profile, Tool},
    error::{Detail, ErrorCode, HeldDetail, Refusal},
    id::{AgentId, ConversationId, ProjectId, SessionId, TabId},
    policy::{AgentRights, Bounds},
    text::{AccountName, HarnessId, Line, Sha256, Text, Wall},
    version::Release,
};
use serde::{Deserialize, Serialize};

use super::{
    Applied, From, Harnesses, Picked,
    accounts::{self, Sure},
    adapter::{self, Can, Facts, Found, Harness, Own, Ready, Way, Which},
    choices::{self, Settled},
    composer,
    find::{self, Places, Shell},
    flags, node,
    started::{self, Doubt, Others, Row, Started},
};
use crate::{
    activity::{self, Known, Title},
    engine::{
        Cx, On, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Id, Kind, Last, Over},
        },
    },
    launch::{self, Env, For, LaunchPlan, Launches, Owner, Speaker, Speaks, Spec, not_now},
    model::{Model, place::Place, rows::Unread},
    policy::{self, Origin, StartedBy},
    views::See,
    workspace::{self, WorksIn},
};

#[derive(Clone, PartialEq)]
pub struct Wish {
    pub agent: AgentId,
    /// Whose program it will be. An agent in a tab goes on; every other one is started for a result.
    pub owner: Owner,
    pub session: Option<SessionId>,
    pub harness: HarnessId,
    pub by: StartedBy,
    /// The user wants it, just now, and sees what comes of it.
    pub by_hand: bool,
    /// Whoever begins it gives its flags themselves, and may give those that weaken it: the user, or their script.
    pub gives_flags: bool,
    /// It goes on, and it isn't the user who does it. Then flags that weaken it stay written down, and it is started without any, but
    /// kept from all that it was kept from with them.
    pub unwatched: bool,
    /// What was chosen for its project can't be read, and it is started without, this once: only the user at this window can want that.
    pub use_default_for_now: bool,
    /// The programs that the user has agreed to go on beside, whatever becomes of that. **Only `agreed` says which.** Nobody can be asked
    /// for a job: none.
    pub warned: Vec<ChildKey>,
    pub project: Option<ProjectId>,
    pub folder: Place,
    pub placement: Placement,
    /// `None`: that of one that goes on stays.
    pub title: Option<Title>,
    pub talk: Talk,
    /// Atlas has its own session store and prompt chain, independent of a project's conversations.
    pub atlas: Option<Box<AtlasLaunch>>,
    /// It is there, and does everything once more in a new conversation: then that one is its starter's as well.
    pub anew: bool,
    pub chosen: Chosen,
    /// What its profile makes of that: `pick::on`.
    pub picked: Option<Picked>,
    pub prompt: Option<Text>,
    /// Without these it isn't started.
    pub tools: Vec<Line>,
    /// `None`: it has no terminal.
    pub size: Option<Size>,
}
#[derive(Clone, PartialEq)]
pub struct AtlasLaunch {
    pub session_dir: Place,
    /// The verified file to resume or copy, not a name to look up in the adapter's usual store.
    pub source: Option<Place>,
    /// A retry writes the same copy, never a second one.
    pub fork_id: Option<ConversationId>,
    pub extra_args: Vec<String>,
}
#[derive(Clone, PartialEq)]
pub enum Talk {
    New,
    /// `began`: when that was, if somebody knows. `or_new`: it never talked, so its harness may not have written it down. Then it begins a
    /// new one, if this one surely isn't there.
    GoesOn {
        conversation: ConversationId,
        began: Option<Wall>,
        or_new: bool,
    },
    /// A new one that begins with all of this one. That may go on meanwhile.
    CopyOf(ConversationId),
}
/// What whoever wishes it said themselves, and nothing that follows from a setting.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Chosen {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountName>,
    /// Word by word. There can be a secret in them: **what stands behind a flag is for the user at this machine alone.**
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    /// The user gave each of these flags that weakens, themselves. **`start` writes it down,** and nobody else says it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_user: bool,
    /// No more than this, whatever its profile says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rights: Option<Box<Bounds>>,
}
/// (Neither tells its prompt or its flags: this ends in logs.)
impl fmt::Debug for Wish {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Wish({} for {})", self.harness, self.agent)
    }
}
impl fmt::Debug for Chosen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Chosen({} flags)", self.flags.len())
    }
}
impl Wish {
    fn tab(&self) -> Option<TabId> {
        if let Owner::Tab(tab) = self.owner { Some(tab) } else { None }
    }
    /// The conversation that it wants to write into.
    pub(super) fn goes_on(&self) -> Option<(&ConversationId, Option<Wall>)> {
        match &self.talk {
            Talk::GoesOn { conversation, began, .. } => Some((conversation, *began)),
            Talk::CopyOf(_) => Some((self.atlas.as_ref()?.fork_id.as_ref()?, None)),
            Talk::New => None,
        }
    }
}

/// The very file that is started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub at: Place,
    pub is: Id,
    /// `None`: nobody could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Release>,
}
/// What a worker saw. A later step looks once more instead of keeping it.
#[derive(Debug, Clone, PartialEq)]
pub struct Saw {
    /// What for: it counts for nothing else.
    pub looked: Looks,
    pub prepared: Option<super::Prepared>,
    /// Resolved on this lookup, never read from disk by the writer.
    pub resolved_home: Option<Place>,
    pub program: Sought,
    /// If it is to go on with one, or with a copy.
    pub conversation: Option<Found>,
    /// The checkout that its folder is in.
    pub works_in: WorksIn,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Sought {
    There(Program),
    NotThere,
    /// It wasn't found, and something couldn't be looked at.
    Unsure(Refusal),
}
/// It runs, or will.
#[derive(Debug, PartialEq)]
pub struct Begun {
    pub child: ChildKey,
    /// For whoever wished it.
    pub warnings: Vec<Line>,
    /// It couldn't be given this with its start, and is to get it once `can` says so.
    pub prompt: Option<Text>,
}

/// What the selected program will run with, after choices, profiles, flags and version gates.
/// Compare this again in the turn that starts it; a prepared export belongs to exactly these facts.
#[derive(Clone, PartialEq)]
pub struct EffectiveLaunch {
    pub project: Option<ProjectId>,
    pub folder: Place,
    pub harness: HarnessId,
    pub account: Option<Place>,
    /// Copy this unchanged into `GiveRequest`, including on revalidation. Jobs do not inherit the interactive Pi override.
    pub pi_home: Option<Place>,
    pub resolved_home: Option<Place>,
    pub model: Option<Line>,
    pub user_args: Vec<String>,
    pub version: Option<Release>,
    pub terminal: bool,
    pub plain_terminal: bool,
    pub shared_profile: bool,
    pub is_atlas: bool,
    pub is_chat: bool,
    pub mcp: McpFacts,
}
impl fmt::Debug for EffectiveLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EffectiveLaunch({})", self.harness)
    }
}

/// Only names, never server settings. `None` means the file was absent, not unreadable.
#[derive(Debug, Clone, PartialEq)]
pub enum McpFacts {
    NotApplicable,
    /// Preserve this as the launch request's isolation problem; the library decides whether it matters.
    Unavailable(ErrorCode),
    Claude {
        managed: bool,
    },
    Codex(Option<Vec<String>>),
    Copilot(Option<Vec<String>>),
}

/// Borrowed only in the final turn, after verification. No library state or writable files cross the adapter boundary.
pub struct LaunchInputs<'a> {
    pub stage_dir: &'a Place,
    pub args: &'a [String],
    pub env: &'a [(String, String)],
    pub codex_skills_catalog: Option<&'a str>,
    pub delivery_digest: Sha256,
}

impl LaunchInputs<'_> {
    /// Exporters select the content. Never let a delivery select an account, replace a credential or change PATH.
    pub fn environment(&self, harness: &str) -> Result<BTreeMap<String, Option<String>>, Refusal> {
        use deckhand_protocol::environment::{AGY_MANAGED_ONLY, INSTRUCTIONS_FILE, PI_SKILL_DIRS, TOOLS_OFF};
        if self.codex_skills_catalog.is_some() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Codex cannot yet receive a staged skill catalogue as session context."));
        }
        let mut sets = BTreeMap::new();
        for (key, value) in self.env {
            let allowed = match (harness, key.as_str()) {
                ("pi" | "claude" | "copilot" | "codex", INSTRUCTIONS_FILE) => self.stage_dir.inside("instructions.md").is_some_and(|file| file.told().as_str() == value),
                ("claude", "ENABLE_CLAUDEAI_MCP_SERVERS") => value == "false",
                ("pi", AGY_MANAGED_ONLY) => value == "1",
                ("pi", TOOLS_OFF) => serde_json::from_str::<Vec<String>>(value).is_ok(),
                ("pi", PI_SKILL_DIRS) => serde_json::from_str::<Vec<String>>(value).is_ok_and(|dirs| {
                    (1..=2).contains(&dirs.len()) && dirs.iter().all(|dir| ["skills", "explicit"].iter().any(|name| self.stage_dir.inside(name).is_some_and(|at| at.told().as_str() == dir)))
                }),
                _ => false,
            };
            if !allowed || sets.insert(key.clone(), Some(value.clone())).is_some() {
                return Err(Refusal::new(ErrorCode::BadArguments, "Invalid or repeated library environment setting."));
            }
        }
        Ok(sets)
    }
}

/// Looks for the program and for the conversation: `cx.wait(on::work(looks), …)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Looks {
    pub(super) harness: &'static dyn Harness,
    pub(super) data: Place,
    pub(super) installed: Option<Line>,
    /// The folder of the account.
    pub(super) home: Place,
    pub(super) resolve_home: bool,
    /// What has to be so of the account right then.
    pub(super) sure: Option<Sure>,
    pub(super) preparation: Option<super::Preparation>,
    pub(super) conversation: Option<ConversationId>,
    pub(super) retained: Option<adapter::Retained>,
    pub(super) source: Option<Place>,
    pub(super) folder: Place,
    /// As in the wish. If it has talked since, this was looked for as something else.
    pub(super) or_new: bool,
    pub(super) places: Places,
    /// What the login shell has said of its program. **It isn't compared:** `plan` goes by the disk, whatever the shell says meanwhile.
    pub(super) shell: Shell,
    /// Like `shell`, worker evidence, not a new choice for the writer to make.
    pub(super) mcp: Option<McpFacts>,
    /// The agent's own last program, and the conversation that it was in.
    pub(super) own: Option<(ChildKey, Option<ConversationId>)>,
}
impl Looks {
    pub fn before_start(&self, cx: &Cx<'_>) -> Result<Option<On<()>>, Refusal> {
        self.harness.before_start(cx)
    }
    fn of(model: &Model, wish: &Wish, Asked { adapter, settled, .. }: &Asked) -> Result<Self, Refusal> {
        let account = settled.account.as_ref();
        let home = if let Some(account) = account {
            account.account.folder.clone()
        } else {
            let inherits = adapter.facts().home_var.is_some() && launch_rights(model, wish)?.1 == For::User;
            super::effective_home(model, adapter.facts(), inherits)?
        };
        let places = Places::of(model, adapter.facts())?;
        let conversation = if let Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) = &wish.talk { Some(conversation.clone()) } else { None };
        let own = model[Harnesses].started.get(&wish.agent).and_then(Row::last).map(|its| (its.child, its.conversation.clone()));
        let or_new = matches!(wish.talk, Talk::GoesOn { or_new: true, .. });
        let sure = account.and_then(|it| it.sure.clone());
        let setup = model.engine.setup();
        let source = wish.atlas.as_ref().and_then(|it| it.source.clone());
        Ok(Self {
            harness: *adapter,
            data: setup.data.clone(),
            installed: setup.installed.clone(),
            retained: adapter.retained(model, wish, &home)?,
            home,
            resolve_home: account.is_some() && ways(adapter.facts(), wish.size.is_some()).any(|way| adapter.pins_home(way)),
            sure,
            preparation: adapter.preparation(model, &flags::words(&settled.flags)),
            conversation,
            source,
            folder: wish.folder.clone(),
            or_new,
            places,
            shell: find::said(model, &wish.harness),
            mcp: None,
            own,
        })
    }
    /// The account folder actually visited by the worker.
    pub fn home(&self) -> &Place {
        &self.home
    }
    /// Whether that was for the same account. **Whoever wants one means the folder that it was then:** its name, or what a project chose,
    /// can be another one's a moment later, and nobody goes on with that unless they are asked for it anew.
    pub fn same_account(&self, was: &Self) -> Result<(), Refusal> {
        if self.home == was.home { Ok(()) } else { Err(another_account()) }
    }
}
impl Work for Looks {
    type Made = Saw;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(mut self, outside: &mut dyn Outside) -> Result<Saw, Refusal> {
        self.sure.as_ref().map_or(Ok(()), |sure| sure.check(outside, &self.home))?;
        let program = find::now(outside.files(), &self.places, self.harness.facts(), &self.shell);
        if let Sought::There(found) = &program
            && self.harness.facts().ways.iter().any(|way| self.harness.plain_terminal(way).is_none() && found.version.is_none_or(|version| version >= way.from))
        {
            self.harness.check_installation(outside.files(), &self.data, self.installed.as_ref().map(Line::as_str))?;
        }
        let conversation = self.conversation.as_ref().map(|it| {
            if let Some(kept) = &self.retained {
                return Found { them: vec![adapter::Conversation { conversation: it.clone(), folder: Some(kept.folder.clone()), began: None, file: None }], whole: Ok(()) };
            }
            let Some(path) = &self.source else { return self.harness.find(outside, &self.home, Which::One(it)) };
            match outside.files().at(path, Last::Itself) {
                Ok(found) => {
                    let them = found
                        .is
                        .filter(|thing| thing.kind == Kind::File)
                        .into_iter()
                        .map(|_| adapter::Conversation { conversation: it.clone(), folder: None, began: None, file: Some(path.clone()) })
                        .collect();
                    Found { them, whole: Ok(()) }
                }
                Err(why) => Found { them: vec![], whole: Err(why) },
            }
        });
        let works_in = WorksIn::look(outside.files(), &self.folder);
        let prepared = self.preparation.as_ref().map(|it| self.harness.prepare(outside, &self.home, &self.folder, it));
        let resolved_home = self.resolve_home.then(|| outside.files().at(&self.home, Last::Followed).map(|it| it.real)).transpose()?;
        if matches!(program, Sought::There(_)) {
            self.mcp = Some(mcp_facts(outside.files(), self.harness.facts().harness, resolved_home.as_ref().unwrap_or(&self.home)).unwrap_or_else(|why| McpFacts::Unavailable(why.code())));
        }
        Ok(Saw { looked: self, resolved_home, program, conversation, works_in, prepared })
    }
}

/// Do not forward a parser diagnostic: it can quote a line from the account's configuration.
pub(super) fn mcp_facts(files: &mut dyn Files, harness: &str, home: &Place) -> Result<McpFacts, Refusal> {
    let invalid = || Refusal::new(ErrorCode::NotReadable, "Cannot determine the MCP servers in this account's configuration.");
    let name = match harness {
        "claude" => {
            let path = if cfg!(target_os = "macos") { "/Library/Application Support/ClaudeCode/managed-mcp.json" } else { "/etc/claude-code/managed-mcp.json" };
            let managed = files.at(&Place::new(path).expect("system path"), Last::Itself)?.is;
            if managed.as_ref().is_some_and(|item| item.kind != Kind::File) {
                return Err(invalid());
            }
            return Ok(McpFacts::Claude { managed: managed.is_some() });
        }
        "codex" => "config.toml",
        "copilot" => "mcp-config.json",
        _ => return Ok(McpFacts::NotApplicable),
    };
    let at = home.inside(name).ok_or_else(invalid)?;
    let found = files.at(&at, Last::Itself)?;
    let Some(item) = found.is else { return Ok(if harness == "codex" { McpFacts::Codex(None) } else { McpFacts::Copilot(None) }) };
    // Copilot stores sign-ins in this file. Only a trusted names-only source could establish isolation.
    if harness == "copilot" {
        return Err(Refusal::new(ErrorCode::Unsupported, "Copilot's MCP configuration is private."));
    }
    if item.kind != Kind::File || item.names != 1 {
        return Err(invalid());
    }
    let read = files.read(&at, 1 << 20, Over::Refuse)?;
    if read.cut || read.is.at != found.real || read.is.is != item {
        return Err(Refusal::new(ErrorCode::Stale, "The MCP configuration changed while reading it."));
    }
    let text = std::str::from_utf8(&read.bytes).map_err(|_| invalid())?;
    let doc = deckhand_files::parsers::toml::parse(text).map_err(|_| invalid())?;
    let Some(servers) = doc.get("mcp_servers") else { return Ok(McpFacts::Codex(Some(vec![]))) };
    let servers = servers.as_table_like().ok_or_else(invalid)?;
    let mut names = Vec::new();
    for (id, entry) in servers.iter() {
        if entry.as_table_like().is_none() || id.is_empty() || id.len() > 128 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
            return Err(invalid());
        }
        if id != "deckhand" {
            names.push(id.to_owned());
        }
    }
    names.sort_unstable();
    Ok(McpFacts::Codex(Some(names)))
}

// ---- what whoever starts one calls

/// See `Looks::same_account`. (Not `stale`: that is tried again.)
pub fn another_account() -> Refusal {
    Refusal::new(ErrorCode::NotNow, "Meanwhile it would run on another account than when it was asked for. Look which one it is to have, and start it again.")
}

/// Refuses what can be known already.
pub fn looks(cx: &Cx<'_>, wish: &Wish) -> Result<Looks, Refusal> {
    Looks::of(cx.model, wish, &asks(&cx.see(), wish, None)?)
}
/// What nobody can tell for certain and the user has to agree to: whoever has a command that starts an agent says it in its
/// `Handle::warns`. Each doubt is about one program, by its key: a yes about one is none about the next.
pub fn warns(model: &Model, wish: &Wish) -> Option<Warning> {
    Warning::all(doubts(model, wish).map(|(child, doubt)| Warning::new(&child.get(), doubt.words())))
}
/// The same before a new tab has an agent id. `agreed` is asked of the actual start once the user has decided.
pub fn warns_of(model: &Model, harness: &HarnessId, folder: &Place, account: Option<&activity::Account>, conversation: &ConversationId, began: Option<Wall>, by_hand: bool) -> Option<Warning> {
    let others = started::writers_of(model, None, harness, folder, account, Some((conversation, began)));
    Warning::all(open(others, by_hand).map(|(child, doubt)| Warning::new(&child.get(), doubt.words())))
}
/// What they have agreed to with that, for `Wish::warned`. **Only for the `run` of a command that has `warns`:** right before that it was
/// compared with what they read. What comes up later isn't among it, and is refused.
pub fn agreed(model: &Model, wish: &Wish) -> Vec<ChildKey> {
    doubts(model, wish).map(|(child, _)| child).collect()
}
fn doubts(model: &Model, wish: &Wish) -> impl Iterator<Item = (ChildKey, Doubt)> {
    // (where nobody can tell it could be any)
    let account = adapter::of(model, &wish.harness).and_then(|harness| choices::account(model, wish, harness)).ok().flatten().map(|it| it.account);
    open(started::others(model, wish, account.as_ref(), None), wish.by_hand)
}
fn open(Others { has_it, doubts, .. }: Others, by_hand: bool) -> impl Iterator<Item = (ChildKey, Doubt)> {
    doubts.into_iter().filter(move |(_, doubt)| has_it.is_none() && !is_enough_to_say(by_hand, *doubt))
}
/// Somebody who sits at it needn't agree to go on beside a program of which only the conversation isn't known. They hear of it.
fn is_enough_to_say(by_hand: bool, doubt: Doubt) -> bool {
    by_hand && doubt == Doubt::Silent
}

/// The agent begins, or goes on: its rights, its record, its program and what that was started with, all in this unit or nothing.
/// `launch` says what becomes of the program.
pub fn start(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw) -> Result<Begun, Refusal> {
    start_with(cx, wish, saw, None)
}
/// Required delivery is never optional: an adapter without support refuses, before launch.
pub fn start_prepared(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw, expected: &EffectiveLaunch, inputs: &LaunchInputs<'_>) -> Result<Begun, Refusal> {
    start_with(cx, wish, saw, Some((expected, inputs)))
}
type Delivery<'a> = Option<(&'a EffectiveLaunch, &'a LaunchInputs<'a>)>;
fn start_with(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw, delivery: Delivery<'_>) -> Result<Begun, Refusal> {
    let agent = wish.agent;
    let fresh = fresh(cx);
    let Planned { plan, way, program, own, applied, asked: Asked { adapter, settled, others, warnings } } = plan(&cx.see(), wish, saw, &fresh, delivery)?;
    if others.own.is_some() {
        return Err(still_ending());
    }
    let account = settled.account.map(|it| it.account);
    // (whoever agreed to go on beside somebody else's program agreed to nothing else)
    for (child, doubt) in others.doubts {
        if doubt == Doubt::Own || launch::is_lost(cx.model, child) {
            launch::given_up(cx, child);
        }
    }
    policy::begins(cx, agent, Origin::new(wish.by.clone(), wish.project, own.confinement, own.shell))?;
    let mut title = wish.title.clone();
    activity::known(cx, agent, |its| title = title.take().or(its.title.clone()));
    let known = Known { tab: wish.tab(), session: wish.session, placement: wish.placement, account: account.clone(), folder: Some(wish.folder.clone()), title, result_file: None };
    if activity::does(cx.model, agent).is_some() {
        activity::again(cx, agent, known, wish.anew);
    } else {
        let role = policy::rights_of(cx.model, &agent).expect("they have just begun").role;
        let parent = if let StartedBy::Agent { agent, .. } = wish.by { Some(agent) } else { None };
        activity::comes(cx, agent, activity::New { role, harness: wish.harness.clone(), parent, reporter: way.reporter, answers: wish.tab().is_none(), known });
    }
    let child = if plan.speaks.is_none() { launch::plain_terminal(cx, wish.owner.clone(), plan, agent)? } else { launch::start(cx, wish.owner.clone(), plan)? };
    activity::began(cx, agent, child);
    let is_given = way.can.first_prompt == Can::Yes;
    if is_given && wish.prompt.is_some() {
        activity::prompted(cx, agent);
    }
    let its = Started {
        child,
        harness: wish.harness.clone(),
        began: cx.now().wall,
        terminal: wish.size.is_some(),
        program,
        account,
        folder: wish.folder.clone(),
        works_in: Some(saw.works_in.clone()),
        conversation: own.conversation,
        reported: false,
        epoch: cx.model.engine.epoch(),
        confinement: own.confinement,
        // (a model that was written as a flag is one)
        chosen: Chosen { model: settled.own.model, thinking: settled.own.thinking, flags: flags::words(&settled.own.others), by_user: settled.by_user, ..wish.chosen.clone() },
        applied,
    };
    if wish.by_hand && matches!(wish.by, StartedBy::User { .. }) {
        accounts::used(cx, &wish.harness, wish.project, its.account.as_ref());
    }
    if its.terminal {
        composer::is_new(cx, agent, child, &its.harness);
    }
    let opening = adapter::Opening {
        library: delivery.map(|(_, inputs)| inputs),
        talk: &wish.talk,
        parent: saw.looked.retained.as_ref(),
        resolved_home: saw.resolved_home.as_ref(),
        one_shot: wish.tab().is_none(),
    };
    adapter.open_for(cx, agent, &its, opening)?;
    let runs = started::started(cx.model, agent).cloned();
    let version = its.program.version;
    cx.model[Harnesses].started.insert(agent, Row { runs, begins: Some(its) });
    cx.tell(super::News::Starting { agent, child, version });
    Ok(Begun { child, warnings, prompt: wish.prompt.clone().filter(|_| !is_given) })
}
/// **Ends the agent's program so that it can start again like this,** and only if it could: everything is asked that `start` asks.
/// It is for the program that was there when it was looked for, in the conversation that it was in: if either is another one by now, it
/// is `stale`. `Some`: this one ends. **Once it is gone (`launch::News::Gone`), look anew,** and then `start`. `None`: none runs, and
/// `start` can do it now.
pub fn restarts(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw) -> Result<Option<ChildKey>, Refusal> {
    restarts_with(cx, wish, saw, None)
}
/// Preflight with the same delivery as a start. Stopping an old child never transfers its mount.
pub fn restarts_prepared(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw, expected: &EffectiveLaunch, inputs: &LaunchInputs<'_>) -> Result<Option<ChildKey>, Refusal> {
    restarts_with(cx, wish, saw, Some((expected, inputs)))
}
fn restarts_with(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw, delivery: Delivery<'_>) -> Result<Option<ChildKey>, Refusal> {
    let fresh = fresh(cx);
    let Planned { plan, asked, .. } = plan(&cx.see(), wish, saw, &fresh, delivery)?;
    launch::could(cx, plan)?;
    if let Some(child) = asked.others.own {
        activity::stops(cx, wish.agent, cx.caller.clone(), None);
        launch::end(cx, child);
    }
    Ok(asked.others.own)
}
/// (As `Ready::fresh` has it: a UUID that was drawn.)
fn fresh(cx: &mut Cx<'_>) -> String {
    let it = cx.nonce() + &cx.nonce();
    let variant = ["8", "9", "a", "b"][usize::from_str_radix(&it[16..17], 16).expect("hex") % 4];
    format!("{}-{}-4{}-{variant}{}-{}", &it[..8], &it[8..12], &it[13..16], &it[17..20], &it[20..])
}
fn still_ending() -> Refusal {
    not_now("Its last program is still ending.")
}

// ---- what comes before a start

/// What was asked before anybody looked at the disk.
struct Asked {
    adapter: &'static dyn Harness,
    settled: Settled,
    /// Nobody has the conversation for certain, and each doubt was agreed to or is in `warnings`.
    others: Others,
    warnings: Vec<Line>,
}
/// `began`: when the conversation did, as the disk says it.
pub fn hold_resume(cx: &mut Cx<'_>, conversation: Option<ConversationId>) {
    cx.model[Harnesses].resume_holds.insert(conversation, ());
}
pub fn resume_holds(model: &Model) -> std::collections::BTreeSet<Option<ConversationId>> {
    model[Harnesses].resume_holds.iter().map(|(key, _)| key.clone()).collect()
}
pub fn may_resume(model: &Model, conversation: &ConversationId) -> bool {
    let holds = &model[Harnesses].resume_holds;
    !holds.has_unread() && holds.get(&None).is_none() && holds.get(&Some(conversation.clone())).is_none()
}
fn asks(see: &See<'_>, wish: &Wish, began: Option<Wall>) -> Result<Asked, Refusal> {
    if wish.goes_on().is_some_and(|(id, _)| !may_resume(see.model, id)) || matches!(&wish.talk,Talk::CopyOf(id) if !may_resume(see.model,id)) {
        return Err(Refusal::new(ErrorCode::StillRunning, "Another program may still be writing this conversation."));
    }
    let adapter = adapter::of(see.model, &wish.harness)?;
    if let Placement::Sandbox(_) = wish.placement {
        return Err(Refusal::new(ErrorCode::NoSandbox, "Deckhand can't start anything in a sandbox yet."));
    }
    let facts = adapter.facts();
    if !ways(facts, wish.size.is_some()).any(|way| does(way, wish, &wish.chosen.model, &wish.chosen.thinking).is_ok()) {
        let none = || Refusal::new(ErrorCode::Unsupported, format!("{} runs only {} a terminal.", facts.name, if wish.size.is_some() { "without" } else { "in" }));
        return Err(ways(facts, wish.size.is_some()).next().map_or_else(none, |way| does(way, wish, &wish.chosen.model, &wish.chosen.thinking).expect_err("just seen")));
    }
    let (model, is_there) = (see.model, activity::is_there(see.model, wish.agent));
    let settled = choices::settles(see, wish, adapter)?;
    let does = |way| does(way, wish, &settled.own.model, &settled.own.thinking);
    if !ways(facts, wish.size.is_some()).any(|way| does(way).is_ok()) {
        return Err(ways(facts, wish.size.is_some()).find_map(|way| does(way).err()).expect("just seen"));
    }
    if model[Harnesses].started.find(&wish.agent) == Some(Err(Unread)) || is_there && activity::does(model, wish.agent).is_none() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what this agent is, and this one can't read it."));
    }
    let others = started::others(model, wish, settled.account.as_ref().map(|it| &it.account), began);
    if let Some((agent, child)) = others.has_it {
        return Err(is_taken(see, agent, child));
    }
    let new = others.doubts.iter().filter(|(child, _)| !wish.warned.contains(child));
    let (told, open): (Vec<_>, Vec<_>) = new.map(|(_, doubt)| *doubt).partition(|doubt| is_enough_to_say(wish.by_hand, *doubt));
    if let Some(doubt) = open.first() {
        return Err(not_now(&format!("{} The user can start it by hand and go on all the same.", doubt.words())));
    }
    let warnings = told.into_iter().map(|doubt| Line::cleaned(doubt.words())).chain(settled.warnings.iter().cloned()).collect();
    Ok(Asked { adapter, settled, others, warnings })
}
/// Another agent has the conversation. Its tab is named to whoever may see it.
fn is_taken(see: &See<'_>, agent: AgentId, child: ChildKey) -> Refusal {
    let Some(launch::Start { owner, .. }) = see.model[Launches].get(child) else { return still_ending() };
    let tab = if let Owner::Tab(tab) = owner { Some(*tab) } else { None };
    let taken = Refusal::new(ErrorCode::StillRunning, if tab.is_some() { "It is open in another tab." } else { "Another agent is at it." });
    if activity::is_shown(see, agent) { taken.with(Detail::Held(HeldDetail { agent, tab })) } else { taken }
}
pub(super) fn ways(facts: &Facts, terminal: bool) -> impl Iterator<Item = &'static Way> + use<> {
    facts.ways.iter().filter(move |way| way.terminal == terminal)
}
/// The way in which this release runs. One that nobody could tell counts as a new one.
pub(super) fn way(facts: &Facts, terminal: bool, version: Option<Release>) -> Option<&'static Way> {
    ways(facts, terminal).find(|way| version.is_none_or(|version| way.from <= version))
}
/// Whether that way has all that is wished.
fn does(way: &Way, wish: &Wish, model: &Option<Line>, thinking: &Option<Line>) -> Result<(), Refusal> {
    let can = &way.can;
    let talk = match wish.talk {
        Talk::New => Can::Yes,
        Talk::GoesOn { .. } => can.goes_on,
        Talk::CopyOf(_) => can.copies,
    };
    // (a prompt that it takes only later is kept for it)
    let prompt = if let Can::NotYet(_) = can.first_prompt { Can::Yes } else { can.first_prompt };
    let wants = [(true, talk), (wish.prompt.is_some(), prompt), (model.is_some(), can.model), (thinking.is_some(), can.thinking)];
    wants.into_iter().filter(|(is_wanted, _)| *is_wanted).try_for_each(|(_, can)| can.or_refused())
}

struct Planned {
    plan: LaunchPlan,
    way: &'static Way,
    program: Program,
    /// (What it is started with is in the plan by now.)
    own: Own,
    applied: Applied,
    asked: Asked,
}
struct Selected {
    asked: Asked,
    now: Wish,
    applied: Applied,
    way: &'static Way,
    program: Program,
}
impl Selected {
    fn effective(&self, model: &Model, saw: &Saw) -> Result<EffectiveLaunch, Refusal> {
        if model[Harnesses].folders.has_unread() {
            return Err(Refusal::new(ErrorCode::CoreOutdated, "Deckhand cannot read the library folder choices."));
        }
        let wish = &self.now;
        let adapter = self.asked.adapter;
        let account = self.asked.settled.account.as_ref().map(|it| it.account.folder.clone());
        let mcp = match &saw.looked.mcp {
            Some(facts) => facts.clone(),
            None if matches!(wish.harness.as_str(), "claude" | "codex" | "copilot") => McpFacts::Unavailable(ErrorCode::NotNow),
            None => McpFacts::NotApplicable,
        };
        Ok(EffectiveLaunch {
            project: wish.project,
            folder: wish.folder.clone(),
            harness: wish.harness.clone(),
            account,
            pi_home: adapter.facts().home_var.map(|_| saw.looked.home.clone()),
            resolved_home: saw.resolved_home.clone(),
            model: wish.chosen.model.clone(),
            user_args: wish.chosen.flags.clone(),
            version: self.program.version,
            terminal: self.way.terminal,
            plain_terminal: adapter.plain_terminal(self.way).is_some(),
            shared_profile: adapter.facts().accounts.is_some_and(|it| it.shared.is_some()),
            is_atlas: wish.atlas.is_some(),
            is_chat: wish.atlas.is_none() && wish.project.is_none() && workspace::chats(model) == Some(&wish.folder),
            mcp,
        })
    }
}
/// Ask for these after `Looks` and before gathering a delivery. Planning repeats the same selection at handoff.
pub fn effective_launch(cx: &Cx<'_>, wish: &Wish, saw: &Saw) -> Result<EffectiveLaunch, Refusal> {
    select(&cx.see(), wish, saw)?.effective(cx.model, saw)
}
fn select(see: &See<'_>, wish: &Wish, saw: &Saw) -> Result<Selected, Refusal> {
    let on_disk = saw.conversation.as_ref();
    let began = on_disk.and_then(|found| found.them.first()?.began);
    let mut asked = asks(see, wish, began)?;
    let looks = Looks { mcp: saw.looked.mcp.clone(), shell: saw.looked.shell.clone(), ..Looks::of(see.model, wish, &asked)? };
    looks.same_account(&saw.looked)?;
    if looks != saw.looked {
        return Err(Refusal::new(ErrorCode::Stale, "Meanwhile it is to start with something else than what was looked for."));
    }
    let (adapter, facts) = (asked.adapter, asked.adapter.facts());
    let program = match &saw.program {
        Sought::There(program) => program,
        Sought::NotThere => return Err(Refusal::new(ErrorCode::NotInstalled, format!("{} isn't installed.", facts.name))),
        Sought::Unsure(why) => return Err(why.clone()),
    };
    let terminal = wish.size.is_some();
    let way = way(facts, terminal, program.version).ok_or_else(|| {
        let oldest = ways(facts, terminal).map(|way| way.from).min().expect("one has been found that does it");
        let has = program.version.expect("one that nobody can tell counts as new");
        Refusal::new(ErrorCode::NotInstalled, format!("{} {} is too old: Deckhand can start {} and later.", facts.name, said(has), said(oldest)))
    })?;
    if let Some(has) = program.version
        && let Some(floor) = super::rules::effective_min_version(see.model, &wish.harness, wish.harness.as_str())
        && has < floor
    {
        return Err(Refusal::new(ErrorCode::NotInstalled, format!("{} {} is too old: active harness rules require {} and later.", facts.name, said(has), said(floor))));
    }
    does(way, wish, &asked.settled.own.model, &asked.settled.own.thinking)?;
    if program.version.is_none() {
        asked.warnings.push(Line::cleaned(&format!("Deckhand can't tell which release of {} this is.", facts.name)));
    }
    let mut now = wish.clone();
    asked.warnings.extend(wish.picked.iter().flat_map(|it| it.warnings.iter().cloned()));
    let settled = &asked.settled;
    // (what somebody said themselves was asked above. What only its profile or a setting says it does without, if it has to)
    let picked = wish.picked.as_ref();
    let mut of = |can: Can, own: &Option<Line>, said: &Option<Line>, picked: Option<&Line>, saved: &Option<(Line, From)>| {
        // (what a profile comes to has in it what was said beside it, by the name that this has there. What a flag says it doesn't know)
        let own = own.clone().filter(|_| wish.picked.is_none() || own != said).map(|it| (it, From::Said));
        let is = own.or(picked.map(|it| (it.clone(), if said.is_some() { From::Said } else { From::Profile }))).or(saved.clone());
        if let (Some(_), Can::No(words)) = (&is, can) {
            asked.warnings.push(Line::cleaned(words));
        }
        is.filter(|_| can == Can::Yes)
    };
    let applied = Applied {
        permission_mode: saw.prepared.as_ref().and_then(|it| it.permission_mode.clone()),
        model: of(way.can.model, &settled.own.model, &wish.chosen.model, picked.and_then(|it| it.model.as_ref()), &settled.model),
        thinking: of(way.can.thinking, &settled.own.thinking, &wish.chosen.thinking, picked.and_then(|it| it.thinking.as_ref()), &settled.thinking),
        account: settled.account.as_ref().map(|it| it.from),
    };
    let word = |it: &Option<(Line, From)>| it.as_ref().map(|(it, _)| it.clone());
    (now.chosen.model, now.chosen.thinking, now.chosen.flags) = (word(&applied.model), word(&applied.thinking), flags::words(&settled.flags));
    if settled.own.others.is_empty()
        && !now.chosen.flags.is_empty()
        && let Some(why) = adapter.skip_saved_flags(way, &now.chosen.flags)
    {
        now.chosen.flags.clear();
        asked.warnings.push(Line::cleaned(why));
    }
    if !matches!(wish.talk, Talk::New) {
        let found = on_disk.expect("a worker has looked for it");
        if let Some(chat) = found.them.first() {
            adapter.check_resume(&wish.folder, chat)?;
        } else {
            found.whole.clone()?;
            if !saw.looked.or_new {
                return Err(Refusal::new(ErrorCode::Gone, "This conversation isn't there any more."));
            }
            now.talk = Talk::New;
        }
    }
    Ok(Selected { asked, now, applied, way, program: program.clone() })
}
fn launch_rights(model: &Model, wish: &Wish) -> Result<(AgentRights, For), Refusal> {
    let may = policy::would(model, &wish.agent, &Origin::new(wish.by.clone(), wish.project, Confinement::None, true))?;
    let is_for = if may.role == AgentRole::Job { For::Nobody { path: None, passes: vec![] } } else { For::User };
    Ok((may, is_for))
}
fn plan(see: &See<'_>, wish: &Wish, saw: &Saw, fresh: &str, delivery: Delivery<'_>) -> Result<Planned, Refusal> {
    let selected = select(see, wish, saw)?;
    if let Some((expected, _)) = delivery
        && selected.effective(see.model, saw)? != *expected
    {
        return Err(Refusal::new(ErrorCode::Stale, "The launch choices changed while preparing the library."));
    }
    let Selected { mut asked, mut now, applied, way, program } = selected;
    let (adapter, facts) = (asked.adapter, asked.adapter.facts());
    let prepared = saw.prepared.as_ref().map(|it| {
        let excludes_user = delivery.is_some_and(|(_, inputs)| facts.harness == "claude" && inputs.args.windows(2).any(|pair| pair == ["--setting-sources", "project,local"]));
        if excludes_user { it.managed_only.as_deref().unwrap_or(it) } else { it }
    });
    if let Some(it) = prepared {
        now.chosen.flags.clone_from(&it.flags);
        asked.warnings.extend(it.warnings.iter().cloned());
    }
    if delivery.is_none()
        && let Some(agents) = saw.prepared.as_ref().and_then(|p| p.bundled_agents.as_ref())
    {
        now.chosen.flags.extend(["--agents".into(), agents.clone()]);
    }
    let looks = &saw.looked;
    let on_disk = saw.conversation.as_ref();
    // What it may have, whoever has it go on: as `policy` will say it once this agent has begun.
    let (may, is_for) = launch_rights(see.model, wish)?;
    let (mut confine, mut shell) = (may.all().confinement, may.all().shell);
    let prompt = wish.prompt.as_ref().filter(|_| way.can.first_prompt == Can::Yes);
    if let Some(before) = policy::origin(see.model, &wish.agent).filter(|_| asked.settled.is_bare) {
        (confine, shell) = (confine.max(before.confinement).min(Confinement::ReadOnly), shell && before.shell);
    }
    let wish = &now;
    let conversation_file = on_disk.and_then(|found| found.them.first()?.file.as_ref());
    let account = asked.settled.account.as_ref().map(accounts::Picked::for_program);
    let ready = Ready {
        model: see.model,
        wish,
        applied: &applied,
        way,
        program: &program,
        account: account.as_ref(),
        prompt,
        conversation_file,
        confine,
        shell,
        tools: wish.picked.as_ref().map(|it| &it.tools),
        fresh: wish.atlas.as_ref().and_then(|it| it.fork_id.as_ref()).map_or(fresh, |id| id.local.as_str()),
        data: &looks.data,
        installed: looks.installed.as_ref().map(Line::as_str),
    };
    let mut own = match delivery {
        Some((_, inputs)) => adapter.plan_with_library(&ready, inputs)?,
        None => adapter.plan(&ready)?,
    };
    if let Some(it) = prepared {
        own.sets.extend(it.sets.clone());
    }
    if !keeps(own.confinement, confine) || own.shell && !shell {
        return Err(Refusal::new(ErrorCode::CantNarrow, format!("{} can't be kept to less than it has, and this one was to have less.", facts.name)));
    }
    let plain = adapter.plain_terminal(way);
    if let Some(why) = plain {
        asked.warnings.push(Line::cleaned(why));
        if !wish.tools.is_empty() {
            return Err(Refusal::new(ErrorCode::MissingTools, why));
        }
    }
    let lacks = lacks(wish, own.shell);
    if !lacks.is_empty() {
        return Err(Refusal::new(ErrorCode::MissingTools, format!("{} doesn't have {}.", facts.name, lacks.join(", "))));
    }
    let speaks = Speaks { speaker: Speaker::Agent(wish.agent), tab: wish.tab(), session: wish.session };
    // (an adapter that says a `PATH` has a reason)
    if let (false, Some(path)) = (own.sets.contains_key("PATH"), launch::users_have(see.model, "PATH").and_then(|path| node::first_on(path, &program.at))) {
        own.sets.insert("PATH".into(), Some(path));
    }
    // (these count more than the user's own, and than what an adapter says)
    own.sets.extend(asked.settled.account.iter().flat_map(|it| &it.sets).map(|(name, is)| ((*name).into(), is.clone())));
    if adapter.pins_home(way)
        && let Some(var) = facts.accounts.and_then(|it| it.var)
        && let Some(home) = saw.resolved_home.as_ref().filter(|home| **home != saw.looked.home)
    {
        own.sets.insert(var.into(), Some(home.clone().into()));
    }
    let env = Env { is_for, sets: std::mem::take(&mut own.sets) };
    let spec = Spec { program: program.at.clone(), args: std::mem::take(&mut own.args), folder: wish.folder.clone(), env };
    let plan = LaunchPlan { spec, role: wish.size.map_or(Role::Stdio, Role::Terminal), placement: wish.placement, speaks: plain.is_none().then_some(speaks) };
    own.conversation = wish.goes_on().map(|(conversation, _)| conversation.clone()).or(own.conversation);
    Ok(Planned { plan, way, program, own, applied, asked })
}
pub(super) fn said(Release { major, minor, patch }: Release) -> String {
    format!("{major}.{minor}.{patch}")
}
/// Whether a program that is confined like `is` can do no more than one that was to be confined like `to`. If nobody knows what
/// whoever starts it is kept from, that counts as read-only. If nobody knows it of the program, that keeps it from nothing.
pub(super) fn keeps(is: Confinement, to: Confinement) -> bool {
    to == Confinement::None || is != Confinement::NotKnown && is >= to.min(Confinement::ReadOnly)
}
/// Those of Deckhand's own tools that this harness isn't given. (Which ones really came, and what the harness has itself, only its
/// integration can say: H7.)
fn lacks(wish: &Wish, shell: bool) -> Vec<String> {
    let has = Profile { harness: tools::Harness::of(&wish.harness), shell }.tools();
    let lacks = Tool::all().into_iter().filter(|tool| !has.contains(tool)).map(Tool::name);
    lacks.filter(|name| wish.tools.iter().any(|wants| wants.as_str() == name)).collect()
}
