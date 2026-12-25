//! What is two things in one: a command that names another machine's things, which this side's gate lets through before that
//! machine asks its own; what v1 did in one command and is two now; and a plan that starts several agents. (What is done as a part
//! of something else is judged by `since_v1`.)

use deckhand_protocol::{
    authority::{
        Is,
        v1::{Class, Mode, Settings, Who as Asks},
    },
    error::ErrorCode,
    id::{HasIds as _, MachineId},
    policy::{Capability, Decision, Level, PolicyCapability, PolicyChange, Reach},
    which::{Place, Yes},
};

use super::{
    since_v1::{Case, ENDS, Right, everybody, presets},
    v1::{Who1, all_facts, v1},
    *,
};

/// Whoever has something passed on could have had it done there in v1, too, and the user says yes to it here. What this machine
/// doesn't know of it, it takes for what takes the most.
#[test]
fn what_is_passed_on_passes_this_sides_rules_first() {
    let v1 = v1();
    let machines = |command: &Command| {
        let mut all = vec![];
        command.clone().each_id(&mut |machine| all.push(*machine));
        all.dedup();
        all
    };
    let (far, nothing): (Vec<_>, Vec<_>) = commands::one_of_each_elsewhere().into_values().partition(|command| machines(command) == [Some(MachineId([7; 8]))]);
    let wrong: Vec<_> = nothing.iter().filter(|command| !machines(command).is_empty()).collect();
    assert!(wrong.is_empty(), "these name something, and not of that machine: {wrong:?}");
    // (some are about what is shown here, and done here)
    let (here, far): (Vec<_>, Vec<_>) = far.into_iter().partition(|command| tables::stays_here(command.name()));
    let names = |all: &[Command]| all.iter().map(Command::name).collect::<Vec<_>>();
    println!("done here: {:?}\nname nothing of another machine: {:?}", names(&here), names(&nothing));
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
            let end = match &room.asks(sender, command)[..] {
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
                let heard = room.says_yes(by[0], ask, tokens[&by[0]].clone());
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
                        room.is_answered(command, &[WINDOW]);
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
/// itself, and a yes is for that one: it is what is done, and its own request is what ends.
#[test]
fn each_start_of_a_workflow_is_asked_about_by_itself() {
    let mut room = Room::new(&[]);
    room.desk.does(|cx| begins(cx, agent(1), Origin::new(StartedBy::User { role: AgentRole::TabAgent }, Some(project(1)), Confinement::None, true)).unwrap());
    let sender = room.agent(1, AgentRole::TabAgent);
    let asks = PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability: Capability::Agents, decision: Decision::Ask });
    room.sets(PolicySet { change: asks, place: Place::Default(Yes) });
    let any = &commands::one_of_each()[&CommandName::AgentStart];
    PLAYS.set([(any.name(), Target::new(Reach::OwnSession, Is::NewAgent { beside: false, started: false, other_account: false }).into())].into());
    let mut waits = vec![];
    for prompt in ["look", "build", "check"] {
        let mut start = serde_json::json!(any);
        start["prompt"] = prompt.into();
        let start = serde_json::from_value::<Command>(start).unwrap();
        let [CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(it), .. })] = &room.asks(sender, &start)[..] else { panic!("{prompt}") };
        waits.push((start, room.asked, it.ask));
    }
    for at in [1, 1, 0] {
        let (start, asked, ask) = waits.remove(at);
        assert_eq!(room.desk.hears(&mut room.all[WINDOW]), []);
        let rows = &room.all[WINDOW].views.views().confirmations.as_ref().unwrap().0;
        let Asked::Confirm(question) = &rows[&ask].asked else { panic!("{start:?}") };
        assert_eq!(rows.len(), waits.len() + 1);
        let token = question.token.clone().unwrap();
        room.asked = asked;
        play(&start, |it| it.ran.clear());
        assert_eq!(room.says_yes(WINDOW, ask, token), Some(End::Done));
        room.has_run(&start, &End::Done);
    }
}

/// The user agrees to what somebody proposed, and by then something would be lost with it. That is another question.
#[test]
fn approving_a_proposal_does_not_approve_a_new_loss() {
    let mut room = Room::with_users(&[]);
    let commands = commands::one_of_each();
    let save = &commands[&CommandName::LibraryTemplateSave];
    let whole = &commands[&CommandName::ProposalApprove];
    let about = Target::new(Reach::OwnSession, Is::LibraryItem { granted: false });
    let part = Play { lost: Some("The template has unsaved changes."), ..about.into() };
    assert_eq!(room.sends_as(How::AsAPart, WINDOW, whole, save, part), End::Asked);
    room.is_answered(save, &[WINDOW]);
}
