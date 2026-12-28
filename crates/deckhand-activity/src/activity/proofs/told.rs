//! **Whatever an agent is told reaches it once.** Agent 1 with an integration that shows notices, or with hooks alone, and a command line
//! that waits for it. A reader beside it (`Reader`) keeps its own list of what happened, what came and what it has printed, and knows
//! nothing of queues.
//!
//! | Judged | What |
//! |---|---|
//! | after each step | one number is one event, for ever. What was taken back is never given to anybody, and nothing else is ever said not to have been given |
//! | after each step | nothing comes as a notice while a turn runs or somebody waits, but for what its starter says to it, and with that what it was given before. A `wait` that is open has nothing to say, and each has one answer |
//! | after each step | whatever is given for the first time has a higher number than all that was said to be shown |
//! | after each step | whoever said something can see whether it still waits |
//! | when its program ends | its starter hears which of its words nobody said were shown |
//! | after each step | with nobody in the way, all that is to begin a turn is on its way: over the link, or in the hands of a domain above |
//! | after an attempt that failed | a domain above isn't asked again before 5 s are over |
//! | with each answer | it says that there is nothing only if there is nothing |
//! | at the end | all of it was printed, each thing under one number |
//!
//! What a core can't read isn't there for as long as it runs. The next one can, and then it comes like all the rest: with a new number if
//! others went before it.
//!
//! What is judged of what is on its way holds once the core has looked at what is due. That it hasn't yet is a step too (`AtOnce`).
//!
//! Every order of a few steps with two things to tell (`every_way`), and many long ones with more.

use std::collections::BTreeSet;

use deckhand_protocol::{
    agent::{Integration, IntegrationAbility, MailNews, News as Told, Sender, TaskKind, TaskNews, TaskRow},
    command::{
        agents::{Wait, WaitReply},
        desk::RequestCancel,
    },
    hello::IntegrationHello,
    id::{MailId, RequestId, TaskId},
    message::{ClientMessage, Final, Finally, Finished, NewsMessage, NewsSeen, ResultMessage, Said},
    number::{Count, Positive},
    text::{Text, Wall},
};

