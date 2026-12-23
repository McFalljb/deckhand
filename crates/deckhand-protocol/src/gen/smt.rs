//! What the Z3 proofs in `tests/formal/smt` read. `authority.json` is the authority table itself, with what
//! `decide` answers. The other three are examples of the rules in this crate: until the core has code of its own
//! for them, a proof holds the rules, and the examples hold the proof to them.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    agent::Confinement,
    authority::{About, Agents, Asker, Asks, Effect, Is, Plugins, Row, Target, Verdict, decide, row, v1},
    caller::AgentRole,
    command::CommandName,
    plugin::PluginCapability,
    policy::{Act, AgentRights, Capability, Control, Decision, Level, Policy, PolicyChange, PolicyPreset, Reach, ScriptPolicy, Starting},
};

/// Where the files are, from the repository's root.
pub const FOLDER: &str = "schema/smt";

const CONFINEMENTS: &[Confinement] = &[Confinement::None, Confinement::Sandboxed, Confinement::ReadOnly, Confinement::NotKnown];

pub fn files() -> BTreeMap<&'static str, String> {
    [("authority.json", authority()), ("caps.json", capabilities()), ("scope.json", scope()), ("safety_dial.json", safety_dial())].into()
}

/// A steady stream of choices: the same examples each time.
struct Choices(u64);
impl Choices {
    fn next(&mut self) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize
    }
    fn of<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.next() % from.len()]
    }
    fn yes(&mut self) -> bool {
        self.next().is_multiple_of(2)
    }
}

/// One entry to a line, so that a changed row is a changed line. A section whose entries have names is an object.
fn lines(head: Value, sections: &[(&str, Vec<String>)]) -> String {
    let mut parts: Vec<_> = head.as_object().expect("an object").iter().map(|(key, value)| format!("  {}: {value}", json!(key))).collect();
    parts.extend(sections.iter().map(|(name, entries)| {
        let (open, close) = if entries.first().is_some_and(|entry| entry.starts_with('"')) { ('{', '}') } else { ('[', ']') };
        format!("  {}: {open}\n    {}\n  {close}", json!(name), entries.join(",\n    "))
    }));
    format!("{{\n{}\n}}\n", parts.join(",\n"))
}

/// The words of each scale, least first, as `<` has them.
fn scales() -> Value {
    json!({
        "decision": Decision::ALL, "level": Level::ALL, "control": Control::ALL, "reach": Reach::ALL, "confinement": CONFINEMENTS, "role": AgentRole::ALL,
    })
}

fn row_json(row: &Row) -> Value {
    let users = [("here", row.users.here), ("browser", row.users.browser), ("elsewhere", row.users.elsewhere)];
    json!({
        "users": users.iter().filter(|(_, may)| *may).map(|(place, _)| place).collect::<Vec<_>>(),
        "trust_root": row.trust_root,
        "about": row.about,
        "agents": match row.agents {
            Agents::Never => json!("never"),
            Agents::Itself => json!("itself"),
            Agents::May { capability, control, started } => json!({ "capability": capability, "control": control, "started": started }),
        },
        "act": row.act,
        "effect": match row.effect { Effect::None => "none", Effect::Files => "files", Effect::Programs => "programs" },
        "asks": match row.asks { Asks::ByAct => "by_act", Asks::UnlessFree => "unless_free", Asks::Always => "always" },
        "yes_here": row.yes_here,
        "scripts": row.scripts,
        "plugins": match row.plugins { Plugins::Never => json!("never"), Plugins::Itself => json!("itself"), Plugins::With(capability) => json!(capability) },
        "local_only": row.local_only(),
    })
}

