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
//! A tab without an agent is followed by its dot. Whoever has the tabs says what becomes of it: `tab_changed`, `tab_went`.

use std::collections::BTreeSet;

use deckhand_protocol::{
    activity::{ActivityState, NonEmpty},
    agent::{AgentRef, NewsItem, WatchNews, Watched, WatchedFor},
    authority::Target,
    caller::Caller,
    command::agents::{AgentUnwatch, AgentWatch, OneAgent, WatchReply, WatchRow},
    error::{ErrorCode, Refusal},
    id::{AgentId, TabId},
    text::{Line, Text},
    view::Mark,
    which::OrAll,
};

use super::{
    Activity,
    news::{Reader, Voice, puts},
    shown,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::WATCHES_MAX,
    model::Model,
    tables::TABS,
    views::See,
};

/// Whoever stands above `activity` and has the tabs, like `sessions`. `tables::TABS` names them.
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
    TABS.iter().find_map(|tabs| tabs.look(see, tab))
}
/// Which agent somebody means, or which tab if none is in it.
pub(super) fn find(see: &See<'_>, which: AgentRef) -> Result<Watched, Refusal> {
    match which {
        AgentRef::Tab(tab) if shown::in_tab(see.model, tab).is_none() && look(see, tab).is_some() => Ok(Watched::Tab(tab)),
        which => shown::find(see, which).map(Watched::Agent),
    }
}
pub(super) fn target_of(see: &See<'_>, which: AgentRef) -> Result<Target, Refusal> {
    match find(see, which)? {
        Watched::Agent(agent) => Ok(shown::target(see, agent)),
        Watched::Tab(tab) => Ok(look(see, tab).expect("just found").target),
    }
}

// ---- what is so