use super::*;
use crate::engine::tokens;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Something happens that is to begin a turn, or that isn't.
    Happens,
    HappensQuietly,
    /// Whoever started it says something to it.
    IsToldAWord,
    IsToldAWordQuietly,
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
    /// Only the first piece of it, and the others are lost.
    PrintsTheFirst,
    Confirms,
    /// The domain above couldn't show it.
    Fails,
    /// So long that it is offered it again.
    ItRests,
    /// The link of the integration is lost, with what is on its way, and it is there again at once.
    Reconnects,
    /// Another integration speaks for this agent from now on, and the one before is connected still.
    IsReplaced,
    /// The core is killed.
    Killed,
    /// And the next one can't read the first thing that is still to be told.
    KilledAndCantRead,
    /// Its program ends, and another one goes on.
    AnotherProgram,
    /// The next step comes before the core has looked at what is due.
    AtOnce,
}
const STEPS: [Step; 23] = {
    use Step::*;
    #[rustfmt::skip]
    let all = [
        Happens, HappensQuietly, IsToldAWord, IsToldAWordQuietly, IsTakenBack, Waits, TimesOut, Cancels, HangsUp, TurnBegins, TurnEnds, AToolReports, Prints, PrintsTheFirst, Confirms, Fails, ItRests, Reconnects,
        IsReplaced, Killed, KilledAndCantRead, AnotherProgram, AtOnce,
    ];
    all
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum By {
    Integration,
    CommandLine,
    /// Whoever speaks with its harness themselves.
    Above,
}
#[derive(Debug, Default)]
struct Event {
    quiet: bool,
    is_word: bool,
    was_taken_back: bool,
    /// Its number, if anybody was given it.
    seq: Option<u64>,
    /// Somebody has said that it was shown.
    is_known: bool,
    /// Once a core couldn't read it. So it can have another number since, and be printed under both.
    was_unread: bool,
}
type Row = ((String, String), String);
struct Reader {
    team: Team,
    hooks: bool,
    /// Its integration can put something into a turn.
    steers: bool,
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
    /// The highest number that was said to be shown.
    known: u64,
    /// Who was given some last, and up to which number, as long as that attempt lasts.
    goes: Option<(By, u64, u64)>,
    /// It failed, and 5 s aren't over.
    rests: bool,
    /// What this core can't read, and how it stood in the store.
    unread: Option<(usize, Row)>,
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
        stalled: None,
    };
    NewsItem::Task(TaskNews { task })
}
fn a_word(n: usize) -> NewsItem {
    let from = Sender { agent: agent(2), harness: "pi".parse().unwrap(), title: Line::cleaned("no 2"), tab: None, conversation: None };
    NewsItem::Mail(MailNews { mail: MailId::here(n as u64 + 1), from, text: Text::new(n.to_string()).unwrap(), expects_reply: false, images: None })
}
fn number(news: &NewsItem) -> usize {
    match news {
        NewsItem::Task(it) => it.task.title.as_str().parse().unwrap(),
        NewsItem::Mail(it) => it.text.as_str().parse().unwrap(),
        _ => panic!("{news:?}"),
    }
}
impl Team {
    /// Another program of this agent's.
    pub(super) fn a_program(&mut self, n: u64) -> Someone {
        self.desk.program(testing::for_agent(n))
    }
    /// The integration of this agent, which can show it a notice, with a link of its own. It hasn't said anything yet.
    pub(super) fn has_an_integration(&mut self, n: u64) {
        self.has_an_integration_that(n, vec![IntegrationAbility::Notices]);
    }
    fn has_an_integration_that(&mut self, n: u64, abilities: Vec<IntegrationAbility>) {
        let mut token = None;
        self.desk.does(|cx| token = Some(tokens::give(cx, testing::for_agent(n))));
        let line = |text: &str| Line::new(text).unwrap();
        let integration = Integration { harness: "pi".parse().unwrap(), version: line("1"), tools: vec![], abilities, failed: None };
        let hello = Client::Integration(IntegrationHello { token: token.unwrap(), integration });
        let link = self.desk.opens(Peer::Program { line: vec![testing::program(201)], ours: None }, hello).unwrap();
        self.links.insert(n, link);
    }
}
impl Reader {
    /// (Agent 2 has started it, and nobody speaks for that one.)
    fn new(hooks: bool, steers: bool) -> Self {
        let mut team = Team::new();
        team.starts(2, new(2));
        team.is_made(1, 1, Level::Free, New { reporter: if hooks { Reporter::Hooks } else { Reporter::Link }, ..child_of(2, 1, false) });
        team.begins(1, KEY);
        if !hooks {
            team.has_an_integration_that(1, abilities(steers));
        }
        let command_line = team.a_program(1);
        let (happened, numbers, came, all_printed, waits, reports) = Default::default();
        let (goes, unread, printed) = Default::default();
        let mut it = Self {
            team,
            hooks,
            steers,
            command_line,
            turn: false,
            key: KEY,
            known: 0,
            happened,
            numbers,
            came,
            printed,
            all_printed,
            goes,
            rests: false,
            unread,
            waits,
            reports,
            ms: 0,
            is_ahead: false,
            has_due: false,
        };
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
        let report = AgentReport { facts, conversation: None, began, delivery_digest: None, takes_news: self.hooks.then_some(true) };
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
                self.happened.push(Event { quiet, ..Event::default() });
                self.team.desk.does(|cx| tell(cx, agent(1), an_event(n), if quiet { Voice::Quiet } else { Voice::Wakes }));
            }
            Step::IsToldAWord | Step::IsToldAWordQuietly => {
                let (n, quiet) = (self.happened.len(), step == Step::IsToldAWordQuietly);
                self.happened.push(Event { quiet, is_word: true, ..Event::default() });
                self.team.desk.does(|cx| says(cx, agent(1), a_word(n), if quiet { Voice::Quiet } else { Voice::Wakes }).unwrap());
            }
            Step::IsTakenBack => {
                let unread = self.unread.as_ref().map(|(n, _)| *n);
                let Some(n) = self.happened.iter().enumerate().rposition(|(n, it)| !it.was_taken_back && Some(n) != unread) else { return false };
                let mut was_there = false;
                self.team.desk.does(|cx| was_there = withdraw(cx, agent(1), |news| number(news) == n));
                assert_eq!(was_there, !self.numbers.values().any(|given| *given == n), "whether anybody has {n}");
                self.happened[n].was_taken_back = was_there;
            }
            Step::Waits if self.waits.len() < 2 => {
                let wait = Wait { any: None, timeout_ms: Positive::new(50_000), seen: None };
                // (one that it goes on with: `may_come`)
                self.team.desk.does(|cx| cx.model[Probe].set_live("owed", "agt_1 mail_1"));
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
                self.fails(By::CommandLine);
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
            Step::PrintsTheFirst if self.came.first().is_some_and(|(_, news)| news.len() > 1) => {
                let (by, news) = self.came.remove(0);
                self.printed = Some((by, news[0].seq.get()));
                self.all_printed.insert(news[0].seq.get());
            }
            Step::Fails if self.came.first().is_some_and(|(by, _)| *by == By::Above) => {
                self.team.desk.does(|cx| wasnt_shown(cx, agent(1)));
                self.fails(By::Above);
            }
            Step::ItRests if self.rests => {
                self.team.waits(4_999);
                self.takes_in();
                self.team.waits(1);
                self.rests = false;
            }
            Step::Confirms if let Some((by, seq)) = self.printed.take() => {
                self.is_known(by, seq);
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
                self.fails(By::Integration);
                self.team.desk.comes_back(self.team.links.get_mut(&1).unwrap());
                self.says_how_it_is();
            }
            Step::IsReplaced if !self.hooks => {
                self.takes_in();
                let before = self.team.links[&1].clone();
                self.fails(By::Integration);
                self.team.has_an_integration_that(1, abilities(self.steers));
                self.says_how_it_is();
                self.team.waits(0);
                // (what that one was given meanwhile has nothing to do with this)
                self.team.desk.leaves(&before);
            }
            Step::Killed | Step::KilledAndCantRead => {
                self.takes_in();
                let mut store = std::mem::take(&mut self.team.desk.there.0.borrow_mut().store);
                let read_again = self.unread.take().map(|(n, (key, row))| {
                    store.insert(key.clone(), row);
                    (n, key)
                });
                if step == Step::KilledAndCantRead {
                    let first = store.iter().find(|((table, key), row)| table == "agent_news" && key.contains("agt_1\"") && !row.contains("shown")).map(|(key, row)| (key.clone(), row.clone()));
                    let Some((key, row)) = first else {
                        self.team.desk.there.0.borrow_mut().store = store;
                        return false;
                    };
                    let n = number(&serde_json::from_str::<deckhand_protocol::news::Piece>(&row).unwrap().news.news);
                    store.insert(key.clone(), json!({ "what": "a later core knows" }).to_string());
                    self.happened[n].was_unread = true;
                    self.unread = Some((n, (key, row)));
                }
                self.team.desk.there.0.borrow_mut().store = store;
                self.team.restarts();
                if let Some((n, _)) = read_again.filter(|(_, key)| !self.team.desk.there.0.borrow().store.contains_key(key)) {
                    // (others went before it: so it comes with a new one)
                    self.happened[n].seq = None;
                }
                self.team.desk.comes_back(&mut self.command_line);
                // (nobody has asked the next core for anything)
                (self.waits, self.reports) = Default::default();
                self.came.retain(|(by, _)| *by != By::Above);
                self.printed = self.printed.filter(|(by, _)| *by != By::Above);
                (self.goes, self.rests) = (None, false);
                self.says_how_it_is();
            }
            Step::AnotherProgram => {
                self.takes_in();
                self.team.ends(self.key, None);
                (self.key, self.turn) = (self.key + 1, false);
                (self.came, self.printed, self.goes) = Default::default();
                self.rests = false;
                self.takes_in();
                assert!(self.waits.is_empty(), "nobody is there any more who waits");
                self.is_too_late();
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
        let untold = self.team.desk.model()[Probe].live("untold").is_some();
        if untold {
            assert!(!self.rests, "it is asked again at once, though it couldn't be shown");
            let mut news = vec![];
            self.team.desk.does(|cx| {
                cx.model[Probe].forget("untold");
                news = takes(cx, agent(1));
            });
            self.has(By::Above, news);
        }
    }
    fn hears(&mut self, by: By, message: CoreMessage) {
        let (id, answer) = match message {
            CoreMessage::News(NewsMessage { news }) => {
                let is_word = |it: &Told| self.happened[number(&it.news)].is_word;
                let was_given = |it: &Told| self.happened[number(&it.news)].seq.is_some();
                let is_for_a_turn = self.steers && news.iter().all(|it| is_word(it) || was_given(it)) && news.iter().any(|it| is_word(it) || it.seq < news[news.len() - 1].seq);
                assert!((!self.turn || is_for_a_turn) && self.waits.is_empty(), "it is sent {news:?} into a turn, or beside a `wait`");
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
            assert!(self.happened[n].seq.is_none_or(|its| its == seq), "one event has two numbers: {:?}", self.numbers);
            assert!(self.happened[n].seq.is_some() || seq > self.known, "{n} comes for the first time as {seq}, and all up to {} counts as shown", self.known);
            self.happened[n].seq = Some(seq);
            assert!(!self.happened[n].was_taken_back, "{n} was taken back, and comes");
            assert!(!self.happened[n].is_known, "{n} comes again, though it is known to have been shown");
        }
        if let (Some(first), Some(last)) = (news.first(), news.last()) {
            self.goes = Some((by, first.seq.get(), last.seq.get()));
            self.rests = false;
            self.came.push((by, news));
        }
    }
    /// This one shows nothing any more of what it has.
    fn fails(&mut self, whose: By) {
        self.came.retain(|(by, _)| *by != whose);
        self.printed = self.printed.filter(|(by, _)| *by != whose);
        if self.goes.take_if(|(by, ..)| *by == whose).is_some() {
            self.rests = true;
        }
    }
    /// Somebody says that all was shown up to this one.
    fn is_known(&mut self, says: By, upto: u64) {
        self.known = self.known.max(upto);
        let unread = self.unread.as_ref().map(|(n, _)| *n);
        let is_new = |(n, it): &(usize, &Event)| it.seq.is_some_and(|seq| seq <= upto) && !it.is_known && Some(*n) != unread;
        let of: Vec<_> = self.happened.iter().enumerate().filter(is_new).map(|(n, _)| n).collect();
        if !of.is_empty() {
            self.rests = false;
        }
        self.goes = self.goes.filter(|(by, first, last)| *last > upto && (*by != says || *first > upto));
        of.into_iter().for_each(|n| self.happened[n].is_known = true);
    }

    // ---- the judge
    /// All that the next steps can depend on.
    fn state(&self) -> String {
        let held: Vec<_> = self.held().collect();
        let of = |seqs: &mut dyn Iterator<Item = u64>| seqs.map(|seq| held.iter().position(|n| *n == self.numbers[&seq])).collect::<Vec<_>>();
        let came: Vec<_> = self.came.iter().map(|(by, news)| (*by, of(&mut news.iter().map(|it| it.seq.get())))).collect();
        let printed = self.printed.map(|(by, seq)| (by, of(&mut [seq].into_iter())));
        let last_is_held = self.happened.iter().rposition(|it| !it.was_taken_back).map(|n| held.contains(&n));
        let unread = self.unread.as_ref().map(|(n, (_, row))| (self.happened[*n].is_known, row.contains("given"), held.first().is_some_and(|first| first < n)));
        format!("{} {} {:?} {came:?} {printed:?} {last_is_held:?} {unread:?} {}", self.waits.len(), self.reports.len(), (self.is_ahead, self.has_due), stands(&self.team, 1))
    }
    /// What happened and isn't known to have been shown, as far as this core can read it.
    fn held(&self) -> impl Iterator<Item = usize> {
        let unread = self.unread.as_ref().map(|(n, _)| *n);
        let is_held = move |(n, it): &(usize, &Event)| !it.was_taken_back && !it.is_known && Some(*n) != unread;
        self.happened.iter().enumerate().filter(is_held).map(|(n, _)| n)
    }
    fn is_right(&mut self) {
        self.team.waits(0);
        self.takes_in();
        let is_to_begin_one = self.held().any(|n| !self.happened[n].quiet);
        let has_a_word = self.held().any(|n| self.happened[n].is_word);
        assert!(self.waits.len() <= 1, "another `wait` takes the place of the one before");
        assert!(self.waits.is_empty() || !is_to_begin_one && !has_a_word, "it waits, and there is something for it");
        let is_under_way = !self.came.is_empty() || self.printed.is_some();
        assert!(!(self.turn && self.steers && self.waits.is_empty() && has_a_word) || is_under_way, "a word of its starter's isn't in its turn");
        for n in self.held() {
            let held_up = held_up(self.team.desk.model(), agent(1), |news| number(news) == n);
            assert_eq!(held_up.is_some(), self.happened[n].seq.is_none(), "{n} waits, or doesn't: {held_up:?}");
        }
        let is_free = self.waits.is_empty() && !self.turn;
        // (whoever has a batch over this link can have been stopped before it was shown: they stay, and say nothing)
        let is_held_back = self.held().any(|n| !self.happened[n].quiet && self.happened[n].seq.is_none());
        assert!(self.hooks || !is_free || !is_held_back || matches!(self.goes, Some((By::CommandLine, ..))), "what nobody confirms holds back what came later");
        assert!(!is_free || !is_to_begin_one || !self.came.is_empty() || self.printed.is_some() || self.hooks && (self.is_silent() || self.rests), "nothing takes it there");
    }
    /// Whoever says something now is told so, and its starter knows which of its words nobody said were shown.
    fn is_too_late(&mut self) {
        let mut said = None;
        self.team.desk.does(|cx| said = Some(says(cx, agent(1), a_word(999), Voice::Wakes)));
        assert!(said.unwrap().is_err_and(|why| why.code() == ErrorCode::Gone && why.message().contains("agent.resume")));
        let Some(NewsItem::Agent(it)) = self.team.is_shown_all(2).pop() else { panic!("its starter isn't told how it ended") };
        let named: BTreeSet<_> = it.unheard.iter().flat_map(|line| line.as_str().split([' ', ',', ':'])).filter(|word| word.starts_with("mail_")).map(str::to_string).collect();
        let wanted = self.held().filter(|n| self.happened[*n].is_word).map(|n| MailId::here(n as u64 + 1).to_string()).collect();
        assert_eq!(named, wanted, "{:?}", it.unheard);
        assert!(it.unheard.is_none_or(|line| line.as_str().contains("agent.resume")));
    }
    /// After a restart, until its first hook, nobody knows whether a turn runs.
    fn is_silent(&self) -> bool {
        !matches!(does(self.team.desk.model(), agent(1)).unwrap().0, ActivityState::Idle(_))
    }
    /// Whatever is still to come comes, and is printed.
    fn comes_to_rest(mut self) {
        (self.is_ahead, self.has_due) = (false, false);
        self.is_right();
        if self.unread.is_some() {
            self.does(Step::Killed);
        }
        self.does(Step::ItRests);
        self.does(Step::TurnEnds);
        for _ in 0..3 {
            self.does(Step::Happens);
            while self.does(Step::Confirms) || self.does(Step::Prints) {}
        }
        assert_eq!(self.held().next(), None, "it was never told {:?}", self.held().collect::<Vec<_>>());
        let printed: Vec<_> = self.all_printed.iter().map(|seq| self.numbers[seq]).collect();
        let once: Vec<_> = printed.iter().filter(|n| !self.happened[**n].was_unread).collect();
        assert_eq!(once.iter().collect::<BTreeSet<_>>().len(), once.len(), "something was printed twice, as if it were two");
        let wanted = self.happened.iter().enumerate().filter(|(_, it)| !it.was_taken_back).map(|(n, _)| n);
        assert_eq!(printed.iter().copied().collect::<BTreeSet<_>>(), wanted.collect());
    }
}
/// So much can wait to be told at a time here, and so many batches can lie there and not be printed.
const HELD_MAX: usize = 2;
const CAME_MAX: usize = 2;
/// So long is an order at most, of all that there are: every day, and for long. (With 5 it is 875 states over a link and 1195 with hooks. The
/// long ones are drawn.)
const MOST: usize = 2;
const MOST_FOR_LONG: usize = 4;
/// Its first program.
const KEY: u64 = 10;
fn abilities(steers: bool) -> Vec<IntegrationAbility> {
    [IntegrationAbility::Notices, IntegrationAbility::Steer].into_iter().take(1 + usize::from(steers)).collect()
}
/// What a word of its starter's meets: with all steps at once the search would take several times as long.
const ABOUT_WORDS: [Step; 11] = {
    use Step::*;
    [Happens, IsToldAWord, IsToldAWordQuietly, Waits, TurnBegins, TurnEnds, Prints, Confirms, Reconnects, Killed, AnotherProgram]
};
fn in_every_order(hooks: bool, among: &[Step], most: usize) -> (usize, usize) {
    let goes = |steps: &[Step]| {
        let mut reader = Reader::new(hooks, !hooks);
        let could = steps.iter().all(|step| reader.does(*step) && reader.held().count() <= HELD_MAX && reader.came.len() <= CAME_MAX);
        could.then(|| (reader.state(), reader))
    };
    every_way(among, most, goes, Reader::comes_to_rest)
}
#[test]
fn each_thing_reaches_an_agent_with_a_link_once_in_every_order() {
    let (states, tried) = in_every_order(false, &without_words(), MOST);
    assert!(states >= 30 && tried > 40, "{states} {tried}");
}
#[test]
fn each_thing_reaches_an_agent_with_hooks_once_in_every_order() {
    let (states, tried) = in_every_order(true, &without_words(), MOST);
    assert!(states >= 30 && tried > 40, "{states} {tried}");
}
fn without_words() -> Vec<Step> {
    STEPS.into_iter().filter(|it| !matches!(it, Step::IsToldAWord | Step::IsToldAWordQuietly)).collect()
}
#[test]
fn a_word_of_its_starters_reaches_it_once_in_every_order() {
    for hooks in [false, true] {
        let (states, tried) = in_every_order(hooks, &ABOUT_WORDS, MOST);
        assert!(states >= 30 && tried > 40, "{states} {tried}");
    }
}
/// Some minutes.
#[test]
#[ignore = "the same for long: orders of four steps, and not of two"]
fn each_thing_reaches_an_agent_once_in_every_longer_order() {
    for (hooks, among) in [(false, without_words()), (true, without_words()), (false, ABOUT_WORDS.to_vec()), (true, ABOUT_WORDS.to_vec())] {
        let (states, tried) = in_every_order(hooks, &among, MOST_FOR_LONG);
        assert!(states > 100 && tried > 700, "{states} {tried}");
    }
}
proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 4, max_shrink_iters: 4_000, ..ProptestConfig::default() })]
    #[test]
    fn each_thing_reaches_an_agent_once_in_long_orders((hooks, steers) in prop_oneof![Just((true, false)), Just((false, false)), Just((false, true))], steps in vec(proptest::sample::select(STEPS.to_vec()), 5..60)) {
        let mut reader = Reader::new(hooks, steers);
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

/// The same as `an_event` and `a_word`, so long that no two go at once.
fn long(mut item: NewsItem) -> NewsItem {
    let text = Text::new("x".repeat(5_000)).unwrap();
    match &mut item {
        NewsItem::Task(it) => it.task.last_output = Some(text),
        NewsItem::Mail(it) => it.text = text,
        _ => panic!("{item:?}"),
    }
    item
}
#[test]
fn what_fills_a_batch_and_begins_nothing_holds_back_nothing() {
    // Something quiet, before something that begins a turn.
    let mut team = Team::new();
    team.starts(1, new(1));
    team.has_an_integration(1);
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| {
        tell(cx, agent(1), long(an_event(0)), Voice::Quiet);
        tell(cx, agent(1), long(an_event(1)), Voice::Wakes);
    });
    team.reports(1, &[turn_ends("finished")]);
    assert_eq!(notices(&mut team), [1, 2]);

    // Something that was given before, and is no word, before one that goes into the turn.
    let mut team = Team::new();
    team.starts(2, new(2));
    team.is_made(1, 1, Level::Free, child_of(2, 1, false));
    team.begins(1, KEY);
    team.has_an_integration_that(1, abilities(true));
    team.reports(1, &[now(false, &[])]);
    team.desk.does(|cx| tell(cx, agent(1), long(an_event(0)), Voice::Wakes));
    assert_eq!(notices(&mut team), [1]);
    let link = team.links[&1].clone();
    team.desk.leaves(&link);
    team.desk.comes_back(team.links.get_mut(&1).unwrap());
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| says(cx, agent(1), long(a_word(1)), Voice::Wakes).unwrap());
    assert_eq!(notices(&mut team), [1, 2]);
}
/// The user stops the turn before anything was shown in it, so nobody confirms the batch. What that had no room for goes all the same, and
/// nothing else has to happen first.
#[test]
fn what_a_batch_had_no_room_for_goes_once_its_turn_was_stopped() {
    for is_one_report in [false, true] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.has_an_integration(1);
        team.reports(1, &[now(false, &[])]);
        team.desk.does(|cx| (0..2).for_each(|n| tell(cx, agent(1), long(an_event(n)), Voice::Wakes)));
        assert_eq!(notices(&mut team), [1]);
        let stopped = [turn_begins(), turn_ends("interrupted")];
        stopped.chunks(if is_one_report { 2 } else { 1 }).for_each(|facts| drop(team.reports(1, facts)));
        assert_eq!(notices(&mut team), [2], "{is_one_report}");
        team.reports(1, &[turn_begins(), turn_ends("interrupted")]);
        assert_eq!(notices(&mut team), [0; 0], "the same again begins nothing");
    }
}
/// Its row is a newer Deckhand's, so nothing can be kept for it.
#[test]
fn a_word_that_cant_be_kept_is_refused() {
    let mut team = Team::new();
    team.starts(2, new(2));
    team.starts(1, child_of(2, 1, true));
    team.desk.does(|cx| tell(cx, agent(1), an_event(0), Voice::Wakes));
    for table in ["agent_told", "agents"] {
        let row = team.desk.there.0.borrow_mut().store.insert((table.into(), "\"agt_1\"".into()), json!({ "last": "unknown" }).to_string());
        team.restarts();
        let mut said = Ok(());
        team.desk.does(|cx| said = says(cx, agent(1), a_word(1), Voice::Wakes));
        assert!(said.as_ref().is_err_and(|why| why.code() == ErrorCode::CoreOutdated), "{table}: {said:?}");
        team.desk.there.0.borrow_mut().store.insert((table.into(), "\"agt_1\"".into()), row.unwrap());
    }
}
#[test]
fn many_words_that_came_too_late_still_say_how_to_go_on() {
    let mut team = Team::new();
    team.starts(2, new(2));
    team.starts(1, child_of(2, 1, true));
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| (0..80).for_each(|n| says(cx, agent(1), a_word(n), Voice::Wakes).unwrap()));
    team.ends(1, Some(Exit::Code(0)));
    let Some(NewsItem::Agent(end)) = team.is_shown_all(2).pop() else { panic!("its starter wasn't told") };
    let unheard = end.unheard.unwrap();
    let (first, names) = unheard.as_str().split_once(": ").unwrap();
    assert!(first.contains("80") && first.contains("agent.resume") && names.starts_with("mail_1, "), "{unheard}");
}
/// Wherever a child stands: a word goes into its turn (`Ok(None)`), or waits, and whoever said it is told for what, or is refused.
#[test]
fn a_word_to_a_child_goes_in_or_waits_or_is_refused() {
    let until_it_says = "It waits until that agent says how it is.";
    type Case = (&'static str, fn(&mut Team), Result<Option<&'static str>, ErrorCode>);
    let cases: [Case; 7] = [
        ("its first prompt is on its way, and it hasn't said anything", |team| team.desk.does(|cx| prompted(cx, agent(1))), Ok(Some(until_it_says))),
        (
            "its first prompt is on its way",
            |team| {
                team.reports(1, &[now(false, &[])]);
                team.desk.does(|cx| prompted(cx, agent(1)));
            },
            Ok(Some("It waits for that agent's next turn.")),
        ),
        ("it works", |team| drop(team.reports(1, &[now(true, &[])])), Ok(None)),
        ("it waits for the user", |team| drop(team.reports(1, &[now(true, &[]), dialog(true)])), Ok(None)),
        ("it has given its result, and its program still runs", |team| drop(team.reports(1, &[now(true, &[]), gives("done")])), Err(ErrorCode::Gone)),
        (
            "it is parked",
            |team| drop(team.reports(1, &[now(true, &[]), json!({ "fact": "quota_exhausted" }), turn_ends("failed")])),
            Ok(Some("It waits until there is room in that agent's account again.")),
        ),
        (
            "another core has begun",
            |team| {
                team.reports(1, &[now(true, &[])]);
                team.restarts();
            },
            Ok(Some(until_it_says)),
        ),
    ];
    for (stands, comes_there, wanted) in cases {
        let mut team = Team::new();
        team.starts(2, new(2));
        team.is_made(1, 1, Level::Free, child_of(2, 1, true));
        team.begins(1, KEY);
        team.has_an_integration_that(1, abilities(true));
        comes_there(&mut team);
        let mut said = Ok(());
        team.desk.does(|cx| said = says(cx, agent(1), a_word(0), Voice::Wakes));
        for _ in 0..2 {
            let waits = said.as_ref().map(|()| held_up(team.desk.model(), agent(1), |news| number(news) == 0)).map_err(Refusal::code);
            assert_eq!(waits, wanted, "{stands}, {}", team.state(1));
            team.waits(0);
        }
        assert_eq!(notices(&mut team).len(), usize::from(wanted == Ok(None)), "{stands}");
        if let Ok(Some(_)) = wanted {
            // (once it is at work, it is told)
            team.reports(1, &[now(true, &[])]);
            assert_eq!(notices(&mut team), [1], "{stands}");
        }
    }
}

