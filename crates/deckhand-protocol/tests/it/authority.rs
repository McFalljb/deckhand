//! Who may do what (docs/plans/rust-core-rewrite.md §3.13), over every command and every small case.

use std::{
    cell::LazyCell,
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
};

use deckhand_protocol::{
    agent::Confinement,
    authority::{About, AcceptToken, Agents, Asker, Effect, Holds, InBrowser, Is, Plugins, Row, Target, Verdict, asks_first, decide, decide_losing, may_answer, offers, row},
    caller::{AgentRole, Caller},
    command::{
        CommandName::{self, *},
        desk::{AsksFirst, PolicySet, StandingApprovalAdd as Approval, StandingApprovalRevoke as RevokeApproval},
    },
    error::ErrorCode,
    id::{AgentId, PluginId, ProjectId, SandboxId},
    plugin::PluginCapability,
    policy::{
        Act, AgentRights, Bounds, Capability, Control, Decision, Level, Policies, Policy, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyFollow, PolicyPreset, PolicyReach,
        PolicyScript, Preset, Reach, RolePolicy, SettingRef, Starting, Stranded,
    },
    settings::SettingName,
    text::{Line, Secret, Wall},
    which::{OneRole, OrAll, Place, Yes},
};
use proptest::prelude::*;
use serde_json::{Value, json};

const BOTH: [bool; 2] = [false, true];

fn policy() -> Policy {
    Policy::preset(Level::Balanced)
}
/// What an agent gets that the user starts, where this holds everywhere.
fn started(policy: &Policy, role: AgentRole) -> AgentRights {
    Policies::new(policy.clone()).rights(None, role, Confinement::None, true).unwrap()
}
fn rights(role: AgentRole) -> AgentRights {
    started(&policy(), role)
}
fn ask(rights: &AgentRights, command: CommandName, target: Target) -> Verdict {
    decide(Asker::Agent(rights), command, &target)
}
fn asker(stands: &Stands) -> Asker<'_> {
    stands.as_ref().map_or_else(Asker::Stranded, Asker::Agent)
}
/// How a subagent is started, beside whoever starts it and in no project.
fn beginning(policies: &Policies) -> Starting<'_> {
    Starting { place: Reach::OwnSession, beside: false, for_job: false, policies, project: None, confinement: Confinement::None, shell: true, asked: None }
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
        About::NewNote => two(&|pinned| Is::NewNote { pinned }),
        About::LibraryItem => two(&|granted| Is::LibraryItem { granted }),
        About::NewAgent => (0..8).map(|n| Is::NewAgent { beside: n & 1 > 0, started: n & 2 > 0, other_account: n & 4 > 0 }).collect(),
        About::Reload => (0..4).map(|n| Is::Reload { several: n & 1 > 0, other_account: n & 2 > 0 }).collect(),
        About::Restart => (0..4).map(|n| Is::Restart { several: n & 1 > 0, other_account: n & 2 > 0 }).collect(),
        About::JobText => two(&|beyond_author| Is::JobText { beyond_author }),
        About::App => two(&|listed| Is::App { listed }),
        About::Setting => (0..4).map(|n| Is::Setting { guarded: n & 1 > 0, window: n & 2 > 0 }).collect(),
        About::HarnessSetting => (0..4).map(|n| Is::HarnessSetting { guarded: n & 1 > 0, weakens: n & 2 > 0 }).collect(),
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

/// Settings that say this for every role, and for scripts.
fn same_everywhere(level: Level, decision: Decision, act: Decision, control: Control, reach: Reach) -> Policy {
    let mut policy = Policy::preset(level);
    policy.scripts.acts = Act::ALL.iter().map(|it| (*it, act)).collect();
    for own in policy.roles.values_mut() {
        *own = RolePolicy { control, reach, capabilities: Capability::ALL.iter().map(|it| (*it, decision)).collect(), acts: policy.scripts.acts.clone() };
    }
    policy
}
/// As much as any setting gives.
fn all_allowed(level: Level) -> Policy {
    same_everywhere(level, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::PairedMachines)
}
fn everything(role: AgentRole, level: Level) -> AgentRights {
    started(&all_allowed(level), role)
}
/// The same agent, held back by whoever started it.
fn bounded(rights: AgentRights, change: impl Fn(&mut Bounds)) -> AgentRights {
    let mut rights = rights;
    change(&mut rights.bounds);
    rights
}

struct Given {
    rights: AgentRights,
    policy: Policy,
}
impl Holds for Given {
    fn agent(&self, agent: &AgentId) -> Result<&AgentRights, Option<&Stranded>> {
        if agent.to_string() == "agt_1" { Ok(&self.rights) } else { Err(None) }
    }
    fn everywhere(&self) -> &Policy {
        &self.policy
    }
    fn plugin(&self, plugin: &PluginId) -> Option<&[PluginCapability]> {
        (plugin.to_string() == "clock").then_some(PluginCapability::ALL)
    }
}

