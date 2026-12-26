//! The files that the proofs of `tests/formal` read, put to a running core: whoever is in them is started, asks at the gate, and
//! gets what the file says. So a proof holds of what happens. (That a file is what the generator writes now is the protocol's own
//! test, `tests/generated.rs`.)

use deckhand_protocol::{
    authority::{
        Is,
        v1::{Class, Mode, Settings, Who as Asks},
    },
    policy::{Act, AgentRights, Capability, Level, PolicyChange, PolicyPreset, Reach},
    which::{Place, Yes},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{
    super::{import, rights_of, visits},
    v1::saved,
    *,
};

fn file(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON")
}
fn all(of: &Value) -> &[Value] {
    of.as_array().expect("a list")
}
fn is<T: DeserializeOwned>(word: &Value) -> T {
    serde_json::from_value(word.clone()).unwrap_or_else(|why| panic!("{word}: {why}"))
}
/// What a command is about, by the names of what is true of it.
fn target(command: CommandName, at: &Value, there: &Value) -> Target {
    let of = |name: &str| all(there).iter().any(|it| it == name);
    let (started, taken_over, other_account, guarded) = (of("started"), of("taken_over"), of("other_account"), of("guarded"));
    let it = match Target::easiest(command).is {
        it @ (Is::Itself | Is::Deckhand | Is::Shared | Is::Job) => it,
        Is::Thing { .. } => Is::Thing { started, taken_over },
        Is::NewNote { .. } => Is::NewNote { pinned: of("pinned") },
        Is::LibraryItem { .. } => Is::LibraryItem { granted: of("granted") },
        Is::Agent { .. } => Is::Agent { started, taken_over, muted: of("muted"), other_account, atlas: of("atlas") },
        Is::NewAgent { .. } => Is::NewAgent { beside: of("beside"), started, other_account },
        Is::Reload { .. } => Is::Reload { several: of("several"), other_account },
        Is::Restart { .. } => Is::Restart { several: of("several"), other_account },
        Is::JobText { .. } => Is::JobText { beyond_author: of("beyond_author") },
        Is::App { .. } => Is::App { listed: of("listed") },
        Is::Setting { .. } => Is::Setting { guarded, window: of("window") },
        Is::HarnessSetting { .. } => Is::HarnessSetting { guarded, weakens: of("weakens") },
        Is::Extent { .. } => Is::Extent { wide: of("wide") },
    };
    Target { harmless: of("harmless"), ..Target::new(is(at), it) }
}
/// `refuse`, `ask` or `allow`, as the files have it.
fn answer(room: &mut Room, who: Who, command: &Command, about: Target) -> &'static str {
    match room.sends(who, command, about) {
        End::Refused(_) => "refuse",
        End::Done => "allow",
        End::Asked => {
            room.says_no();
            "ask"
        }
    }
}

/// Somebody with these rights, and nothing in the way of them: `opens_tabs` is whether the user started them.
struct Somebody {
    role: AgentRole,
    to: Bounds,
    opens_tabs: bool,
}
impl Somebody {
    /// They work in this project, and all that is set there is what they have.
    fn begins(&self, room: &mut Room, n: u64) {
        let origin = |by| Origin::new(by, Some(project(n)), self.to.confinement, self.to.shell);
        room.desk.does(|cx| {
            let by = if self.opens_tabs || self.role == AgentRole::Atlas {
                StartedBy::User { role: self.role }
            } else {
                // Somebody who has everything started them.
                let atlas = StartedBy::User { role: AgentRole::Atlas };
                begins(cx, agent(n + 10_000), Origin::new(atlas, Some(project(10_000)), Confinement::None, true)).unwrap();
                StartedBy::Agent { agent: agent(n + 10_000), place: Reach::OwnSession, beside: true, for_job: self.role == AgentRole::Job, asked: None }
            };
            begins(cx, agent(n), origin(by)).unwrap();
        });
    }
}
/// A core where each of these is what is set in the project of its number, and all is open where nobody works but who started them.
fn with(settings: impl Iterator<Item = (u64, Bounds)>) -> Room {
    let all = settings.map(|(n, to)| chosen(Some(project(n)), &to)).chain([chosen(None, &Bounds::none()), chosen(Some(project(10_000)), &Bounds::none())]);
    Room::new(&all.collect::<Vec<_>>())
}

