use std::{collections::BTreeMap, time::Duration};

use deckhand_policy::{Origin, StartedBy, begins};
use deckhand_protocol::{
    activity::NonEmpty,
    agent::Confinement,
    authority::{Is, Target},
    command::{
        CommandArgs,
        desk::PolicySet,
        library::{
            GrantAction, GrantCreate, GrantGroupState, GrantLasts, GrantList, GrantNarrow, GrantPause, GrantResume, GrantRevoke, GrantRow, GrantState, GrantUndoGroup, GrantsReply, SkillOp,
            SkillReply, SkillStatus, SkillWrite, UndoReply,
        },
    },
    id::GrantId,
    policy::{Act, Capability, Decision, PolicyAct, PolicyCapability, PolicyFollow, PolicyPreset},
    text::{HarnessId, Text},
    which,
};
use serde::de::DeserializeOwned;

use super::*;
use crate::{
    engine::{
        Handle, Outcome, Step,
        command::commands,
        on,
        testing::{Cast, cast, for_agent, for_script, setup},
    },
    ledger::{
        Above, Item, Proposed, change_item, chosen_item, covers,
        grants::{Grant, Who, facts},
        propose,
        testing::says,
        undo_group,
    },
    limits::{GRANT_TARGETS_MAX, GRANTS_MAX, GROUPS_MAX},
    model::{Domain, place::Words, rows::state},
    policy::{
        Policy,
        testing::{check_all, is_on},
    },
    probe::{Looks, Probe},
};

