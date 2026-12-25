//! **Whatever an agent is told reaches it once.** Agent 1 with an integration that shows notices, or with hooks alone, and a command line
//! that waits for it. A reader beside it (`Reader`) keeps its own list of what happened, what came and what it has printed, and knows
//! nothing of queues.
//!
//! | Judged | What |
//! |---|---|
//! | after each step | one number is one event, for ever. What was taken back is never given to anybody, and nothing else is ever said not to have been given |
//! | after each step | nothing comes as a notice while a turn runs or somebody waits. A `wait` that is open has nothing to say, and each has one answer |
//! | after each step | with nobody in the way, all that is to begin a turn is on its way: over the link, or in the hands of a domain above |
//! | with each answer | it says that there is nothing only if there is nothing |
//! | at the end | all of it was printed, each thing under one number |
//!
//! What is judged of what is on its way holds once the core has looked at what is due. That it hasn't yet is a step too (`AtOnce`).
//!
//! Every order of a few steps with two things to tell (`every_way`), and many long ones with more.

use std::collections::BTreeSet;

use deckhand_protocol::{
    agent::{Integration, IntegrationAbility, News as Told, TaskKind, TaskNews, TaskRow},
    command::{
        agents::{Wait, WaitReply},
        desk::RequestCancel,
    },
    hello::IntegrationHello,
    id::{RequestId, TaskId},
    message::{ClientMessage, Final, Finally, Finished, NewsMessage, NewsSeen, ResultMessage, Said},
    number::{Count, Positive},
    text::Wall,
};

