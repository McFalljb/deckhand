//! What an agent asks its user and shows them, by what the two are told: agent 1 with its integration, and the user's window.

pub(crate) mod items;
pub(crate) mod messages;
pub(crate) mod panels;

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    agent::{Integration, IntegrationAbility},
    command::Command,
    error::{ErrorCode, Refusal},
    hello::IntegrationHello,
    id::{AgentId, SessionId, TabId},
    message::{ClientMessage, CoreMessage, Final, Finally, NewsSeen, ResultMessage, Said},
    number::Count,
    policy::Level,
    view::{AgentTab, TabShows, ViewName},
};
use serde_json::{Value, json};

use crate::{
    activity,
    engine::{
        Cx,
        io::Peer,
        testing::{ALL, Cast, Desk, Ends, Heard, Someone, always, for_agent, probe::Word, program, setup},
        tokens::{self, Token},
    },
    model::place::Words,
    sessions::{self, Kind, Tab},
};

/// All domains, and a script can show a file for a press as `file.show` will: `opens PRESS TAB`.
static CAST: Cast = Cast { says, ..ALL };
fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
    if what != "opens" {
        return crate::probe::says(cx, what, with, rest);
    }
    let (press, file) = with.split_once(' ').unwrap();
    super::opens(cx, serde_json::from_str(press).unwrap(), file.parse().unwrap()).map_or_else(|why| Word::Ends(Err(why)), |()| Word::Said)
}

const ABILITIES: [IntegrationAbility; 2] = [IntegrationAbility::Notices, IntegrationAbility::Panels];