// ---- somebody above, who has skills
state! {
    pub struct Shelf {}
}
#[allow(dead_code, reason = "it tells nothing")]
pub enum News {}
impl Domain for Shelf {
    commands! { SkillWrite GrantUndoGroup }
}
fn item(skill: &str) -> Item {
    Item::new(GrantAction::Skill, skill).unwrap()
}
/// `body`: `a>b` is what the skill's file is to say instead, and `choose` something that is only in the store. `description`: `looks` first, does
/// it `twice`, or in `two files`, the skill's own and one beside it.
impl Handle<Shelf> for SkillWrite {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: covers(cx, &item(&self.skill.to_string())) }))
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        let proposal = propose(
            cx,
            Proposed {
                kind: Line::new("skill").unwrap(),
                summary: Words::new(&format!("Write {}", self.skill)),
                why: None,
                preview: None,
                target: Some(Words::new(&self.skill.to_string())),
                scope: self.scope.clone().unwrap_or(which::OrAll::ALL),
                command: self.clone().into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(SkillReply { skill: self.skill, version: 1, status: SkillStatus::Active, change: None, proposal: Some(proposal) }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        if self.description.as_ref().is_some_and(|it| it.as_str() == "looks") { cx.wait(on::work(Looks("the skill".into())), Looked(self)) } else { writes(cx, self) }
    }
}
fn writes(cx: &mut Cx<'_>, it: SkillWrite) -> Outcome<SkillReply> {
    let (item, body) = (item(&it.skill.to_string()), it.body.clone().unwrap());
    let action = Line::new("saved").unwrap();
    let Some((was, to)) = body.as_str().split_once('>') else {
        let change = chosen(cx, LedgerKind::Skill, action, item.told(), None, |_| probe::a_script("set x -"));
        chosen_item(cx, &item, change)?;
        return Ok(wrote(&it, change).into());
    };
    let new = |text: &str| (text != "-").then(|| New::File(NewFile { text: text.as_bytes().into(), mode: 0o644 }));
    let was = new(was).map_or(Image::Nothing, |new| Image::of_new(&new));
    let mut files = vec![format!("/w/{}", it.skill)];
    if it.description.as_ref().is_some_and(|it| it.as_str() == "two files") {
        files.push(format!("/w/{}.more", it.skill));
    }
    let parts = files.iter().map(|at| Part::Whole { at: Place::new(at).unwrap(), was, to: new(to) }).collect();
    let on = change_item(cx, &item, Change { kind: LedgerKind::Skill, action, summary: None, why: None, parts, is_kept: true })?;
    cx.wait(on, Wrote(it))
}
fn wrote(it: &SkillWrite, change: ChangeId) -> SkillReply {
    SkillReply { skill: it.skill.clone(), version: 1, status: SkillStatus::Active, change: Some(change), proposal: None }
}
#[derive(Debug, Clone, PartialEq)]
struct Looked(SkillWrite);
impl Step for Looked {
    type Came = String;
    type Reply = SkillReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<String, Refusal>) -> Outcome<SkillReply> {
        came?;
        writes(cx, self.0)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Wrote(SkillWrite);
impl Step for Wrote {
    type Came = ChangeId;
    type Reply = SkillReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<SkillReply> {
        let change = came?;
        if self.0.description.as_ref().is_some_and(|it| it.as_str() == "twice") {
            return writes(cx, SkillWrite { description: None, body: Some(Text::new("choose").unwrap()), ..self.0 });
        }
        Ok(wrote(&self.0, change).into())
    }
}
impl Handle<Shelf> for GrantUndoGroup {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        undo_group(cx, self.group)
    }
}
/// `account.agt_1` is the folder of this agent's account, `harness.agt_1` its harness if that isn't pi, `named.work` the folder of the user's
/// account that they call so, and `paired` when the browser was.
const ABOVE: Above = Above {
    whose: |model, agent| {
        let row = |of: &str| model[Probe].row(&format!("{of}.{agent}"));
        Some((row("harness").unwrap_or("pi").parse().unwrap(), row("account").map(|at| Place::new(at).unwrap())))
    },
    account: |model, _, name| model[Probe].row(&format!("named.{name}")).map(|at| Place::new(at).unwrap()),
    paired: |model, _| model[Probe].row("paired").map(|at| Wall::at(at.parse().unwrap())),
};
static CAST: Cast = Cast { is_on, says, at_the_end: check_all, ..cast!(Policy, Ledger, Shelf; ABOVE) };

fn skill(name: &str, body: &str) -> SkillWrite {
    let body = Some(Text::new(body).unwrap());
    SkillWrite { skill: name.parse().unwrap(), op: SkillOp::Update, description: None, body, version: Positive::new(1), hash: None, scope: None, locked: None, evidence: None, why: None }
}
fn first(what: &str, it: SkillWrite) -> SkillWrite {
    SkillWrite { description: Some(Line::new(what).unwrap()), ..it }
}
fn project(n: u64) -> which::Place {
    which::Place::Project(ProjectId::here(n))
}
fn act(role: AgentRole, decision: Decision) -> PolicyChange {
    PolicyChange::Act(PolicyAct { role, act: Act::WriteSkill, decision })
}

/// The user, and agent 1 in project 1, who has to ask before they write a skill.
struct Room {
    desk: Desk,
    user: Someone,
    agent: Someone,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Done,
    Asked,
    Refused(ErrorCode),
}
impl Room {
    fn new() -> Self {
        let mut desk = Desk::of(setup(), &CAST);
        let user = desk.window();
        let agent = who_asks(&mut desk, 1);
        Self { desk, user, agent }
    }
    fn tries<C: CommandArgs + Into<Command>>(&mut self, command: C) -> Result<C::Reply, ErrorCode> {
        self.desk.asks(&mut self.user, command);
        rests(&mut self.desk);
        answered(&mut self.desk, &mut self.user).expect("the user isn't asked").map(|answer| answer.read::<C>().unwrap())
    }
    fn grants(&mut self, lasts: GrantLasts, targets: &[&str]) -> GrantId {
        self.tries(grant("default", targets, lasts)).unwrap().grant
    }
    /// The agent writes it, and nobody says yes.
    fn writes(&mut self, it: SkillWrite) -> End {
        ends(&mut self.desk, &mut self.agent, it)
    }
    fn list(&mut self) -> GrantsReply {
        self.tries(GrantList { ended_too: Some(true) }).unwrap()
    }
    /// The grants and the groups that are listed for whoever doesn't ask for those that are over.
    fn lists(&mut self) -> (Vec<GrantId>, Vec<ChangeId>) {
        let [unsaid, said] = [None, Some(false)].map(|ended_too| self.tries(GrantList { ended_too }).unwrap());
        assert_eq!(unsaid, said);
        (unsaid.grants.into_iter().map(|row| row.grant).collect(), unsaid.groups.into_iter().map(|row| row.group).collect())
    }
    fn grant(&mut self, id: &GrantId) -> GrantRow {
        self.list().grants.into_iter().find(|row| row.grant == *id).expect("it is listed")
    }
    /// Its groups, how each stands and of how many changes it is.
    fn groups(&mut self) -> Vec<(GrantGroupState, u32)> {
        self.list().groups.into_iter().map(|row| (row.state, row.changes)).collect()
    }
    fn undoes(&mut self, group: ChangeId) -> Result<UndoReply, ErrorCode> {
        self.tries(GrantUndoGroup { group })
    }
    /// A core that ended, and the next one with the same people.
    fn restarts(&mut self, how: Ends) {
        self.desk.restart(how);
        is_well(&self.desk);
        self.user = self.desk.window();
        self.agent = self.desk.program(for_agent(1));
    }
}
/// An agent in the project of its number, and the user is asked before it writes a skill there.
fn who_asks(desk: &mut Desk, n: u64) -> Someone {
    let agent = desk.agent(n, Level::Balanced);
    desk.does(|cx| drop(PolicySet { change: act(AgentRole::TabAgent, Decision::Ask), place: project(n) }.run(cx).unwrap()));
    agent
}
fn grant_of(targets: &[&str]) -> GrantCreate {
    grant("default", targets, GrantLasts::Once)
}
fn grant(profile: &str, targets: &[&str], lasts: GrantLasts) -> GrantCreate {
    let targets = NonEmpty::new(targets.iter().map(|it| Line::new(*it).unwrap()).collect()).unwrap();
    GrantCreate { harness: "pi".parse().unwrap(), profile: Line::new(profile).unwrap(), actions: NonEmpty::new(vec![GrantAction::Skill]).unwrap(), targets, lasts }
}
/// What becomes of it. A question stays open, and whoever asked it goes; an agent's ask becomes a proposal.
fn ends(desk: &mut Desk, who: &mut Someone, it: SkillWrite) -> End {
    let request = desk.asks(who, it);
    rests(desk);
    match answered(desk, who) {
        Some(Ok(reply)) => {
            if reply.read::<SkillWrite>().unwrap().proposal.is_some() {
                End::Asked
            } else {
                End::Done
            }
        }
        Some(Err(why)) => End::Refused(why),
        None => {
            desk.asks(who, RequestCancel { request });
            desk.hears(who);
            End::Asked
        }
    }
}
fn groups_of(desk: &Desk) -> Vec<Option<ChangeId>> {
    changes(desk).into_iter().filter(|(_, row)| row.kind == LedgerKind::Skill).map(|(_, row)| row.group).collect()
}

// ---- whether one answers

/// Without a grant the user is asked, with one they aren't. It answers no other question, and never says yes where the user said no.
#[test]
fn a_grant_answers_a_question_and_nothing_else() {
    let mut room = Room::new();
    assert_eq!(room.writes(skill("tidy", "->a")), End::Asked);
    let id = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    assert_eq!(room.writes(skill("tidy", "->a")), End::Done);
    assert_eq!(room.writes(skill("other", "->a")), End::Asked);
    assert_eq!((text(&room.desk, "/w/tidy"), text(&room.desk, "/w/other")), ("a".into(), "-".into()));
    assert!(room.grant(&id).last_used.is_some());
    // The user said no to it, or wants to see each one.
    for (change, end) in [
        (act(AgentRole::TabAgent, Decision::Deny), End::Refused(ErrorCode::NotPermitted)),
        (act(AgentRole::TabAgent, Decision::Ask), End::Done),
        (PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None }), End::Refused(ErrorCode::NotPermitted)),
        (act(AgentRole::TabAgent, Decision::Ask), End::Asked),
    ] {
        room.tries(PolicySet { change, place: project(1) }).unwrap();
        let now = text(&room.desk, "/w/tidy");
        assert_eq!(room.writes(skill("tidy", &format!("{now}>b"))), end);
    }
    // Where the user is asked nothing, no grant is used.
    room.tries(PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: None }), place: project(1) }).unwrap();
    let used = room.grant(&id).last_used;
    room.desk.later(Duration::from_secs(5));
    assert_eq!(room.writes(skill("tidy", "b>c")), End::Done);
    assert_eq!((room.grant(&id).last_used, groups_of(&room.desk).pop().unwrap()), (used, None));
}
/// An agent is its harness and the folder of its account, whatever that is called. Everybody without one has the default account, so that is
/// somebody only within a project.
#[test]
fn a_grant_is_for_one_account_and_the_default_one_only_within_a_project() {
    let mut room = Room::new();
    let mut other = who_asks(&mut room.desk, 2);
    room.desk.does(|cx| {
        ["named.work /home/ada/.pi-work", "named.home /home/ada/.pi-home", "named.again /home/ada/.pi-work"]
            .map(|it| it.split_once(' ').unwrap())
            .iter()
            .for_each(|(key, at)| cx.model[Probe].set(key, at))
    });
    let is = |room: &mut Room, key: &str, value: Option<&str>| {
        room.desk.does(|cx| match value {
            Some(value) => cx.model[Probe].set(key, value),
            None => probe::does(cx, &format!("unset {key}")),
        });
    };
    let it = || skill("tidy", "choose");
    room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    assert_eq!((room.writes(it()), ends(&mut room.desk, &mut other, it())), (End::Done, End::Asked), "only in that project");
    for (key, value) in [("account.agt_1", "/home/ada/.pi-work"), ("harness.agt_1", "claude")] {
        is(&mut room, key, Some(value));
        assert_eq!(room.writes(it()), End::Asked, "{key}");
        is(&mut room, key, None);
    }
    // One for an account of the user's own holds in every project, for whoever has that folder.
    room.tries(grant("work", &["skill:other"], GrantLasts::UntilRevoked)).unwrap();
    let it = || skill("other", "choose");
    for (account, end) in [(None, End::Asked), (Some("/home/ada/.pi-home"), End::Asked), (Some("/home/ada/other/.pi-work"), End::Asked), (Some("/home/ada/.pi-work"), End::Done)] {
        is(&mut room, "account.agt_1", account);
        is(&mut room, "account.agt_2", account);
        assert_eq!((room.writes(it()), ends(&mut room.desk, &mut other, it())), (end, end), "{account:?}");
    }
    // It is the folder that counts and not the name: another name for that is the same grant, and the name can become another account's.
    let id = room.tries(grant("work", &["skill:other"], GrantLasts::UntilRevoked)).unwrap().grant;
    assert_eq!(room.tries(grant("again", &["skill:other"], GrantLasts::UntilRevoked)).unwrap().grant, id);
    is(&mut room, "named.work", Some("/home/ada/.pi-home"));
    is(&mut room, "account.agt_1", Some("/home/ada/.pi-home"));
    assert_eq!(room.writes(it()), End::Asked);
}
/// `schema/smt/safety_dial.json`, that the proofs of `tests/formal` read: each grant there is one here, seen by whoever asks, and answers
/// as the file has it.
#[test]
fn what_the_proofs_read_of_each_grant_is_what_it_answers() {
    let dial = dial();
    let mut looked = [0; 2];
    let mut room = Room::new();
    let epoch = room.user.epoch;
    let done = room.desk.tries(|cx| -> Result<(), Refusal> {
        let ids: Vec<RequestId> = [1, 2].map(|seq| RequestId { epoch, client: 77, seq: seq.into() }).into();
        let (id, change) = (GrantId::named("a").unwrap(), "chg_1");
        for case in dial["grants"].as_array().unwrap() {
            let of = |fact: &str| case[fact].as_bool().unwrap();
            let folder = |is: bool| Place::new(if is { "/home/ada/.pi-work" } else { "/home/ada/.pi-home" }).unwrap();
            let (state, taken, place) = (case["state"].as_str().unwrap(), case["taken"].as_str().unwrap(), case["place"].as_str().unwrap());
            let mut row = serde_json::json!({ "harness": "pi", "items": ["skill:tidy"], "lasts": "once", "state": state, "created": 0 });
            if !of("default_account") {
                row["account"] = serde_json::json!({ "name": "work", "folder": folder(true) });
            }
            if let Some(project) = [("here", "prj_1"), ("elsewhere", "prj_2")].iter().find(|it| it.0 == place) {
                row["projects"] = serde_json::json!([project.1]);
            }
            let taker = ["by_this_request", "by_another"].iter().position(|it| *it == taken).map(|n| ids[n]);
            if taker.is_some() {
                row["taken"] = serde_json::json!(change);
            }
            let grant: Grant = serde_json::from_value(row).unwrap();
            cx.model[Ledger].takers.remove(&id);
            if let Some(taker) = taker {
                cx.model[Ledger].takers.insert(id.clone(), taker);
            }
            // (whoever isn't of its account has another harness, or another folder)
            for other in ["harness", "folder"] {
                let is_same = of("same_account");
                let harness: HarnessId = if is_same || other == "folder" { "pi" } else { "claude" }.parse().unwrap();
                let account = if of("default_account") { (!is_same && other == "folder").then(|| folder(false)) } else { Some(folder(is_same || other == "harness")) };
                let who = Who { request: Some(ids[0]), harness, account, project: Some(ProjectId::here(1)) };
                let it = facts(cx.model, (&id, &grant), &who, &item(if of("names_it") { "tidy" } else { "other" }));
                assert_eq!(it.answers(), of("answers"), "{case}");
                looked[usize::from(it.answers())] += 1;
            }
        }
        // (none of them is one that the user made)
        Err(Refusal::new(ErrorCode::NotNow, "It was a test."))
    });
    assert_eq!((done.unwrap_err().code(), looked), (ErrorCode::NotNow, [2 * 423, 2 * 9]));
}
/// The same for what an agent hears, whatever is set for them: from the gate, without a grant and with one.
#[test]
fn what_the_proofs_read_of_an_agent_with_a_grant_is_what_they_hear() {
    fn is<T: DeserializeOwned>(word: &serde_json::Value) -> T {
        serde_json::from_value(word.clone()).unwrap()
    }
    let dial = dial();
    let cases = dial["granted"].as_array().unwrap();
    assert_eq!(cases.len(), 81);
    let mut heard = BTreeMap::<_, u32>::new();
    // (few in one core: every change there works out anew what follows for everybody)
    for some in cases.chunks(9) {
        let mut room = Room::new();
        for (n, case) in (11..).zip(some) {
            let role = is(&case["role"]);
            let set = [
                PolicyChange::Preset(PolicyPreset { preset: is(&case["level"]), role: None }),
                PolicyChange::Capability(PolicyCapability { role, capability: Capability::Library, decision: is(&case["area"]) }),
                act(role, is(&case["act"])),
            ];
            room.desk.does(|cx| {
                set.into_iter().for_each(|change| drop(PolicySet { change, place: project(n) }.run(cx).unwrap()));
                begins(cx, AgentId::here(n), Origin::new(StartedBy::User { role, asked: None }, Some(ProjectId::here(n)), Confinement::None, true)).unwrap();
            });
            let mut token = for_agent(n);
            token.caller = deckhand_protocol::caller::Caller::Agent { agent: AgentId::here(n), role };
            let mut agent = room.desk.program(token);
            let mut hears = |room: &mut Room| match ends(&mut room.desk, &mut agent, skill("tidy", "choose")) {
                End::Refused(_) => "refuse",
                End::Asked => "ask",
                End::Done if changes(&room.desk).pop().unwrap().1.group.is_some() => "granted",
                End::Done => "allow",
            };
            let without = hears(&mut room);
            room.grants(GrantLasts::UntilRevoked, &["skill:tidy", &format!("project:prj_{n}")]);
            let with = hears(&mut room);
            assert_eq!((without, with), (case["without"].as_str().unwrap(), case["with"].as_str().unwrap()), "{case}");
            *heard.entry(with).or_default() += 1;
        }
    }
    assert_eq!(heard.len(), 4, "{heard:?}");
}
fn dial() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../../schema/smt/safety_dial.json")).unwrap()
}