/// Into a turn that runs goes a word of whoever started it, and a question of one that it started. What anybody else says waits for the next.
#[test]
fn only_its_starter_and_those_it_started_speak_into_its_turn() {
    for (from, expects_reply, goes_in) in [(2, false, true), (2, true, true), (3, true, true), (3, false, false), (4, true, false), (4, false, false)] {
        let mut team = Team::new();
        team.starts(2, new(2));
        team.starts(4, new(4));
        team.is_made(1, 1, Level::Free, child_of(2, 1, false));
        team.begins(1, KEY);
        team.is_made(3, 1, Level::Free, child_of(1, 3, true));
        team.has_an_integration_that(1, abilities(true));
        team.reports(1, &[now(true, &[])]);
        let NewsItem::Mail(mut mail) = a_word(0) else { unreachable!() };
        (mail.from.agent, mail.expects_reply) = (agent(from), expects_reply);
        team.desk.does(|cx| tell(cx, agent(1), NewsItem::Mail(mail), Voice::Wakes));
        assert_eq!(notices(&mut team).len(), usize::from(goes_in), "from {from}, {expects_reply}");
        team.reports(1, &[turn_ends("finished")]);
        assert_eq!(notices(&mut team).len(), usize::from(!goes_in), "from {from}, {expects_reply}, once the turn is over");
    }
}