#[test]
fn a_sandbox_a_page_and_a_stranger_get_nothing() {
    let given = Given { rights: everything(AgentRole::TabAgent, Level::Free), policy: policy() };
    let agent = |id: &str, role| Caller::Agent { agent: id.parse().unwrap(), role };
    let nobodies = [
        Caller::Sandboxed { sandbox: SandboxId::new(1), session: "ses_1".parse().unwrap() },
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

/// What a caller is told that it can use is what it can use: neither a command whose every use is refused, nor is one kept
/// from it that would have worked for something. And whether the user is asked first is what holds for all that it can be about.
#[test]
fn what_is_offered_is_what_it_may() {
    let mut rights = vec![];
    for role in AgentRole::ALL {
        for level in Level::ALL {
            for policy in [Policy::preset(*level), all_allowed(*level)] {
                let most = started(&policy, *role);
                rights.push(bounded(most.clone(), |bounds| bounds.shell = false));
                rights.extend([Confinement::Sandboxed, Confinement::ReadOnly].map(|confinement| bounded(most.clone(), |bounds| bounds.confinement = confinement)));
                rights.push(most);
            }
        }
    }
    let scripts: Vec<_> = Level::ALL.iter().flat_map(|level| [Policy::preset(*level), all_allowed(*level)]).collect();
    let user = [Asker::UserHere, Asker::UserInBrowser, Asker::UserElsewhere, Asker::Content, Asker::Sandboxed, Asker::Nobody, Asker::Core];
    let plugins = [&[][..], &[PluginCapability::ReadState], PluginCapability::ALL].map(Asker::Plugin);
    let askers: Vec<_> = user.into_iter().chain(plugins).chain(rights.iter().map(Asker::Agent)).chain(scripts.iter().map(Asker::Script)).collect();
    let (mut told, mut kept, mut words) = (0, 0, BTreeSet::new());
    for command in CommandName::ALL {
        let mut targets = targets(*command, Reach::ALL);
        // (a job that is only switched off gets nothing, whatever its note says)
        targets.retain(|it| *command != JobSetEnabled || !it.harmless || it.is != Is::JobText { beyond_author: true });
        for asker in &askers {
            let said: Vec<_> = targets.iter().map(|target| decide(*asker, *command, target)).filter(|it| !matches!(it, Verdict::Refuse(_))).collect();
            let (may, asked) = (!said.is_empty(), said.iter().filter(|it| **it == Verdict::Ask).count());
            assert_eq!(offers(*asker, *command), may, "{command}: {asker:?}");
            let word = if asked == 0 {
                AsksFirst::Never
            } else if asked == said.len() {
                AsksFirst::Always
            } else {
                AsksFirst::Sometimes
            };
            assert_eq!(asks_first(*asker, *command), word, "{command}: {asker:?}");
            words.insert(word);
            *(if may { &mut told } else { &mut kept }) += 1;
        }
    }
    println!("{} callers: {told} commands told, {kept} not", askers.len());
    assert!(told > 1000 && kept > 1000 && words.len() == 3);

    // As v1's `pi_reports_listed_as_allowed`: what a browser shows is offered to it, and no user is offered what an
    // agent's integration reports.
    for command in [ChangesSelect, FileTreePage, FileSearch] {
        assert!(offers(Asker::UserInBrowser, command) && offers(Asker::UserHere, command), "{command}");
    }
    for asker in [Asker::UserHere, Asker::UserInBrowser, Asker::UserElsewhere] {
        assert!(![AgentReport, PanelSet, ActionItemSet, ActionItemList, AgentInbox].iter().any(|command| offers(asker, *command)), "{asker:?}");
    }
}

#[test]
fn the_trust_root_is_the_users_whatever_is_set() {
    let roots: Vec<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).trust_root).collect();
    // Named one by one, so that taking one out is seen: §3.13 and §3.11, D10.
    let named = [
        PolicySet,
        StandingApprovalAdd,
        StandingApprovalRevoke,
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
        AgentRuleReject,
        ServiceSave,
        PluginApprove,
        PluginApproveRemotePanel,
        PluginRevokeRemotePanel,
    ];
    assert_eq!(BTreeSet::from_iter(roots), BTreeSet::from(named));
    let scripts = all_allowed(Level::Free);
    for command in named {
        for target in targets(command, Reach::ALL) {
            for role in AgentRole::ALL {
                assert_eq!(code(&ask(&everything(*role, Level::Free), command, target)), Some(ErrorCode::UserOnly), "{command}: {role:?}");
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

/// How an agent came to be, so that it can be worked out again after the settings changed.
type Made = Box<dyn Fn(&Policies) -> Stands>;
/// An error: whoever started it doesn't get to where it is.
type Stands = Result<AgentRights, Stranded>;

/// Agents of every role; some started by another, with fewer rights along each axis, in other projects, or for a job; and
/// some from another machine.
fn agents() -> Vec<(String, Made)> {
    let mut all: Vec<(String, Made)> = vec![];
    let of = |policies: &Policies, role| Ok(policies.rights(Some(&project(1)), role, Confinement::None, true).unwrap());
    let child = |parent: &Stands, starting: &Starting<'_>| match parent {
        Ok(parent) => parent.child(starting),
        Err(parent) => Err(parent.child(starting)),
    };
    all.extend(AgentRole::ALL.iter().map(|role| (format!("{role:?}"), Box::new(move |policies: &Policies| of(policies, *role)) as Made)));
    let start = move |parent: &Stands, place, there, policies: &Policies, asked: Option<&Bounds>| child(parent, &Starting { place, project: Some(&project(there)), asked, ..beginning(policies) });
    type Fewer = (&'static str, fn(&mut Bounds));
    let fewer: [Fewer; 7] = [
        ("nothing", |_| ()),
        ("level", |it| it.level = Level::Strict),
        ("control", |it| it.control = Control::OwnWork),
        ("reach", |it| it.reach = Reach::SameProject),
        ("no areas", |it| it.capabilities.clear()),
        ("asks in every area", |it| it.capabilities.values_mut().for_each(|decision| *decision = Decision::Ask)),
        ("asks for every act", |it| it.acts.values_mut().for_each(|decision| *decision = Decision::Ask)),
    ];
    for (what, change) in fewer {
        let mut asked = Bounds::none();
        change(&mut asked);
        for (role, place, there) in [(AgentRole::Atlas, Reach::LinkedProjects, 2), (AgentRole::Job, Reach::OwnSession, 1)] {
            let asked = asked.clone();
            all.push((format!("started by {role:?} with less: {what}"), Box::new(move |policies| start(&of(policies, role), place, there, policies, Some(&asked)))));
        }
        // Its own machine's settings are out of reach here, and so are what stands in the way.
        let mut home = everything(AgentRole::Atlas, Level::Free);
        change(&mut home.bounds);
        all.push((format!("from another machine with less: {what}"), Box::new(move |policies| home.visiting(policies))));
    }
    all.push((
        "started by one that Atlas started in a linked project".into(),
        Box::new(move |policies| start(&start(&of(policies, AgentRole::Atlas), Reach::SameProject, 1, policies, None), Reach::LinkedProjects, 2, policies, None)),
    ));
    all.push((
        "started by one that has gone farther than its starter may ever get".into(),
        Box::new(move |policies| {
            let near = Bounds { reach: Reach::SameProject, ..Bounds::none() };
            let tab = start(&of(policies, AgentRole::Atlas), Reach::SameProject, 1, policies, Some(&near));
            start(&start(&tab, Reach::AllLocal, 2, policies, None), Reach::OwnSession, 2, policies, None)
        }),
    ));
    all.push(("started far away".into(), Box::new(move |policies| start(&of(policies, AgentRole::TabAgent), Reach::AllLocal, 2, policies, None))));
    all.push((
        "for a job, by one in another project".into(),
        Box::new(move |policies| {
            let tab = start(&of(policies, AgentRole::TabAgent), Reach::LinkedProjects, 2, policies, None);
            start(&child(&tab, &Starting { for_job: true, project: Some(&project(2)), ..beginning(policies) }), Reach::SameProject, 2, policies, None)
        }),
    ));
    all
}

/// Settings that differ by role, and that two projects changed in their own ways.
fn mixed(many: usize) -> Vec<Policies> {
    // (always the same: xorshift)
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut any = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut change = move || {
        let role = AgentRole::ALL[any(3)];
        let decision = Decision::ALL[any(3)];
        match any(9) {
            0 => PolicyChange::Preset(PolicyPreset { preset: Level::ALL[any(3)], role: [None, Some(role)][any(2)] }),
            1 | 2 => PolicyChange::Control(PolicyControl { role, control: Control::ALL[any(3)] }),
            3 | 4 => PolicyChange::Reach(PolicyReach { role, reach: Reach::ALL[any(5)] }),
            5 | 6 => PolicyChange::Capability(PolicyCapability { role, capability: Capability::ALL[any(Capability::ALL.len())], decision }),
            _ => PolicyChange::Act(PolicyAct { role, act: Act::ALL[any(Act::ALL.len())], decision }),
        }
    };
    let made = (0..many).map(|n| {
        let mut policies = Policies::new(Policy::preset(Level::ALL[n % 3]));
        for at in [None, Some(project(1)), Some(project(2))] {
            (0..n / 3 % 5).for_each(|_| policies.change(at.as_ref(), change()).unwrap());
        }
        policies
    });
    made.collect()
}
/// A core stores choices, and works out from them what holds.
#[test]
fn the_choices_of_a_policy_come_to_it() {
    let unread = Policy::unread();
    for (n, mut policies) in mixed(300).into_iter().enumerate() {
        policies.change(None, PolicyChange::Script(PolicyScript { act: Act::ALL[n % Act::ALL.len()], decision: Decision::ALL[n % 3] })).unwrap();
        for place in [None, Some(project(1)), Some(project(2))] {
            let policy = policies.within(place.as_ref());
            let mut again = Policies::new(unread.clone());
            policy.choices().into_iter().for_each(|choice| again.change(None, choice).unwrap());
            assert_eq!(again.everywhere, policy);

            let both = policy.both(&unread);
            assert_eq!((policy.both(&policy), both.both(&policy), unread.both(&policy)), (policy.clone(), both.clone(), both.clone()));
            for role in AgentRole::ALL {
                assert!(started(&both, *role).is_within(&started(&policy, *role)) && started(&both, *role).is_within(&started(&unread, *role)));
            }
            assert!(Act::ALL.iter().all(|act| both.scripts.act(*act) == policy.scripts.act(*act).min(Decision::Ask)));
            // Nothing is asked that was denied, and so on: it isn't less than both allow either.
            let denied = both.unlike(&unread);
            assert!(
                denied.iter().all(|it| matches!(
                    it,
                    PolicyChange::Capability(PolicyCapability { decision: Decision::Deny, .. })
                        | PolicyChange::Act(PolicyAct { decision: Decision::Deny, .. })
                        | PolicyChange::Script(PolicyScript { decision: Decision::Deny, .. })
                )),
                "{denied:?}"
            );
            assert!(denied.iter().all(|it| policy.unlike(&unread).contains(it)), "{denied:?}");
        }
    }
}
/// What a refusal says to set, done as the user would.
fn set(policies: &mut Policies, setting: &SettingRef) {
    let SettingRef::Policy(PolicySet { change, place }) = setting else { panic!("{setting:?}") };
    let at = if let Place::Project(project) = place { Some(project) } else { None };
    policies.change(at, change.clone()).unwrap();
}

/// Whatever the refusal names is changed, as the user would, and then it isn't refused any more. Every setting it names
/// is needed. And where it names none, since whoever started the agent gave it less, no setting would help.
#[test]
fn a_refusal_names_every_setting_it_takes_and_no_other() {
    refusals_name_every_setting(499);
}
#[test]
#[ignore = "the same for long: sixteen times as many"]
fn many_more_refusals_name_every_setting_they_take_and_no_other() {
    refusals_name_every_setting(31);
}
/// One in so `many` of all agents with all settings.
fn refusals_name_every_setting(many: usize) {
    let places = [Reach::OwnSession, Reach::LinkedProjects, Reach::PairedMachines];
    let mut all = mixed(300);
    for level in Level::ALL {
        for (capability, act) in Decision::ALL.iter().flat_map(|one| Decision::ALL.iter().map(move |other| (*one, *other))) {
            all.extend(Control::ALL.iter().flat_map(|control| places.map(|reach| Policies::new(same_everywhere(*level, capability, act, *control, reach)))));
        }
    }
    let agents = agents();
    let made: Vec<Vec<Stands>> = agents.iter().map(|(_, make)| all.iter().map(make).collect()).collect();
    let most: Vec<_> = agents.iter().map(|(_, make)| Level::ALL.iter().map(|level| make(&Policies::new(all_allowed(*level)))).collect::<Vec<_>>()).collect();
    let (mut lifted, mut sizes, mut given_less) = (0, BTreeMap::new(), BTreeSet::new());
    let (mut in_a_project, mut in_both, mut placed_again, mut stranded) = (0, 0, 0, 0);
    // What became of an agent when these were set. (By its place and that of the settings it had: many refusals take the same.)
    type Tried = Vec<(Vec<SettingRef>, Stands)>;
    let mut tried: BTreeMap<(usize, usize), Tried> = BTreeMap::new();
    let mut turn = 0;
    for command in kinds() {
        // The facts that no setting lifts have tests of their own.
        let fixed = |is: &Is| {
            matches!(is, Is::Thing { taken_over: true, .. } | Is::Setting { guarded: true, .. } | Is::Setting { window: true, .. } | Is::HarnessSetting { guarded: true, .. })
                || matches!(is, Is::Agent { taken_over, muted, other_account, .. } if *taken_over || *muted || *other_account)
                || matches!(is, Is::NewAgent { other_account: true, .. } | Is::Reload { other_account: true, .. } | Is::Restart { other_account: true, .. })
        };
        for target in targets(command, &places).into_iter().filter(|target| !fixed(&target.is)) {
            for (n, (who, make)) in agents.iter().enumerate() {
                let helps = LazyCell::new(|| most[n].iter().find(|most| !matches!(decide(asker(most), command, &target), Verdict::Refuse(_))));
                // (one in so many: which ones changes from one command and agent to the next)
                let before = turn;
                turn += all.len();
                for at in (many - 1 - before % many..all.len()).step_by(many) {
                    let (turn, stands) = (before + at + 1, &made[n][at]);
                    let Verdict::Refuse(refusal) = decide(asker(stands), command, &target) else { continue };
                    if refusal.code() == ErrorCode::GivenLess {
                        given_less.insert(who);
                        assert_eq!(*helps, None, "{command} {target:?} {who}: a setting would have helped");
                        continue;
                    }
                    let Some(lift) = refusal.lift() else { continue };
                    let settings: Vec<&SettingRef> = std::iter::once(&lift.setting).chain(&lift.also).collect();
                    let tried = tried.entry((n, at)).or_default();
                    let mut with = |left_out: Option<usize>| {
                        let rest = || settings.iter().enumerate().filter(|(i, _)| Some(*i) != left_out).map(|(_, setting)| *setting);
                        let known = tried.iter().position(|(were_set, _)| were_set.iter().eq(rest()));
                        let known = known.unwrap_or_else(|| {
                            let mut policies = all[at].clone();
                            rest().for_each(|setting| set(&mut policies, setting));
                            tried.push((rest().cloned().collect(), make(&policies)));
                            tried.len() - 1
                        });
                        !matches!(decide(asker(&tried[known].1), command, &target), Verdict::Refuse(_))
                    };
                    assert!(with(None), "{command} {target:?} {who}: {refusal:?} was lifted, and it is still refused");
                    lifted += 1;
                    stranded += usize::from(stands.is_err());
                    *sizes.entry(settings.len()).or_insert(0) += 1;
                    let at_projects = settings.iter().filter(|it| matches!(it, SettingRef::Policy(PolicySet { place: Place::Project(_), .. }))).count();
                    in_a_project += usize::from(at_projects > 0);
                    in_both += usize::from(at_projects > 0 && at_projects < settings.len());
                    let presets = settings.iter().any(|it| matches!(it, SettingRef::Policy(PolicySet { change: PolicyChange::Preset(_), .. })));
                    let near = target.at == Reach::OwnSession && settings.iter().any(|it| matches!(it, SettingRef::Policy(PolicySet { change: PolicyChange::Reach(_), .. })));
                    placed_again += usize::from(presets && near && !matches!(target.is, Is::Deckhand | Is::Setting { .. } | Is::HarnessSetting { .. } | Is::Extent { .. }));
                    if turn % 5 == 0 {
                        let needless = (0..settings.len()).find(|left_out| with(Some(*left_out)));
                        assert_eq!(needless, None, "{command} {target:?} {who}: {settings:?}");
                    }
                }
            }
        }
    }
    println!("{turn} standings, {lifted} lifted by so many settings: {sizes:?}; {in_a_project} in a project, {in_both} in both, {placed_again} placed again, {stranded} stranded");
    assert!(lifted > 300_000 / many && sizes.len() >= 4, "{lifted}: {sizes:?}");
    assert!(in_a_project > 30_000 / many && in_both > 3_000 / many && placed_again > 0 && stranded > 30_000 / many, "{in_a_project} {in_both} {placed_again} {stranded}");
    // (whoever Atlas or another machine sends may in no case go on to a third one)
    assert!(given_less.len() > 14 && !given_less.iter().any(|who| AgentRole::ALL.iter().any(|role| **who == format!("{role:?}"))), "{given_less:?}");
}

/// Whoever does what a refusal says and asks again, and again, gets there: one step for each place that can't be read, and one for
/// all the rest, a switch too. And a refusal without a way out comes at the first step or never: whatever is set then, it stays one.
///
/// Where nobody can read what the user chose, a refusal names that place and nothing else. What is in the way besides comes up after
/// that, for only then is it known what holds there. That is the one time when somebody hears of something new.
#[test]
fn whoever_does_what_refusals_say_gets_there() {
    whoever_does_what_they_say(11);
}
#[test]
#[ignore = "the same for long: all of them"]
fn everybody_who_does_what_refusals_say_gets_there() {
    whoever_does_what_they_say(1);
}
/// One in so `many` of all agents with everything that they can ask for.
fn whoever_does_what_they_say(many: usize) {
    // (2 alone: whoever is there was started from 1, where something that can be read is in the way, too)
    let unread = [vec![None], vec![Some(1)], vec![Some(2)], vec![None, Some(1)], vec![Some(1), Some(2)], vec![None, Some(1), Some(2)]];
    let all = mixed(300).into_iter().enumerate().map(|(n, mut policies)| {
        for place in &unread[n % unread.len()] {
            match place {
                None => policies.everywhere = Policy::unread(),
                Some(it) => policies.projects.retain(|own| own.project != project(*it)),
            }
            policies.unread.push(place.map_or(Place::Default(Yes), |it| Place::Project(project(it))));
        }
        assert_eq!(policies.check(), Ok(()));
        policies
    });
    let all: Vec<_> = all.collect();
    let agents = agents();
    let most: Vec<Vec<_>> = agents.iter().map(|(_, make)| Level::ALL.iter().map(|level| make(&Policies::new(all_allowed(*level)))).collect()).collect();
    let (mut turn, mut took, mut met) = (0, BTreeMap::new(), BTreeMap::new());
    for command in kinds() {
        for target in targets(command, &[Reach::OwnSession, Reach::LinkedProjects, Reach::PairedMachines]) {
            for ((who, make), most) in agents.iter().zip(&most) {
                turn += 1;
                if turn % many != 0 {
                    continue;
                }
                // (which ones changes from one time to the next that the same settings are there)
                let [off, lost] = [1, 2].map(|bit| (turn / all.len()) & bit > 0);
                let mut policies = all[turn % all.len()].clone();
                // (no switch takes away what an agent does with itself)
                let mut target = Target { off: (off && row(command).agents != Agents::Itself).then_some(MemorySetEnabled), ..target };
                let mut meets = |what| *met.entry(what).or_insert(0) += 1;
                let asks = |stands: &Stands, target: &Target| decide_losing(asker(stands), command, target, lost.then_some("npm still runs."));
                let limits = policies.unread.len() + 1;
                let mut all_was_told = false;
                for step in 0.. {
                    let stands = make(&policies);
                    let is_job = stands.as_ref().map_or_else(Stranded::role, |rights| rights.role) == AgentRole::Job;
                    let verdict = asks(&stands, &target);
                    assert!(is_job || verdict == decide(asker(&stands), command, &target), "the user is asked about it: {command} {target:?} {who}");
                    let Verdict::Refuse(refusal) = verdict else {
                        assert!(!(is_job && lost) && stands.is_ok(), "{command} {target:?} {who}");
                        *took.entry(step).or_insert(0) += 1;
                        break;
                    };
                    let what = format!("{command} {target:?} {who}, step {step} of {limits}: {refusal:?}");
                    let Some(lift) = refusal.lift() else {
                        assert_eq!(step, 0, "nobody hears that this was for nothing: {what}");
                        assert!(most.iter().all(|most| matches!(asks(most, &Target { off: None, ..target }), Verdict::Refuse(_))), "a setting would have helped: {what}");
                        meets(if refusal.message().contains("npm") { "a loss that is named" } else { "no way out" });
                        break;
                    };
                    assert!(step < limits && !all_was_told, "{what}");
                    let settings: Vec<_> = std::iter::once(&lift.setting).chain(&lift.also).cloned().collect();
                    let is_unread = |it: &SettingRef| matches!(it, SettingRef::Policy(set) if policies.unread.contains(&set.place));
                    let nobody_can_read = settings.iter().filter(|it| is_unread(it)).count();
                    assert!([0, settings.len()].contains(&nobody_can_read), "{what}");
                    assert_eq!(refusal.message().contains("can't read"), nobody_can_read > 0, "{what}");
                    all_was_told = nobody_can_read == 0;
                    assert_eq!(settings.iter().any(|it| matches!(it, SettingRef::Switch(_))), all_was_told && target.off.is_some(), "{what}");
                    assert_eq!(refusal.code() == ErrorCode::SwitchedOff, matches!(lift.setting, SettingRef::Switch(_)), "{what}");
                    meets(match (stands.is_err(), all_was_told, target.off.is_some()) {
                        (true, true, _) => "its starter doesn't get there",
                        (true, false, _) => "its starter's place can't be read",
                        (false, true, true) => "a switch",
                        (false, true, false) => "settings",
                        (false, false, true) => "a switch, and what can't be read",
                        (false, false, false) => "what can't be read",
                    });
                    for setting in &settings {
                        if let SettingRef::Switch(_) = setting { target.off = None } else { set(&mut policies, setting) }
                    }
                }
            }
        }
    }
    assert!([0, 1, 2, 3].iter().all(|steps| took[steps] > 300 / many), "{took:?}");
    assert!(met.len() == 8 && met.values().all(|times| *times > 300 / many), "{met:?}");
}

/// The two that made it wrong: another preset gives every role its own reach again, and what a project set itself is
/// changed there.
#[test]
fn a_lift_keeps_the_agent_where_it_is_and_says_where_to_set_it() {
    let role = AgentRole::TabAgent;
    let default = |change| SettingRef::Policy(PolicySet { change, place: Place::Default(Yes) });
    let named = |verdict: &Verdict| {
        let Verdict::Refuse(refusal) = verdict else { panic!("{verdict:?}") };
        let lift = refusal.lift().unwrap();
        std::iter::once(&lift.setting).chain(&lift.also).cloned().collect::<Vec<_>>()
    };
    let far = PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal });
    let mut policies = Policies::new(Policy::preset(Level::Strict));
    policies.change(None, far.clone()).unwrap();
    let child = |policies: &Policies, place, there| {
        let parent = policies.rights(Some(&project(1)), role, Confinement::None, true).unwrap();
        parent.child(&Starting { place, project: Some(&project(there)), ..beginning(policies) })
    };
    let atlas = Target::new(Reach::OwnSession, Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: true });
    let refused = ask(&child(&policies, Reach::AllLocal, 2).unwrap(), AgentSend, atlas);
    assert_eq!(named(&refused), [default(PolicyChange::Preset(PolicyPreset { preset: Level::Balanced, role: None })), default(far)]);

    let deny = |decision| PolicyChange::Capability(PolicyCapability { role, capability: Capability::Git, decision });
    let mut policies = Policies::new(policy());
    policies.change(Some(&project(1)), deny(Decision::Deny)).unwrap();
    let file = Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false });
    let refused = ask(&child(&policies, Reach::LinkedProjects, 2).unwrap(), ChangesOpen, file);
    assert_eq!(named(&refused), [SettingRef::Policy(PolicySet { change: deny(Decision::Ask), place: Place::Project(project(1)) })]);
    // Where it holds everywhere, that is where it is changed, whatever else the project set.
    policies.change(Some(&project(1)), PolicyChange::Preset(PolicyPreset { preset: Level::Balanced, role: None })).unwrap();
    policies.change(None, deny(Decision::Deny)).unwrap();
    let refused = ask(&child(&policies, Reach::LinkedProjects, 2).unwrap(), ChangesOpen, file);
    assert_eq!(named(&refused), [default(deny(Decision::Ask))]);
}