// ---- who gives one, and what

#[test]
pub fn a_grant_says_whom_and_what_it_is_for() {
    let mut room = Room::new();
    let mut tries = |profile: &str, actions: &[GrantAction], targets: &[&str]| {
        let it = GrantCreate { actions: NonEmpty::new(actions.to_vec()).unwrap(), ..grant(profile, targets, GrantLasts::Once) };
        room.tries(it).map(drop)
    };
    use ErrorCode::{BadArguments, NotFound, TooLarge};
    let one = [GrantAction::Skill];
    for (profile, actions, targets, why) in [
        ("default", &one[..], &["project:prj_1"][..], BadArguments),
        ("default", &one, &["skill:tidy"], BadArguments),
        ("nobodys", &one, &["skill:tidy"], NotFound),
        ("default", &one, &["skill:tidy", "project:here"], BadArguments),
        ("default", &one, &["skill:", "project:prj_1"], BadArguments),
        ("default", &one, &["skill:../tidy", "project:prj_1"], BadArguments),
        ("default", &one, &["skill:tidy or any", "project:prj_1"], BadArguments),
        ("default", &one, &["skills:tidy", "project:prj_1"], BadArguments),
        ("default", &one, &["tidy", "project:prj_1"], BadArguments),
        ("default", &one, &["theme:dark", "project:prj_1"], BadArguments),
        ("default", &one, &["skill:tidy", "theme:dark", "project:prj_1"], BadArguments),
        ("default", &[GrantAction::Skill, GrantAction::Theme], &["skill:tidy", "project:prj_1"], BadArguments),
    ] {
        assert_eq!(tries(profile, actions, targets), Err(why), "{profile} {actions:?} {targets:?}");
    }
    let many = |count: usize| (1..count).map(|n| format!("skill:s{n}")).chain(["project:prj_1".into()]).collect::<Vec<_>>();
    for (count, end) in [(GRANT_TARGETS_MAX, Ok(())), (GRANT_TARGETS_MAX + 1, Err(TooLarge))] {
        let named = many(count);
        assert_eq!(tries("default", &one, &named.iter().map(String::as_str).collect::<Vec<_>>()), end, "{count}");
    }
    assert_eq!(tries("default", &[GrantAction::Skill, GrantAction::Theme], &["theme:dark", "skill:tidy", "project:prj_1"]), Ok(()));
    // What it says is what the user hears of it.
    let row = room.list().grants.pop().unwrap();
    assert_eq!((row.profile.as_str(), row.actions), ("default", vec![GrantAction::Theme, GrantAction::Skill]));
    assert_eq!(row.targets.iter().map(Line::as_str).collect::<Vec<_>>(), ["theme:dark", "skill:tidy", "project:prj_1"]);
}
/// Whoever gives the same again has the one that there is, as long as it answers.
#[test]
fn the_same_grant_again_is_the_same() {
    let mut room = Room::new();
    let named = ["skill:tidy", "skill:other", "project:prj_1"];
    let id = room.grants(GrantLasts::UntilRevoked, &named);
    assert_eq!(room.grants(GrantLasts::UntilRevoked, &["project:prj_1", "skill:other", "skill:tidy", "skill:tidy"]), id);
    let others = [room.grants(GrantLasts::Session, &named), room.grants(GrantLasts::UntilRevoked, &named[1..])];
    assert!(!others.contains(&id) && others[0] != others[1]);
    // One that is held or over isn't given anew by that: only `grant.resume` does it, and says so.
    room.tries(GrantPause { grant: id.clone() }).unwrap();
    let next = room.grants(GrantLasts::UntilRevoked, &named);
    assert_eq!((room.grant(&id).state, next != id), (GrantState::Paused, true));
    room.tries(GrantRevoke { grant: next.clone() }).unwrap();
    assert_ne!(room.grants(GrantLasts::UntilRevoked, &named), next);
}
/// Nobody but the user gives, lets go on, narrows or takes back, however free they are.
#[test]
fn only_the_user_has_to_do_with_grants() {
    let mut room = Room::new();
    let id = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    let others = [room.desk.agent(3, Level::Free), room.desk.program(for_script()), room.desk.plugin("clock", &[]), room.desk.pairs(crate::engine::testing::a_machine()).unwrap()];
    for mut who in others {
        let all: [Command; 7] = [
            GrantUndoGroup { group: "chg_1".parse().unwrap() }.into(),
            grant("default", &["skill:tidy", "project:prj_3"], GrantLasts::Once).into(),
            GrantResume { grant: id.clone() }.into(),
            GrantPause { grant: id.clone() }.into(),
            GrantRevoke { grant: id.clone() }.into(),
            GrantNarrow { grant: id.clone(), actions: None, targets: None }.into(),
            GrantList { ended_too: None }.into(),
        ];
        for command in all {
            let name = command.name();
            room.desk.asks(&mut who, command);
            assert!(matches!(answered(&mut room.desk, &mut who), Some(Err(_))), "{name} by {:?}", who.welcome.caller);
        }
    }
    let row = room.grant(&id);
    assert_eq!((row.state, room.list().grants.len()), (GrantState::Active, 1));
}
/// Somebody else can have the phone by then. What takes something away it can always do.
#[test]
pub fn a_browser_gives_only_just_after_it_was_paired() {
    let mut room = Room::new();
    let id = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    let mut browser = room.desk.browser();
    let mut now = 0;
    room.desk.does(|cx| now = cx.now().wall.ms());
    // (ten minutes, as the user is told)
    let late = 600_000;
    for (paired, is_let) in [(Some(now), true), (Some(now - late), true), (Some(now - late - 1), false), (Some(now + 1_000), false), (None, false)] {
        room.desk.does(|cx| match paired {
            Some(at) => cx.model[Probe].set("paired", &at.to_string()),
            None => probe::does(cx, "unset paired"),
        });
        let all: [Command; 4] = [
            grant("default", &["skill:tidy", "project:prj_1"], GrantLasts::Session).into(),
            GrantPause { grant: id.clone() }.into(),
            GrantResume { grant: id.clone() }.into(),
            GrantNarrow { grant: id.clone(), actions: None, targets: None }.into(),
        ];
        for (n, command) in all.into_iter().enumerate() {
            room.desk.asks(&mut browser, command);
            let is_done = answered(&mut room.desk, &mut browser).is_some_and(|it| it.is_ok());
            assert_eq!(is_done, is_let || n % 2 == 1, "{paired:?} {n}");
        }
    }
}
/// Those that are over go first, the oldest of them. One that still counts never goes for another.
#[test]
pub fn of_too_many_grants_the_oldest_that_is_over_goes() {
    let mut room = Room::new();
    let ids: Vec<_> = (0..GRANTS_MAX).map(|n| room.grants(GrantLasts::Session, &[&format!("skill:s{n}"), "project:prj_1"])).collect();
    let one_more = || grant("default", &["skill:more", "project:prj_1"], GrantLasts::Session);
    assert_eq!(room.tries(one_more()), Err(ErrorCode::NoRoom));
    for n in [7, 3] {
        room.tries(GrantRevoke { grant: ids[n].clone() }).unwrap();
    }
    room.tries(GrantPause { grant: ids[0].clone() }).unwrap();
    room.tries(one_more()).unwrap();
    let left: Vec<_> = room.list().grants.into_iter().map(|row| row.grant).collect();
    assert_eq!(ids.iter().filter(|id| !left.contains(id)).collect::<Vec<_>>(), [&ids[3]]);
}

