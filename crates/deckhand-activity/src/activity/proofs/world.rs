//! **Everybody is told what is so, and nobody what they may not know.** Agent 1 and all that can happen around it, beside a plain
//! account of the same (`Truth`), which knows nothing of moments, ids or late hooks.
//!
//! | Judged | What |
//! |---|---|
//! | always | nobody gets the id or a text of an agent that is hidden from them. (But whoever started it hears that it ended or can't be followed: that names it, and says no more) |
//! | always | nobody is told at the start of a conversation what is for a newer one, and whoever begins one is told |
//! | always | whoever started an agent hears of each turn and each run of it once, when it is over. No task's end is told twice |
//! | when all has arrived | what 1 does, its conversation, what runs in it, and whose each agent is. After a restart, too, and what goes on has the id that it had |
//! | when all has arrived | of each task that was seen to run and doesn't any more 1 was told. Nobody sees that an agent is over of which more can come |
//!
//! Each agent's texts have its mark. All are of one harness, so one is hidden from another if their accounts differ.

use std::collections::BTreeSet;

use deckhand_protocol::{
    id::TaskId,
    message::{ResultMessage, Said as Answered},
    news::WAITING_MAX,
};

use super::*;

/// Who looks on: an agent that may see all of its own account.
const READER: u64 = 50;
/// How `Truth` names a hook that is on its way.
type Way = (usize, Option<usize>);