// T2
#[test]
fn a_core_that_cannot_read_one_piece_never_confirms_it() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| {
        tell(cx, agent(1), an_event(0), Voice::Wakes);
        tell(cx, agent(1), an_event(1), Voice::Wakes);
    });
    let key = ("agent_news".to_string(), "[\"agt_1\",1]".to_string());
    let first = team.desk.there.0.borrow_mut().store.insert(key.clone(), "{\"new\":true}".into()).unwrap();
    team.restarts();
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen: None });
    let given = answer::<Wait>(&mut team.desk, &mut own).unwrap().news;
    assert_eq!(given.iter().map(|it| number(&it.news)).collect::<Vec<_>>(), [1], "what can't be read holds up nothing");
    team.desk.says(&own, &ClientMessage::NewsSeen(NewsSeen { seq: given[0].seq }));
    // A core that understands the original row returns.
    team.desk.there.0.borrow_mut().store.insert(key, first);
    team.restarts();
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen: None });
    let reply = team.desk.reply::<Wait>(&mut own);
    assert!(reply.news.iter().any(|it| number(&it.news) == 0), "{reply:?}");
}

// T5
#[test]
fn a_new_reporting_link_takes_the_unconfirmed_notice() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.has_an_integration(1);
    team.reports(1, &[now(false, &[])]);
    team.desk.does(|cx| tell(cx, agent(1), an_event(0), Voice::Wakes));
    assert_eq!(notices(&mut team), [1]);
    let old = team.links[&1].clone();
    team.has_an_integration(1);
    team.reports(1, &[now(false, &[])]);
    assert_eq!(notices(&mut team), [1]);
    team.desk.leaves(&old);
    assert!(notices(&mut team).is_empty());
}