use super::*;
use crate::engine::tokens;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Something happens that is to begin a turn, or that isn't.
    Happens,
    HappensQuietly,
    /// The last thing that happened isn't wanted any more.
    IsTakenBack,
    Waits,
    /// So long as it said that it wants to wait at most.
    TimesOut,
    Cancels,
    /// Whoever waits is killed.
    HangsUp,
    TurnBegins,
    TurnEnds,
    /// A hook of a tool beside the others, in the middle of its turn.
    AToolReports,
    /// What has come is printed, and later that is said.
    Prints,
    Confirms,
    /// The link of the integration is lost, with what is on its way, and it is there again at once.
    Reconnects,
    /// The core is killed.
    Killed,
    /// Its program ends, and another one goes on.
    AnotherProgram,
    /// The next step comes before the core has looked at what is due.
    AtOnce,
}
const STEPS: [Step; 16] = {
    use Step::*;
    [Happens, HappensQuietly, IsTakenBack, Waits, TimesOut, Cancels, HangsUp, TurnBegins, TurnEnds, AToolReports, Prints, Confirms, Reconnects, Killed, AnotherProgram, AtOnce]
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum By {
    Integration,
    CommandLine,
    /// Whoever speaks with its harness themselves.
    Above,
}
#[derive(Debug)]
struct Event {
    quiet: bool,
    was_taken_back: bool,
}
struct Reader {
    team: Team,
    hooks: bool,
    command_line: Someone,
    turn: bool,
    /// Its program.
    key: u64,
    /// By the number in its title.
    happened: Vec<Event>,
    /// Who has which number, as far as anything came.
    numbers: BTreeMap<u64, usize>,
    /// It came, and isn't printed.
    came: Vec<(By, Vec<Told>)>,
    /// It is printed, and nobody has said so.
    printed: Option<(By, u64)>,
    all_printed: BTreeSet<u64>,
    /// The highest that was confirmed.
    confirmed: u64,
    /// Those of the command line that have no answer yet.
    waits: Vec<RequestId>,
    reports: Vec<RequestId>,
    ms: u64,
    /// The core has yet to look at what is due, and the step after this one comes first.
    is_ahead: bool,
    /// So it was with the step before, and the core hasn't looked since.
    has_due: bool,
}
fn an_event(n: usize) -> NewsItem {
    let task = TaskRow {
        task: TaskId::here(1_000 + n as u64),
        kind: TaskKind::Command,
        title: Line::new(n.to_string()).unwrap(),
        started: Wall::at(0),
        ended: Some(Wall::at(1)),
        exit: None,
        outcome: None,
        last_output: None,
        agent: None,
    };
    NewsItem::Task(TaskNews { task })
}
fn number(news: &NewsItem) -> usize {
    let NewsItem::Task(it) = news else { panic!("{news:?}") };
    it.task.title.as_str().parse().unwrap()
}
impl Team {
    /// Another program of this agent's.
    pub(super) fn a_program(&mut self, n: u64) -> Someone {
        self.desk.program(testing::for_agent(n))
    }
    /// The integration of this agent, which can show it a notice, with a link of its own. It hasn't said anything yet.
    pub(super) fn has_an_integration(&mut self, n: u64) {
        let mut token = None;
        self.desk.does(|cx| token = Some(tokens::give(cx, testing::for_agent(n))));
        let line = |text: &str| Line::new(text).unwrap();
        let integration = Integration { harness: "pi".parse().unwrap(), version: line("1"), tools: vec![], abilities: vec![IntegrationAbility::Notices], failed: None };
        let hello = Client::Integration(IntegrationHello { token: token.unwrap(), integration });
        let link = self.desk.opens(Peer::Program { line: vec![testing::program(201)], ours: None }, hello).unwrap();
        self.links.insert(n, link);
    }
}
impl Reader {
    fn new(hooks: bool) -> Self {
        let mut team = Team::new();
        team.starts(1, New { reporter: if hooks { Reporter::Hooks } else { Reporter::Link }, ..new(1) });
        if !hooks {
            team.has_an_integration(1);
        }
        let command_line = team.a_program(1);
        let (happened, numbers, came, all_printed, waits, reports) = Default::default();
        let mut it = Self { team, hooks, command_line, turn: false, key: 1, happened, numbers, came, printed: None, all_printed, confirmed: 0, waits, reports, ms: 0, is_ahead: false, has_due: false };
        it.says_how_it_is();
        it.is_right();
        it
    }
    fn reports(&mut self, facts: &[Value]) {
        self.ms += 1;
        if self.has_due {
            self.team.desk.there.0.borrow_mut().now += 1;
        } else {
            self.team.waits(1);
        }
        let Seen { facts, .. } = seen(facts);
        let link = self.team.links.get_mut(&1).unwrap();
        let began = self.hooks.then(|| Serial::new(self.ms * 1_000_000).unwrap());
        // (each hook here can show its agent a text)
        let report = AgentReport { facts, conversation: None, began, takes_news: self.hooks.then_some(true) };
        self.reports.push(self.team.desk.asks(link, report));
    }
    /// An integration says it first over each link. Of one with hooks the last one is asked for again.
    fn says_how_it_is(&mut self) {
        self.reports(&[now(self.turn, &[])]);
    }
    fn link(&mut self, by: By) -> &mut Someone {
        if by == By::Integration { self.team.links.get_mut(&1).unwrap() } else { &mut self.command_line }
    }
    /// Whether it can be done now, and then it is.
    fn does(&mut self, step: Step) -> bool {
        // (what has come by now came before this)
        self.takes_in();
        match step {
            Step::AtOnce if !self.is_ahead => {
                self.is_ahead = true;
                return true;
            }
            Step::Happens | Step::HappensQuietly => {
                let (n, quiet) = (self.happened.len(), step == Step::HappensQuietly);
                self.happened.push(Event { quiet, was_taken_back: false });
                self.team.desk.does(|cx| tell(cx, agent(1), an_event(n), if quiet { Voice::Quiet } else { Voice::Wakes }));
            }
            Step::IsTakenBack => {
                let Some(n) = self.happened.iter().rposition(|it| !it.was_taken_back) else { return false };
                let mut was_there = false;
                self.team.desk.does(|cx| was_there = withdraw(cx, agent(1), |news| number(news) == n));
                assert_eq!(was_there, !self.numbers.values().any(|given| *given == n), "whether anybody has {n}");
                self.happened[n].was_taken_back = was_there;
            }
            Step::Waits if self.waits.len() < 2 => {
                let wait = Wait { any: None, timeout_ms: Positive::new(50_000), seen: None };
                // (one that it goes on with: `may_come`)
                self.team.desk.does(|cx| cx.model.probe.set_live("owed", "agt_1 mail_1"));
                let id = self.team.desk.asks(&mut self.command_line, wait);
                self.waits.push(id);
            }
            Step::TimesOut if !self.waits.is_empty() => self.team.waits(50_000),
            Step::Cancels if !self.waits.is_empty() => {
                let request = *self.waits.last().unwrap();
                self.team.desk.asks(&mut self.command_line, RequestCancel { request });
            }
            Step::HangsUp => {
                self.takes_in();
                let old = self.command_line.clone();
                self.team.desk.hangs_up(&old);
                self.came.retain(|(by, _)| *by != By::CommandLine);
                self.printed = self.printed.filter(|(by, _)| *by != By::CommandLine);
                self.waits.clear();
                self.command_line = self.team.a_program(1);
            }
            Step::TurnBegins if !self.turn => {
                self.turn = true;
                self.reports(&[turn_begins()]);
            }
            Step::TurnEnds if self.turn => {
                self.turn = false;
                self.reports(&[turn_ends("finished")]);
            }
            Step::AToolReports if self.hooks && self.turn => {
                let waits = self.waits.clone();
                self.reports(&[json!({ "fact": "context", "used": 1, "window": 2 })]);
                self.takes_in();
                assert_eq!(self.waits, waits, "a `wait` beside another tool goes on");
            }
            Step::Prints if !self.came.is_empty() => {
                let (by, news) = self.came.remove(0);
                self.printed = news.last().map(|last| (by, last.seq.get()));
                // (whoever shows it goes by the numbers)
                self.all_printed.extend(news.iter().map(|it| it.seq.get()));
            }
            Step::Confirms if let Some((by, seq)) = self.printed.take() => {
                self.confirmed = self.confirmed.max(seq);
                let seq = Count::new(seq).unwrap();
                if by == By::Above {
                    self.team.desk.does(|cx| was_shown(cx, agent(1), seq).unwrap());
                } else {
                    let link = self.link(by).clone();
                    self.team.desk.says(&link, &ClientMessage::NewsSeen(NewsSeen { seq }));
                }
            }
            Step::Reconnects if !self.hooks => {
                self.takes_in();
                let link = self.team.links[&1].clone();
                self.team.desk.leaves(&link);
                self.came.retain(|(by, _)| *by != By::Integration);
                self.team.desk.comes_back(self.team.links.get_mut(&1).unwrap());
                self.says_how_it_is();
            }
            Step::Killed => {
                self.takes_in();
                self.team.restarts();
                self.team.desk.comes_back(&mut self.command_line);
                // (nobody has asked the next core for anything)
                (self.waits, self.reports) = Default::default();
                self.came.retain(|(by, _)| *by != By::Above);
                self.printed = self.printed.filter(|(by, _)| *by != By::Above);
                self.says_how_it_is();
            }
            Step::AnotherProgram => {
                self.takes_in();
                self.team.ends(self.key, None);
                (self.key, self.turn) = (self.key + 1, false);
                (self.came, self.printed) = Default::default();
                self.takes_in();
                assert!(self.waits.is_empty(), "nobody is there any more who waits");
                self.team.goes_on(1);
                self.team.begins(1, self.key);
                self.says_how_it_is();
            }
            _ => return false,
        }
        self.has_due = std::mem::take(&mut self.is_ahead);
        if !self.has_due {
            self.is_right();
        }
        true
    }

    // ---- what comes
    fn takes_in(&mut self) {
        // (a `wait` that ended lets a notice go: so its answer came first)
        for by in [By::CommandLine, By::Integration] {
            let mut link = self.link(by).clone();
            let all = self.team.desk.hears(&mut link);
            *self.link(by) = link;
            all.into_iter().for_each(|message| self.hears(by, message));
        }
        // (a domain above that speaks with the harness)
        let untold = self.team.desk.model().probe.live("untold").is_some();
        if untold {
            let mut news = vec![];
            self.team.desk.does(|cx| {
                cx.model.probe.forget("untold");
                news = takes(cx, agent(1));
            });
            self.has(By::Above, news);
        }
    }
    fn hears(&mut self, by: By, message: CoreMessage) {
        let (id, answer) = match message {
            CoreMessage::News(NewsMessage { news }) => {
                assert!(!self.turn && self.waits.is_empty(), "it is sent {news:?} into a turn, or beside a `wait`");
                assert!(by == By::Integration && !news.is_empty(), "{by:?} is sent {news:?}");
                return self.has(by, news);
            }
            CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { id, answer, .. }) => (id, answer),
            CoreMessage::Result(ResultMessage { result: Said::Pending(_), .. }) => return,
            other => panic!("{other:?}"),
        };
        if let Some(at) = self.reports.iter().position(|it| *it == id) {
            self.reports.remove(at);
            return self.has(by, answer.read::<AgentReport>().unwrap().news.unwrap_or_default());
        }
        let Some(at) = self.waits.iter().position(|it| *it == id) else {
            // (that of a cancel)
            return assert!(matches!(answer, Final::Ok(_)) && !answer.clone().read::<Wait>().is_ok(), "a second answer to one `wait`: {answer:?}");
        };
        self.waits.remove(at);
        match answer.read::<Wait>() {
            Err(why) => assert_eq!(why.code(), ErrorCode::Cancelled),
            Ok(WaitReply { news, .. }) if news.is_empty() => assert!(self.held().next().is_none(), "it is told that there is nothing, and there is {:?}", self.held().collect::<Vec<_>>()),
            Ok(WaitReply { news, last, .. }) => {
                assert_eq!(last, None);
                self.has(by, news);
            }
        }
    }
    fn has(&mut self, by: By, news: Vec<Told>) {
        for it in &news {
            let (seq, n) = (it.seq.get(), number(&it.news));
            assert_eq!(*self.numbers.entry(seq).or_insert(n), n, "one number is two events");
            assert!(self.numbers.iter().all(|(other, its)| *its != n || *other == seq), "one event has two numbers: {:?}", self.numbers);
            assert!(!self.happened[n].was_taken_back, "{n} was taken back, and comes");
            assert!(seq > self.confirmed, "{n} comes again, though it is known to have been shown");
        }
        if !news.is_empty() {
            self.came.push((by, news));
        }
    }

    // ---- the judge
    /// All that the next steps can depend on.
    fn state(&self) -> String {
        let held: Vec<_> = self.held().collect();
        let of = |seqs: &mut dyn Iterator<Item = u64>| seqs.map(|seq| held.iter().position(|n| *n == self.numbers[&seq])).collect::<Vec<_>>();
        let came: Vec<_> = self.came.iter().map(|(by, news)| (*by, of(&mut news.iter().map(|it| it.seq.get())))).collect();
        let printed = self.printed.map(|(by, seq)| (by, of(&mut [seq].into_iter())));
        let last_is_held = self.happened.iter().rposition(|it| !it.was_taken_back).map(|n| held.contains(&n));
        format!("{} {} {:?} {came:?} {printed:?} {last_is_held:?} {}", self.waits.len(), self.reports.len(), (self.is_ahead, self.has_due), stands(&self.team, 1))
    }
    /// What happened and isn't known to have been shown.
    fn held(&self) -> impl Iterator<Item = usize> {
        let number = |n: usize| self.numbers.iter().find(|(_, its)| **its == n).map(|(seq, _)| *seq);
        let is_held = move |(n, it): &(usize, &Event)| !it.was_taken_back && number(*n).is_none_or(|seq| seq > self.confirmed);
        self.happened.iter().enumerate().filter(is_held).map(|(n, _)| n)
    }
    fn is_right(&mut self) {
        self.team.waits(0);
        self.takes_in();
        let is_to_begin_one = self.held().any(|n| !self.happened[n].quiet);
        assert!(self.waits.len() <= 1, "another `wait` takes the place of the one before");
        assert!(self.waits.is_empty() || !is_to_begin_one, "it waits, and there is something for it");
        let is_free = self.waits.is_empty() && !self.turn;
        assert!(!is_free || !is_to_begin_one || !self.came.is_empty() || self.printed.is_some() || self.hooks && self.is_silent(), "nothing takes it there");
    }
    /// After a restart, until its first hook, nobody knows whether a turn runs.
    fn is_silent(&self) -> bool {
        !matches!(does(self.team.desk.model(), agent(1)).unwrap().0, ActivityState::Idle(_))
    }
    /// Whatever is still to come comes, and is printed.
    fn comes_to_rest(mut self) {
        (self.is_ahead, self.has_due) = (false, false);
        self.is_right();
        self.does(Step::TurnEnds);
        for _ in 0..3 {
            self.does(Step::Happens);
            while self.does(Step::Confirms) || self.does(Step::Prints) {}
        }
        assert_eq!(self.held().next(), None, "it was never told {:?}", self.held().collect::<Vec<_>>());
        let printed: Vec<_> = self.all_printed.iter().map(|seq| self.numbers[seq]).collect();
        assert_eq!(printed.iter().collect::<BTreeSet<_>>().len(), printed.len(), "something was printed twice, as if it were two");
        let wanted = self.happened.iter().enumerate().filter(|(_, it)| !it.was_taken_back).map(|(n, _)| n);
        assert_eq!(printed.iter().copied().collect::<BTreeSet<_>>(), wanted.collect());
    }
}
/// So much can wait to be told at a time here, and so many batches can lie there and not be printed.
const HELD_MAX: usize = 2;
const CAME_MAX: usize = 2;
/// So long is an order at most, of all that there are. (With 5 it is 875 states over a link and 1195 with hooks, in some minutes. The long
/// ones are drawn.)
const MOST: usize = 4;
fn in_every_order(hooks: bool) {
    let goes = |steps: &[Step]| {
        let mut reader = Reader::new(hooks);
        let could = steps.iter().all(|step| reader.does(*step) && reader.held().count() <= HELD_MAX && reader.came.len() <= CAME_MAX);
        could.then(|| (reader.state(), reader))
    };
    let (states, tried) = every_way(&STEPS, MOST, goes, Reader::comes_to_rest);
    assert!(states > 100 && tried > 1_000, "{states} {tried}");
}
#[test]
fn each_thing_reaches_an_agent_with_a_link_once_in_every_order() {
    in_every_order(false);
}
#[test]
fn each_thing_reaches_an_agent_with_hooks_once_in_every_order() {
    in_every_order(true);
}
proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 4, max_shrink_iters: 4_000, ..ProptestConfig::default() })]
    #[test]
    fn each_thing_reaches_an_agent_once_in_long_orders(hooks in any::<bool>(), steps in vec(proptest::sample::select(STEPS.to_vec()), 5..60)) {
        let mut reader = Reader::new(hooks);
        for step in steps {
            reader.does(step);
        }
        reader.comes_to_rest();
    }
}

