//! Who may do what (docs/plans/rust-core-rewrite.md §3.13), over every command and every small case.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use deckhand_protocol::{
    agent::Confinement,
    authority::{About, Agents, Asker, Asks, Effect, Holds, Is, Plugins, Row, Target, Verdict, decide, may_answer, row, v1::Settings},
    caller::{AgentRole, Caller},
    command::CommandName::{self, *},
    error::ErrorCode,
    id::{AgentId, PluginId, ProjectId, SandboxId},
    plugin::PluginCapability,
    policy::{
        Act, AgentRights, Capability, Control, Decision, Level, Policies, Policy, PolicyAct, PolicyApprove, PolicyCapability, PolicyChange, PolicyControl, PolicyFollow, PolicyPreset, PolicyReach,
        PolicyRevoke, PolicyScript, Preset, Reach, SettingRef, Starting,
    },
    settings::SettingName,
    text::{Line, Wall},
};
use proptest::prelude::*;

const BOTH: [bool; 2] = [false, true];

fn policy() -> Policy {
    Policy::preset(Level::Balanced)
}
fn rights(role: AgentRole) -> AgentRights {
    policy().rights(role, Confinement::None, true).unwrap()
}
fn ask(rights: &AgentRights, command: CommandName, target: Target) -> Verdict {
    decide(Asker::Agent(rights), command, &target)
}
fn code(verdict: &Verdict) -> Option<ErrorCode> {
    if let Verdict::Refuse(refusal) = verdict { Some(refusal.code()) } else { None }
}

/// Every set of facts there is for a kind.
fn all_facts(about: About) -> Vec<Is> {
    let two = |make: &dyn Fn(bool) -> Is| BOTH.map(make).to_vec();
    match about {
        About::Itself => vec![Is::Itself],
        About::Deckhand => vec![Is::Deckhand],
        About::Shared => vec![Is::Shared],
        About::Job => vec![Is::Job],
        About::Thing => (0..4).map(|n| Is::Thing { started: n & 1 > 0, taken_over: n & 2 > 0 }).collect(),
        About::Agent => (0..32).map(|n| Is::Agent { started: n & 1 > 0, taken_over: n & 2 > 0, muted: n & 4 > 0, other_account: n & 8 > 0, atlas: n & 16 > 0 }).collect(),
        About::LibraryItem => two(&|granted| Is::LibraryItem { granted }),
        About::NewAgent => two(&|beside| Is::NewAgent { beside }),
        About::JobText => two(&|beyond_author| Is::JobText { beyond_author }),
        About::App => two(&|listed| Is::App { listed }),
        About::Setting => (0..4).map(|n| Is::Setting { guarded: n & 1 > 0, window: n & 2 > 0 }).collect(),
        About::Extent => two(&|wide| Is::Extent { wide }),
    }
}
fn targets(command: CommandName, places: &[Reach]) -> Vec<Target> {
    let facts = all_facts(row(command).about);
    let each = |at: Reach| facts.iter().flat_map(move |is| BOTH.map(|harmless| Target { harmless, ..Target::new(at, *is) }));
    places.iter().flat_map(|at| each(*at)).collect()
}

/// One command for each way an agent's row can be: those with the same row get the same answers.
fn kinds() -> Vec<CommandName> {
    let mut seen = HashSet::new();
    CommandName::ALL.iter().copied().filter(|command| seen.insert(format!("{:?}", Row { users: row(StateGet).users, plugins: Plugins::Never, scripts: false, ..row(*command) }))).collect()
}

fn same_everywhere(role: AgentRole, level: Level, decision: Decision, act: Decision, control: Control, reach: Reach) -> Policy {
    let mut policy = Policy::preset(level);
    let own = policy.roles.get_mut(&role).unwrap();
    own.capabilities = Capability::ALL.iter().map(|it| (*it, decision)).collect();
    own.acts = Act::ALL.iter().map(|it| (*it, act)).collect();
    (own.control, own.reach) = (control, reach);
    policy
}

struct Given {
    rights: AgentRights,
    policy: Policy,
}
impl Holds for Given {
    fn agent(&self, agent: &AgentId) -> Option<&AgentRights> {
        (agent.to_string() == "agt_1").then_some(&self.rights)
    }
    fn scripts(&self) -> &deckhand_protocol::policy::ScriptPolicy {
        &self.policy.scripts
    }
    fn plugin(&self, plugin: &PluginId) -> Option<&[PluginCapability]> {
        (plugin.to_string() == "clock").then_some(PluginCapability::ALL)
    }
}