/// What 1's harness does.
#[derive(Debug, Clone)]
enum Thing {
    TurnBegins,
    TurnEnds(&'static str),
    Begins(&'static str),
    Ends(&'static str),
    /// A subagent goes on in the background.
    GoesBehind(&'static str),
    Opens(&'static str),
    Closes(&'static str),
    /// It says what runs in the background. `true`: with what has just ended.
    Lists(bool),
    Spends,
}
#[derive(Debug, Clone)]
enum ChildDoes {
    Works,
    Stops(&'static str),
    /// Whoever reads what a program printed finds a result there, or is at its end. Of so many programs ago.
    Gives(usize),
    IsRead(usize),
    /// `None`: nobody knows how.
    Ends(Option<bool>),
    GoesOn,
    Clears,
}
/// `way`: so many steps later it comes, and perhaps again so many after that.
#[derive(Debug, Clone)]
enum Step {
    Does {
        things: Vec<Thing>,
        way: Way,
    },
    /// Another conversation, with the same id or another one.
    Clears {
        same: bool,
        things: Vec<Thing>,
        way: Way,
    },
    /// The link to its integration goes, and comes back with one snapshot.
    Leaves,
    Returns,
    Starts {
        tab: bool,
        elsewhere: bool,
    },
    Child {
        which: usize,
        does: ChildDoes,
    },
    /// It is on the other account from now on.
    Moves {
        who: usize,
    },
    /// 1 wants something that the user must allow, or they have answered.
    Asks,
    Answers,
    /// As many tasks as there can be, gone at once, and 33 servers.
    Many,
    Restarts,
    Waits {
        ms: u64,
    },
    /// 1's own program ends, or goes on.
    Turns {
        same: bool,
        way: Way,
    },
    Arrives,
}
const TASKS: [(&str, &str); 6] = [("c1", "command"), ("c2", "command"), ("w1", "watch"), ("s1", "subagent"), ("s2", "subagent"), ("d1", "detached")];
fn kind(name: &str) -> &'static str {
    TASKS.iter().find(|(task, _)| *task == name).map_or("detached", |(_, kind)| kind)
}

fn thing() -> impl Strategy<Value = Thing> {
    let task = || (0..TASKS.len()).prop_map(|i| TASKS[i].0);
    let dialog = || prop_oneof![Just("p"), Just("q")];
    prop_oneof![
        3 => Just(Thing::TurnBegins),
        3 => prop_oneof![Just("finished"), Just("failed"), Just("question")].prop_map(Thing::TurnEnds),
        4 => task().prop_map(Thing::Begins),
        3 => task().prop_map(Thing::Ends),
        1 => prop_oneof![Just("s1"), Just("s2")].prop_map(Thing::GoesBehind),
        2 => dialog().prop_map(Thing::Opens),
        1 => dialog().prop_map(Thing::Closes),
        1 => any::<bool>().prop_map(Thing::Lists),
        1 => Just(Thing::Spends),
    ]
}
fn child_does() -> impl Strategy<Value = ChildDoes> {
    let of = || (0..8_usize).prop_map(|of| of.saturating_sub(5));
    prop_oneof![
        3 => Just(ChildDoes::Works),
        3 => prop_oneof![Just("finished"), Just("failed")].prop_map(ChildDoes::Stops),
        3 => of().prop_map(ChildDoes::Gives),
        1 => of().prop_map(ChildDoes::IsRead),
        3 => any::<Option<bool>>().prop_map(ChildDoes::Ends),
        2 => Just(ChildDoes::GoesOn),
        1 => Just(ChildDoes::Clears),
    ]
}
fn way() -> impl Strategy<Value = Way> {
    prop_oneof![3 => Just((0, None)), 2 => (0..6_usize, proptest::option::of(0..6_usize))]
}
fn step() -> impl Strategy<Value = Step> {
    let things = |least| vec(thing(), least..=4);
    prop_oneof![
        24 => (things(1), way()).prop_map(|(things, way)| Step::Does { things, way }),
        4 => (any::<bool>(), things(0), way()).prop_map(|(same, things, way)| Step::Clears { same, things, way }),
        3 => Just(Step::Leaves),
        3 => Just(Step::Returns),
        5 => (any::<bool>(), proptest::bool::weighted(0.2)).prop_map(|(tab, elsewhere)| Step::Starts { tab, elsewhere }),
        16 => (0..3_usize, child_does()).prop_map(|(which, does)| Step::Child { which, does }),
        3 => (0..4_usize).prop_map(|who| Step::Moves { who }),
        2 => Just(Step::Asks),
        2 => Just(Step::Answers),
        1 => proptest::bool::weighted(0.1).prop_map(|many| if many { Step::Many } else { Step::Arrives }),
        3 => Just(Step::Restarts),
        4 => prop_oneof![4 => 1..6_000_u64, 1 => Just(25_000)].prop_map(|ms| Step::Waits { ms }),
        2 => (any::<bool>(), way()).prop_map(|(same, way)| Step::Turns { same, way }),
        2 => Just(Step::Arrives),
    ]
}

/// What 1 is at, as one would keep it on a sheet of paper.
#[derive(Debug, Default)]
struct Truth {
    /// How many conversations there were before this one, and its id.
    stretch: usize,
    id: String,
    turn: bool,
    dialogs: BTreeSet<&'static str>,
    running: BTreeMap<String, Task>,
    /// What ran, and was seen.
    over: Vec<TaskId>,
    /// The next list can still have it, for so many ms.
    just_ended: Option<(&'static str, u64)>,
    /// Its words so far.
    said: usize,
}
#[derive(Debug, Default)]
struct Task {
    /// Of the turn.
    in_front: bool,
    /// Once somebody has seen it.
    id: Option<TaskId>,
}
impl Truth {
    /// What its harness says of it. Nothing, if it can't be.
    fn does(&mut self, thing: &Thing) -> Vec<Value> {
        match thing {
            Thing::TurnBegins if !self.turn => {
                self.turn = true;
                self.dialogs.clear();
                vec![turn_begins()]
            }
            Thing::TurnEnds(how) if self.turn => {
                self.turn = false;
                self.dialogs.clear();
                self.over.extend(self.running.extract_if(.., |_, task| task.in_front).filter_map(|(_, task)| task.id));
                (self.said, self.just_ended) = (self.said + 1, None);
                vec![json!({ "fact": "turn_ended", "how": how, "message": format!("{} said {}", mark(1), self.said) }), json!({ "fact": "tasks", "running": self.lists() })]
            }
            Thing::Begins(name) if !self.running.contains_key(*name) => {
                self.running.insert((*name).into(), Task { in_front: kind(name) == "subagent", id: None });
                self.just_ended = self.just_ended.filter(|(ended, _)| ended != name);
                let mut fact = task(name);
                fact["fact"] = "task_began".into();
                vec![fact]
            }
            Thing::Ends(name) if let Some(ended) = self.running.remove(*name) => {
                self.over.extend(ended.id);
                self.just_ended = Some((name, 19_000));
                vec![json!({ "fact": "task_ended", "task": name, "exit": { "code": 1 }, "message": format!("{} it broke", mark(1)) })]
            }
            Thing::GoesBehind(name) => {
                let Some(task) = self.running.get_mut(*name) else { return vec![] };
                task.in_front = false;
                vec![self.background(false)]
            }
            Thing::Lists(stale) => vec![self.background(*stale)],
            Thing::Opens(name) if self.dialogs.insert(name) => vec![json!({ "fact": "dialog_opened", "dialog": name, "question": format!("{} may it?", mark(1)) })],
            Thing::Closes(name) if self.dialogs.remove(name) => vec![json!({ "fact": "dialog_closed", "dialog": name })],
            Thing::Spends => vec![json!({ "fact": "quota_exhausted" })],
            _ => vec![],
        }
    }
    fn lists(&self) -> Vec<Value> {
        self.running.keys().map(|name| task(name)).collect()
    }
    fn background(&mut self, stale: bool) -> Value {
        let behind = self.running.iter().filter(|(_, task)| !task.in_front).map(|(name, _)| task(name));
        let stale = self.just_ended.take().filter(|_| stale).map(|(name, _)| task(name));
        json!({ "fact": "tasks", "running": behind.chain(stale).collect::<Vec<_>>(), "background": true })
    }
    /// Everything as it is now, and each dialog twice.
    fn snapshot(&self) -> Value {
        let dialogs: Vec<_> = self.dialogs.iter().flat_map(|name| [name; 2]).map(|name| json!({ "dialog": name, "question": format!("{} may it?", mark(1)) })).collect();
        json!({ "fact": "now", "turn": self.turn, "running": self.lists(), "dialogs": dialogs })
    }
    /// Nothing of it is left, but that there were others.
    fn begins_anew(&mut self, id: String) {
        *self = Self { stretch: self.stretch + 1, id, said: self.said, ..Self::default() };
    }
}
fn mark(n: u64) -> String {
    format!("M{n}M")
}
fn task(name: &str) -> Value {
    json!({ "task": name, "kind": kind(name), "title": format!("{name} {}", mark(1)) })
}

/// One that 1 started.
#[derive(Debug)]
struct Child {
    n: u64,
    tab: bool,
    /// In which of 1's conversations.
    born: usize,
    /// As far as anybody can know by now.
    is_ours: bool,
    /// Its programs so far.
    keys: Vec<u64>,
    turn: bool,
    run: Option<Run>,
}
/// The program that runs in it. `over`: how it ended, and how long somebody may still read what it printed.
#[derive(Debug, Default)]
struct Run {
    gave: Option<String>,
    was_read: bool,
    over: Option<(Option<bool>, u64)>,
}
impl Child {
    /// What is said of its end.
    fn ends(&self) -> String {
        let run = self.run.as_ref().unwrap();
        match (&run.gave, run.over.as_ref().and_then(|(well, _)| *well)) {
            (Some(gave), _) => format!("exited done: {gave}"),
            (None, Some(true)) if self.tab => "exited done".into(),
            (None, Some(true)) => "exited failed no_result".into(),
            (None, Some(false)) => "exited failed program_failed".into(),
            (None, None) => "exited lost".into(),
        }
    }
    fn is_settled(&self, now: u64) -> bool {
        self.run.as_ref().is_some_and(|run| run.over.is_some_and(|(_, until)| self.tab || run.gave.is_some() || run.was_read || until <= now))
    }
}

/// A report of 1's that can be on its way.
#[derive(Debug, Clone)]
struct Said {
    at: u64,
    stretch: usize,
    conversation: Value,
    facts: Vec<Value>,
}
impl Said {
    fn begins_one(&self) -> bool {
        self.conversation["resumed"].is_boolean()
    }
}
/// What `news` says, in short.
fn news_of(news: &NewsItem) -> (Option<AgentId>, String) {
    use deckhand_protocol::agent::Watched;
    match news {
        NewsItem::Agent(it) => (Some(it.agent), format!("{}{}", short(&it.activity), it.result.as_ref().map_or(String::new(), |result| format!(": {}", result.as_str())))),
        NewsItem::Watch(it) => {
            let Watched::Agent(agent) = it.what else { panic!("{it:?}") };
            (Some(agent), if it.happened.is_some() { "ended" } else { "can't be followed" }.into())
        }
        other => (None, serde_json::to_string(other).unwrap()),
    }
}

struct World {
    team: Team,
    hooks: bool,
    truth: Truth,
    /// 1's program, while it runs. And whether nobody hears it: its link is gone.
    key: Option<u64>,
    is_away: bool,
    /// It hasn't been answered yet that its conversation began.
    owes_start: Option<bool>,
    /// The newest conversation of which the core can know. Of several with one id that is the first, until a hook said that another began.
    known: (usize, String),
    /// The newest word on whether its account has room. (One of a conversation that is over by then counts for nothing.)
    spent: (u64, usize, bool),
    /// With the steps until each comes.
    under_way: Vec<(usize, Said)>,
    children: Vec<Child>,
    elsewhere: BTreeSet<u64>,
    /// What only 1 and the user see: 1's question, and a program of 1's that looks on, as its command line does.
    asks: Option<deckhand_protocol::id::AskId>,
    readers: [(u64, Someone); 2],
    now: u64,
    last_key: u64,
    last_child: u64,
    /// Each end of a task that was told, and whether how it ended was.
    ends: BTreeMap<TaskId, bool>,
    turns: BTreeSet<String>,
}
impl World {
    /// `way`: that of its first hook.
    fn new(hooks: bool, way: Way) -> Self {
        let mut team = Team::new();
        let on = |new: New| New { known: Known { account: account(false), title: title(&mark(new.known.tab.unwrap().local.get()), true), ..new.known }, ..new };
        team.starts(1, on(New { reporter: if hooks { Reporter::Hooks } else { Reporter::Link }, ..new(1) }));
        team.starts(READER, on(new(READER)));
        team.desk.does(|cx| {
            use crate::engine::Handle;
            [1, READER].into_iter().for_each(|n| may(cx, n, Level::Free, Some(Reach::AllLocal)));
            cx.model[Probe].set("lost", "work");
            drop(StandingApprovalAdd { project: ProjectId::here(1_u64), text: Line::new("Merge without asking.").unwrap(), which: OrAll::ALL }.run(cx).unwrap());
        });
        let looks = |team: &mut Team, n: u64| {
            let caller = Caller::Agent { agent: agent(n), role: AgentRole::TabAgent };
            let mut link = team.desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() });
            team.desk.watch(&mut link, &[ViewName::Agents, ViewName::Confirmations]);
            let listen = EventsSubscribe { only: None, session: None, project: None, harness: None, since: None };
            team.desk.says(&link, &deckhand_protocol::message::ClientMessage::EventsSubscribe(listen));
            (n, link)
        };
        let readers = [1, READER].map(|n| looks(&mut team, n));
        let mut it = Self {
            team,
            hooks,
            truth: Truth { id: "conv_0".into(), ..Truth::default() },
            key: Some(1),
            is_away: !hooks,
            owes_start: Some(false),
            known: (0, "conv_0".into()),
            spent: (0, 0, false),
            under_way: vec![],
            children: vec![],
            elsewhere: BTreeSet::new(),
            asks: None,
            readers,
            now: 0,
            last_key: 1_000,
            last_child: 1,
            ends: BTreeMap::new(),
            turns: BTreeSet::new(),
        };
        it.waits(1_000);
        if hooks {
            it.reports(vec![], way)
        } else {
            it.returns()
        }
        it
    }
    fn waits(&mut self, ms: u64) {
        self.now += ms;
        self.truth.just_ended = self.truth.just_ended.and_then(|(name, left)| Some((name, left.checked_sub(ms)?)));
        self.team.waits(ms);
        if self.children.iter().any(|child| child.is_settled(self.now)) {
            self.settles(vec![]);
        }
    }

    // ---- what is said of 1
    /// It has these facts to tell. A hook can be late, and come twice. Without its link nobody hears them.
    fn reports(&mut self, facts: Vec<Value>, way: Way) {
        if self.is_away {
            return;
        }
        let resumed = self.owes_start.take();
        let said = Said { at: self.now, stretch: self.truth.stretch, conversation: json!({ "conversation": self.truth.id, "resumed": resumed }), facts };
        let (late, again) = if self.hooks { way } else { (0, None) };
        self.under_way.extend(again.map(|again| (late + again + 1, said.clone())));
        if late > 0 { self.under_way.push((late, said)) } else { self.comes(said) }
    }
    fn comes(&mut self, said: Said) {
        // (Nobody is started in a conversation before the report of its beginning was answered: `AgentReport`, 3. So with somebody
        // started in it, none that names it comes before that, nor one of a later conversation)
        let is_first = |its: &Self, it: &Said| {
            let is_named = its.known.0 >= said.stretch || its.known.1 == said.conversation["conversation"];
            let is_before = it.stretch < said.stretch || it.stretch == said.stretch && !is_named;
            is_before && it.begins_one() && it.at < said.at && its.children.iter().any(|child| child.born == it.stretch)
        };
        while let Some(first) = self.under_way.iter().position(|(_, it)| is_first(self, it)) {
            let (_, first) = self.under_way.remove(first);
            self.comes(first);
        }
        let is_new = said.stretch > self.known.0 && (said.begins_one() || self.known.1 != said.conversation["conversation"]);
        if is_new {
            let id = said.conversation["conversation"].as_str().unwrap();
            // (an id has the number of the first that was called so)
            self.known = (if said.begins_one() { said.stretch } else { id["conv_".len()..].parse().unwrap() }, id.into());
            self.children.iter_mut().filter(|child| child.born < said.stretch).for_each(|child| child.is_ours = false);
        }
        if said.stretch >= self.known.0 {
            let words = said.facts.iter().enumerate().filter(|(_, fact)| ["quota_exhausted", "turn_began"].iter().any(|word| fact["fact"] == *word));
            self.spent = words.map(|(i, fact)| (said.at, i, fact["fact"] == "quota_exhausted")).fold(self.spent, Ord::max);
        }
        let mut facts = said.facts.clone();
        facts.push(said.conversation.clone());
        self.team.says(1, self.hooks.then_some(said.at), &facts);
        let reply = self.team.desk.reply::<AgentReport>(self.team.links.get_mut(&1).unwrap());
        if said.stretch < self.known.0 {
            assert_eq!((reply.context, reply.title), (None, None), "it is told something that is for a newer conversation: {said:?}");
        } else {
            assert_eq!(reply.context.is_some(), said.begins_one(), "what it is told at its start: {said:?}");
        }
        self.all_is_told_once(vec![]);
    }
    fn returns(&mut self) {
        if std::mem::take(&mut self.is_away) {
            self.reports(vec![self.truth.snapshot()], (0, None));
        }
    }
    /// Whatever is on its way comes.
    fn all_comes(&mut self) {
        while !self.under_way.is_empty() {
            let next = (0..self.under_way.len()).min_by_key(|i| self.under_way[*i].0).unwrap();
            let (_, said) = self.under_way.remove(next);
            self.comes(said);
        }
        if self.key.is_some() {
            self.returns();
        }
    }

    // ---- what happens
    fn does(&mut self, step: Step) {
        self.waits(1);
        for (left, _) in &mut self.under_way {
            *left -= 1;
        }
        while let Some(i) = self.under_way.iter().position(|(left, _)| *left == 0) {
            let (_, said) = self.under_way.remove(i);
            self.comes(said);
        }
        match step {
            Step::Does { things, way } if self.key.is_some() => {
                let facts = self.things(&things);
                self.reports(facts, way);
            }
            Step::Clears { same, things, way } if self.key.is_some() => {
                self.begins_anew(same, false);
                let facts = self.things(&things);
                self.reports(facts, way);
            }
            Step::Leaves if !self.hooks && !self.is_away && self.key.is_some() => {
                self.is_away = true;
                let link = self.team.links[&1].clone();
                self.team.desk.leaves(&link);
                self.team.desk.comes_back(self.team.links.get_mut(&1).unwrap());
            }
            Step::Returns if self.key.is_some() => self.returns(),
            Step::Starts { tab, elsewhere } if self.key.is_some() && self.children.len() < 6 => self.starts(tab, elsewhere),
            Step::Child { which, does } if !self.children.is_empty() => {
                let which = self.children.len() - 1 - which % self.children.len();
                self.child(which, &does);
            }
            Step::Moves { who } => self.moves(who),
            Step::Asks if self.key.is_some() && self.asks.is_none() => {
                let own = &mut self.readers[0].1;
                self.team.desk.runs(own, "set a 1");
                let asks = self
                    .team
                    .desk
                    .hears(own)
                    .into_iter()
                    .find_map(|message| if let CoreMessage::Result(ResultMessage { result: Answered::NeedsConfirmation(it), .. }) = message { Some(it.ask) } else { None });
                self.asks = Some(asks.expect("the user is asked"));
            }
            Step::Answers => {
                if let Some(ask) = self.asks.take() {
                    self.team.desk.asks(&mut self.team.window, deckhand_protocol::command::desk::ConfirmCancel { ask });
                    self.team.desk.hears(&mut self.team.window);
                }
            }
            Step::Many if self.key.is_some() && !self.is_away && self.truth.running.len() < 10 => {
                let still = self.truth.lists();
                let many = |n: usize, what: &str| (0..n).map(|i| task(&format!("{what}{i}"))).collect::<Vec<_>>();
                let first = still.iter().cloned().chain(many(deckhand_protocol::activity::RUNNING_MAX - still.len(), "m")).collect::<Vec<_>>();
                let then = still.iter().cloned().chain(many(33, "v")).collect::<Vec<_>>();
                // (nothing is in front of the turn then)
                self.truth.just_ended = None;
                self.truth.running.values_mut().for_each(|task| task.in_front = false);
                self.truth.running.extend((0..33).map(|i| (format!("v{i}"), Task::default())));
                for list in [first, still, then] {
                    self.waits(1);
                    self.reports(vec![json!({ "fact": "tasks", "running": list })], (0, None));
                }
            }
            Step::Restarts => self.restarts(),
            Step::Waits { ms } => {
                // (no hook lives that long)
                if self.under_way.iter().any(|(_, said)| said.at + 19_000 < self.now + ms) {
                    self.all_comes();
                }
                self.waits(ms);
            }
            Step::Turns { same, way } => self.turns(same, way),
            Step::Arrives => self.is_so(),
            _ => {}
        }
        self.settles(vec![]);
    }
    fn things(&mut self, things: &[Thing]) -> Vec<Value> {
        // (of an account without room nobody says anything in a snapshot)
        let can_be = |thing: &&Thing| !(self.is_away && matches!(thing, Thing::Spends | Thing::TurnBegins) && (self.spent.2 || matches!(thing, Thing::Spends)));
        let things: Vec<_> = things.iter().filter(can_be).collect();
        let mut says: Vec<_> = things.into_iter().flat_map(|thing| self.truth.does(thing)).collect();
        // (a list of the background only is a hook's: who has a link knows all that runs)
        says.retain(|fact| self.hooks || fact["background"] != true);
        says
    }
    fn begins_anew(&mut self, same: bool, resumed: bool) {
        let id = if same { self.truth.id.clone() } else { format!("conv_{}", self.truth.stretch + 1) };
        self.truth.begins_anew(id);
        self.owes_start = Some(resumed);
    }
    fn turns(&mut self, same: bool, way: Way) {
        if let Some(key) = self.key {
            self.all_comes();
            (self.key, self.spent) = (None, (0, 0, false));
            self.team.ends(key, None);
            self.truth = Truth { stretch: self.truth.stretch, id: self.truth.id.clone(), said: self.truth.said, ..Truth::default() };
            return self.all_is_told_once(vec![]);
        }
        self.last_key += 1;
        self.key = Some(self.last_key);
        self.team.goes_on(1);
        self.team.begins(1, self.last_key);
        // (its first hook is a program that it starts)
        self.waits(1);
        // (the conversation that a program begins with is another one only if it is called otherwise)
        if same {
            self.owes_start = Some(true)
        } else {
            self.begins_anew(false, true)
        }
        self.is_away = !self.hooks;
        if self.hooks { self.reports(vec![], way) } else { self.returns() }
    }
    fn restarts(&mut self) {
        self.team.restarts();
        for (_, link) in &mut self.readers {
            self.team.desk.comes_back(link);
            let listen = EventsSubscribe { only: None, session: None, project: None, harness: None, since: None };
            self.team.desk.says(link, &deckhand_protocol::message::ClientMessage::EventsSubscribe(listen));
        }
        // (what the user is asked ends with the core that asked)
        self.asks = None;
        self.is_away = !self.hooks;
        for i in 0..self.children.len() {
            let child = &mut self.children[i];
            if let Some(run) = &mut child.run {
                run.was_read = false;
                run.over = run.over.map(|(well, _)| (well, self.now + 5_000));
                let turn = child.turn;
                self.says(i, 0, &[now(turn, &[])]);
            }
        }
    }
    fn moves(&mut self, who: usize) {
        let n = [1, READER].get(who).copied().or_else(|| self.children.iter().rev().nth(who - 2).map(|child| child.n));
        let Some(n) = n else { return };
        if !self.elsewhere.remove(&n) {
            self.elsewhere.insert(n);
        }
        let elsewhere = self.elsewhere.contains(&n);
        self.team.desk.does(|cx| known(cx, agent(n), |it| it.account = account(elsewhere)));
    }

    // ---- those that it started
    fn starts(&mut self, tab: bool, elsewhere: bool) {
        // (over the link of its integration, which says first in which conversation it is)
        if self.is_away && self.known.0 < self.truth.stretch {
            self.returns();
        }
        self.last_key += 1;
        self.last_child += 1;
        let (n, key) = (self.last_child, self.last_key);
        let elsewhere = elsewhere != self.elsewhere.contains(&1);
        self.elsewhere.extend(elsewhere.then_some(n));
        let new = child_of(1, n, !tab);
        let new = New { known: Known { account: account(elsewhere), title: title(&mark(n), false), ..new.known }, ..new };
        self.team.is_made(n, 1, Level::Free, new);
        self.team.begins(n, key);
        self.children.push(Child { n, tab, born: self.truth.stretch, is_ours: true, keys: vec![key], turn: false, run: Some(Run::default()) });
        self.says(self.children.len() - 1, 0, &[now(false, &[]), talks(ONE, Some(false))]);
    }
    fn says(&mut self, which: usize, of: usize, facts: &[Value]) {
        let child = &self.children[which];
        let key = child.keys[child.keys.len() - 1 - of];
        self.team.reads(child.n, key, facts);
    }
    fn child(&mut self, which: usize, does: &ChildDoes) {
        let (now, n) = (self.now, self.children[which].n);
        let child = &mut self.children[which];
        let is_there = |of: &usize| *of < child.keys.len();
        let runs = child.run.as_ref().is_some_and(|run| run.over.is_none());
        let mut hears = vec![];
        match does {
            ChildDoes::Works if runs && !child.turn => {
                child.turn = true;
                self.says(which, 0, &[turn_begins()]);
            }
            ChildDoes::Stops(how) if runs && child.turn => {
                child.turn = false;
                if child.tab {
                    hears.push((n, format!("idle {how}")));
                }
                self.says(which, 0, &[json!({ "fact": "turn_ended", "how": how, "message": format!("{} {how}", mark(n)) })]);
            }
            ChildDoes::Gives(of) if !child.tab && is_there(of) => {
                let gives = format!("{} {now}", mark(n));
                if let Some(run) = child.run.as_mut().filter(|_| *of == 0) {
                    (run.gave, child.turn) = (Some(gives.clone()), false);
                }
                self.says(which, *of, &[super::gives(&gives)]);
            }
            ChildDoes::IsRead(of) if !child.tab && is_there(of) => {
                if let Some(run) = child.run.as_mut().filter(|_| *of == 0) {
                    run.was_read = true;
                }
                let key = child.keys[child.keys.len() - 1 - of];
                self.team.desk.does(|cx| was_read(cx, agent(n), ChildKey::new(key).unwrap()));
            }
            ChildDoes::Ends(well) if runs => {
                child.run.as_mut().unwrap().over = Some((*well, now + 5_000));
                let owner = if child.tab { launch::Owner::Tab(TabId::here(n)) } else { launch::Owner::Agent(agent(n)) };
                self.team.is_over(*child.keys.last().unwrap(), owner, well.map(|well| Exit::Code(i32::from(!well))));
            }
            // (one that nobody can speak of any more goes when its program does)
            ChildDoes::GoesOn if !runs && (child.is_ours || child.tab) => {
                if child.run.is_some() {
                    hears.push((n, child.ends()));
                }
                self.last_key += 1;
                child.keys.push(self.last_key);
                (child.turn, child.run) = (false, Some(Run::default()));
                self.team.goes_on(n);
                self.team.begins(n, self.last_key);
                self.says(which, 0, &[super::now(false, &[]), talks(ONE, Some(true))]);
            }
            ChildDoes::Clears if runs => {
                hears.push((n, "can't be followed".into()));
                child.turn = false;
                child.run.as_mut().unwrap().gave = None;
                self.says(which, 0, &[talks(ONE, Some(false))]);
                self.settles(hears);
                return self.children.iter_mut().filter(|child| child.n == n).for_each(|child| child.is_ours = false);
            }
            _ => {}
        }
        self.settles(hears);
    }
    /// Of which nothing more can come, with what 1 hears in this step.
    fn settles(&mut self, mut hears: Vec<(u64, String)>) {
        let now = self.now;
        for child in self.children.iter_mut().filter(|child| child.is_settled(now)) {
            hears.push((child.n, child.ends()));
            (child.run, child.turn) = (None, false);
        }
        self.all_is_told_once(hears);
        self.children.retain(|child| child.run.is_some() || child.is_ours || child.tab);
    }

    // ---- the judge
    fn is_hidden(&self, from: u64, n: u64) -> bool {
        self.elsewhere.contains(&from) != self.elsewhere.contains(&n)
    }
    /// `hears`: what of them is said, if 1 has to do with them and may know.
    fn all_is_told_once(&mut self, hears: Vec<(u64, String)>) {
        let ours: BTreeSet<_> = self.children.iter().filter(|child| child.is_ours).map(|child| child.n).collect();
        let is_end = |what: &str| what.starts_with("exited");
        let hidden = |n: u64, what: String| {
            if !self.is_hidden(1, n) {
                Some(what)
            } else if is_end(&what) {
                Some("ended".into())
            } else {
                (what == "can't be followed").then_some(what)
            }
        };
        let mut wanted: Vec<_> = hears.into_iter().filter(|(n, _)| ours.contains(n)).filter_map(|(n, what)| Some((n, hidden(n, what)?))).collect();
        let news = self.team.is_shown_all(1);
        let mut told = vec![];
        let mut texts = [String::new(), String::new()];
        let all = news.len();
        for item in news {
            match (&item, news_of(&item)) {
                (NewsItem::LeftOut(it), _) => assert!(all == WAITING_MAX && it.count.get() > 0, "{it:?} beside {all}"),
                (NewsItem::Task(it), _) => {
                    let how = it.task.outcome.is_some();
                    assert!(self.ends.insert(it.task.task, how).is_none_or(|before| !before && how), "the same end again: {it:?}");
                }
                (NewsItem::Watch(it), (Some(n), what)) => {
                    told.push((n.local.get(), what));
                    texts[0] += &format!("{:?} {:?}", it.title, it.result);
                }
                (_, (Some(n), what)) => {
                    told.push((n.local.get(), what));
                    texts[0] += &serde_json::to_string(&item).unwrap();
                }
                _ => panic!("{item:?}"),
            }
        }
        wanted.sort();
        told.sort();
        assert_eq!(told, wanted, "what whoever started them hears");
        for ((who, reader), text) in self.readers.iter_mut().zip(&mut texts) {
            for message in self.team.desk.hears(reader) {
                if let CoreMessage::Event(event) = &message
                    && let Happened::TurnFinished(it) = &event.what
                    && let Some(said) = it.message.as_ref().filter(|said| said.as_str().contains(" said "))
                {
                    assert!(self.turns.insert(format!("{who} {}", said.as_str())), "{who} hears twice of one turn's end: {said:?}");
                }
                *text += &serde_json::to_string(&message).unwrap();
            }
            *text += &serde_json::to_string(reader.views.views()).unwrap();
        }
        for (from, text) in [1, READER].into_iter().zip(&texts) {
            let others = [1, READER].into_iter().chain(self.children.iter().map(|child| child.n));
            let hidden: BTreeSet<_> = others.filter(|n| self.is_hidden(from, *n)).flat_map(|n| [mark(n), format!("agt_{n}"), format!("tab_{n}")]).collect();
            let mut words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            let told = words.find(|word| hidden.contains(*word));
            assert!(told.is_none(), "{from} is told {told:?}, which is hidden from it: {text}");
        }
    }
    /// All has arrived. Now everything is as it is.
    fn is_so(&mut self) {
        self.all_comes();
        self.settles(vec![]);
        if self.key.is_some() {
            // (a hook that says nothing of all this: the hooks work)
            self.waits(1);
            self.reports(vec![json!({ "fact": "context", "used": 1, "window": 2 })], (0, None));
        }
        let truth = &mut self.truth;
        let holds = |child: &&Child| !child.tab && child.run.is_some() && child.is_ours;
        let state = if self.key.is_none() {
            "exited"
        } else if self.asks.is_some() || !truth.dialogs.is_empty() {
            "needs_user"
        } else if self.spent.2 {
            "parked"
        } else if truth.turn {
            "working"
        } else if truth.running.keys().any(|name| kind(name) != "detached") || self.children.iter().any(|child| holds(&child)) {
            "waiting_on_background"
        } else {
            "idle"
        };
        let row = self.team.row(1);
        assert_eq!(short(&row.activity).split(' ').next().unwrap(), state, "{truth:?} {:?}", self.children);
        let running = row.tasks.unwrap().into_iter().filter(|task| task.ended.is_none());
        let running: BTreeMap<_, _> = running.filter_map(|task| Some((task.title.as_str().strip_suffix(" M1M")?.to_string(), task.task))).collect();
        assert!(running.keys().eq(truth.running.keys()), "what runs in it is {running:?}, and not {:?}", truth.running);
        for (task, id) in truth.running.values_mut().zip(running.values()) {
            assert_eq!(task.id.get_or_insert(*id), id, "it goes on, and is another one: {running:?}");
        }
        // (one whose name is used again before anybody heard of its end is one that goes on)
        let untold: Vec<_> = truth.over.iter().filter(|id| !self.ends.contains_key(id) && !running.values().any(|runs| runs == *id)).collect();
        assert!(untold.is_empty(), "nobody was told that these ended: {untold:?}");
        assert_eq!(row.conversation.map(|it| it.to_string()), Some(truth.id.clone()));
        for child in &self.children {
            let row = self.team.row(child.n);
            assert_eq!(row.parent.is_some(), child.is_ours, "whose is it? {child:?}");
            assert_eq!(matches!(row.activity, ActivityState::Exited(_)), child.run.is_none(), "{:?} {child:?}", row.activity);
            assert_eq!(child.is_ours, child.is_ours && child.born == self.truth.stretch, "all has arrived: {child:?}");
        }
    }
}
fn account(elsewhere: bool) -> Option<Account> {
    let name = if elsewhere { "other" } else { "work" };
    Some(Account { name: Line::new(name).unwrap(), folder: Place::new(&format!("/home/ada/.{name}")).unwrap() })
}

proptest! {
    // (each is a whole core for up to 40 steps. `PROPTEST_CASES` has it look longer)
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 16, max_shrink_iters: 4_000, ..ProptestConfig::default() })]
    #[test]
    fn everybody_is_told_what_is_so(hooks in any::<bool>(), first in way(), steps in vec(step(), 1..40)) {
        after(hooks, first, steps);
    }
}
proptest! {
    #![proptest_config(ProptestConfig { max_shrink_iters: 4_000, ..ProptestConfig::default() })]
    #[test]
    #[ignore = "the same for long: as many as PROPTEST_CASES says"]
    fn everybody_is_told_what_is_so_many_times(hooks in any::<bool>(), first in way(), steps in vec(step(), 1..40)) {
        after(hooks, first, steps);
    }
}
fn after(hooks: bool, first: Way, steps: Vec<Step>) {
    let mut world = World::new(hooks, first);
    steps.into_iter().for_each(|step| world.does(step));
    world.is_so();
    world.does(Step::Restarts);
    world.is_so();
}