/// Whether that is so of an agent that does this. One that `answers`, and does nothing, hasn't given yet what it was started for.
fn is_so(wish: WatchedFor, now: &ActivityState, answers: bool) -> bool {
    match wish {
        WatchedFor::Exited => matches!(now, ActivityState::Exited(_)),
        WatchedFor::NeedsUser => matches!(now, ActivityState::NeedsUser(_)),
        // (whoever has ended or can't go on is at work no longer)
        WatchedFor::Finished => matches!(now, ActivityState::Exited(_) | ActivityState::Parked(_)) || matches!(now, ActivityState::Idle(_)) && !answers,
    }
}
/// What of `on` is so. If several are, what matters most.
fn first(on: &[WatchedFor], is_so: impl Fn(WatchedFor) -> bool) -> Option<WatchedFor> {
    [WatchedFor::Exited, WatchedFor::NeedsUser, WatchedFor::Finished].into_iter().find(|wish| on.contains(wish) && is_so(*wish))
}
/// What of all that is so of this agent now. One that is idle and is told something in a moment goes on.
pub(super) fn is_now(its: &Activity, agent: AgentId) -> Option<WatchedFor> {
    let doing = its.doing.get(&agent)?;
    first(WatchedFor::ALL, |wish| is_so(wish, &doing.is, doing.activity.answers())).filter(|so| *so != WatchedFor::Finished || !its.is_woken(agent))
}
/// The same of a tab without an agent.
fn is_so_of_a_tab(wish: WatchedFor, mark: Mark) -> bool {
    match wish {
        WatchedFor::Finished => !matches!(mark, Mark::Working | Mark::Waiting),
        WatchedFor::NeedsUser => matches!(mark, Mark::Waiting | Mark::Question),
        WatchedFor::Exited => mark == Mark::Exited,
    }
}
/// What a reader is told of it. `happened`: nothing of it, if they can't follow it any more.
pub(super) fn news_of(model: &Model, reader: Reader, what: Watched, happened: Option<WatchedFor>) -> NewsItem {
    let its = &model.activity;
    let who = match reader {
        Reader::Agent(agent) => its.doing.get(&agent).map(|doing| Caller::Agent { agent, role: doing.activity.role() }),
        Reader::Request(_) => its.waits.get(&reader).map(|open| open.who.clone()),
    };
    let see = See { model, who: who.as_ref().expect("somebody reads it") };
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

/// This agent does something else now. `told`: whoever started it, if they are told of that already.
pub(super) fn looks(cx: &mut Cx<'_>, agent: AgentId, now: &ActivityState, told: Option<AgentId>) {
    let answers = cx.model.activity.answers(agent);
    tells(cx, Watched::Agent(agent), told, matches!(now, ActivityState::Exited(_)), |on| first(on, |wish| is_so(wish, now, answers)));
}
/// It is gone for good.
pub(super) fn went(cx: &mut Cx<'_>, agent: AgentId) {
    tells(cx, Watched::Agent(agent), None, true, |_| None);
}
/// **Whoever has the tabs says so** when the dot of one without an agent changes, in that unit.
pub fn tab_changed(cx: &mut Cx<'_>, tab: TabId, from: Mark, to: Mark) {
    let what = Watched::Tab(tab);
    tells(cx, what, None, to == Mark::Exited, |on| WatchRow { what, on: on.to_vec() }.told_by(from, to));
}
/// And when one closes, or an agent is in it now: before the tab goes.
pub fn tab_went(cx: &mut Cx<'_>, tab: TabId) {
    tells(cx, Watched::Tab(tab), None, true, |on| on.contains(&WatchedFor::Exited).then_some(WatchedFor::Exited));
}
/// To each who watches it or waits for it: what of their wishes `fires`. `is_over`: nothing more comes of it, so no watch of it stays.
fn tells(cx: &mut Cx<'_>, what: Watched, told: Option<AgentId>, is_over: bool, fires: impl Fn(&[WatchedFor]) -> Option<WatchedFor>) {
    let its = &cx.model.activity;
    let watching = its.watches.iter().filter(|(_, rows)| rows.iter().any(|row| row.what == what)).map(|(agent, _)| Reader::Agent(*agent));
    let waiting = its.waits.iter().filter(|(_, open)| open.is_about(what)).map(|(reader, _)| *reader);
    for reader in watching.chain(waiting).collect::<BTreeSet<_>>() {
        let its = &mut cx.model.activity;
        let own = if let Reader::Agent(agent) = reader { Some(agent) } else { None };
        let row = own.and_then(|own| its.watches.get(&own)?.iter().find(|row| row.what == what).cloned());
        let waits = its.waits.get(&reader).is_some_and(|open| open.is_about(what));
        let watched = row.as_ref().and_then(|row| fires(&row.on));
        let happened = watched.or_else(|| fires(WatchedFor::ALL).filter(|_| waits));
        if let Some(own) = own.filter(|_| row.is_some() && (watched.is_some() || is_over)) {
            its.is_watched_no_more(own, what);
        }
        if (happened.is_some() || is_over) && (own.is_none() || own != told) {
            let news = news_of(cx.model, reader, what, happened);
            puts(cx, reader, news, Voice::Wakes);
        }
    }
}
/// It watches nothing any more.
pub(super) fn ends(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.watches.remove(&agent);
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
    see.model.activity.watches.get(&agent).into_iter().flatten().filter(|row| is_shown(row)).cloned().collect()
}

// ---- the commands

/// The caller, if it is an agent of this machine.
fn itself(cx: &Cx<'_>) -> Result<AgentId, Refusal> {
    match cx.caller {
        Caller::Agent { agent, .. } if cx.model.activity.agents.get(agent).is_some() => Ok(*agent),
        _ => Err(Refusal::new(ErrorCode::Unsupported, "Only an agent of this machine can be told of another one later.")),
    }
}
impl Handle for AgentWatch {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target_of(&cx.see(), self.agent)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WatchReply> {
        let own = itself(cx)?;
        let (see, on) = (cx.see(), self.on.as_ref().map_or(WatchedFor::ALL, NonEmpty::as_slice));
        let what = find(&see, self.agent)?;
        let is_so = |wish: &WatchedFor| match what {
            Watched::Agent(agent) => cx.model.activity.doing.get(&agent).is_some_and(|doing| is_so(*wish, &doing.is, doing.activity.answers())),
            Watched::Tab(tab) => look(&see, tab).is_some_and(|tab| is_so_of_a_tab(*wish, tab.mark)),
        };
        if what == Watched::Agent(own) {
            return Err(Refusal::new(ErrorCode::WrongKind, "This is you. What you have started you are told of without a watch."));
        }
        if is_so(&WatchedFor::Exited) {
            return Err(Refusal::new(ErrorCode::Gone, "It has ended already, so nothing more happens there."));
        }
        // (each once, in one order, however it was asked)
        let (already, on): (Vec<WatchedFor>, Vec<_>) = WatchedFor::ALL.iter().filter(|wish| on.contains(wish)).partition(|wish| is_so(wish));
        let its = &mut cx.model.activity;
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
impl Handle for AgentUnwatch {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WatchReply> {
        let own = itself(cx)?;
        match self.which {
            OrAll::All(_) => ends(cx, own),
            // (one that is gone by now isn't watched any more either)
            OrAll::This(OneAgent { agent }) => {
                if let Ok(what) = find(&cx.see(), agent) {
                    cx.model.activity.is_watched_no_more(own, what);
                }
            }
        }
        Ok(WatchReply { watching: watched_by(&cx.see(), own), already: None }.into())
    }
}

pub(super) fn check(model: &Model) {
    let its = &model.activity;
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