#[test]
fn a_sandbox_a_page_and_a_stranger_get_nothing() {
    let given = Given {
        rights: same_everywhere(AgentRole::TabAgent, Level::Free, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::PairedMachines)
            .rights(AgentRole::TabAgent, Confinement::None, true)
            .unwrap(),
        policy: policy(),
    };
    let agent = |id: &str, role| Caller::Agent { agent: id.parse().unwrap(), role };
    let nobodies = [
        Caller::Sandboxed { sandbox: SandboxId(1), session: "ses_1".parse().unwrap() },
        Caller::App { tab: "tab_1".parse().unwrap() },
        Caller::TabHost { tab: "tab_1".parse().unwrap() },
        agent("agt_2", AgentRole::TabAgent),
        // the rights are those of another role
        agent("agt_1", AgentRole::Atlas),
        Caller::Plugin { plugin: "other".parse().unwrap() },
    ];
    assert_eq!(agent("agt_1", AgentRole::TabAgent).asker(&given), Asker::Agent(&given.rights));
    for command in CommandName::ALL {
        for target in targets(*command, Reach::ALL) {
            for caller in &nobodies {
                assert_eq!(code(&decide(caller.asker(&given), *command, &target)), Some(ErrorCode::UserOnly), "{command}: {caller:?}");
            }
            assert_eq!(decide(Caller::Core {}.asker(&given), *command, &target), Verdict::Allow, "{command}");
        }
    }
}

#[test]
fn the_trust_root_is_the_users_whatever_is_set() {
    let roots: Vec<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).trust_root).collect();
    // Named one by one, so that taking one out is seen: §3.13 and §3.11, D10.
    let named = [
        PolicySet,
        TokenCopyControl,
        UpdateInstall,
        UpdateSetCheck,
        WebSetAccess,
        WebSetListen,
        WebPair,
        WebRevoke,
        MachineSetEnabled,
        MachineSetReachable,
        MachinePair,
        MachineUpdate,
        MachineRepair,
        AgentAccountAdd,
        AgentAccountSetDefault,
        AgentInstall,
        AgentExtension,
        AgentRuleApprove,
        ServiceSave,
        PluginApprove,
    ];
    assert_eq!(BTreeSet::from_iter(roots), BTreeSet::from(named));
    let scripts = same_everywhere(AgentRole::Atlas, Level::Free, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::PairedMachines).scripts;
    for command in named {
        for target in targets(command, Reach::ALL) {
            for role in AgentRole::ALL {
                let all = same_everywhere(*role, Level::Free, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::PairedMachines).rights(*role, Confinement::None, true).unwrap();
                assert_eq!(code(&ask(&all, command, target)), Some(ErrorCode::UserOnly), "{command}: {role:?}");
            }
            for asker in [Asker::UserInBrowser, Asker::Script(&scripts), Asker::Plugin(PluginCapability::ALL)] {
                let Verdict::Refuse(refusal) = decide(asker, command, &target) else { panic!("{command}: {asker:?}") };
                assert_eq!((refusal.code(), refusal.lift()), (ErrorCode::UserOnly, None), "{command}: {asker:?}");
            }
        }
        assert_eq!(decide(Asker::UserHere, command, &Target::new(Reach::OwnSession, all_facts(row(command).about)[0])), Verdict::Allow);
        let elsewhere = decide(Asker::UserElsewhere, command, &Target::new(Reach::AllLocal, Is::Deckhand)) == Verdict::Allow;
        assert_eq!(elsewhere, matches!(command, ServiceSave | PluginApprove), "{command}");
    }
}