// ---- for how long

/// It is for one change: the next one is asked for again, also by the same request.
#[test]
fn one_for_one_time_answers_once() {
    let mut room = Room::new();
    let id = room.grants(GrantLasts::Once, &["skill:tidy", "project:prj_1"]);
    assert_eq!(room.lists().0, std::slice::from_ref(&id));
    assert_eq!(room.writes(first("looks", skill("tidy", "->a"))), End::Done);
    assert_eq!((room.grant(&id).state, room.lists().0), (GrantState::Used, vec![]));
    assert_eq!(room.writes(skill("tidy", "a>b")), End::Asked);
    for command in [GrantResume { grant: id.clone() }.into(), Command::from(GrantRevoke { grant: id.clone() })] {
        room.desk.asks(&mut room.user, command);
        assert_eq!(answered(&mut room.desk, &mut room.user), Some(Err(ErrorCode::AlreadyDone)));
    }
    assert_eq!(room.grant(&id).state, GrantState::Used);

    room.grants(GrantLasts::Once, &["skill:tidy", "project:prj_1"]);
    assert_eq!(room.writes(first("twice", skill("tidy", "a>b"))), End::Refused(ErrorCode::Stale));
    assert_eq!(text(&room.desk, "/w/tidy"), "b");
}
/// Two that both saw it. The one that begins its change first has it, and the other one is asked anew: before it writes anything.
#[test]
fn of_two_that_see_one_for_one_time_one_has_it() {
    for is_first in [true, false] {
        let mut room = Room::new();
        let mut other = room.desk.program(for_agent(1));
        room.grants(GrantLasts::Once, &["skill:tidy", "skill:other", "project:prj_1"]);
        room.desk.asks(&mut room.agent, first("looks", skill("tidy", "->a")));
        room.desk.asks(&mut other, first("looks", skill("other", "->a")));
        let mut slots: Vec<_> = room.desk.there.0.borrow().jobs.keys().copied().collect();
        if !is_first {
            slots.reverse();
        }
        for slot in slots {
            room.desk.works_in(slot, false);
        }
        rests(&mut room.desk);
        let texts = [text(&room.desk, "/w/tidy"), text(&room.desk, "/w/other")];
        assert_eq!(texts, if is_first { ["a", "-"] } else { ["-", "a"] });
        let (one, two) = (answered(&mut room.desk, &mut room.agent), answered(&mut room.desk, &mut other));
        let (had, had_not) = if is_first { (one, two) } else { (two, one) };
        assert!(had.is_some_and(|it| it.is_ok()), "{is_first}");
        // (nobody is asked of what has begun: it says that it isn't granted any more. Sent anew, the user is asked)
        assert_eq!(had_not, Some(Err(ErrorCode::Stale)), "{is_first}");
        assert_eq!(room.writes(skill("more", "->a")), End::Asked);
    }
}
/// A change under it that couldn't begin, or that went back whole, hasn't used it. Unless the user took it away meanwhile: that stays so.
#[test]
fn one_for_one_time_comes_back_with_its_change() {
    // (what the skill says now isn't what the agent believes; a worker can't write it; the core is killed with the text written)
    for how in ["not as it was", "breaks", "killed", "power cut"] {
        for meanwhile in ["", "revoked", "paused", "narrowed"] {
            let case = format!("{how}, {meanwhile}");
            let mut room = Room::new();
            let id = room.grants(GrantLasts::Once, &["skill:tidy", "skill:other", "project:prj_1"]);
            puts(&room.desk, "/w/tidy", "a");
            room.desk.asks(&mut room.agent, skill("tidy", if how == "not as it was" { "x>b" } else { "a>b" }));
            // (somebody has it, so the other agent isn't granted and proposes instead)
            let mut other = room.desk.program(for_agent(1));
            room.desk.asks(&mut other, skill("other", "choose"));
            let reply = answered(&mut room.desk, &mut other).expect("proposed immediately").expect("proposal recorded").read::<SkillWrite>().unwrap();
            assert!(reply.proposal.is_some() && reply.change.is_none(), "{case}");
            assert!(room.desk.question(&mut room.user).is_none(), "{case}");
            assert_eq!(room.listed_now(&id), GrantState::Used, "{case}");
            if how != "not as it was" {
                room.desk.works("Prepare");
                assert_eq!(room.listed_now(&id), GrantState::Used, "{case}");
            }
            let grant = id.clone();
            match meanwhile {
                "revoked" => room.tries_now(GrantRevoke { grant }),
                "paused" => room.tries_now(GrantPause { grant }),
                "narrowed" => room.tries_now(GrantNarrow { grant, actions: None, targets: NonEmpty::new(vec![Line::new("skill:other").unwrap(), Line::new("project:prj_1").unwrap()]) }),
                _ => {}
            }
            match how {
                "breaks" => room.desk.there.0.borrow().files.has_room(Some(0)),
                "killed" => room.restarts(Ends::Killed),
                "power cut" => room.restarts(Ends::PowerCut),
                _ => {}
            }
            rests(&mut room.desk);
            is_well(&room.desk);
            room.desk.there.0.borrow().files.has_room(None);
            // (the next core tells nobody of the last one)
            if !["killed", "power cut"].contains(&how) {
                assert!(answered(&mut room.desk, &mut room.agent).is_some_and(|it| it.is_err()), "{case}");
            }
            assert_eq!(text(&room.desk, "/w/tidy"), "a", "{case}");
            let (row, end) = (room.grant(&id), room.writes(skill("tidy", "a>c")));
            let expected = match meanwhile {
                "revoked" => (GrantState::Revoked, End::Asked),
                "paused" => (GrantState::Paused, End::Asked),
                "narrowed" => (GrantState::Active, End::Asked),
                _ => (GrantState::Active, End::Done),
            };
            assert_eq!((row.state, end), expected, "{case}");
        }
    }
}
/// A change goes by the grant under which it was begun. If the user takes that away before all of it is written, nothing of it stays, whatever
/// else would let it by then: another grant, one that they gave instead, or that they aren't asked any more. That is for the next change.
#[test]
fn a_change_goes_by_its_own_grant_and_by_no_other() {
    for (takes, now, then) in ["revoked", "paused", "narrowed"]
        .into_iter()
        .flat_map(|takes| ["is looked at", "waits for its place", "is half written"].map(|now| (takes, now)))
        .flat_map(|(takes, now)| ["another", "one instead", "free"].map(|then| (takes, now, then)))
    {
        let case = format!("{takes} while it {now}, and then {then}");
        let mut room = Room::new();
        let its_own = room.grants(GrantLasts::Once, &["skill:tidy", "skill:other", "project:prj_1"]);
        room.desk.later(Duration::from_secs(1));
        let again = ["skill:tidy", "skill:more", "project:prj_1"];
        let mut others = (then == "another").then(|| room.grants(GrantLasts::Once, &again));
        // (of one file nothing at all is written. Of two the first one goes back)
        let it = || if now == "is half written" { first("two files", skill("tidy", "->a")) } else { skill("tidy", "->a") };
        room.desk.asks(&mut room.agent, it());
        if now == "waits for its place" {
            let mut other = room.desk.agent(9, Level::Free);
            for n in 0..6 {
                room.desk.runs(&mut other, &format!("change /w/{n}:->x"));
            }
        }
        if now != "is looked at" {
            room.desk.works("Prepare(");
            assert_eq!(room.desk.is_at_work("Act("), now == "is half written", "{case}");
        }
        assert_eq!(room.listed_now(&its_own), GrantState::Used, "{case}");
        let grant = its_own.clone();
        match takes {
            "revoked" => room.tries_now(GrantRevoke { grant }),
            "paused" => room.tries_now(GrantPause { grant }),
            _ => room.tries_now(GrantNarrow { grant, actions: None, targets: NonEmpty::new(vec![Line::new("skill:other").unwrap(), Line::new("project:prj_1").unwrap()]) }),
        }
        match then {
            "one instead" => {
                room.desk.asks(&mut room.user, grant_of(&again));
                others = Some(answered(&mut room.desk, &mut room.user).unwrap().unwrap().read::<GrantCreate>().unwrap().grant);
            }
            "free" => room.tries_now(PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: None }), place: project(1) }),
            _ => {}
        }
        if now == "is looked at" {
            room.desk.works("Prepare(");
            assert!(groups_of(&room.desk).is_empty(), "{case}: it isn't even written down");
        }
        rests(&mut room.desk);
        let files = |room: &Room| ["/w/tidy", "/w/tidy.more"].map(|at| text(&room.desk, at));
        assert_eq!((answered(&mut room.desk, &mut room.agent), files(&room)), (Some(Err(ErrorCode::Stale)), ["-".into(), "-".into()]), "{case}");
        let state = if takes == "revoked" {
            GrantState::Revoked
        } else if takes == "paused" {
            GrantState::Paused
        } else {
            GrantState::Active
        };
        let is = room.grant(&its_own);
        assert_eq!((is.state, is.last_used, room.groups()), (state, None, vec![]), "{case}");
        assert!(others.iter().all(|other| room.listed_now(other) == GrantState::Active), "{case}");
        // The other one is there for one change, and that is in a group of its own.
        assert_eq!((room.writes(it()), files(&room)), (End::Done, ["a".into(), if now == "is half written" { "a" } else { "-" }.into()]), "{case}");
        let groups: Vec<_> = room.list().groups.into_iter().map(|row| row.grant).collect();
        assert_eq!(groups, others.iter().cloned().collect::<Vec<_>>(), "{case}");
        assert_eq!(room.writes(skill("tidy", "a>b")), if then == "free" { End::Done } else { End::Asked }, "{case}");
    }
}
/// A write begun under Allow never borrows an available Once grant if policy tightens to Ask during preparation.
#[test]
fn an_unbound_write_never_borrows_a_grant_when_policy_tightens() {
    let mut room = Room::new();
    let once = room.grants(GrantLasts::Once, &["skill:tidy", "project:prj_1"]);
    room.tries_now(PolicySet { change: act(AgentRole::TabAgent, Decision::Allow), place: project(1) });
    room.desk.asks(&mut room.agent, skill("tidy", "->a"));
    assert_eq!(room.listed_now(&once), GrantState::Active);
    room.tries_now(PolicySet { change: act(AgentRole::TabAgent, Decision::Ask), place: project(1) });
    room.desk.works("Prepare(");
    rests(&mut room.desk);
    assert_eq!((answered(&mut room.desk, &mut room.agent), text(&room.desk, "/w/tidy")), (Some(Err(ErrorCode::Stale)), "-".into()));
    assert_eq!((room.grant(&once).state, room.grant(&once).last_used, room.groups()), (GrantState::Active, None, vec![]));
    // The untouched Once grant answers exactly one subsequent write.
    assert_eq!((room.writes(skill("tidy", "->a")), text(&room.desk, "/w/tidy")), (End::Done, "a".into()));
    assert_eq!(room.grant(&once).state, GrantState::Used);
    assert_eq!(room.writes(skill("tidy", "a>b")), End::Asked);
}
/// What the user takes away counts at once: also for an agent that has begun, before it writes.
#[test]
fn whoever_has_begun_is_asked_again_once_it_was_taken_away() {
    // (it still looks, or the change has begun and a worker looks for that)
    for (takes, is_looking) in ["revoked", "paused", "narrowed"].into_iter().flat_map(|takes| [(takes, true), (takes, false)]) {
        let mut room = Room::new();
        let grant = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "skill:other", "project:prj_1"]);
        let it = skill("tidy", "->a");
        room.desk.asks(&mut room.agent, if is_looking { first("looks", it) } else { it });
        assert!(answered(&mut room.desk, &mut room.agent).is_none());
        match takes {
            "revoked" => room.tries_now(GrantRevoke { grant }),
            "paused" => room.tries_now(GrantPause { grant }),
            _ => room.tries_now(GrantNarrow { grant, actions: None, targets: NonEmpty::new(vec![Line::new("skill:other").unwrap(), Line::new("project:prj_1").unwrap()]) }),
        }
        rests(&mut room.desk);
        assert_eq!((answered(&mut room.desk, &mut room.agent), text(&room.desk, "/w/tidy")), (Some(Err(ErrorCode::Stale)), "-".into()), "{takes}");
        assert_eq!(room.writes(skill("tidy", "->a")), End::Asked, "{takes}");
    }
}
/// What takes something away is on the drive before the user hears that it is done, and one for one time before anything is written under it.
#[test]
fn what_was_taken_away_stays_so_after_a_power_cut() {
    for takes in ["revoked", "paused", "narrowed", "used"] {
        let mut room = Room::new();
        let lasts = if takes == "used" { GrantLasts::Once } else { GrantLasts::UntilRevoked };
        let grant = room.grants(lasts, &["skill:tidy", "skill:other", "project:prj_1"]);
        // (that it was given is on the drive)
        {
            let mut world = room.desk.there.0.borrow_mut();
            world.on_drive = world.store.clone();
        }
        match takes {
            "revoked" => drop(room.tries(GrantRevoke { grant }).unwrap()),
            "paused" => drop(room.tries(GrantPause { grant }).unwrap()),
            "narrowed" => drop(room.tries(GrantNarrow { grant, actions: None, targets: NonEmpty::new(vec![Line::new("skill:other").unwrap(), Line::new("project:prj_1").unwrap()]) }).unwrap()),
            _ => assert_eq!(room.writes(skill("tidy", "choose")), End::Done),
        }
        room.restarts(Ends::PowerCut);
        assert_eq!(room.writes(skill("tidy", "choose")), End::Asked, "{takes}");
    }
}
/// One for a session is over with the core. (A tab can close and come back, and that is no other session.)
#[test]
fn one_for_a_session_ends_with_the_core() {
    let mut room = Room::new();
    let named = |name: &'static str| [name, "project:prj_1"];
    let ids = [GrantLasts::Session, GrantLasts::UntilRevoked, GrantLasts::Once].map(|lasts| room.grants(lasts, &named("skill:tidy")));
    room.tries(GrantPause { grant: ids[1].clone() }).unwrap();
    let paused = room.grants(GrantLasts::Session, &named("skill:other"));
    room.tries(GrantPause { grant: paused.clone() }).unwrap();
    room.restarts(Ends::Killed);
    let states = [&ids[0], &ids[1], &ids[2], &paused].map(|id| room.grant(id).state);
    assert_eq!(states, [GrantState::Expired, GrantState::Paused, GrantState::Active, GrantState::Expired]);
    let (listed, _) = room.lists();
    assert_eq!([&ids[0], &ids[1], &ids[2], &paused].map(|id| listed.contains(id)), [false, true, true, false]);
    assert_eq!(room.tries(GrantResume { grant: paused }), Err(ErrorCode::AlreadyDone));
}

