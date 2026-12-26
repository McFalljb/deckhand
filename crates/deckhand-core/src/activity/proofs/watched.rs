//! `agent.watch`, and a `wait` that is for something: who hears of what, and once.

use deckhand_protocol::{
    agent::{News as Told, Reply, ReplyNews, Watched, WatchedFor},
    command::{
        Command, CommandArgs,
        agents::{AgentUnwatch, AgentWatch, OneAgent, Wait, WaitReply, WatchReply, WatchRow},
    },
    id::MailId,
    text::Text,
    view::Mark,
};

use super::*;

/// Agent 1 watches agent 2, or doesn't, and a script waits for it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Watches(&'static [WatchedFor]),
    WatchesNoMore,
    AScriptWaits,
    Works,
    Stops,
    AsksItsUser,
    IsAnswered,
    Ends,
    GoesOn,
    /// To another account, or back. Then 1 may not see it.
    Moves,
    Restarts,
}
const STEPS: [Step; 13] = {
    use Step::*;
    use WatchedFor as W;
    [Watches(W::ALL), Watches(&[W::Finished]), Watches(&[W::Exited, W::NeedsUser]), WatchesNoMore, AScriptWaits, Works, Stops, AsksItsUser, IsAnswered, Ends, GoesOn, Moves, Restarts]
};
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    Idle,
    Working,
    NeedsUser,
    Ended,
}
impl Does {
    fn is(self, wish: WatchedFor) -> bool {
        match wish {
            WatchedFor::Finished => matches!(self, Self::Idle | Self::Ended),
            WatchedFor::NeedsUser => self == Self::NeedsUser,
            WatchedFor::Exited => self == Self::Ended,
        }
    }
    /// What matters most of it.
    fn first(self, of: &[WatchedFor]) -> Option<WatchedFor> {
        [WatchedFor::Exited, WatchedFor::NeedsUser, WatchedFor::Finished].into_iter().find(|wish| of.contains(wish) && self.is(*wish))
    }
}
struct Watching {
    team: Team,
    script: Someone,
    does: Does,
    turn: bool,
    key: u64,
    is_hidden: bool,
    /// What 1 watches it for, as whoever asked for it would keep it.
    watched: Vec<WatchedFor>,
    waits: bool,
}
fn wait(any: Value) -> Wait {
    serde_json::from_value(json!({ "any": any })).unwrap()
}
fn watch(agent: &str, on: &[WatchedFor]) -> AgentWatch {
    serde_json::from_value(json!({ "agent": agent, "on": on })).unwrap()
}
fn other_account(is_other: bool) -> Option<Account> {
    let name = if is_other { "other" } else { "work" };
    Some(Account { name: Line::new(name).unwrap(), folder: Place::new(&format!("/home/ada/.{name}")).unwrap() })
}
fn said(news: &[Told]) -> Vec<String> {
    let said = |it: &Told| match &it.news {
        NewsItem::Watch(it) => {
            let happened = it.happened.map_or("nothing".into(), |happened| serde_json::to_value(happened).unwrap().as_str().unwrap().to_string());
            format!("{happened} {}", it.title.as_ref().map_or("?", |title| title.as_str()))
        }
        other => short_news(other),
    };
    news.iter().map(said).collect()
}
impl Team {
    /// What it has to be told, with all that is said of it, and now was.
    fn hears(&mut self, n: u64) -> Vec<String> {
        let news = self.is_shown_all(n).into_iter().map(|news| Told { seq: 1.into(), at: deckhand_protocol::text::Wall::at(0), news, quiet: None }).collect::<Vec<_>>();
        said(&news)
    }
    fn asks<C: CommandArgs + Into<Command>>(&mut self, n: u64, command: C) -> Result<C::Reply, Refusal> {
        let link = self.links.get_mut(&n).unwrap();
        self.desk.asks(link, command);
        answer::<C>(&mut self.desk, link)
    }
    /// The answer to a `wait` that came by now, at once or later.
    fn waited(&mut self, who: &mut Someone) -> Option<Result<WaitReply, Refusal>> {
        use deckhand_protocol::message::{Finally, Finished, ResultMessage, Said};
        // (what is due then is done)
        self.waits(0);
        let mut answers = self.desk.hears(who).into_iter().filter_map(|message| match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer.read::<Wait>()),
            CoreMessage::Result(ResultMessage { result: Said::Pending(_), .. }) => None,
            other => panic!("{other:?}"),
        });
        let first = answers.next();
        assert!(answers.next().is_none(), "one `wait` has two answers");
        first
    }
}
impl Watching {
    fn new() -> Self {
        let mut team = Team::new();
        for n in [1, 2] {
            team.starts(n, New { known: Known { account: other_account(false), ..new(n).known }, ..new(n) });
            team.desk.does(|cx| testing::may(cx, n, Level::Free, Some(Reach::AllLocal)));
            team.reports(n, &[now(false, &[])]);
        }
        let script = team.desk.program(testing::for_script());
        Self { team, script, does: Does::Idle, turn: false, key: 2, is_hidden: false, watched: vec![], waits: false }
    }
    /// Whether it can be done now, and then it is.
    fn does(&mut self, step: Step) -> bool {
        let runs = self.does != Does::Ended;
        let (before, mut wanted) = (self.does, vec![]);
        match step {
            Step::Watches(on) => {
                let reply = self.team.asks(1, watch("agt_2", on)).map(|WatchReply { watching, already }| (watching, already.unwrap_or_default()));
                if self.is_hidden || !runs {
                    let code = if self.is_hidden { ErrorCode::NotFound } else { ErrorCode::Gone };
                    assert_eq!(reply.unwrap_err().code(), code);
                } else {
                    let (already, rest): (Vec<_>, Vec<_>) = WatchedFor::ALL.iter().copied().filter(|wish| on.contains(wish)).partition(|wish| self.does.is(*wish));
                    let row = WatchRow { what: Watched::Agent(agent(2)), on: rest.clone() };
                    assert_eq!(reply.unwrap(), (if rest.is_empty() { vec![] } else { vec![row] }, already), "{:?}", self.does);
                    self.watched = rest;
                }
            }
            Step::WatchesNoMore if !self.watched.is_empty() => {
                assert_eq!(self.team.asks(1, AgentUnwatch { which: OrAll::This(OneAgent { agent: AgentRef::Agent(agent(2)) }) }).unwrap().watching, []);
                self.watched.clear();
            }
            Step::AScriptWaits if !self.waits => {
                self.team.desk.asks(&mut self.script, wait(json!([{ "kind": "agent", "agent": "agt_2" }])));
                self.waits = true;
                self.script_hears(self.does.first(WatchedFor::ALL));
            }
            Step::Works if runs && !self.turn => {
                (self.turn, self.does) = (true, Does::Working);
                self.team.reports(2, &[turn_begins()]);
            }
            Step::Stops if self.turn => {
                (self.turn, self.does) = (false, Does::Idle);
                self.team.reports(2, &[turn_ends("finished")]);
            }
            Step::AsksItsUser if runs && before != Does::NeedsUser => {
                self.does = Does::NeedsUser;
                self.team.reports(2, &[dialog(true)]);
            }
            Step::IsAnswered if before == Does::NeedsUser => {
                self.does = if self.turn { Does::Working } else { Does::Idle };
                self.team.reports(2, &[dialog(false)]);
            }
            Step::Ends if runs => {
                (self.turn, self.does) = (false, Does::Ended);
                self.team.ends(self.key, Some(Exit::Code(0)));
            }
            Step::GoesOn if !runs => {
                (self.key, self.does) = (self.key + 1, Does::Idle);
                self.team.goes_on(2);
                self.team.begins(2, self.key);
                self.team.reports(2, &[now(false, &[])]);
            }
            Step::Moves => {
                self.is_hidden = !self.is_hidden;
                let account = other_account(self.is_hidden);
                self.team.desk.does(|cx| known(cx, agent(2), |its| its.account = account));
            }
            Step::Restarts => {
                self.team.restarts();
                self.team.desk.comes_back(&mut self.script);
                // (nobody asked the next core for anything)
                self.waits = false;
                if runs {
                    let dialogs = if before == Does::NeedsUser { json!([{ "dialog": "d", "question": "May it?" }]) } else { json!([]) };
                    self.team.reports(2, &[json!({ "fact": "now", "turn": self.turn, "running": [], "dialogs": dialogs })]);
                }
            }
            _ => return false,
        }
        if self.does != before {
            let title = if self.is_hidden { "?" } else { "no 2" };
            let said = |it: Option<WatchedFor>| it.map_or("nothing".into(), |it| serde_json::to_value(it).unwrap().as_str().unwrap().to_string());
            let happened = self.does.first(&self.watched);
            if happened.is_some() || self.does == Does::Ended && !self.watched.is_empty() {
                wanted.push(format!("{} {title}", said(happened.filter(|_| !self.is_hidden))));
                self.watched.clear();
            }
            self.script_hears(self.does.first(WatchedFor::ALL));
        }
        assert_eq!(self.team.hears(1), wanted, "what 1 hears");
        true
    }
    /// All that the next steps can depend on.
    fn state(&self) -> String {
        let its = &self.team.desk.model().activity;
        let kept = its.watches.get(&agent(1)).map(|all| format!("{all:?}"));
        let waits = its.waits.iter().count();
        format!("{:?} {} {} {:?} {} {kept:?} {waits} {}", self.does, self.turn, self.is_hidden, self.watched, self.waits, stands(&self.team, 2))
    }
    /// If it waits, and this happened.
    fn script_hears(&mut self, happened: Option<WatchedFor>) {
        let reply = self.team.waited(&mut self.script).map(|reply| said(&reply.unwrap().news));
        let happened = happened.filter(|_| self.waits);
        self.waits &= happened.is_none();
        let wanted = happened.map(|happened| vec![format!("{} no 2", serde_json::to_value(happened).unwrap().as_str().unwrap())]);
        assert_eq!(reply, wanted, "what the script hears");
    }
}
#[test]
fn whoever_watches_or_waits_hears_once_in_every_order() {
    let goes = |steps: &[Step]| {
        let mut watching = Watching::new();
        steps.iter().all(|step| watching.does(*step)).then(|| (watching.state(), ()))
    };
    let (states, tried) = every_way(&STEPS, usize::MAX, goes, drop);
    assert!(states > 50 && tried > 500, "{states} {tried}");
}