/// Whoever starts it: an agent that runs for a job has nobody to ask, what is set for jobs counts for it beside its
/// parent's, and so do its own.
#[test]
fn an_agent_for_a_job_is_a_job_s_whoever_starts_it() {
    let role = AgentRole::Job;
    let mut policies = Policies::new(policy());
    policies.change(None, PolicyChange::Capability(PolicyCapability { role, capability: Capability::Git, decision: Decision::Deny })).unwrap();
    let mut later = policies.clone();
    later.change(None, PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: None })).unwrap();
    later.change(None, PolicyChange::Capability(PolicyCapability { role, capability: Capability::Browser, decision: Decision::Deny })).unwrap();
    for (policies, denied) in [(&policies, Capability::Git), (&later, Capability::Browser)] {
        for parent in [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job] {
            let parent = policies.rights(None, parent, Confinement::None, true).unwrap();
            let mut agent = parent.child(&Starting { for_job: true, ..beginning(policies) }).unwrap();
            for generation in 0..4 {
                assert_eq!(agent.role, AgentRole::Job, "{generation}");
                assert!(agent.is_within(&parent) && agent.is_within(&policies.rights(None, role, Confinement::None, true).unwrap()));
                assert_eq!(agent.capability(denied), Decision::Deny, "{generation}: {:?}", parent.role);
                for command in kinds() {
                    for target in targets(command, &[Reach::OwnSession, Reach::AllLocal]) {
                        let verdict = ask(&agent, command, target);
                        assert_ne!(verdict, Verdict::Ask, "{command} {target:?}: nobody would answer");
                        assert!(!matches!(target.is, Is::Job | Is::JobText { .. }) || matches!(verdict, Verdict::Refuse(_)), "{command}");
                    }
                }
                agent = agent.child(&beginning(policies)).unwrap();
                assert!(agent.set.len() <= 2, "each setting once, however many generations there are");
            }
        }
    }
}

#[test]
fn a_switch_that_is_off_is_named_with_the_rest() {
    let off = Target { off: Some(MemorySetEnabled), ..Target::new(Reach::AllLocal, Is::NewNote { pinned: false }) };
    let Verdict::Refuse(refusal) = ask(&rights(AgentRole::TabAgent), MemoryNote, off) else { panic!() };
    let lift = refusal.lift().unwrap();
    assert_eq!(refusal.code(), ErrorCode::SwitchedOff);
    assert!(matches!(&lift.setting, SettingRef::Switch(switch) if switch.command == MemorySetEnabled));
    let role = AgentRole::TabAgent;
    let also = [PolicyChange::Control(PolicyControl { role, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal })];
    assert_eq!(lift.also, also.map(|change| SettingRef::Policy(PolicySet { change, place: Place::Default(Yes) })));
    // Where nobody can read what the user chose, that is all that is said.
    let mut policies = Policies::new(policy());
    policies.unread.push(Place::Project(project(1)));
    let Verdict::Refuse(refusal) = ask(&policies.rights(Some(&project(1)), role, Confinement::None, true).unwrap(), MemoryNote, off) else { panic!() };
    let anew = PolicyChange::Preset(PolicyPreset { preset: Level::NEW, role: None });
    let lift = refusal.lift().unwrap();
    assert_eq!((&lift.setting, &lift.also[..]), (&SettingRef::Policy(PolicySet { change: anew, place: Place::Project(project(1)) }), &[][..]), "{refusal:?}");
    assert!(refusal.message().contains("can't read"), "{refusal:?}");
    assert_eq!(code(&decide(Asker::Script(&policy()), MemorySearch, &Target { is: Is::Shared, ..off })), Some(ErrorCode::SwitchedOff));
    assert_eq!(code(&decide(Asker::Plugin(PluginCapability::ALL), MemorySearch, &Target { is: Is::Shared, ..off })), Some(ErrorCode::SwitchedOff));
    assert_eq!(decide(Asker::UserHere, MemoryNote, &off), Verdict::Allow);
}

