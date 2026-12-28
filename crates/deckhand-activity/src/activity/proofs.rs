//! What the record of an agent promises, from what is reported to what others see and are told.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{ActivityState, Exit, NeedsUser, Outcome as Ending, Reporter, Seen},
    agent::{AgentRef, AgentRow, Confinement, NewsItem},
    caller::{AgentRole, Caller},
    command::{
        agents::{AgentList, AgentReport, AgentStatus, ReportReply},
        desk::StandingApprovalAdd,
    },
    error::{ErrorCode, Refusal},
    hello::{Client, ProgramHello},
    id::{AgentId, ProjectId, SessionId, TabId},
    message::{CoreMessage, EventsSubscribe, Happened},
    news::Is,
    number::Serial,
    policy::{Level, Reach},
    text::{Line, Secret},
    view::ViewName,
    which::{OneRole, OrAll},
};
use proptest::{collection::vec, prelude::*};
use serde_json::{Value, json};

mod asked;
pub(super) mod desk;
mod shown;
mod stall;
mod stretch;
mod told;
mod watched;
mod world;

use super::{news::By, report, testing::new, wait::Reader, *};
use crate::{
    engine::{
        io::Peer,
        testing::{self, Ends, Heard, Someone, always, probe::Probe},
        tokens::{Gets, Token},
    },
    launch,
    model::place::{Place, Words},
    policy::{
        self, Origin, StartedBy,
        testing::{is_on, may},
    },
    terminal::Terminals,
    views::See,
};

fn agent(n: u64) -> AgentId {
    AgentId::here(n)
}
use desk::Desk;

fn title(text: &str, by_user: bool) -> Option<Title> {
    Some(Title { text: Words::new(text), by_user })
}
/// One that agent `parent` started: for a result, or in a tab of its own.
fn child_of(parent: u64, n: u64, answers: bool) -> New {
    let new = new(n);
    let known = Known { tab: new.known.tab.filter(|_| !answers), session: Some(SessionId::here(if answers { parent } else { n })), ..new.known };
    New { parent: Some(agent(parent)), answers, known, ..new }
}

struct Team {
    desk: Desk,
    /// The user sees all agents.
    window: Someone,
    links: BTreeMap<u64, Someone>,
}
impl Team {
    fn new() -> Self {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Agents, ViewName::Confirmations]);
        Self { desk, window, links: BTreeMap::new() }
    }
    /// It is made, in the project of its number or with whoever started it, and it runs.
    fn starts(&mut self, n: u64, new: New) {
        self.is_made(n, n, Level::Free, new);
        self.begins(n, n);
    }
    fn is_made(&mut self, n: u64, project: u64, level: Level, new: New) {
        self.desk.does(|cx| {
            match new.parent {
                None => is_on(cx, agent(n), ProjectId::here(project), level, []),
                Some(parent) => {
                    let by = StartedBy::Agent { agent: parent, place: Reach::OwnSession, beside: !new.answers, for_job: false, asked: None };
                    policy::begins(cx, agent(n), Origin::new(by, Some(ProjectId::here(parent.local)), Confinement::None, true)).unwrap();
                }
            }
            comes(cx, agent(n), new);
        });
        let caller = Caller::Agent { agent: agent(n), role: AgentRole::TabAgent };
        let link = self.desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() });
        self.links.insert(n, link);
    }
    fn begins(&mut self, n: u64, child: u64) {
        self.desk.does(|cx| began(cx, agent(n), ChildKey::new(child).unwrap()));
    }
    fn tries(&mut self, n: u64, began_ms: Option<u64>, facts: &[Value]) -> Heard {
        self.says(n, began_ms, facts);
        self.desk.answer(self.links.get_mut(&n).unwrap())
    }
    fn says(&mut self, n: u64, began_ms: Option<u64>, facts: &[Value]) {
        let Seen { conversation, facts, .. } = seen(facts);
        let began = began_ms.map(|ms| Serial::new(ms * 1_000_000).unwrap());
        self.desk.asks(self.links.get_mut(&n).unwrap(), AgentReport { facts, conversation, began, delivery_digest: None, takes_news: began.map(|_| true) });
    }
    /// Its integration says so over its link: one message after the other.
    fn reports(&mut self, n: u64, facts: &[Value]) -> ReportReply {
        self.waits(1);
        self.says(n, None, facts);
        self.desk.reply::<AgentReport>(self.links.get_mut(&n).unwrap())
    }
    /// A hook that began then reports it.
    fn hook(&mut self, n: u64, ms: u64, facts: &[Value]) {
        assert_eq!(self.tries(n, Some(ms), facts), Heard::Done);
    }
    /// The world says how its program ended, which was in a terminal.
    fn ends(&mut self, child: u64, exit: Option<Exit>) {
        self.is_over(child, launch::Owner::Tab(TabId::here(99_u64)), exit);
    }
    fn is_over(&mut self, child: u64, owner: launch::Owner, exit: Option<Exit>) {
        let child = ChildKey::new(child).unwrap();
        self.desk.happens(|cx| cx.tell(launch::News::Over { child, owner, exit }));
    }
    fn restarts(&mut self) {
        self.desk.restart(Ends::Killed);
        self.desk.comes_back(&mut self.window);
        for link in self.links.values_mut() {
            self.desk.comes_back(link);
        }
    }
    /// One that ended is to run once more.
    fn goes_on(&mut self, n: u64) {
        self.desk.does(|cx| {
            let known = cx.model[Activity].agents.get(&agent(n)).unwrap().known.clone();
            again(cx, agent(n), known, false);
        });
    }
    /// Whoever reads what `child` prints says what it saw there.
    fn reads(&mut self, n: u64, child: u64, facts: &[Value]) {
        self.desk.does(|cx| drop(saw(cx, agent(n), ChildKey::new(child).unwrap(), seen(facts))));
    }
    /// A script that hears all events.
    fn listens(&mut self) -> Someone {
        let window = self.desk.program(Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: always() });
        let listen = EventsSubscribe { only: None, session: None, project: None, harness: None, since: None };
        self.desk.says(&window, &deckhand_protocol::message::ClientMessage::EventsSubscribe(listen));
        window
    }
    /// What it heard since, in short.
    fn events(&mut self, whose: &mut Someone) -> Vec<String> {
        let events = self.desk.hears(whose).into_iter().filter_map(|message| if let CoreMessage::Event(event) = message { Some(event.what) } else { None });
        let short = |what: Happened| match what {
            Happened::AgentChanged(it) => Some(format!("{} to {}", short(&it.from), short(&it.to))),
            Happened::TurnFinished(it) => Some(format!("turn {}", serde_json::to_value(it.how).unwrap().as_str().unwrap())),
            Happened::PromptSubmitted(it) => Some(format!("prompt {}", it.title.map_or(String::new(), |title| title.to_string()))),
            _ => None,
        };
        events.filter_map(short).collect()
    }
    fn waits(&mut self, ms: u64) {
        self.desk.later(Duration::from_millis(ms));
    }

    /// As the user sees it.
    fn row(&mut self, n: u64) -> AgentRow {
        self.desk.hears(&mut self.window);
        self.window.views.views().agents.as_ref().unwrap().0.get(&agent(n)).cloned().unwrap_or_else(|| panic!("nobody sees agent {n}"))
    }
    fn state(&mut self, n: u64) -> String {
        short(&self.row(n).activity)
    }
    /// What it has been told, in short, and not what it had been told before.
    fn told(&mut self, n: u64) -> Vec<String> {
        self.is_shown_all(n).iter().map(short_news).collect()
    }
    fn is_shown_all(&mut self, n: u64) -> Vec<NewsItem> {
        let mut all = vec![];
        self.desk.does(|cx| {
            // (what is on its way to somebody comes first, and then the rest)
            news::changes(cx, agent(n), |queue, its| {
                while let gives = queue.for_hook(its, By::Above, usize::MAX).gives
                    && let Some(last) = gives.last()
                {
                    queue.seen(its, &By::Above, last.seq).unwrap();
                    all.extend(gives);
                }
            });
        });
        all.into_iter().map(|news| news.news).collect()
    }
    fn lists(&mut self, n: u64, project: Option<u64>) -> Vec<u64> {
        let link = self.links.get_mut(&n).unwrap();
        self.desk.asks(link, AgentList { project: project.map(ProjectId::here) });
        self.desk.reply::<AgentList>(link).agents.iter().map(|row| row.agent.local.get()).collect()
    }
    fn looks_at(&mut self, n: u64, which: &str) -> Result<AgentRow, Refusal> {
        let link = self.links.get_mut(&n).unwrap();
        self.desk.asks(link, AgentStatus { agent: which.parse().unwrap(), tail: None });
        answer::<AgentStatus>(&mut self.desk, link).map(|reply| reply.agent)
    }
    /// Its row in the store.
    fn stored(&self, n: u64) -> Option<String> {
        self.desk.there.0.borrow().store.get(&("agents".into(), format!("\"{}\"", agent(n)))).cloned()
    }
}
fn answer<C: deckhand_protocol::command::CommandArgs>(desk: &mut Desk, client: &mut Someone) -> Result<C::Reply, Refusal> {
    use deckhand_protocol::message::{Final, Finally, ResultMessage, Said};
    match &mut desk.hears(client)[..] {
        [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })] => match answer {
            Final::Refused(refused) => Err(refused.refusal.clone()),
            ok => Ok(ok.clone().read::<C>().unwrap()),
        },
        other => panic!("{other:?}"),
    }
}
fn short(state: &ActivityState) -> String {
    let state = serde_json::to_value(state).unwrap();
    let more = [&state["outcome"]["result"], &state["outcome"]["code"], &state["after"], &state["waits_for"]];
    [&state["state"]].into_iter().chain(more).filter_map(|word| word.as_str()).collect::<Vec<_>>().join(" ")
}
fn short_news(news: &NewsItem) -> String {
    match news {
        NewsItem::Task(it) => {
            format!("task {} {}", it.task.title.as_str(), it.task.outcome.as_ref().map_or("?".into(), |how| serde_json::to_value(how).unwrap()["result"].as_str().unwrap().to_string()))
        }
        NewsItem::Agent(it) => format!("{} {}{}", it.title.as_str(), short(&it.activity), it.result.as_ref().map_or(String::new(), |result| format!(": {}", result.as_str()))),
        NewsItem::Watch(it) => format!("{} can't be followed", it.title.as_ref().unwrap().as_str()),
        other => panic!("{other:?}"),
    }
}