// ---- those that it started

#[test]
fn of_what_it_started_an_agent_hears_once_whatever_it_watches_and_waits_for() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.starts(2, child_of(1, 2, false));
    team.reports(2, &[now(true, &[])]);
    let mut own = team.a_program(1);
    team.asks(1, watch("agt_2", WatchedFor::ALL)).unwrap();
    team.desk.asks(&mut own, wait(json!([{ "kind": "agent", "agent": "agt_2" }])));
    assert_eq!(team.waited(&mut own), None, "it is at work");
    team.reports(2, &[dialog(true)]);
    let first = team.waited(&mut own).unwrap().unwrap();
    assert_eq!(said(&first.news), ["no 2 needs_user permission"]);
    // It knows that now, and waits for what comes then.
    let again: Wait = serde_json::from_value(json!({ "any": [{ "kind": "agent", "agent": "agt_2" }], "seen": first.news[0].seq })).unwrap();
    team.desk.asks(&mut own, again);
    assert_eq!(team.waited(&mut own), None);
    team.reports(2, &[dialog(false), turn_ends("finished")]);
    assert_eq!(said(&team.waited(&mut own).unwrap().unwrap().news), ["no 2 idle finished"]);
    team.ends(2, Some(Exit::Code(0)));
    assert_eq!(team.told(1), ["no 2 idle finished", "no 2 exited done"]);
    // It has ended, and that was told: a `wait` for it says so, and doesn't last.
    team.desk.asks(&mut own, wait(json!([{ "kind": "agent", "agent": "agt_2" }])));
    assert_eq!(said(&team.waited(&mut own).unwrap().unwrap().news), ["exited no 2"]);
}