/// A target's facts by name, and every set of them there is for a kind.
fn facts(is: Is) -> Vec<(&'static str, bool)> {
    match is {
        Is::Itself | Is::Deckhand | Is::Shared | Is::Job => vec![],
        Is::Thing { started, taken_over } => vec![("started", started), ("taken_over", taken_over)],
        Is::LibraryItem { granted } => vec![("granted", granted)],
        Is::Agent { started, taken_over, muted, other_account, atlas } => {
            vec![("started", started), ("taken_over", taken_over), ("muted", muted), ("other_account", other_account), ("atlas", atlas)]
        }
        Is::NewAgent { beside } => vec![("beside", beside)],
        Is::JobText { beyond_author } => vec![("beyond_author", beyond_author)],
        Is::App { listed } => vec![("listed", listed)],
        Is::Setting { guarded, window } => vec![("guarded", guarded), ("window", window)],
        Is::Extent { wide } => vec![("wide", wide)],
    }
}
fn all_facts(about: About) -> Vec<Is> {
    let with = |n: u32| {
        let bit = |at: u32| n >> at & 1 == 1;
        match about {
            About::Itself => Is::Itself,
            About::Deckhand => Is::Deckhand,
            About::Shared => Is::Shared,
            About::Job => Is::Job,
            About::Thing => Is::Thing { started: bit(0), taken_over: bit(1) },
            About::LibraryItem => Is::LibraryItem { granted: bit(0) },
            About::Agent => Is::Agent { started: bit(0), taken_over: bit(1), muted: bit(2), other_account: bit(3), atlas: bit(4) },
            About::NewAgent => Is::NewAgent { beside: bit(0) },
            About::JobText => Is::JobText { beyond_author: bit(0) },
            About::App => Is::App { listed: bit(0) },
            About::Setting => Is::Setting { guarded: bit(0), window: bit(1) },
            About::Extent => Is::Extent { wide: bit(0) },
        }
    };
    (0..1 << facts(with(0)).len()).map(with).collect()
}

fn answer(verdict: &Verdict) -> &'static str {
    match verdict {
        Verdict::Refuse(_) => "refuse",
        Verdict::Ask => "ask",
        Verdict::Allow | Verdict::Granted => "allow",
    }
}

/// As much as settings can give an agent of this role.
fn everything(role: AgentRole) -> AgentRights {
    AgentRights {
        role,
        level: Level::Free,
        control: Control::Deckhand,
        reach: Reach::PairedMachines,
        capabilities: Capability::ALL.iter().map(|it| (*it, Decision::Allow)).collect(),
        acts: Act::ALL.iter().map(|it| (*it, Decision::Allow)).collect(),
        confinement: Confinement::None,
        shell: true,
        opens_tabs: true,
        given_less: false,
    }
}

/// The most each caller can get for a command, whatever is set and whatever it is about: on this machine, and
/// on another. Who isn't named gets nothing.
fn most(command: CommandName) -> Value {
    let agents = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(everything);
    let scripts = ScriptPolicy { acts: agents[0].acts.clone() };
    let askers = [
        ("here", Asker::UserHere),
        ("browser", Asker::UserInBrowser),
        ("elsewhere", Asker::UserElsewhere),
        ("atlas", Asker::Agent(&agents[0])),
        ("tab_agent", Asker::Agent(&agents[1])),
        ("job", Asker::Agent(&agents[2])),
        ("script", Asker::Script(&scripts)),
        ("plugin", Asker::Plugin(PluginCapability::ALL)),
        ("sandboxed", Asker::Sandboxed),
        ("content", Asker::Content),
        ("nobody", Asker::Nobody),
    ];
    let at = |asker, places: &[Reach]| {
        let targets = places.iter().flat_map(|at| all_facts(row(command).about).into_iter().flat_map(move |is| [false, true].map(|harmless| Target { harmless, ..Target::new(*at, is) })));
        let answers: Vec<_> = targets.map(|target| answer(&decide(asker, command, &target))).collect();
        ["allow", "ask", "refuse"].into_iter().find(|it| answers.contains(it)).expect("there is a target")
    };
    let (near, far) = Reach::ALL.split_at(Reach::ALL.len() - 1);
    let found = askers.into_iter().map(|(name, asker)| (name, [at(asker, near), at(asker, far)]));
    json!(found.filter(|(_, both)| *both != ["refuse", "refuse"]).collect::<BTreeMap<_, _>>())
}