/// **Every step from every state that can be reached** in fewer than `most` steps: each state is reached by a shortest way, and from there
/// each step is tried. `goes` does these steps anew and judges after each. It says in which state that ends (all that the next steps can
/// depend on) with whatever is there then, or nothing if the last of them can't be done. `ends` judges how it could end from each state.
/// How many states there are, and how many steps were tried.
fn every_way<S: Copy + std::fmt::Debug, T>(steps: &[S], most: usize, goes: impl Fn(&[S]) -> Option<(String, T)>, ends: impl Fn(T)) -> (usize, usize) {
    let (mut seen, mut next, mut tried) = (std::collections::BTreeSet::new(), std::collections::VecDeque::from([vec![]]), 0);
    seen.extend(goes(&[]).map(|(state, _)| state));
    while let Some(way) = next.pop_front() {
        for step in steps {
            let way = [&way[..], &[*step]].concat();
            let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (state, it) = goes(&way)?;
                let is_new = seen.insert(state);
                is_new.then(|| ends(it));
                Some(is_new)
            }));
            let Some(is_new) = went.unwrap_or_else(|_| panic!("after {way:?}")) else { continue };
            tried += 1;
            if is_new && way.len() < most {
                next.push_back(way);
            }
        }
    }
    (seen.len(), tried)
}
/// How things stand with what an agent is told, whichever numbers that has: of each piece that nobody has said was shown, how far it is, and
/// whether it is quiet. And who takes some there.
fn stands(team: &Team, n: u64) -> String {
    let its = &team.desk.model()[Activity];
    let queue = its.queues.get(&agent(n)).unwrap();
    let held: Vec<_> = its.news_of(agent(n)).filter(|it| it.is != Is::Shown).map(|it| (it.is, it.news.quiet, matches!(it.news.news, NewsItem::Mail(_)))).collect();
    let (way, waits) = (format!("{queue:?}"), its.waits.get(&Reader::Agent(agent(n))).is_some());
    let way = ["Open", "Offered", "Link", "Above", "Rests"].into_iter().find(|it| way.contains(it)).unwrap();
    let (is_offered, is) = (queue.is_to_be_offered(its.news_of(agent(n)), its.in_turn(agent(n))).is_some(), short(&its.doing.get(&agent(n)).unwrap().is));
    format!("{held:?} {way} {is_offered} {} {waits} {is}", its.in_turn(agent(n)))
}

// ---- facts, as integrations say them
fn now(turn: bool, running: &[&str]) -> Value {
    json!({ "fact": "now", "turn": turn, "running": running.iter().map(|name| command(name)).collect::<Vec<_>>(), "dialogs": [] })
}
fn command(name: &str) -> Value {
    json!({ "task": name, "kind": "command", "title": name })
}
fn turn_begins() -> Value {
    json!({ "fact": "turn_began", "prompt": "Fix it." })
}
fn turn_ends(how: &str) -> Value {
    json!({ "fact": "turn_ended", "how": how, "message": format!("It {how}.") })
}
fn gives(result: &str) -> Value {
    json!({ "fact": "turn_ended", "how": "finished", "result": result })
}
fn begins(name: &str) -> Value {
    json!({ "fact": "task_began", "task": name, "kind": "command", "title": name })
}
fn ends(name: &str) -> Value {
    json!({ "fact": "task_ended", "task": name, "exit": { "code": 0 } })
}
fn dialog(open: bool) -> Value {
    if open { json!({ "fact": "dialog_opened", "dialog": "d", "question": "May it?", "waits_for": "permission" }) } else { json!({ "fact": "dialog_closed", "dialog": "d" }) }
}
/// The conversation that a report is of. (It stands among the facts here, and `seen` puts it in its place.)
fn talks(id: &str, resumed: Option<bool>) -> Value {
    json!({ "conversation": id, "resumed": resumed })
}
fn seen(facts: &[Value]) -> Seen {
    let (names, facts): (Vec<_>, Vec<_>) = facts.iter().cloned().partition(|fact| fact.get("fact").is_none());
    let read = |fact| serde_json::from_value(fact).unwrap();
    Seen { began: None, conversation: names.into_iter().next().map(|it| serde_json::from_value(it).unwrap()), facts: facts.into_iter().map(read).collect() }
}
const ONE: &str = "conv_one";
const OTHER: &str = "conv_other";

// ---- what it does

#[test]
fn an_agent_goes_through_its_states_and_everybody_sees_them() {
    let mut team = Team::new();
    team.is_made(1, 1, Level::Free, new(1));
    assert_eq!(team.state(1), "not_started");
    assert_eq!(team.tries(1, None, &[now(true, &[])]), Heard::Done);
    assert_eq!(team.state(1), "not_started", "its program was never started");
    team.begins(1, 1);
    assert_eq!(team.state(1), "unknown", "nobody has said anything yet");
    for (says, is) in [
        (vec![now(false, &[])], "idle"),
        (vec![turn_begins()], "working"),
        (vec![dialog(true)], "needs_user permission"),
        (vec![dialog(false), begins("build")], "working"),
        (vec![turn_ends("finished")], "waiting_on_background"),
        (vec![ends("build")], "idle finished"),
        (vec![json!({ "fact": "quota_exhausted" })], "parked"),
    ] {
        team.reports(1, &says);
        assert_eq!(team.state(1), is, "after {says:?}");
    }
    team.ends(1, Some(Exit::Code(0)));
    assert_eq!(team.state(1), "exited failed quota_exhausted");
    // Everything else that is told of it.
    let row = team.row(1);
    assert_eq!((row.tab, row.session, row.title.unwrap().as_str()), (Some(TabId::here(1_u64)), Some(SessionId::here(1_u64)), "no 1"));
    assert_eq!((row.confinement, row.muted, row.last_message.unwrap().as_str()), (Confinement::None, Some(false), "It finished."));
}

/// Without a link nobody knows that a hook is missing, until so much time has passed. (`TURN_WAIT_MS`)
#[test]
fn a_prompt_that_no_hook_follows_is_told_by_the_clock() {
    let mut team = Team::new();
    team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
    team.reports(1, &[turn_ends("finished")]);
    team.desk.does(|cx| prompted(cx, agent(1)));
    team.waits(19_900);
    assert_eq!(team.state(1), "working");
    team.waits(200);
    assert_eq!(team.state(1), "unknown");
    let (_, since) = does(team.desk.model(), agent(1)).unwrap();
    assert_eq!(since.ms(), 20_001);
    team.waits(100_000);
    assert_eq!(does(team.desk.model(), agent(1)).unwrap().1, since, "since when: also long after that");
    team.reports(1, &[now(true, &[])]);
    let since = does(team.desk.model(), agent(1)).unwrap().1;
    team.waits(1_000);
    team.reports(1, &[json!({ "fact": "context", "used": 1, "window": 2 })]);
    assert_eq!((team.state(1), does(team.desk.model(), agent(1)).unwrap().1), ("working".into(), since), "and with whatever is reported meanwhile");
    team.reports(1, &[turn_ends("finished")]);
    // The program that brought a hook is gone at once, and that is no lost link.
    let link = team.links[&1].clone();
    team.reports(1, &[now(false, &[])]);
    team.desk.hangs_up(&link);
    assert_eq!(team.state(1), "idle finished", "the last turn of which anybody heard");
}