/// Each short life of a grant, with what the user hears and whether it answers, held to the rules in five lines: what is over stays so, one
/// for a session ends with the core and one for one time with its change, and the user holds it and lets it go on.
#[test]
fn every_short_life_of_a_grant_is_as_the_rules_say() {
    every_life(2);
}
#[test]
#[ignore = "the same for long: lives of four steps, a minute"]
fn every_longer_life_of_a_grant_is_as_the_rules_say() {
    every_life(4);
}
fn every_life(steps: u32) {
    #[derive(Debug, Clone, Copy)]
    enum Does {
        Pauses,
        Resumes,
        Revokes,
        Narrows,
        Writes,
        Restarts,
    }
    const ALL: [Does; 6] = [Does::Pauses, Does::Resumes, Does::Revokes, Does::Narrows, Does::Writes, Does::Restarts];
    let mut seen = BTreeMap::<String, u32>::new();
    for lasts in [GrantLasts::Once, GrantLasts::Session, GrantLasts::UntilRevoked] {
        for n in 0..ALL.len().pow(steps) {
            let life: Vec<_> = (0..steps).map(|step| ALL[n / ALL.len().pow(step) % ALL.len()]).collect();
            let (mut room, mut is) = (Room::new(), GrantState::Active);
            let id = room.grants(lasts, &["skill:tidy", "skill:other", "project:prj_1"]);
            for does in &life {
                let is_over = matches!(is, GrantState::Used | GrantState::Expired | GrantState::Revoked);
                let grant = id.clone();
                let done = match does {
                    Does::Pauses => room.tries(GrantPause { grant }),
                    Does::Resumes => room.tries(GrantResume { grant }),
                    Does::Revokes => room.tries(GrantRevoke { grant }),
                    Does::Narrows => room.tries(GrantNarrow { grant, actions: None, targets: NonEmpty::new(vec![Line::new("skill:tidy").unwrap(), Line::new("project:prj_1").unwrap()]) }),
                    Does::Writes => {
                        assert_eq!(room.writes(skill("tidy", "choose")), if is == GrantState::Active { End::Done } else { End::Asked }, "{lasts:?} {life:?}");
                        if (is, lasts) == (GrantState::Active, GrantLasts::Once) {
                            is = GrantState::Used;
                        }
                        continue;
                    }
                    Does::Restarts => {
                        room.restarts(Ends::Killed);
                        if lasts == GrantLasts::Session && !is_over {
                            is = GrantState::Expired;
                        }
                        continue;
                    }
                };
                assert_eq!(done.map(drop), if is_over { Err(ErrorCode::AlreadyDone) } else { Ok(()) }, "{lasts:?} {life:?}");
                if !is_over {
                    match does {
                        Does::Pauses => is = GrantState::Paused,
                        Does::Resumes => is = GrantState::Active,
                        Does::Revokes => is = GrantState::Revoked,
                        _ => {}
                    }
                }
            }
            assert_eq!(room.grant(&id).state, is, "{lasts:?} {life:?}");
            *seen.entry(format!("{is:?}")).or_default() += 1;
        }
    }
    assert_eq!(seen.len(), 5, "{seen:?}");
}