// ---- the rules that no matrix loosens
#[test]
fn a_job_that_can_do_more_than_its_author_asks_except_on_free() {
    let job = |beyond_author| Target::new(Reach::OwnSession, Is::JobText { beyond_author });
    for (level, verdict) in [(Level::Strict, Verdict::Ask), (Level::Balanced, Verdict::Ask), (Level::Free, Verdict::Allow)] {
        for command in [JobCreate, JobSave, JobSetEnabled, JobSetOwner] {
            assert_eq!(ask(&everything(AgentRole::Atlas, level), command, job(true)), verdict);
            assert_eq!(ask(&everything(AgentRole::Atlas, level), command, job(false)), Verdict::Allow);
        }
        assert_eq!(ask(&everything(AgentRole::Atlas, level), MemoryPin, Target::new(Reach::OwnSession, Is::Shared)), verdict);
        // To save a note with a pin is the same as to pin it.
        let note = |pinned| ask(&everything(AgentRole::TabAgent, level), MemoryNote, Target::new(Reach::OwnSession, Is::NewNote { pinned }));
        assert_eq!([true, false].map(note), [verdict.clone(), Verdict::Allow]);
        // It is the same job, whoever writes it.
        assert_eq!([true, false].map(|beyond| decide(Asker::Script(&all_allowed(level)), JobCreate, &job(beyond))), [verdict, Verdict::Allow]);
    }
    assert_eq!([true, false].map(|beyond| decide(Asker::Plugin(PluginCapability::ALL), JobCreate, &job(beyond))), [Verdict::Ask, Verdict::Allow]);
}

/// An agent that ended is told what to do with the prompt with which it goes on. So whoever didn't start it hears what `agent.send` would
/// say, whatever is set; and without a prompt, or of one's own, there is nothing to ask about.
#[test]
fn a_prompt_for_an_agent_that_goes_on_is_a_message_to_it() {
    let goes_on = |started, harmless| Target { harmless, ..Target::new(Reach::SameProject, Is::NewAgent { beside: true, started, other_account: false }) };
    let told = |started| Target::new(Reach::SameProject, Is::Agent { started, taken_over: false, muted: false, other_account: false, atlas: false });
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(move |level| (*role, *level))) {
        for message in [Decision::Deny, Decision::Ask, Decision::Allow] {
            let mut policy = all_allowed(level);
            policy.roles.values_mut().for_each(|own| _ = own.acts.insert(Act::MessageAgent, message));
            let rights = started(&policy, role);
            for own in BOTH {
                let [send, prompt] = [ask(&rights, AgentSend, told(own)), ask(&rights, AgentResume, goes_on(own, false))];
                assert_eq!((code(&prompt), prompt == Verdict::Ask), (code(&send), send == Verdict::Ask), "{role:?} {level:?} {message:?} {own}");
                assert_eq!(ask(&rights, AgentResume, goes_on(own, true)), Verdict::Allow, "{role:?} {level:?} {message:?} {own}");
            }
        }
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
                JobCreate | JobSave | JobTrash | JobSetEnabled | JobSetOwner | JobRun | JobStop | JobPause | JobResume | JobMarkRead | JobFollowUp | ViewJobForm | JobSetPiPath | JobSetLimits
            ) {
                assert_eq!(code(&verdict), Some(ErrorCode::UserOnly), "{command}");
            }
        }
    }
    let about_a_job = CommandName::ALL.iter().copied().filter(|command| row(*command).about == About::Job).collect::<BTreeSet<_>>();
    assert_eq!(about_a_job, BTreeSet::from([JobRun, JobStop, JobPause, JobResume, JobMarkRead, JobTrash]));
    let file = |harmless| Target { harmless, ..Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false }) };
    assert_eq!(BOTH.map(|harmless| code(&ask(&everything(AgentRole::Job, Level::Free), FileTrash, file(harmless)))), [Some(ErrorCode::UserOnly); 2]);
}

#[test]
fn nobody_gets_past_what_confines_them() {
    let confined = |confinement, shell| bounded(everything(AgentRole::Atlas, Level::Free), |it| (it.confinement, it.shell) = (confinement, shell));
    let mut lasting = BTreeSet::new();
    for command in CommandName::ALL.iter().filter(|command| matches!(row(**command).agents, Agents::May { .. })) {
        for target in targets(*command, &[Reach::OwnSession, Reach::SameProject]) {
            let may = |confinement, shell| !matches!(ask(&confined(confinement, shell), *command, target), Verdict::Refuse(_));
            if !may(Confinement::None, true) {
                continue;
            }
            let listed = target.is == Is::App { listed: true };
            // What is about Deckhand as a whole writes outside every session, wherever the core says that it is.
            let near = target.at == Reach::OwnSession && !matches!(target.is, Is::Deckhand | Is::Extent { .. });
            let lasts = !may(Confinement::ReadOnly, true);
            let [sandboxed, without_shell] = match row(*command).effect {
                Effect::None | Effect::Lasts => [true, true],
                Effect::MayStartPrograms if target.harmless => [true, true],
                Effect::Programs | Effect::MayStartPrograms => [listed, false],
                Effect::RunsAgain => [listed, true],
                Effect::Files => [near, true],
            };
            assert_eq!([may(Confinement::Sandboxed, true), may(Confinement::None, false)], [sandboxed, without_shell], "{command} {target:?}: in a sandbox, without a shell");
            assert_eq!(may(Confinement::NotKnown, true), !lasts, "{command} {target:?}: what nobody knows counts as read-only");
            let writes_or_starts = matches!(row(*command).effect, Effect::Files | Effect::Programs | Effect::RunsAgain) || row(*command).effect == Effect::MayStartPrograms && !target.harmless;
            assert!(lasts || !writes_or_starts, "{command} {target:?}: for one that may only read, in its own session too");
            if sandboxed && lasts {
                lasting.insert(*command);
            }
        }
    }
    // What a read-only agent may not, by name, though no program and no file is named: §3.16 C, and v1's own tools.
    let written = [
        ProjectAdd,
        ProjectRename,
        ProjectForgetMissing,
        AtlasSetModel,
        AtlasSetName,
        SettingSet,
        AgentConfigure,
        AgentRuleSet,
        AgentRuleRemove,
        MemoryNote,
        MemoryForget,
        MemoryPin,
        MemoryMove,
        MemoryLog,
        MemoryNap,
        MemoryForgetBlock,
        MemoryUndo,
        MemorySetRetention,
        MemoryLinkProjects,
        SkillWrite,
        SkillScope,
        SkillTrust,
        SkillAdopt,
        SkillGraduate,
        SkillRemove,
        SkillPurge,
        AgentProfileSet,
        AgentProfileCreate,
        AgentProfileClone,
        AgentProfileRemove,
        AgentProfileArchive,
        AgentProfileAdopt,
        AgentProfilePurge,
        LibraryInstructionsSet,
        LibraryInstructionsAdopt,
        LibraryToolActivate,
        LibraryToolPolicy,
        LibraryPromptCreate,
        LibraryTemplateSave,
        LibraryTemplateUnlink,
        LibraryAdoptionRestore,
        LibraryAdoptionPurge,
        LedgerUndo,
        ProposalRestore,
        DockRecipeSave,
        DockRecipeDelete,
        JobSetEnabled,
        JobSetOwner,
        JobPause,
        JobTrash,
        ServiceDelete,
        PluginPropose,
    ];
    let files = |command: &CommandName| matches!(row(*command).effect, Effect::Files | Effect::Programs | Effect::RunsAgain);
    assert_eq!(lasting.iter().copied().filter(|command| !files(command)).collect::<BTreeSet<_>>(), BTreeSet::from(written));
    // The commands that start a program or write a file, by name: a new one has to be looked at.
    let with = |effect| CommandName::ALL.iter().copied().filter(|command| row(*command).effect == effect).collect::<BTreeSet<_>>();
    assert_eq!(with(Effect::MayStartPrograms), BTreeSet::from([PaneSplit, JobSetEnabled]));
    assert_eq!(with(Effect::Programs), BTreeSet::from([ShellOpen, TerminalSendText, AppOpen, SkillVerify, JobRun, JobResume, JobSave, JobCreate, ServiceStart, ServiceRestart]));
    assert_eq!(with(Effect::RunsAgain), BTreeSet::from([AppRestart]));
    // An app that is open runs again for an agent without a shell, as in v1. It opens none, and nothing leads out of a sandbox.
    let on_an_app = |command, confinement, shell, listed| code(&ask(&confined(confinement, shell), command, Target::new(Reach::OwnSession, Is::App { listed })));
    for (confinement, shell, listed, again, opens) in [
        (Confinement::None, true, false, true, true),
        (Confinement::None, false, false, true, false),
        (Confinement::None, false, true, true, false),
        (Confinement::Sandboxed, true, true, true, true),
        (Confinement::Sandboxed, false, true, true, false),
        (Confinement::Sandboxed, true, false, false, false),
        (Confinement::Sandboxed, false, false, false, false),
        (Confinement::ReadOnly, true, true, false, false),
        (Confinement::NotKnown, true, true, false, false),
    ] {
        let is = [AppRestart, AppOpen].map(|command| on_an_app(command, confinement, shell, listed));
        assert_eq!(is, [again, opens].map(|may| (!may).then_some(ErrorCode::UserOnly)), "{confinement:?}, shell: {shell}, listed: {listed}");
    }
    // To switch a job off starts nothing, and is asked about like switching on one that can't do more than its author.
    let job = |harmless| Target { harmless, ..Target::new(Reach::AllLocal, Is::JobText { beyond_author: false }) };
    let sandboxed = |level| bounded(rights_on(level, AgentRole::Atlas), |it| it.confinement = Confinement::Sandboxed);
    assert_eq!([true, false].map(|off| code(&ask(&sandboxed(Level::Balanced), JobSetEnabled, job(off)))), [None, Some(ErrorCode::UserOnly)]);
    assert_eq!([true, false].map(|off| ask(&rights_on(Level::Strict, AgentRole::Atlas), JobSetEnabled, job(off))), [Verdict::Ask, Verdict::Ask]);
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
        MemoryExport,
        LibraryInstructionApply,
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
        // One that ended is no nearer than one that runs, whoever started it and wherever it goes on.
        for (beside, started) in [(false, false), (false, true), (true, false), (true, true)] {
            let other = Target::new(Reach::SameProject, Is::NewAgent { beside, started, other_account: true });
            assert_eq!(ask(&agent, AgentResume, other), ask(&agent, AgentStatus, to(|it| it[3] = true)));
        }
        assert_eq!(code(&ask(&agent, AgentStop, to(|it| (it[0], it[1]) = (true, true)))), Some(ErrorCode::TakenOver));
        assert_eq!(code(&ask(&agent, TabClose, Target::new(Reach::OwnSession, Is::Thing { started: true, taken_over: true }))), Some(ErrorCode::TakenOver));
        // It is still one's own to talk to.
        assert_eq!(ask(&agent, AgentSend, to(|it| (it[0], it[1]) = (true, true))), Verdict::Allow);
        let atlas = ask(&agent, AgentSend, to(|it| it[4] = true));
        assert_eq!(code(&atlas), (*level == Level::Strict).then_some(ErrorCode::NotPermitted), "{level:?}");

        let opened = AgentRights { opens_tabs: false, ..agent.clone() };
        for (beside, expected) in [(true, Some(ErrorCode::UserOnly)), (false, None)] {
            for command in [AgentStart, AgentResume] {
                assert_eq!(code(&ask(&opened, command, Target::new(Reach::OwnSession, Is::NewAgent { beside, started: true, other_account: false }))), expected);
            }
        }
    }
}

