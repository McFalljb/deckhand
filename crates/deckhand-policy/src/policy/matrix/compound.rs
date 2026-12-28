//! What is two things in one: a command that names another machine's things, which this side's gate lets through before that
//! machine asks its own; what v1 did in one command and is two now; and a plan that starts several agents. (What is done as a part
//! of something else is judged by `since_v1`.)

use deckhand_protocol::{
    authority::Is,
    error::ErrorCode,
    id::{HasIds as _, MachineId},
    policy::{Capability, Decision, Level, PolicyCapability, PolicyChange, Reach},
    which::{Place, Yes},
};

use super::{
    since_v1::{Case, ENDS, Right, everybody, presets},
    v1::{
        Who1, all_facts,
        rights::{Class, Mode, Settings, Who as Asks},
        target, v1,
    },
    *,
};

/// What is never passed on, by hand: these name nothing that could be another machine's. A word with a `.` at its end is a family.
/// (If one gets such a field, it isn't one of these any more, and has to be asked below.)
const NAMES_NOTHING: &str = "\
    help request. ask_user workspace. folder. holder. machine. setting. setup. token. usage. agent.account. \
    project.rescan worktree.list session.show_none session.next_needing_you session.mark_all_read \
    view.focus view.layout view.panel view.panel_collapse view.sidebar view.fold view.expand_row view.sort view.filter view.left_tab \
    atlas.show atlas.start atlas.pick_model atlas.set_model atlas.set_name atlas.overview notice.clear standing_approval.revoke \
    update.check update.skip update.later update.download update.set_check web.set_access web.set_listen web.pair web.devices \
    agent.reload_later agent.extension agent.capabilities agent.rule.list agent.rule.set agent.profile.list \
    panel.set panel.remove action_item.set action_item.withdraw action_item.list comment.keep comment.take \
    file.list file.find file.search file.create file.create_folder file.move file.copy file.trash file.reveal_outside file.copy_path \
    file_tree.expand file_tree.collapse_all file_tree.set_root file_tree.filter file_tree.hide_ignored file_tree.page doc.recover dock.list \
    memory.export memory.rebuild memory.set_enabled memory.set_retention skill.lint \
    library.instructions library.instructions_set library.instructions_adopt library.adoptions ledger.check ledger.record \
    proposal.list proposal.rejected grant.create grant.list job.set_pi_path job.set_limits \
    plugin.list plugin.check plugin.revoke_remote_panel plugin.set_enabled plugin.pause_all plugin.allow_hide_rows plugin.register_action \
    plugin.prompt plugin.exec plugin.style_clear plugin.store";
/// These name something there, and are about what is shown here.
const DONE_HERE: [CommandName; 6] = [
    CommandName::ProjectSelect,
    CommandName::SessionFocus,
    CommandName::ConversationResumeCopy,
    CommandName::TerminalCopySelection,
    CommandName::TerminalOpenLink,
    CommandName::PluginApproveRemotePanel,
];