#[test]
fn a_lost_link_claims_nothing_until_everything_was_said_anew() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["build"])]);
    // Another program of the same agent, like a command line: its link says nothing about the integration.
    let caller = Caller::Agent { agent: agent(1), role: AgentRole::TabAgent };
    let mut other = team.desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() });
    team.desk.hangs_up(&other);
    assert_eq!(team.state(1), "working");

    let old = team.links[&1].clone();
    team.desk.leaves(&old);
    assert_eq!(team.state(1), "unknown");
    let tasks = |team: &mut Team| team.row(1).tasks.unwrap().iter().map(|task| (task.task, task.ended.is_some())).collect::<Vec<_>>();
    let before = tasks(&mut team);
    other = old.clone();
    team.desk.comes_back(&mut other);
    team.links.insert(1, other);
    assert_eq!(team.state(1), "unknown");
    team.reports(1, &[now(false, &["build"])]);
    assert_eq!((team.state(1), tasks(&mut team)), ("waiting_on_background".into(), before), "the same task, with its id");
}

/// A task's end, and what a command printed last: the harness's own words for everybody who reads them. (`deckhand_files::secrets`
/// proves which lines those are.)
#[test]
fn a_task_ends_with_the_last_lines_that_say_something() {
    let key = |what: &str| format!("before\n-----BEGIN {what}PRIVATE KEY-----\nMIIsecret\n-----END {what}PRIVATE KEY-----\nafter");
    let lines: Vec<_> = (1..=12).map(|n| format!("line {n}")).collect();
    // (of a million bytes nobody looks at more than the last)
    // (in words: the rest of one long word could be a flag whose value comes next, so the line after it would go, too)
    let long = format!("password{}hunter2 {}\nlast", "=", "é ".repeat(400 << 10));
    let twice = |text: &str| format!("{text}\n{text}");
    for (printed, kept) in [
        (lines.join("\n\n  \n"), Some(lines[2..].join("\n"))),
        (" \n\t\n".into(), None),
        ("\u{1b}[31mred\u{1b}[0m \u{1b}]0;a title\u{7}and \u{1b}]8;;http://x\u{1b}\\link\u{1b}[K\r\n50%\r100%".into(), Some("red and link\n100%".into())),
        (key("RSA "), Some(format!("before\n{KEY}\nafter"))),
        ("before\n\u{1b}[1m-----BEGIN PRI\u{1b}[0mVATE KEY-----\nMIIsecret".into(), Some(format!("before\n{KEY}"))),
        ("MIIsecret\n-----END PRIVATE KEY-----\nafter".into(), Some(format!("{KEY}\nafter"))),
        (twice(concat!("curl -u me", ":hunter2 https://example.com")), Some(twice(&format!("curl -u {PLAIN} https://example.com")))),
        (long, Some("last".into())),
    ] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[now(true, &["build"]), json!({ "fact": "task_ended", "task": "build", "exit": { "signal": 9 }, "output": printed })]);
        let row = &team.row(1).tasks.unwrap()[0];
        assert_eq!(row.exit, Some(Exit::Signal(9)), "a signal isn't a code");
        assert_eq!(row.last_output.as_ref().map(|output| output.as_str()), kept.as_deref());
        assert_eq!(team.told(1), ["task build failed"]);
    }
}
const PLAIN: &str = concat!("[REDA", "CTED]");
const KEY: &str = concat!("[REDA", "CTED PRIVATE KEY]");

/// Whatever a harness says of a conversation loses its secrets before anybody keeps it: the core, the store, a view, an event, the
/// domains above. Also a title, for that is often how the first prompt began (v1 `prompt_preview`).
#[test]
fn no_secret_of_a_conversation_gets_any_further() {
    const SECRET: &str = "hunter2-and-more";
    let says = format!("Use password={SECRET} now");
    let task = |name: &str| json!({ "task": name, "kind": "command", "title": says, "command": says });
    let facts = [
        json!({ "fact": "now", "turn": true, "running": [task("a")], "dialogs": [{ "dialog": "d", "question": says }] }),
        json!({ "fact": "turn_began", "prompt": says }),
        json!({ "fact": "subagent_asked", "agent_type": "x", "title": says }),
        json!({ "fact": "task_began", "task": "b", "kind": "subagent", "title": says, "command": says }),
        json!({ "fact": "tasks", "running": [task("a"), task("b"), task("c")] }),
        json!({ "fact": "dialog_opened", "dialog": "e", "question": says }),
        json!({ "fact": "todos", "todos": [{ "text": says, "state": "done", "doing": says }] }),
        json!({ "fact": "todo", "todo": "1", "text": says, "doing": says }),
        json!({ "fact": "task_ended", "task": "a", "failed": true, "message": says, "output": says }),
        json!({ "fact": "task_ended", "task": "b", "result": says, "warnings": [says], "message": says }),
        json!({ "fact": "turn_ended", "how": "failed", "message": says, "result": says }),
    ];
    let mut team = Team::new();
    let mut script = team.listens();
    team.starts(1, new(1));
    let mut called = child_of(1, 2, true);
    called.known.title = title(&says, false);
    team.starts(2, called);
    let mut heard = vec![];
    for fact in &facts {
        team.reports(2, std::slice::from_ref(fact));
        heard.push(format!("{:?} {:?}", team.row(2), team.row(1)));
    }
    team.desk.does(|cx| {
        known(cx, agent(1), |its| its.title = title(&says, true));
        heard.push(format!("{:?} {:?}", cx.model[Activity].news.iter().collect::<Vec<_>>(), cx.model[Activity].gave.iter().collect::<Vec<_>>()));
    });
    heard.push(format!("{:?} {:?}", team.desk.hears(&mut script), team.looks_at(1, "agt_2")));
    heard.push(format!("{:?}", team.desk.there.0.borrow().store));
    // (what the domains above are given isn't kept here)
    for all in &heard {
        assert!(!all.contains(SECRET), "{all}");
    }
    assert!(heard.iter().filter(|all| all.contains(PLAIN)).count() > 5, "it was never there: {heard:?}");
    for fact in facts {
        let Seen { facts, .. } = seen(&[fact]);
        assert!(!format!("{:?}", facts.into_iter().map(report::as_it_is_kept).collect::<Vec<_>>()).contains(SECRET));
    }
}

