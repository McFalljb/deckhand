//! **What a profile makes of a start:** with which model, how much thinking, which tools, which bounds and how long, or why not. It only
//! decides: it looks at nothing and keeps nothing, and is asked anew for each start, each going on and each step of a workflow.
//!
//! What the agent may is `policy`'s to say. Here is only said what is asked of it, never more than whoever starts it asked for, and
//! which tools go with the answer. In this order:
//!
//! | | |
//! |---|---|
//! | bans | `bad_arguments` for a word that nobody knows: a ban is never dropped in silence |
//! | bounds | read-only by its mode, and by one that can't be read; no shell if its tools have none. Then `policy`, which can refuse. `cant_narrow` if the agent has more already than that |
//! | tools | those that are named, or its harness's; without those that are banned, and without what the bounds don't allow |
//! | what is missing | `missing_tools`. Only the web's tools, and those that nobody named, are a warning |
//! | model | what was asked for; then the profile's own, of another provider first if that is wanted; else its starter's |
//!
//! **A provider that isn't known to be a subscription is paid for by use.** It is taken only if its starter runs on it, or if somebody
//! wrote it before the model's name. And whoever is refused here is told why: nobody starts the built-in profile of that name instead.

use std::{collections::BTreeSet, time::Duration};

use deckhand_protocol::{
    agent::Confinement,
    catalogue::tools::TOGETHER,
    command::library::ProfileFields,
    error::{ErrorCode, Refusal},
    id::AgentId,
    policy::{AgentRights, Bounds},
    text::Line,
    which::{Everything, OrAll, Yes},
};

use super::{Wish, adapter, started::started};
use crate::{
    activity,
    model::Model,
    policy::{self, Origin, StartedBy},
};

pub struct Profile<'a> {
    pub role: &'a Line,
    /// One of Deckhand's own, changed or not. One of the user's that only has the name of such a one isn't.
    pub builtin: bool,
    pub fields: &'a ProfileFields,
}
/// What whoever starts it said themselves.
#[derive(Default)]
pub struct Wants<'a> {
    /// The user did, and no agent: nobody tells them what costs money.
    pub by_user: bool,
    pub model: Option<&'a Line>,
    pub thinking: Option<&'a Line>,
    /// Without these it isn't started.
    pub tools: &'a [Line],
    pub rights: Option<&'a Bounds>,
}
/// What its harness has.
pub struct Has<'a> {
    /// Its own names for a word that profiles have for every harness: `read`, `search`, `edit`, `execute` and `web`, and any other one. A word
    /// that isn't here is a tool's own name.
    pub words: &'a [(&'a str, &'a [&'a str])],
    /// All its tools, Deckhand's own among them. `None`: nobody can tell yet.
    pub tools: Option<&'a BTreeSet<&'a str>>,
    pub models: Models<'a>,
}
/// Which models there are, each as `provider/name`, or only a name if its harness has one provider.
#[derive(Clone, Copy)]
pub enum Models<'a> {
    These(&'a [Line]),
    /// It has one provider and no list: it takes every name.
    Any,
    /// There is a list, and it couldn't be read. That isn't an empty one.
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    /// `None`: its starter's, or its harness's own if that is another one.
    pub model: Option<Line>,
    pub thinking: Option<Line>,
    pub tools: Tools,
    /// What is asked of `policy` for it: `StartedBy::Agent::asked`, or for one that the user starts what its `Origin` says of confinement and
    /// shell. What that comes to follows the user's settings.
    pub bounds: Bounds,
    /// So long it may be at work. `None`: the profile doesn't say.
    pub at_most: Option<Duration>,
    pub may_start_agents: bool,
    pub warnings: Vec<Line>,
}
/// By the harness's own names.
#[derive(Debug, Clone, PartialEq)]
pub struct Tools {
    /// `None`: whatever its harness gives it.
    pub only: Option<BTreeSet<String>>,
    /// None of these, whatever gives it one.
    pub without: BTreeSet<String>,
    /// The MCP servers it has, whatever `only` says. `None`: the profile doesn't say, and each adapter knows what that means. A harness with one
    /// tool for all of them gives that only with `All`.
    pub servers: Option<OrAll<BTreeSet<String>>>,
}