/// Whoever has something passed on could have had it done there in v1, too, and the user says yes to it here. What this machine
/// doesn't know of it, it takes for what takes the most.
#[test]
fn what_is_passed_on_passes_this_sides_rules_first() {
    what_is_passed_on(1);
}
#[test]
#[ignore = "the same for long: each on every preset"]
fn what_is_passed_on_passes_this_sides_rules_first_on_every_preset() {
    what_is_passed_on(Level::ALL.len());
}
/// On so many presets each: on another one than the command before it.
fn what_is_passed_on(on: usize) {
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
    let (here, far): (Vec<_>, Vec<_>) = far.into_iter().partition(|command| stays_here(command.name()));
    let names = |all: &[Command]| all.iter().map(Command::name).collect::<Vec<_>>();
    let names_nothing = |name: &CommandName| NAMES_NOTHING.split_whitespace().any(|it| if it.ends_with('.') { name.as_str().starts_with(it) } else { name.as_str() == it });
    assert_eq!(names(&nothing), CommandName::ALL.iter().copied().filter(names_nothing).collect::<Vec<_>>());
    assert_eq!(names(&here), DONE_HERE);
    let mut counts = Counts::default();
    for (nth, settings) in presets().iter().enumerate() {
        let (mut room, senders) = everybody(settings);
        let some = far.iter().enumerate().filter(|(n, _)| (n + nth) % Level::ALL.len() < on).map(|(_, command)| command);
        for (command, ((who, _), sender)) in some.flat_map(|command| ENDS.iter().zip(senders).map(move |sender| (command, sender))) {
            let name = command.name();
            let right = |who| {
                let of = |about| Case { settings, command: name, about, who }.right(&v1, who);
                let there = all_facts(name).into_iter().map(|is| target(who, name, Reach::PairedMachines, is)).filter(|it| it.at == Reach::PairedMachines);
                let each = there.map(|about| if let Right::Just(it) = of(about) { it } else { panic!("a preset") });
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
                End::Asked | End::Proposed => Decision::Ask,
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
                    End::Proposed => {
                        asked += 1;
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
    room.desk.does(|cx| begins(cx, agent(1), Origin::new(StartedBy::User { role: AgentRole::TabAgent, asked: None }, Some(project(1)), Confinement::None, true)).unwrap());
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

#[test]
fn only_the_machine_that_asked_can_answer_from_elsewhere() {
    let mut room = Room::with_users(&[]);
    let peer = room.desk.pairs(crate::engine::testing::the_machine(MachineId([8; 8]))).unwrap();
    let other = room.lets_in(peer);
    let close = &commands::one_of_each()[&CommandName::SessionClose];
    let play = Play { lost: Some("There are unsaved changes."), ..Target::easiest(close.name()).into() };
    assert_eq!(room.sends(MACHINE, close, play), End::Asked);
    let (ask, tokens) = room.question();
    assert_eq!(tokens.keys().copied().collect::<Vec<_>>(), USERS);
    assert_eq!(room.says_yes(other, ask, tokens[&WINDOW].clone()), None);
    room.has_run(close, &End::Asked);
    assert_eq!(room.says_yes(MACHINE, ask, tokens[&MACHINE].clone()), Some(End::Done));
    room.has_run(close, &End::Done);
}

#[test]
fn the_approver_gets_the_acceptance_and_the_sender_gets_the_result() {
    let mut room = Room::new(&[]);
    let role = AgentRole::TabAgent;
    room.desk.does(|cx| {
        begins(cx, agent(1), Origin::new(StartedBy::User { role, asked: None }, Some(project(1)), Confinement::None, true)).unwrap();
    });
    let sender = room.agent(1, role);
    room.sets(PolicySet { place: Place::Default(Yes), change: PolicyChange::Capability(PolicyCapability { role, capability: Capability::Agents, decision: Decision::Ask }) });
    let start = &commands::one_of_each()[&CommandName::AgentStart];
    let about = Target::new(Reach::OwnSession, Is::NewAgent { beside: false, started: false, other_account: false });
    assert_eq!(room.sends(sender, start, about), End::Asked);
    let (_, request) = room.asked.unwrap();
    let (ask, tokens) = room.question();
    let yes = room.desk.asks(&mut room.all[WINDOW], ConfirmAccept { ask, token: tokens[&WINDOW].clone() });
    assert!(matches!(&room.desk.hears(&mut room.all[WINDOW])[..],
        [CoreMessage::Result(ResultMessage {
            id, result: Said::Final(Finally { answer: Final::Ok(_), .. }), ..
        })] if *id == yes
    ));
    assert!(matches!(&room.desk.hears(&mut room.all[sender])[..],
        [CoreMessage::Finished(Finished {
            id, answer: Final::Ok(_), ..
        })] if *id == request
    ));
    room.has_run(start, &End::Done);
}