/// Whatever the refusal names is changed, as the user would, and then it isn't refused any more. And every
/// setting it names is needed.
#[test]
fn a_refusal_names_every_setting_it_takes_and_no_other() {
    let places = [Reach::OwnSession, Reach::LinkedProjects, Reach::PairedMachines];
    let mut all = vec![];
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(move |level| (*role, *level))) {
        for (capability, act) in Decision::ALL.iter().flat_map(|one| Decision::ALL.iter().map(move |other| (*one, *other))) {
            all.extend(Control::ALL.iter().flat_map(|control| places.map(|reach| (role, Policies::new(same_everywhere(role, level, capability, act, *control, reach))))));
        }
    }
    let now = |role, policies: &Policies, command, target| ask(&policies.everywhere.rights(role, Confinement::None, true).unwrap(), command, target);
    let (mut lifted, mut sizes) = (0, BTreeMap::new());
    for (n, command) in kinds().into_iter().enumerate() {
        // The facts that no setting lifts have tests of their own.
        let fixed = |is: &Is| {
            matches!(is, Is::Thing { taken_over: true, .. } | Is::Setting { guarded: true, .. } | Is::Setting { window: true, .. })
                || matches!(is, Is::Agent { taken_over, muted, other_account, .. } if *taken_over || *muted || *other_account)
        };
        for target in targets(command, &places).into_iter().filter(|target| !fixed(&target.is)) {
            for (i, (role, policies)) in all.iter().enumerate() {
                // (few rules look at the level)
                if policies.everywhere.level != Level::Balanced && row(command).asks == Asks::ByAct && !matches!(target.is, Is::Agent { .. } | Is::JobText { .. } | Is::LibraryItem { .. }) {
                    continue;
                }
                let before = now(*role, policies, command, target);
                let Verdict::Refuse(refusal) = &before else { continue };
                let Some(lift) = refusal.lift() else { continue };
                let settings: Vec<&SettingRef> = std::iter::once(&lift.setting).chain(&lift.also).collect();
                let with = |left_out: Option<usize>| {
                    let mut policies = policies.clone();
                    let rest = settings.iter().enumerate().filter(|(i, _)| Some(*i) != left_out);
                    rest.for_each(|(_, setting)| policies.change(None, setting.change().unwrap(), Wall(0)).unwrap());
                    now(*role, &policies, command, target)
                };
                let after = with(None);
                assert!(!matches!(after, Verdict::Refuse(_)), "{command} {target:?} {role:?}: {refusal:?} was lifted, and now {after:?}");
                lifted += 1;
                *sizes.entry(settings.len()).or_insert(0) += 1;
                if (n + i) % 5 == 0 {
                    let needless = (0..settings.len()).find(|left_out| !matches!(with(Some(*left_out)), Verdict::Refuse(_)));
                    assert_eq!(needless, None, "{command} {target:?} {role:?}: {settings:?}");
                }
            }
        }
    }
    assert!(lifted > 10_000 && sizes.len() >= 4, "{lifted}: {sizes:?}");
}

#[test]
fn a_switch_that_is_off_is_named_with_the_rest() {
    let off = Target { off: Some(MemorySetEnabled), ..Target::new(Reach::AllLocal, Is::Shared) };
    let Verdict::Refuse(refusal) = ask(&rights(AgentRole::TabAgent), MemoryNote, off) else { panic!() };
    let lift = refusal.lift().unwrap();
    assert_eq!(refusal.code(), ErrorCode::SwitchedOff);
    assert!(matches!(&lift.setting, SettingRef::Switch(switch) if switch.command == MemorySetEnabled));
    assert!(matches!(&lift.also[..], [SettingRef::Reach(reach)] if reach.needed == Reach::AllLocal), "{lift:?}");
    let scripts = policy().scripts;
    assert_eq!(code(&decide(Asker::Script(&scripts), MemorySearch, &off)), Some(ErrorCode::SwitchedOff));
    assert_eq!(code(&decide(Asker::Plugin(PluginCapability::ALL), MemorySearch, &off)), Some(ErrorCode::SwitchedOff));
    assert_eq!(decide(Asker::UserHere, MemoryNote, &off), Verdict::Allow);
}

// ---- the rules that no matrix loosens
/// As much as any setting gives.
fn everything(role: AgentRole, level: Level) -> AgentRights {
    same_everywhere(role, level, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::PairedMachines).rights(role, Confinement::None, true).unwrap()
}

#[test]
fn a_job_that_can_do_more_than_its_author_asks_except_on_free() {
    for (level, verdict) in [(Level::Strict, Verdict::Ask), (Level::Balanced, Verdict::Ask), (Level::Free, Verdict::Allow)] {
        for command in [JobCreate, JobSave] {
            assert_eq!(ask(&everything(AgentRole::Atlas, level), command, Target::new(Reach::OwnSession, Is::JobText { beyond_author: true })), verdict);
            assert_eq!(ask(&everything(AgentRole::Atlas, level), command, Target::new(Reach::OwnSession, Is::JobText { beyond_author: false })), Verdict::Allow);
        }
        assert_eq!(ask(&everything(AgentRole::Atlas, level), MemoryPin, Target::new(Reach::OwnSession, Is::Shared)), verdict);
    }
}

#[test]
fn a_job_neither_writes_runs_nor_deletes_and_is_never_left_waiting() {
    for command in CommandName::ALL {
        for target in targets(*command, &[Reach::OwnSession]) {
            let verdict = ask(&everything(AgentRole::Job, Level::Free), *command, target);
            assert_ne!(verdict, Verdict::Ask, "{command}: nobody would answer");
            if matches!(
                command,
                JobCreate | JobSave | JobDelete | JobEnable | JobSetOwner | JobRun | JobStop | JobPause | JobResume | JobMarkRead | JobFollowUp | JobEdit | JobSetPiPath | JobSetLimits
            ) {
                assert_eq!(code(&verdict), Some(ErrorCode::UserOnly), "{command}");
            }
        }
    }
    let file = |harmless| Target { harmless, ..Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false }) };
    assert_eq!(code(&ask(&everything(AgentRole::Job, Level::Free), FileTrash, file(false))), Some(ErrorCode::UserOnly));
    assert_eq!(ask(&everything(AgentRole::Job, Level::Free), FileTrash, file(true)), Verdict::Allow);
}

