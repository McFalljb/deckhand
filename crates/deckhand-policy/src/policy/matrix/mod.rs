//! Who may do what, as it comes out of the core. A message goes in over a link, and what comes back is a refusal, a question to
//! the user or an answer. **Nothing here asks what decides** (`authority::decide`) for what is right:
//!
//! | Part | What goes in | What is right comes from |
//! |---|---|---|
//! | `since_v1` | every command, from everybody | v1's own list, and the differences that are named with their reasons |
//! | `rules` | each kind of command, from agents with every setting | rows written by hand from the plan, §3.13 |
//! | `compound` | what is two things in one | what v1 asked for the two |
//! | `chains` | agents that agents started, while everything around them changes | what the one above can do itself, at that moment |
//! | `formal` | the files that the proofs read | what the core says to the same |
//!
//! Most domains are half built. So what a command is about is said by the test, and a stand-in notes whether it was done.
//! Everything before and after that is the core's own: the link, the token, the policy, the gate, the question and its answer.

mod chains;
mod compound;
mod formal;
mod rules;
mod since_v1;
#[path = "../../../../deckhand-protocol/tests/it/v1/mod.rs"]
#[allow(dead_code, reason = "the protocol's tests read the rest")]
pub mod v1;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use deckhand_protocol::{
    agent::Confinement,
    authority::{AcceptToken, Target},
    caller::{AgentRole, Caller},
    command::{
        Command, CommandName,
        desk::{ConfirmAccept, ConfirmCancel, Done, PolicySet},
    },
    error::Refusal,
    hello::{Client, PluginHello, ProgramHello},
    id::{AgentId, AskId, ProjectId, RequestId},
    json::Typed,
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    plugin::PluginCapability,
    policy::{Bounds, Policy, PolicyChange, Reach, RolePolicy},
    text::Sha256,
    view::{Asked, ViewName},
};

use super::{AtHome, Origin, StartedBy, begins, near};
use crate::{
    engine::{
        Cx, Outcome, Step, Warning,
        command::{AnyCommand, Told, stays_here, told},
        io::{Lasts, Peer, Storage as _},
        on,
        testing::{CAST, Cast, Desk, Ends, Heard, Someone, a_machine, always, commands, done, program, setup},
        tokens::{self, Gets, Token},
    },
    model::{Domains, rows::Change},
};

/// What the store has if the user gave every role this, everywhere or in a project.
fn chosen(place: Option<ProjectId>, to: &Bounds) -> Change {
    let mut policy = Policy::preset(to.level);
    for own in policy.roles.values_mut() {
        *own = RolePolicy { control: to.control, reach: to.reach, capabilities: to.capabilities.clone(), acts: to.acts.clone() };
    }
    row(place, &policy.choices())
}
fn row(place: Option<ProjectId>, choices: &[PolicyChange]) -> Change {
    Change { table: "policy", key: serde_json::json!(place).to_string(), row: Some(serde_json::json!(choices).to_string()) }
}
/// What the store has after the import of these settings of v1's.
pub fn imported(saved: &serde_json::Value) -> Change {
    row(None, &v1::rights::choices(saved))
}