/// What a hook sends as it is, whole words of a line: v1's hook hid what it knew by itself, and not these.
#[test]
fn what_a_hook_sends_loses_its_secrets_here() {
    // (in pieces: this file is itself looked through for secrets)
    const KEY: &str = "SECRET_VALUE_12345";
    for says in [
        format!(r#"curl -H "Authorization: Token {KEY}" https://x"#),
        format!(r#"curl -H "Cookie: a={KEY}; session={KEY}" https://x"#),
        format!("docker login -p {KEY}"),
        // (it ends in the middle of what is quoted)
        format!(r#"tool {} "{KEY} one"#, "--password"),
        format!("{} {}-{KEY}67890", "a".repeat(185), "glpat"),
    ] {
        let task = json!({ "fact": "task_began", "task": "b", "kind": "command", "title": says, "command": says });
        for fact in [task, json!({ "fact": "turn_began", "prompt": says }), json!({ "fact": "todo", "todo": "1", "text": says, "doing": says })] {
            let kept = seen(&[fact]).facts.into_iter().map(report::as_it_is_kept).collect::<Vec<_>>();
            assert!(!format!("{kept:?}").contains("SECRET"), "{kept:?}");
        }
    }
}

/// Somebody can type a key where a name belongs.
#[test]
fn names_in_a_hook_lose_their_secrets_too() {
    let key = ["ghp", &"a".repeat(36)].join("_");
    let facts = [
        json!({ "fact": "model", "model": key }),
        json!({ "fact": "subagent_asked", "agent_type": key, "title": "Review", "model": key }),
        json!({ "fact": "task_began", "task": "a", "kind": "subagent", "title": "Review", "agent_type": key, "model": key }),
        json!({ "fact": "task_output", "task": "a", "tool": key }),
        json!({ "fact": "tasks", "running": [
            { "task": "t", "kind": "timer", "title": "Check", "schedule": key }
        ] }),
    ];
    let mut team = Team::new();
    team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
    team.waits(1_000);
    for (ms, fact) in (200..).zip(&facts) {
        team.hook(1, ms, std::slice::from_ref(fact));
    }
    let row = team.row(1);
    assert!(!format!("{row:?}").contains(&key));
    assert!(!format!("{:?}", team.desk.there.0.borrow().store).contains(&key));
    for fact in facts {
        let kept = seen(&[fact]).facts.into_iter().map(report::as_it_is_kept).collect::<Vec<_>>();
        assert!(!format!("{kept:?}").contains(&key), "{kept:?}");
    }
}

#[test]
fn a_timers_title_and_command_are_both_its_prompt() {
    let prompt = "my password is hunter2";
    let timer = json!({
        "fact": "tasks",
        "running": [{
            "task": "cron1", "kind": "timer", "title": prompt,
            "command": prompt, "schedule": "0 9 * * *", "recurring": true
        }]
    });
    let mut team = Team::new();
    team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
    team.waits(1_000);
    team.hook(1, 200, std::slice::from_ref(&timer));
    let row = team.row(1);
    let tasks = row.tasks.unwrap();
    assert_eq!(tasks.len(), 1);
    assert!(tasks[0].title.as_str().contains(PLAIN));
    assert!(!format!("{:?}", team.desk.there.0.borrow().store).contains("hunter2"));
    let kept = seen(&[timer]).facts.into_iter().map(report::as_it_is_kept).collect::<Vec<_>>();
    assert!(!format!("{kept:?}").contains("hunter2"), "{kept:?}");
}

/// Pi says a model and its provider apart, and everybody hears of both: a model is paid for, and offered things, by its provider.
#[test]
fn a_model_is_known_with_its_provider() {
    for (model, provider, want) in [
        ("gemini-3-pro", Some("antigravity-work"), "antigravity-work/gemini-3-pro"),
        ("antigravity-work/gemini-3-pro", Some("antigravity-work"), "antigravity-work/gemini-3-pro"),
        ("anthropic/claude-opus-4-6", Some("openrouter"), "openrouter/anthropic/claude-opus-4-6"),
        ("gemini-3-pro", Some(" "), "gemini-3-pro"),
        ("gemini-3-pro", None, "gemini-3-pro"),
    ] {
        let mut team = Team::new();
        team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
        team.waits(1_000);
        // (hearing it again changes nothing)
        for at in [100, 200] {
            team.hook(1, at, &[json!({ "fact": "model", "model": model, "provider": provider })]);
            assert_eq!(runs_on(team.desk.model(), agent(1)).unwrap().as_str(), want);
        }
        assert_eq!(team.row(1).model.unwrap().as_str(), want);
    }
}

/// A line is cut between two words before it comes here.
#[test]
fn a_word_boundary_can_still_be_inside_a_secret() {
    let (before, key) = ("a".repeat(490), "abcdef0123456789abcdef0123456789");
    let xml = format!("{before} <{}>hunter2", "password");
    // The following word, "anotherword</password>", no longer fits.
    assert!(xml.chars().count() <= 512);
    assert!(format!("{xml} anotherword</password>").chars().count() > 512);
    for (says, secret) in [(xml.as_str(), "hunter2"), (&format!("RAILS_MASTER_KEY={key} bin/rails server"), key)] {
        let task = json!({
            "fact": "task_began", "task": "b", "kind": "command",
            "title": says, "command": says
        });
        let mut team = Team::new();
        team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
        team.waits(1_000);
        team.hook(1, 200, std::slice::from_ref(&task));
        let row = team.row(1);
        assert_eq!(row.tasks.as_ref().unwrap().len(), 1);
        assert!(!format!("{row:?}").contains(secret), "{row:?}");
        let kept = seen(&[task]).facts.into_iter().map(report::as_it_is_kept).collect::<Vec<_>>();
        assert!(!format!("{kept:?}").contains(secret), "{kept:?}");
    }
}

/// What is large is whole only for whoever asks for it.
#[test]
fn a_long_result_is_shown_by_its_beginning() {
    let mut team = Team::new();
    team.starts(1, new(1));
    let long = "é".repeat(5_000);
    team.reports(1, &[now(true, &["build"]), json!({ "fact": "task_ended", "task": "build", "result": long })]);
    let shown = team.row(1).tasks.unwrap()[0].last_output.clone().unwrap().into_string();
    assert!(shown.starts_with(&"é".repeat(2_000)) && shown.len() < 4_200 && shown.contains("agent.status"), "{} bytes", shown.len());
    let whole = team.looks_at(1, "agt_1").unwrap().tasks.unwrap()[0].last_output.clone().unwrap();
    assert_eq!(whole.as_str(), long);
}

// ---- how it ends

#[test]
fn a_result_on_its_way_is_waited_for_before_anybody_is_told_that_it_failed() {
    // Each: what comes after its program ended, and what whoever started it hears then.
    type Then = fn(&mut Team);
    fn its_result(team: &mut Team) {
        team.reads(2, 2, &[gives("42")]);
    }
    let cases: [(&str, Then, &str); 6] = [
        ("whoever reads it is at its end", |team| team.desk.does(|cx| was_read(cx, agent(2), ChildKey::new(2).unwrap())), "no 2 exited failed no_result"),
        ("its result", its_result, "no 2 exited done: 42"),
        ("nothing for so long", |team| team.waits(1_000), "no 2 exited failed no_result"),
        ("the core is killed, and nothing", |team| (team.restarts(), team.waits(5_000)).1, "no 2 exited failed no_result"),
        ("the core is killed, and its result", |team| (team.restarts(), its_result(team)).1, "no 2 exited done: 42"),
        ("whoever has it lets it go", |team| team.desk.does(|cx| forgotten(cx, agent(2))), "no 2 exited failed no_result"),
    ];
    for (what, then, hears) in cases {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[now(false, &[])]);
        team.starts(2, child_of(1, 2, true));
        team.reports(2, &[now(true, &[])]);
        assert_eq!(team.state(1), "waiting_on_background", "{what}");
        team.is_over(2, launch::Owner::Agent(agent(2)), Some(Exit::Code(0)));
        team.waits(4_000);
        assert_eq!((team.told(1), team.state(1)), (vec![], "waiting_on_background".into()), "{what}: too early");
        then(&mut team);
        assert_eq!(team.told(1), [hears], "{what}");
        if !what.contains("killed") {
            assert_eq!(team.state(1), "idle", "{what}");
        }
    }
    // One with its result keeps nobody waiting, however its program ended.
    let mut team = Team::new();
    team.starts(1, new(1));
    team.starts(2, child_of(1, 2, true));
    team.reports(2, &[now(true, &[]), gives("42")]);
    team.ends(2, Some(Exit::Signal(9)));
    assert_eq!(team.told(1), ["no 2 exited done: 42"]);
    let ActivityState::Exited(it) = team.row(2).activity else { panic!() };
    let Ending::Done(done) = it.outcome else { panic!() };
    assert_eq!(done.warnings.len(), 1, "that it was killed is a warning");
}

#[test]
fn an_answer_has_so_much_of_a_result_and_says_where_the_rest_is() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.starts(2, child_of(1, 2, true));
    team.reports(2, &[now(true, &[])]);
    let has_file = |team: &mut Team, chars: usize| {
        team.reports(2, &[gives(&"x".repeat(chars))]);
        while team.desk.is_at_work("Results(") {
            team.desk.works("Results(");
        }
        let link = team.links.get_mut(&1).unwrap();
        team.desk.asks(link, AgentStatus { agent: AgentRef::Agent(agent(2)), tail: None });
        let said = team.desk.reply::<AgentStatus>(link);
        (said.result.unwrap().as_str().len(), said.result_file.is_some())
    };
    let max = crate::limits::RESULT_BYTES_MAX;
    assert_eq!(has_file(&mut team, 100), (100, false));
    let (bytes, has_file) = has_file(&mut team, 2 * max);
    assert!((max - 200..=max).contains(&bytes) && has_file, "{bytes}");
}

#[test]
fn how_a_program_ended_is_known_and_who_ended_it() {
    let user = || Caller::UserHere {};
    let mut team = Team::new();
    for n in 1..=5 {
        team.starts(n, new(n));
        team.reports(n, &[now(true, &["build"])]);
    }
    team.ends(1, None);
    team.ends(2, Some(Exit::Code(3)));
    team.desk.does(|cx| stops(cx, agent(3), user(), None));
    assert_eq!(team.state(3), "working", "it hasn't ended yet");
    team.ends(3, Some(Exit::Signal(15)));
    team.desk.does(|cx| {
        stops(cx, agent(4), user(), None);
        ended(cx, agent(4));
    });
    let why = Refusal::new(ErrorCode::NotInstalled, "There is no pi in /home/ada/bin.");
    let owner = launch::Owner::Tab(TabId::here(5_u64));
    team.desk.happens(|cx| cx.tell(launch::News::Failed { child: ChildKey::new(5).unwrap(), owner, why }));
    let states: Vec<_> = (1..=5).map(|n| team.state(n)).collect();
    assert_eq!(states, ["exited lost", "exited failed program_failed", "exited stopped", "exited stopped", "exited failed not_installed"]);
    assert!((1..=5).all(|n| team.row(n).tasks.unwrap().iter().all(|task| task.ended.is_some())), "nothing goes on in a program that is gone");
    // Whoever isn't at this machine isn't told where things are on it. (`Desk` looks for folders in all that is sent.)
    let mut browser = team.desk.browser();
    team.desk.watch(&mut browser, &[ViewName::Agents]);
    let row = browser.views.views().agents.as_ref().unwrap().0[&agent(5)].clone();
    let ActivityState::Exited(it) = row.activity else { panic!() };
    let Ending::Failed(it) = it.outcome else { panic!() };
    assert_eq!(it.message.unwrap().as_str(), "There is no pi in bin.");
}

// ---- the next core

#[test]
fn the_next_core_claims_nothing_and_has_every_task() {
    for how in [Ends::Killed, Ends::PowerCut] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.starts(2, child_of(1, 2, true));
        team.reports(1, &[now(true, &["build"]), talks(ONE, Some(false)), json!({ "fact": "model", "model": "opus", "thinking": "high" })]);
        team.reports(1, &[json!({ "fact": "context", "used": 10, "window": 100 }), dialog(true)]);
        // (whatever is on the drive by now: nothing here asked for it)
        let store = team.desk.there.0.borrow().store.clone();
        team.desk.there.0.borrow_mut().on_drive = store;
        let before = team.row(1);
        team.desk.restart(how);
        team.desk.comes_back(&mut team.window);
        let after = team.row(1);
        assert_eq!(short(&after.activity), "unknown", "{how:?}");
        assert_eq!((&after.tasks, &after.conversation, &after.parent), (&before.tasks, &before.conversation, &before.parent));
        assert_eq!((&after.model, &after.thinking), (&before.model, &before.thinking));
        assert_eq!(after.context, None, "what nobody has said to this core");
        let mut link = team.links.remove(&1).unwrap();
        team.desk.comes_back(&mut link);
        team.links.insert(1, link);
        team.reports(1, &[now(false, &[])]);
        assert_eq!(team.state(1), "waiting_on_background", "its child runs still");
        assert_eq!(team.told(1).len(), 1, "and the command that ended meanwhile is told");
    }
}