struct Team {
    desk: Desk,
    window: Someone,
    /// The integration of agent 1.
    link: Someone,
    child: u64,
    /// The number of the last news that it was given, whether it has said that it showed that or not.
    had: Option<Count>,
}
fn agent(n: u64) -> AgentId {
    AgentId::here(n)
}
fn tab(n: u64) -> TabId {
    TabId::here(n)
}
fn token(n: u64) -> Token {
    Token { tab: Some(tab(n)), session: Some(SessionId::here(n)), ..for_agent(n) }
}
/// A command as it comes over the wire.
fn command(name: &str, args: Value) -> Command {
    let mut it = args;
    it["type"] = name.into();
    serde_json::from_value(it).unwrap()
}
impl Team {
    fn new() -> Self {
        let mut desk = Desk::of(setup(), &CAST);
        has_an_agent(&mut desk, 1);
        let window = looks(&mut desk);
        let link = integration(&mut desk, 1, &ABILITIES);
        let mut team = Self { desk, window, link, child: 1, had: None };
        team.begins();
        team
    }
    /// Its program runs, and its integration says how everything is.
    fn begins(&mut self) {
        let child = ChildKey::new(self.child).unwrap();
        self.child += 1;
        self.desk.does(|cx| activity::began(cx, agent(1), child));
        self.reports(json!([{ "fact": "now", "turn": false, "running": [], "dialogs": [] }]), None);
    }
    fn reports(&mut self, facts: Value, conversation: Option<Value>) {
        self.desk.later(Duration::from_millis(5));
        let mut it = json!({ "facts": facts });
        if let Some(conversation) = conversation {
            it["conversation"] = conversation;
        }
        self.desk.asks(&mut self.link, command("agent.report", it));
    }
    fn turn(&mut self, begins: bool) {
        self.reports(if begins { json!([{ "fact": "turn_began" }]) } else { json!([{ "fact": "turn_ended", "how": "finished" }]) }, None);
    }
    /// It is here in the tree of its conversation.
    fn is_at(&mut self, position: &str) {
        self.reports(json!([]), Some(json!({ "conversation": "conv_one", "position": position })));
    }
    /// What it was given over its link since, by the answer in it: the revision of the question, and what was chosen and written.
    fn given(&mut self) -> Vec<(u64, String)> {
        self.desk.later(Duration::ZERO);
        let news: Vec<_> = self.desk.hears(&mut self.link).into_iter().filter_map(|it| if let CoreMessage::News(it) = it { Some(it.news) } else { None }).flatten().collect();
        self.had = news.last().map(|last| last.seq).or(self.had);
        let answer = |it: &deckhand_protocol::agent::News| {
            let it = serde_json::to_value(&it.news).unwrap();
            assert_eq!(it["kind"], "action_item", "{it}");
            (it["item"]["rev"].as_u64().unwrap(), answer_in(&it["item"]))
        };
        news.iter().map(answer).collect()
    }
    /// It says that it has shown all that it was given.
    fn has_shown(&mut self) {
        if let Some(seq) = self.had {
            self.desk.says(&self.link, &ClientMessage::NewsSeen(NewsSeen { seq }));
        }
    }
    /// The two at once, until nothing more comes.
    fn told(&mut self) -> Vec<(u64, String)> {
        let mut all = vec![];
        loop {
            let news = self.given();
            if news.is_empty() {
                return all;
            }
            all.extend(news);
            self.has_shown();
        }
    }
    fn agent(&mut self, name: &str, args: Value) -> Result<Value, Refusal> {
        said(&mut self.desk, &mut self.link, command(name, args))
    }
    fn user(&mut self, name: &str, args: Value) -> Result<Value, Refusal> {
        said(&mut self.desk, &mut self.window, command(name, args))
    }
    /// Its tab, as this one sees it.
    fn seen_by(&mut self, who: &mut Someone) -> AgentTab {
        self.desk.hears(who);
        let TabShows::Agent(it) = &who.views.views().tabs.as_ref().unwrap().0[&tab(1)].shows else { panic!("an agent's") };
        it.clone()
    }
    fn shown(&mut self) -> AgentTab {
        let mut window = self.window.clone();
        let shown = self.seen_by(&mut window);
        self.window = window;
        shown
    }
    /// The next core, and all are there again.
    fn again(&mut self, how: Ends) {
        self.desk.restart(how);
        self.window = looks(&mut self.desk);
        self.link = integration(&mut self.desk, 1, &ABILITIES);
        self.desk.does(|cx| activity::again(cx, agent(1), activity::testing::new(1).known, false));
        self.begins();
    }
}
/// What stands in an item as its answer: `SQLite, Postgres + "own words"`.
fn answer_in(item: &Value) -> String {
    let state = &item["state"];
    let chosen: Vec<_> = state["chosen"].as_array().into_iter().flatten().map(|it| it.as_str().unwrap()).collect();
    format!("{}{}", chosen.join(", "), state["text"].as_str().map_or(String::new(), |text| format!(" + {text:?}")))
}
fn looks(desk: &mut Desk) -> Someone {
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Tabs, ViewName::Confirmations]);
    window
}
/// An agent of the user's in a tab.
pub(crate) fn has_an_agent(desk: &mut Desk, n: u64) {
    desk.may(n, Level::Free, None);
    desk.does(|cx| {
        activity::comes(cx, agent(n), activity::testing::new(n));
        sessions::put(cx, tab(100 + n), SessionId::here(n), "sh", None);
        let its = serde_json::from_value(json!({ "agent": agent(n) })).unwrap();
        let row = Tab { session: SessionId::here(n), title: Words::new("an agent"), child: None, kind: Kind::Agent, stays: false, agent: Some(its) };
        let to = sessions::To::Side(sessions::Side::Main);
        sessions::change(cx, SessionId::here(n), sessions::Change::New { tab: tab(n), row, to, front: sessions::Front::Behind, preview: false }).unwrap();
    });
}
pub(crate) fn integration(desk: &mut Desk, n: u64, abilities: &[IntegrationAbility]) -> Someone {
    let mut given = None;
    desk.does(|cx| given = Some(tokens::give(cx, Token { good: always(), ..token(n) })));
    let integration = Integration { harness: "pi".parse().unwrap(), version: "1".parse().unwrap(), tools: vec![], abilities: abilities.to_vec(), failed: None };
    let hello = IntegrationHello { token: given.expect("just given"), integration };
    desk.opens(Peer::Program { line: vec![program(201)], ours: None }, deckhand_protocol::hello::Client::Integration(hello)).unwrap()
}
fn said(desk: &mut Desk, who: &mut Someone, command: Command) -> Result<Value, Refusal> {
    // (what came before that is still there for whoever looks)
    let before = desk.hears(who);
    assert!(before.iter().all(|it| !matches!(it, CoreMessage::News(_))), "news that no test has looked at: {before:?}");
    desk.asks(who, command);
    let all = desk.hears(who);
    let answer = all.into_iter().find_map(|it| if let CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) = it { Some(answer) } else { None });
    match answer.expect("it is answered at once") {
        Final::Refused(it) => Err(it.refusal),
        Final::Ok(it) => Ok(serde_json::to_value(&it).unwrap()["reply"].clone()),
    }
}
fn code<T: std::fmt::Debug>(of: Result<T, Refusal>) -> ErrorCode {
    of.unwrap_err().code()
}
