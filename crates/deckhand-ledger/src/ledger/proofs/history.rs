use deckhand_protocol::{
    command::desk::PolicySet,
    policy::{Act, Capability, Decision, Policy as Rules, PolicyAct, PolicyCapability, PolicyFollow, PolicyPreset},
    which::{Place as Where, Yes},
};

use super::*;
use crate::{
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