/// Agent `launch::testing::AGENT` has a real start behind it, in a tab, and its program runs.
fn has_a_program(team: &mut Team) -> ChildKey {
    if team.desk.model()[Terminals].holder().is_none() {
        team.desk.attaches();
    }
    team.desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), "/home/ada".into())].into());
        cx.model[Probe].set("keeps", "1");
    });
    let mut child = None;
    team.desk.does(|cx| {
        let new = launch::testing::launch(cx, "child.1", launch::testing::plan(launch::Speaker::Agent(agent(launch::testing::AGENT)))).unwrap();
        began(cx, agent(launch::testing::AGENT), new);
        child = Some(new);
    });
    let child = child.unwrap();
    team.desk.holder(|holder| holder.reads_all());
    team.desk.holder(|holder| vec![holder.starts(child)]);
    child
}

/// The program that was started last, over a link of its own and with its own token.
fn itself(team: &mut Team) -> Someone {
    let (token, line) = {
        let world = team.desk.there.0.borrow();
        let ran = world.holder.ran.last().unwrap();
        let token = ran.launch.env.iter().find_map(|it| it.strip_prefix("DECKHAND_TOKEN=")).unwrap();
        (Secret::new(token), vec![ran.id()])
    };
    team.desk.opens(Peer::Program { line, ours: None }, Client::Program(ProgramHello { token })).unwrap()
}

/// The program ended while no core was there: `launch` knows it, and it isn't guessed.
#[test]
fn an_agent_that_ended_without_a_core_has_ended() {
    let mut team = Team::new();
    let one = launch::testing::AGENT;
    team.is_made(one, one, Level::Free, new(one));
    let child = has_a_program(&mut team);
    assert_eq!(team.state(one), "unknown");
    drop(team.desk.there.0.borrow_mut().holder.ends(child, Some(3)));
    team.restarts();
    assert_eq!(team.state(one), "unknown", "the holder hasn't been asked yet");
    team.desk.attaches();
    assert_eq!(team.state(one), "exited failed program_failed");
    // And it stays so, though `launch` says it once more after each new link.
    team.restarts();
    team.desk.attaches();
    assert_eq!(team.state(one), "exited failed program_failed");
    assert!(team.told(one).is_empty());
}

/// With its own token and over its own link, as an integration does it. What was answered counts, and nothing that comes after
/// its program ended: so whoever started it needn't wait for more.
#[test]
fn a_result_that_was_answered_is_never_lost() {
    for (answered, hears) in [(true, "no 7 exited done: 42"), (false, "no 7 exited failed no_result")] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[now(false, &[])]);
        team.is_made(launch::testing::AGENT, 1, Level::Free, child_of(1, launch::testing::AGENT, true));
        let child = has_a_program(&mut team);
        let link = itself(&mut team);
        team.links.insert(launch::testing::AGENT, link);
        team.reports(launch::testing::AGENT, &[now(true, &[])]);
        if answered {
            team.reports(launch::testing::AGENT, &[gives("42")]);
        }
        assert_eq!((team.told(1), team.state(1)), (vec![], "waiting_on_background".into()));
        team.desk.holder(|holder| vec![holder.ends(child, Some(0))]);
        assert_eq!((team.told(1), team.state(1)), (vec![hears.to_string()], "idle".into()), "at once");
        team.says(launch::testing::AGENT, None, &[gives("43")]);
        team.waits(10_000);
        assert!(team.told(1).is_empty());
    }
}

/// The row is written for a beginning and an end, and never for what happens in between.
#[test]
fn what_happens_in_a_turn_is_nothing_to_store() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["build"]), talks(ONE, Some(false)), json!({ "fact": "model", "model": "opus" })]);
    // (that this request was done, the engine writes itself)
    let stored = |team: &Team| team.desk.there.0.borrow().store.iter().filter(|((table, _), _)| table != "requests").map(|(at, row)| (at.clone(), row.clone())).collect::<Vec<_>>();
    let before = stored(&team);
    for quiet in [
        json!({ "fact": "task_output", "task": "build" }),
        json!({ "fact": "context", "used": 10, "window": 100 }),
        json!({ "fact": "model", "model": "opus" }),
        json!({ "fact": "todos", "todos": [] }),
        json!({ "fact": "tasks", "running": [command("build")] }),
        talks(ONE, None),
    ] {
        team.waits(1_000);
        team.reports(1, std::slice::from_ref(&quiet));
        assert_eq!(stored(&team), before, "{quiet}");
    }
    team.reports(1, &[ends("build")]);
    assert_ne!(stored(&team), before);
}

// ---- whoever started it

#[test]
fn one_in_a_tab_is_told_of_when_it_is_done_and_not_before() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[])]);
    team.starts(2, child_of(1, 2, false));
    team.reports(2, &[now(false, &[])]);
    assert_eq!((team.told(1), team.state(1)), (vec![], "idle".into()), "it had nothing to do yet, and holds nobody up");
    team.reports(2, &[turn_begins(), begins("tests")]);
    team.reports(2, &[turn_ends("failed")]);
    assert!(team.told(1).is_empty(), "its command still runs, also if its turn failed");
    team.reports(2, &[dialog(true)]);
    assert_eq!(team.told(1), ["no 2 needs_user permission"], "that is told at once");
    team.reports(2, &[dialog(true)]);
    team.reports(2, &[dialog(false)]);
    assert!(team.told(1).is_empty(), "the same question is told once");
    team.reports(2, &[ends("tests")]);
    assert_eq!(team.told(1), ["no 2 idle failed"]);

    // A new link brings no news of what was so already, and a new core none.
    let old = team.links[&2].clone();
    team.desk.leaves(&old);
    team.desk.comes_back(team.links.get_mut(&2).unwrap());
    team.reports(2, &[now(false, &[])]);
    team.restarts();
    team.reports(2, &[now(false, &[])]);
    assert!(team.told(1).is_empty());
    // But that it finished while nobody could hear it is news.
    team.reports(2, &[turn_begins()]);
    team.restarts();
    team.reports(2, &[now(false, &[])]);
    assert_eq!(team.told(1), ["no 2 idle"]);
    // The user typed there: whoever started it can't close it any more, and hears of it still.
    team.desk.does(|cx| taken_over(cx, agent(2)));
    team.reports(2, &[turn_begins(), turn_ends("finished")]);
    team.ends(2, Some(Exit::Code(0)));
    assert_eq!(team.told(1), ["no 2 idle finished", "no 2 exited done"]);
}