// ---- the stand-in
/// What a command is about, and what became of it.
#[derive(Debug, Clone)]
struct Play {
    about: Target,
    /// What would be lost with it.
    lost: Option<&'static str>,
    /// Each that was done, as it was sent.
    ran: Vec<Command>,
    /// It proposed instead of running.
    proposed: bool,
    /// It ran because a grant of the user's answered.
    granted: bool,
    /// It has this one done, and is over when that is.
    part: Option<Command>,
}
impl From<Target> for Play {
    fn from(about: Target) -> Self {
        Self { about, lost: None, ran: vec![], proposed: false, granted: false, part: None }
    }
}
thread_local! {
    // (a handler has nothing but the core)
    static PLAYS: RefCell<BTreeMap<CommandName, Play>> = const { RefCell::new(BTreeMap::new()) };
}
/// What the test says of a command, for as long as it says something. Every other is the core's own.
static PLAYED: Cast = Cast { domains: &DOMAINS, ..CAST };
static DOMAINS: Domains = Domains { commands: handlers, ..*CAST.domains };
/// (What it does is read from the command that is done.)
struct Played;
fn handlers(command: &Command) -> Box<dyn AnyCommand + '_> {
    if PLAYS.with_borrow(|plays| plays.contains_key(&command.name())) { Box::new(Played) } else { (CAST.domains.commands)(command) }
}
fn play<T>(command: &Command, look: impl FnOnce(&mut Play) -> T) -> T {
    PLAYS.with_borrow_mut(|plays| look(plays.get_mut(&command.name()).expect("it is played")))
}
impl AnyCommand for Played {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(play(cx.asked(), |it| it.about))
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        play(cx.asked(), |it| it.lost).map(|lost| Warning::new(&lost, lost))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        cx.asked().name().about().into()
    }
    fn propose(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        play(cx.asked(), |it| it.proposed = true);
        Ok(Told::Reply(done()))
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        play(cx.asked(), |it| (it.ran.push(cx.asked().clone()), it.granted = cx.granted()));
        match play(cx.asked(), |it| it.part.clone()) {
            None => Ok(Told::Reply(done())),
            Some(part) => cx.wait(on::command(part), Whole).map(told),
        }
    }
}
/// The rest of one that has another done.
#[derive(Debug, Clone, PartialEq)]
struct Whole;
impl Step for Whole {
    type Came = Typed;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Typed, Refusal>) -> Outcome<Done> {
        came?;
        Ok(Done {}.into())
    }
}

// ---- those who ask
/// How a command comes in.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// It is sent.
    ByItself,
    /// Something else has it done for whoever sent that, like a proposal that the user approves.
    AsAPart,
}
/// How a command ends for whoever sent it.
#[derive(Debug, Clone, PartialEq)]
enum End {
    Refused(Refusal),
    Asked,
    Proposed,
    Done,
}
/// A core, and everybody who is connected to it.
struct Room {
    desk: Desk,
    all: Vec<Someone>,
    /// So that each of those who can say yes does now and then.
    turn: usize,
    /// Who sent the last command, and which request that is.
    asked: Option<(Who, RequestId)>,
}
/// Somebody in the room.
type Who = usize;
const WINDOW: Who = 0;
const BROWSER: Who = 1;
const MACHINE: Who = 2;
const USERS: [Who; 3] = [WINDOW, BROWSER, MACHINE];

fn agent(n: u64) -> AgentId {
    AgentId::here(n)
}
fn project(n: u64) -> ProjectId {
    ProjectId::here(n)
}
/// One from another machine.
fn visitor() -> AgentId {
    "agt_1@0707070707070707".parse().unwrap()
}