/// What Deckhand's own five are if the user says nothing else, as in their templates.
struct Own {
    role: &'static str,
    mode: &'static str,
    thinking: &'static str,
    other_provider: bool,
}
const OWN: [Own; 5] = [
    Own { role: "worker", mode: "writer", thinking: "medium", other_provider: false },
    Own { role: "reviewer", mode: "read-only", thinking: "high", other_provider: true },
    Own { role: "researcher", mode: "read-only", thinking: "high", other_provider: false },
    Own { role: "simplifier", mode: "read-only", thinking: "high", other_provider: false },
    Own { role: "explorer", mode: "read-only", thinking: "medium", other_provider: false },
];
/// With these it asks whoever started it. One of Deckhand's own always has them.
const ASKS: [&str; 2] = ["agent_send", "wait"];

/// `starter`: the model of whoever starts it. `rights`: what it would have if it began with these bounds (`policy::would`).
pub fn pick(profile: &Profile<'_>, asked: &Wants<'_>, starter: Option<&Line>, has: &Has<'_>, rights: impl Fn(&Bounds) -> Result<AgentRights, Refusal>) -> Result<Picked, Refusal> {
    let (fields, mut warnings) = (profile.fields, vec![]);
    let own = OWN.iter().find(|own| profile.builtin && own.role == profile.role.as_str());
    // (only a mode that isn't there is the usual one. One of Deckhand's own that isn't known here only reads)
    let usual = own.map_or(if profile.builtin { "read-only" } else { "writer" }, |own| own.mode);
    let mode = fields.mode.as_ref().map_or(usual, |mode| mode.as_str().trim()).to_lowercase();
    if !["writer", "read-only"].contains(&mode.as_str()) {
        warnings.push(format!("The mode of {} can't be read, so it only reads.", profile.role));
    }
    let writes = mode == "writer";
    let named = if let Some(OrAll::This(these)) = &fields.tools { these.tools.as_slice() } else { &[] };
    let mut tools = Tools { only: (!named.is_empty()).then(|| has.all(named)), without: bans(profile, has)?, servers: None };

    let mut bounds = asked.rights.cloned().unwrap_or_else(Bounds::none);
    let could_write = rights(&bounds)?.bounds.confinement < Confinement::ReadOnly;
    bounds.shell &= has.names("execute").iter().any(|name| tools.gives(name));
    bounds.confinement = bounds.confinement.max(if writes { Confinement::None } else { Confinement::ReadOnly });
    let may = rights(&bounds)?;
    if !may.is_within(&AgentRights { bounds: bounds.clone(), set: vec![], ..may.clone() }) {
        let more = [(may.bounds.shell && !bounds.shell, "its shell"), (may.bounds.confinement < bounds.confinement, "that it can write")].into_iter().find(|(is, _)| *is);
        let more = more.map_or("some of its rights in Deckhand", |(_, more)| more);
        return Err(Refusal::new(ErrorCode::CantNarrow, format!("This agent has more already than it would get as {}: nobody can take away {more}.", profile.role)));
    }
    let only_reads = may.bounds.confinement >= Confinement::ReadOnly;
    if writes && !could_write {
        warnings.push(format!("{} only reads this time, since whoever starts it wants that or can't do more.", profile.role));
    }

    if let Some(only) = &mut tools.only {
        only.extend(own.iter().flat_map(|_| ASKS.map(String::from)));
    } else if only_reads {
        let words = ["read", "search", "execute"].into_iter().chain(own.filter(|own| own.role == "researcher").map(|_| "web")).chain(ASKS);
        tools.only = Some(words.flat_map(|word| has.names(word)).collect());
    }
    tools.keeps_to(may.bounds.shell, only_reads, could_write, has, &mut warnings);
    tools.are_there(profile, named, asked.tools, has, &mut warnings)?;
    tools.servers = servers(fields, &tools.without, only_reads, could_write);
    let model = model(fields, own, asked, starter, has.models, &mut warnings)?;
    let thinking = asked.thinking.into_iter().chain(&fields.thinking).find(|it| said(it).is_some()).cloned().or_else(|| own.map(|own| Line::cleaned(own.thinking)));
    let at_most = fields.timeout_ms.map(|ms| ms.get()).filter(|ms| *ms > 0).map(Duration::from_millis);
    let may_start_agents = fields.may_start_agents == Some(true);
    Ok(Picked { model, thinking, tools, bounds, at_most, may_start_agents, warnings: warnings.iter().map(|it| Line::cleaned(it)).collect() })
}
/// **The wish with what its profile makes of it,** for whoever is about to start it, each time anew: what the profile says by now counts,
/// and what whoever began it asked for (`Chosen`). Without a profile that is all. `profile`: the one that the wish names (`library` has them).
pub fn on(model: &Model, mut wish: Wish, profile: Option<Profile<'_>>) -> Result<Wish, Refusal> {
    assert_eq!(wish.chosen.profile.as_ref(), profile.as_ref().map(|its| its.role), "another profile than the wish names");
    let (rights, starter) = (wish.chosen.rights.clone(), if let StartedBy::Agent { agent, .. } = &wish.by { Some(*agent) } else { None });
    let with = |bounds: Option<Box<Bounds>>| match wish.by.clone() {
        StartedBy::Agent { agent, place, beside, for_job, .. } => StartedBy::Agent { agent, place, beside, for_job, asked: bounds },
        StartedBy::User { role, .. } => StartedBy::User { role, asked: bounds },
        elsewhere => elsewhere,
    };
    let picked = if let Some(profile) = profile {
        // (one of another harness has none of its models)
        let is_alike = |agent: &AgentId| started(model, *agent).is_some_and(|its| its.harness == wish.harness);
        let starters = starter.filter(is_alike).and_then(|agent| activity::runs_on(model, agent));
        let asked = Wants { by_user: starter.is_none(), model: wish.chosen.model.as_ref(), thinking: wish.chosen.thinking.as_ref(), tools: &wish.tools, rights: rights.as_deref() };
        let would = |bounds: &Bounds| policy::would(model, &wish.agent, &Origin::new(with(Some(Box::new(bounds.clone()))), wish.project, Confinement::None, true));
        let picked = pick(&profile, &asked, starters.as_ref(), &adapter::of(model, &wish.harness)?.has(), would)?;
        Some(Picked { model: picked.model.or(starters), ..picked })
    } else {
        None
    };
    let by = with(picked.as_ref().map(|it| Box::new(it.bounds.clone())).or(rights));
    (wish.by, wish.picked) = (by, picked);
    Ok(wish)
}
/// What stands there, if anything does.
fn said(line: &Line) -> Option<&str> {
    Some(line.as_str().trim()).filter(|it| !it.is_empty())
}

