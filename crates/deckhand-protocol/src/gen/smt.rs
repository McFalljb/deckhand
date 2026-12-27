//! What `tests/formal` reads: answers of this crate, to which each proof holds its model before it proves something of it for all
//! values. The core has no rules of its own beside these: its test `policy::matrix::formal` asks a running core the same, through
//! its gate, and compares.
//!
//! | File | What is in it |
//! |---|---|
//! | `authority.json` | the authority table itself, with what `decide` answers |
//! | `caps.json` | what a child gets: every value of every limit by itself, as `decide` shows it, and examples that mix them |
//! | `safety_dial.json` | what each preset sets, what is set after one was chosen over another, and when a saved grant answers for the user |
//! | `tool_calls.json` | no proof: a validator holds the agents' tools to it |

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    agent::Confinement,
    authority::{About, Agents, Asker, Asks, Effect, GrantFacts, GrantPlace, GrantTaken, InBrowser, Is, Plugins, Row, Target, Verdict, decide, row},
    caller::AgentRole,
    command::{CommandName, library::GrantState},
    plugin::PluginCapability,
    policy::{Act, AgentRights, Bounds, Capability, Control, Decision, Level, Policies, Policy, PolicyChange, PolicyPreset, Reach, RolePolicy, ScriptPolicy, Starting},
};

/// Where the files are, from the repository's root.
pub const FOLDER: &str = "schema/smt";

pub(super) fn files() -> super::Files {
    let files = [("authority.json", authority()), ("caps.json", capabilities()), ("safety_dial.json", safety_dial()), ("tool_calls.json", super::agent::calls::calls())];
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
        "decision": Decision::ALL, "level": Level::ALL, "control": Control::ALL, "reach": Reach::ALL, "confinement": Confinement::ALL, "role": AgentRole::ALL,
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
            Effect::RunsAgain => "runs_again",
        },
        "lasts": row.lasts(),
        "asks": match row.asks { Asks::ByAct => "by_act", Asks::UnlessFree => "unless_free", Asks::Always => "always" },
        "atlas_only": row.atlas_only,
        "not_on_strict": row.not_on_strict,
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
        Is::NewNote { pinned } => vec![("pinned", pinned)],
        Is::LibraryItem { granted } => vec![("granted", granted)],
        Is::Agent { started, taken_over, muted, other_account, atlas } => {
            vec![("started", started), ("taken_over", taken_over), ("muted", muted), ("other_account", other_account), ("atlas", atlas)]
        }
        Is::NewAgent { beside, started, other_account } => vec![("beside", beside), ("started", started), ("other_account", other_account)],
        Is::Reload { several, other_account } | Is::Restart { several, other_account } => vec![("several", several), ("other_account", other_account)],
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
            About::NewNote => Is::NewNote { pinned: bit(0) },
            About::LibraryItem => Is::LibraryItem { granted: bit(0) },
            About::Agent => Is::Agent { started: bit(0), taken_over: bit(1), muted: bit(2), other_account: bit(3), atlas: bit(4) },
            About::NewAgent => Is::NewAgent { beside: bit(0), started: bit(1), other_account: bit(2) },
            About::Reload => Is::Reload { several: bit(0), other_account: bit(1) },
            About::Restart => Is::Restart { several: bit(0), other_account: bit(1) },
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
        // (the same decision for every area and act, but for the second of two acts: the last word)
        let scales = json!([role, to.level, to.control, to.reach, to.capability(Capability::Files), to.act(Act::Delete), to.confinement, target.at, to.act(Act::CurateNotes)]);
        json!([command, scales, is, answer(&decide(Asker::Agent(&rights), command, &target))]).to_string()
    };
    let by_chance = (0..800).map(|_| {
        let command = choices.of(&may);
        let (capability, act) = (choices.of(&often), choices.of(&often));
        let (role, level) = (choices.of(AgentRole::ALL), choices.of(Level::ALL));
        let (control, reach) = (choices.of(Control::ALL).max(choices.of(Control::ALL)), choices.of(Reach::ALL).max(choices.of(Reach::ALL)));
        let (confinement, shell) = (choices.of(Confinement::ALL).min(choices.of(Confinement::ALL)), choices.yes() || choices.yes());
        let opens_tabs = choices.yes();
        let target = Target { harmless: choices.yes(), ..Target::new(choices.of(Reach::ALL).min(choices.of(Reach::ALL)), choices.of(&all_facts(row(command).about))) };
        example(command, role, opens_tabs, &Bounds { confinement, shell, ..all_of(level, control, reach, capability, act) }, target)
    });
    let mut examples: Vec<_> = by_chance.collect();
    // Some commands have a rule of their own, and chance doesn't get there.
    for (confinement, shell) in Confinement::ALL.iter().flat_map(|confinement| [false, true].map(|shell| (*confinement, shell))) {
        let to = Bounds { confinement, shell, ..all_of(Level::Free, Control::Deckhand, Reach::AllLocal, Decision::Allow, Decision::Allow) };
        examples.extend(all_facts(About::App).into_iter().map(|is| example(CommandName::AppRestart, AgentRole::TabAgent, false, &to, Target::new(Reach::OwnSession, is))));
    }
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(move |level| (*role, *level))) {
        let to = all_of(level, Control::Deckhand, Reach::AllLocal, Decision::Allow, Decision::Allow);
        examples.extend(all_facts(About::HarnessSetting).into_iter().map(|is| example(CommandName::AgentConfigure, role, false, &to, Target::new(Reach::AllLocal, is))));
    }
    for (role, level, act, also) in AgentRole::ALL
        .iter()
        .flat_map(|role| [Level::Balanced, Level::Free].into_iter().flat_map(move |level| Decision::ALL.iter().flat_map(move |act| Decision::ALL.iter().map(move |also| (*role, level, *act, *also)))))
    {
        let mut to = all_of(level, Control::Deckhand, Reach::AllLocal, Decision::Allow, act);
        to.acts.insert(Act::CurateNotes, also);
        examples.extend(all_facts(About::NewNote).into_iter().map(|is| example(CommandName::MemoryNote, role, false, &to, Target::new(Reach::OwnSession, is))));
    }
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(move |level| (*role, *level))) {
        let to = all_of(level, Control::Deckhand, Reach::AllLocal, Decision::Allow, Decision::Allow);
        examples.extend([CommandName::MemoryNap, CommandName::MemoryForgetBlock].map(|command| example(command, role, false, &to, Target::new(Reach::SameProject, Is::Shared))));
    }
    lines(json!({ "scales": scales() }), &[("commands", commands.collect()), ("examples", examples), ("users", user_examples())])
}