/// Wherever a grant is, however it came there: what each thing that the user does with it makes of it, and whether it answers then.
#[test]
fn from_each_state_of_a_grant_the_user_gets_to_the_right_one() {
    use GrantState::{Active, Expired, Paused, Revoked, Suspended, Used};
    let over = Err(ErrorCode::AlreadyDone);
    for (from, pauses, resumes, narrows, revokes) in [
        (Active, Ok(Paused), Ok(Active), Ok(Active), Ok(Revoked)),
        (Paused, Ok(Paused), Ok(Active), Ok(Paused), Ok(Revoked)),
        (Suspended, Err(ErrorCode::NotNow), Ok(Active), Ok(Suspended), Ok(Revoked)),
        (Used, over, over, over, over),
        (Expired, over, over, over, over),
        (Revoked, over, over, over, over),
    ] {
        for (does, to) in [pauses, resumes, narrows, revokes].into_iter().enumerate() {
            let mut room = Room::new();
            let grant = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
            room.desk.does(|cx| {
                let mut row = serde_json::to_value(cx.model[Ledger].grants.get(&grant).unwrap()).unwrap();
                row["state"] = serde_json::to_value(from).unwrap();
                if to == over {
                    row["ended"] = serde_json::json!(0);
                }
                cx.model[Ledger].grants.insert(grant.clone(), serde_json::from_value(row).unwrap());
            });
            let id = grant.clone();
            let done = match does {
                0 => room.tries(GrantPause { grant }),
                1 => room.tries(GrantResume { grant }),
                2 => room.tries(GrantNarrow { grant, actions: None, targets: None }),
                _ => room.tries(GrantRevoke { grant }),
            };
            assert_eq!((done.map(drop), room.grant(&id).state), (to.map(drop), to.unwrap_or(from)), "{from:?} {does}");
            assert_eq!(room.writes(skill("tidy", "choose")), if to == Ok(Active) { End::Done } else { End::Asked }, "{from:?} {does}");
        }
    }
}

// ---- less of it

/// It only ever becomes less, and it never comes to hold everywhere or for nothing by that.
#[test]
fn a_grant_can_only_be_narrowed() {
    let mut room = Room::new();
    room.desk.does(|cx| cx.model[Probe].set("named.work", "/home/ada/.pi-work"));
    let both = GrantCreate {
        actions: NonEmpty::new(vec![GrantAction::Skill, GrantAction::Theme]).unwrap(),
        ..grant("work", &["skill:tidy", "skill:other", "theme:dark", "project:prj_1", "project:prj_2"], GrantLasts::UntilRevoked)
    };
    let id = room.tries(both).unwrap().grant;
    let narrow = |actions: &[GrantAction], targets: &[&str]| GrantNarrow {
        grant: id.clone(),
        actions: NonEmpty::new(actions.to_vec()),
        targets: NonEmpty::new(targets.iter().map(|it| Line::new(*it).unwrap()).collect()),
    };
    let named = |room: &mut Room| room.grant(&id).targets.iter().map(|it| it.as_str().to_string()).collect::<Vec<_>>().join(" ");
    let all = "theme:dark skill:other skill:tidy project:prj_1 project:prj_2";
    for (actions, targets) in [
        (&[][..], &["skill:tidy", "skill:more", "project:prj_1"][..]),
        (&[], &["skill:tidy", "project:prj_1", "project:prj_3"]),
        (&[GrantAction::Memory], &[]),
        // (without a project it would hold in every one)
        (&[], &["skill:tidy"]),
        (&[], &["project:prj_1"]),
        (&[GrantAction::Theme], &["skill:tidy", "project:prj_1"]),
    ] {
        assert_eq!(room.tries(narrow(actions, targets)), Err(ErrorCode::BadArguments), "{actions:?} {targets:?}");
        assert_eq!(named(&mut room), all);
    }
    room.tries(narrow(&[GrantAction::Skill], &[])).unwrap();
    assert_eq!(named(&mut room), "skill:other skill:tidy project:prj_1 project:prj_2");
    room.tries(narrow(&[], &["skill:tidy", "project:prj_1"])).unwrap();
    assert_eq!(named(&mut room), "skill:tidy project:prj_1");
    // (once it is less there is no way back)
    assert_eq!(room.tries(narrow(&[], &["skill:other", "project:prj_1"])), Err(ErrorCode::BadArguments));
    room.tries(GrantRevoke { grant: id.clone() }).unwrap();
    assert_eq!(room.tries(narrow(&[], &["skill:tidy", "project:prj_1"])), Err(ErrorCode::AlreadyDone));
}
/// Pause and resume, as often as somebody says so. What isn't there says so.
#[test]
fn a_grant_can_be_held_and_go_on() {
    let mut room = Room::new();
    let id = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    for (does, end) in [(false, End::Asked), (false, End::Asked), (true, End::Done), (true, End::Done)] {
        let grant = id.clone();
        if does { room.tries(GrantResume { grant }) } else { room.tries(GrantPause { grant }) }.unwrap();
        assert_eq!(room.writes(skill("tidy", "choose")), end);
    }
    let grant = GrantId::named("nobodys").unwrap();
    assert_eq!(room.tries(GrantPause { grant }), Err(ErrorCode::NotFound));
    // A newer Deckhand's that this one can't read allows nothing, and the user hears of it.
    let key = ("grants".to_string(), format!("\"{id}\""));
    room.desk.there.0.borrow_mut().store.insert(key, "{\"kind\":\"of_later\"}".into()).unwrap();
    room.restarts(Ends::Killed);
    assert_eq!(room.writes(skill("tidy", "choose")), End::Asked);
    assert!(room.list().problem.is_some());
}

// ---- groups

