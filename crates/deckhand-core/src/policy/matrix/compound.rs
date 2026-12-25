//! What is two things in one: a command that names another machine's things, which this side's gate lets through before that
//! machine asks its own; what v1 did in one command and is two now; and a plan that starts several agents. (What is done as a part
//! of something else is judged by `since_v1`.)

use deckhand_protocol::{
    authority::{
        Is,
        v1::{Class, Mode, Settings, Who as Asks},
    },
    error::ErrorCode,
    id::{MachineId, machine_of},
    policy::{Capability, Decision, Level, PolicyCapability, PolicyChange, Reach},
    which::{Place, Yes},
};
use serde_json::Value;

use super::{
    since_v1::{Case, ENDS, Right, everybody, presets},
    v1::{Who1, all_facts, v1},
    *,
};

/// The same about things of another machine, if it names any.
fn far(command: &Command) -> Option<Command> {
    fn moved(value: &mut Value) {
        match value {
            Value::String(it) => {
                if it.rsplit_once('_').is_some_and(|(kind, n)| n == "1" && kind.len() < 9) {
                    it.push_str("@0707070707070707");
                }
            }
            Value::Array(all) => all.iter_mut().for_each(moved),
            Value::Object(all) => all.values_mut().for_each(moved),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(command).unwrap();
    moved(&mut value);
    let far = serde_json::from_value::<Command>(value).ok()?;
    (machine_of(&mut far.clone()) == Ok(Some(MachineId([7; 8])))).then_some(far)
}

/// Whoever has something passed on could have had it done there in v1, too, and the user says yes to it here. What this machine
/// doesn't know of it, it takes for what takes the most.
#[test]
fn what_is_passed_on_passes_this_sides_rules_first() {
    let v1 = v1();
    // (some are about what is shown here, and done here)
    let far: Vec<_> = commands::one_of_each().values().filter(|command| !tables::stays_here(command.name())).filter_map(far).collect();
    let mut counts = Counts::default();
    for settings in &presets() {
        let (mut room, senders) = everybody(settings);
        for (command, ((who, _), sender)) in far.iter().flat_map(|command| ENDS.iter().zip(senders).map(move |sender| (command, sender))) {
            let name = command.name();
            let right = |who| {
                let of = |is| Case { settings, command: name, about: Target::new(Reach::PairedMachines, is), who }.right(&v1, who);
                let each = all_facts(name).into_iter().map(|is| if let Right::Just(it) = of(is) { it } else { panic!("a preset") });
                each.min().expect("it is about something")
            };
            room.desk.asks(&mut room.all[sender], command.clone());
            let end = match &room.desk.hears(&mut room.all[sender])[..] {
                [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Refused(it) }), .. })] => passed_on(&it.refusal),
                [CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(_), .. })] => End::Asked,
                other => panic!("{name}: {other:?}"),
            };
            counts.add(who, &end);
            let now = match end {
                End::Refused(_) => Decision::Deny,
                End::Asked => Decision::Ask,
                End::Done => Decision::Allow,
            };
            assert_eq!(now, right(*who), "{name} from {who:?}, {:?}: {end:?}", settings.level);
            if end == End::Asked {
                let (ask, tokens) = room.question();
                let by: Vec<_> = USERS.into_iter().filter(|user| right(ENDS[*user].0) == Decision::Allow).collect();
                assert_eq!(tokens.keys().copied().collect::<Vec<_>>(), by, "{name}: who can say yes");
                let heard = room.says_yes(by[0], ask, tokens[&by[0]].clone(), sender);
                assert!(matches!(&heard, Some(End::Refused(it)) if passed_on(it) == End::Done), "{name}, after a yes: {heard:?}");
            }
        }
    }
    counts.say(&format!("passed on, {} commands", far.len()));
    let there: BTreeSet<_> = counts.0.keys().map(|(_, how)| &**how).collect();
    assert_eq!(there, ["asked", "done", "not_found", "not_permitted", "out_of_reach", "taken_over", "unattended", "user_only"].into());
}
/// (No machine is paired with this one yet: that it isn't is what `machines` says to all that the gate has let through.)
fn passed_on(refusal: &Refusal) -> End {
    if refusal.code() == ErrorCode::NotAccepting { End::Done } else { End::Refused(refusal.clone()) }
}