/// One that is started for a result isn't done as long as there is none, though no turn runs in it. It is a task of whoever started it.
#[test]
fn a_child_with_a_task_is_waited_for_by_that() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["build"])]);
    team.starts(2, child_of(1, 2, true));
    team.reports(2, &[now(false, &[])]);
    let line = |team: &mut Team, title: &str| team.row(1).tasks.unwrap().into_iter().find(|task| task.title.as_str() == title).unwrap().task;
    let (child, build) = (line(&mut team, "no 2"), line(&mut team, "build"));
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, wait(json!([{ "kind": "agent", "agent": "agt_2" }])));
    assert_eq!(team.waited(&mut own), None);
    // (an agent has one at a time)
    team.desk.asks(&mut own, wait(json!([{ "kind": "task", "task": child }])));
    assert_eq!(team.waited(&mut own).unwrap().unwrap_err().code(), ErrorCode::Cancelled);
    // What else it started doesn't end that, and comes along.
    team.reports(1, &[ends("build")]);
    assert_eq!(team.waited(&mut own), None, "this one is for another task");
    team.reports(2, &[gives("42")]);
    team.ends(2, Some(Exit::Code(0)));
    let reply = team.waited(&mut own).unwrap().unwrap();
    assert_eq!((said(&reply.news), reply.running.len(), reply.last), (vec!["task build done".into(), "no 2 exited done: 42".into()], 0, None));
    // Both are over. One that never was isn't.
    for (task, is_known) in [(child, true), (build, true), ("task_99".parse().unwrap(), false)] {
        team.is_shown_all(1);
        team.desk.asks(&mut own, wait(json!([{ "kind": "task", "task": task }])));
        let reply = team.waited(&mut own).unwrap();
        assert_eq!(reply.map(|reply| reply.last.map(|last| said(&last).len())).map_err(|why| why.code()), if is_known { Ok(Some(2)) } else { Err(ErrorCode::NotFound) }, "{task}");
    }
}

// ---- what a `wait` can be for

