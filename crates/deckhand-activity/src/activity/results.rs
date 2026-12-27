//! **All that an agent gave its starter, if no piece of news has room for it:** a file for this user alone, `v2/results/AGENT/RUN.txt`. It is
//! there before whoever started it hears of the end (`agents::rests`), and says so (`Known::result_file`). Each result has a name of its own
//! and is never written again: whoever was told of it can read it as long as the agent's record is there. What is secret was hidden before the
//! result was written down anywhere.
//!
//! `Activity::files` says who has some, from before the first is written until they are gone. So the next core knows what one left that ended in
//! between.

use std::{sync::Arc, time::Duration};

use deckhand_protocol::{
    command::desk::Done,
    error::{ErrorCode, Refusal},
    id::AgentId,
    text::HostPath,
};

use super::{
    Activity,
    agents::{self, Said},
    fits::PIECE_BYTES_MAX,
    shown::{as_reader, is_told_all},
};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{New, NewFile, Reach, folders_above, not_made},
        },
        on,
    },
    model::{Model, place::Place},
    views::See,
};

fn folder_of(model: &Model, agent: AgentId) -> Place {
    model.engine.data().inside(&format!("v2/results/{agent}")).expect("a short name")
}
/// The file with all that it gave, for whoever is told all of it.
pub(super) fn file_of(see: &See<'_>, agent: AgentId) -> Option<HostPath> {
    see.model[Activity].agents.get(&agent)?.known.result_file.as_ref().filter(|_| is_told_all(see)).and_then(|file| see.host(file))
}
pub(super) fn file_for(model: &Model, to: AgentId, agent: AgentId) -> Option<HostPath> {
    as_reader(model, to).and_then(|who| file_of(&See { model, who: &who, client: None }, agent))
}

/// It has given its result. If that is long and it has no tab, it is written, and its end waits for that.
pub(super) fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &cx.model[Activity];
    let child = its.agents.get(&agent).filter(|row| row.known.tab.is_none() && row.known.result_file.is_none()).and_then(agents::Agent::child);
    let text = its.results.get(&agent).map(Said::as_str).filter(|text| text.len() > PIECE_BYTES_MAX).map(|text| Arc::from(text.as_bytes()));
    let Some((child, text)) = child.zip(text) else { return };
    // (the core before can have written it already, and ended before anybody knew: so not by a clock, which can say the same again)
    let to = folder_of(cx.model, agent).inside(&format!("{}-{}.txt", child.get(), cx.nonce())).expect("a short name");
    let is_begun = cx.begin(on::work(Results::Writes(to.clone(), text)), Then::Names(agent, to.clone())).is_ok();
    let its = &mut cx.model[Activity];
    its.files.insert(agent, ());
    its.doing.change(&agent).into_iter().for_each(|doing| doing.writes = is_begun.then(|| to.clone()));
}
/// Its record is gone. (What can't be removed the next core tries once more.)
pub(super) fn goes(cx: &mut Cx<'_>, agent: AgentId) {
    if cx.model[Activity].files.get(&agent).is_some() {
        _ = cx.begin(on::work(Results::Removes(folder_of(cx.model, agent))), Then::Forgets(agent));
    }
}
/// What the core before was at.
pub(super) fn start(cx: &mut Cx<'_>) {
    let long: Vec<_> = cx.model[Activity].doing.iter().map(|(agent, _)| *agent).collect();
    long.into_iter().for_each(|agent| comes(cx, agent));
    let gone: Vec<_> = cx.model[Activity].files.iter().map(|(agent, _)| *agent).filter(|agent| !agents::is_there(cx.model, *agent)).collect();
    gone.into_iter().for_each(|agent| goes(cx, agent));
}

#[derive(Clone, PartialEq)]
enum Results {
    Writes(Place, Arc<[u8]>),
    Removes(Place),
}
/// (Without the text: this ends in logs.)
impl std::fmt::Debug for Results {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Writes(at, _) | Self::Removes(at)) = self;
        write!(f, "Results({at:?})")
    }
}
impl Work for Results {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let files = outside.files();
        match self {
            Self::Writes(to, text) => {
                let made = folders_above(files, &to).1.and_then(|()| files.make(&to, &New::File(NewFile { text, mode: 0o600 })));
                made.map(drop).map_err(|not| not_made(to.name(), &not))
            }
            Self::Removes(at) => match files.list(&at, &Reach { entries: 10_000, depth: 0, enters: &|_| false }) {
                Ok(all) => files.remove(&all).map_err(|not| not_made(at.name(), &not)),
                // (it could never be written)
                Err(why) if why.code() == ErrorCode::NotFound => Ok(()),
                Err(why) => Err(why),
            },
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
enum Then {
    /// It is this agent's.
    Names(AgentId, Place),
    Forgets(AgentId),
}
impl Step for Then {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        match self {
            Self::Names(agent, _) if !agents::is_there(cx.model, agent) => goes(cx, agent),
            // (if it can't be written, `agent.status` still has it, and names no file)
            Self::Names(agent, to) => agents::is_written(cx, agent, to, came.is_ok()),
            // (one that is still being written comes after this, and then goes, too)
            Self::Forgets(agent) => _ = (came.is_ok() && !cx.waiting::<Self>().any(|it| matches!(it, Self::Names(of, _) if *of == agent))).then(|| cx.model[Activity].files.remove(&agent)),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Then {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