/// What the user may from each of their places, for everything a command can be about.
fn user_examples() -> Vec<String> {
    let mut examples = vec![];
    for command in CommandName::ALL {
        for (at, is) in [Reach::OwnSession, Reach::PairedMachines].into_iter().flat_map(|at| all_facts(row(*command).about).into_iter().map(move |is| (at, is))) {
            let there: Vec<_> = facts(is).into_iter().filter(|(_, there)| *there).map(|(name, _)| name).collect();
            let of_users = matches!(is, Is::Extent { .. } | Is::Setting { .. } | Is::Restart { .. } | Is::NewNote { .. }) || there.is_empty();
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
        // (only who reaches far gets to another machine, and to somebody there)
        reach: choices.of(Reach::ALL).max(choices.of(Reach::ALL)),
        capabilities: [Capability::Files, Capability::Git].map(|it| (it, choices.of(&often))).into(),
        acts: [Act::Delete, Act::CloseTab].map(|it| (it, choices.of(&often))).into(),
        confinement: choices.of(Confinement::ALL),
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

// ---- one limit by itself
/// A limit of an agent, and what shows how much of it somebody has if nothing else is in their way.
struct Limit {
    name: &'static str,
    asks: Vec<(CommandName, Target)>,
    /// Every value it can have, and by hand what whoever has it hears of each of `asks`.
    shows: Vec<(Value, Vec<&'static str>)>,
    set: fn(&mut Bounds, usize),
}
fn limits() -> [Limit; 9] {
    use CommandName as C;
    const NO: &str = "refuse";
    const YES: &str = "allow";
    let near = |is| Target::new(Reach::OwnSession, is);
    let thing = Is::Thing { started: false, taken_over: false };
    let agent = |atlas| Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas };
    let runs = (C::ShellOpen, near(thing));
    [
        Limit {
            name: "level",
            asks: vec![(C::AgentSend, near(agent(true))), (C::JobSave, near(Is::JobText { beyond_author: true }))],
            shows: vec![(json!(Level::Strict), vec![NO, "ask"]), (json!(Level::Balanced), vec![YES, "ask"]), (json!(Level::Free), vec![YES, YES])],
            set: |to, n| to.level = Level::ALL[n],
        },
        Limit {
            name: "control",
            asks: vec![(C::FileList, near(thing)), (C::LibraryTemplateSave, near(Is::LibraryItem { granted: false }))],
            shows: vec![(json!(Control::OwnWork), vec![NO, NO]), (json!(Control::Workspace), vec![YES, NO]), (json!(Control::Deckhand), vec![YES, YES])],
            set: |to, n| to.control = Control::ALL[n],
        },
        Limit {
            name: "reach",
            asks: Reach::ALL.iter().map(|at| (C::AgentStatus, Target::new(*at, agent(false)))).collect(),
            shows: vec![
                (json!(Reach::OwnSession), vec![YES, NO, NO, NO, NO]),
                (json!(Reach::SameProject), vec![YES, YES, NO, NO, NO]),
                (json!(Reach::LinkedProjects), vec![YES, YES, YES, NO, NO]),
                (json!(Reach::AllLocal), vec![YES, YES, YES, YES, NO]),
                (json!(Reach::PairedMachines), vec![YES, YES, YES, YES, YES]),
            ],
            set: |to, n| to.reach = Reach::ALL[n],
        },
        Limit {
            name: "capability",
            asks: vec![(C::DocKeep, near(thing))],
            shows: vec![(json!(Decision::Deny), vec![NO]), (json!(Decision::Ask), vec!["ask"]), (json!(Decision::Allow), vec![YES])],
            set: |to, n| {
                to.capabilities.insert(Capability::Files, Decision::ALL[n]);
            },
        },
        Limit {
            name: "act",
            asks: vec![(C::FileTrash, near(thing))],
            shows: vec![(json!(Decision::Deny), vec![NO]), (json!(Decision::Ask), vec!["ask"]), (json!(Decision::Allow), vec![YES])],
            set: |to, n| {
                to.acts.insert(Act::Delete, Decision::ALL[n]);
            },
        },
        Limit {
            name: "confinement",
            asks: vec![(C::DocEdit, near(thing)), runs],
            // (one that nobody knows counts as the narrowest)
            shows: vec![
                (json!(Confinement::None), vec![YES, YES]),
                (json!(Confinement::Sandboxed), vec![YES, NO]),
                (json!(Confinement::ReadOnly), vec![NO, NO]),
                (json!(Confinement::NotKnown), vec![NO, NO]),
            ],
            set: |to, n| to.confinement = Confinement::ALL[n],
        },
        Limit { name: "shell", asks: vec![runs], shows: vec![(json!(false), vec![NO]), (json!(true), vec![YES])], set: |to, n| to.shell = n == 1 },
        // The two that no setting is about: whether it may open tabs, and whether anybody is there for it.
        Limit {
            name: "opens_tabs",
            asks: vec![(C::AgentStart, near(Is::NewAgent { beside: true, started: false, other_account: false }))],
            shows: vec![(json!(false), vec![NO]), (json!(true), vec![YES])],
            set: |_, _| {},
        },
        Limit { name: "role", asks: vec![(C::JobRun, near(Is::Job))], shows: vec![(json!(AgentRole::Job), vec![NO]), (json!(AgentRole::TabAgent), vec![YES])], set: |_, _| {} },
    ]
}
impl Limit {
    /// How much of it somebody has: whoever has that hears just this.
    fn of(&self, rights: &AgentRights) -> &Value {
        let hears: Vec<_> = self.asks.iter().map(|(command, target)| answer(&decide(Asker::Agent(rights), *command, target))).collect();
        &self.shows.iter().find(|(_, shows)| *shows == hears).unwrap_or_else(|| panic!("nobody with any {} hears {hears:?}", self.name)).0
    }
    fn json(&self) -> Value {
        let asked = |(command, target): &(CommandName, Target)| {
            let there: Vec<_> = facts(target.is).into_iter().filter(|(_, there)| *there).map(|(name, _)| name).collect();
            json!([command, target.at, there])
        };
        json!({ "asks": self.asks.iter().map(asked).collect::<Vec<_>>(), "shows": self.shows })
    }
}
/// What an agent with `parent` starts: `there` is what holds where it works.
fn child(parent: &AgentRights, there: &Bounds, asked: Option<&Bounds>, place: Reach, beside: bool, for_job: bool) -> Option<AgentRights> {
    let policies = Policies::new(set_to(there));
    parent.child(&Starting { place, beside, for_job, policies: &policies, project: None, confinement: there.confinement, shell: there.shell, asked }).ok()
}
/// Every value of this limit that the parent, the settings and the wish of whoever starts it can have, where all else is open.
fn whole(limit: &Limit) -> Vec<String> {
    let with = |n: usize| {
        let mut to = Bounds::none();
        (limit.set)(&mut to, n);
        to
    };
    let all = 0..limit.shows.len();
    let places = if limit.name == "reach" { Reach::ALL } else { &Reach::ALL[..1] };
    let mut cases = vec![];
    for (parent, there, asked) in all.clone().flat_map(|parent| all.clone().flat_map(move |there| [None].into_iter().chain((0..limit.shows.len()).map(Some)).map(move |asked| (parent, there, asked))))
    {
        for place in places {
            let made = child(&rights(AgentRole::TabAgent, &with(parent)), &with(there), asked.map(with).as_ref(), *place, false, false);
            let value = |n: usize| &limit.shows[n].0;
            cases.push(json!({ "parent": value(parent), "there": value(there), "asked": asked.map(value), "place": place, "child": made.as_ref().map(|made| limit.of(made)) }).to_string());
        }
    }
    cases
}

/// What an agent gets that another one starts, and what an agent may do on another machine.
fn capabilities() -> String {
    let limits = limits();
    let asks: BTreeMap<_, _> = limits.iter().map(|limit| (limit.name, limit.json())).collect();
    let [set @ .., may_open, attended] = &limits;
    let open = Bounds::none();
    let opens_tabs = [false, true].into_iter().flat_map(|parent| [false, true].map(|beside| (parent, beside))).map(|(parent, beside)| {
        let made = child(&AgentRights { opens_tabs: parent, ..rights(AgentRole::TabAgent, &open) }, &open, None, Reach::OwnSession, beside, false).expect("all is open");
        json!({ "parent": parent, "beside": beside, "child": may_open.of(&made) }).to_string()
    });
    let roles = AgentRole::ALL.iter().flat_map(|parent| [false, true].map(|for_job| (*parent, for_job))).map(|(parent, for_job)| {
        let made = child(&rights(parent, &open), &open, None, Reach::OwnSession, false, for_job).expect("all is open");
        json!({ "parent": parent, "for_job": for_job, "child": attended.of(&made) }).to_string()
    });
    let (opens_tabs, roles) = (opens_tabs.collect(), roles.collect());

    let mut choices = Choices(7);
    let mixed: Vec<_> = (0..120)
        .map(|_| {
            let there = some_bounds(&mut choices);
            let opens_tabs = choices.yes();
            // (only whom another agent started can't open tabs, and that is never Atlas)
            let role = choices.of(if opens_tabs { AgentRole::ALL } else { &[AgentRole::TabAgent, AgentRole::Job] });
            let parent = AgentRights { opens_tabs, ..rights(role, &some_bounds(&mut choices)) };
            let asked = choices.yes().then(|| some_bounds(&mut choices));
            let (place, beside, for_job) = (choices.of(Reach::ALL), choices.yes(), choices.yes());
            let visitor = parent.visiting(&Policies::new(set_to(&there))).ok();
            // (it works in a project of this machine, where something else is set than for whoever is in none)
            let within = some_bounds(&mut choices);
            let visitors = visitor.as_ref().and_then(|visitor| child(visitor, &within, asked.as_ref(), Reach::AllLocal, beside, for_job));
            let child = child(&parent, &there, asked.as_ref(), place, beside, for_job);
            json!({
                "parent": rights_json(&parent), "there": bounds_json(&there), "asked": asked.as_ref().map(bounds_json), "place": place, "beside": beside, "for_job": for_job,
                "child": child.as_ref().map(rights_json), "visitor": visitor.as_ref().map(rights_json),
                "within": bounds_json(&within), "visitors": visitors.as_ref().map(rights_json),
            })
            .to_string()
        })
        .collect();
    let mut sections: Vec<_> = set.iter().map(|limit| (limit.name, whole(limit))).collect();
    sections.extend([("opens_tabs", opens_tabs), ("role", roles), ("examples", mixed)]);
    lines(json!({ "scales": scales(), "limits": asks }), &sections)
}

/// What each preset sets, and what a saved grant changes.
fn safety_dial() -> String {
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
    // Whether a grant answers, by all that is known of it.
    let grants = GrantFacts::all().map(|it| {
        let GrantFacts { state, taken, same_account, default_account, place, names_it } = it;
        json!({ "state": state, "taken": taken, "place": place, "same_account": same_account, "default_account": default_account, "names_it": names_it, "answers": it.answers() }).to_string()
    });
    // What an agent hears of a change of something in the library, with what is set for the area and for the act, if a grant answers and if none does.
    let granted =
        AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().flat_map(move |level| Decision::ALL.iter().flat_map(move |area| Decision::ALL.iter().map(move |act| (*role, *level, *area, *act)))));
    let granted = granted.map(|(role, level, area, act)| {
        let rights = rights(role, &all_of(level, Control::Deckhand, Reach::AllLocal, area, act));
        let hears = |granted| match decide(Asker::Agent(&rights), CommandName::SkillWrite, &Target::new(Reach::OwnSession, Is::LibraryItem { granted })) {
            Verdict::Granted => "granted",
            other => answer(&other),
        };
        json!({ "role": role, "level": level, "area": area, "act": act, "without": hears(false), "with": hears(true) }).to_string()
    });
    let words = json!({ "state": GrantState::ALL, "taken": GrantTaken::ALL, "place": GrantPlace::ALL });
    lines(json!({ "scales": scales(), "grant": words, "presets": presets }), &[("chosen", one_after_another.collect()), ("grants", grants.collect()), ("granted", granted.collect())])
}