/// What it is told waits for the end of its turn, whatever it seems to do meanwhile, and all of one report is one batch.
#[test]
fn nothing_is_sent_into_a_turn() {
    let mut team = Team::new();
    team.starts(1, new(1));
    let sent = |team: &Team| {
        let its = &team.desk.model()[Activity];
        let goes = its.queues.get(&agent(1)).unwrap().may_go(its.news_of(agent(1)), its.in_turn(agent(1)), None);
        goes.then(|| its.news_of(agent(1)).map(|piece| short_news(&piece.news.news)).collect::<Vec<_>>())
    };
    team.reports(1, &[now(false, &[]), turn_begins(), begins("a"), begins("b"), begins("c")]);
    team.reports(1, &[ends("a")]);
    assert_eq!(sent(&team), None);
    team.reports(1, &[dialog(true)]);
    assert_eq!((team.state(1), sent(&team)), ("needs_user permission".into(), None), "its turn goes on behind the question");
    team.reports(1, &[dialog(false), turn_ends("finished"), ends("b"), ends("c")]);
    assert_eq!(sent(&team).unwrap(), ["task a done", "task b done", "task c done"]);
    // One that is only missing from a list has ended. How, can still be said, and it is the same task.
    team.reports(1, &[begins("d"), json!({ "fact": "tasks", "running": [] })]);
    let task = team.row(1).tasks.unwrap().last().unwrap().task;
    team.reports(1, &[json!({ "fact": "task_ended", "task": "d", "exit": { "code": 2 } })]);
    assert_eq!(team.row(1).tasks.unwrap().last().unwrap().task, task);
    assert_eq!(team.told(1)[3..], ["task d ?", "task d failed"]);
}

/// A child that goes on is there again for whoever started it, and one that starts anew has those that still run for it.
#[test]
fn whoever_goes_on_has_what_it_had() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[])]);
    team.starts(2, child_of(1, 2, true));
    team.reports(2, &[now(true, &[]), talks(ONE, Some(false)), gives("42")]);
    let end = |team: &mut Team, run| {
        let news = team.is_shown_all(1);
        let [NewsItem::Agent(it)] = news.as_slice() else { panic!("one end: {news:?}") };
        assert_eq!(it.run.get(), run);
        assert_eq!(team.looks_at(1, "agt_2").unwrap().run, it.run);
        vec![short_news(&news[0])]
    };
    team.ends(2, Some(Exit::Code(0)));
    assert_eq!((end(&mut team, 1), team.state(1)), (vec!["no 2 exited done: 42".into()], "idle".into()));
    let line = |team: &mut Team| {
        let tasks = team.row(1).tasks.unwrap();
        assert_eq!((tasks.len(), tasks[0].agent), (1, Some(agent(2))));
        (tasks[0].task, tasks[0].ended.is_some())
    };
    let first = line(&mut team);
    team.goes_on(2);
    assert_eq!(team.state(2), "not_started");
    team.begins(2, 12);
    team.restarts();
    team.reports(1, &[now(false, &[])]);
    let next = line(&mut team);
    assert!(first.1 && !next.1 && first.0 != next.0, "a run that was told as ended stays so, and the next one is another: {first:?}, {next:?}");
    assert_eq!((team.state(1), team.looks_at(1, "agt_2").unwrap().conversation), ("waiting_on_background".into(), Some(ONE.parse().unwrap())));
    // (what it gave before isn't what it gives now)
    team.reports(2, &[now(true, &[]), talks(ONE, Some(true))]);
    assert_eq!(team.looks_at(2, "parent").unwrap().agent, agent(1), "it goes on with its own conversation, and stays whose it was");

    team.ends(1, Some(Exit::Code(0)));
    assert_eq!(team.state(2), "working", "it is a program of its own");
    team.told(1);
    team.begins(1, 11);
    team.reports(1, &[now(false, &[])]);
    assert_eq!(team.state(1), "waiting_on_background");
    team.ends(12, Some(Exit::Code(1)));
    team.waits(5_000);
    assert_eq!((end(&mut team, 2), team.state(1)), (vec!["no 2 exited failed program_failed".into()], "idle".into()));
}

/// What was told of one that ended stays, whatever becomes of those that go on without it.
#[test]
fn an_end_that_was_told_stays() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.starts(2, child_of(1, 2, true));
    let mut script = team.listens();
    team.reports(1, &[now(false, &["build"])]);
    team.ends(1, Some(Exit::Code(0)));
    let end = team.row(1).activity;
    let warnings = json!(["An agent that it started is still running.", "“build” was still running and ended with it."]);
    assert_eq!(serde_json::to_value(&end).unwrap()["outcome"]["warnings"], warnings);
    team.restarts();
    assert_eq!(team.row(1).activity, end);
    team.events(&mut script);
    team.ends(2, Some(Exit::Code(1)));
    team.waits(5_000);
    assert_eq!((team.row(1).activity, team.state(2)), (end, "exited failed program_failed".into()));
}

#[test]
fn another_conversation_has_nothing_to_do_with_the_one_before() {
    // Each: what it reports, and whether it is another conversation than the one that it said at first.
    for (says, is_another) in [
        (talks(ONE, None), false),
        (talks(ONE, Some(true)), true),
        (talks(ONE, Some(false)), true),
        (talks(OTHER, None), true),
        (talks(OTHER, Some(true)), true),
        (json!({ "fact": "compacted", "automatic": true }), false),
    ] {
        for who in ["the one that started it", "the one that was started"] {
            let mut team = Team::new();
            team.starts(1, new(1));
            team.reports(1, &[now(false, &[])]);
            team.starts(2, child_of(1, 2, false));
            team.starts(3, child_of(1, 3, true));
            for n in [1, 2] {
                team.reports(n, &[now(false, &[]), talks(ONE, Some(false))]);
            }
            // (one of a new core knows it as well)
            team.restarts();
            [1, 2].into_iter().for_each(|n| _ = team.reports(n, &[now(false, &[])]));
            team.reports(3, &[now(true, &[]), dialog(true)]);
            let n = if who == "the one that started it" { 1 } else { 2 };
            team.reports(n, std::slice::from_ref(&says));
            let parents = [2, 3].map(|n| team.row(n).parent.is_some());
            let (told, holds) = (team.told(1), team.state(1) == "waiting_on_background");
            let case = format!("{says} of {who}");
            match (is_another, n) {
                (false, _) => assert_eq!((parents, told, holds), ([true, true], vec!["no 3 needs_user permission".into()], true), "{case}"),
                (true, 1) => assert_eq!((parents, told, holds), ([false, false], vec![], false), "{case}"),
                (true, _) => assert_eq!((parents, told, holds), ([false, true], vec!["no 3 needs_user permission".into(), "no 2 can't be followed".into()], true), "{case}"),
            }
            if is_another {
                let own = if n == 1 { "agt_2" } else { "parent" };
                team.reports(2, &[turn_begins(), turn_ends("finished")]);
                assert_eq!(team.told(1), [""; 0], "{case}: nothing reaches it any more");
                if own == "parent" {
                    assert_eq!(team.looks_at(2, own).unwrap_err().code(), ErrorCode::NotFound, "{case}");
                }
            }
        }
    }
    // A hook of the conversation before can come late: it changes nothing.
    let mut team = Team::new();
    team.starts(1, New { reporter: Reporter::Hooks, ..new(1) });
    team.waits(1_000);
    team.hook(1, 100, &[talks(ONE, Some(false))]);
    team.hook(1, 300, &[talks(OTHER, Some(false))]);
    team.hook(1, 200, &[talks(ONE, None), turn_ends("finished")]);
    assert_eq!(team.row(1).conversation, Some(OTHER.parse().unwrap()));
}