impl Room {
    /// Only the window is there. `store`: what a core before it left.
    fn new(store: &[Change]) -> Self {
        PLAYS.take();
        let mut desk = Desk::of(setup(), &PLAYED);
        if !store.is_empty() {
            desk.there.0.borrow_mut().store.clear();
            desk.there.commit(store, Lasts::PowerCut).unwrap();
            desk.restart(Ends::Killed);
        }
        let window = desk.window();
        let mut room = Self { desk, all: vec![], turn: 0, asked: None };
        room.lets_in(window);
        room
    }
    /// With all places where the user can be.
    fn with_users(store: &[Change]) -> Self {
        let mut room = Self::new(store);
        let (browser, machine) = (room.desk.browser(), room.desk.pairs(a_machine()).unwrap());
        assert_eq!([browser, machine].map(|it| room.lets_in(it)), [BROWSER, MACHINE]);
        room
    }
    /// These projects are so far from each other from now on, the lower number first. Every other two are as far as can be.
    fn near(&mut self, all: impl IntoIterator<Item = (u64, u64, Reach)>) {
        self.desk.does(|cx| near(cx, all.into_iter().map(|(one, other, at)| ((project(one), project(other)), at)).collect()));
    }
    fn lets_in(&mut self, mut it: Someone) -> Who {
        self.desk.watch(&mut it, &[ViewName::Confirmations]);
        self.all.push(it);
        self.all.len() - 1
    }
    fn comes(&mut self, caller: Caller, gets: Gets) -> Who {
        let it = self.tries(caller, gets).unwrap();
        self.lets_in(it)
    }
    /// Says hello with a token that is good.
    fn tries(&mut self, caller: Caller, gets: Gets) -> Result<Someone, Refusal> {
        let (peer, mut kind) = (Peer::Program { line: vec![program(200)], ours: None }, None);
        self.desk.does(|cx| {
            let package = if let Gets::Plugin { package, .. } = &gets { Some(*package) } else { None };
            let token = tokens::give(cx, Token { caller, gets, tab: None, session: None, good: always() });
            kind = Some(package.map_or_else(|| Client::Program(ProgramHello { token: token.clone() }), |package| Client::Plugin(PluginHello { token: token.clone(), package })));
        });
        self.desk.opens(peer, kind.expect("just made"))
    }
    /// Whoever has begun already comes in.
    fn agent(&mut self, n: u64, role: AgentRole) -> Who {
        self.comes(Caller::Agent { agent: agent(n), role }, Gets::Nothing)
    }
    fn plugin(&mut self) -> Who {
        self.comes(Caller::Plugin { plugin: "clock".parse().unwrap() }, Gets::Plugin { package: Sha256([7; 32]), may: PluginCapability::ALL.into() })
    }