/// Twenty saves are one undo, and what was there before the first is there again.
#[test]
fn twenty_saves_are_one_undo() {
    let mut room = Room::new();
    puts(&room.desk, "/w/tidy", "0");
    room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    (0..20).for_each(|n| assert_eq!(room.writes(skill("tidy", &format!("{n}>{}", n + 1))), End::Done));
    let group = groups_of(&room.desk)[0].unwrap();
    assert_eq!(room.groups(), [(GrantGroupState::Open, 20)]);
    let all: Vec<_> = changes(&room.desk).into_iter().filter(|(_, row)| row.group == Some(group)).map(|(id, _)| id).rev().collect();
    assert_eq!(room.lists().1, [group]);
    let undone = room.undoes(group).unwrap();
    assert_eq!((undone.undone, undone.skipped, undone.conflict, undone.suspended), (all, vec![], None, None));
    assert_eq!(room.lists().1, []);
    assert_eq!((text(&room.desk, "/w/tidy"), room.groups()), ("0".into(), vec![(GrantGroupState::Undone, 20)]));
    assert_eq!(room.undoes(group), Err(ErrorCode::AlreadyDone));
    // What comes next is another one.
    assert_eq!(room.writes(skill("tidy", "0>x")), End::Done);
    assert_eq!(room.groups(), [(GrantGroupState::Undone, 20), (GrantGroupState::Open, 1)]);
    is_at_rest(&room.desk);
}
/// The next one joins if it follows on the last one: for so long, in the same core, about the same thing, under the same grant, and if nobody
/// else changed it in between.
#[test]
pub fn a_run_of_changes_is_one_group() {
    let last_is_joined = |between: &dyn Fn(&mut Room, &GrantId)| {
        let mut room = Room::new();
        let id = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "skill:other", "project:prj_1"]);
        assert_eq!(room.writes(skill("tidy", "->a")), End::Done);
        between(&mut room, &id);
        let now = text(&room.desk, "/w/tidy");
        assert_eq!(room.writes(skill("tidy", &format!("{now}>{now}a"))), End::Done);
        let groups = groups_of(&room.desk);
        groups[0] == *groups.last().unwrap()
    };
    let idles = |by: Duration| move |room: &mut Room, _: &GrantId| room.desk.later(by);
    assert!(last_is_joined(&|_, _| {}));
    // (half an hour, as the user is told)
    assert!(last_is_joined(&idles(Duration::from_secs(1_800))));
    assert!(!last_is_joined(&idles(Duration::from_millis(1_800_001))));
    assert!(last_is_joined(&|room, _| assert_eq!(room.writes(skill("other", "->a")), End::Done)), "about something else");
    assert!(last_is_joined(&|room, id| {
        room.tries(GrantPause { grant: id.clone() }).unwrap();
        room.tries(GrantResume { grant: id.clone() }).unwrap();
    }));
    assert!(!last_is_joined(&|room, _| runs(&mut room.desk, &mut room.user, "change /w/tidy:a>u").unwrap()), "the user, here");
    assert!(!last_is_joined(&|room, _| puts(&room.desk, "/w/tidy", "u")), "somebody past Deckhand");
    assert!(!last_is_joined(&|room, _| room.restarts(Ends::Killed)), "another core");
    assert!(!last_is_joined(&|room, id| {
        room.tries(GrantRevoke { grant: id.clone() }).unwrap();
        room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    }));
    assert!(!last_is_joined(&|room, _| {
        let last = last(&room.desk);
        undoes(&mut room.desk, &mut room.user, one(last)).unwrap();
        puts(&room.desk, "/w/tidy", "-");
        room.desk.there.0.borrow().files.delete("/w/tidy");
    }));
}
/// A grant that is taken back has no open group any more. Nothing is undone by that, and it still can be.
#[test]
fn a_grant_that_is_taken_back_undoes_nothing() {
    let mut room = Room::new();
    let id = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "skill:other", "project:prj_1"]);
    assert_eq!((room.writes(skill("tidy", "->a")), room.writes(skill("other", "->a"))), (End::Done, End::Done));
    let only = NonEmpty::new(vec![Line::new("skill:other").unwrap(), Line::new("project:prj_1").unwrap()]);
    room.tries(GrantNarrow { grant: id.clone(), actions: None, targets: only }).unwrap();
    assert_eq!(room.groups(), [(GrantGroupState::Closed, 1), (GrantGroupState::Open, 1)]);
    assert_eq!(room.lists().0, std::slice::from_ref(&id));
    room.tries(GrantRevoke { grant: id.clone() }).unwrap();
    assert_eq!((room.lists().0, room.grant(&id).state), (vec![], GrantState::Revoked));
    assert_eq!((room.groups(), room.lists().1.len()), (vec![(GrantGroupState::Closed, 1); 2], 2));
    assert_eq!((text(&room.desk, "/w/tidy"), text(&room.desk, "/w/other")), ("a".into(), "a".into()));
    let group = groups_of(&room.desk)[0].unwrap();
    assert_eq!(room.undoes(group).unwrap().undone, [group]);
    assert_eq!(text(&room.desk, "/w/tidy"), "-");
}
/// Somebody else changed it since. So nothing is written, and the user sees what was there before, what the agent left and what is there.
#[test]
fn an_undo_of_a_group_writes_over_nobody() {
    for is_here in [true, false] {
        let mut room = Room::new();
        puts(&room.desk, "/w/tidy", "0");
        room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
        assert_eq!((room.writes(skill("tidy", "0>1")), room.writes(skill("tidy", "1>2"))), (End::Done, End::Done));
        let group = groups_of(&room.desk)[0].unwrap();
        if is_here {
            // (twice: what counts is what is there now, and by whom)
            runs(&mut room.desk, &mut room.user, "change /w/tidy:2>v").unwrap();
            runs(&mut room.desk, &mut room.user, "change /w/tidy:v>u").unwrap();
            assert_eq!(room.groups(), [(GrantGroupState::Conflict, 2)]);
        } else {
            puts(&room.desk, "/w/tidy", "u");
        }
        let reply = room.undoes(group).unwrap();
        let conflict = reply.conflict.expect("they would lose something");
        let hash = |text: &str| Image::of_text(text.as_bytes()).hash();
        assert_eq!((conflict.target.as_str(), conflict.before, conflict.by_agent, conflict.now), ("skill:tidy", hash("0"), hash("2"), hash("u")), "{is_here}");
        assert_eq!((reply.undone, reply.suspended, text(&room.desk, "/w/tidy")), (vec![], None, "u".into()));
        assert!(!is_here || conflict.why.as_str().contains(&format!("by {}.", last(&room.desk))), "{}", conflict.why);
        assert!(!room.groups().contains(&(GrantGroupState::Undone, 2)));
        // Once that is as it was, all of it goes back.
        if is_here {
            let theirs = changes(&room.desk).into_iter().rev().map(|(id, _)| id).take(2).collect::<Vec<_>>();
            theirs.into_iter().for_each(|theirs| drop(undoes(&mut room.desk, &mut room.user, one(theirs)).unwrap()));
        } else {
            puts(&room.desk, "/w/tidy", "2");
        }
        assert_eq!(room.undoes(group).unwrap().undone.len(), 2, "{is_here}");
        assert_eq!(text(&room.desk, "/w/tidy"), "0");
    }
}
/// The first that somebody changed after it can be forgotten by now, and others changed something else of it later. It says what is in that
/// very place, and which change to undo.
#[test]
fn an_undo_of_a_group_names_what_is_there_now() {
    let mut room = Room::new();
    ["/w/tidy", "/w/tidy.more"].iter().for_each(|at| puts(&room.desk, at, "0"));
    room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    assert_eq!(room.writes(first("two files", skill("tidy", "0>1"))), End::Done);
    let group = groups_of(&room.desk)[0].unwrap();
    let theirs: Vec<_> = ["change /w/tidy:1>2", "change /w/tidy:2>3", "change /w/tidy.more:1>m"]
        .iter()
        .map(|script| {
            runs(&mut room.desk, &mut room.user, script).unwrap();
            last(&room.desk)
        })
        .collect();
    let says = |room: &mut Room| {
        let conflict = room.undoes(group).unwrap().conflict.expect("they would lose something");
        let named: Vec<_> = theirs.iter().map(|id| conflict.why.as_str().contains(&format!("by {id}."))).collect();
        assert_eq!((conflict.now, named), (Image::of_text(b"3").hash(), vec![false, true, false]), "{}", conflict.why);
    };
    says(&mut room);
    undoes(&mut room.desk, &mut room.user, one(theirs[2])).unwrap();
    room.desk.does(|cx| (0..=crate::limits::CHANGES_KEPT_MAX).for_each(|n| probe::does(cx, &format!("choose x {n}"))));
    rests(&mut room.desk);
    assert_eq!([group, theirs[0], theirs[1]].map(|id| ledger(&room.desk).changes.get(&id).is_some()), [true, false, true]);
    says(&mut room);
    // An external edit after the tracked edits reports what is actually on disk, not the older tracked hash.
    puts(&room.desk, "/w/tidy", "4");
    let conflict = room.undoes(group).unwrap().conflict.expect("they would lose something");
    assert_eq!(conflict.now, Image::of_text(b"4").hash(), "{}", conflict.why);
    // An externally observed change (ledger.check) followed by restoring the file reports the restored disk hash.
    let mut room2 = Room::new();
    puts(&room2.desk, "/w/tidy", "0");
    room2.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    assert_eq!(room2.writes(skill("tidy", "0>1")), End::Done);
    let group2 = groups_of(&room2.desk)[0].unwrap();
    puts(&room2.desk, "/w/tidy", "2");
    super::single::checks(&mut room2.desk, &mut room2.user, Some("/w/tidy"));
    puts(&room2.desk, "/w/tidy", "1");
    let conflict2 = room2.undoes(group2).unwrap().conflict.expect("observed change still lies over it");
    assert_eq!(conflict2.now, Image::of_text(b"1").hash(), "{}", conflict2.why);
}
/// Whoever saves what is there already has changed nothing, and is in nobody's way: neither in that of the group's undo nor of a single one.
#[test]
fn a_save_that_changed_nothing_goes_back_like_any_other() {
    for is_group in [true, false] {
        let mut room = Room::new();
        puts(&room.desk, "/w/tidy", "0");
        room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
        for body in ["0>0", "0>1", "1>1", "1>1"] {
            assert_eq!(room.writes(skill("tidy", body)), End::Done);
        }
        let all: Vec<_> = changes(&room.desk).into_iter().filter(|(_, row)| row.group.is_some()).map(|(id, _)| id).rev().collect();
        let group = groups_of(&room.desk)[0].unwrap();
        assert_eq!((all.len(), room.groups()), (4, vec![(GrantGroupState::Open, 4)]));
        if is_group {
            // (what was there before the first of them is known, though that one changed nothing)
            puts(&room.desk, "/w/tidy", "u");
            assert_eq!(room.undoes(group).unwrap().conflict.unwrap().before, Image::of_text(b"0").hash());
            puts(&room.desk, "/w/tidy", "1");
            assert_eq!(room.undoes(group).unwrap().undone, all);
        } else {
            all.iter().for_each(|id| assert_eq!(undoes(&mut room.desk, &mut room.user, one(*id)).unwrap().undone, [*id]));
        }
        assert_eq!((text(&room.desk, "/w/tidy"), room.groups()), ("0".into(), vec![(GrantGroupState::Undone, 4)]));
        is_at_rest(&room.desk);
    }
}
/// Undone one by one, it is undone with the last of them. If one of its changes is forgotten, it says that, and undoes nothing.
#[test]
fn a_group_goes_back_whole_or_says_why_not() {
    let mut room = Room::new();
    room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    assert_eq!((room.writes(skill("tidy", "->1")), room.writes(skill("tidy", "1>2"))), (End::Done, End::Done));
    let all: Vec<_> = changes(&room.desk).into_iter().filter(|(_, row)| row.group.is_some()).map(|(id, _)| id).collect();
    undoes(&mut room.desk, &mut room.user, one(all[1])).unwrap();
    assert_eq!(room.groups(), [(GrantGroupState::Closed, 2)], "a change was undone, so nothing follows on that any more");
    // The rest of it goes, too.
    assert_eq!(room.undoes(all[0]).unwrap().undone, [all[0]]);
    assert_eq!((text(&room.desk, "/w/tidy"), room.groups()), ("-".into(), vec![(GrantGroupState::Undone, 2)]));

    assert_eq!((room.writes(skill("tidy", "->1")), room.writes(skill("tidy", "1>2"))), (End::Done, End::Done));
    let group = groups_of(&room.desk).last().unwrap().unwrap();
    room.desk.does(|cx| (0..=crate::limits::CHANGES_KEPT_MAX).for_each(|n| probe::does(cx, &format!("choose x {n}"))));
    rests(&mut room.desk);
    assert_eq!((room.undoes(group), text(&room.desk, "/w/tidy")), (Err(ErrorCode::Gone), "2".into()));
    assert_eq!(room.undoes("chg_99999".parse().unwrap()), Err(ErrorCode::NotFound));
}
/// The core is killed in the middle of it. Done again, it does the rest.
#[test]
fn an_undo_of_a_group_that_broke_off_goes_on() {
    let mut room = Room::new();
    room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    (0..3).for_each(|n| assert_eq!(room.writes(skill("tidy", &format!("{}>{}", if n == 0 { "-".into() } else { n.to_string() }, n + 1))), End::Done));
    let group = groups_of(&room.desk)[0].unwrap();
    room.desk.asks(&mut room.user, GrantUndoGroup { group });
    while text(&room.desk, "/w/tidy") == "3" {
        let slot = *room.desk.there.0.borrow().jobs.keys().next().unwrap();
        room.desk.works_in(slot, false);
    }
    room.restarts(Ends::Killed);
    rests(&mut room.desk);
    let undone = room.undoes(group).unwrap().undone;
    assert!((1..=3).contains(&undone.len()), "{undone:?}");
    assert_eq!((text(&room.desk, "/w/tidy"), room.groups()), ("-".into(), vec![(GrantGroupState::Undone, 3)]));
    is_at_rest(&room.desk);
}
#[test]
pub fn of_too_many_groups_the_oldest_goes() {
    let mut room = Room::new();
    let names: Vec<_> = (0..=GROUPS_MAX).map(|n| format!("s{n}")).collect();
    for some in names.chunks(20) {
        let targets: Vec<_> = some.iter().map(|name| format!("skill:{name}")).chain(["project:prj_1".into()]).collect();
        room.grants(GrantLasts::UntilRevoked, &targets.iter().map(String::as_str).collect::<Vec<_>>());
    }
    for name in &names {
        assert_eq!(room.writes(skill(name, "choose")), End::Done);
        room.desk.later(Duration::from_secs(1));
    }
    let left: Vec<_> = room.list().groups.into_iter().map(|row| row.target.as_str().to_string()).collect();
    assert_eq!((left.len(), left.contains(&"skill:s0".to_string()), left.contains(&"skill:s1".to_string())), (GROUPS_MAX, false, true));
    // Its change is still there, and goes back by itself.
    let one_of_it = changes(&room.desk).into_iter().find(|(_, row)| row.kind == LedgerKind::Skill).unwrap().0;
    assert_eq!(undoes(&mut room.desk, &mut room.user, one(one_of_it)).unwrap().undone, [one_of_it]);
}