// ---- what an agent gets that another one starts
const CAPS: &str = include_str!("../../../../../schema/smt/caps.json");

/// What this value of a limit is as rights, where all else is open.
fn only(limit: &str, value: &Value) -> Bounds {
    let mut to = Bounds::none();
    match limit {
        "level" => to.level = is(value),
        "control" => to.control = is(value),
        "reach" => to.reach = is(value),
        "capability" => drop(to.capabilities.insert(Capability::Files, is(value)).unwrap()),
        "act" => drop(to.acts.insert(Act::Delete, is(value)).unwrap()),
        "confinement" => to.confinement = is(value),
        "shell" => to.shell = is(value),
        _ => {}
    }
    to
}
struct Start {
    parent: Somebody,
    there: Bounds,
    asked: Option<Bounds>,
    place: Reach,
    beside: bool,
    for_job: bool,
}
/// So few in one core: every change there works out anew what follows for everybody.
const IN_ONE_CORE: usize = 5;
/// Starts them, and says how much each has: the word that the file has for whoever hears just that. `None`: it may not be started.
fn have(commands: &BTreeMap<CommandName, Command>, limit: &Value, starts: Vec<Start>) -> Vec<Value> {
    let mut found = vec![];
    for some in starts.chunks(IN_ONE_CORE) {
        let mut room = with((1..).zip(some).flat_map(|(n, start)| [(2 * n, start.parent.to.clone()), (2 * n + 1, start.there.clone())]));
        room.near((1..).zip(some).map(|(n, start)| (2 * n, 2 * n + 1, start.place)));
        for (n, start) in (1..).zip(some) {
            let (parent, child) = (2 * n, 2 * n + 1);
            start.parent.begins(&mut room, parent);
            let by = StartedBy::Agent { agent: agent(parent), place: start.place, beside: start.beside, for_job: start.for_job, asked: start.asked.clone().map(Box::new) };
            let mut began = false;
            room.desk.does(|cx| began = begins(cx, agent(child), Origin::new(by, Some(project(child)), start.there.confinement, start.there.shell)).is_ok());
            if !began {
                found.push(Value::Null);
                continue;
            }
            let role = rights_of(room.desk.model(), &agent(child)).expect("it began").role;
            let who = room.agent(child, role);
            let hears = |ask: &Value| {
                let command = is::<CommandName>(&ask[0]);
                answer(&mut room, who, &commands[&command], target(command, &ask[1], &ask[2]))
            };
            let hears = json!(all(&limit["asks"]).iter().map(hears).collect::<Vec<_>>());
            found.push(all(&limit["shows"]).iter().find(|it| it[1] == hears).unwrap_or_else(|| panic!("nobody hears {hears}: {limit}"))[0].clone());
        }
    }
    found
}
/// `ordinary`: what an ordinary run looks at, or all the rest. Of the values for how far they get, which are three quarters of all,
/// that is one in seven (a step that shares nothing with their number on any side of a case), and those that `scope.mjs` reads.
fn each_limit(ordinary: bool) -> usize {
    let (caps, commands) = (file(CAPS), commands::one_of_each());
    let mut looked = 0;
    for (name, limit) in caps["limits"].as_object().expect("by their names") {
        let is_looked_at = |(n, case): &(usize, &Value)| (name != "reach" || n % 7 == 0 || case["there"] == "paired_machines" && case["asked"].is_null()) == ordinary;
        let cases: Vec<_> = all(&caps[name]).iter().enumerate().filter(is_looked_at).map(|(_, case)| case).collect();
        let open = |role| Somebody { role, to: Bounds::none(), opens_tabs: true };
        let start = |case: &Value| match &**name {
            "role" => Start { parent: open(is(&case["parent"])), there: Bounds::none(), asked: None, place: Reach::OwnSession, beside: false, for_job: is(&case["for_job"]) },
            "opens_tabs" => {
                let parent = Somebody { opens_tabs: is(&case["parent"]), ..open(AgentRole::TabAgent) };
                Start { parent, there: Bounds::none(), asked: None, place: Reach::OwnSession, beside: is(&case["beside"]), for_job: false }
            }
            _ => Start {
                parent: Somebody { to: only(name, &case["parent"]), ..open(AgentRole::TabAgent) },
                there: only(name, &case["there"]),
                asked: Some(&case["asked"]).filter(|it| !it.is_null()).map(|it| only(name, it)),
                place: is(&case["place"]),
                beside: false,
                for_job: false,
            },
        };
        for (case, has) in cases.iter().zip(have(&commands, limit, cases.iter().map(|case| start(case)).collect())) {
            assert_eq!(has, case["child"], "{name}: {case}");
            looked += 1;
        }
    }
    looked
}
#[test]
fn what_the_proofs_read_of_each_limit_is_what_a_child_has() {
    assert_eq!(each_limit(true), 246 + 108 + 21);
}
#[test]
#[ignore = "the other values for how far they get: a minute"]
fn all_that_the_proofs_read_of_each_limit_is_what_a_child_has() {
    assert_eq!(each_limit(false), 996 - 375);
}

