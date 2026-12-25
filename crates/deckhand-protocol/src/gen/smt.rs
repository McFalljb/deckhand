//! What `tests/formal` reads. `authority.json` is the authority table itself, with what `decide` answers. Three are
//! examples of the rules in this crate: until the core has code of its own for them, a proof holds the rules, and the
//! examples hold the proof to them. `tool_calls.json` has no proof: a validator holds the agents' tools to it.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    agent::Confinement,
    authority::{About, Agents, Asker, Asks, Effect, InBrowser, Is, Plugins, Row, Target, Verdict, decide, row, v1},
    caller::AgentRole,
    command::CommandName,
    plugin::PluginCapability,
    policy::{Act, AgentRights, Bounds, Capability, Control, Decision, Level, Policies, Policy, PolicyChange, PolicyPreset, Reach, RolePolicy, ScriptPolicy, Starting},
};

/// Where the files are, from the repository's root.
pub const FOLDER: &str = "schema/smt";

const CONFINEMENTS: &[Confinement] = &[Confinement::None, Confinement::Sandboxed, Confinement::ReadOnly, Confinement::NotKnown];

pub(super) fn files() -> super::Files {
    let files = [("authority.json", authority()), ("caps.json", capabilities()), ("scope.json", scope()), ("safety_dial.json", safety_dial()), ("tool_calls.json", super::agent::calls::calls())];
    files.map(|(name, text)| (name.into(), text)).into()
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
    let may = |may| if may { "allow" } else { "refuse" };
    let browser = match row.users.browser {
        InBrowser::Never => "refuse",
        InBrowser::AsksHere => "ask",
        InBrowser::May => "allow",
    };
    json!({
        "users": { "here": may(row.users.here), "browser": browser, "elsewhere": may(row.users.elsewhere) },
        "trust_root": row.trust_root,
        "about": row.about,
        "agents": match row.agents {
            Agents::Never => json!("never"),
            Agents::Itself => json!("itself"),
            Agents::May { capability, control, started } => json!({ "capability": capability, "control": control, "started": started }),
        },
        "act": row.act,
        "effect": match row.effect {
            Effect::None => "none",
            Effect::Lasts => "lasts",
            Effect::Files => "files",
            Effect::Programs => "programs",
            Effect::MayStartPrograms => "may_start_programs",
        },
        "lasts": row.lasts(),
        "asks": match row.asks { Asks::ByAct => "by_act", Asks::UnlessFree => "unless_free", Asks::Always => "always" },
        "scripts": row.scripts,
        "plugins": match row.plugins { Plugins::Never => json!("never"), Plugins::Itself => json!("itself"), Plugins::With(capability) => json!(capability) },
        "local_only": row.local_only(),
        "as_in_do": row.as_in_do,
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
        Is::NewAgent { beside, started, other_account } => vec![("beside", beside), ("started", started), ("other_account", other_account)],
        Is::JobText { beyond_author } => vec![("beyond_author", beyond_author)],
        Is::App { listed } => vec![("listed", listed)],
        Is::Setting { guarded, window } => vec![("guarded", guarded), ("window", window)],
        Is::HarnessSetting { guarded, weakens } => vec![("guarded", guarded), ("weakens", weakens)],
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
            About::NewAgent => Is::NewAgent { beside: bit(0), started: bit(1), other_account: bit(2) },
            About::JobText => Is::JobText { beyond_author: bit(0) },
            About::App => Is::App { listed: bit(0) },
            About::Setting => Is::Setting { guarded: bit(0), window: bit(1) },
            About::HarnessSetting => Is::HarnessSetting { guarded: bit(0), weakens: bit(1) },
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

/// The same decision for every area and act.
fn all_of(level: Level, control: Control, reach: Reach, capability: Decision, act: Decision) -> Bounds {
    let capabilities = Capability::ALL.iter().map(|it| (*it, capability)).collect();
    Bounds { level, control, reach, capabilities, acts: Act::ALL.iter().map(|it| (*it, act)).collect(), ..Bounds::none() }
}
/// Settings that give every role this.
fn set_to(to: &Bounds) -> Policy {
    let mut policy = Policy::preset(to.level);
    for own in policy.roles.values_mut() {
        *own = RolePolicy { control: to.control, reach: to.reach, capabilities: to.capabilities.clone(), acts: to.acts.clone() };
    }
    policy
}
fn rights(role: AgentRole, to: &Bounds) -> AgentRights {
    Policies::new(set_to(to)).rights(None, role, to.confinement, to.shell).expect("every role is there")
}

/// The most each caller can get for a command, whatever is set and whatever it is about: on this machine, and
/// on another. Who isn't named gets nothing.
fn most(command: CommandName) -> Value {
    let agents = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(|role| rights(role, &Bounds::none()));
    let scripts = Policy { level: Level::Free, scripts: ScriptPolicy { acts: Bounds::none().acts }, ..Policy::preset(Level::Free) };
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
    let example = |command: CommandName, role: AgentRole, opens_tabs: bool, to: &Bounds, target: Target| {
        let rights = AgentRights { opens_tabs, ..rights(role, to) };
        let mut is: Vec<_> = facts(target.is).into_iter().filter(|(_, there)| *there).map(|(name, _)| name).collect();
        let flags = [("harmless", target.harmless), ("shell", to.shell), ("opens_tabs", opens_tabs)];
        is.extend(flags.into_iter().filter(|(_, there)| *there).map(|(name, _)| name));
        // (the same decision for every area and act)
        let scales = json!([role, to.level, to.control, to.reach, to.capability(Capability::Files), to.act(Act::Delete), to.confinement, target.at]);
        json!([command, scales, is, answer(&decide(Asker::Agent(&rights), command, &target))]).to_string()
    };
    let by_chance = (0..800).map(|_| {
        let command = choices.of(&may);
        let (capability, act) = (choices.of(&often), choices.of(&often));
        let (role, level) = (choices.of(AgentRole::ALL), choices.of(Level::ALL));
        let (control, reach) = (choices.of(Control::ALL).max(choices.of(Control::ALL)), choices.of(Reach::ALL).max(choices.of(Reach::ALL)));
        let (confinement, shell) = (choices.of(CONFINEMENTS).min(choices.of(CONFINEMENTS)), choices.yes() || choices.yes());
        let opens_tabs = choices.yes();
        let target = Target { harmless: choices.yes(), ..Target::new(choices.of(Reach::ALL).min(choices.of(Reach::ALL)), choices.of(&all_facts(row(command).about))) };
        example(command, role, opens_tabs, &Bounds { confinement, shell, ..all_of(level, control, reach, capability, act) }, target)
    });
    let mut examples: Vec<_> = by_chance.collect();
    // One command has a rule of its own, and chance doesn't get there.
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(move |level| (*role, *level))) {
        let to = all_of(level, Control::Deckhand, Reach::AllLocal, Decision::Allow, Decision::Allow);
        examples.extend(all_facts(About::HarnessSetting).into_iter().map(|is| example(CommandName::AgentConfigure, role, false, &to, Target::new(Reach::AllLocal, is))));
    }
    lines(json!({ "scales": scales() }), &[("commands", commands.collect()), ("examples", examples), ("users", user_examples())])
}

/// What the user may from each of their places, for everything a command can be about.
fn user_examples() -> Vec<String> {
    let mut examples = vec![];
    for command in CommandName::ALL {
        for (at, is) in [Reach::OwnSession, Reach::PairedMachines].into_iter().flat_map(|at| all_facts(row(*command).about).into_iter().map(move |is| (at, is))) {
            let there: Vec<_> = facts(is).into_iter().filter(|(_, there)| *there).map(|(name, _)| name).collect();
            let of_users = matches!(is, Is::Extent { .. } | Is::Setting { .. }) || there.is_empty();
            for (place, asker) in [("here", Asker::UserHere), ("browser", Asker::UserInBrowser), ("elsewhere", Asker::UserElsewhere)] {
                let answer = answer(&decide(asker, *command, &Target::new(at, is)));
                if of_users {
                    examples.push(json!([command, place, at, there, answer]).to_string());
                }
            }
        }
    }
    examples
}

fn some_bounds(choices: &mut Choices) -> Bounds {
    let often = [Decision::Allow, Decision::Allow, Decision::Ask, Decision::Deny];
    Bounds {
        level: choices.of(Level::ALL),
        control: choices.of(Control::ALL),
        reach: choices.of(Reach::ALL),
        capabilities: [Capability::Files, Capability::Git].map(|it| (it, choices.of(&often))).into(),
        acts: [Act::Delete, Act::CloseTab].map(|it| (it, choices.of(&often))).into(),
        confinement: choices.of(CONFINEMENTS),
        shell: choices.yes(),
    }
}
fn bounds_json(to: &Bounds) -> Value {
    let named = |capability, act| json!([to.capability(capability), to.act(act)]);
    json!({
        "level": to.level, "control": to.control, "reach": to.reach, "confinement": to.confinement,
        "one": named(Capability::Files, Act::Delete), "other": named(Capability::Git, Act::CloseTab), "shell": to.shell,
    })
}
fn rights_json(rights: &AgentRights) -> Value {
    let mut json = bounds_json(&rights.all());
    (json["role"], json["opens_tabs"]) = (json!(rights.role), json!(rights.opens_tabs));
    json
}

/// What `AgentRights::child` makes of a parent, the settings where the child works, and what was asked for. And what
/// `AgentRights::visiting` makes of an agent and the settings of another machine.
fn capabilities() -> String {
    let mut choices = Choices(7);
    let examples: Vec<_> = (0..120)
        .map(|_| {
            let there = some_bounds(&mut choices);
            let parent = AgentRights { opens_tabs: choices.yes(), ..rights(choices.of(AgentRole::ALL), &some_bounds(&mut choices)) };
            let asked = choices.yes().then(|| some_bounds(&mut choices));
            let (place, beside, for_job) = (choices.of(Reach::ALL), choices.yes(), choices.yes());
            let policies = Policies::new(set_to(&there));
            let child = parent.child(&Starting { place, beside, for_job, policies: &policies, project: None, confinement: there.confinement, shell: there.shell, asked: asked.as_ref() });
            json!({
                "parent": rights_json(&parent), "there": bounds_json(&there), "asked": asked.as_ref().map(bounds_json), "place": place, "beside": beside, "for_job": for_job,
                "child": child.as_ref().ok().map(rights_json), "visitor": parent.visiting(&policies).as_ref().ok().map(rights_json),
            })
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
            let change = PolicyChange::Preset(PolicyPreset { preset: *level, role: None });
            let roles: BTreeMap<_, _> = AgentRole::ALL.iter().map(|role| (*role, json!(policy.roles[role]))).collect();
            (json!(level).as_str().expect("a word").into(), json!({ "change": change, "roles": roles, "scripts": policy.scripts }))
        })
        .collect();
    // A preset for one role, or for all of them, over another: which one each role has then, and the scripts, and the level.
    let one_after_another = Level::ALL.iter().flat_map(|before| {
        let to = Level::ALL.iter().flat_map(|preset| [None].into_iter().chain(AgentRole::ALL.iter().map(|role| Some(*role))).map(move |role| PolicyPreset { preset: *preset, role }));
        to.map(move |to| {
            let mut policies = Policies::new(Policy::preset(*before));
            policies.change(None, PolicyChange::Preset(to.clone())).expect("it can be chosen");
            let now = policies.everywhere;
            let scripts = Level::ALL.iter().find(|level| Policy::preset(**level).scripts == now.scripts);
            let roles: BTreeMap<_, _> = AgentRole::ALL.iter().map(|role| (*role, now.name(*role))).collect();
            json!({ "before": before, "chosen": to, "roles": roles, "scripts": scripts, "level": now.level }).to_string()
        })
    });
    let every =
        Level::ALL.iter().flat_map(|level| Level::ALL.iter().flat_map(move |mods| Level::ALL.iter().flat_map(move |memory| Level::ALL.iter().map(move |skills| (*level, *mods, *memory, *skills)))));
    let mut choices = Choices(11);
    let examples = every.map(|(level, mods, atlas_memory, atlas_skills)| {
        let confirm = [(); v1::Who::ALL.len()].map(|()| [(); v1::Class::ALL.len()].map(|()| choices.of(v1::Mode::ALL)));
        let policy = v1::Settings { level, mods, atlas_memory, atlas_skills, confirm }.policy();
        let confirm: BTreeMap<_, BTreeMap<_, _>> = v1::Who::ALL.iter().map(|who| (*who, v1::Class::ALL.iter().map(|class| (*class, confirm[*who as usize][*class as usize])).collect())).collect();
        json!({
            "level": level, "mods": mods, "memory": atlas_memory, "skills": atlas_skills, "confirm": confirm, "now": policy.level,
            "atlas": acts(AgentRole::Atlas, &policy), "tab_agent": acts(AgentRole::TabAgent, &policy), "script": policy.scripts.acts,
        })
        .to_string()
    });
    let mut scales = scales();
    scales["mode"] = json!(v1::Mode::ALL);
    lines(json!({ "scales": scales, "presets": presets }), &[("chosen", one_after_another.collect()), ("examples", examples.collect())])
}