// ---- too much of it is undone

/// Groups are counted and not changes. Only that grant is held, and only while the user said that somebody counts at all.
#[test]
fn a_grant_whose_work_is_undone_again_and_again_is_held() {
    // (of so many groups so many are undone, and then it is held)
    for (level, groups, undone, is_held) in [
        (Level::Balanced, 10, 6, true),
        (Level::Balanced, 10, 5, false),
        (Level::Balanced, 9, 9, false),
        (Level::Strict, 5, 2, true),
        (Level::Strict, 4, 4, false),
        (Level::Strict, 10, 3, false),
        (Level::Free, 12, 12, false),
    ] {
        let case = format!("{level:?} {undone} of {groups}");
        let mut room = Room::new();
        room.tries(PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: level, role: None }), place: which::Place::Default(which::Yes) }).unwrap();
        let names: Vec<_> = (0..groups).map(|n| format!("skill:s{n}")).chain(["project:prj_1".into()]).collect();
        let id = room.grants(GrantLasts::UntilRevoked, &names.iter().map(String::as_str).collect::<Vec<_>>());
        let other = room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
        // (each twice: that is one group)
        (0..groups).for_each(|n| (0..2).for_each(|_| assert_eq!(room.writes(skill(&format!("s{n}"), "choose")), End::Done, "{case}")));
        let mut all: Vec<_> = groups_of(&room.desk).into_iter().flatten().collect();
        all.dedup();
        assert_eq!(all.len(), groups);
        let mut held = None;
        for group in &all[..undone] {
            assert_eq!(held, None, "{case}: too early");
            held = room.undoes(*group).unwrap().suspended;
        }
        assert_eq!(held, is_held.then(|| id.clone()), "{case}");
        let states = [&id, &other].map(|id| room.grant(id).state);
        assert_eq!(states, [if is_held { GrantState::Suspended } else { GrantState::Active }, GrantState::Active], "{case}");
        assert_eq!(room.writes(skill("s0", "choose")), if is_held { End::Asked } else { End::Done }, "{case}");
        if is_held {
            // The user looked at it, and lets it go on. From then on it is counted anew.
            assert_eq!(room.tries(GrantPause { grant: id.clone() }), Err(ErrorCode::NotNow));
            room.tries(GrantResume { grant: id.clone() }).unwrap();
            assert!(room.undoes(all[undone]).unwrap().suspended.is_none());
            assert_eq!((room.grant(&id).state, room.writes(skill("s0", "choose"))), (GrantState::Active, End::Done), "{case}");
        }
    }
}
/// Once the user let it go on, only what comes then can hold it again: also if they go on undoing what was there before.
#[test]
fn a_grant_that_goes_on_is_judged_by_what_comes_then() {
    let mut room = Room::new();
    let names: Vec<_> = (0..20).map(|n| format!("s{n}")).collect();
    let targets: Vec<_> = names.iter().map(|name| format!("skill:{name}")).chain(["project:prj_1".into()]).collect();
    let id = room.grants(GrantLasts::UntilRevoked, &targets.iter().map(String::as_str).collect::<Vec<_>>());
    let writes = |room: &mut Room, names: &[String]| -> Vec<ChangeId> {
        names.iter().for_each(|name| assert_eq!(room.writes(skill(name, "choose")), End::Done));
        groups_of(&room.desk).into_iter().flatten().rev().take(names.len()).collect()
    };
    let undoes = |room: &mut Room, groups: &[ChangeId]| -> Vec<bool> { groups.iter().map(|group| room.undoes(*group).unwrap().suspended.is_some()).collect() };
    let old = writes(&mut room, &names[..10]);
    assert_eq!(undoes(&mut room, &old[..5]), [false; 5]);
    // (held by the user in between, it isn't counted anew)
    room.tries(GrantPause { grant: id.clone() }).unwrap();
    room.tries(GrantResume { grant: id.clone() }).unwrap();
    assert_eq!((undoes(&mut room, &old[5..6]), room.grant(&id).state), (vec![true], GrantState::Suspended));
    room.tries(GrantResume { grant: id.clone() }).unwrap();
    let new = writes(&mut room, &names[10..]);
    assert_eq!((undoes(&mut room, &old[6..]), undoes(&mut room, &new[..2])), (vec![false; 4], vec![false; 2]));
    assert_eq!(room.grant(&id).state, GrantState::Active);
    assert_eq!((undoes(&mut room, &new[2..6]), room.grant(&id).state), (vec![false, false, false, true], GrantState::Suspended));
}
/// The words for the user: on Strict no grant answers, and the list says so. Unless a project is on another level: there they do.
#[test]
fn the_list_says_when_no_grant_counts() {
    let mut room = Room::new();
    room.grants(GrantLasts::UntilRevoked, &["skill:tidy", "project:prj_1"]);
    let preset = |preset| PolicyChange::Preset(PolicyPreset { preset, role: None });
    let everywhere = || which::Place::Default(which::Yes);
    for (place, change, is_said, end) in [
        (everywhere(), preset(Level::Balanced), false, End::Done),
        (everywhere(), preset(Level::Strict), false, End::Done),
        (project(1), preset(Level::Strict), true, End::Refused(ErrorCode::NotPermitted)),
        (project(1), PolicyChange::Follow(PolicyFollow {}), true, End::Refused(ErrorCode::NotPermitted)),
        (everywhere(), preset(Level::Balanced), false, End::Done),
    ] {
        room.tries(PolicySet { change: change.clone(), place }).unwrap();
        assert_eq!((room.list().propose_only.is_some(), room.writes(skill("tidy", "choose"))), (is_said, end), "{change:?}");
    }
}
impl Room {
    /// How it stands, and no worker ends for that.
    fn listed_now(&mut self, id: &GrantId) -> GrantState {
        self.desk.asks(&mut self.user, GrantList { ended_too: Some(true) });
        let list = answered(&mut self.desk, &mut self.user).expect("nothing waits").unwrap().read::<GrantList>().unwrap();
        list.grants.into_iter().find(|row| row.grant == *id).expect("it is listed").state
    }
    /// The same, and no worker ends.
    fn tries_now<C: CommandArgs + Into<Command>>(&mut self, command: C) {
        self.desk.asks(&mut self.user, command);
        answered(&mut self.desk, &mut self.user).expect("nothing waits").unwrap();
    }
}
