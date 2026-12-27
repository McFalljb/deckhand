//! What this domain promises: nobody is asked while nobody can see it, one account after the other; what is known is told with its age, and
//! never as another account's; and nobody elsewhere learns what this machine's accounts are.

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{Reporter, Seen},
    command::desk::{UsageRefresh, UsageSetSources},
    error::ErrorCode,
    id::AgentId,
    message::{ClientMessage, CoreMessage, Facts},
    number::Serial,
    text::{AccountName, HarnessId, Line, Wall},
    view::{UsageRow, UsageState, UsageView, ViewName},
};
use serde_json::{Value, json};

mod background;
mod footer;
mod heard;
mod limits;
mod pi;
mod sums;

use super::{Account, SignIn, Usage, accounts_are, is_limit_reached, testing::says};
use crate::{
    activity::{self, Known, New},
    engine::testing::{Desk, Ends, Heard, Someone, for_script},
    model::place::Place,
};

const MINUTE: Duration = Duration::from_secs(60);
/// When each test begins: noon of a day.
const NOON: i64 = (25 * 24 + 12) * 60 * 60 * 1000;

fn at(path: &str) -> Place {
    Place::new(path).unwrap()
}
fn id(harness: &str) -> HarnessId {
    HarnessId::new(harness).unwrap()
}
fn line(text: &str) -> Line {
    Line::new(text).unwrap()
}
/// `claude` is Claude Code's own, and `claude-work` is one that the user added. Its folder is `/home/ada/.claude-work`.
fn account(name: &str) -> Account {
    let (harness, added) = name.split_once('-').map_or((name, false), |(harness, _)| (harness, true));
    let home = at(&if name == "pi" { "/home/ada/.pi/agent".into() } else { format!("/home/ada/.{name}") });
    let of = SignIn { harness: id(harness), folder: added.then(|| home.clone()) };
    Account { of, name: Some(AccountName::new(name).unwrap()), home }
}
fn limit(percent: f64, resets_in: i64, minutes: u32) -> Value {
    json!({ "usedPercent": percent, "windowDurationMins": minutes, "resetsAt": (NOON / 1000) + resets_in })
}
/// What `codex app-server` prints. `who`: which account that is.
fn codex(home: &str, who: &str, limits: Value) -> Vec<Value> {
    let result = json!({ "accountId": who, "rateLimits": limits });
    vec![json!({ "id": 1, "result": { "codexHome": format!("/home/ada/.{home}") } }), json!({ "method": "news" }), json!({ "id": 2, "result": result })]
}
fn control(id: &str, response: &Value) -> Value {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": response } })
}
/// What `claude` prints. `limits`: its `rate_limits`.
fn claude(limits: &Value) -> Vec<Value> {
    let usage = json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": limits });
    vec![control("deckhand-usage-1", &json!({ "account": { "email": "ada@example.com", "subscriptionType": "max" } })), control("deckhand-usage-2", &usage)]
}

