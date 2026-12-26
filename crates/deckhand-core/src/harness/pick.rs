//! **What a profile makes of a start:** with which model, how much thinking, which tools, which bounds and how long, or why not. It only
//! decides: it looks at nothing and keeps nothing, and is asked anew for each start, each going on and each step of a workflow.
//!
//! What the agent may is `policy`'s to say. Here is only said what is asked of it, never more than whoever starts it asked for, and
//! which tools go with the answer. In this order:
//!
//! | | |
//! |---|---|
//! | bounds | read-only by its mode, and by one that can't be read; no shell if its tools have none. Then `policy`, which can refuse |
//! | tools | those that are named, or its harness's; without those that are excluded, and without what the bounds don't allow |
//! | what is missing | `missing_tools`. Only the web's tools, and those that nobody named, are a warning |
//! | model | what was asked for; then the profile's own, of another provider first if that is wanted; else its starter's |
//!
//! **A provider that isn't known to be a subscription is paid for by use.** It is taken only if its starter runs on it, or if the user
//! wrote it down, with its name. And whoever is refused here is told why: nobody starts the built-in profile of that name instead.

use std::{collections::BTreeSet, time::Duration};

use deckhand_protocol::{
    agent::Confinement,
    catalogue::tools::TOGETHER,
    command::library::ProfileFields,
    error::{ErrorCode, Refusal},
    policy::{AgentRights, Bounds},
    text::Line,
    which::OrAll,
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
    /// The user did, and no agent.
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

#[derive(Debug, PartialEq)]
pub struct Picked {
    /// `None`: its starter's, or its harness's own if that is another one.
    pub model: Option<Line>,
    pub thinking: Option<Line>,
    pub tools: Tools,
    /// What is asked of `policy` for it: `StartedBy::Agent::asked`, or for one that the user starts what its `Origin` says of confinement and
    /// shell. What that comes to follows the user's settings.
    pub bounds: Bounds,
    /// `None`: there is no limit.
    pub at_most: Option<Duration>,
    pub warnings: Vec<Line>,
}
/// By the harness's own names.
#[derive(Debug, PartialEq)]
pub struct Tools {
    /// `None`: whatever its harness gives it. `mcp` is every server there is.
    pub only: Option<BTreeSet<String>>,
    /// None of these, whatever gives it one: a tool, or a server, also as `mcp:name`.
    pub without: BTreeSet<String>,
    /// The MCP servers that it is given by name, besides.
    pub servers: BTreeSet<String>,
}

/// What Deckhand's own four are if the user says nothing else, as in their templates.
struct Own {
    role: &'static str,
    writes: bool,
    thinking: &'static str,
    other_provider: bool,
    web: bool,
}
const OWN: [Own; 4] = [
    Own { role: "worker", writes: true, thinking: "medium", other_provider: false, web: false },
    Own { role: "reviewer", writes: false, thinking: "high", other_provider: true, web: false },
    Own { role: "researcher", writes: false, thinking: "high", other_provider: false, web: true },
    Own { role: "simplifier", writes: false, thinking: "high", other_provider: false, web: false },
];
/// With these it asks whoever started it. One of Deckhand's own always has them.
const ASKS: [&str; 2] = ["agent_send", "wait"];
/// v1 wrote this for no limit.
const NO_LIMIT_MS: u64 = i32::MAX as u64;

/// `starter`: the model of whoever starts it. `rights`: what it would have if it began with these bounds (`policy::would`).
pub fn pick(profile: &Profile<'_>, asked: &Wants<'_>, starter: Option<&Line>, has: &Has<'_>, rights: impl Fn(&Bounds) -> Result<AgentRights, Refusal>) -> Result<Picked, Refusal> {
    let (fields, mut warnings) = (profile.fields, vec![]);
    let own = OWN.iter().find(|own| profile.builtin && own.role == profile.role.as_str());
    let writes = writes(profile, own, &mut warnings);
    let excluded = has.all(fields.without_tools.as_deref().unwrap_or_default());
    let named = if let Some(OrAll::This(these)) = &fields.tools { Some(has.all(these.tools.as_slice())) } else { None };

    let mut bounds = asked.rights.cloned().unwrap_or_else(Bounds::none);
    let could_write = !only_reads(&rights(&bounds)?.all());
    bounds.shell &= has.names("execute").iter().any(|name| !excluded.contains(name) && named.as_ref().is_none_or(|named| named.contains(name)));
    bounds.confinement = bounds.confinement.max(if writes { Confinement::None } else { Confinement::ReadOnly });
    let may = rights(&bounds)?.all();
    assert!(may.shell <= bounds.shell && may.confinement >= bounds.confinement, "it was to have less than it would have");
    if writes && !could_write {
        warnings.push(format!("{} only reads this time, since whoever starts it wants that or can't do more.", profile.role));
    }

    let mut tools = Tools { only: named, without: excluded, servers: BTreeSet::new() };
    tools.gets(profile, own, has, only_reads(&may));
    tools.keeps_to(&may, could_write, has, &mut warnings);
    tools.are_there(profile, asked, has, &mut warnings)?;
    let model = model(fields, own, asked, starter, has.models, &mut warnings)?;
    let thinking = asked.thinking.or(fields.thinking.as_ref()).cloned().or_else(|| own.map(|own| Line::cleaned(own.thinking)));
    let at_most = fields.timeout_ms.map(|ms| ms.get()).filter(|ms| (1..NO_LIMIT_MS).contains(ms)).map(Duration::from_millis);
    Ok(Picked { model, thinking, tools, bounds, at_most, warnings: warnings.iter().map(|it| Line::cleaned(it)).collect() })
}
fn only_reads(may: &Bounds) -> bool {
    may.confinement >= Confinement::ReadOnly
}
/// Whether its mode lets it write. Only a mode that isn't there is the usual one.
fn writes(profile: &Profile<'_>, own: Option<&Own>, warnings: &mut Vec<String>) -> bool {
    let Some(mode) = &profile.fields.mode else { return own.is_none_or(|own| own.writes) };
    let mode = mode.as_str().trim().to_lowercase();
    if !["writer", "read-only", "readonly"].contains(&mode.as_str()) {
        warnings.push(format!("The mode of {} can't be read, so it only reads.", profile.role));
    }
    mode == "writer"
}

// ---- tools

impl Has<'_> {
    fn names(&self, word: &str) -> BTreeSet<String> {
        let own = self.words.iter().find(|(it, _)| *it == word).map(|(_, names)| names.iter().map(|name| (*name).into()).collect());
        own.unwrap_or_else(|| [word.into()].into())
    }
    fn all(&self, words: &[Line]) -> BTreeSet<String> {
        words.iter().flat_map(|word| self.names(word.as_str().trim())).collect()
    }
    /// (`mcp` isn't a tool of every harness that has servers.)
    fn may_have(&self, name: &str) -> bool {
        name == "mcp" || self.tools.is_none_or(|tools| tools.contains(name))
    }
}
impl Tools {
    /// What it has if nobody says otherwise, and its servers: those that are named, and not `mcp`, which is all of them.
    fn gets(&mut self, profile: &Profile<'_>, own: Option<&Own>, has: &Has<'_>, only_reads: bool) {
        if let Some(only) = &mut self.only {
            only.extend(own.iter().flat_map(|_| ASKS.map(String::from)));
        } else if only_reads {
            let words = ["read", "search", "execute"].into_iter().chain(own.filter(|own| own.web).map(|_| "web")).chain(ASKS);
            self.only = Some(words.flat_map(|word| has.names(word)).collect());
        }
        let servers = profile.fields.mcp_servers.iter().flatten().map(|name| name.as_str().trim()).map(|name| name.strip_prefix("mcp:").unwrap_or(name).trim());
        self.servers = servers.filter(|name| !name.is_empty()).map(String::from).collect();
        if self.servers.contains("*") {
            self.servers.clear();
            self.only.iter_mut().for_each(|only| _ = only.insert("mcp".into()));
        } else if !self.servers.is_empty() || self.only.as_ref().is_none_or(|only| !only.contains("mcp")) {
            self.without.insert("mcp".into());
        }
    }
    /// Takes away what is excluded, and what is more than it may. (Deckhand's own tools ask `policy` each time.)
    fn keeps_to(&mut self, may: &Bounds, could_write: bool, has: &Has<'_>, warnings: &mut Vec<String>) {
        let is_too_much = |name: &String| {
            let is = |word: &str| has.names(word).contains(name);
            let starts_programs = TOGETHER.iter().any(|tool| tool.name() == *name);
            // A tool that nobody knows may write. One that reads has it if the user named it in the profile, and whoever starts it can write.
            let is_harmless = could_write || ["read", "search", "execute", "web"].into_iter().any(is) || ASKS.contains(&name.as_str());
            !may.shell && (is("execute") || starts_programs) || only_reads(may) && (starts_programs || is("edit") || !is_harmless)
        };
        let known = has.names("edit").into_iter().chain(has.names("execute")).chain(TOGETHER.map(|tool| tool.name()));
        let named: Vec<_> = self.only.iter().flatten().filter(|name| is_too_much(name)).cloned().collect();
        warnings.extend(named.iter().map(|name| format!("It doesn't get {name}, which could do more than it may.")));
        self.without.extend(known.filter(is_too_much).chain(named));
        self.only.iter_mut().for_each(|only| only.retain(|name| !self.without.contains(name)));
        self.servers.retain(|name| !self.without.contains(name) && !self.without.contains(&format!("mcp:{name}")) && !is_too_much(&format!("mcp:{name}")));
    }
    /// Refuses it if something isn't there that somebody named, and says what else isn't.
    fn are_there(&mut self, profile: &Profile<'_>, asked: &Wants<'_>, has: &Has<'_>, warnings: &mut Vec<String>) -> Result<(), Refusal> {
        let has_all = |word: &Line, is_there: &dyn Fn(&String) -> bool| {
            let names = has.names(word.as_str().trim());
            !names.is_empty() && names.iter().all(is_there)
        };
        let is_given = |name: &String| !self.without.contains(name) && self.only.as_ref().is_none_or(|only| only.contains(name)) && has.may_have(name);
        let is_web = |word: &Line| word.as_str().trim() == "web" || has.names("web").contains(word.as_str().trim());
        let named = if let Some(OrAll::This(these)) = &profile.fields.tools { these.tools.as_slice() } else { &[] };
        // (what was taken from it has been said)
        let named = named.iter().filter(|word| !is_web(word) && !has_all(word, &|name| self.without.contains(name) || has.may_have(name)));
        let missing: BTreeSet<_> = named.chain(asked.tools.iter().filter(|word| !has_all(word, &is_given))).map(Line::as_str).collect();
        if !missing.is_empty() {
            let missing = missing.into_iter().collect::<Vec<_>>().join(", ");
            return Err(Refusal::new(ErrorCode::MissingTools, format!("{} would start without {missing}.", profile.role)));
        }
        let gone = self.only.iter_mut().flat_map(|only| only.extract_if(.., |name| !has.may_have(name)));
        warnings.extend(gone.map(|name| format!("It does without {name}, which isn't there.")));
        Ok(())
    }
}