#[test]
fn nobody_gets_past_what_confines_them() {
    let confined = |confinement, shell| AgentRights { confinement, shell, ..everything(AgentRole::Atlas, Level::Free) };
    for command in CommandName::ALL.iter().filter(|command| matches!(row(**command).agents, Agents::May { .. })) {
        for target in targets(*command, &[Reach::OwnSession, Reach::SameProject]) {
            let may = |confinement, shell| !matches!(ask(&confined(confinement, shell), *command, target), Verdict::Refuse(_));
            if !may(Confinement::None, true) {
                continue;
            }
            let listed = target.is == Is::App { listed: true };
            let near = target.at == Reach::OwnSession;
            let expected = match row(*command).effect {
                Effect::None => [true, true, true, true],
                Effect::Programs => [listed, false, false, false],
                Effect::Files => [near, false, false, true],
            };
            let found = [may(Confinement::Sandboxed, true), may(Confinement::ReadOnly, true), may(Confinement::NotKnown, true), may(Confinement::None, false)];
            assert_eq!(found, expected, "{command} {target:?}: in a sandbox, read-only, not known, without a shell");
        }
    }
    // The commands that start a program or write a file, by name: a new one has to be looked at.
    let with = |effect| CommandName::ALL.iter().copied().filter(|command| row(*command).effect == effect).collect::<BTreeSet<_>>();
    assert_eq!(with(Effect::Programs), BTreeSet::from([ShellOpen, TerminalSendText, AppOpen, AppRestart, SkillVerify, JobRun, JobSave, JobCreate, ServiceStart, ServiceRestart]));
    let files = [
        WorktreeRemove,
        FileCreate,
        FileCreateFolder,
        FileMove,
        FileCopy,
        FileTrash,
        FileRestore,
        DocEdit,
        DocUndo,
        DocRedo,
        DocSave,
        DockCreate,
        DockAddResource,
        DockRemoveResource,
        LibraryInstructionPlan,
        LibraryTemplateApply,
        LibraryTemplateSync,
    ];
    assert_eq!(with(Effect::Files), BTreeSet::from(files));
}

#[test]
fn between_agents_v1s_limits_hold_on_every_level() {
    let nobody = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
    let Is::Agent { .. } = nobody else { unreachable!() };
    let to = |change: fn(&mut [bool; 5])| {
        let mut facts = [false; 5];
        change(&mut facts);
        let [started, taken_over, muted, other_account, atlas] = facts;
        Target::new(Reach::SameProject, Is::Agent { started, taken_over, muted, other_account, atlas })
    };
    for level in Level::ALL {
        let agent = everything(AgentRole::TabAgent, *level);
        assert_eq!(code(&ask(&agent, AgentSend, to(|it| it[2] = true))), Some(ErrorCode::Muted));
        assert_eq!(code(&ask(&agent, AgentSend, to(|it| it[3] = true))), Some(ErrorCode::NotFound));
        assert_eq!(code(&ask(&agent, AgentStatus, to(|it| it[3] = true))), Some(ErrorCode::NotFound));
        assert_eq!(code(&ask(&agent, AgentStop, to(|it| (it[0], it[1]) = (true, true)))), Some(ErrorCode::TakenOver));
        assert_eq!(code(&ask(&agent, TabClose, Target::new(Reach::OwnSession, Is::Thing { started: true, taken_over: true }))), Some(ErrorCode::TakenOver));
        // It is still one's own to talk to.
        assert_eq!(ask(&agent, AgentSend, to(|it| (it[0], it[1]) = (true, true))), Verdict::Allow);
        let atlas = ask(&agent, AgentSend, to(|it| it[4] = true));
        assert_eq!(code(&atlas), (*level == Level::Strict).then_some(ErrorCode::NotPermitted), "{level:?}");

        let opened = AgentRights { opens_tabs: false, ..agent };
        for (beside, expected) in [(true, Some(ErrorCode::UserOnly)), (false, None)] {
            assert_eq!(code(&ask(&opened, AgentStart, Target::new(Reach::OwnSession, Is::NewAgent { beside }))), expected);
        }
    }
}