#[test]
fn a_wait_ends_with_what_it_is_for() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.starts(3, new(3));
    team.reports(3, &[now(true, &[])]);
    let (mut own, mut script) = (team.a_program(1), team.desk.program(testing::for_script()));
    // Nothing runs, and nobody owes it anything.
    team.desk.asks(&mut own, wait(json!([])));
    let nothing = team.waited(&mut own).unwrap().unwrap();
    assert_eq!((nothing.news, nothing.running.len(), nothing.last, nothing.timed_out), (vec![], 0, Some(vec![]), None));
    // An answer. What became of one that was told already is said again, and one that it never asked for never comes.
    team.desk.does(|cx| cx.model.probe.set_live("owed", "agt_1 mail_2 Port 80.\nagt_1 mail_3\nagt_3 mail_4"));
    team.desk.asks(&mut own, wait(json!([{ "kind": "reply", "mail": "mail_2" }])));
    let again = team.waited(&mut own).unwrap().unwrap().news;
    assert!(matches!(&again[..], [Told { news: NewsItem::Reply(ReplyNews { reply: Reply::Text(it), .. }), .. }] if it.as_str() == "Port 80."), "{again:?}");
    team.is_shown_all(1);
    for mail in ["mail_4", "mail_5"] {
        team.desk.asks(&mut own, wait(json!([{ "kind": "reply", "mail": mail }])));
        assert_eq!(team.waited(&mut own).unwrap().unwrap_err().code(), ErrorCode::NotFound);
    }
    team.desk.asks(&mut own, wait(json!([{ "kind": "reply", "mail": "mail_3" }])));
    assert_eq!(team.waited(&mut own), None);
    let mail: MailId = "mail_3".parse().unwrap();
    team.desk.does(|cx| tell(cx, agent(1), NewsItem::Reply(ReplyNews { mail, from: agent(3), reply: Reply::Text(Text::new("Port 3000.").unwrap()) }), Voice::Wakes));
    assert_eq!(team.waited(&mut own).unwrap().unwrap().news.len(), 1);
    team.is_shown_all(1);
    // The time, for whoever it is. And what somebody else has isn't theirs to wait for.
    for who in [&mut own, &mut script] {
        team.desk.asks(who, wait(json!([{ "kind": "time", "ms": 60_000 }])));
        team.waits(59_000);
        assert_eq!(team.waited(who), None);
        team.waits(1_000);
        assert!(matches!(&team.waited(who).unwrap().unwrap().news[..], [Told { news: NewsItem::Time(_), .. }]));
    }
    for any in [json!([]), json!([{ "kind": "reply", "mail": "mail_3" }]), json!([{ "kind": "task", "task": "task_1" }])] {
        team.desk.asks(&mut script, wait(any));
        assert_eq!(team.waited(&mut script).unwrap().unwrap_err().code(), ErrorCode::BadArguments);
    }
    for (any, seen, why) in [
        (json!([{ "kind": "agent", "agent": "agt_1" }]), None, ErrorCode::WrongKind),
        (json!([{ "kind": "agent", "agent": "agt_9" }]), None, ErrorCode::NotFound),
        (json!([{ "kind": "agent", "agent": "agt_3" }]), None, ErrorCode::OutOfReach),
        (json!([]), Some(77), ErrorCode::BadArguments),
    ] {
        let wait: Wait = serde_json::from_value(json!({ "any": any, "seen": seen })).unwrap();
        team.desk.asks(&mut own, wait);
        assert_eq!(team.waited(&mut own).unwrap().unwrap_err().code(), why, "{any}");
    }
}

/// Somebody who only waits a while is told that nothing came by then. And whoever says no time doesn't wait for ever.
#[test]
pub(crate) fn nobody_waits_for_ever() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["build"])]);
    let mut own = team.a_program(1);
    let short: Wait = serde_json::from_value(json!({ "timeout_ms": 5_000 })).unwrap();
    for (wait, ms) in [(short, 5_000), (wait(json!([])), crate::limits::FOR_USER_MAX.as_millis() as u64)] {
        team.desk.asks(&mut own, wait);
        team.waits(ms - 1);
        assert_eq!(team.waited(&mut own), None);
        team.waits(1);
        let reply = team.waited(&mut own).unwrap().unwrap();
        assert_eq!((reply.news, reply.running.len(), reply.last, reply.timed_out), (vec![], 1, None, Some(true)));
    }
}

/// A script's `wait` is its own, and there can be several.
#[test]
fn whoever_else_waits_has_as_many_as_they_want() {
    let mut team = Team::new();
    for n in [1, 2] {
        team.starts(n, new(n));
        team.reports(n, &[now(true, &[])]);
    }
    let mut script = team.desk.program(testing::for_script());
    for n in [1, 2] {
        team.desk.asks(&mut script, wait(json!([{ "kind": "agent", "agent": agent(n) }])));
        assert_eq!(team.waited(&mut script), None);
    }
    for n in [2, 1] {
        team.reports(n, &[turn_ends("finished")]);
        assert_eq!(said(&team.waited(&mut script).unwrap().unwrap().news), [format!("finished no {n}")]);
    }
    assert_eq!(team.desk.model().activity.queues.len(), 2, "nothing is left of what they waited for");
}