fn authority() -> String {
    let commands = CommandName::ALL.iter().map(|command| {
        let mut entry = row_json(&row(*command));
        entry["most"] = most(*command);
        format!("{}: {entry}", json!(command))
    });
    let mut choices = Choices(5);
    let may: Vec<_> = CommandName::ALL.iter().copied().filter(|command| matches!(row(*command).agents, Agents::May { .. })).collect();
    let often = [Decision::Allow, Decision::Allow, Decision::Allow, Decision::Ask, Decision::Deny];
    let examples: Vec<_> = (0..800)
        .map(|_| {
            let command = choices.of(&may);
            let (capability, act) = (choices.of(&often), choices.of(&often));
            let rights = AgentRights {
                role: choices.of(AgentRole::ALL),
                level: choices.of(Level::ALL),
                control: choices.of(Control::ALL).max(choices.of(Control::ALL)),
                reach: choices.of(Reach::ALL).max(choices.of(Reach::ALL)),
                capabilities: Capability::ALL.iter().map(|it| (*it, capability)).collect(),
                acts: Act::ALL.iter().map(|it| (*it, act)).collect(),
                confinement: choices.of(CONFINEMENTS).min(choices.of(CONFINEMENTS)),
                shell: choices.yes() || choices.yes(),
                opens_tabs: choices.yes(),
                given_less: false,
            };
            let target = Target { harmless: choices.yes(), ..Target::new(choices.of(Reach::ALL).min(choices.of(Reach::ALL)), choices.of(&all_facts(row(command).about))) };
            let mut is: Vec<_> = facts(target.is).into_iter().filter(|(_, there)| *there).map(|(name, _)| name).collect();
            let flags = [("harmless", target.harmless), ("shell", rights.shell), ("opens_tabs", rights.opens_tabs)];
            is.extend(flags.into_iter().filter(|(_, there)| *there).map(|(name, _)| name));
            let scales = json!([rights.role, rights.level, rights.control, rights.reach, capability, act, rights.confinement, target.at]);
            json!([command, scales, is, answer(&decide(Asker::Agent(&rights), command, &target))]).to_string()
        })
        .collect();
    lines(json!({ "scales": scales() }), &[("commands", commands.collect()), ("examples", examples), ("users", user_examples())])
}

/// What the user may from each of their places, where it isn't the same for all a command can be about.
fn user_examples() -> Vec<String> {
    let several = |command: &&CommandName| row(**command).yes_here || matches!(row(**command).about, About::Extent | About::Setting);
    let mut examples = vec![];
    for command in CommandName::ALL.iter().filter(several) {
        for (at, is) in [Reach::OwnSession, Reach::PairedMachines].into_iter().flat_map(|at| all_facts(row(*command).about).into_iter().map(move |is| (at, is))) {
            let there: Vec<_> = facts(is).into_iter().filter(|(_, there)| *there).map(|(name, _)| name).collect();
            for (place, asker) in [("here", Asker::UserHere), ("browser", Asker::UserInBrowser), ("elsewhere", Asker::UserElsewhere)] {
                examples.push(json!([command, place, at, there, answer(&decide(asker, *command, &Target::new(at, is)))]).to_string());
            }
        }
    }
    examples
}