/// Two areas and two kinds of change stand for all of them.
fn bounds(of: &Value) -> Bounds {
    Bounds {
        level: is(&of["level"]),
        control: is(&of["control"]),
        reach: is(&of["reach"]),
        capabilities: [(Capability::Files, is(&of["one"][0])), (Capability::Git, is(&of["other"][0]))].into(),
        acts: [(Act::Delete, is(&of["one"][1])), (Act::CloseTab, is(&of["other"][1]))].into(),
        confinement: is(&of["confinement"]),
        shell: is(&of["shell"]),
    }
}
fn has(rights: Option<&AgentRights>) -> Value {
    rights.map_or(Value::Null, |rights| {
        let to = rights.all();
        let pair = |capability, act| json!([to.capability(capability), to.act(act)]);
        json!({
            "level": to.level, "control": to.control, "reach": to.reach, "confinement": to.confinement, "shell": to.shell, "role": rights.role, "opens_tabs": rights.opens_tabs,
            "one": pair(Capability::Files, Act::Delete), "other": pair(Capability::Git, Act::CloseTab),
        })
    })
}
#[test]
fn what_the_proofs_read_of_mixed_limits_is_what_a_child_has() {
    let caps = file(CAPS);
    for case in all(&caps["examples"]) {
        let (there, parent) = (bounds(&case["there"]), Somebody { role: is(&case["parent"]["role"]), to: bounds(&case["parent"]), opens_tabs: is(&case["parent"]["opens_tabs"]) });
        // (the child is in the third project, for which nothing is chosen, and whoever the visitor starts is in the second)
        let within = bounds(&case["within"]);
        let mut room = Room::new(&[chosen(None, &there), chosen(Some(project(1)), &parent.to), chosen(Some(project(2)), &within), chosen(Some(project(10_000)), &Bounds::none())]);
        room.near([(1, 3, is(&case["place"]))]);
        parent.begins(&mut room, 1);
        let at_home = rights_of(room.desk.model(), &agent(1)).expect("the user started it").clone();
        assert_eq!(has(Some(&at_home)), case["parent"]);
        let asked = Some(&case["asked"]).filter(|it| !it.is_null()).map(|it| Box::new(bounds(it)));
        let by = |agent| StartedBy::Agent { agent, place: is(&case["place"]), beside: is(&case["beside"]), for_job: is(&case["for_job"]), asked: asked.clone() };
        room.desk.does(|cx| {
            begins(cx, visitor(), Origin::new(StartedBy::Elsewhere(AtHome::default()), None, Confinement::None, true)).unwrap();
            visits(cx, &visitor(), at_home);
        });
        assert_eq!(has(rights_of(room.desk.model(), &visitor())), case["visitor"], "{case}");
        for (n, by, at, to, right) in [(2, by(agent(1)), 3, &there, &case["child"]), (4, by(visitor()), 2, &within, &case["visitors"])] {
            let mut began = false;
            room.desk.does(|cx| began = begins(cx, agent(n), Origin::new(by, Some(project(at)), to.confinement, to.shell)).is_ok());
            let rights = rights_of(room.desk.model(), &agent(n));
            assert_eq!((began, &has(rights)), (!right.is_null(), right), "{case}");
        }
    }
}