// ---- tools

impl Has<'_> {
    fn names(&self, word: &str) -> BTreeSet<String> {
        let own = self.words.iter().find(|(it, _)| *it == word);
        own.map_or_else(|| [word.into()].into(), |(_, names)| names.iter().map(|name| (*name).into()).collect())
    }
    /// (Of `TOGETHER`, one stands for both.)
    fn all(&self, words: &[Line]) -> BTreeSet<String> {
        let all = words.iter().filter_map(said).flat_map(|word| self.names(word));
        all.flat_map(|name| if is_together(&name) { TOGETHER.map(|tool| tool.name()).to_vec() } else { vec![name] }).collect()
    }
    fn may_have(&self, name: &str) -> bool {
        let has_both = |tools: &BTreeSet<&str>| TOGETHER.iter().all(|tool| tools.contains(tool.name().as_str()));
        self.tools.is_none_or(|tools| if is_together(name) { has_both(tools) } else { tools.contains(name) })
    }
}
fn is_together(name: &str) -> bool {
    TOGETHER.iter().any(|tool| tool.name() == name)
}
fn bans(profile: &Profile<'_>, has: &Has<'_>) -> Result<BTreeSet<String>, Refusal> {
    let words = profile.fields.without_tools.as_deref().unwrap_or_default();
    let is_server = |word: &str| profile.fields.mcp_servers.iter().flatten().any(|name| said(name) == Some(word));
    let is_known = |word: &str| has.words.iter().any(|(it, _)| *it == word) || has.tools.is_none_or(|tools| tools.contains(word)) || is_server(word);
    match words.iter().filter_map(said).find(|word| !is_known(word)) {
        Some(word) => Err(Refusal::new(ErrorCode::BadArguments, format!("{} is to do without {word}, and there is no such tool. Write it as its harness names it.", profile.role))),
        None => Ok(has.all(words)),
    }
}
/// A server can write. One that reads has those that the user named in the profile, if whoever starts it can write.
fn servers(fields: &ProfileFields, without: &BTreeSet<String>, only_reads: bool, could_write: bool) -> Option<OrAll<BTreeSet<String>>> {
    let named = fields.mcp_servers.as_ref().filter(|_| could_write).map(|names| names.iter().filter_map(said).map(String::from).collect::<BTreeSet<_>>());
    match named {
        Some(named) if named.contains("*") => Some(OrAll::All(Everything { all: Yes })),
        Some(named) => Some(OrAll::This(&named - without)),
        None => only_reads.then(|| OrAll::This(BTreeSet::new())),
    }
}
impl Tools {
    fn gives(&self, name: &str) -> bool {
        !self.without.contains(name) && self.only.as_ref().is_none_or(|only| only.contains(name))
    }
    /// Takes away what is banned, and what is more than it may. (Deckhand's own tools ask `policy` each time.)
    fn keeps_to(&mut self, shell: bool, only_reads: bool, could_write: bool, has: &Has<'_>, warnings: &mut Vec<String>) {
        let is_too_much = |name: &String| {
            let is = |word: &str| has.names(word).contains(name);
            // A tool that nobody knows may write. One that reads has it if the user named it in the profile, and whoever starts it can write.
            let is_harmless = could_write || ["read", "search", "execute", "web"].into_iter().any(is) || ASKS.contains(&name.as_str());
            !shell && (is("execute") || is_together(name)) || only_reads && (is_together(name) || is("edit") || !is_harmless)
        };
        let known = has.names("edit").into_iter().chain(has.names("execute")).chain(TOGETHER.map(|tool| tool.name()));
        let named: Vec<_> = self.only.iter().flatten().filter(|name| is_too_much(name)).cloned().collect();
        warnings.extend(named.iter().map(|name| format!("It doesn't get {name}, which could do more than it may.")));
        self.without.extend(known.filter(is_too_much).chain(named));
        self.only.iter_mut().for_each(|only| only.retain(|name| !self.without.contains(name)));
    }
    /// Refuses it if something isn't there that somebody named, and says what else isn't, or what nobody can tell yet.
    fn are_there(&mut self, profile: &Profile<'_>, named: &[Line], needs: &[Line], has: &Has<'_>, warnings: &mut Vec<String>) -> Result<(), Refusal> {
        let lacks = |word: &str, is_there: &dyn Fn(&String) -> bool| has.names(word).is_empty() || !has.names(word).iter().all(is_there);
        let is_web = |word: &str| word == "web" || has.names("web").contains(word);
        // (what was taken from it has been said)
        let gone = named.iter().filter_map(said).filter(|word| !is_web(word) && lacks(word, &|name| self.without.contains(name) || has.may_have(name)));
        let missing: BTreeSet<_> = gone.chain(needs.iter().filter_map(said).filter(|word| lacks(word, &|name| self.gives(name) && has.may_have(name)))).collect();
        if !missing.is_empty() {
            return Err(Refusal::new(ErrorCode::MissingTools, format!("{} would start without {}.", profile.role, Vec::from_iter(missing).join(", "))));
        }
        let gone = self.only.iter_mut().flat_map(|only| only.extract_if(.., |name| !has.may_have(name)));
        warnings.extend(gone.map(|name| format!("It does without {name}, which isn't there.")));
        let words: BTreeSet<_> = named.iter().chain(needs).chain(profile.fields.without_tools.iter().flatten()).filter_map(said).collect();
        if has.tools.is_none() && !words.is_empty() {
            warnings.push(format!("Deckhand can't tell yet whether {} is there.", Vec::from_iter(words).join(" or ")));
        }
        Ok(())
    }
}

