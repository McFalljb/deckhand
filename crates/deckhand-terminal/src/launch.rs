//! For the tests here: whoever wants the children. It does with the holder's list what `launch` does, and no more: a row `child.2` in
//! `Probe` is the key of the one that tab 2 has. With a row `keeps` a tab stays when its program is over. `live["launched"]` is all that was
//! heard.

use std::collections::BTreeMap;

use deckhand_holder_wire::{
    ChildKey, Instance,
    launch::{Confinement, Kind, Launch, Role, Size},
    record::ChildRecord,
};
use deckhand_protocol::activity::Exit;
use serde::{Deserialize, Serialize};

use crate::{
    engine::{Cx, above::StartsPrograms, io::ProcessId},
    model::{Domain, News as AnyNews, rows::state},
    probe::Probe,
    terminal::{self, Fate, Terminals},
};

state! {
    pub struct Launches {
        starts: Kept<ChildKey, Start> = "starts",
    }
}
#[allow(dead_code, reason = "it tells nothing")]
pub enum News {}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub how: How,
    holder: Instance,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    Sent,
    Starts,
    Runs(ProcessId),
    Over(Option<Exit>),
}
struct Sole;
impl StartsPrograms for Sole {}

impl Launches {
    pub fn get(&self, child: ChildKey) -> Option<&Start> {
        self.starts.get(&child)
    }
}
/// Tab `n` has this one from now on, once it runs.
pub fn start(cx: &mut Cx<'_>, n: u64, size: Size) -> ChildKey {
    let (child, holder) = (cx.new_child(), cx.model[Terminals].holder().expect("a holder"));
    let launch = Launch { argv: vec!["/home/ada/bin/pi".into()], env: vec![], cwd: "/w/site".into(), label: String::new(), role: Role::Terminal(size), confinement: Confinement };
    cx.start_child(Sole, child, launch).unwrap();
    cx.model[Launches].starts.insert(child, Start { how: How::Sent, holder });
    cx.model[Probe].set(&format!("child.{n}"), &child.get().to_string());
    child
}
pub fn let_go(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(start) = cx.model[Launches].starts.remove(&child) else { return };
    terminal::is_let_go(cx, child);
    if cx.model[Terminals].holder() == Some(start.holder) {
        cx.release_child(Sole, child);
    }
}

impl Domain for Launches {
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        use terminal::News as T;
        match news.of() {
            Some(T::Attached { holder, children }) => settle(cx, *holder, children),
            Some(T::Started { child, fate }) => answered(cx, *child, *fate),
            Some(T::Refused { child, .. }) if cx.model[Launches].get(*child).is_some_and(|start| start.how == How::Sent) => goes(cx, *child, "failed"),
            Some(T::Exited { child, exit }) => over(cx, *child, *exit),
            _ => {}
        }
        if let Some(news) = news.of::<T>() {
            cx.model[Probe].adds("holder", &format!("{news:?}"));
        }
    }
}
fn settle(cx: &mut Cx<'_>, holder: Instance, all: &[(ChildKey, Kind, ChildRecord)]) {
    let there: BTreeMap<_, _> = all.iter().map(|(child, _, record)| (*child, terminal::fate(record))).collect();
    // (they were told of already, and the holder has them no more)
    let known: BTreeMap<_, _> = cx.model[Terminals].ended().filter(|(child, _)| !there.contains_key(child)).collect();
    known.iter().for_each(|(child, exit)| over(cx, *child, *exit));
    let nobodys: Vec<_> = there.keys().copied().filter(|child| cx.model[Launches].get(*child).is_none()).collect();
    nobodys.into_iter().for_each(|child| cx.release_child(Sole, child));
    let starts: Vec<_> = cx.model[Launches].starts.iter().filter(|it| !known.contains_key(it.0)).map(|(child, start)| (*child, start.clone())).collect();
    for (child, start) in starts {
        let is_its = start.holder == holder;
        match (start.how, there.get(&child).filter(|_| is_its)) {
            (How::Over(_) | How::Runs(_), Some(_)) => {}
            (How::Over(exit), None) => over(cx, child, exit),
            (_, Some(fate)) => answered(cx, child, *fate),
            (How::Sent, None) if is_its => goes(cx, child, "failed"),
            (_, None) => over(cx, child, None),
        }
    }
    terminal::settled(cx, all, |model, child| model[Launches].get(child).is_some());
}
fn answered(cx: &mut Cx<'_>, child: ChildKey, fate: Fate) {
    let Some(start) = cx.model[Launches].starts.change(&child) else { return };
    match (start.how, fate) {
        (How::Sent, Fate::Starting) => start.how = How::Starts,
        (How::Sent | How::Starts, Fate::Ran(program) | Fate::Ended(program)) => {
            start.how = How::Runs(program);
            cx.model[Probe].adds("launched", &format!("{} runs {} {}", child.get(), program.pid, program.started));
        }
        (How::Sent | How::Starts, Fate::Failed { .. }) => goes(cx, child, "failed"),
        (How::Starts | How::Runs(_) | How::Over(_), _) => {}
    }
}
fn over(cx: &mut Cx<'_>, child: ChildKey, exit: Option<Exit>) {
    let Some(start) = cx.model[Launches].starts.change(&child) else { return };
    start.how = How::Over(exit);
    if cx.model[Probe].row("keeps").is_none() {
        return goes(cx, child, &format!("over {exit:?}"));
    }
    cx.model[Probe].adds("launched", &format!("{} over {exit:?}", child.get()));
}
/// Its tab goes with it.
fn goes(cx: &mut Cx<'_>, child: ChildKey, how: &str) {
    cx.model[Probe].adds("launched", &format!("{} {how}", child.get()));
    cx.model[Probe].rows().remove_each(|name, row| name.starts_with("child.") && *row == child.get().to_string());
    let_go(cx, child);
}