// ---- the table of authority
const AUTHORITY: &str = include_str!("../../../../../schema/smt/authority.json");

/// `ordinary`: every fourth example, or the others. How many ended each way.
fn of_the_table(ordinary: bool) -> BTreeMap<&'static str, usize> {
    let (authority, commands) = (file(AUTHORITY), commands::one_of_each());
    let examples: Vec<_> = all(&authority["examples"]).iter().enumerate().filter(|(n, _)| (n % 4 == 0) == ordinary).map(|(_, it)| it).collect();
    let (mut looked, mut left_out) = (BTreeMap::new(), 0);
    for some in examples.chunks(IN_ONE_CORE) {
        // In these files one word counts for every area, and one for every kind of change but the second of two that one command is.
        let somebody = |[_, words, there, _]: [&Value; 4]| {
            let of = |name: &str| all(there).iter().any(|it| it == name);
            let to = Bounds {
                level: is(&words[1]),
                control: is(&words[2]),
                reach: is(&words[3]),
                capabilities: Capability::ALL.iter().map(|it| (*it, is(&words[4]))).collect(),
                acts: Act::ALL.iter().map(|it| (*it, is(&words[if *it == Act::CurateNotes { 8 } else { 5 }]))).collect(),
                confinement: is(&words[6]),
                shell: of("shell"),
            };
            Somebody { role: is(&words[0]), to, opens_tabs: of("opens_tabs") }
        };
        let parts = |example: &'_ Value| [0, 1, 2, 3].map(|n| example[n].clone());
        let all_of: Vec<_> = some.iter().map(|example| parts(example)).collect();
        let who: Vec<_> = all_of.iter().map(|it| somebody(it.each_ref())).collect();
        let mut room = with((1..).zip(&who).map(|(n, it)| (n, it.to.clone())));
        for ((n, somebody), [command, words, there, right]) in (1..).zip(&who).zip(&all_of) {
            // (Atlas always is one that the user started)
            if somebody.role == AgentRole::Atlas && !somebody.opens_tabs && all(there).iter().any(|it| it == "beside") {
                left_out += 1;
                continue;
            }
            somebody.begins(&mut room, n);
            let sender = room.agent(n, somebody.role);
            let command = is::<CommandName>(command);
            let answer = answer(&mut room, sender, &commands[&command], target(command, &words[7], there));
            assert_eq!(answer, right, "{command} {words} {there}");
            *looked.entry(answer).or_insert(0) += 1;
        }
    }
    assert!(left_out < 10, "{left_out}");
    looked
}
#[test]
fn what_the_proofs_read_of_the_table_is_what_happens() {
    let looked = of_the_table(true);
    assert!(looked.len() == 3 && looked.values().all(|times| *times > 15), "{looked:?}");
}
#[test]
#[ignore = "the other 627: half a minute"]
fn all_that_the_proofs_read_of_the_table_is_what_happens() {
    assert!(of_the_table(false).values().sum::<usize>() > 617);
}
#[test]
fn what_the_proofs_read_of_the_user_is_what_happens() {
    let (authority, commands) = (file(AUTHORITY), commands::one_of_each());
    let mut room = Room::with_users(&[]);
    let mut looked = BTreeMap::new();
    for example in all(&authority["users"]) {
        let (command, place) = (is::<CommandName>(&example[0]), example[1].as_str().expect("a word"));
        let who = USERS[["here", "browser", "elsewhere"].iter().position(|it| *it == place).expect("one of them")];
        let answer = answer(&mut room, who, &commands[&command], target(command, &example[2], &example[3]));
        assert_eq!(answer, example[4], "{example}");
        *looked.entry((place, answer)).or_insert(0) += 1;
    }
    assert_eq!(
        looked.keys().copied().collect::<Vec<_>>(),
        [("browser", "allow"), ("browser", "ask"), ("browser", "refuse"), ("elsewhere", "allow"), ("elsewhere", "refuse"), ("here", "allow"), ("here", "refuse")]
    );
}