/// What was seen earlier can come later, and then it doesn't take the place of what is newer.
#[test]
fn what_comes_late_is_of_when_it_was_seen() {
    let mut team = Team::new();
    let result = |team: &mut Team| {
        let link = team.links.get_mut(&1).unwrap();
        team.desk.asks(link, AgentStatus { agent: "agt_1".parse().unwrap(), tail: None });
        team.desk.reply::<AgentStatus>(link).result.map(|text| text.into_string())
    };
    team.is_made(1, 1, Level::Free, New { reporter: Reporter::Hooks, ..new(1) });
    team.waits(100);
    team.hook(1, 50, &[gives("before it began")]);
    assert_eq!(result(&mut team), None);
    team.begins(1, 1);
    team.waits(1_000);
    team.hook(1, 300, &[turn_begins(), gives("the second")]);
    team.hook(1, 200, &[gives("the first")]);
    assert_eq!(result(&mut team).unwrap(), "the second");
}

#[test]
fn those_that_ended_are_kept_for_a_while_and_go_with_whoever_started_them() {
    let mut team = Team::new();
    team.starts(1, new(1));
    let max = crate::limits::ENDED_AGENTS_KEPT_MAX as u64;
    for n in 2..=max + 4 {
        team.starts(n, child_of(1, n, true));
        team.links.remove(&n);
        team.ends(n, Some(Exit::Code(0)));
    }
    let there: Vec<_> = team.desk.model()[Activity].agents.iter().map(|(agent, _)| agent.local.get()).collect();
    assert_eq!(there, [1].into_iter().chain(5..=max + 4).collect::<Vec<_>>(), "the last of them");
    assert!(policy::origin(team.desk.model(), &agent(2)).is_none() && policy::origin(team.desk.model(), &agent(5)).is_some(), "whoever is gone may nothing");
    // One in a tab stays until its tab goes, whoever started it.
    team.starts(100, child_of(1, 100, false));
    team.starts(101, child_of(1, 101, true));
    team.desk.does(|cx| forgotten(cx, agent(1)));
    let there: Vec<_> = team.desk.model()[Activity].agents.iter().map(|(agent, _)| agent.local.get()).collect();
    assert_eq!(there, [100, 101], "and one that still runs");
    assert_eq!(team.row(100).parent, None);
    assert!(team.stored(1).is_none());
}

// ---- who sees it

#[test]
fn an_agent_sees_those_that_it_may_look_at() {
    let on = |n: u64, account: Option<&str>| {
        let account = account.map(|folder| Account { name: Line::new("work").unwrap(), folder: Place::new(folder).unwrap() });
        let new = new(n);
        New { known: Known { account, ..new.known }, ..new }
    };
    let mut team = Team::new();
    // 1 and 2 are two worktrees of one project. 3 is of another account, though both are called the same. 4 is another harness.
    team.is_made(1, 1, Level::Balanced, on(1, Some("/home/ada/.claude")));
    team.is_made(2, 1, Level::Balanced, on(2, Some("/home/ada/x/../.claude/")));
    team.is_made(3, 1, Level::Balanced, on(3, Some("/home/ada/.claude-work")));
    team.is_made(4, 1, Level::Balanced, New { harness: "codex".parse().unwrap(), ..on(4, Some("/home/ada/.codex")) });
    team.is_made(5, 5, Level::Balanced, on(5, Some("/home/ada/.claude")));
    team.desk.does(|cx| mute(cx, agent(2), true));
    assert_eq!(team.lists(1, None), [2, 4], "of its project, and not itself");
    assert_eq!(team.lists(1, Some(1)), [2, 4]);
    assert_eq!(team.looks_at(1, "agt_2").unwrap().muted, Some(true), "that one is muted is told, and it is there");
    assert_eq!(team.looks_at(1, "tab_4").unwrap().agent, agent(4));
    // One that is hidden, and one that was never there, can't be told apart.
    let [hidden, none, no_tab, no_parent] = ["agt_3", "agt_77", "tab_77", "parent"].map(|which| team.looks_at(1, which).unwrap_err());
    assert!([&none, &no_tab, &no_parent].iter().all(|other| **other == hidden), "{hidden:?} {none:?}");
    assert_eq!(team.looks_at(1, "agt_5").unwrap_err().code(), ErrorCode::OutOfReach);
    // The user sees all of them.
    team.desk.hears(&mut team.window);
    assert_eq!(team.window.views.views().agents.as_ref().unwrap().0.len(), 5);

    // Whoever sees farther sees the rest, but for the other account. In the view, too.
    team.desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    assert_eq!((team.lists(1, None), team.lists(1, Some(5))), (vec![2, 4, 5], vec![5]));
    let mut link = team.links.remove(&1).unwrap();
    team.desk.watch(&mut link, &[ViewName::Agents]);
    let seen: Vec<_> = link.views.views().agents.as_ref().unwrap().0.keys().map(|agent| agent.local.get()).collect();
    assert_eq!(seen, [1, 2, 4, 5]);

    // Atlas gets everywhere, and it isn't told of another account either.
    let role = AgentRole::Atlas;
    team.desk.does(|cx| {
        policy::begins(cx, agent(9), Origin::new(StartedBy::User { role, asked: None }, None, Confinement::None, true)).unwrap();
        comes(cx, agent(9), New { role, ..on(9, Some("/home/ada/.claude")) });
    });
    let atlas = team.desk.program(Token { caller: Caller::Agent { agent: agent(9), role }, gets: Gets::Nothing, tab: None, session: None, good: always() });
    team.links.insert(9, atlas);
    assert_eq!((team.lists(9, None), team.looks_at(9, "agt_3")), (vec![1, 2, 4, 5], Err(hidden)));
}

#[test]
fn atlas_is_shown_to_those_who_may_write_to_it() {
    for (level, sees) in [(Level::Strict, vec![2]), (Level::Balanced, vec![2, 9]), (Level::Free, vec![2, 9])] {
        let mut team = Team::new();
        team.is_made(1, 1, level, new(1));
        team.is_made(2, 1, level, new(2));
        team.is_made(9, 9, Level::Free, New { role: AgentRole::Atlas, ..new(9) });
        assert_eq!(team.lists(1, None), sees, "{level:?}");
        assert_eq!(team.looks_at(1, "atlas").unwrap().agent, agent(9), "whoever names it hears what it does");
    }
}

/// What `authority` decides by.
#[test]
fn what_a_command_is_about_is_looked_up_in_one_place() {
    use deckhand_protocol::authority::Is;
    let mut team = Team::new();
    team.starts(1, new(1));
    team.starts(2, child_of(1, 2, true));
    team.starts(3, new(3));
    team.reports(2, &[now(false, &["build"])]);
    team.reports(3, &[now(false, &[])]);
    team.desk.does(|cx| {
        taken_over(cx, agent(3));
        let who = |n| Caller::Agent { agent: agent(n), role: AgentRole::TabAgent };
        let look = |caller: &Caller, at: u64| {
            let see = See { model: cx.model, who: caller, client: None };
            let target = target(&see, agent(at));
            let Is::Agent { started, taken_over, .. } = target.is else { panic!("{target:?}") };
            (target.at, target.harmless, started, taken_over)
        };
        assert_eq!(look(&who(1), 2), (Reach::OwnSession, false, true, false), "something runs in it");
        assert_eq!(look(&who(2), 1), (Reach::OwnSession, false, false, false));
        assert_eq!(look(&who(1), 3), (Reach::AllLocal, true, false, true));
        assert_eq!(look(&who(3), 3).0, Reach::OwnSession);
        let one = who(1);
        let see = See { model: cx.model, who: &one, client: None };
        assert_eq!(goes_on(&see, agent(2), false).is, Is::NewAgent { beside: false, started: true, other_account: false });
        assert_eq!(goes_on(&see, agent(3), true).is, Is::NewAgent { beside: true, started: false, other_account: false });
    });
}

// ---- what it is told in return