/// v1 saved a template and wrote it into every project that follows it in one go, by the stricter of two permissions. Now these are
/// two commands, and whoever wants both is asked if v1 had asked. To look at what would be written asks nobody.
#[test]
fn a_template_that_is_saved_and_written_out_takes_both_permissions() {
    let commands = commands::one_of_each();
    let [save, sync] = [CommandName::LibraryTemplateSave, CommandName::LibraryTemplateSync].map(|name| &commands[&name]);
    let mut counts = Counts::default();
    for level in Level::ALL {
        for (one, other) in Mode::ALL.iter().flat_map(|one| Mode::ALL.iter().map(move |other| (*one, *other))) {
            let mut settings = Settings::level(*level);
            let of_atlas = &mut settings.confirm[Asks::Control as usize];
            (of_atlas[Class::LibraryWrite as usize], of_atlas[Class::FsWrite as usize]) = (one, other);
            let (mut room, all) = everybody(&settings);
            let atlas = all[3];
            assert_eq!(ENDS[3].0, Who1::Atlas);
            let mut asked = 0;
            for (command, is) in [(save, Is::LibraryItem { granted: false }), (sync, Is::Extent { wide: true })] {
                let end = room.sends(atlas, command, Target::new(Reach::OwnSession, is));
                counts.add(&"Atlas", &end);
                match end {
                    End::Asked => {
                        asked += 1;
                        room.is_answered(atlas, command, &[WINDOW]);
                    }
                    End::Done => {}
                    End::Refused(it) => panic!("{it:?}"),
                }
            }
            assert_eq!(asked, usize::from(one == Mode::Ask) + usize::from(other == Mode::Ask), "{level:?}, {one:?} and {other:?}");
            let looks = Target { harmless: true, ..Target::new(Reach::OwnSession, Is::Extent { wide: false }) };
            assert_eq!(room.sends(atlas, sync, looks), End::Done, "{level:?}");
        }
    }
    counts.say("a template");
}

/// The plan of a workflow is no command: whoever carries it out starts its agents one by one. So each start is asked about by
/// itself, and a yes is for that one.
#[test]
fn each_start_of_a_workflow_is_asked_about_by_itself() {
    let mut room = Room::new(&[]);
    room.desk.does(|cx| begins(cx, agent(1), Origin::new(StartedBy::User { role: AgentRole::TabAgent }, Some(project(1)), Confinement::None, true)).unwrap());
    let sender = room.agent(1, AgentRole::TabAgent);
    let asks = PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::Agents, decision: Decision::Ask });
    room.sets(PolicySet { change: asks, place: Place::Default(Yes) });
    let start = commands::one_of_each().remove(&CommandName::AgentStart).unwrap();
    let steps: Vec<Command> = ["look", "build", "check"]
        .map(|step| {
            let mut it = serde_json::to_value(&start).unwrap();
            it["prompt"] = step.into();
            serde_json::from_value(it).unwrap()
        })
        .into();
    let about = Target::new(Reach::OwnSession, Is::NewAgent { beside: false, started: false, other_account: false });
    PLAYS.set([(CommandName::AgentStart, about.into())].into());
    for step in &steps {
        room.desk.asks(&mut room.all[sender], step.clone());
    }
    let waits = |room: &mut Room| {
        drop(room.desk.hears(&mut room.all[WINDOW]));
        let views = room.all[WINDOW].views.views();
        let rows = views.confirmations.as_ref().into_iter().flat_map(|all| &all.0);
        rows.map(|(ask, row)| if let Asked::Confirm(it) = &row.asked { (*ask, it.token.clone().unwrap()) } else { panic!("{row:?}") }).collect::<Vec<_>>()
    };
    for left in (0..steps.len()).rev() {
        let all = waits(&mut room);
        assert_eq!((all.len(), room.ran(&start)), (left + 1, steps.len() - left - 1));
        let (ask, token) = all[left / 2].clone();
        room.desk.asks(&mut room.all[WINDOW], ConfirmAccept { ask, token });
    }
    assert_eq!((waits(&mut room).len(), room.ran(&start)), (0, steps.len()));
}
