//! What v1 let each caller do, against what the table says now. Each difference is named in `v1`, with its reason, so none
//! comes about by itself.

use std::collections::{BTreeMap, BTreeSet};

use crate::v1::{
    When,
    Who1::*,
    rights::{Class, Mode, Settings, Who},
    *,
};
use deckhand_protocol::{
    agent::Confinement,
    authority::{Asker, Is, Plugins, Target, Verdict, decide, row},
    caller::AgentRole,
    command::CommandName,
    plugin::PluginCapability,
    policy::{Act, AgentRights, Decision, Level, Policies, Policy, Reach},
};
use serde_json::json;

fn rights(policy: &Policy, role: AgentRole) -> AgentRights {
    Policies::new(policy.clone()).rights(None, role, Confinement::None, true).unwrap()
}

fn asks(who: Who1, policy: &Policy, agents: &[AgentRights; 3], command: CommandName, target: &Target) -> Verdict {
    let agent = |role: AgentRole| decide(Asker::Agent(&agents[role as usize]), command, target);
    match who {
        Here => decide(Asker::UserHere, command, target),
        Browser => decide(Asker::UserInBrowser, command, target),
        Elsewhere => decide(Asker::UserElsewhere, command, target),
        Atlas | AtlasAway => agent(AgentRole::Atlas),
        Job => agent(AgentRole::Job),
        Tab => agent(AgentRole::TabAgent),
        Script => decide(Asker::Script(policy), command, target),
        Content => decide(Asker::Content, command, target),
        Plugin => decide(Asker::Plugin(PluginCapability::ALL), command, target),
    }
}

fn now(verdict: &Verdict) -> Decision {
    match verdict {
        Verdict::Allow | Verdict::Granted => Decision::Allow,
        Verdict::Ask => Decision::Ask,
        Verdict::Refuse(_) => Decision::Deny,
    }
}