// T6
#[test]
fn a_late_stop_hook_does_not_cancel_the_new_turns_wait() {
    let mut team = Team::new();
    team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
    team.waits(1_000);
    team.hook(1, 900, &[turn_begins(), begins("build")]);
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen: None });
    assert_eq!(team.desk.answer(&mut own), Heard::Pending);
    team.hook(1, 500, &[turn_ends("finished")]);
    assert_eq!(team.state(1), "working");
    assert!(team.desk.hears(&mut own).is_empty());
    team.reports(1, &[ends("build")]);
    team.waits(0);
    let replies = team.desk.hears(&mut own);
    let [CoreMessage::Finished(Finished { answer, .. })] = &replies[..] else {
        panic!("{replies:?}");
    };
    assert_eq!(answer.clone().read::<Wait>().unwrap().news.len(), 1);
}

#[test]
fn whoever_speaks_with_a_harness_hears_again_after_failure_and_after_a_prefix() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["a", "b"])]);
    let end = |name| {
        json!({
            "fact": "task_ended", "task": name, "result": "x".repeat(5_000)
        })
    };
    team.reports(1, &[turn_ends("finished"), end("a"), end("b")]);
    for (number, succeeds) in [(1, false), (1, true), (2, true)] {
        // (what failed isn't tried again at once)
        if (number, succeeds) == (1, true) {
            team.waits(4_900);
            assert_eq!(team.desk.model()[Probe].live("untold"), None);
            team.waits(100);
        }
        team.waits(0);
        assert_eq!(team.desk.model()[Probe].live("untold"), Some("agt_1"));
        team.desk.does(|cx| {
            cx.model[Probe].forget("untold");
            let batch = takes(cx, agent(1));
            assert_eq!(batch.len(), 1);
            assert_eq!(batch[0].seq.get(), number);
            if succeeds {
                was_shown(cx, agent(1), batch[0].seq).unwrap();
            } else {
                wasnt_shown(cx, agent(1));
            }
        });
    }
    team.waits(0);
    assert_eq!(team.desk.model()[Probe].live("untold"), None);
    // (nor does anything go into the middle of a turn, whoever asks for it)
    team.reports(1, &[turn_begins()]);
    team.desk.does(|cx| {
        tell(cx, agent(1), an_event(0), Voice::Wakes);
        assert_eq!(takes(cx, agent(1)), []);
    });
    team.reports(1, &[turn_ends("finished")]);
    team.desk.does(|cx| assert_eq!(takes(cx, agent(1)).len(), 1));
}