struct World {
    desk: Desk,
    window: Someone,
    /// A script of the user's, which reads what a page would show. (So nobody asks for the sake of that.)
    script: Someone,
}
impl World {
    fn new(accounts: &[&str]) -> Self {
        let mut desk = Desk::new();
        desk.there.0.borrow_mut().wall = NOON;
        let window = desk.window();
        let mut script = desk.program(for_script());
        desk.watch(&mut script, &[ViewName::Usage, ViewName::Settings]);
        let mut it = Self { desk, window, script };
        it.has(accounts);
        it
    }
    /// The same, and its window shows how much is used.
    fn shown(accounts: &[&str]) -> Self {
        let mut it = Self::new(accounts);
        it.shows(false, true);
        it
    }
    fn has(&mut self, accounts: &[&str]) {
        let accounts = accounts.iter().map(|name| account(name)).collect();
        self.desk.does(|cx| accounts_are(cx, accounts));
    }
    fn shows(&mut self, hidden: bool, usage: bool) {
        self.desk.says(&self.window, &facts(hidden, usage));
    }
    /// What the harness of this account prints from now on.
    fn prints(&self, account: &str, lines: &[Value]) {
        let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
        self.desk.there.0.borrow().files.put(says(account).path(), lines);
    }
    fn asked(&self) -> Vec<String> {
        let world = self.desk.there.0.borrow();
        let jobs = world.jobs.values().map(|job| format!("{job:?}"));
        jobs.filter_map(|job| Some(job.strip_prefix("Asks(")?.strip_suffix(')')?.to_owned())).collect()
    }
    /// And whoever is next is asked.
    #[track_caller]
    fn answers(&mut self, account: &str) {
        assert_eq!(self.asked(), [account], "one after the other");
        self.desk.works(&format!("Asks({account})"));
        self.later(Duration::ZERO);
    }
    fn later(&mut self, by: Duration) {
        self.desk.later(by);
    }
    /// An agent of this account, whose program runs.
    fn runs(&mut self, n: u64, name: &str) {
        let of = account(name);
        let account = of.of.folder.clone().map(|folder| activity::Account { name: line(name), folder });
        self.desk.does(|cx| {
            let new = activity::testing::new(n);
            activity::comes(cx, AgentId::here(n), New { harness: of.of.harness.clone(), reporter: Reporter::Hooks, known: Known { account, ..new.known }, ..new });
            activity::began(cx, AgentId::here(n), ChildKey::new(n).unwrap());
        });
    }
    /// By the clock that hooks go by, and not by the one on the wall.
    fn is_later(&self) {
        let mut world = self.desk.there.0.borrow_mut();
        (world.now, world.wall) = (world.now + 1, world.wall - 1);
    }
    fn hears(&mut self, n: u64, fact: Value) {
        let facts = vec![serde_json::from_value(fact).unwrap()];
        self.is_later();
        self.desk.does(|cx| {
            let began = Serial::new(cx.now().mono.0);
            activity::saw(cx, AgentId::here(n), ChildKey::new(n).unwrap(), Seen { began, conversation: None, facts }).unwrap();
        });
    }
    /// A tab's status line: the five hours, the week, and what else is in there.
    fn tells(&mut self, n: u64, five_hours: (f64, i64), more: Value) {
        let mut fact = json!({ "fact": "usage", "five_hour": { "percent": five_hours.0, "resets": NOON + five_hours.1 * 1000 } });
        fact.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.hears(n, fact);
    }
    fn view(&mut self) -> UsageView {
        self.desk.hears(&mut self.script);
        self.script.views.views().usage.as_ref().unwrap().clone()
    }
    fn row(&mut self, account: &str) -> UsageRow {
        let rows = self.view().rows;
        rows.into_iter().find(|row| row.account.as_ref().is_some_and(|it| it.as_str() == account)).expect("it has a row")
    }
    /// The limits of a row by their names: `5h 40`, or `5h ?`.
    fn limits(&mut self, account: &str) -> Vec<String> {
        let limits = self.row(account).limits.unwrap_or_default();
        limits.iter().map(|it| format!("{} {}", it.name, it.percent.map_or("?".into(), |share| share.to_string()))).collect()
    }
    fn is_reached(&mut self, name: &str) -> bool {
        let mut until = None;
        self.desk.does(|cx| until = is_limit_reached(cx.model, cx.now(), &account(name).of));
        until.is_some()
    }
    fn sets(&mut self, harness: &str, status_line: Option<bool>, background: Option<bool>) -> Heard {
        self.desk.asks(&mut self.window, UsageSetSources { harness: id(harness), status_line, background });
        self.desk.answer(&mut self.window)
    }
    fn refreshes(&mut self) {
        self.desk.asks(&mut self.window, UsageRefresh {});
    }
    /// What it came to.
    fn has_refreshed(&mut self) -> Vec<UsageRow> {
        match &mut self.desk.hears(&mut self.window)[..] {
            [CoreMessage::Result(_), CoreMessage::Finished(done)] => done.answer.clone().read::<UsageRefresh>().unwrap().items,
            other => panic!("{other:?}"),
        }
    }
    /// A core that was killed, and the next one with the same accounts.
    fn restarts(&mut self, accounts: &[&str]) {
        self.desk.restart(Ends::Killed);
        self.desk.comes_back(&mut self.window);
        self.desk.comes_back(&mut self.script);
        self.has(accounts);
    }
    /// The next time that this one is asked, it says this.
    #[track_caller]
    fn reads(&mut self, account: &str, says: &[Value]) {
        self.prints(account, says);
        self.later(Duration::ZERO);
        if self.asked().is_empty() {
            self.later(5 * MINUTE);
        }
        self.answers(account);
    }
}
fn facts(hidden: bool, usage: bool) -> ClientMessage {
    ClientMessage::Facts(Facts { focused: true, hidden, usage_visible: Some(usage), light: None, scale: None, fps: None })
}
fn seen_by(desk: &mut Desk, who: &mut Someone) -> UsageView {
    desk.watch(who, &[ViewName::Usage]);
    desk.hears(who);
    who.views.views().usage.as_ref().unwrap().clone()
}
