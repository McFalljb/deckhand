//! **All that an agent gave its starter, if no answer has room for it:** a file of its own in Deckhand's folder, for this user alone. It is written as
//! soon as the result is there, named once it is (`Known::result_file`), and goes with the agent's record. What is secret was hidden
//! before the result was written down anywhere.
//!
//! A file without a record is one that a core left which ended in between. Each core looks for those once, when the first agent starts that can
//! have a file.

use std::{sync::Arc, time::Duration};

use deckhand_protocol::{command::desk::Done, error::Refusal, id::AgentId};

use crate::{
    activity,
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Inside, Last, Listed, New, NewFile, Reach, folders_above, not_made},
        },
        on,
    },
    harness,
    model::{Model, place::Place},
};

fn folder(model: &Model) -> Place {
    model.engine.data().inside("v2/results").expect("a short name")
}
fn file(model: &Model, agent: AgentId) -> Place {
    folder(model).inside(&format!("{agent}.txt")).expect("a short name")
}
fn has_row(model: &Model, agent: AgentId) -> bool {
    model.sessions.children.get(&agent).is_some()
}

/// Its result is there, if it is.
pub(super) fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    let Some(text) = activity::long_result(cx.model, agent).filter(|_| has_row(cx.model, agent)).map(|text| Arc::from(text.as_bytes())) else { return };
    let mut has_file = false;
    activity::known(cx, agent, |its| has_file = its.result_file.is_some());
    let child = harness::started(cx.model, agent).map(|its| its.child);
    if let (false, Some(child)) = (has_file, child) {
        let to = file(cx.model, agent);
        // (if it can't be written now, `agent.status` still has all of it, and names no file)
        _ = cx.begin(on::work(Writes { to: to.clone(), text }), Written { agent, child, to });
    }
}
/// Its record is gone.
pub(super) fn goes(cx: &mut Cx<'_>, agent: AgentId) {
    removes(cx, vec![file(cx.model, agent)]);
}
pub(super) fn sweeps(cx: &mut Cx<'_>) {
    if cx.model.sessions.swept.insert((), ()).is_none() {
        let at = folder(cx.model);
        _ = cx.begin(on::work(Lists(at)), Left);
    }
}
fn removes(cx: &mut Cx<'_>, all: Vec<Place>) {
    if !all.is_empty() {
        _ = cx.begin(on::work(Removes(all)), Removed);
    }
}

fn takes_away(files: &mut dyn Files, at: &Place) {
    if let Some(is) = files.at(at, Last::Itself).ok().and_then(|found| found.is) {
        // (one that is in use is looked for once more by the next core)
        _ = files.remove(&Listed { item: files::Item { at: at.clone(), is }, inside: Inside::All, entries: vec![] });
    }
}
#[derive(Clone, PartialEq)]
struct Writes {
    to: Place,
    text: Arc<[u8]>,
}
/// (Without the text: this ends in logs.)
impl std::fmt::Debug for Writes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Writes({:?}, {} bytes)", self.to, self.text.len())
    }
}
impl Work for Writes {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let files = outside.files();
        // (that of its last run, or of a core that ended right after it)
        takes_away(files, &self.to);
        let made = folders_above(files, &self.to).1.and_then(|()| files.make(&self.to, &New::File(NewFile { text: self.text, mode: 0o600 })));
        made.map(drop).map_err(|not| not_made(self.to.name(), &not))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Written {
    agent: AgentId,
    child: deckhand_holder_wire::ChildKey,
    to: Place,
}
impl Step for Written {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        if !has_row(cx.model, self.agent) {
            removes(cx, vec![self.to]);
        } else if self.still(cx) {
            activity::known(cx, self.agent, |its| its.result_file = Some(self.to));
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Written {
    /// (It hasn't begun another run.)
    fn still(&self, cx: &Cx<'_>) -> bool {
        let is_its = harness::started(cx.model, self.agent).is_some_and(|its| its.child == self.child) && harness::begins(cx.model, self.agent).is_none();
        is_its && has_row(cx.model, self.agent) && activity::long_result(cx.model, self.agent).is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Removes(Vec<Place>);
impl Work for Removes {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        self.0.iter().for_each(|at| takes_away(outside.files(), at));
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Removed;
impl Step for Removed {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Removed {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Lists(Place);
impl Work for Lists {
    type Made = Vec<String>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<String>, Refusal> {
        let all = outside.files().list(&self.0, &Reach { entries: 10_000, depth: 0, enters: &|_| false })?;
        Ok(all.entries.iter().filter_map(|it| it.way.text().map(String::from)).collect())
    }
}
/// What is there, and may be nobody's. **That is asked now, and not when somebody went to look:** each has its row before it has a file.
#[derive(Debug, Clone, PartialEq)]
struct Left;
impl Step for Left {
    type Came = Vec<String>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<String>, Refusal>) -> Outcome<Done> {
        let is_kept = |name: &String| name.strip_suffix(".txt").and_then(|agent| agent.parse().ok()).is_some_and(|agent| has_row(cx.model, agent));
        // (as long as nobody has given a long result there is no such folder)
        let nobodys: Vec<_> = came.unwrap_or_default().iter().filter(|name| !is_kept(name)).filter_map(|name| folder(cx.model).inside(name)).collect();
        removes(cx, nobodys);
        Ok(Done {}.into())
    }
}
impl Unasked for Left {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