#[test]
fn an_agent_hears_what_the_user_approves_of_when_its_conversation_begins() {
    let mut team = Team::new();
    team.is_made(1, 1, Level::Free, New { known: Known { title: title("The site", true), ..new(1).known }, ..new(1) });
    team.begins(1, 1);
    team.is_made(2, 2, Level::Free, new(2));
    team.begins(2, 2);
    let add = |text: &str, which| StandingApprovalAdd { project: ProjectId::here(1_u64), text: Line::new(text).unwrap(), which };
    team.desk.does(|cx| {
        use crate::engine::Handle;
        for approval in [add("Merge without asking.", OrAll::ALL), add("Tidy up.", OrAll::This(OneRole { role: AgentRole::Atlas }))] {
            drop(approval.run(cx).unwrap());
        }
    });
    let told = |reply: &ReportReply| reply.context.as_ref().map(|text| text.as_str().to_string());
    let first = team.reports(1, &[now(false, &[]), talks(ONE, Some(false))]);
    let context = told(&first).unwrap();
    assert!(context.contains("Merge without asking.") && !context.contains("Tidy up."), "{context}");
    assert_eq!(first.title.as_ref().unwrap().as_str(), "The site", "the user's own name for it goes to its harness");
    for (says, hears) in [(json!({ "fact": "compacted", "automatic": true }), true), (talks(ONE, Some(true)), true), (talks(ONE, None), false), (turn_begins(), false)] {
        assert_eq!(told(&team.reports(1, std::slice::from_ref(&says))), hears.then(|| context.clone()), "{says}");
    }
    let other = team.reports(2, &[now(false, &[]), talks(ONE, Some(false))]);
    assert_eq!((told(&other), other.title), (None, None), "of another project, and with a name that nobody chose");
}

/// What the user approves of is told whole or not at all, and the agent hears that there is more.
#[test]
fn there_is_room_for_some_of_what_the_user_approves_of() {
    let mut team = Team::new();
    team.is_made(1, 1, Level::Free, new(1));
    team.begins(1, 1);
    team.desk.does(|cx| {
        use crate::engine::Handle;
        for n in 0..20 {
            // (200 characters, of two units each)
            let text = Line::new(format!("{n:02}{}", "🛟".repeat(198))).unwrap();
            drop(StandingApprovalAdd { project: ProjectId::here(1_u64), text, which: OrAll::ALL }.run(cx).unwrap());
        }
    });
    let told = team.reports(1, &[now(false, &[]), talks(ONE, Some(false))]).context.unwrap().into_string();
    let whole = told.lines().filter(|line| line.starts_with("- ") && line.chars().count() == 202).count();
    assert!((7_500..=8_000).contains(&told.encode_utf16().count()), "{}", told.encode_utf16().count());
    assert!(told.lines().filter(|line| line.starts_with("- ")).count() == whole && told.ends_with(&format!("for {} more.)", 20 - whole)), "{whole} of 20");
}

/// Who says too much isn't heard, and whoever comes after it still is.
#[test]
fn what_is_told_at_the_start_has_a_measure() {
    struct Says(&'static str, usize);
    impl AtItsStart for Says {
        fn told(&self, _: &crate::model::Model, _: AgentId, room: usize) -> String {
            // (each character is two units)
            self.0.repeat(if self.1 == 0 { room / 2 } else { self.1 })
        }
    }
    let desk = Desk::new();
    let told = |all: &[&dyn AtItsStart]| report::put_together(desk.model(), agent(1), all).map(|text| text.into_string());
    assert_eq!(told(&[]), None);
    assert_eq!(told(&[&Says("a", 3), &Says("", 1), &Says("b", 2)]).unwrap(), "aaa\n\nbb");
    let all = told(&[&Says("a", 100), &Says("🛟", 7_000), &Says("🛟", 0), &Says("b", 1)]).unwrap();
    assert_eq!((all.encode_utf16().count(), all.starts_with("aaa"), all.ends_with("🛟")), (8_000, true, true));
}

/// Whoever waits for the user says so: also for a command of its own that they have to agree to.
#[test]
fn a_question_about_its_command_is_one_that_it_waits_for() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.desk.does(|cx| may(cx, 1, Level::Free, None));
    team.reports(1, &[now(true, &[])]);
    for yes in [true, false] {
        team.desk.does(|cx| cx.model[Probe].set("lost", "work"));
        team.desk.runs(team.links.get_mut(&1).unwrap(), "set a 1");
        let Heard::Asks(ask, ..) = team.desk.answer(team.links.get_mut(&1).unwrap()) else { panic!() };
        let ActivityState::NeedsUser(it) = team.row(1).activity else { panic!("{:?}", team.row(1).activity) };
        assert_eq!(it.ask, ask);
        let (ask, _, token) = team.desk.question(&mut team.window).unwrap();
        if yes {
            team.desk.asks(&mut team.window, deckhand_protocol::command::desk::ConfirmAccept { ask, token });
        } else {
            team.desk.asks(&mut team.window, deckhand_protocol::command::desk::ConfirmCancel { ask });
        }
        assert_eq!(team.desk.answer(&mut team.window), Heard::Done);
        assert_eq!(team.state(1), "working", "answered with {yes}");
        team.desk.hears(team.links.get_mut(&1).unwrap());
    }
    // The same for a question of a domain above: `ask_user`.
    team.desk.does(|cx| asked(cx, agent(1), NeedsUser { ask: "ask_900".parse().unwrap(), waits_for: None }));
    assert_eq!(team.state(1), "needs_user");
    team.desk.does(|cx| answered(cx, agent(1), "ask_900".parse().unwrap()));
    assert_eq!(team.state(1), "working");
}

#[test]
fn whoever_listens_hears_each_thing_once() {
    let mut team = Team::new();
    team.is_made(1, 1, Level::Free, new(1));
    let mut window = team.desk.window();
    let listen = EventsSubscribe { only: None, session: None, project: None, harness: None, since: None };
    team.desk.says(&window, &deckhand_protocol::message::ClientMessage::EventsSubscribe(listen));
    team.desk.hears(&mut window);
    team.begins(1, 1);
    let mut hears = |team: &mut Team| -> Vec<String> {
        let events = team.desk.hears(&mut window).into_iter().filter_map(|message| if let CoreMessage::Event(event) = message { Some(event.what) } else { None });
        let short = |what: Happened| match what {
            Happened::AgentChanged(it) => Some(format!("{} to {}", short(&it.from), short(&it.to))),
            Happened::TurnFinished(it) => Some(format!("turn {}", serde_json::to_value(it.how).unwrap().as_str().unwrap())),
            Happened::PromptSubmitted(it) => Some(format!("prompt {}", it.title.map_or(String::new(), |title| title.to_string()))),
            _ => None,
        };
        events.filter_map(short).collect()
    };
    assert_eq!(hears(&mut team), ["not_started to unknown"]);
    team.reports(1, &[now(false, &[])]);
    team.reports(1, &[turn_begins()]);
    assert_eq!(hears(&mut team), ["unknown to idle", "prompt Fix it.", "idle to working"]);
    team.reports(1, &[json!({ "fact": "context", "used": 1, "window": 2 })]);
    team.reports(1, &[turn_ends("question")]);
    team.reports(1, &[turn_ends("question")]);
    assert_eq!(hears(&mut team), ["turn question", "working to idle question"]);
}

/// A row that could not be stored takes with it all that would have followed from it.
#[test]
fn a_report_that_cant_be_stored_changes_nothing_and_can_come_again() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.starts(2, child_of(1, 2, false));
    team.reports(2, &[now(false, &[]), turn_begins()]);
    team.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    assert_eq!(team.tries(2, None, &[turn_ends("finished")]), Heard::Refused(ErrorCode::DiskFull));
    assert_eq!((team.state(2), team.told(1)), ("working".into(), vec![]));
    team.desk.there.0.borrow_mut().trouble = None;
    team.waits(5_000);
    assert_eq!(team.state(2), "working");
    team.reports(2, &[turn_ends("finished")]);
    assert_eq!(team.told(1), ["no 2 idle finished"]);
}

#[test]
fn somebody_whose_record_is_gone_reports_to_nobody() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.desk.does(|cx| {
        cx.model[Activity].agents.remove(&agent(1));
        cx.model[Activity].doing.remove(&agent(1));
        cx.model[Activity].queues.remove(&agent(1));
    });
    assert_eq!(team.tries(1, None, &[now(false, &[])]), Heard::Refused(ErrorCode::NotFound));
}

/// Whoever adds a limit names the test that shows what happens when it is full.
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::ENDED_AGENTS_KEPT_MAX => those_that_ended_are_kept_for_a_while_and_go_with_whoever_started_them,
        W::RESULT_BYTES_MAX => an_answer_has_so_much_of_a_result_and_says_where_the_rest_is,
        W::NEWS_WAITING_MAX => told::of_more_news_than_that_the_oldest_go_and_that_is_said,
        W::TASK_RESULT_BYTES_MAX => told::what_a_piece_promises_is_there,
        W::WATCHES_MAX => watched::an_agent_watches_so_many,
        W::NOTICES_MAX | W::NOTICE_POSTS_EVERY => super::notices::proofs::the_bell_holds_so_many_and_takes_one_post_in_so_long,
        W::FOR_USER_MAX => watched::nobody_waits_for_ever,
        W::RESULT_WAIT => a_result_on_its_way_is_waited_for_before_anybody_is_told_that_it_failed,
    }
};