    /// The user sets something.
    fn sets(&mut self, set: PolicySet) {
        PLAYS.take();
        self.desk.asks(&mut self.all[WINDOW], set);
        assert_eq!(self.desk.heard(&mut self.all[WINDOW]), [Heard::Done]);
    }
    /// What they hear at once.
    fn asks(&mut self, who: Who, command: &Command) -> Vec<CoreMessage> {
        let request = self.desk.asks(&mut self.all[who], command.clone());
        self.asked = Some((who, request));
        self.desk.hears(&mut self.all[who])
    }
    /// Somebody sends a command that is about this.
    fn sends(&mut self, who: Who, command: &Command, played: impl Into<Play>) -> End {
        let name = command.name();
        PLAYS.with_borrow_mut(|plays| {
            plays.clear();
            plays.insert(name, played.into());
        });
        let end = match &self.asks(who, command)[..] {
            [CoreMessage::Result(ResultMessage { result, .. })] => match result {
                Said::Final(Finally { answer: Final::Ok(_) }) => {
                    if play(command, |it| it.proposed) {
                        End::Proposed
                    } else {
                        End::Done
                    }
                }
                Said::Final(Finally { answer: Final::Refused(refused) }) => End::Refused(refused.refusal.clone()),
                Said::NeedsConfirmation(_) => End::Asked,
                other => panic!("{name}: {other:?}"),
            },
            other => panic!("{name}: {other:?}"),
        };
        self.has_run(command, &end);
        end
    }
    /// `whole`: what has it done, which its sender may in any case.
    fn sends_as(&mut self, how: How, who: Who, whole: &Command, command: &Command, about: impl Into<Play>) -> End {
        if how == How::ByItself {
            return self.sends(who, command, about);
        }
        let whole_play = Play { part: Some(command.clone()), ..Target::easiest(whole.name()).into() };
        PLAYS.set([(whole.name(), whole_play), (command.name(), about.into())].into());
        let end = match &self.asks(who, whole)[..] {
            [CoreMessage::Result(ResultMessage { result: Said::Pending(_), .. }), rest @ ..] => match rest {
                [] => End::Asked,
                [CoreMessage::Finished(Finished { answer: Final::Ok(_), .. })] => {
                    if play(command, |it| it.proposed) {
                        End::Proposed
                    } else {
                        End::Done
                    }
                }
                [CoreMessage::Finished(Finished { answer: Final::Refused(refused), .. })] => End::Refused(refused.refusal.clone()),
                other => panic!("{}: {other:?}", command.name()),
            },
            other => panic!("{}: {other:?}", command.name()),
        };
        self.has_run(whole, &End::Done);
        self.has_run(command, &end);
        end
    }
    /// It is done, and no other of its name is, or nothing is: as its sender was told.
    fn has_run(&self, command: &Command, end: &End) {
        let should: &[Command] = if *end == End::Done { std::slice::from_ref(command) } else { &[] };
        assert_eq!(play(command, |it| it.ran.clone()), should, "{}: {end:?} is said", command.name());
    }
    /// The question that is there, and which of its readers can say yes to it.
    fn question(&mut self) -> (AskId, BTreeMap<Who, AcceptToken>) {
        let (mut asks, mut tokens) = (vec![], BTreeMap::new());
        for who in 0..self.all.len() {
            assert_eq!(self.desk.hears(&mut self.all[who]), [], "nobody hears of it but by their view");
            let views = self.all[who].views.views();
            let rows = views.confirmations.as_ref().into_iter().flat_map(|all| &all.0);
            for (ask, row) in rows {
                let Asked::Confirm(it) = &row.asked else { panic!("{row:?}") };
                asks.push(*ask);
                tokens.extend(it.token.clone().map(|token| (who, token)));
            }
        }
        asks.dedup();
        let [ask] = asks[..] else { panic!("one question is there for each who sees any: {asks:?}") };
        (ask, tokens)
    }
    /// The question that this command has led to can be answered by these, and by nobody else. One of them says yes, and it is done.
    fn is_answered(&mut self, command: &Command, by: &[Who]) {
        let (ask, tokens) = self.question();
        assert_eq!(tokens.keys().copied().collect::<Vec<_>>(), by, "{}: who can say yes", command.name());
        let token = tokens.values().next().unwrap_or_else(|| panic!("{}: nobody can say yes", command.name())).clone();
        if let Some(other) = (0..self.all.len()).find(|it| !by.contains(it)) {
            assert_eq!(self.says_yes(other, ask, token.clone()), None, "{}: whoever isn't asked says yes with a token of another", command.name());
            self.has_run(command, &End::Asked);
        }
        let by = by[self.turn % by.len()];
        self.turn += 1;
        assert_eq!(self.says_yes(by, ask, token), Some(End::Done), "{}: after a yes", command.name());
        self.has_run(command, &End::Done);
    }
    /// The user doesn't want what the one question is about.
    fn says_no(&mut self) {
        let (ask, _) = self.question();
        self.desk.asks(&mut self.all[WINDOW], ConfirmCancel { ask });
        self.all.iter_mut().for_each(|it| drop(self.desk.hears(it)));
    }
    /// Somebody says yes with this. How the last command ends for its sender then: not at all, if it doesn't count. Whoever says
    /// yes hears whether it was accepted, whoever asked hears how it ended, and nobody else hears of either.
    fn says_yes(&mut self, by: Who, ask: AskId, token: AcceptToken) -> Option<End> {
        let (sender, request) = self.asked.expect("somebody sent something");
        let yes = self.desk.asks(&mut self.all[by], ConfirmAccept { ask, token });
        let mut heard: Vec<_> = (0..self.all.len()).map(|who| self.desk.hears(&mut self.all[who])).collect();
        assert!(!heard[by].is_empty(), "whoever says yes hears nothing");
        let CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer, .. }), .. }) = heard[by].remove(0) else { panic!("a yes ends at once") };
        assert_eq!(id, yes);
        let end = match &std::mem::take(&mut heard[sender])[..] {
            [] => None,
            [CoreMessage::Finished(Finished { id, answer: Final::Ok(_), .. })] if *id == request => Some(End::Done),
            [CoreMessage::Finished(Finished { id, answer: Final::Refused(it), .. })] if *id == request => Some(End::Refused(it.refusal.clone())),
            other => panic!("{other:?}, after a yes to {request:?}"),
        };
        assert!(heard.iter().all(Vec::is_empty), "somebody else hears of it: {heard:?}");
        assert_eq!(matches!(answer, Final::Ok(_)), end.is_some(), "a yes is accepted if it counts, and only then: {answer:?}");
        end
    }
}