// ---- the model

/// Who makes a model, whichever way it is paid for: two of one maker see the same things.
struct Maker {
    name: &'static str,
    /// Providers that the user pays for by the month. (As v1 has them; one that ends in `-` or `:` is the beginning of a name.)
    subscriptions: &'static [&'static str],
    by_use: &'static [&'static str],
    /// How its models' own names begin.
    models: &'static [&'static str],
}
const MAKERS: [Maker; 3] = [
    Maker { name: "anthropic", subscriptions: &["claude-bridge", "claude-bridge-"], by_use: &["anthropic"], models: &["claude", "sonnet", "opus", "haiku"] },
    Maker {
        name: "google",
        subscriptions: &["antigravity", "antigravity-"],
        by_use: &["antigravity:", "google", "google-gemini-cli", "google-vertex", "google-antigravity", "agy"],
        models: &["gemini"],
    },
    Maker { name: "openai", subscriptions: &["openai-codex", "github-copilot"], by_use: &["openai", "copilot"], models: &["gpt", "o1", "o3", "o4", "codex"] },
];
fn is_one(provider: &str, of: &[&str]) -> bool {
    of.iter().any(|it| provider == *it || it.ends_with(['-', ':']) && provider.starts_with(it))
}
fn provider(model: &str) -> Option<String> {
    model.split_once('/').map(|(provider, _)| provider.to_lowercase())
}
fn is_subscription(model: &str) -> bool {
    provider(model).is_some_and(|it| MAKERS.iter().any(|maker| is_one(&it, maker.subscriptions)))
}
fn maker(model: &str) -> String {
    let (provider, name) = (provider(model), model.to_lowercase());
    let made = |maker: &&Maker| match &provider {
        Some(it) => is_one(it, maker.subscriptions) || is_one(it, maker.by_use),
        None => maker.models.iter().any(|begins| name.starts_with(begins)),
    };
    MAKERS.iter().find(made).map_or(provider.clone().unwrap_or(name.clone()), |maker| maker.name.into())
}