// ---- how much of it

#[test]
fn an_answer_has_as_much_as_there_is_room_for() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["a", "b", "c"])]);
    let long = "a \"quoted\" word\n".repeat(2_000);
    let ended = |name: &str| json!({ "fact": "task_ended", "task": name, "result": long });
    team.reports(1, &[ended("a"), ended("b"), ended("c")]);
    let mut own = team.a_program(1);
    let mut seen = Value::Null;
    for left in [2, 1, 0] {
        let wait: Wait = serde_json::from_value(json!({ "seen": seen })).unwrap();
        team.desk.asks(&mut own, wait);
        let reply = team.waited(&mut own).unwrap().unwrap();
        assert_eq!((reply.news.len(), reply.more), (1, (left > 0).then_some(true)));
        assert!(serde_json::to_vec(&reply).unwrap().len() <= 8 << 10, "it doesn't fit");
        let NewsItem::Task(it) = &reply.news[0].news else { panic!() };
        assert!(it.task.last_output.as_ref().unwrap().as_str().contains("agent.status"), "it says where the rest is");
        seen = json!(reply.news[0].seq);
    }
}

/// A task that prints line after line is one piece of news, with the last of them and how many more there were.
#[test]
fn lines_that_match_are_gathered_until_they_are_given() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[]), json!({ "fact": "task_began", "task": "w", "kind": "watch", "title": "w" })]);
    let prints = |from: usize, n: usize, more: Option<u64>| {
        let lines: Vec<_> = (from..from + n).map(|i| format!("line {i} {}", "x".repeat(400))).collect();
        json!({ "fact": "task_output", "task": "w", "matched": lines, "more_matched": more })
    };
    team.reports(1, &[prints(0, 15, None)]);
    team.reports(1, &[prints(15, 10, Some(3))]);
    let mut own = team.a_program(1);
    let task = team.row(1).tasks.unwrap()[0].task;
    let mut hears = |team: &mut Team| {
        team.desk.asks(&mut own, wait(json!([{ "kind": "task", "task": task }])));
        let news = team.waited(&mut own).unwrap().unwrap().news;
        let lines = |it: &Told| match &it.news {
            NewsItem::Matched(it) => (it.lines.len(), it.lines[0].as_str().split(' ').nth(1).unwrap().to_string(), it.more.map(|more| more.get()), it.lines[0].as_str().chars().count()),
            other => panic!("{other:?}"),
        };
        news.iter().map(lines).collect::<Vec<_>>()
    };
    assert_eq!(hears(&mut team), [(20, "5".into(), Some(8), 301)]);
    // What comes after that is another piece: the first one was given.
    team.reports(1, &[prints(25, 1, None)]);
    assert_eq!(hears(&mut team).len(), 1, "the batch that is on its way");
    assert_eq!(team.is_shown_all(1).len(), 2);
}

// ---- tabs, and what an agent hears of its own

#[test]
fn a_tab_without_an_agent_is_followed_by_its_dot() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let tab = TabId::here(9_u64);
    let changes = |team: &mut Team, to: Mark| {
        team.desk.does(|cx| {
            let to_say = serde_json::to_value(to).unwrap();
            cx.model.probe.set_live("tab_9", &format!("{} The shell", to_say.as_str().unwrap()));
            tab_changed(cx, tab);
        });
    };
    assert_eq!(team.asks(1, watch("tab_9", WatchedFor::ALL)).unwrap_err().code(), ErrorCode::NotFound);
    changes(&mut team, Mark::Working);
    assert_eq!(team.asks(1, watch("tab_9", WatchedFor::ALL)).unwrap().already, None);
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, wait(json!([{ "kind": "agent", "agent": "tab_9" }])));
    assert_eq!(team.waited(&mut own), None);
    changes(&mut team, Mark::Quiet);
    assert_eq!(said(&team.waited(&mut own).unwrap().unwrap().news), ["finished The shell"]);
    assert_eq!(team.hears(1).len(), 1, "of the watch and the `wait` one piece of news");
    // What is so already is said at once. And when it goes, that is what happened.
    assert_eq!(team.asks(1, watch("tab_9", WatchedFor::ALL)).unwrap().already, Some(vec![WatchedFor::Finished]));
    team.desk.does(|cx| tab_went(cx, tab));
    assert_eq!(team.hears(1), ["exited The shell"]);
    let list = team.asks(1, AgentList { project: None }).unwrap();
    assert_eq!((list.watching, list.level), (Some(vec![]), Some(Level::Free)));
}