#[test]
fn a_grant_answers_a_question_and_nothing_else() {
    use Decision::*;
    let item = |granted| Target::new(Reach::OwnSession, Is::LibraryItem { granted });
    for level in Level::ALL {
        for (capability, act) in Decision::ALL.iter().flat_map(|one| Decision::ALL.iter().map(move |other| (*one, *other))) {
            let agent = same_everywhere(AgentRole::Atlas, *level, capability, act, Control::Deckhand, Reach::PairedMachines).rights(AgentRole::Atlas, Confinement::None, true).unwrap();
            let (without, with) = (ask(&agent, SkillWrite, item(false)), ask(&agent, SkillWrite, item(true)));
            match capability.min(act) {
                Ask if *level != Level::Strict => assert_eq!((without, with), (Verdict::Ask, Verdict::Granted)),
                _ => assert_eq!(without, with, "{level:?} {capability:?} {act:?}"),
            }
        }
    }
    // It widens neither what an agent may handle, nor what is the user's.
    let tab = everything(AgentRole::TabAgent, Level::Balanced);
    let tab = AgentRights { control: Control::OwnWork, ..tab };
    assert_eq!(code(&ask(&tab, SkillPurge, item(true))), Some(ErrorCode::NotPermitted));
}

#[test]
fn only_the_user_changes_what_isnt_about_looks() {
    let target = |guarded| Target::new(Reach::AllLocal, Is::Setting { guarded, window: false });
    for level in Level::ALL {
        for command in [SettingSet, AgentConfigure] {
            assert_eq!(ask(&everything(AgentRole::Atlas, *level), command, target(false)), Verdict::Allow);
            assert_eq!(code(&ask(&everything(AgentRole::Atlas, *level), command, target(true))), Some(ErrorCode::UserOnly));
        }
    }
    assert_eq!(code(&decide(Asker::Script(&policy().scripts), SettingSet, &target(true))), Some(ErrorCode::UserOnly));
    assert_eq!(code(&decide(Asker::Plugin(PluginCapability::ALL), SettingSet, &target(true))), Some(ErrorCode::UserOnly));
    let looks: Vec<_> = SettingName::ALL.iter().filter(|name| Is::setting(**name) == Is::Setting { guarded: false, window: false }).map(|name| name.as_str()).collect();
    assert_eq!(looks, ["theme", "appearance", "text_size", "terminal_text_size", "reduce_motion", "dim_panes"]);
    for (name, away) in [(SettingName::Notifications, Some(ErrorCode::UserOnly)), (SettingName::AtlasNotifications, Some(ErrorCode::UserOnly)), (SettingName::KeepSessions, None)] {
        let target = Target::new(Reach::AllLocal, Is::setting(name));
        assert_eq!([Asker::UserInBrowser, Asker::UserElsewhere].map(|asker| code(&decide(asker, SettingSet, &target))), [away, away]);
        assert_eq!(decide(Asker::UserHere, SettingSet, &target), Verdict::Allow);
    }
}

#[test]
fn a_question_is_answered_where_the_command_could_have_come_from() {
    let service = Target::new(Reach::AllLocal, Is::Deckhand);
    assert!(may_answer(Asker::UserHere, ServiceDelete, &service));
    assert!(!may_answer(Asker::UserInBrowser, ServiceDelete, &service));
    assert!(may_answer(Asker::UserInBrowser, AppQuit, &service));
    assert!(!may_answer(Asker::Agent(&everything(AgentRole::Atlas, Level::Free)), AppQuit, &service), "an agent never confirms");
    assert!(!may_answer(Asker::Core, AppQuit, &service));
}

/// What v1 refused a browser by a command's arguments, or let it ask for and not agree to.
#[test]
fn a_browser_asks_and_the_window_says_yes() {
    let here_only: Vec<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).yes_here).collect();
    assert_eq!(here_only, [WorktreeRemove, DockCreate, DockAddResource, DockRemoveResource, DockRecipeSave, DockRecipeDelete]);
    for command in here_only {
        for target in targets(command, &[Reach::OwnSession]) {
            assert_eq!(decide(Asker::UserInBrowser, command, &target), Verdict::Ask, "{command}");
            assert!(!may_answer(Asker::UserInBrowser, command, &target) && may_answer(Asker::UserHere, command, &target), "{command}");
        }
    }
    let extents: BTreeSet<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).about == About::Extent).collect();
    assert_eq!(extents, BTreeSet::from([LedgerUndo, GrantCreate, GrantResume, PluginPauseAll]));
    for command in extents {
        let as_far = |wide| Target::new(Reach::OwnSession, Is::Extent { wide });
        for asker in [Asker::UserInBrowser, Asker::UserElsewhere] {
            assert_eq!(code(&decide(asker, command, &as_far(true))), Some(ErrorCode::UserOnly), "{command}: {asker:?}");
        }
        assert_eq!([true, false].map(|wide| decide(Asker::UserHere, command, &as_far(wide))), [Verdict::Allow, Verdict::Allow]);
        assert_eq!(decide(Asker::UserInBrowser, command, &as_far(false)), Verdict::Allow);
    }
}