// ---- which cases
/// So few cases that any two things on two axes come together in one of them. Each is said by its place on every axis.
fn every_pair<const N: usize>(sizes: [usize; N]) -> Vec<[usize; N]> {
    let mut seen: Vec<Vec<bool>> = (0..N * N).map(|at| if at / N < at % N { vec![false; sizes[at / N] * sizes[at % N]] } else { vec![] }).collect();
    let place = |a: usize, x: usize, b: usize, y: usize| if a < b { (a * N + b, x * sizes[b] + y) } else { (b * N + a, y * sizes[a] + x) };
    let mut all: Vec<[usize; N]> = vec![];
    for (a, b) in (0..N).flat_map(|a| (a + 1..N).map(move |b| (a, b))) {
        for (x, y) in (0..sizes[a]).flat_map(|x| (0..sizes[b]).map(move |y| (x, y))) {
            if seen[a * N + b][x * sizes[b] + y] {
                continue;
            }
            let mut case = [None; N];
            (case[a], case[b]) = (Some(x), Some(y));
            for c in 0..N {
                if case[c].is_none() {
                    let new = |z: usize| {
                        (0..N)
                            .filter(|d| {
                                case[*d].is_some_and(|w| {
                                    let (of, at) = place(c, z, *d, w);
                                    !seen[of][at]
                                })
                            })
                            .count()
                    };
                    // (of those that are as good, another one each time)
                    let turned = (0..sizes[c]).map(|z| (z + all.len()) % sizes[c]);
                    case[c] = turned.max_by_key(|z| new(*z));
                }
            }
            let case = case.map(|it| it.expect("each axis has something on it"));
            for (a, b) in (0..N).flat_map(|a| (a + 1..N).map(move |b| (a, b))) {
                let (of, at) = place(a, case[a], b, case[b]);
                seen[of][at] = true;
            }
            all.push(case);
        }
    }
    all
}

/// Each number below the product of `sizes`, as a place on every axis.
fn place<const N: usize>(mut n: usize, sizes: [usize; N]) -> [usize; N] {
    sizes.map(|size| (n % size, n /= size).0)
}

/// How many cases ended how, for whoever reads the test's output.
#[derive(Default)]
struct Counts(BTreeMap<(String, String), usize>);
impl Counts {
    fn add(&mut self, who: &impl fmt::Debug, end: &End) {
        let how = match end {
            End::Refused(refusal) => format!("{}", refusal.code()),
            End::Asked => "asked".into(),
            End::Proposed => "proposed".into(),
            End::Done => "done".into(),
        };
        *self.0.entry((format!("{who:?}"), how)).or_default() += 1;
    }
    fn of(&self, who: &impl fmt::Debug) -> BTreeMap<&str, usize> {
        let who = format!("{who:?}");
        self.0.iter().filter(|((of, _), _)| *of == who).map(|((_, how), n)| (&**how, *n)).collect()
    }
    fn say(&self, what: &str) {
        println!("{what}: {} cases", self.0.values().sum::<usize>());
        let all: BTreeSet<_> = self.0.keys().map(|(who, _)| who).collect();
        for who in all {
            let ends: Vec<_> = self.0.iter().filter(|((of, _), _)| of == who).map(|((_, how), n)| format!("{how} {n}")).collect();
            println!("  {who}: {}", ends.join(", "));
        }
    }
}
