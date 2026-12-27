//! `agent.watch`: told once when another agent finishes, needs the user or ends. And the same for a `wait` that is for an agent, as long as
//! that lasts.
//!
//! **A watch counts from now.** What is so already is said in the answer and isn't watched, in one unit: so nothing falls between a look and
//! the watch. It goes on with a new run of the core, and ends with the conversation of whoever watches.
//!
//! **Whether they may know of that agent is asked twice:** when they ask for it, and when they are told. If they may not any more by then,
//! they hear that they can't follow it, and nothing else.
//!
//! What an agent started it is told of without a watch (`agents::tells_home`). If it watches that one or waits for it as well, that is one
//! piece of news, not two.
//!
//! A tab without an agent is followed by its dot, by the same question ([`so_now`]). Whoever has the tabs says when to ask it:
//! `tab_changed`, `tab_went`.

use std::collections::BTreeSet;

use deckhand_protocol::{
    activity::{ActivityState, Idle, NonEmpty},
    agent::{AgentRef, NewsItem, TurnEnd, WatchNews, Watched, WatchedFor},
    authority::Target,
    caller::Caller,
    command::agents::{AgentUnwatch, AgentWatch, OneAgent, WatchReply, WatchRow},
    error::{ErrorCode, Refusal},
    id::{AgentId, TabId},
    text::{Line, Text},
    view::Mark,
    which::OrAll,
};

use super::{Activity, above, shown, wait, wait::Reader};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::WATCHES_MAX,
    model::Model,
    views::See,
};