#[test]
fn every_difference_from_v1_is_named() {
    let v1 = v1();
    assert!(v1.may.len() > 450 && v1.class.len() > 60 && v1.of.len() > 330, "{} {} {}", v1.may.len(), v1.class.len(), v1.of.len());
    assert!(NAMED.iter().all(|(.., why)| why.len() > 7));
    let plan = read("../../docs/plans/rust-core-rewrite.md");
    let without: Vec<_> = NAMED.iter().filter(|(word, .., why)| word.starts_with("less") && *why != TO_BE_DECIDED && !why.split(" + ").all(|why| plan.contains(why))).collect();
    assert!(without.is_empty(), "the plan doesn't say that these may less: {without:#?}");
    let named: BTreeSet<String> = NAMED
        .iter()
        .flat_map(|(word, who, place, commands, _)| {
            let place = if place.is_empty() { String::new() } else { format!(" {place}") };
            commands.split_whitespace().flat_map(move |command| {
                let place = place.clone();
                who.iter().map(move |who| format!("{word} {who:?} {command}{place}"))
            })
        })
        .collect();
    type Asked = (&'static str, Who1, CommandName);
    let mut found: BTreeMap<Asked, BTreeSet<(Reach, &'static str)>> = BTreeMap::new();
    let usual = Settings::level(Level::Balanced);
    let mut looked_at = BTreeSet::new();
    for settings in all_settings() {
        let policy = settings.policy();
        let agents = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(|role| rights(&policy, role));
        let less = match settings.level {
            _ if settings == usual => "less",
            Level::Strict if settings == Settings::level(Level::Strict) => "less on Strict",
            Level::Free if settings == Settings::level(Level::Free) => "less on Free",
            _ => "",
        };
        // Most settings change something for one of them. Whoever has now and had in v1 just what they have with other settings, too,
        // isn't looked at again: all that the two sides go by is in here.
        let is_new = |who: &Who1| {
            let (has, had) = match who {
                Here | Browser | Elsewhere | Content | Plugin => (String::new(), None),
                Atlas | AtlasAway => (format!("{:?}", agents[0]), Some(Who::Control)),
                Tab => (format!("{:?}", agents[1]), Some(Who::Panel)),
                Job => (format!("{:?}", agents[2]), Some(Who::Control)),
                Script => (format!("{policy:?}"), Some(Who::Script)),
            };
            let had = had.map(|who| settings.confirm[who as usize]);
            looked_at.insert(format!("{who:?} {has} {had:?} {:?} {less}", [settings.level, settings.mods, settings.atlas_memory, settings.atlas_skills]))
        };
        let everybody: Vec<Who1> = EVERYBODY.into_iter().filter(is_new).collect();
        for command in CommandName::ALL {
            let olds = v1.of.get(command).map_or(&[][..], Vec::as_slice);
            for (at, is) in Reach::ALL.iter().flat_map(|at| all_facts(*command).into_iter().map(move |is| (*at, is))) {
                for who in everybody.iter().copied() {
                    let target = target(who, *command, at, is);
                    let now = now(&asks(who, &policy, &agents, *command, &target));
                    let (mut most, mut least) = (Decision::Deny, Decision::Allow);
                    for old in olds {
                        let then = before(&v1, old, who, &target, &settings);
                        (most, least) = (most.max(then), least.min(then));
                    }
                    // (each of v1's commands for it counts: it can be less than one of them and more than another, and that is
                    // two differences)
                    let words = [
                        (olds.is_empty() && now > Decision::Deny, "new"),
                        (!olds.is_empty() && now > most, "more"),
                        (!olds.is_empty() && now < most && !less.is_empty(), less),
                        (now <= most && now > least, "part"),
                    ];
                    for (_, word) in words.into_iter().filter(|(is_so, _)| *is_so) {
                        found.entry((word, who, *command)).or_default().insert((target.at, fact(&is)));
                    }
                }
            }
        }
    }
    // (what is less on Balanced is named once)
    let usually: BTreeMap<_, _> = found.iter().filter(|((word, ..), _)| *word == "less").map(|((_, who, command), at)| ((*who, *command), at.clone())).collect();
    for ((_, who, command), at) in found.iter_mut().filter(|((word, ..), _)| word.starts_with("less on")) {
        at.retain(|it| !usually.get(&(*who, *command)).is_some_and(|usually| usually.contains(it)));
    }
    found.retain(|_, at| !at.is_empty());
    let found: BTreeSet<String> = found.iter().map(|((word, who, command), at)| format!("{word} {who:?} {command}{}", place(*command, at))).collect();
    let unnamed: Vec<_> = found.difference(&named).map(String::as_str).collect();
    let gone: Vec<_> = named.difference(&found).map(String::as_str).collect();
    assert!(unnamed.is_empty() && gone.is_empty(), "not named:\n{}\nnamed, and not there:\n{}", unnamed.join("\n"), gone.join("\n"));
}

/// A refusal of v1 that depends on what the target is counts for nothing above if the row knows no such thing.
#[test]
fn a_row_knows_what_v1_refused_on() {
    let v1 = v1();
    let policy = Settings::level(Level::Free).policy();
    let agents = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(|role| rights(&policy, role));
    let (mut looked, mut blind) = (0, BTreeSet::new());
    for (command, olds) in &v1.of {
        let about = row(*command).about;
        for (old, handler) in olds.iter().flat_map(|old| v1.handlers.get(old).into_iter().flatten().map(move |handler| (old, handler))) {
            let unknown = handler.when.iter().filter_map(When::needs).any(|needs| !needs.contains(&about));
            looked += usize::from(handler.when.iter().any(|when| when.needs().is_some()));
            let may = |who: &Who1| {
                let targets = Reach::ALL.iter().flat_map(|at| all_facts(*command).into_iter().map(move |is| Target::new(*at, is)));
                targets.into_iter().any(|target| now(&asks(*who, &policy, &agents, *command, &target)) > Decision::Deny)
            };
            if unknown && handler.who.iter().any(may) {
                blind.insert(format!("{command} {old}"));
            }
        }
    }
    assert!(looked > 20 && blind.is_empty(), "{looked}: {blind:#?}");
}

#[test]
fn a_plugin_needs_the_capability_it_needed() {
    let v1 = v1();
    let mut looked = 0;
    for (command, olds) in &v1.of {
        let needed: BTreeSet<Option<PluginCapability>> = olds.iter().filter_map(|old| v1.plugin.get(old)).copied().collect();
        let now = match row(*command).plugins {
            Plugins::Never => BTreeSet::new(),
            Plugins::Itself => [None].into(),
            Plugins::With(capability) => [Some(capability)].into(),
        };
        // (which command replaced which decides for these: nothing of v1's can do all the new one does)
        // (and §3.10 C gives each plugin a store, one without a panel included; and what it asked for itself it may take back)
        let merged = matches!(command, CommandName::ConfirmCancel | CommandName::RequestCancel | CommandName::SettingSet | CommandName::PluginStore);
        assert!(now == needed || merged || needed.len() > 1 && now.is_subset(&needed), "{command}: {needed:?} before, {now:?} now");
        looked += now.len();
    }
    assert!(looked > 120, "{looked}");
}

/// What v1 wrote is read as v1 read it. What each caller may do with it is compared with v1 for all of `all_settings`, in
/// `every_difference_from_v1_is_named`: together they say that nobody gets more than they had.
#[test]
fn a_file_of_v1s_says_what_it_said_to_v1() {
    let mut seen = 0;
    for dials in 0..27 {
        let [mods, atlas_memory, atlas_skills] = [1, 3, 9].map(|by| Level::ALL[dials / by % 3]);
        // (v1's level is always what its dials say)
        let level = mods.min(atlas_memory).min(atlas_skills);
        for cell in 0..Who::ALL.len() * Class::ALL.len() {
            for mode in &Mode::ALL {
                let mut settings = Settings { mods, atlas_memory, atlas_skills, ..Settings::level(level) };
                settings.confirm[cell / Class::ALL.len()][cell % Class::ALL.len()] = *mode;
                let file = saved(&settings);
                assert_eq!(Settings::read(&file), settings, "{file}");
                seen += file["confirm"].as_object().unwrap().len();
            }
        }
    }
    assert!(seen > 1000, "{seen}");
    // Files older than the level (v1's own cases, `ledger_test.odin`), and what nobody can read.
    for (file, level, dials) in [
        (json!({ "dial_mods": "free", "dial_atlas_memory": "free", "dial_atlas_skills": "free" }), Level::Free, [Level::Free; 3]),
        (json!({ "dial_mods": "free", "dial_atlas_memory": "strict", "dial_atlas_skills": "free" }), Level::Strict, [Level::Free, Level::Strict, Level::Free]),
        (json!({ "dial_mods": "free", "dial_atlas_memory": "balanced", "dial_atlas_skills": "free" }), Level::Balanced, [Level::Free, Level::Balanced, Level::Free]),
        (json!({ "permission_level": "strict" }), Level::Strict, [Level::Strict; 3]),
        (json!({}), Level::Balanced, [Level::Balanced; 3]),
        (json!({ "permission_level": "anything", "dial_mods": 7, "confirm": { "control": { "delete": "always" }, "panel": [], "ghost": {} } }), Level::Balanced, [Level::Balanced; 3]),
        (json!(null), Level::Balanced, [Level::Balanced; 3]),
    ] {
        let [mods, atlas_memory, atlas_skills] = dials;
        assert_eq!(Settings::read(&file), Settings { mods, atlas_memory, atlas_skills, ..Settings::level(level) }, "{file}");
    }
    // By hand comes last: over Free, one thing that asks.
    let by_hand = Settings::read(&json!({ "permission_level": "free", "confirm": { "control": { "delete": "ask", "tab_close": "trusted" } } }));
    let atlas = &by_hand.policy().roles[&AgentRole::Atlas];
    assert_eq!([Act::Delete, Act::CloseTab, Act::Quit, Act::WriteFiles].map(|act| atlas.acts[&act]), [Decision::Ask, Decision::Allow, Decision::Ask, Decision::Allow]);
}

/// Whoever changed nothing in v1 but its level finds the same here.
#[test]
fn the_presets_are_v1s_levels() {
    for level in Level::ALL {
        assert_eq!(Policy::preset(*level), Settings::level(*level).policy());
    }
}

/// v1 saved a template and wrote it into every project that follows it in one go, by the stricter of two permissions
/// (`setup_template_save{sync}` beside the plain one). Now these are two commands, and whoever wants both is asked as often.
#[test]
fn a_template_that_is_saved_and_written_out_takes_both_permissions() {
    let v1 = v1();
    let [save, sync] = ["setup_template_save", "setup_template_save{sync}"].map(|command| v1.class[command]);
    let mut seen = BTreeSet::new();
    for level in Level::ALL {
        for (one, other) in Mode::ALL.iter().flat_map(|one| Mode::ALL.iter().map(move |other| (*one, *other))) {
            let mut settings = Settings::level(*level);
            (settings.confirm[Who::Control as usize][save as usize], settings.confirm[Who::Control as usize][sync as usize]) = (one, other);
            let atlas = rights(&settings.policy(), AgentRole::Atlas);
            let gets = |command, is| now(&decide(Asker::Agent(&atlas), command, &Target::new(Reach::OwnSession, is)));
            let both = gets(CommandName::LibraryTemplateSave, Is::LibraryItem { granted: false }).min(gets(CommandName::LibraryTemplateSync, Is::Extent { wide: true }));
            assert_eq!(both, if one == Mode::Ask || other == Mode::Ask { Decision::Ask } else { Decision::Allow }, "{one:?} {other:?}");
            seen.insert(both);
        }
    }
    assert_eq!(seen, [Decision::Ask, Decision::Allow].into());
}

/// The rows of v1's list that say which project's chats and notes a caller may search.
#[test]
fn memory_reaches_as_far_as_it_did() {
    let policy = Policy::preset(Level::Balanced);
    let (mut linked, mut looked) = (None, 0);
    for line in read("../../tests/authority/matrix.golden").lines() {
        if let Some(rest) = line.strip_prefix("# scope: projects linked ") {
            linked = Some(rest == "true");
        }
        // (the rows before are the big table's, with other columns)
        let Some(linked) = linked else { continue };
        let words: Vec<_> = line.split_whitespace().collect();
        let Some(asked) = words[..].first().and_then(|command| command.strip_prefix("memory_search{")) else { continue };
        // The columns: who, panel (of project 1), panel2 (2), panel0 and panelx (none), Atlas.
        let at = |own: &str| match asked {
            "project_id=0}" => Reach::SameProject,
            _ if asked.contains("project_id=") && asked.contains(own) => Reach::SameProject,
            "project_id=1}" | "project_id=2}" if linked => Reach::LinkedProjects,
            // (in that test there are two projects, so linked ones are all)
            "all_projects=true}" if linked => Reach::LinkedProjects,
            _ => Reach::AllLocal,
        };
        for (column, role, own) in [(2, AgentRole::TabAgent, "=1"), (3, AgentRole::TabAgent, "=2"), (6, AgentRole::Atlas, "=1")] {
            let verdict = decide(Asker::Agent(&rights(&policy, role)), CommandName::MemorySearch, &Target::new(at(own), Is::Shared));
            assert_eq!(verdict == Verdict::Allow, words[column] == "Y", "{line}: {role:?}{own}, linked: {linked}: {verdict:?}");
            looked += 1;
        }
    }
    assert_eq!(looked, 30);
}