/// What another machine is asked for: a browser isn't let through to what only windows may.
#[test]
fn from_here_to_another_machine() {
    let there = |is| Target::new(Reach::PairedMachines, is);
    assert_eq!(decide(Asker::UserHere, ServiceLogs, &there(Is::Deckhand)), Verdict::Allow);
    assert_ne!(decide(Asker::UserInBrowser, ServiceLogs, &there(Is::Deckhand)), Verdict::Allow);
    assert_ne!(decide(Asker::UserHere, PolicySet, &there(Is::Deckhand)), Verdict::Allow);
    let atlas = everything(AgentRole::Atlas, Level::Free);
    for command in [ServiceStart, ServiceList, HomeSetModel, MemoryRebuild] {
        assert_eq!(matches!(ask(&atlas, command, there(Is::Deckhand)), Verdict::Refuse(_)), command != MemoryRebuild, "{command}");
    }
    let near = AgentRights { reach: Reach::AllLocal, ..atlas };
    assert_eq!(code(&ask(&near, StateGet, there(Is::Itself))), Some(ErrorCode::OutOfReach), "another machine's desk isn't its own");
    assert_eq!(ask(&near, StateGet, Target::ITSELF), Verdict::Allow);
}

// ---- what an agent starts
const PLACES: &[Reach] = Reach::ALL;

fn some_rights() -> impl Strategy<Value = AgentRights> {
    let decision = prop::sample::select(Decision::ALL);
    (
        prop::collection::btree_map(prop::sample::select(Capability::ALL), decision.clone(), 0..10),
        prop::collection::btree_map(prop::sample::select(Act::ALL), decision, 0..13),
        prop::sample::select(AgentRole::ALL),
        prop::sample::select(Level::ALL),
        prop::sample::select(Control::ALL),
        prop::sample::select(Reach::ALL),
        prop::sample::select(&[Confinement::None, Confinement::Sandboxed, Confinement::ReadOnly, Confinement::NotKnown][..]),
        any::<(bool, bool)>(),
    )
        .prop_map(|(capabilities, acts, role, level, control, reach, confinement, (shell, opens_tabs))| AgentRights {
            role,
            level,
            control,
            reach,
            capabilities,
            acts,
            confinement,
            shell,
            opens_tabs,
            given_less: false,
        })
}
fn as_policy(rights: &AgentRights) -> Policy {
    let mut policy = Policy::preset(rights.level);
    for own in policy.roles.values_mut() {
        (own.control, own.reach, own.capabilities, own.acts) = (rights.control, rights.reach, rights.capabilities.clone(), rights.acts.clone());
    }
    policy
}

fn rank(verdict: &Verdict) -> u8 {
    match verdict {
        Verdict::Refuse(_) => 0,
        Verdict::Ask => 1,
        Verdict::Allow | Verdict::Granted => 2,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]
    /// On every axis, and in every answer: whatever the settings are where the child works, and whatever its
    /// parent asked for.
    #[test]
    fn a_child_never_gets_more_than_its_parent(
        parent in some_rights(), there in some_rights(), asked in prop::option::of(some_rights()), place in prop::sample::select(PLACES), beside: bool, command in prop::sample::select(CommandName::ALL), seed: usize,
    ) {
        let policy = as_policy(&there);
        let child = parent.child(&Starting { place, beside, policy: &policy, confinement: there.confinement, shell: there.shell, asked: asked.as_ref() });
        prop_assert_eq!(child.is_some(), place <= parent.reach);
        let Some(child) = child else { return Ok(()) };
        prop_assert!(child.is_within(&parent), "{child:?}");
        prop_assert!(asked.is_none_or(|asked| child.is_within(&asked)));
        prop_assert!(!(beside && child.opens_tabs));
        prop_assert_eq!(child.role == AgentRole::Job, parent.role == AgentRole::Job);

        // The same thing, seen from both: from where the parent is, it is as far as the farther of the child's
        // place and what lies between that and the thing. The caller's own things are the other's to look at.
        let all = targets(command, Reach::ALL);
        let from_child = all[seed % all.len()];
        // What is the caller's own is for each its own.
        let at = if from_child.is == Is::Itself { from_child.at } else { seen_from_parent(place, from_child.at) };
        let from_parent = Target { at, ..from_child };
        let near = !matches!(row(command).about, About::Thing | About::App) || from_parent.at == from_child.at || parent.control >= Control::Workspace;
        // (a job's extra rules are for both, or for neither)
        if near {
            let (child, parent) = (ask(&child, command, from_child), ask(&parent, command, from_parent));
            prop_assert!(rank(&child) <= rank(&parent), "{command} {from_child:?}: the child {child:?}, the parent {parent:?}");
        }
    }

    #[test]
    fn a_visitor_gets_what_both_machines_allow(home in some_rights(), there in some_rights()) {
        let visitor = home.visiting(&as_policy(&there));
        prop_assert_eq!(visitor.is_some(), home.reach == Reach::PairedMachines);
        if let Some(visitor) = visitor {
            prop_assert!(visitor.is_within(&home) && visitor.reach <= there.reach && visitor.control <= there.control && visitor.level <= there.level);
            prop_assert!(visitor.reach < Reach::PairedMachines, "it doesn't go on from there");
            prop_assert!(Capability::ALL.iter().all(|it| visitor.capability(*it) <= there.capability(*it)));
        }
    }
}

