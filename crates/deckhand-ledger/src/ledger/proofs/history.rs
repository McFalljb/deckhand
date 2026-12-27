use deckhand_protocol::{
    command::desk::PolicySet,
    policy::{Act, Capability, Decision, Policy as Rules, PolicyAct, PolicyCapability, PolicyFollow, PolicyPreset},
    which::{Place as Where, Yes},
};

use super::*;
use crate::{
    engine::testing::{a_machine, for_script},
    ledger::Stands,
    policy::{Policy, testing::all_set},
};

fn sets(desk: &mut Desk, who: &mut Someone, place: &Where, change: PolicyChange) -> Result<(), ErrorCode> {
    desk.asks(who, PolicySet { change, place: place.clone() });
    answered(desk, who).expect("it is answered").map(drop)
}
fn preset(preset: Level) -> PolicyChange {
    PolicyChange::Preset(PolicyPreset { preset, role: None })
}
fn deletes(decision: Decision) -> PolicyChange {
    PolicyChange::Act(PolicyAct { role: AgentRole::TabAgent, act: Act::Delete, decision })
}
/// What holds there, and whether that is chosen for there alone.
fn holds(desk: &Desk, place: &Where) -> (Rules, bool) {
    let project = if let Where::Project(project) = place { Some(*project) } else { None };
    let set = all_set(desk.model());
    (set.within(project.as_ref()).clone(), set.projects.iter().any(|own| Some(own.project) == project))
}

/// Each choice is one row, in the unit in which it is chosen, and says what was chosen. Its undo is `policy`'s own command.
#[test]
fn what_the_user_chose_for_agents_goes_back() {
    for place in [Where::Default(Yes), Where::Project(ProjectId::here(7))] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let files = PolicyChange::Capability(PolicyCapability { role: AgentRole::Job, capability: Capability::Files, decision: Decision::Deny });
        let mut before = vec![];
        for change in [preset(Level::Strict), deletes(Decision::Deny), files, PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession })] {
            before.push(holds(&desk, &place));
            sets(&mut desk, &mut user, &place, change).unwrap();
            assert_eq!(changes(&desk).len(), before.len(), "one each, in the same turn");
        }
        let second = changes(&desk)[1].0;
        let row = row(&mut desk, &mut user, second);
        assert_eq!((row.kind, row.summary.unwrap().as_str()), (LedgerKind::Settings, "delete for tab agent: deny."));
        for (id, _) in changes(&desk).into_iter().rev() {
            assert_eq!(undoes(&mut desk, &mut user, one(id)).unwrap().undone, [id]);
            assert_eq!(holds(&desk, &place), before.pop().unwrap(), "{place:?}");
        }
        // The undo of an undo has it again.
        let now = holds(&desk, &place);
        let undo = last(&desk);
        undoes(&mut desk, &mut user, one(undo)).unwrap();
        assert_ne!(holds(&desk, &place), now);
    }
}
/// Several choices were written over by one. No single command brings them back, and several, one after the other, could leave something open
/// in between that was closed. So the row says what there was, and there is no undo.
#[test]
fn what_no_single_choice_brings_back_is_told_and_stays() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let place = Where::Default(Yes);
    sets(&mut desk, &mut user, &place, deletes(Decision::Deny)).unwrap();
    sets(&mut desk, &mut user, &place, PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession })).unwrap();
    sets(&mut desk, &mut user, &place, preset(Level::Free)).unwrap();
    let (id, now) = (last(&desk), holds(&desk, &place));
    let row = row(&mut desk, &mut user, id);
    let summary = row.summary.unwrap();
    assert!(!row.undoable && summary.as_str().contains("delete for tab agent: deny") && summary.as_str().contains("No single choice"), "{summary}");
    assert_eq!((undoes(&mut desk, &mut user, one(id)).unwrap_err(), holds(&desk, &place)), (ErrorCode::Gone, now));
}
/// Nothing is written down of a choice that changed nothing, nor of one that was refused. And nobody but the user takes one back.
#[test]
fn only_what_was_chosen_is_in_the_ledger_and_only_the_user_undoes_it() {
    let mut desk = Desk::new();
    let (mut user, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    let place = Where::Default(Yes);
    let at_first = changes(&desk).len();
    sets(&mut desk, &mut user, &place, preset(Level::Strict)).unwrap();
    sets(&mut desk, &mut user, &place, preset(Level::Strict)).unwrap();
    assert!(sets(&mut desk, &mut user, &place, PolicyChange::Follow(PolicyFollow {})).is_err());
    assert_eq!(sets(&mut desk, &mut agent, &place, preset(Level::Free)), Err(ErrorCode::UserOnly));
    assert_eq!(changes(&desk).len(), at_first + 1);
    let id = last(&desk);
    desk.asks(&mut agent, LedgerUndo { what: one(id) });
    assert!(matches!(answered(&mut desk, &mut agent), Some(Err(_))));
    assert_eq!((desk.model()[Policy].everywhere().level, changes(&desk).pop().unwrap().1.stands), (Level::Strict, Stands::Done));
}
/// What the user chose, and what that was before, only this machine's own window is told, as in the settings. Everybody else hears that they
/// chose something, and where.
#[test]
fn only_the_users_own_window_is_told_what_they_chose() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let place = Where::Default(Yes);
    for change in [deletes(Decision::Deny), PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession }), preset(Level::Free)] {
        sets(&mut desk, &mut user, &place, change).unwrap();
    }
    let told = list(&mut desk, &mut user);
    let words: Vec<_> = told.changes.iter().map(|row| row.summary.as_ref().expect("the user is told").as_str().to_string()).collect();
    assert!(words.len() == 3 && words[0].contains("delete for tab agent: deny") && words[2].contains("delete for tab agent: deny"), "{words:?}");
    let others = [desk.browser(), desk.pairs(a_machine()).unwrap(), desk.program(for_script()), desk.agent(1, Level::Free)];
    for mut other in others {
        let who = desk.caller(&other).unwrap();
        let heard = list(&mut desk, &mut other);
        let of_these: Vec<_> = heard.changes.iter().filter(|row| told.changes.iter().any(|its| its.change == row.change)).collect();
        assert!(of_these.len() == 3 && of_these.iter().all(|row| row.summary.is_none() && row.why.is_none() && row.before.is_none()), "{who:?}: {of_these:?}");
        let all = serde_json::to_string(&heard).unwrap();
        assert!(!["deny", "own session", "preset"].iter().any(|word| all.contains(word)), "{who:?}: {all}");
    }
}
