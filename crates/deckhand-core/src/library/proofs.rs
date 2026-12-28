//! What the library promises, judged by what is on a disk, what a client is told, and who asks. `heads`: a file is changed in one place and
//! nowhere else. `scopes`: who is offered what. `lists`: what somebody is told, and that nothing in it tells of others. `scans`: nobody waits
//! for a disk, and what a worker brings too late counts no more.

mod adopt;
mod delivery;
mod give;
mod heads;
mod lists;
mod profiles;
mod scans;
mod scopes;
mod skills;
mod verify;

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Seen,
    agent::{Confinement, Fact, ModelFact},
    caller::{AgentRole, Caller},
    command::{
        CommandArgs,
        library::{AgentProfileList, AgentProfileListReply, SkillList, SkillListReply},
    },
    error::{ErrorCode, Refusal},
    id::AgentId,
    message::{CoreMessage, Finally, Finished, ResultMessage, Said},
    policy::{Bounds, Reach},
    view::{LibraryView, ViewName},
};

use super::*;
use crate::{
    activity,
    engine::testing::{self, Desk, HOME, Someone, disk::Disk},
    engine::tokens::Token,
    policy::{self, Origin, StartedBy},
    workspace::testing::{files, projects, repository},
};

fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
fn line(text: &str) -> Line {
    Line::new(text).unwrap()
}
fn harness(name: &str) -> HarnessId {
    name.parse().unwrap()
}
fn home() -> Place {
    place(HOME)
}
fn main_folder(inside: &str) -> String {
    format!("{HOME}/Deckhand/{inside}")
}
fn skill_file(name: &str) -> String {
    main_folder(&format!("skills/{name}/SKILL.md"))
}
fn profile_file(name: &str) -> String {
    main_folder(&format!("instructions/agents/{name}.md"))
}
/// A skill that nothing is wrong with. `more`: lines of its head.
fn a_skill(name: &str, more: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: How to {name}\n{more}---\n\n# {name}\n\n1. Run `make {name}`.\n2. Check that it exits with 0.\n\n## Error Recovery\n\n- If `make` is missing, install it with `brew install make`.\n"
    )
}

const SITE: &str = "/w/mono/site";
const SITE_FIX: &str = "/w/mono-fix/site";
const OTHER: &str = "/w/other";

fn own(name: &str, account: Option<&str>, folder: &str) -> Own {
    let account = account.map(|name| Account { name: line(name), folder: place(&format!("{HOME}/accounts/{name}")) });
    let inside = |what: &str| vec![place(&format!("{HOME}/{folder}/{what}"))];
    Own { harness: harness(name), is_default: account.is_none(), shared_skills: None, account, skills: inside("skills"), profiles: inside("agents"), can_change: true }
}
fn the_folders() -> Folders {
    let own = vec![own("claude", None, ".claude"), own("claude", Some("work"), "accounts/work"), own("codex", None, ".codex"), own("pi", None, ".pi/agent")];
    Folders { skills: Some(place(&main_folder("skills"))), instructions: Some(place(&main_folder("instructions"))), own }
}
/// Three projects: one in a repository, the same in a worktree of that, and another. The library's folders are known, and nobody has looked.
pub(super) fn a_desk() -> (Desk, [ProjectId; 3]) {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/mono", &["/w/mono-fix"]);
    disk.folder(main_folder("skills"));
    let all = projects(&mut desk, [SITE, SITE_FIX, OTHER]);
    desk.does(|cx| reads_from(cx, the_folders()));
    (desk, all)
}
/// All workers that read the library are through.
fn reads(desk: &mut Desk) {
    desk.later(Duration::ZERO);
    while desk.is_at_work(READS) {
        desk.works(READS);
    }
}
const READS: &str = "Reads { root";

/// An agent of this number, with a tab of its own.
struct Is<'a> {
    harness: &'a str,
    account: Option<&'a str>,
    model: Option<&'a str>,
    provider: Option<&'a str>,
    role: AgentRole,
    /// No further than that, if the user said so.
    reach: Option<Reach>,
}
const PI: Is<'_> = Is { harness: "pi", account: None, model: None, provider: None, role: AgentRole::TabAgent, reach: None };
fn an_agent(desk: &mut Desk, n: u64, project: Option<ProjectId>, is: &Is<'_>) -> Someone {
    let (agent, child) = (AgentId::here(n), ChildKey::new(n).unwrap());
    let new = activity::testing::new(n);
    let account = is.account.map(|name| Account { name: line(name), folder: place(&format!("{HOME}/accounts/{name}")) });
    let known = activity::Known { account, ..new.known };
    let new = activity::New { role: is.role, harness: harness(is.harness), known, ..new };
    desk.does(|cx| {
        policy::begins(cx, agent, Origin::new(StartedBy::User { role: is.role, asked: is.reach.map(|reach| Box::new(Bounds { reach, ..Bounds::none() })) }, project, Confinement::None, true)).unwrap();
        activity::comes(cx, agent, new);
        activity::began(cx, agent, child);
        if let Some(model) = is.model {
            let model = Fact::Model(ModelFact { model: line(model), provider: is.provider.map(line), thinking: None });
            activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts: vec![model] }).unwrap();
        }
    });
    let token = testing::for_agent(n);
    desk.program(Token { caller: Caller::Agent { agent, role: is.role }, ..token })
}

/// What a command comes to once all workers are through.
fn asks<C: CommandArgs>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.hears(who);
    desk.asks(who, command);
    reads(desk);
    answer::<C>(desk, who).expect("nobody waits for anything any more")
}
/// The answer that somebody has by now.
fn answer<C: CommandArgs>(desk: &mut Desk, who: &mut Someone) -> Option<Result<C::Reply, Refusal>> {
    let mut answers = desk.hears(who).into_iter().filter_map(|message| match message {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer.read::<C>()),
        _ => None,
    });
    let one = answers.next();
    assert!(answers.next().is_none(), "two answers");
    one
}
fn skills_of(desk: &mut Desk, who: &mut Someone) -> SkillListReply {
    asks(desk, who, SkillList { status: None, project: None, native: Some(true), edit: None }).unwrap()
}
fn profiles_of(desk: &mut Desk, who: &mut Someone) -> AgentProfileListReply {
    asks(desk, who, AgentProfileList { edit: None }).unwrap()
}
fn names(reply: &SkillListReply) -> Vec<String> {
    reply.skills.iter().map(|it| it.skill.to_string()).collect()
}
fn roles(reply: &AgentProfileListReply) -> Vec<&str> {
    reply.profiles.iter().map(|it| it.role.as_str()).collect()
}
fn view(desk: &mut Desk, who: &mut Someone) -> LibraryView {
    desk.hears(who);
    who.views.views().library.clone().expect("it watches it")
}