// ---- the presets, and v1's level and dials
#[test]
fn what_the_proofs_read_of_presets_and_dials_is_what_holds() {
    let dial = file(include_str!("../../../../../schema/smt/safety_dial.json"));
    let set = |preset: &Value, role: Option<AgentRole>| PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: is(preset), role }), place: Place::Default(Yes) };
    let presets = dial["presets"].as_object().expect("by their names");
    assert_eq!((presets.len(), all(&dial["chosen"]).len(), all(&dial["examples"]).len()), (3, 36, 81));
    let mut room = Room::new(&[]);
    for (level, preset) in presets {
        room.sets(set(&json!(level), None));
        let now = json!(room.desk.model().policy.everywhere());
        assert_eq!((&now["level"], &now["roles"], &now["scripts"]), (&json!(level), &preset["roles"], &preset["scripts"]));
    }
    for case in all(&dial["chosen"]) {
        let chosen = &case["chosen"];
        room.sets(set(&case["before"], None));
        room.sets(set(&chosen["preset"], Some(&chosen["role"]).filter(|it| !it.is_null()).map(is)));
        let now = room.desk.model().policy.everywhere();
        assert_eq!(json!(AgentRole::ALL.iter().map(|role| (*role, now.name(*role))).collect::<BTreeMap<_, _>>()), case["roles"], "{case}");
        assert_eq!((json!(now.level), json!(now.scripts)), (case["level"].clone(), presets[case["scripts"].as_str().expect("a level")]["scripts"].clone()), "{case}");
    }
    let mut imported = 0;
    for case in all(&dial["examples"]) {
        let confirm = Asks::ALL
            .iter()
            .map(|who| Class::ALL.iter().map(|class| is::<Mode>(&case["confirm"][json!(who).as_str().unwrap()][json!(class).as_str().unwrap()])).collect::<Vec<_>>().try_into().unwrap());
        let settings = Settings {
            level: is::<Level>(&case["level"]),
            mods: is(&case["mods"]),
            atlas_memory: is(&case["memory"]),
            atlas_skills: is(&case["skills"]),
            confirm: confirm.collect::<Vec<_>>().try_into().unwrap(),
        };
        // From v1's own file, as a user has it. Its dials decided the level, so most of these no file can say.
        let file = saved(&settings);
        if Settings::read(&file) != settings {
            assert_ne!(settings.level, settings.mods.min(settings.atlas_memory).min(settings.atlas_skills), "{file}");
            continue;
        }
        imported += 1;
        let room = Room::new(&import(&file));
        let now = room.desk.model().policy.everywhere();
        let acts = |role: AgentRole| json!(now.roles[&role].acts);
        let found = [json!(now.level), acts(AgentRole::Atlas), acts(AgentRole::TabAgent), json!(now.scripts.acts)];
        assert_eq!(found, ["now", "atlas", "tab_agent", "script"].map(|of| case[of].clone()), "{case}");
    }
    assert_eq!(imported, 27);
}