fn task_ended(name: &str, result: &str) -> Value {
    json!({ "fact": "task_ended", "task": name, "exit": { "code": 0 }, "result": result })
}
impl Team {
    /// All that there is, one `wait` after the other: each says that it was shown what the one before gave.
    pub(super) fn waits_for_all(&mut self, n: u64) -> Vec<Told> {
        let (mut own, mut seen, mut all) = (self.a_program(n), None, vec![]);
        loop {
            self.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen });
            let reply = answer::<Wait>(&mut self.desk, &mut own).unwrap();
            self.desk.has(&own);
            let bytes = serde_json::to_vec(&reply).unwrap().len();
            assert!(bytes <= news::room(), "{bytes} bytes at once");
            let Some(last) = reply.news.last() else { return all };
            seen = Some(last.seq);
            all.extend(reply.news);
        }
    }
}
/// Whoever is never there can't have everything wait for them.
#[test]
pub(super) fn of_more_news_than_that_the_oldest_go_and_that_is_said() {
    use crate::limits::NEWS_WAITING_MAX as MAX;
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &["a", "b"])]);
    team.reports(1, &[task_ended("a", "It is a.")]);
    team.desk.does(|cx| (0..MAX + 4).for_each(|n| tell(cx, agent(1), an_event(n), Voice::Wakes)));
    team.reports(1, &[task_ended("b", "It is b.")]);
    let stored = |team: &Team, name: &str| team.desk.there.0.borrow().store.keys().filter(|(table, _)| table == name).count();
    // (what the first of them gave went with it)
    assert_eq!((stored(&team, "agent_news"), stored(&team, "agent_task_results")), (MAX, 1));
    team.restarts();
    team.reports(1, &[now(false, &[])]);
    let all = team.waits_for_all(1);
    let NewsItem::LeftOut(it) = &all[0].news else { panic!("{:?}", all[0]) };
    assert_eq!((all.len(), all[0].seq.get(), it.count.get()), (MAX, 1, 7));
    assert_eq!(number(&all[1].news), 6, "the oldest went first");
}
/// Of what is too long for a piece `agent.status` has the rest: before a restart and after it, however many have ended since, until ten others were
/// shown.
#[test]
pub(super) fn what_a_piece_promises_is_there() {
    use crate::limits::TASK_RESULT_BYTES_MAX as MAX;
    let mut team = Team::new();
    team.starts(1, new(1));
    let names: Vec<_> = (0..24).map(|n| format!("t{n}")).collect();
    let gave = |n: usize| format!("{n} begins {} {n} ends", "\"雪\"\n".repeat(if n == 1 { MAX / 9 } else { 1_000 }));
    team.reports(1, &[now(true, &names.iter().map(String::as_str).collect::<Vec<_>>())]);
    let ended: Vec<_> = names.iter().enumerate().map(|(n, name)| task_ended(name, &gave(n))).collect();
    team.reports(1, &ended);
    // (until then something that comes late could still name them)
    team.waits(3_600_000);
    team.reports(1, &[now(true, &[])]);
    for restarts in [false, true] {
        if restarts {
            team.restarts();
            team.reports(1, &[now(true, &[])]);
        }
        let (mut own, mut seen) = (team.a_program(1), None);
        for n in if restarts { 12..24 } else { 0..12 } {
            team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen });
            let reply = answer::<Wait>(&mut team.desk, &mut own).unwrap();
            let [Told { seq, news: NewsItem::Task(it), .. }] = &reply.news[..] else { panic!("{reply:?}") };
            seen = Some(*seq);
            let piece = it.task.last_output.as_ref().unwrap().as_str();
            assert!(piece.starts_with(&format!("{n} begins")) && piece.contains("agent.status"), "{piece}");
            let row = team.looks_at(1, "agt_1").unwrap().tasks.unwrap().into_iter().find(|row| row.task == it.task.task);
            let whole = row.unwrap_or_else(|| panic!("{n} is gone, and was promised")).last_output.unwrap();
            if n == 1 {
                let bytes = serde_json::to_vec(&whole).unwrap().len();
                assert!((MAX / 2..=MAX).contains(&bytes) && whole.as_str().starts_with("1 begins") && whole.as_str().ends_with("1 ends"), "{bytes}");
                assert!(whole.as_str().contains("are left out here"));
            } else {
                assert_eq!(whole.as_str(), gave(n));
            }
        }
        team.desk.says(&own, &ClientMessage::NewsSeen(NewsSeen { seq: seen.unwrap() }));
    }
    let stored = team.desk.there.0.borrow().store.keys().filter(|(table, _)| table == "agent_task_results").count();
    assert_eq!(stored, deckhand_protocol::news::LAST_MAX, "nothing of the others is left");
}
/// `cargo nextest run --release --run-ignored only --no-capture -p deckhand-activity what_a_lot_of_news_costs`: 32 agents with as much as can
/// wait for one. Beside each the same with none, which is the engine's and this test's own world.
#[test]
#[ignore = "measures: says something only for an optimized build on a quiet machine"]
fn what_a_lot_of_news_costs() {
    use std::time::Instant;
    for each in [0, crate::limits::NEWS_WAITING_MAX] {
        let mut team = Team::new();
        for n in 1..=32 {
            team.starts(n, new(n));
            team.desk.does(|cx| (0..each).for_each(|i| tell(cx, agent(n), an_event(i), Voice::Wakes)));
        }
        let mut half_of = |does: &mut dyn FnMut(&mut Team, usize), times: usize| {
            let mut all: Vec<_> = (0..times).map(|i| (Instant::now(), does(&mut team, i)).0.elapsed()).collect();
            all.sort_unstable();
            all[times / 2]
        };
        let start = half_of(&mut |team, _| team.desk.restart(Ends::Killed), 9);
        let nothing = half_of(&mut |team, _| team.desk.does(|_| {}), 200);
        let mut only = vec![];
        let one = half_of(
            &mut |team, i| {
                team.desk.does(|cx| {
                    let began = Instant::now();
                    tell(cx, agent(1), an_event(i), Voice::Wakes);
                    only.push(began.elapsed());
                })
            },
            200,
        );
        only.sort_unstable();
        println!("{each} for each: a start {start:?}, a turn with nothing {nothing:?}, one with one more piece {one:?}, `tell` alone {:?}", only[100]);
    }
}