#[test]
fn a_grant_answers_a_question_and_nothing_else() {
    use Decision::*;
    let item = |granted| Target::new(Reach::OwnSession, Is::LibraryItem { granted });
    for level in Level::ALL {
        for (capability, act) in Decision::ALL.iter().flat_map(|one| Decision::ALL.iter().map(move |other| (*one, *other))) {
            let agent = started(&same_everywhere(*level, capability, act, Control::Deckhand, Reach::PairedMachines), AgentRole::Atlas);
            let (without, with) = (ask(&agent, SkillWrite, item(false)), ask(&agent, SkillWrite, item(true)));
            match capability.min(act) {
                Ask if *level != Level::Strict => assert_eq!((without, with), (Verdict::Ask, Verdict::Granted)),
                _ => assert_eq!(without, with, "{level:?} {capability:?} {act:?}"),
            }
        }
    }
    // It widens neither what an agent may handle, nor what is the user's.
    let tab = started(&same_everywhere(Level::Balanced, Allow, Allow, Control::OwnWork, Reach::PairedMachines), AgentRole::TabAgent);
    assert_eq!(code(&ask(&tab, SkillPurge, item(true))), Some(ErrorCode::NotPermitted));
    // For a job, to be asked is enough where a grant answers.
    let job = started(&same_everywhere(Level::Balanced, Deny, Ask, Control::Deckhand, Reach::PairedMachines), AgentRole::Job);
    let needed = |granted| {
        let Verdict::Refuse(refusal) = ask(&job, SkillWrite, item(granted)) else { panic!() };
        let lift = refusal.lift().unwrap();
        let SettingRef::Policy(PolicySet { change: PolicyChange::Capability(it), .. }) = &lift.setting else { panic!("{lift:?}") };
        (it.decision == if granted { Ask } else { Allow }, lift.also.len())
    };
    assert_eq!([needed(true), needed(false)], [(true, 0), (true, 1)]);
}

/// §3.16 C: outside its own project only Atlas changes notes, and links are for reading.
#[test]
fn a_link_is_for_reading() {
    let at = |at| Target::new(at, Is::Shared);
    let new = |at| Target::new(at, Is::NewNote { pinned: false });
    let far = [Reach::LinkedProjects, Reach::AllLocal];
    for level in Level::ALL {
        for role in [AgentRole::TabAgent, AgentRole::Job] {
            let mut policy = Policy::preset(*level);
            policy.roles.get_mut(&role).unwrap().reach = Reach::AllLocal;
            let agent = started(&policy, role);
            assert!(far.iter().all(|far| matches!(ask(&agent, MemoryNote, new(*far)), Verdict::Refuse(_))), "{level:?} {role:?}");
            for command in [MemoryForget, MemoryPin] {
                assert!(far.iter().all(|far| matches!(ask(&agent, command, at(*far)), Verdict::Refuse(_))), "{level:?} {role:?}: {command}");
            }
            for command in [MemorySearch, MemoryOpen] {
                assert_eq!(far.map(|far| ask(&agent, command, at(far)) == Verdict::Allow), [true, false], "{level:?} {role:?}: {command}");
            }
        }
        if *level > Level::Strict {
            assert!(far.iter().all(|far| ask(&rights_on(*level, AgentRole::Atlas), MemoryNote, new(*far)) == Verdict::Allow));
        }
    }
}
/// §3.16 G, whatever is set besides: with all of Deckhand to look after, too, and where notes are allowed on Strict.
#[test]
fn only_atlas_opens_a_block_and_on_strict_no_agent_sums_one_up() {
    for (level, role) in Level::ALL.iter().flat_map(|level| AgentRole::ALL.iter().map(move |role| (*level, *role))) {
        let agent = started(&same_everywhere(level, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::AllLocal), role);
        for at in [Reach::OwnSession, Reach::SameProject, Reach::AllLocal] {
            let [block, nap, log] = [MemoryForgetBlock, MemoryNap, MemoryLog].map(|command| code(&ask(&agent, command, Target::new(at, Is::Shared))));
            assert_eq!(block, (role != AgentRole::Atlas).then_some(ErrorCode::UserOnly), "{level:?} {role:?}");
            assert_eq!((nap, log), ((level == Level::Strict).then_some(ErrorCode::NotPermitted), None), "{level:?} {role:?}");
        }
        assert_eq!((offers(Asker::Agent(&agent), MemoryForgetBlock), offers(Asker::Agent(&agent), MemoryNap)), (role == AgentRole::Atlas, level != Level::Strict));
    }
}
fn rights_on(level: Level, role: AgentRole) -> AgentRights {
    started(&Policy::preset(level), role)
}

fn schema() -> Value {
    let schema = fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/v2/protocol.schema.json")).unwrap();
    serde_json::from_str(&schema).unwrap()
}
/// Every type that this part of the schema names, and those that they name.
fn types<'a>(schema: &'a Value, at: &'a Value, seen: &mut BTreeSet<&'a str>) {
    match at {
        Value::Object(fields) => {
            for (name, value) in fields {
                match value.as_str().and_then(|to| to.strip_prefix("#/$defs/")).filter(|_| name == "$ref") {
                    Some(to) if seen.insert(to) => types(schema, &schema["$defs"][to], seen),
                    Some(_) => {}
                    None => types(schema, value, seen),
                }
            }
        }
        Value::Array(all) => all.iter().for_each(|value| types(schema, value, seen)),
        _ => {}
    }
}

/// Reach isn't looked at for a row about the caller itself. So one that names a thing which can be somebody else's is
/// here with its reason, or is about that thing.
#[test]
fn what_is_about_the_caller_names_nothing_of_others() {
    const NAMED: &[(CommandName, &str)] = &[
        (AgentUnwatch, "one that the caller watches itself, whoever that is"),
        (AgentReport, "its own conversation, in the words of its harness"),
        (PanelSet, "the folders of its own subagents, to show in its own panel"),
        (LedgerCheck, "one of the files that Deckhand looks after: without it the answer is about all of them"),
        (PluginAction, "where the plugin's own code is to act, with the plugin's rights"),
        (PluginBarRemove, "a line of its own, wherever that stands: it takes it away also where it doesn't reach any more"),
    ];
    let schema = schema();
    let of_somebody = ["FileArg", "HostPath", "ProjectId", "SessionId", "ConversationId", "TabId", "PaneId", "AgentId", "AgentRef"];
    let mut found = vec![];
    for command in CommandName::ALL.iter().copied().filter(|command| row(*command).about == About::Itself && row(*command).agents != Agents::Never) {
        let arguments = &schema["commands"][command.as_str()]["arguments"];
        assert!(arguments.is_object(), "{command}");
        let mut seen = BTreeSet::new();
        types(&schema, arguments, &mut seen);
        if of_somebody.iter().any(|name| seen.contains(name)) {
            found.push(command);
        }
    }
    assert_eq!(found, NAMED.iter().map(|(command, _)| *command).collect::<Vec<_>>());
    assert!(NAMED.iter().all(|(_, why)| why.len() > 7));
}

/// The fields of a type that have to be there and hold a path of this machine.
fn paths_that_have_to_be_there(name: &str, of: &Value) -> Vec<String> {
    let names_a_path = |field: &Value| {
        let text = field.to_string();
        text.contains("#/$defs/HostPath\"") || text.contains("#/$defs/OnlyHere_")
    };
    let mut found = vec![];
    let mut inside = vec![of];
    while let Some(at) = inside.pop() {
        let required = at.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        found.extend(required.filter(|field| names_a_path(&at["properties"][*field])).map(|field| format!("{name}.{field}")));
        match at {
            Value::Object(fields) => inside.extend(fields.values()),
            Value::Array(all) => inside.extend(all),
            _ => {}
        }
    }
    found
}

/// Whoever isn't at this machine gets no path of it: a `FileArg` can be a handle, and a `HostPath` can be left out. By the
/// types, so that a new view, answer or field is looked at, too.
#[test]
fn no_path_has_to_be_told() {
    const NAMED: &[(&str, &str)] = &[("LinkRow.link", "two paths and nothing else: who may not see them gets no `links`"), ("LinkRow.to", "the same")];
    let schema = schema();
    let told = |commands: &dyn Fn(CommandName) -> bool| {
        let mut seen = BTreeSet::new();
        for command in CommandName::ALL.iter().filter(|command| commands(**command)) {
            types(&schema, &schema["commands"][command.as_str()]["reply"], &mut seen);
        }
        seen
    };
    let needed = |seen: &BTreeSet<&str>| seen.iter().flat_map(|name| paths_that_have_to_be_there(name, &schema["$defs"][*name])).collect::<BTreeSet<_>>();
    let mut seen = told(&|command| {
        let row = row(command);
        // (the answer to one's own request once more: that of the other command)
        (row.users.browser != InBrowser::Never || row.users.elsewhere || row.plugins != Plugins::Never) && command != RequestOutcome
    });
    seen.insert("Views");
    types(&schema, &schema["$defs"]["Views"], &mut seen);
    assert_eq!(needed(&seen), NAMED.iter().map(|(field, _)| field.to_string()).collect());
    assert!(["SkillRow", "FileListReply", "TabRow", "ServiceLogsReply"].iter().all(|name| seen.contains(name)), "{seen:?}");
    // Nor could they send one back.
    let mut sent = BTreeSet::new();
    for command in CommandName::ALL.iter().filter(|command| row(**command).users.browser != InBrowser::Never || row(**command).users.elsewhere) {
        types(&schema, &schema["commands"][command.as_str()]["arguments"], &mut sent);
    }
    assert!(sent.contains("FileArg") && !sent.contains("HostPath"));
    // (and it does find one: at the window the user is always told)
    assert!(needed(&told(&|command| command == SkillAdopt)).contains("AdoptRow.source"));
}