// ---- the model

/// Who makes a model, whichever way it is paid for, since two of one maker see the same things: its name; the providers that are paid for by the
/// month; those that are paid for by use; how its models' own names begin. (A provider that ends in `-` is the beginning of one.)
type Maker = (&'static str, &'static [&'static str], &'static [&'static str], &'static [&'static str]);
const MAKERS: [Maker; 3] = [
    ("anthropic", &["claude-bridge", "claude-bridge-"], &["anthropic"], &["claude", "sonnet", "opus", "haiku"]),
    ("google", &["antigravity", "antigravity-"], &["google", "google-gemini-cli", "google-vertex", "google-antigravity"], &["gemini"]),
    ("openai", &["openai-codex", "github-copilot"], &["openai"], &["gpt", "o1", "o3", "o4"]),
];
fn provider(model: &str) -> Option<String> {
    model.split_once('/').map(|(provider, _)| provider.trim().to_lowercase())
}
/// Who makes it, and whether it comes from a subscription.
fn made_by(model: &str) -> (String, bool) {
    let (provider, name) = (provider(model), model.trim().to_lowercase());
    let is_one = |of: &[&str]| provider.as_ref().is_some_and(|its| of.iter().any(|it| its == it || it.ends_with('-') && its.starts_with(it)));
    let is_called = |maker, begins: &[&str]| provider.is_none() && (begins.iter().any(|it| name.starts_with(it)) || maker == "openai" && name.contains("codex"));
    let found = MAKERS.iter().find(|(maker, by_month, by_use, begins)| is_one(by_month) || is_one(by_use) || is_called(*maker, begins));
    found.map_or_else(|| (provider.clone().unwrap_or(name.clone()), false), |(maker, by_month, ..)| ((*maker).into(), is_one(by_month)))
}

/// Which model a name means. A short one never leads to a provider that is paid for by use, unless `starter` runs on that.
fn settle(name: &str, starter: Option<&str>, models: Models<'_>) -> Result<Line, Refusal> {
    let is_short = !name.contains('/');
    let found: Vec<_> = match models {
        Models::These(all) => {
            let called = |it: &Line| it.as_str().split_once('/').filter(|_| is_short).map_or(it.as_str(), |(_, name)| name).trim().to_lowercase();
            let those = |fits: &dyn Fn(&str) -> bool| all.iter().filter(|it| fits(&called(it))).cloned().collect::<Vec<_>>();
            let (wanted, exactly) = (name.to_lowercase(), those(&|it| it.eq_ignore_ascii_case(name)));
            if exactly.is_empty() && is_short { those(&|it| it.contains(&wanted)) } else { exactly }
        }
        Models::Unread if is_short => vec![],
        Models::Any | Models::Unread => vec![Line::cleaned(name)],
    };
    let may_be = |it: &&Line| !is_short || provider(it.as_str()).is_none_or(|its| starter.and_then(provider) == Some(its));
    let best = found.iter().find(|it| made_by(it.as_str()).1).or_else(|| found.iter().find(may_be));
    best.cloned().ok_or_else(|| match found.first() {
        Some(it) => Refusal::new(ErrorCode::BadArguments, format!("{name} is only there from a provider that is paid for by use. Write it with its provider, if that is what you want: {it}.")),
        None if matches!(models, Models::Unread) => Refusal::new(ErrorCode::NotNow, format!("Deckhand couldn't read which models there are. Write {name} with its provider.")),
        None => Refusal::new(ErrorCode::NotFound, format!("There is no model {name}.")),
    })
}
fn model(fields: &ProfileFields, own: Option<&Own>, asked: &Wants<'_>, starter: Option<&Line>, models: Models<'_>, warnings: &mut Vec<String>) -> Result<Option<Line>, Refusal> {
    let is_starters = |name: &str| name.eq_ignore_ascii_case("inherit");
    let starter = starter.and_then(said);
    let written: Vec<_> = fields.model.iter().chain(fields.fallback_models.iter().flatten()).filter_map(said).filter(|name| !is_starters(name)).collect();
    if let Some(name) = asked.model.and_then(said) {
        if !asked.by_user && !written.iter().any(|it| it.eq_ignore_ascii_case(name)) && name.contains('/') && !made_by(name).1 {
            warnings.push(format!("{name} is paid for by use, as far as Deckhand knows."));
        }
        return if is_starters(name) { Ok(None) } else { settle(name, starter, models).map(Some) };
    }
    let found: Vec<_> = written.iter().map(|name| settle(name, starter, models)).collect();
    if let Some(starter) = starter.filter(|_| fields.other_provider.unwrap_or(own.is_some_and(|own| own.other_provider))) {
        let is_other = |model: &&Line| made_by(model.as_str()).0 != made_by(starter).0;
        let all = if let Models::These(all) = models { all } else { &[] };
        // (a real one before `/default`)
        let theirs = all.iter().filter(is_other).filter(|model| made_by(model.as_str()).1).min_by_key(|model| model.as_str().trim().to_lowercase().ends_with("/default"));
        if let Some(other) = found.iter().flatten().find(is_other).or(theirs) {
            return Ok(Some(other.clone()));
        }
        let why = if let Models::Unread = models { "Deckhand couldn't read which models there are" } else { "there is no other one that Deckhand may choose" };
        warnings.push(format!("It runs on the provider of whoever starts it: {why}."));
    }
    let first = found.iter().flatten().next().cloned();
    if let (None, Some(Err(why))) = (&first, found.first()) {
        warnings.push(format!("It runs on the model of whoever starts it. {}", why.message()));
    }
    Ok(first)
}