#[test]
pub(crate) fn an_agent_watches_so_many() {
    use crate::limits::WATCHES_MAX;
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    for n in 2..WATCHES_MAX as u64 + 3 {
        team.starts(n, New { known: Known { session: Some(SessionId::here(1_u64)), ..new(n).known }, ..new(n) });
        let watched = team.asks(1, watch(&agent(n).to_string(), &[WatchedFor::Exited]));
        assert_eq!(watched.map(|reply| reply.watching.len()).map_err(|why| why.code()), if n < WATCHES_MAX as u64 + 2 { Ok(n as usize - 1) } else { Err(ErrorCode::QueueFull) });
    }
    // The same one again is no further one. And those of a conversation end with it.
    assert_eq!(team.asks(1, watch("agt_2", WatchedFor::ALL)).unwrap().watching.len(), WATCHES_MAX);
    assert_eq!(team.asks(1, AgentList { project: None }).unwrap().watching.unwrap().len(), WATCHES_MAX);
    team.reports(1, &[talks(ONE, Some(false))]);
    assert_eq!(team.asks(1, AgentUnwatch { which: OrAll::ALL }).unwrap().watching, []);
    let refused = team.asks(1, watch("agt_1", WatchedFor::ALL)).unwrap_err();
    assert_eq!(refused.code(), ErrorCode::WrongKind, "itself");
}

/// An agent knows its commands by the names that its harness gives them, and Deckhand's commands take ids.
#[test]
fn a_report_says_which_ids_its_tasks_have() {
    let mut team = Team::new();
    team.starts(1, new(1));
    let names = |reply: ReportReply| reply.tasks.unwrap_or_default().into_iter().map(|it| (it.name.into_string(), it.task)).collect::<Vec<_>>();
    let first = names(team.reports(1, &[now(true, &["sh1"])]));
    assert_eq!(first[0].0, "sh1");
    let begun = names(team.reports(1, &[begins("sh2"), json!({ "fact": "task_output", "task": "sh1" })]));
    assert_eq!(begun.iter().map(|(name, _)| &**name).collect::<Vec<_>>(), ["sh2"]);
    assert_eq!(names(team.reports(1, &[ends("sh2")])), []);
    let all = names(team.reports(1, &[now(true, &["sh1"])]));
    assert_eq!(all, first, "one that says anew how everything is hears all of them again");
    let rows: Vec<_> = team.row(1).tasks.unwrap().into_iter().map(|row| row.task).collect();
    assert!(rows.contains(&first[0].1) && rows.contains(&begun[0].1));
}

// T3
#[test]
fn gathering_valid_match_counts_never_ends_the_core() {
    use deckhand_protocol::number::Count;

    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["w"])]);
    for more in [Count::MAX.get(), 1] {
        let output = json!({
            "fact": "task_output", "task": "w",
            "matched": ["ready"], "more_matched": more
        });
        let heard = team.tries(1, None, &[output]);
        assert!(matches!(heard, Heard::Done | Heard::Refused(ErrorCode::BadArguments)));
    }
    assert_eq!(team.state(1), "working");
}

// T8
#[test]
fn an_idle_child_that_owes_a_result_is_still_work_to_wait_for() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.starts(2, child_of(1, 2, true));
    team.reports(2, &[now(false, &[])]);
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, wait(json!([])));
    assert_eq!(team.waited(&mut own), None);
    team.reports(2, &[gives("42")]);
    team.ends(2, Some(Exit::Code(0)));
    let reply = team.waited(&mut own).unwrap().unwrap();
    assert_eq!(said(&reply.news), ["no 2 exited done: 42"]);
}

// T9
#[test]
fn a_wait_for_a_tab_that_has_exited_ends_at_once() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| cx.model.probe.set_live("tab_9", "exited The shell"));
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, wait(json!([{ "kind": "agent", "agent": "tab_9" }])));
    let reply = team.waited(&mut own).expect("nothing more can happen there").unwrap();
    assert_eq!(said(&reply.news), ["exited The shell"]);
}

// T10
#[test]
fn closing_a_running_agents_tab_ends_the_wait_once() {
    let mut team = Team::new();
    team.starts(2, new(2));
    team.reports(2, &[now(true, &[])]);
    let mut script = team.desk.program(testing::for_script());
    team.desk.asks(&mut script, wait(json!([{ "kind": "agent", "agent": "agt_2" }])));
    assert_eq!(team.waited(&mut script), None);
    team.desk.does(|cx| forgotten(cx, agent(2)));
    let reply = team.waited(&mut script).unwrap().unwrap();
    assert_eq!(said(&reply.news), ["exited no 2"]);
}