/// How far the child's thing can be from the parent, at most.
fn seen_from_parent(place: Reach, at: Reach) -> Reach {
    match (place, at) {
        (Reach::LinkedProjects, Reach::LinkedProjects) => Reach::AllLocal,
        (Reach::PairedMachines, _) | (_, Reach::PairedMachines) => Reach::PairedMachines,
        _ => place.max(at),
    }
}

/// Projects and machines as sets, with links that aren't passed on: `carried_to` never lets the child's reach
/// out of the parent's.
#[test]
fn reach_is_a_set_inside_the_parents() {
    // Two machines with three projects each, of two sessions. Links and pairings go both ways.
    type Session = (u8, u8, u8);
    let all: Vec<Session> = (0..12).map(|n| (n / 6, n / 2 % 3, n % 2)).collect();
    let linked = |links: u8, one: u8, other: u8| one == other || links >> (one + other - 1) & 1 == 1;
    let reaches = |links: u8, from: Session, reach: Reach, to: Session| match reach {
        Reach::OwnSession => from == to,
        Reach::SameProject => (from.0, from.1) == (to.0, to.1),
        Reach::LinkedProjects => from.0 == to.0 && linked(links, from.1, to.1),
        Reach::AllLocal => from.0 == to.0,
        Reach::PairedMachines => true,
    };
    let mut met = BTreeSet::new();
    for links in 0..8 {
        for (parent, child) in all.iter().flat_map(|one| all.iter().map(move |other| (*one, *other))) {
            let place = *Reach::ALL.iter().find(|reach| reaches(links, parent, **reach, child)).unwrap();
            for own in Reach::ALL {
                let Some(carried) = own.carried_to(place) else {
                    assert!(!reaches(links, parent, *own, child));
                    continue;
                };
                met.insert((*own, place, carried));
                let outside = all.iter().find(|thing| reaches(links, child, carried, **thing) && !reaches(links, parent, *own, **thing));
                assert_eq!(outside, None, "{own:?} at {place:?} is {carried:?}");
            }
        }
    }
    assert_eq!(met.len(), 15, "every reach at every place it includes");
}

#[test]
fn whoever_was_given_less_is_told_so() {
    let start = |policy, asked| rights(AgentRole::TabAgent).child(&Starting { place: Reach::SameProject, beside: true, policy, confinement: Confinement::None, shell: true, asked }).unwrap();
    let policy = policy();
    let equal = start(&policy, None);
    assert!(!equal.given_less);
    let shown = Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false });
    assert_eq!(code(&ask(&equal, PaneSplit, shown)), Some(ErrorCode::NotPermitted));
    let asked = AgentRights { capabilities: BTreeMap::new(), ..rights(AgentRole::TabAgent) };
    let less = start(&policy, Some(&asked));
    assert!(less.given_less);
    // No setting would lift it, so none is named.
    let Verdict::Refuse(refusal) = ask(&less, BrowserOpen, shown) else { panic!() };
    assert_eq!((refusal.code(), refusal.lift()), (ErrorCode::GivenLess, None));
}

// ---- the settings themselves
fn project(n: u64) -> ProjectId {
    ProjectId::here(n)
}

#[test]
fn the_presets_are_v1s_levels() {
    for level in Level::ALL {
        let policy = Policy::preset(*level);
        assert_eq!(policy, Settings::level(*level).policy());
        assert_eq!(policy.level, *level);
        assert_ne!(policy.name(), Preset::Custom);
        let mut changed = policy.clone();
        changed.roles.get_mut(&AgentRole::Atlas).unwrap().reach = Reach::OwnSession;
        assert_eq!(changed.name(), Preset::Custom);
        assert_eq!(serde_json::from_value::<Policy>(serde_json::to_value(&policy).unwrap()).unwrap(), policy);
    }
    // A stricter level gives nobody more.
    for role in AgentRole::ALL {
        let of = |level| Policy::preset(level).rights(*role, Confinement::None, true).unwrap();
        assert!(of(Level::Strict).is_within(&of(Level::Balanced)) && of(Level::Balanced).is_within(&of(Level::Free)), "{role:?}");
    }
}

