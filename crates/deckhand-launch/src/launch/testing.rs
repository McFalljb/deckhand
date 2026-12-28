//! Whoever owns programs in a test: `child.2` is a row of `Probe`. For the tests of this domain and of those above it.

use deckhand_holder_wire::{ChildKey, Instance, launch::Role};
use deckhand_protocol::{
    caller::Placement,
    command::desk::Done,
    error::{ErrorCode, Refusal},
    id::{AgentId, ServiceId, SessionId, TabId},
};
use std::collections::BTreeMap;

use super::{Env, For, How, LaunchPlan, Launches, MayRun, News, Owner, Speaker, Speaks, Spec, Start, WAIT, let_go, may_run, start};
use crate::{
    engine::{Cx, Outcome, Step, io::ProcessId, on, testing::probe::Probe},
    model::{Model, place::Place},
};

/// Whose program the row `child.2`, `child.agent-3` or `child.u/web` names: that of tab 2, of agent 3 without a tab, or of a service.
pub fn owner(row: &str) -> Owner {
    let (_, whose) = row.split_once('.').expect("a kind and an owner");
    if let Some(agent) = whose.strip_prefix("agent-") {
        return Owner::Agent(AgentId::here(agent.parse::<u64>().unwrap()));
    }
    whose.parse::<u64>().map_or_else(|_| Owner::Service(ServiceId::named(whose).unwrap()), |tab| Owner::Tab(TabId::here(tab)))
}
/// Whose agent a script starts.
pub const AGENT: u64 = 7;
pub fn spec() -> Spec {
    let place = |path: &str| Place::new(path).unwrap();
    Spec { program: place("/home/ada/bin/pi"), args: vec!["--key".into(), "an argument's secret".into()], folder: place("/w/site"), env: Env { is_for: For::User, sets: BTreeMap::new() } }
}
pub fn plan(speaker: Speaker) -> LaunchPlan {
    let speaks = Speaks { speaker, tab: Some(TabId::here(1)), session: Some(SessionId::here(1)) };
    LaunchPlan { spec: spec(), role: Role::Stdio, placement: Placement::Host, speaks: Some(speaks) }
}
/// `child.2`: tab 2 has a program from now on. `next.2`: it has another as soon as that runs. `child.u/web`: a service has it.
pub fn launch(cx: &mut Cx<'_>, row: &str, plan: LaunchPlan) -> Result<ChildKey, Refusal> {
    let child = start(cx, owner(row), plan)?;
    cx.model[Probe].set(row, &child.get().to_string());
    Ok(child)
}
/// Tab `n` of `probe` has this child from now on, and it is this program, as if a holder had said so.
pub fn runs_as(cx: &mut Cx<'_>, n: u64, child: ChildKey, program: ProcessId) {
    let name = format!("child.{n}");
    cx.model[Probe].set(&name, &child.get().to_string());
    let boot = Some(cx.model.engine.boot().into());
    let start = Start { owner: owner(&name), how: How::Runs(program), holder: Instance([1; 16]), epoch: None, boot, speaker: None, token: None };
    cx.model[Launches].starts.insert(child, start);
}
/// Whoever has a program here doesn't want it any more: `child.2`. Whether there was one.
pub fn closes(cx: &mut Cx<'_>, row: &str) -> bool {
    let Some(child) = cx.model[Probe].takes(row) else { return false };
    let_go(cx, ChildKey::new(child.parse().unwrap()).unwrap());
    true
}
/// Of whom this core has said that there is no program any more.
pub fn gone(model: &Model) -> impl Iterator<Item = ChildKey> {
    model[Probe].live("gone").unwrap_or_default().lines().map(|child| ChildKey::new(child.parse().unwrap()).unwrap())
}
/// It owns programs. A row `child.2` is the key of the one that tab 2 has, and `next.2` of one that takes its place once it runs,
/// and only then. With a row `keeps` a tab stays when its program is over. Else both go, as with a service. `live["launched"]` is
/// all that was heard, and `live["gone"]` of which there is no program any more. `is_anothers`: another domain has this owner's.
pub fn launched(cx: &mut Cx<'_>, news: &News, is_anothers: impl FnOnce(&Model, &Owner) -> bool) {
    use News as L;
    let nobody_knows = || Refusal::new(ErrorCode::Interrupted, "Nobody can tell how it went.");
    let (child, whose, how, came) = match news {
        L::Runs { child, owner, program } => (*child, owner, format!("runs {} {}", program.pid, program.started), Ok(())),
        L::Failed { child, owner, why } => (*child, owner, format!("failed {}", why.code()), Err(why.clone())),
        L::Over { child, owner, exit } => (*child, owner, format!("over {exit:?}"), Err(nobody_knows())),
        L::Gone(child) => {
            assert_eq!(may_run(cx.model, *child), MayRun::No, "it is gone, they say");
            let before = cx.model[Probe].live("gone").map_or(String::new(), |all| format!("{all}\n"));
            return cx.model[Probe].set_live("gone", &format!("{before}{}", child.get()));
        }
    };
    let before = cx.model[Probe].live("launched").map_or(String::new(), |all| format!("{all}\n"));
    cx.model[Probe].set_live("launched", &format!("{before}{} {how}", child.get()));
    cx.end(&came, |step: &Started| step.0 == child);

    let rows = cx.model[Probe].rows();
    let has = |(name, row): &(&String, &String)| (name.starts_with("child.") || name.starts_with("next.")) && **row == child.get().to_string();
    let Some(name) = rows.iter().find(has).map(|(name, _)| name.clone()) else {
        // (what the news before this one said had it let go of, or it is another domain's)
        return assert!(is_anothers(cx.model, whose) || cx.model[Launches].get(child).is_none(), "nobody has {child:?} of {whose:?}, and it isn't let go of: {news:?}");
    };
    assert_eq!(*whose, owner(&name), "news of {name} for somebody else");
    let goes = match (news, name.strip_prefix("next.")) {
        (L::Runs { .. }, Some(tab)) => rows.insert(format!("child.{tab}"), child.get().to_string()).map(|old| ChildKey::new(old.parse().unwrap()).unwrap()),
        (L::Runs { .. }, None) => return,
        (L::Over { .. }, None) if rows.get(&"keeps".into()).is_some() => return,
        (L::Over { .. }, _) => Some(child),
        (L::Failed { .. } | L::Gone(_), _) => None,
    };
    rows.remove(&name);
    goes.into_iter().for_each(|child| let_go(cx, child));
}
/// Whoever wants to hear how a start went: `start child.1`.
#[derive(Debug, Clone, PartialEq)]
struct Started(ChildKey);
impl Step for Started {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came??;
        Ok(Done {}.into())
    }
}
/// `start child.1`, in a script.
pub fn starts(cx: &mut Cx<'_>, row: &str) -> Outcome<Done> {
    // (whose it is stands in its arguments, for whoever looks at what the holder is told)
    let mut plan = plan(Speaker::Agent(AgentId::here(AGENT)));
    plan.spec.args.push(row.into());
    let child = launch(cx, row, plan)?;
    cx.wait(on::word(WAIT), Started(child))
}