#[test]
fn returning_to_an_unreadable_piece_when_the_queue_is_full_does_not_break_the_bound() {
    use crate::limits::NEWS_WAITING_MAX as MAX;
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| tell(cx, agent(1), an_event(0), Voice::Wakes));
    let key = ("agent_news".to_string(), "[\"agt_1\",1]".to_string());
    let first = team.desk.there.0.borrow_mut().store.insert(key.clone(), "{\"new\":true}".into()).unwrap();
    team.restarts();
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| (1..=MAX).for_each(|n| tell(cx, agent(1), an_event(n), Voice::Wakes)));
    // The core that understands row 1 returns with 500 newer pieces already waiting.
    team.desk.there.0.borrow_mut().store.insert(key, first);
    team.restarts();
    let all = team.waits_for_all(1);
    assert_eq!(all.len(), MAX);
    assert!(matches!(all[0].news, NewsItem::LeftOut(_)), "{:?}", all[0]);
}
/// Orders that were drawn once, and went wrong.
#[test]
fn what_went_wrong_in_long_orders_doesnt_any_more() {
    use Step::*;
    let orders: [&[Step]; 5] = [
        // Somebody says of a part of what they have that it was shown, and another one had said so.
        &[Happens, Prints, Happens, Happens, Killed, Waits, Confirms, Prints, PrintsTheFirst, TurnBegins],
        // What a core in between couldn't read counted as shown with what that one gave.
        &[Happens, Happens, Happens, KilledAndCantRead, AnotherProgram, Killed, Prints, Confirms, Reconnects],
        &[Happens, KilledAndCantRead, Happens, Reconnects, Prints, Happens, Killed, Confirms, Reconnects],
        // It got another number then, and whoever took it back was told that nobody had been given it.
        &[Happens, Happens, KilledAndCantRead, TurnBegins, Killed, KilledAndCantRead, IsTakenBack],
        &[IsToldAWord, TurnBegins, KilledAndCantRead, Happens, Happens],
    ];
    for steps in orders {
        let mut reader = Reader::new(false, false);
        steps.iter().for_each(|step| _ = reader.does(*step));
        reader.comes_to_rest();
    }
}
/// A core that can't read some says so for the next one, also if that can't either. Whoever can gives them another number, and then it is over.
#[test]
fn what_a_core_cant_read_is_written_down_until_one_can() {
    let mut reader = Reader::new(false, false);
    let missed = |reader: &Reader| {
        let store = &reader.team.desk.there.0.borrow().store;
        let row: Value = serde_json::from_str(&store[&("agent_told".to_string(), "\"agt_1\"".to_string())]).unwrap();
        row.get("missed").cloned()
    };
    for (step, says) in [(Step::Happens, None), (Step::KilledAndCantRead, Some(json!([1]))), (Step::Happens, Some(json!([1]))), (Step::KilledAndCantRead, Some(json!([1]))), (Step::Killed, None)] {
        assert!(reader.does(step));
        assert_eq!(missed(&reader), says, "{step:?}");
    }
    reader.comes_to_rest();

    // However many there are, and others were shown since.
    use crate::limits::NEWS_WAITING_MAX as MAX;
    let mut team = Team::new();
    team.starts(1, new(1));
    team.desk.does(|cx| tell(cx, agent(1), an_event(0), Voice::Wakes));
    let puts = |team: &Team, row: fn(usize) -> Value| {
        let store = &mut team.desk.there.0.borrow_mut().store;
        (1..=MAX + 5).for_each(|n| _ = store.insert(("agent_news".into(), format!("[\"agt_1\",{n}]")), row(n).to_string()));
    };
    puts(&team, |_| json!({ "new": true }));
    team.desk.there.0.borrow_mut().store.insert(("agent_told".into(), "\"agt_1\"".into()), json!({ "last": MAX + 5 }).to_string());
    team.restarts();
    team.reports(1, &[now(true, &[])]);
    team.desk.does(|cx| tell(cx, agent(1), an_event(1), Voice::Wakes));
    assert_eq!(team.waits_for_all(1).len(), 1);
    puts(&team, |n| json!({ "news": { "seq": n, "at": 1, "news": { "kind": "time" } }, "is": "given" }));
    team.restarts();
    let all = team.waits_for_all(1);
    assert!(all.len() == MAX && all[0].seq.get() > MAX as u64 + 6, "{:?}", all[0]);
}