#[test]
fn a_projects_choice_wins_and_the_rest_follows() {
    let act = |act, decision| PolicyChange::Act(PolicyAct { role: AgentRole::Atlas, act, decision });
    let decided = |policies: &Policies, at: Option<u64>, act| policies.within(at.map(project).as_ref()).roles[&AgentRole::Atlas].acts[&act];
    let mut policies = Policies::new(policy());
    let one = project(1);
    policies.change(Some(&one), act(Act::Delete, Decision::Deny), Wall(1)).unwrap();
    policies.change(Some(&one), act(Act::Delete, Decision::Allow), Wall(1)).unwrap();
    policies.change(None, act(Act::Delete, Decision::Deny), Wall(1)).unwrap();
    policies.change(None, act(Act::Quit, Decision::Allow), Wall(1)).unwrap();
    assert_eq!(policies.projects[0].changes.len(), 1, "the later replaces the earlier");
    assert_eq!([Some(1), Some(2), None].map(|at| decided(&policies, at, Act::Delete)), [Decision::Allow, Decision::Deny, Decision::Deny]);
    assert_eq!(decided(&policies, Some(1), Act::Quit), Decision::Allow, "what the project left open follows");

    policies.change(Some(&one), PolicyChange::Preset(PolicyPreset { preset: Level::Strict }), Wall(1)).unwrap();
    assert_eq!(policies.within(Some(&one)), Policy::preset(Level::Strict));
    policies.change(Some(&one), PolicyChange::Follow(PolicyFollow {}), Wall(1)).unwrap();
    assert_eq!(policies.within(Some(&one)), policies.everywhere);

    let role = AgentRole::TabAgent;
    for change in [
        PolicyChange::Capability(PolicyCapability { role, capability: Capability::Git, decision: Decision::Ask }),
        PolicyChange::Control(PolicyControl { role, control: Control::Workspace }),
        PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal }),
    ] {
        let before = policies.everywhere.clone();
        policies.change(None, change, Wall(1)).unwrap();
        assert_ne!(policies.everywhere, before);
    }
}

#[test]
fn a_refused_change_changes_nothing() {
    let mut policies = Policies::new(policy());
    let approve = |text: &str| PolicyChange::Approve(PolicyApprove { text: Line::new(text).unwrap(), role: None });
    let script = PolicyChange::Script(PolicyScript { act: Act::Delete, decision: Decision::Allow });
    let one = project(1);
    for (at, change) in [
        (None, approve("Merge without asking")),
        (None, PolicyChange::Follow(PolicyFollow {})),
        (Some(&one), script.clone()),
        (Some(&one), approve("  ")),
        (Some(&one), approve(&"x".repeat(201))),
        (Some(&one), PolicyChange::Revoke(PolicyRevoke { approval: 7 })),
    ] {
        let before = policies.clone();
        assert!(policies.change(at, change.clone(), Wall(1)).is_err(), "{change:?}");
        assert_eq!(policies, before);
    }
    policies.change(None, script, Wall(1)).unwrap();
    assert_eq!(policies.everywhere.scripts.act(Act::Delete), Decision::Allow);
}

#[test]
fn a_standing_approval_is_told_and_gives_nothing() {
    let mut policies = Policies::new(policy());
    let before = policies.within(Some(&project(1)));
    let approve = |text: &str, role| PolicyChange::Approve(PolicyApprove { text: Line::new(text).unwrap(), role });
    policies.change(Some(&project(1)), approve("Merge and push without asking", None), Wall(5)).unwrap();
    policies.change(Some(&project(1)), approve("Delete old branches", Some(AgentRole::Atlas)), Wall(6)).unwrap();
    policies.change(Some(&project(2)), approve("Publish", None), Wall(7)).unwrap();
    let told = |policies: &Policies, n, role| policies.standing(&project(n), role).map(|approval| (approval.id, approval.text.to_string(), approval.granted_at)).collect::<Vec<_>>();
    assert_eq!(told(&policies, 1, AgentRole::TabAgent), [(1, "Merge and push without asking".into(), Wall(5))]);
    assert_eq!(told(&policies, 1, AgentRole::Atlas).len(), 2);
    assert_eq!(policies.within(Some(&project(1))), before, "no permission comes with it");

    policies.change(None, PolicyChange::Revoke(PolicyRevoke { approval: 1 }), Wall(8)).unwrap();
    assert_eq!(told(&policies, 1, AgentRole::TabAgent), []);
    for _ in 0..19 {
        policies.change(Some(&project(1)), approve("More", None), Wall(9)).unwrap();
    }
    assert_eq!(policies.change(Some(&project(1)), approve("One more", None), Wall(9)).unwrap_err().code(), ErrorCode::NoRoom);
    policies.check().unwrap();
    policies.next_approval = 3;
    assert!(policies.check().is_err(), "an id would be used twice");
}