// T12
#[test]
fn a_visible_child_does_not_name_a_hidden_agent_that_stopped_it() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.starts(2, New { harness: "claude".parse().unwrap(), ..child_of(1, 2, true) });
    team.starts(3, New { known: Known { account: other_account(true), ..new(3).known }, ..new(3) });
    team.desk.does(|cx| testing::may(cx, 3, Level::Free, Some(Reach::AllLocal)));
    let parent = Caller::Agent { agent: agent(1), role: AgentRole::TabAgent };
    let see = See { model: team.desk.model(), who: &parent };
    assert!(is_shown(&see, agent(2)));
    assert!(!is_shown(&see, agent(3)));
    team.desk.does(|cx| stops(cx, agent(2), Caller::Agent { agent: agent(3), role: AgentRole::TabAgent }));
    team.ends(2, Some(Exit::Signal(15)));
    let reply = team.asks(1, wait(json!([]))).unwrap();
    let encoded = serde_json::to_string(&reply).unwrap();
    assert!(encoded.contains("stopped"), "{encoded}");
    assert!(!encoded.contains("agt_3"), "{encoded}");
}

// T13
#[test]
fn matched_lines_fit_the_encoded_wait_budget() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[]), json!({ "fact": "task_began", "task": "w", "kind": "watch", "title": "watch" })]);
    team.reports(
        1,
        &[json!({
            "fact": "task_output", "task": "w",
            "matched": vec!["🛟".repeat(300); 20]
        })],
    );
    let reply = team.asks(1, wait(json!([]))).unwrap();
    assert!(!reply.news.is_empty());
    let bytes = serde_json::to_vec(&reply).unwrap().len();
    assert!(bytes <= deckhand_protocol::catalogue::ANSWER_BYTES as usize, "{bytes}");
}

// T14
#[test]
fn the_detail_promised_in_news_survives_a_restart() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["build"])]);
    let long = "a result with words\n".repeat(600);
    team.reports(1, &[json!({ "fact": "task_ended", "task": "build", "result": long })]);
    team.restarts();
    let reply = team.asks(1, wait(json!([]))).unwrap();
    let NewsItem::Task(task) = &reply.news[0].news else { panic!("{reply:?}") };
    let preview = task.task.last_output.as_ref().unwrap().as_str();
    assert!(preview.contains("agent.status"), "{preview}");
    let status = team.looks_at(1, "agt_1").unwrap();
    let row = status.tasks.unwrap().into_iter().find(|row| row.task == task.task.task).unwrap();
    assert_eq!(row.last_output.as_ref().map(Text::as_str), Some(long.as_str()));
}

// T15
#[test]
fn a_repeated_output_hook_is_one_match() {
    let mut team = Team::new();
    team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
    team.waits(1_000);
    team.hook(1, 100, &[turn_begins(), begins("w")]);
    let matched = json!({ "fact": "task_output", "task": "w", "matched": ["ready"] });
    team.hook(1, 200, std::slice::from_ref(&matched));
    team.hook(1, 200, &[matched]);
    let all = team.is_shown_all(1);
    let lines: Vec<_> = all
        .iter()
        .flat_map(|item| match item {
            NewsItem::Matched(it) => it.lines.iter().map(Line::as_str),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(lines, ["ready"]);
}

// T16
#[test]
fn a_task_that_begins_and_ends_in_one_report_has_its_id() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let report = team.reports(1, &[begins("sh1"), ends("sh1")]);
    let named = report.tasks.expect("the report began sh1");
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].name.as_str(), "sh1");
    let reply = team
        .asks(
            1,
            wait(json!([
                { "kind": "task", "task": named[0].task }
            ])),
        )
        .unwrap();
    let NewsItem::Task(it) = &reply.news[0].news else { panic!("{reply:?}") };
    assert_eq!(it.task.task, named[0].task);
}

#[test]
fn hiding_short_values_near_the_text_limit_does_not_end_the_core() {
    use deckhand_protocol::text::Text;
    let input = "a".repeat(8_200_000) + "\n" + &["password", "x\n"].join("=").repeat(12_000);
    let result = Text::new(input).unwrap();
    let fact = deckhand_protocol::agent::Fact::TurnEnded(deckhand_protocol::agent::TurnEndedFact { how: None, message: None, result: Some(result) });
    let kept = report::as_it_is_kept(fact);
    let deckhand_protocol::agent::Fact::TurnEnded(it) = kept else { panic!() };
    assert!(!it.result.unwrap().as_str().contains("=x"));
}

#[test]
fn two_valid_reports_of_matches_cannot_overflow_the_count() {
    use deckhand_protocol::number::Count;
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["w"])]);
    let printed = |more| {
        json!({
            "fact": "task_output", "task": "w",
            "matched": ["ready"], "more_matched": more
        })
    };
    team.reports(1, &[printed(Count::MAX.get())]);
    team.reports(1, &[printed(1)]);
    let news = team.is_shown_all(1);
    let [NewsItem::Matched(it)] = &news[..] else { panic!("{news:?}") };
    assert_eq!(it.more, Some(Count::MAX));
}