/// Which model a name means. `may_cost`: this one can be taken though it is paid for by use.
fn settle(name: &str, models: Models<'_>, may_cost: impl Fn(&str) -> bool) -> Result<Line, Refusal> {
    let (is_short, wanted) = (!name.contains('/'), name.to_lowercase());
    let found = match models {
        Models::These(all) => {
            let named: Vec<_> = all.iter().map(|it| (it, it.as_str().split_once('/').filter(|_| is_short).map_or(it.as_str(), |(_, name)| name).to_lowercase())).collect();
            let those = |fits: &dyn Fn(&str) -> bool| named.iter().filter(|(_, name)| fits(name)).map(|(it, _)| (*it).clone()).collect::<Vec<_>>();
            let exactly = those(&|name| name == wanted);
            if exactly.is_empty() && is_short { those(&|name| name.contains(&wanted)) } else { exactly }
        }
        Models::Unread if is_short => {
            return Err(Refusal::new(ErrorCode::NotNow, format!("Deckhand couldn't read which models there are, so it can't tell whose {name} is. Write its provider before it.")));
        }
        Models::Any | Models::Unread => vec![Line::cleaned(name)],
    };
    let is_free = |it: &&Line| provider(it.as_str()).is_none() || may_cost(it.as_str());
    let best = found.iter().find(|it| is_subscription(it.as_str())).or_else(|| found.iter().find(is_free));
    best.cloned().ok_or_else(|| match found.first() {
        Some(it) => Refusal::new(ErrorCode::UserOnly, format!("{it} may be paid for by use, so only the user chooses it: in the profile, written like this.")),
        None => Refusal::new(ErrorCode::NotFound, format!("There is no model {name}.")),
    })
}
fn model(fields: &ProfileFields, own: Option<&Own>, asked: &Wants<'_>, starter: Option<&Line>, models: Models<'_>, warnings: &mut Vec<String>) -> Result<Option<Line>, Refusal> {
    let is_name = |name: &&str| !name.is_empty() && !name.eq_ignore_ascii_case("inherit");
    let asks_for = asked.model.map(|name| name.as_str().trim()).filter(is_name);
    let written: Vec<_> = fields.model.iter().chain(fields.fallback_models.iter().flatten()).map(|name| name.as_str().trim()).filter(is_name).collect();
    let may_cost = |model: &str| {
        let by_user = written.iter().copied().chain(asks_for.filter(|_| asked.by_user));
        by_user.into_iter().any(|name| name.eq_ignore_ascii_case(model)) || starter.is_some_and(|starter| provider(starter.as_str()) == provider(model))
    };
    if let Some(name) = asks_for {
        return settle(name, models, may_cost).map(Some);
    }
    let found: Vec<_> = written.iter().map(|name| settle(name, models, may_cost)).collect();
    if let Some(starter) = starter.filter(|_| fields.other_provider.unwrap_or(own.is_some_and(|own| own.other_provider))) {
        let is_other = |model: &&Line| maker(model.as_str()) != maker(starter.as_str());
        let all = if let Models::These(all) = models { all } else { &[] };
        let theirs: Vec<_> = all.iter().filter(is_other).filter(|model| is_subscription(model.as_str())).collect();
        let real = theirs.iter().find(|model| !model.as_str().to_lowercase().ends_with("/default")).or(theirs.first());
        if let Some(other) = found.iter().flatten().find(is_other).or(real.copied()) {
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