/// Whoever stands above `activity` and has the tabs, like `sessions`. `AllAbove` names them.
pub trait Tabs: Sync {
    /// The tab as it is now, if there is one. It is asked only for those in which there is no agent.
    fn look(&self, see: &See<'_>, tab: TabId) -> Option<Tab>;
}
pub struct Tab {
    pub mark: Mark,
    pub title: Line,
    /// What a command is about that is about this tab as about an agent, for whoever asks.
    pub target: Target,
}

// ---- whom somebody means

fn look(see: &See<'_>, tab: TabId) -> Option<Tab> {
    above(see.model).tabs.iter().find_map(|tabs| tabs.look(see, tab))
}
/// Which agent somebody means, or which tab if none is in it.
pub(super) fn find(see: &See<'_>, which: AgentRef) -> Result<Watched, Refusal> {
    match which {
        AgentRef::Tab(tab) if shown::in_tab(see.model, tab).is_none() && look(see, tab).is_some() => Ok(Watched::Tab(tab)),
        // (of all others that are hidden `authority` says the same. Of Atlas that depends on the command, and `agent.send` says what would help)
        which => shown::find(see, which).and_then(|agent| if shown::is_hidden_atlas(see, agent) { Err(shown::no_such_agent()) } else { Ok(Watched::Agent(agent)) }),
    }
}
pub(super) fn target_of(see: &See<'_>, which: AgentRef) -> Result<Target, Refusal> {
    match find(see, which)? {
        Watched::Agent(agent) => Ok(shown::target(see, agent)),
        Watched::Tab(tab) => Ok(look(see, tab).expect("just found").target),
    }
}

// ---- what is so

/// **What it is like now:** which of the three are so, first what matters most. A watch asks this, and a `wait`, when they begin and whenever
/// something becomes of it. As long as it hasn't `Finished`, something can still come of it.
pub(super) fn so_now(model: &Model, what: Watched) -> Vec<WatchedFor> {
    let of_an_agent = |agent| {
        let its = &model[Activity];
        let is = its.doing.get(&agent).map(|doing| &doing.is);
        let gone = matches!(is, Some(ActivityState::Exited(_)));
        let comes = its.to_come.range((agent, "")..).next().is_some_and(|((of, _), ())| *of == agent);
        // (a turn that ended with a question is over, and nothing goes on without an answer)
        let asks = matches!(is, Some(ActivityState::NeedsUser(_))) || !comes && matches!(is, Some(ActivityState::Idle(Idle { after: Some(TurnEnd::Question) })));
        // (one that is to give a result hasn't done so while it is idle. And one that is told something in a moment goes on)
        let rests = matches!(is, Some(ActivityState::Idle(_))) && !its.answers(agent) && !its.is_woken(agent);
        (gone, asks, gone || !comes && (rests || matches!(is, Some(ActivityState::Parked(_)))))
    };
    let of_a_tab = |tab| {
        let mark = look(&See { model, who: &Caller::Core {}, client: None }, tab).map(|tab| tab.mark);
        (mark == Some(Mark::Exited), matches!(mark, Some(Mark::Waiting | Mark::Question)), !matches!(mark, None | Some(Mark::Working | Mark::Waiting)))
    };
    let (exited, needs_user, finished) = match what {
        Watched::Agent(agent) => of_an_agent(agent),
        Watched::Tab(tab) => of_a_tab(tab),
    };
    let all = [(WatchedFor::Exited, exited), (WatchedFor::NeedsUser, needs_user), (WatchedFor::Finished, finished)];
    all.into_iter().filter(|(_, is_so)| *is_so).map(|(it, _)| it).collect()
}
/// The first of these that somebody wants to hear of.
fn first(so: &[WatchedFor], on: &[WatchedFor]) -> Option<WatchedFor> {
    so.iter().copied().find(|it| on.contains(it))
}
/// What this reader is told at once of what it begins to wait for.
pub(super) fn already(model: &Model, reader: Reader, what: Watched) -> Option<NewsItem> {
    let happened = first(&so_now(model, what), wait::wants(&model[Activity], reader, what))?;
    Some(news_of(model, reader, what, Some(happened)))
}
/// What a reader is told of it. `happened`: nothing of it, if they can't follow it any more.
pub(super) fn news_of(model: &Model, reader: Reader, what: Watched, happened: Option<WatchedFor>) -> NewsItem {
    let its = &model[Activity];
    let who = match reader {
        Reader::Agent(agent) => shown::as_reader(model, agent),
        Reader::Request(_) => its.waits.get(&reader).map(|open| open.who.clone()),
    };
    let see = See { model, who: who.as_ref().expect("somebody reads it"), client: None };
    let nothing = WatchNews { what, title: None, happened: None, result: None };
    NewsItem::Watch(match what {
        Watched::Agent(agent) if its.agents.get(&agent).is_some() && shown::is_shown(&see, agent) => {
            let said = || its.doing.get(&agent)?.activity.last_words().map(|words| Text::new(words.as_str()).expect("a line is one"));
            let result = its.result(agent).or_else(said).filter(|_| happened.is_some() && shown::is_told_all(&see));
            WatchNews { title: Some(its.title(agent)), happened, result, ..nothing }
        }
        Watched::Tab(tab) if shown::is_tab_shown(&see, tab) => WatchNews { title: look(&see, tab).map(|tab| tab.title), happened, ..nothing },
        Watched::Agent(_) | Watched::Tab(_) => nothing,
    })
}

// ---- what becomes of it

/// Something may have become of this agent. `told`: whoever started it, if they are told of that already.
pub(super) fn looks(cx: &mut Cx<'_>, agent: AgentId, told: Option<AgentId>) {
    let what = Watched::Agent(agent);
    tells(cx, what, &so_now(cx.model, what), false, told);
}
/// **Whoever stands above and has something for an agent that it will hear of by itself says so,** each under its own name (`what`), and
/// says when that is over. Until then the agent isn't done, however idle it is.
pub fn more_comes(cx: &mut Cx<'_>, agent: AgentId, what: &'static str, comes: bool) {
    let its = &mut cx.model[Activity].to_come;
    if its.get(&(agent, what)).is_some() == comes {
        return;
    }
    if comes {
        its.insert((agent, what), ());
    } else {
        its.remove(&(agent, what));
        looks(cx, agent, None);
    }
}
/// It is gone for good.
pub(super) fn went(cx: &mut Cx<'_>, agent: AgentId) {
    tells(cx, Watched::Agent(agent), &[], true, None);
}
/// **Whoever has the tabs says so** when the dot of one without an agent has changed, in that unit.
pub fn tab_changed(cx: &mut Cx<'_>, tab: TabId) {
    let what = Watched::Tab(tab);
    tells(cx, what, &so_now(cx.model, what), false, None);
}
/// And when one closes, or an agent is in it now: before the tab goes.
pub fn tab_went(cx: &mut Cx<'_>, tab: TabId) {
    tells(cx, Watched::Tab(tab), &[WatchedFor::Exited], true, None);
}
/// To each who watches it or waits for it: what of their wishes is `so`, once. `is_over`: nothing more comes of it, so no watch of it
/// stays.
fn tells(cx: &mut Cx<'_>, what: Watched, so: &[WatchedFor], is_over: bool, told: Option<AgentId>) {
    let is_over = is_over || so.contains(&WatchedFor::Exited);
    let its = &cx.model[Activity];
    let watching = its.watches.iter().filter(|(_, rows)| rows.iter().any(|row| row.what == what)).map(|(agent, _)| Reader::Agent(*agent));
    let waiting = its.waits.iter().filter(|(_, open)| open.is_about(what)).map(|(reader, _)| *reader);
    for reader in watching.chain(waiting).collect::<BTreeSet<_>>() {
        let its = &mut cx.model[Activity];
        let own = if let Reader::Agent(agent) = reader { Some(agent) } else { None };
        let row = own.and_then(|own| its.watches.get(&own)?.iter().find(|row| row.what == what).cloned());
        let waits = its.waits.get(&reader).is_some_and(|open| open.is_about(what));
        let watched = row.as_ref().and_then(|row| first(so, &row.on));
        let happened = watched.or_else(|| first(so, wait::wants(its, reader, what)).filter(|_| waits));
        if let Some(own) = own.filter(|_| row.is_some() && (watched.is_some() || is_over)) {
            its.is_watched_no_more(own, what);
        }
        if (happened.is_some() || is_over) && (own.is_none() || own != told) {
            let news = news_of(cx.model, reader, what, happened);
            wait::says(cx, reader, news);
        }
    }
}
/// It watches nothing any more.
pub(super) fn ends(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model[Activity].watches.remove(&agent);
}
impl Activity {
    fn is_watched_no_more(&mut self, by: AgentId, what: Watched) {
        let mut rows = self.watches.get(&by).cloned().unwrap_or_default();
        rows.retain(|row| row.what != what);
        self.watches_now(by, rows);
    }
    /// (An agent that watches nothing has no row.)
    fn watches_now(&mut self, by: AgentId, rows: Vec<WatchRow>) {
        if rows.is_empty() { drop(self.watches.remove(&by)) } else { drop(self.watches.insert(by, rows)) }
    }
}
/// What this agent watches, of those that it may still see.
pub(super) fn watched_by(see: &See<'_>, agent: AgentId) -> Vec<WatchRow> {
    let is_shown = |row: &WatchRow| match row.what {
        Watched::Agent(agent) => shown::is_shown(see, agent),
        Watched::Tab(tab) => shown::is_tab_shown(see, tab),
    };
    see.model[Activity].watches.get(&agent).into_iter().flatten().filter(|row| is_shown(row)).cloned().collect()
}

// ---- the commands

/// The caller, if it is an agent of this machine.
fn itself(cx: &Cx<'_>) -> Result<AgentId, Refusal> {
    match cx.caller {
        Caller::Agent { agent, .. } if cx.model[Activity].agents.get(agent).is_some() => Ok(*agent),
        _ => Err(Refusal::new(ErrorCode::Unsupported, "Only an agent of this machine can be told of another one later.")),
    }
}
impl Handle<Activity> for AgentWatch {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target_of(&cx.see(), self.agent)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WatchReply> {
        let own = itself(cx)?;
        let (see, on) = (cx.see(), self.on.as_ref().map_or(WatchedFor::ALL, NonEmpty::as_slice));
        let what = find(&see, self.agent)?;
        let so = so_now(cx.model, what);
        if what == Watched::Agent(own) {
            return Err(Refusal::new(ErrorCode::WrongKind, "This is you. What you have started you are told of without a watch."));
        }
        if so.contains(&WatchedFor::Exited) {
            return Err(Refusal::new(ErrorCode::Gone, "It has ended already, so nothing more happens there."));
        }
        // (each once, in one order, however it was asked)
        let (already, on): (Vec<WatchedFor>, Vec<_>) = WatchedFor::ALL.iter().filter(|wish| on.contains(wish)).partition(|wish| so.contains(wish));
        let its = &mut cx.model[Activity];
        let mut rows = its.watches.get(&own).cloned().unwrap_or_default();
        rows.retain(|row| row.what != what);
        if !on.is_empty() {
            if rows.len() >= WATCHES_MAX {
                return Err(Refusal::new(ErrorCode::QueueFull, format!("You watch {WATCHES_MAX} already. End one of those first.")));
            }
            rows.push(WatchRow { what, on });
        }
        its.watches_now(own, rows);
        Ok(WatchReply { watching: watched_by(&cx.see(), own), already: (!already.is_empty()).then_some(already) }.into())
    }
}
impl Handle<Activity> for AgentUnwatch {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WatchReply> {
        let own = itself(cx)?;
        match self.which {
            OrAll::All(_) => ends(cx, own),
            // (one that is gone by now isn't watched any more either)
            OrAll::This(OneAgent { agent }) => {
                if let Ok(what) = find(&cx.see(), agent) {
                    cx.model[Activity].is_watched_no_more(own, what);
                }
            }
        }
        Ok(WatchReply { watching: watched_by(&cx.see(), own), already: None }.into())
    }
}

pub(super) fn check(model: &Model) {
    let its = &model[Activity];
    for (agent, rows) in its.watches.iter() {
        assert!(its.agents.get(agent).is_some() || its.agents.has_unread(), "{agent} is gone, and watches somebody");
        assert!(!rows.is_empty() && rows.len() <= WATCHES_MAX, "{agent} watches nobody, or too many");
        for (i, row) in rows.iter().enumerate() {
            assert!(!row.on.is_empty() && rows[..i].iter().all(|other| other.what != row.what), "{agent} watches one twice, or for nothing");
            if let Watched::Agent(other) = row.what {
                let is_there = its.doing.get(&other).is_some_and(|doing| !matches!(doing.is, ActivityState::Exited(_)));
                assert!(other != *agent && (is_there || its.agents.has_unread()), "{agent} watches itself, or one that has ended");
            }
        }
    }
}