#[test]
fn a_whole_answer_fits_with_multibyte_matches_and_running_tasks() {
    for many in [false, true] {
        let mut team = Team::new();
        team.starts(1, new(1));
        let names: Vec<_> = (0..500).map(|n| format!("build-{n}")).collect();
        let names: Vec<_> = if many { names.iter().map(String::as_str).collect() } else { vec!["w"] };
        team.reports(1, &[now(true, &names)]);
        let lines = if many { vec!["done".to_string()] } else { vec!["雪".repeat(300); 20] };
        team.reports(
            1,
            &[json!({
                "fact": "task_output",
                "task": if many { "build-0" } else { "w" },
                "matched": lines
            })],
        );
        let mut own = team.a_program(1);
        team.desk.asks(&mut own, wait(json!([])));
        let reply = team.waited(&mut own).unwrap().unwrap();
        assert!(!reply.news.is_empty());
        assert_eq!(reply.running.len() + reply.more_running.unwrap_or_default() as usize, names.len());
        let bytes = serde_json::to_vec(&reply).unwrap().len();
        assert!(bytes <= 8 << 10, "{bytes} bytes, many={many}");
    }
}

#[test]
fn the_detail_promised_by_unconfirmed_news_survives_a_kill() {
    let mut team = Team::new();
    team.starts(1, new(1));
    let result = "whole result ".repeat(1_000);
    team.reports(1, &[now(true, &["build"])]);
    team.reports(
        1,
        &[json!({
            "fact": "task_ended", "task": "build", "result": result
        })],
    );
    team.restarts();
    team.reports(1, &[now(true, &[])]);
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, wait(json!([])));
    let reply = team.waited(&mut own).unwrap().unwrap();
    let NewsItem::Task(it) = &reply.news[0].news else { panic!() };
    assert!(it.task.last_output.as_ref().unwrap().as_str().contains("agent.status"));
    let detail = team.looks_at(1, "agt_1").unwrap();
    let task = detail.tasks.unwrap().into_iter().find(|row| row.task == it.task.task).unwrap();
    assert_eq!(task.last_output.unwrap().as_str(), result);
}

#[test]
fn a_prompt_derived_title_hides_the_password_that_v1_hid() {
    let mut team = Team::new();
    let mut script = team.listens();
    let mut one = new(1);
    one.known.title = title("my password is hunter2", false);
    team.starts(1, one);
    team.reports(1, &[now(false, &[]), turn_begins()]);
    let events = team.events(&mut script);
    assert!(events.iter().any(|it| it.starts_with("prompt in ")));
    assert!(events.iter().all(|it| !it.contains("hunter2")));
    assert!(!team.stored(1).unwrap().contains("hunter2"));
}

#[test]
fn a_turn_ending_with_a_question_needs_the_user_too() {
    let mut watching = Watching::new();
    let team = &mut watching.team;
    team.reports(2, &[turn_begins()]);
    team.asks(1, watch("agt_2", &[WatchedFor::NeedsUser])).unwrap();
    team.reports(2, &[turn_ends("question")]);
    assert_eq!(team.hears(1), ["needs_user no 2"]);
    let again = team.asks(1, watch("agt_2", &[WatchedFor::NeedsUser])).unwrap();
    assert_eq!(again.already, Some(vec![WatchedFor::NeedsUser]));
    assert!(again.watching.is_empty());
}

#[test]
fn a_wait_on_a_tab_that_is_done_answers_at_once() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| cx.model.probe.set_live("tab_9", "quiet The shell"));
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, wait(json!([{"kind":"agent","agent":"tab_9"}])));
    let reply = team.waited(&mut own).expect("already finished").unwrap();
    assert_eq!(said(&reply.news), ["finished The shell"]);
}

#[test]
fn a_report_names_a_task_that_also_ended_in_it() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let reply = team.reports(1, &[begins("sh1"), ends("sh1")]);
    let news = team.is_shown_all(1);
    let [NewsItem::Task(it)] = &news[..] else { panic!("{news:?}") };
    let names = reply.tasks.expect("the report began sh1");
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].name.as_str(), "sh1");
    assert_eq!(names[0].task, it.task.task);
}

#[test]
fn a_reply_has_exactly_one_outcome() {
    for (fields, valid) in [
        (json!({}), false),
        (json!({"text":"yes","without":"gone"}), false),
        (json!({"text":"yes"}), true),
        (json!({"without":"expired"}), true),
        (json!({"without":"declined"}), true),
        (json!({"without":"gone"}), true),
    ] {
        let mut news = json!({"kind":"reply","mail":"mail_1","from":"agt_2"});
        news.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        assert_eq!(serde_json::from_value::<NewsItem>(news.clone()).is_ok(), valid, "{news}");
    }
}