/// Its row is for everybody who sees services. What it runs, where, and what of the environment it gets, `service.list` says
/// of one at a time.
#[test]
fn a_service_s_row_doesnt_say_what_it_runs() {
    let schema = schema();
    let (mut row, mut one) = (BTreeSet::new(), BTreeSet::new());
    types(&schema, &schema["$defs"]["ServiceRow"], &mut row);
    types(&schema, &schema["$defs"]["ServiceListReply"], &mut one);
    let said = ["ServiceSpec", "HostPath", "ServiceText"];
    assert_eq!(said.map(|name| row.contains(name)), [false; 3], "{row:?}");
    assert!(one.contains("ServiceText"));
}

#[test]
fn only_the_user_changes_what_isnt_about_looks() {
    let target = |guarded| Target::new(Reach::AllLocal, Is::Setting { guarded, window: false });
    for level in Level::ALL {
        assert_eq!(ask(&everything(AgentRole::Atlas, *level), SettingSet, target(false)), Verdict::Allow);
        assert_eq!(code(&ask(&everything(AgentRole::Atlas, *level), SettingSet, target(true))), Some(ErrorCode::UserOnly));
    }
    assert_eq!(code(&decide(Asker::Script(&policy()), SettingSet, &target(true))), Some(ErrorCode::UserOnly));
    assert_eq!(code(&decide(Asker::Plugin(PluginCapability::ALL), SettingSet, &target(true))), Some(ErrorCode::UserOnly));
    let looks: Vec<_> = SettingName::ALL.iter().filter(|name| Is::setting(**name) == Is::Setting { guarded: false, window: false }).map(|name| name.as_str()).collect();
    assert_eq!(looks, ["theme", "appearance", "text_size", "terminal_text_size", "reduce_motion", "dim_panes"]);
    for (name, away) in [(SettingName::Notifications, Some(ErrorCode::UserOnly)), (SettingName::AtlasNotifications, Some(ErrorCode::UserOnly)), (SettingName::KeepSessions, None)] {
        let target = Target::new(Reach::AllLocal, Is::setting(name));
        assert_eq!([Asker::UserInBrowser, Asker::UserElsewhere].map(|asker| code(&decide(asker, SettingSet, &target))), [away, away]);
        assert_eq!(decide(Asker::UserHere, SettingSet, &target), Verdict::Allow);
    }
}

/// `agent.configure`, as v1's commands for it: for one project Atlas could choose the flags and the account, too, once the user
/// agreed. Flags with which the harness asks less are asked about whatever is set, and nobody is there to agree for a job.
#[test]
fn what_atlas_chooses_of_a_harness_and_what_the_user_is_always_asked() {
    let of = |kind: &str, place: Value, weakens: bool| {
        let to = serde_json::from_value(json!({ "harness": "claude", "set": { "kind": kind }, "place": place })).unwrap();
        Target::new(Reach::AllLocal, Is::harness_setting(&to, weakens))
    };
    let (everywhere, one_project) = (json!({ "default": true }), json!({ "project": project(1) }));
    let set_to = |level, act| started(&same_everywhere(level, Decision::Allow, act, Control::Deckhand, Reach::AllLocal), AgentRole::Atlas);
    for (kind, for_all, for_one) in [("model", true, true), ("flags", false, true), ("account", false, true), ("fallback", false, false), ("skip_permissions", false, false), ("use", false, false)] {
        for (place, may) in [(&everywhere, for_all), (&one_project, for_one)] {
            let target = of(kind, place.clone(), false);
            let answers = [Decision::Allow, Decision::Ask, Decision::Deny].map(|act| ask(&set_to(Level::Free, act), AgentConfigure, target));
            if may {
                assert_eq!((&answers[..2], code(&answers[2])), (&[Verdict::Allow, Verdict::Ask][..], Some(ErrorCode::NotPermitted)), "{kind} {place}");
            } else {
                assert_eq!(answers.each_ref().map(code), [Some(ErrorCode::UserOnly); 3], "{kind} {place}");
            }
            for weakens in BOTH {
                let target = of(kind, place.clone(), weakens);
                assert_eq!(decide(Asker::UserHere, AgentConfigure, &target), Verdict::Allow, "{kind} {place}");
                let others = [Asker::UserInBrowser, Asker::UserElsewhere, Asker::Script(&all_allowed(Level::Free)), Asker::Plugin(PluginCapability::ALL)];
                assert_eq!(others.map(|asker| code(&decide(asker, AgentConfigure, &target))), [Some(ErrorCode::UserOnly); 4], "{kind} {place}");
            }
        }
    }
    let unasked = of("flags", one_project, true);
    for level in Level::ALL {
        assert_eq!([Decision::Allow, Decision::Ask].map(|act| ask(&set_to(*level, act), AgentConfigure, unasked)), [Verdict::Ask, Verdict::Ask], "{level:?}");
        assert_eq!(code(&ask(&set_to(*level, Decision::Deny), AgentConfigure, unasked)), Some(ErrorCode::NotPermitted));
        assert_eq!(code(&ask(&everything(AgentRole::Job, *level), AgentConfigure, unasked)), Some(ErrorCode::UserOnly));
        assert_eq!(code(&ask(&everything(AgentRole::Atlas, *level), AgentConfigure, of("flags", everywhere.clone(), true))), Some(ErrorCode::UserOnly));
    }
}

/// Every plugin has a store and tells what went wrong in it, whatever it was approved for (§3.10 C). And each may ask what
/// became of its requests, and take them and their questions back.
#[test]
fn a_plugin_has_its_own_without_a_capability() {
    let own: Vec<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).plugins == Plugins::Itself).collect();
    assert_eq!(own, [ConfirmCancel, RequestCancel, RequestOutcome, PluginReport, PluginStore]);
    for command in own {
        assert_eq!(decide(Asker::Plugin(&[]), command, &Target::ITSELF), Verdict::Allow, "{command}");
    }
}

#[test]
fn a_question_is_answered_where_the_command_could_have_come_from() {
    let service = Target::new(Reach::AllLocal, Is::Deckhand);
    assert!(may_answer(Asker::UserHere, ServiceDelete, &service));
    assert!(!may_answer(Asker::UserInBrowser, ServiceDelete, &service));
    assert!(may_answer(Asker::UserInBrowser, Quit, &service));
    assert!(!may_answer(Asker::Agent(&everything(AgentRole::Atlas, Level::Free)), Quit, &service), "an agent never confirms");
    assert!(!may_answer(Asker::Core, Quit, &service));
}

/// Whatever somebody is asked about, the user can say yes to it at the window. Otherwise it waits for nothing.
#[test]
fn a_question_is_one_that_somebody_can_answer() {
    let asks = Level::ALL.iter().map(|level| same_everywhere(*level, Decision::Ask, Decision::Ask, Control::Deckhand, Reach::PairedMachines));
    let asks: Vec<_> = asks.collect();
    let agents: Vec<_> = asks.iter().flat_map(|asks| AgentRole::ALL.iter().map(|role| started(asks, *role))).collect();
    let (mut asked, mut nobody) = (0, BTreeSet::new());
    for command in CommandName::ALL.iter().copied() {
        for target in targets(command, Reach::ALL) {
            let others = [Asker::Plugin(PluginCapability::ALL), Asker::UserInBrowser, Asker::UserElsewhere];
            let mut askers = agents.iter().map(Asker::Agent).chain(asks.iter().map(Asker::Script)).chain(others);
            if askers.any(|asker| decide(asker, command, &target) == Verdict::Ask) {
                asked += 1;
                if !may_answer(Asker::UserHere, command, &target) {
                    nobody.insert(format!("{command} {:?}", target.at));
                }
            }
        }
    }
    assert!(nobody.is_empty() && asked > 1000, "{asked}, and nobody can answer {nobody:?}");
}

/// The token of a question goes to those places of the user that may say yes, and to nobody else, whatever it is about
/// and whatever they were given.
#[test]
fn only_who_may_answer_is_told_the_token() {
    let atlas = everything(AgentRole::Atlas, Level::Free);
    let policy = all_allowed(Level::Free);
    let never = [Asker::Agent(&atlas), Asker::Script(&policy), Asker::Plugin(PluginCapability::ALL), Asker::Sandboxed, Asker::Content, Asker::Core, Asker::Nobody];
    let mut told = [0; 3];
    for command in CommandName::ALL.iter().copied() {
        for target in targets(command, Reach::ALL) {
            let tells = |reader| AcceptToken::told_to(reader, command, &target, Secret::new("a word")).is_some();
            assert!(!never.iter().any(|reader| tells(*reader)), "{command} {target:?}");
            for (told, reader) in told.iter_mut().zip([Asker::UserHere, Asker::UserInBrowser, Asker::UserElsewhere]) {
                assert_eq!(tells(reader), may_answer(reader, command, &target), "{command} {target:?}");
                *told += usize::from(tells(reader));
            }
        }
    }
    assert!(told[0] > told[1] && told[0] > told[2] && told[1] > 0 && told[2] > 0, "{told:?}");
}

/// Nowhere has the user more than at the window: for every command, fact and distance by itself.
#[test]
fn no_place_of_the_user_gets_more_than_the_window() {
    let mut less = 0;
    // (the window says `conversation.resume_copy`, and its core sends this for it)
    let itself = Target::ITSELF;
    let receives = [Asker::UserHere, Asker::UserInBrowser, Asker::UserElsewhere].map(|asker| rank(&decide(asker, ConversationReceiveCopy, &itself)));
    assert_eq!(receives, [0, 0, 2]);
    for command in CommandName::ALL.iter().filter(|command| **command != ConversationReceiveCopy) {
        for target in targets(*command, Reach::ALL) {
            let gets = |asker| rank(&decide(asker, *command, &target));
            let (here, browser, elsewhere) = (gets(Asker::UserHere), gets(Asker::UserInBrowser), gets(Asker::UserElsewhere));
            assert!(here != 1 && browser <= here && elsewhere <= here, "{command} {target:?}");
            less += usize::from(browser < here) + usize::from(elsewhere < here);
            // A forwarded action runs there under the approved plugin's identity, never as the remote user.
            if target.at == Reach::PairedMachines {
                let local = Target { at: Reach::AllLocal, ..target };
                let caller = if *command == PluginAction {
                    assert_eq!(rank(&decide(Asker::UserElsewhere, *command, &local)), 0);
                    Asker::Plugin(&[PluginCapability::Display])
                } else {
                    Asker::UserElsewhere
                };
                let there = decide(caller, *command, &local);
                assert_eq!((here, elsewhere), (rank(&there), 0), "{command} {target:?}");
            }
        }
    }
    assert!(less > 500, "{less}");
}