/// The numbers that came as notices since.
fn notices(team: &mut Team) -> Vec<u64> {
    team.waits(0);
    let all = team.desk.hears(team.links.get_mut(&1).unwrap());
    all.into_iter().filter_map(|message| if let CoreMessage::News(it) = message { Some(it.news) } else { None }).flatten().map(|it| it.seq.get()).collect()
}
/// With a full disk, what the world did still counts, and its number isn't stored. After a crash that could be another thing's: so nobody is
/// given it before it is.
#[test]
fn nobody_is_given_what_isnt_stored() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.has_an_integration(1);
    team.reports(1, &[now(false, &[])]);
    let mut own = team.a_program(1);
    let is_full = |team: &Team, is_full: bool| team.desk.there.0.borrow_mut().trouble = is_full.then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    let stored = |team: &Team| team.desk.there.0.borrow().store.keys().filter(|(table, _)| table == "agent_news").count();
    is_full(&team, true);
    team.desk.happens(|cx| tell(cx, agent(1), an_event(0), Voice::Wakes));
    team.waits(20_000);
    assert_eq!((notices(&mut team), stored(&team)), (vec![], 0));
    team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen: None });
    assert_eq!(answer::<Wait>(&mut team.desk, &mut own).unwrap_err().code(), ErrorCode::DiskFull);
    is_full(&team, false);
    team.waits(5_000);
    assert_eq!((notices(&mut team), stored(&team)), (vec![1], 1));
}
/// Whoever speaks with it has just given it a prompt, or nothing can begin: then no notice goes there.
#[test]
fn nothing_is_sent_while_a_prompt_is_on_its_way_or_no_turn_can_begin() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.has_an_integration(1);
    team.reports(1, &[now(false, &[])]);
    team.desk.does(|cx| prompted(cx, agent(1)));
    team.desk.does(|cx| tell(cx, agent(1), an_event(0), Voice::Wakes));
    assert_eq!(notices(&mut team), [0; 0]);
    team.reports(1, &[turn_begins()]);
    team.reports(1, &[json!({ "fact": "quota_exhausted" }), turn_ends("failed")]);
    assert!(team.state(1).starts_with("parked"), "{}", team.state(1));
    assert_eq!(notices(&mut team), [0; 0]);
    team.reports(1, &[turn_begins()]);
    team.desk.does(|cx| tell(cx, agent(1), an_event(1), Voice::Wakes));
    team.reports(1, &[turn_ends("finished")]);
    assert_eq!(notices(&mut team), [1, 2]);
}
