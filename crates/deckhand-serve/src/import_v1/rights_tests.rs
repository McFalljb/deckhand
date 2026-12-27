//! What becomes of each of v1's settings, for every value of each. That nobody may more than v1 let them, the comparison with v1's
//! own lists says (`deckhand-protocol`, `tests/it/v1_authority.rs`).

use std::collections::BTreeSet;

use deckhand_protocol::{
    caller::AgentRole,
    policy::{Act, Decision, Level, Policy},
};
use serde_json::json;

use super::rights::{Class, Mode, Settings, Who};

/// Every level with every dial, each with a table of confirmations that is one mode all over.
fn all() -> Vec<Settings> {
    let four = (0..81).map(|n| [27, 9, 3, 1].map(|by| Level::ALL[n / by % 3]));
    let settings =
        |[level, mods, atlas_memory, atlas_skills]: [Level; 4]| Mode::ALL.map(|mode| Settings { level, mods, atlas_memory, atlas_skills, confirm: [[mode; Class::ALL.len()]; Who::ALL.len()] });
    four.flat_map(settings).collect()
}
/// Each of the acts, of each of the three, and what is decided about it.
fn acts(settings: &Settings) -> Vec<(Who, Act, Decision)> {
    let Policy { roles, scripts, .. } = settings.policy();
    let of = [(Who::Script, &scripts.acts), (Who::Control, &roles[&AgentRole::Atlas].acts), (Who::Panel, &roles[&AgentRole::TabAgent].acts)];
    of.into_iter().flat_map(|(who, acts)| acts.iter().map(move |(act, decision)| (who, *act, *decision))).collect()
}
fn looser(level: Level) -> Option<Level> {
    Level::ALL.iter().copied().find(|it| *it > level)
}

/// One step at a time, wherever one begins: so it holds for any two.
#[test]
fn a_stricter_dial_or_confirmation_never_allows_more() {
    stricter_never_allows_more(5);
}
#[test]
#[ignore = "the same for long: with each of the settings"]
fn a_stricter_dial_or_confirmation_never_allows_more_at_length() {
    stricter_never_allows_more(1);
}
fn stricter_never_allows_more(one_in: usize) {
    let mut more = 0;
    for stricter in all().into_iter().step_by(one_in) {
        let dials: [fn(&mut Settings) -> &mut Level; 4] = [|it| &mut it.level, |it| &mut it.mods, |it| &mut it.atlas_memory, |it| &mut it.atlas_skills];
        let mut next: Vec<Settings> = vec![];
        for dial in dials {
            let mut it = stricter.clone();
            if let Some(level) = looser(*dial(&mut it)) {
                *dial(&mut it) = level;
                next.push(it);
            }
        }
        for (who, class) in (0..Who::ALL.len()).flat_map(|who| (0..Class::ALL.len()).map(move |class| (who, class))) {
            next.extend([Mode::Auto, Mode::Trusted].map(|mode| {
                let mut it = stricter.clone();
                it.confirm[who][class] = if it.confirm[who][class] == Mode::Ask { mode } else { it.confirm[who][class] };
                it
            }));
        }
        for looser in next {
            let (one, other) = (stricter.policy(), looser.policy());
            assert_eq!(one.both(&other), one, "{stricter:?}\n{looser:?}");
            more += usize::from(one != other);
        }
    }
    assert!(more * one_in > 1000, "{more}");
}

/// Each confirmation decides about what it is called by, for whom it was set, and about nothing else.
#[test]
fn a_confirmation_decides_only_about_its_own() {
    decides_only_about_its_own(5);
}
#[test]
#[ignore = "the same for long: with each of the settings"]
fn a_confirmation_decides_only_about_its_own_at_length() {
    decides_only_about_its_own(1);
}
fn decides_only_about_its_own(one_in: usize) {
    let mut seen = BTreeSet::new();
    for before in all().into_iter().step_by(one_in) {
        for (who, class) in Who::ALL.iter().flat_map(|who| Class::ALL.iter().map(move |class| (*who, *class))) {
            for mode in Mode::ALL {
                let mut after = before.clone();
                after.confirm[who as usize][class as usize] = mode;
                assert_eq!(after.policy().level, before.policy().level);
                for ((of, act, now), (.., then)) in acts(&after).into_iter().zip(acts(&before)) {
                    let its = match act {
                        Act::CloseTab => class == Class::TabClose,
                        Act::RestartAgent => class == Class::SessionRestart,
                        Act::ChangeSettings => class == Class::SettingsWrite,
                        Act::Quit => class == Class::AppQuit,
                        Act::Delete => class == Class::Delete,
                        Act::WriteFiles => class == Class::FsWrite && who != Who::Script,
                        Act::OpenLink => class == Class::OpenLink,
                        Act::WriteLibrary => class == Class::LibraryWrite,
                        Act::CurateNotes => class == Class::LibraryWrite && who == Who::Control,
                        Act::WriteNote | Act::WriteSkill | Act::Customise | Act::MessageAgent => false,
                    };
                    assert_eq!(now, if its && of == who { if mode == Mode::Ask { Decision::Ask } else { Decision::Allow } } else { then }, "{of:?} {act:?}: {who:?} {class:?} {mode:?}");
                    seen.extend((now != then).then_some(act));
                }
            }
        }
    }
    assert_eq!(seen.len(), 9);
}

#[test]
fn one_dial_on_strict_is_strict() {
    for it in all() {
        let is_strict = [it.level, it.mods, it.atlas_memory, it.atlas_skills].contains(&Level::Strict);
        assert_eq!(it.policy().level == Level::Strict, is_strict, "{it:?}");
    }
}

/// Each dial decides about its own, by hand from v1's code: notes (`memory_tree.odin`), skills (`command_table.odin`, `skill_write`) and
/// what every agent is told (`customization_gate_or_queue`). One on Strict puts the level there, and with it all that is confirmed.
#[test]
fn no_dial_decides_for_another() {
    use Decision::{Allow, Ask, Deny};
    for (mods, memory, skills, note, skill, customise) in [
        ("strict", "balanced", "free", Allow, Allow, Allow),
        ("strict", "free", "balanced", Allow, Allow, Ask),
        ("balanced", "strict", "free", Deny, Allow, Allow),
        ("free", "strict", "balanced", Deny, Allow, Ask),
        ("balanced", "free", "strict", Allow, Deny, Ask),
        ("free", "balanced", "strict", Allow, Deny, Ask),
    ] {
        let settings = Settings::read(&json!({ "permission_level": "free", "dial_mods": mods, "dial_atlas_memory": memory, "dial_atlas_skills": skills }));
        assert_eq!(settings.policy().level, Level::Strict);
        for (who, act, is) in acts(&settings) {
            let expected = match (act, who) {
                (Act::WriteNote, _) | (Act::CurateNotes, Who::Script | Who::Panel) => note,
                (Act::WriteSkill, _) => skill,
                (Act::Customise, _) => customise,
                (Act::WriteFiles, Who::Script) | (Act::MessageAgent, Who::Script | Who::Control) => Allow,
                _ => Ask,
            };
            assert_eq!(is, expected, "{who:?} {act:?}: {mods} {memory} {skills}");
        }
    }
}