/// What a command's arguments make the window's alone.
#[test]
fn a_browser_gets_the_narrow_form() {
    let extents: BTreeSet<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).about == About::Extent).collect();
    let library = [LibraryTemplateApply, LibraryTemplateSync];
    assert_eq!(extents, BTreeSet::from([LedgerUndo, GrantCreate, GrantResume, PluginPauseAll, PluginOpen]).union(&BTreeSet::from(library)).copied().collect());
    for command in extents {
        let as_far = |wide| Target::new(Reach::OwnSession, Is::Extent { wide });
        for asker in [Asker::UserInBrowser, Asker::UserElsewhere] {
            assert_eq!(code(&decide(asker, command, &as_far(true))), Some(ErrorCode::UserOnly), "{command}: {asker:?}");
        }
        assert_eq!([true, false].map(|wide| decide(Asker::UserHere, command, &as_far(wide))), [Verdict::Allow, Verdict::Allow]);
        assert_eq!(decide(Asker::UserInBrowser, command, &as_far(false)), Verdict::Allow);
    }
    // In an emergency a browser stops the plugins. That they go on is said at the window.
    let plugins = |paused| Target::new(Reach::OwnSession, Is::all_plugins(paused));
    assert_eq!(decide(Asker::UserInBrowser, PluginPauseAll, &plugins(true)), Verdict::Allow);
    assert_eq!(code(&decide(Asker::UserInBrowser, PluginPauseAll, &plugins(false))), Some(ErrorCode::UserOnly));
}

/// What a browser asks for and the window here agrees to. On another machine it is refused, as at the window.
#[test]
fn a_browser_asks_at_the_window() {
    let asks: Vec<_> = CommandName::ALL.iter().copied().filter(|command| row(*command).users.browser == InBrowser::AsksHere).collect();
    assert_eq!(asks, [WorktreeRemove]);
    let checkout = |at| Target::new(at, Is::Thing { started: false, taken_over: false });
    let here = checkout(Reach::AllLocal);
    assert_eq!([Asker::UserInBrowser, Asker::UserHere].map(|asker| decide(asker, WorktreeRemove, &here)), [Verdict::Ask, Verdict::Allow]);
    assert_eq!([Asker::UserInBrowser, Asker::UserElsewhere, Asker::UserHere].map(|asker| may_answer(asker, WorktreeRemove, &here)), [false, false, true]);
    for asker in [Asker::UserInBrowser, Asker::UserHere] {
        assert_eq!(code(&decide(asker, WorktreeRemove, &checkout(Reach::PairedMachines))), Some(ErrorCode::UserOnly));
    }
}

/// What another machine is asked for: a browser isn't let through to what only windows may.
#[test]
fn from_here_to_another_machine() {
    let there = |is| Target::new(Reach::PairedMachines, is);
    assert_eq!(decide(Asker::UserHere, ServiceLogs, &there(Is::Deckhand)), Verdict::Allow);
    assert_eq!(decide(Asker::UserHere, ServiceLogs, &Target::new(Reach::AllLocal, Is::Deckhand)), Verdict::Allow);
    assert_eq!(decide(Asker::UserElsewhere, ServiceLogs, &Target::new(Reach::AllLocal, Is::Deckhand)), Verdict::Allow);
    assert_ne!(decide(Asker::UserInBrowser, ServiceLogs, &there(Is::Deckhand)), Verdict::Allow);
    assert_ne!(decide(Asker::UserInBrowser, ServiceLogs, &Target::new(Reach::AllLocal, Is::Deckhand)), Verdict::Allow);
    let scripts = all_allowed(Level::Free);
    for asker in [Asker::Script(&scripts), Asker::Plugin(PluginCapability::ALL)] {
        assert_eq!(code(&decide(asker, ServiceLogs, &Target::new(Reach::AllLocal, Is::Deckhand))), Some(ErrorCode::UserOnly), "D10: {asker:?}");
    }
    assert_ne!(decide(Asker::UserHere, PolicySet, &there(Is::Deckhand)), Verdict::Allow);
    let atlas = everything(AgentRole::Atlas, Level::Free);
    assert_eq!(code(&ask(&atlas, ServiceLogs, Target::new(Reach::AllLocal, Is::Deckhand))), Some(ErrorCode::UserOnly), "D10: Atlas cannot read raw service logs");
    for role in AgentRole::ALL {
        assert_eq!(code(&ask(&everything(*role, Level::Free), ServiceLogs, Target::new(Reach::AllLocal, Is::Deckhand))), Some(ErrorCode::UserOnly), "D10: {role:?}");
    }
    for command in [ServiceStart, ServiceList, AtlasSetModel, MemoryRebuild] {
        assert_eq!(matches!(ask(&atlas, command, there(Is::Deckhand)), Verdict::Refuse(_)), command != MemoryRebuild, "{command}");
    }
    let near = started(&same_everywhere(Level::Free, Decision::Allow, Decision::Allow, Control::Deckhand, Reach::AllLocal), AgentRole::Atlas);
    assert_eq!(code(&ask(&near, AgentCapabilities, there(Is::Itself))), Some(ErrorCode::OutOfReach), "what another machine can do isn't its own");
    assert_eq!(ask(&near, AgentCapabilities, Target::ITSELF), Verdict::Allow);
    for asker in [Asker::UserHere, Asker::UserInBrowser] {
        let (there, here) = (decide(asker, ServiceStart, &there(Is::Deckhand)), decide(asker, ServiceStart, &Target::new(Reach::AllLocal, Is::Deckhand)));
        assert_eq!((there == Verdict::Allow, here), (asker == Asker::UserHere, Verdict::Allow), "D10");
    }
    // A job stays on its machine, whatever the preset.
    for level in Level::ALL {
        let shell = there(Is::Thing { started: false, taken_over: false });
        assert_eq!(code(&ask(&rights_on(*level, AgentRole::Job), ShellOpen, shell)), Some(ErrorCode::OutOfReach));
    }
}

// ---- what an agent starts
const PLACES: &[Reach] = Reach::ALL;