fn some_rights(choices: &mut Choices) -> AgentRights {
    let often = [Decision::Allow, Decision::Allow, Decision::Ask, Decision::Deny];
    AgentRights {
        role: choices.of(AgentRole::ALL),
        level: choices.of(Level::ALL),
        control: choices.of(Control::ALL),
        reach: choices.of(Reach::ALL),
        capabilities: [Capability::Files, Capability::Git].map(|it| (it, choices.of(&often))).into(),
        acts: [Act::Delete, Act::CloseTab].map(|it| (it, choices.of(&often))).into(),
        confinement: choices.of(CONFINEMENTS),
        shell: choices.yes(),
        opens_tabs: choices.yes(),
        given_less: false,
    }
}
fn rights_json(rights: &AgentRights) -> Value {
    let named = |capability, act| json!([rights.capability(capability), rights.act(act)]);
    json!({
        "role": rights.role, "level": rights.level, "control": rights.control, "reach": rights.reach, "confinement": rights.confinement,
        "one": named(Capability::Files, Act::Delete), "other": named(Capability::Git, Act::CloseTab), "shell": rights.shell, "opens_tabs": rights.opens_tabs,
    })
}

/// What `AgentRights::child` makes of a parent, the settings where the child works, and what was asked for.
fn capabilities() -> String {
    let mut choices = Choices(7);
    let examples: Vec<_> = (0..120)
        .map(|_| {
            let (parent, there) = (some_rights(&mut choices), some_rights(&mut choices));
            let asked = choices.yes().then(|| some_rights(&mut choices));
            let (place, beside) = (choices.of(Reach::ALL), choices.yes());
            let mut policy = Policy::preset(there.level);
            for own in policy.roles.values_mut() {
                (own.control, own.reach, own.capabilities, own.acts) = (there.control, there.reach, there.capabilities.clone(), there.acts.clone());
            }
            let child = parent.child(&Starting { place, beside, policy: &policy, confinement: there.confinement, shell: there.shell, asked: asked.as_ref() });
            json!({ "parent": rights_json(&parent), "there": rights_json(&there), "asked": asked.as_ref().map(rights_json), "place": place, "beside": beside, "child": child.as_ref().map(rights_json) })
                .to_string()
        })
        .collect();
    lines(json!({ "scales": scales() }), &[("examples", examples)])
}

/// How far an agent's reach goes when it is seen from somewhere it reaches.
fn scope() -> String {
    let examples = Reach::ALL.iter().flat_map(|reach| Reach::ALL.iter().map(move |place| json!({ "reach": reach, "place": place, "carried": reach.carried_to(*place) }).to_string()));
    lines(json!({ "scales": scales() }), &[("examples", examples.collect())])
}

/// What v1's level and its three dials become, and what each preset sets.
fn safety_dial() -> String {
    let acts = |role: AgentRole, policy: &Policy| json!(policy.roles[&role].acts);
    let presets: BTreeMap<String, Value> = Level::ALL
        .iter()
        .map(|level| {
            let policy = Policy::preset(*level);
            let change = PolicyChange::Preset(PolicyPreset { preset: *level });
            let roles: BTreeMap<_, _> = AgentRole::ALL.iter().map(|role| (*role, json!(policy.roles[role]))).collect();
            (json!(level).as_str().expect("a word").into(), json!({ "change": change, "roles": roles, "scripts": policy.scripts }))
        })
        .collect();
    let every =
        Level::ALL.iter().flat_map(|level| Level::ALL.iter().flat_map(move |mods| Level::ALL.iter().flat_map(move |memory| Level::ALL.iter().map(move |skills| (*level, *mods, *memory, *skills)))));
    let examples = every.map(|(level, mods, atlas_memory, atlas_skills)| {
        let policy = v1::Settings { level, mods, atlas_memory, atlas_skills, ..v1::Settings::level(level) }.policy();
        json!({ "level": level, "mods": mods, "memory": atlas_memory, "skills": atlas_skills, "now": policy.level, "atlas": acts(AgentRole::Atlas, &policy), "tab_agent": acts(AgentRole::TabAgent, &policy) }).to_string()
    });
    lines(json!({ "scales": scales(), "presets": presets }), &[("examples", examples.collect())])
}