fn some_bounds() -> impl Strategy<Value = Bounds> {
    let decision = prop::sample::select(Decision::ALL);
    (
        prop::collection::btree_map(prop::sample::select(Capability::ALL), decision.clone(), 0..10),
        prop::collection::btree_map(prop::sample::select(Act::ALL), decision, 0..13),
        prop::sample::select(Level::ALL),
        prop::sample::select(Control::ALL),
        prop::sample::select(Reach::ALL),
        prop::sample::select(&[Confinement::None, Confinement::Sandboxed, Confinement::ReadOnly, Confinement::NotKnown][..]),
        any::<bool>(),
    )
        .prop_map(|(capabilities, acts, level, control, reach, confinement, shell)| Bounds { level, control, reach, capabilities, acts, confinement, shell })
}
/// Settings that say this for every role.
fn as_policy(to: &Bounds) -> Policy {
    let mut policy = Policy::preset(to.level);
    for own in policy.roles.values_mut() {
        *own = RolePolicy { control: to.control, reach: to.reach, capabilities: to.capabilities.clone(), acts: to.acts.clone() };
    }
    policy
}
/// An agent that got one part from the settings and another from whoever started it.
fn some_rights() -> impl Strategy<Value = AgentRights> {
    (some_bounds(), some_bounds(), prop::sample::select(AgentRole::ALL), any::<bool>()).prop_map(|(bounds, set, role, opens_tabs)| {
        let made = Policies::new(as_policy(&set)).rights(None, role, set.confinement, set.shell).unwrap();
        AgentRights { opens_tabs, bounds, ..made }
    })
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
        parent in some_rights(), there in some_bounds(), asked in prop::option::of(some_bounds()), place in prop::sample::select(PLACES), beside: bool, for_job: bool, command in prop::sample::select(CommandName::ALL), seed: usize,
    ) {
        let policies = Policies::new(as_policy(&there));
        let child = parent.child(&Starting { place, beside, for_job, policies: &policies, project: None, confinement: there.confinement, shell: there.shell, asked: asked.as_ref() });
        prop_assert_eq!(child.is_ok(), place <= parent.reach());
        let Ok(child) = child else { return Ok(()) };
        prop_assert!(child.is_within(&parent), "{child:?}");
        let within = asked.is_none_or(|bounds| child.is_within(&AgentRights { bounds, set: vec![], ..parent.clone() }));
        prop_assert!(within);
        prop_assert!(!(beside && child.opens_tabs));
        prop_assert_eq!(child.role == AgentRole::Job, for_job || parent.role == AgentRole::Job);

        // The same thing, seen from both: from where the parent is, it is as far as the farther of the child's
        // place and what lies between that and the thing. The caller's own things are the other's to look at.
        let all = targets(command, Reach::ALL);
        let from_child = all[seed % all.len()];
        // What is the caller's own is for each its own.
        let at = if from_child.is == Is::Itself { from_child.at } else { seen_from_parent(place, from_child.at) };
        let from_parent = Target { at, ..from_child };
        let near = !matches!(row(command).about, About::Thing | About::App) || from_parent.at == from_child.at || parent.control() >= Control::Workspace;
        // (a job's extra rules are for both, or for the child)
        if near {
            let (child, parent) = (ask(&child, command, from_child), ask(&parent, command, from_parent));
            prop_assert!(rank(&child) <= rank(&parent), "{command} {from_child:?}: the child {child:?}, the parent {parent:?}");
        }
    }

    #[test]
    fn a_visitor_gets_what_both_machines_allow(home in some_rights(), there in some_bounds()) {
        let visitor = home.visiting(&Policies::new(as_policy(&there)));
        prop_assert_eq!(visitor.is_ok(), home.reach() == Reach::PairedMachines && there.reach >= Reach::AllLocal);
        if let Ok(visitor) = visitor {
            prop_assert!(visitor.is_within(&home) && visitor.reach() <= there.reach && visitor.control() <= there.control && visitor.level() <= there.level);
            prop_assert!(visitor.reach() < Reach::PairedMachines, "it doesn't go on from there");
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
    // The settings here say LinkedProjects for whoever is started, too. Over a link that would be the links of links.
    let (tab, policies) = (rights(AgentRole::TabAgent), Policies::new(policy()));
    let started = |place| tab.child(&Starting { place, ..beginning(&policies) }).ok().map(|child| child.reach());
    assert_eq!([Reach::SameProject, Reach::LinkedProjects, Reach::AllLocal].map(started), [Some(Reach::LinkedProjects), Some(Reach::SameProject), None]);
}

/// The settings change while agents run. Worked out again from the top, each has what it would have if it were started
/// now: what the core has to do is said at `AgentRights::child`.
#[test]
fn a_running_agent_follows_the_settings() {
    let asked = Bounds { control: Control::Workspace, ..Bounds::none() };
    let chain = |policies: &Policies| {
        let start = |parent: &AgentRights, place, asked| parent.child(&Starting { place, beside: true, asked, ..beginning(policies) });
        let atlas = policies.rights(None, AgentRole::Atlas, Confinement::None, true).unwrap();
        let child = start(&atlas, Reach::LinkedProjects, Some(&asked))?;
        start(&child, Reach::SameProject, None)
    };
    let mut policies = Policies::new(policy());
    let before = chain(&policies).unwrap();
    let role = AgentRole::TabAgent;
    policies.change(None, PolicyChange::Control(PolicyControl { role, control: Control::Deckhand })).unwrap();
    policies.change(None, PolicyChange::Capability(PolicyCapability { role: AgentRole::Atlas, capability: Capability::Files, decision: Decision::Deny })).unwrap();
    let after = chain(&policies).unwrap();
    assert_eq!((before.control(), after.control()), (Control::OwnWork, Control::Workspace), "more, as far as whoever started it allowed");
    assert_eq!((before.capability(Capability::Files), after.capability(Capability::Files)), (Decision::Allow, Decision::Deny), "never more than whoever started it");
    policies.change(None, PolicyChange::Reach(PolicyReach { role: AgentRole::Atlas, reach: Reach::SameProject })).unwrap();
    assert!(chain(&policies).is_err(), "nobody may start one there any more");
}

/// A job's agent may less than another with the same rights, since nobody is there for it.
#[test]
fn a_job_isnt_an_agent_like_others() {
    let [atlas, tab, job] = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(|role| everything(role, Level::Free));
    assert!(job.is_within(&tab) && job.is_within(&atlas) && tab.is_within(&atlas));
    assert!(!tab.is_within(&job) && !atlas.is_within(&job) && !atlas.is_within(&tab));
}

// ---- the settings themselves
fn project(n: u64) -> ProjectId {
    ProjectId::here(n)
}

/// **What each preset lets whom do, all of it.** Whoever changes a word of this changes what somebody may.
#[test]
fn each_preset_lets_everybody_do_just_this() {
    // On Strict, on Balanced and on Free: `n` they can't, `a` the user is asked first, `y` they do it.
    let acts = "act Atlas a_tabs_agent a_jobs_agent a_script
        close_tab       aaa aaa aaa aaa
        restart_agent   aay aaa aay aaa
        change_settings aay aaa aay aaa
        quit            aaa aaa aaa aaa
        delete          aay aaa aay aaa
        write_files     aay aaa aay yyy
        open_link       aaa aaa aaa aaa
        write_library   ayy aaa ayy aaa
        write_note      nyy nyy nyy nyy
        curate_notes    ayy nyy nyy nyy
        write_skill     nyy nyy nyy nyy
        customise       aay aay aay aay
        message_agent   yyy ayy yyy yyy";
    let capabilities = "capability Atlas a_tabs_agent a_jobs_agent
        app_tabs  yyy yyy yyy
        workspace yyy yyy yyy
        browser   yyy yyy yyy
        agents    yyy yyy yyy
        files     yyy yyy yyy
        git       yyy yyy yyy
        memory    yyy yyy yyy
        library   yyy yyy yyy
        jobs      yyy yyy yyy
        services  yyy yyy nnn";
    let whole = |table: &str, column: usize, level: usize| -> Value {
        let word = |cell: &str| json!(BTreeMap::from([('n', "deny"), ('a', "ask"), ('y', "allow")])[&cell.chars().nth(level).unwrap()]);
        let rows = table.lines().skip(1).map(|line| line.split_whitespace().collect::<Vec<_>>());
        rows.map(|row| (row[0].to_owned(), word(row[column]))).collect::<serde_json::Map<_, _>>().into()
    };
    let roles = [("atlas", "deckhand", "paired_machines"), ("tab_agent", "own_work", "linked_projects"), ("job", "workspace", "all_local")];
    for (n, level) in ["strict", "balanced", "free"].into_iter().enumerate() {
        let role = |(at, (role, control, reach)): (usize, (&str, &str, &str))| {
            (role.to_owned(), json!({ "control": control, "reach": reach, "capabilities": whole(capabilities, at + 1, n), "acts": whole(acts, at + 1, n) }))
        };
        let roles: serde_json::Map<_, _> = roles.into_iter().enumerate().map(role).collect();
        let preset = Policy::preset(serde_json::from_value(json!(level)).unwrap());
        assert_eq!(json!(preset), json!({ "level": level, "roles": roles, "scripts": { "acts": whole(acts, 4, n) } }));
    }
}
#[test]
fn a_role_is_called_by_the_preset_that_it_has() {
    for level in Level::ALL {
        let policy = Policy::preset(*level);
        assert_eq!(policy.level, *level);
        let mut changed = policy.clone();
        changed.roles.get_mut(&AgentRole::Atlas).unwrap().reach = Reach::OwnSession;
        for role in AgentRole::ALL {
            let name = match level {
                Level::Strict => Preset::Strict,
                Level::Balanced => Preset::Balanced,
                Level::Free => Preset::Free,
            };
            assert_eq!(policy.name(*role), name, "no two presets give a role the same");
            assert_eq!(changed.name(*role), if *role == AgentRole::Atlas { Preset::Custom } else { name }, "each role has its own");
        }
        assert_eq!(serde_json::from_value::<Policy>(serde_json::to_value(&policy).unwrap()).unwrap(), policy);
    }
    // A stricter level gives nobody more.
    for role in AgentRole::ALL {
        let of = |level| rights_on(level, *role);
        assert!(of(Level::Strict).is_within(&of(Level::Balanced)) && of(Level::Balanced).is_within(&of(Level::Free)), "{role:?}");
    }
}

#[test]
fn a_projects_choice_wins_and_the_rest_follows() {
    let act = |act, decision| PolicyChange::Act(PolicyAct { role: AgentRole::Atlas, act, decision });
    let decided = |policies: &Policies, at: Option<u64>, act| policies.within(at.map(project).as_ref()).roles[&AgentRole::Atlas].acts[&act];
    let mut policies = Policies::new(policy());
    let one = project(1);
    policies.change(Some(&one), act(Act::Delete, Decision::Deny)).unwrap();
    policies.change(Some(&one), act(Act::Delete, Decision::Allow)).unwrap();
    policies.change(None, act(Act::Delete, Decision::Deny)).unwrap();
    policies.change(None, act(Act::Quit, Decision::Allow)).unwrap();
    assert_eq!(policies.projects[0].changes.len(), 1, "the later replaces the earlier");
    assert_eq!([Some(1), Some(2), None].map(|at| decided(&policies, at, Act::Delete)), [Decision::Allow, Decision::Deny, Decision::Deny]);
    assert_eq!(decided(&policies, Some(1), Act::Quit), Decision::Allow, "what the project left open follows");

    policies.change(Some(&one), PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None })).unwrap();
    assert_eq!(policies.within(Some(&one)), Policy::preset(Level::Strict));
    policies.change(Some(&one), PolicyChange::Follow(PolicyFollow {})).unwrap();
    assert_eq!(policies.within(Some(&one)), policies.everywhere);

    let role = AgentRole::TabAgent;
    for change in [
        PolicyChange::Capability(PolicyCapability { role, capability: Capability::Git, decision: Decision::Ask }),
        PolicyChange::Control(PolicyControl { role, control: Control::Workspace }),
        PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal }),
    ] {
        let before = policies.everywhere.clone();
        policies.change(None, change).unwrap();
        assert_ne!(policies.everywhere, before);
    }
}

/// Whatever was set before, everywhere and in the project: a preset for one role is all that this role has afterwards, and
/// neither another role nor a script nor the level is any different. One for all of them leaves nothing as it was.
#[test]
fn a_preset_sets_anew_all_that_it_covers_and_nothing_else() {
    let (mut kept, mut replaced) = (0, 0);
    for before in mixed(300) {
        for at in [None, Some(project(1)), Some(project(3))] {
            let was = before.within(at.as_ref());
            for (level, role) in Level::ALL.iter().flat_map(|level| AgentRole::ALL.iter().map(move |role| (*level, *role))) {
                let mut after = before.clone();
                after.change(at.as_ref(), PolicyChange::Preset(PolicyPreset { preset: level, role: Some(role) })).unwrap();
                let now = after.within(at.as_ref());
                let mut expected = was.clone();
                expected.roles.insert(role, Policy::preset(level).roles[&role].clone());
                assert_eq!(now, expected, "{at:?}: {role:?} on {level:?}");
                kept += usize::from(was.level != level);
                // (what the project had set of this role went with it)
                if let Some(own) = after.projects.iter().find(|own| Some(own.project) == at) {
                    let of_role = |change: &&PolicyChange| serde_json::to_value(change).unwrap()["role"] == json!(role);
                    assert_eq!(own.changes.iter().filter(of_role).count(), 1, "{:?}", own.changes);
                    replaced += usize::from(before.projects.iter().any(|was| was.project == own.project && was.changes.iter().filter(of_role).count() > 0));
                }
                after.change(at.as_ref(), PolicyChange::Preset(PolicyPreset { preset: level, role: None })).unwrap();
                assert_eq!(after.within(at.as_ref()), Policy::preset(level), "{at:?}");
            }
        }
    }
    assert!(kept > 1000 && replaced > 100, "{kept} {replaced}");
}

#[test]
fn a_refused_change_changes_nothing() {
    let mut policies = Policies::new(policy());
    let script = PolicyChange::Script(PolicyScript { act: Act::Delete, decision: Decision::Allow });
    let one = project(1);
    let before = policies.clone();
    for (at, change) in [(None, PolicyChange::Follow(PolicyFollow {})), (Some(&one), script.clone())] {
        assert!(policies.change(at, change.clone()).is_err(), "{change:?}");
    }
    for text in ["  ", &"x".repeat(201)] {
        assert!(policies.approve(approval(1, text, None), Wall::at(1)).is_err(), "{text}");
    }
    assert!(policies.revoke(&RevokeApproval { approval: 7.into() }).is_err());
    assert_eq!(policies, before);
    policies.change(None, script).unwrap();
    assert_eq!(policies.everywhere.scripts.act(Act::Delete), Decision::Allow);
}

fn approval(n: u64, text: &str, role: Option<AgentRole>) -> Approval {
    let which = role.map_or(OrAll::ALL, |role| OrAll::This(OneRole { role }));
    Approval { project: project(n), text: Line::new(text).unwrap(), which }
}

#[test]
fn a_standing_approval_is_told_and_gives_nothing() {
    let mut policies = Policies::new(policy());
    let before = policies.within(Some(&project(1)));
    for (asked, at) in [(approval(1, "Merge and push without asking", None), 5), (approval(1, "Delete old branches", Some(AgentRole::Atlas)), 6), (approval(2, "Publish", None), 7)] {
        policies.approve(asked, Wall::at(at)).unwrap();
    }
    let told = |policies: &Policies, n, role| policies.standing(&project(n), role).map(|approval| (approval.id, approval.text.to_string(), approval.granted_at)).collect::<Vec<_>>();
    assert_eq!(told(&policies, 1, AgentRole::TabAgent), [(1.into(), "Merge and push without asking".into(), Wall::at(5))]);
    assert_eq!(told(&policies, 1, AgentRole::Atlas).len(), 2);
    assert_eq!(policies.within(Some(&project(1))), before, "no permission comes with it");

    policies.revoke(&RevokeApproval { approval: 1.into() }).unwrap();
    assert_eq!(told(&policies, 1, AgentRole::TabAgent), []);
    for _ in 0..19 {
        policies.approve(approval(1, "More", None), Wall::at(9)).unwrap();
    }
    assert_eq!(policies.approve(approval(1, "One more", None), Wall::at(9)).unwrap_err().code(), ErrorCode::NoRoom);
    policies.check().unwrap();
    policies.next_approval = 3.into();
    assert!(policies.check().is_err(), "an id would be used twice");
}
