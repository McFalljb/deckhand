//! What the domains do for a script of the tests (`engine::testing::probe`), and whoever owns programs there.

use std::collections::BTreeMap;

use deckhand_holder_wire::{ChildKey, launch::Role};
use deckhand_protocol::{
    agent::{Reply, ReplyNews},
    authority::{Is, Target},
    caller::Placement,
    command::{
        Command,
        desk::{Done, NoticeKind},
        library::LedgerKind,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId, ServiceId, SessionId, TabId},
    policy::Reach,
    text::{Line, Text},
    view::{ViewName, Views},
};
use std::time::Duration;

pub use crate::engine::testing::probe::*;
use crate::{
    activity::{self, Answer},
    engine::{
        self, Cx, Outcome, Step,
        command::AnyCommand,
        io::{
            Effect, Outside, Pool, Work,
            files::{Found, Item, Last, New, NewFile, NewFolder},
        },
        on,
    },
    harness,
    launch::{self, Env, For, LaunchPlan, Launches, Speaker, Speaks, Spec},
    ledger, memory,
    model::{
        Domain, Model, News as AnyNews,
        place::{Place, Way, Words},
        rows::state,
    },
    sessions::Sessions,
    settings, tables, terminal,
    views::See,
};

state! {
    /// It hears the domains for the scripts, and what they own is in `Probe`.
    pub struct Owners {}
}
pub enum News {}
impl Domain for Owners {
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        if let Some(news) = news.of::<terminal::News>() {
            cx.model[Probe].adds("holder", &format!("{news:?}"));
        }
        if let Some(news) = news.of() {
            launched(cx, news);
        }
        if let Some(news) = news.of::<ledger::News>() {
            cx.model[Probe].adds("ledger", &format!("{news:?}"));
        }
        if let Some(news) = news.of::<memory::News>() {
            cx.model[Probe].adds("memory", &format!("{news:?}"));
        }
        let listens = cx.model[Probe].row("listens").is_some();
        if let Some(news) = news.of::<settings::News>().filter(|_| listens) {
            cx.model[Probe].adds("settings", &format!("{news:?}"));
        }
        match news.of() {
            Some(activity::News::Rang { notice, again, .. }) if listens => cx.model[Probe].adds("rang", &format!("{:?}{}", notice.kind, if *again { " again" } else { "" })),
            Some(activity::News::Untold(agent)) => cx.model[Probe].set_live("untold", &agent.to_string()),
            _ => {}
        }
        if let Some(harness::News::Composed { held, how }) = news.of() {
            cx.model[Probe].adds("composed", &format!("{} {how:?}", held.1));
        }
    }
}
/// What was said of texts for an agent's terminal, each by its number.
#[cfg(test)]
pub fn composed(model: &Model) -> Vec<(u64, harness::How)> {
    use harness::How::{Dropped, Taken, Unsure};
    let how = |how: &str| [Taken, Dropped, Unsure].into_iter().find(|it| format!("{it:?}") == how).expect("one of them");
    model[Probe].live("composed").unwrap_or_default().lines().map(|line| line.split_once(' ').map(|(n, is)| (n.parse().unwrap(), how(is))).unwrap()).collect()
}
/// Whose program the row `child.2`, `child.agent-3` or `child.u/web` names: that of tab 2, of agent 3 without a tab, or of a service.
pub fn owner(row: &str) -> launch::Owner {
    let (_, whose) = row.split_once('.').expect("a kind and an owner");
    if let Some(agent) = whose.strip_prefix("agent-") {
        return launch::Owner::Agent(AgentId::here(agent.parse::<u64>().unwrap()));
    }
    whose.parse::<u64>().map_or_else(|_| launch::Owner::Service(ServiceId::named(whose).unwrap()), |tab| launch::Owner::Tab(TabId::here(tab)))
}
/// Whose agent a script starts.
pub const AGENT: u64 = 7;
pub fn spec() -> Spec {
    let place = |path: &str| Place::new(path).unwrap();
    Spec { program: place("/home/ada/bin/pi"), args: vec!["--key".into(), "an argument's secret".into()], folder: place("/w/site"), env: Env { is_for: For::User, sets: BTreeMap::new() } }
}
pub fn plan(speaker: Speaker) -> LaunchPlan {
    let speaks = Speaks { speaker, tab: Some(TabId::here(1)), session: Some(SessionId::here(1)) };
    LaunchPlan { spec: spec(), role: Role::Stdio, placement: Placement::Host, speaks: Some(speaks) }
}
/// `child.2`: tab 2 has a program from now on. `next.2`: it has another as soon as that runs. `child.u/web`: a service has it.
pub fn launch(cx: &mut Cx<'_>, row: &str, plan: LaunchPlan) -> Result<ChildKey, Refusal> {
    let child = launch::start(cx, owner(row), plan)?;
    cx.model[Probe].set(row, &child.get().to_string());
    Ok(child)
}
/// Whoever has a program here doesn't want it any more: `child.2`. Whether there was one.
pub fn closes(cx: &mut Cx<'_>, row: &str) -> bool {
    let Some(child) = cx.model[Probe].takes(row) else { return false };
    launch::let_go(cx, ChildKey::new(child.parse().unwrap()).unwrap());
    true
}
/// Of whom this core has said that there is no program any more.
pub fn gone(model: &Model) -> impl Iterator<Item = ChildKey> {
    model[Probe].live("gone").unwrap_or_default().lines().map(|child| ChildKey::new(child.parse().unwrap()).unwrap())
}
/// It owns programs. A row `child.2` is the key of the one that tab 2 has, and `next.2` of one that takes its place once it runs,
/// and only then. With a row `keeps` a tab stays when its program is over. Else both go, as with a service. `live["launched"]` is
/// all that was heard, and `live["gone"]` of which there is no program any more.
fn launched(cx: &mut Cx<'_>, news: &launch::News) {
    use launch::News as L;
    let nobody_knows = || Refusal::new(ErrorCode::Interrupted, "Nobody can tell how it went.");
    let (child, whose, how, came) = match news {
        L::Runs { child, owner, program } => (*child, owner, format!("runs {} {}", program.pid, program.started), Ok(())),
        L::Failed { child, owner, why } => (*child, owner, format!("failed {}", why.code()), Err(why.clone())),
        L::Over { child, owner, exit } => (*child, owner, format!("over {exit:?}"), Err(nobody_knows())),
        L::Gone(child) => {
            assert_eq!(launch::may_run(cx.model, *child), launch::MayRun::No, "it is gone, they say");
            let before = cx.model[Probe].live("gone").map_or(String::new(), |all| format!("{all}\n"));
            return cx.model[Probe].set_live("gone", &format!("{before}{}", child.get()));
        }
    };
    let before = cx.model[Probe].live("launched").map_or(String::new(), |all| format!("{all}\n"));
    cx.model[Probe].set_live("launched", &format!("{before}{} {how}", child.get()));
    cx.end(&came, |step: &Started| step.0 == child);

    let rows = cx.model[Probe].rows();
    let has = |(name, row): &(&String, &String)| (name.starts_with("child.") || name.starts_with("next.")) && **row == child.get().to_string();
    let Some(name) = rows.iter().find(has).map(|(name, _)| name.clone()) else {
        // (what the news before this one said had it let go of, or it is one of `sessions`)
        let is_an_agents = matches!(whose, launch::Owner::Tab(tab) if cx.model[Sessions].tab(*tab).is_ok_and(|tab| tab.agent.is_some()));
        return assert!(is_an_agents || cx.model[Launches].get(child).is_none(), "nobody has it, and it isn't let go of");
    };
    assert_eq!(*whose, owner(&name), "news of {name} for somebody else");
    let goes = match (news, name.strip_prefix("next.")) {
        (L::Runs { .. }, Some(tab)) => rows.insert(format!("child.{tab}"), child.get().to_string()).map(|old| ChildKey::new(old.parse().unwrap()).unwrap()),
        (L::Runs { .. }, None) => return,
        (L::Over { .. }, None) if rows.get(&"keeps".into()).is_some() => return,
        (L::Over { .. }, _) => Some(child),
        (L::Failed { .. } | L::Gone(_), _) => None,
    };
    rows.remove(&name);
    goes.into_iter().for_each(|child| launch::let_go(cx, child));
}
/// Whoever wants to hear how a start went: `start child.1`.
#[derive(Debug, Clone, PartialEq)]
struct Started(ChildKey);
impl Step for Started {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came??;
        Ok(Done {}.into())
    }
}
/// The same for a change of files that a script can't say.
pub fn begin_to_change(cx: &mut Cx<'_>, change: ledger::Change, then: &str) -> Result<(), Refusal> {
    let on = ledger::change(cx, change)?;
    cx.begin(on, Rest::new(then))
}
/// Each with its answer, if that has come.
fn questions_of(model: &Model, agent: AgentId) -> impl Iterator<Item = (String, Option<String>)> {
    let all = model[Probe].live("owed").unwrap_or_default().to_string();
    let its: Vec<_> =
        all.lines().filter_map(|line| line.strip_prefix(&format!("{agent} "))).map(|line| line.split_once(' ').map_or((line.into(), None), |(mail, said)| (mail.into(), Some(said.into())))).collect();
    its.into_iter()
}
/// The domains that stand above `activity`: `live["tab_9"]` is a tab without an agent, like `working The shell`, and a line `agt_1 mail_3`
/// in `live["owed"]` is a question of agent 1 that is still to be answered. With an answer behind it, that has come: `agt_1 mail_3 Yes`.
pub struct Above;
impl activity::Tabs for Above {
    fn look(&self, see: &See<'_>, tab: TabId) -> Option<activity::Tab> {
        let (mark, title) = see.model[Probe].live(&tab.to_string())?.split_once(' ').expect("a dot and a title");
        let is = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
        Some(activity::Tab { mark: serde_json::from_value(mark.into()).unwrap(), title: Line::new(title).unwrap(), target: Target::new(Reach::OwnSession, is) })
    }
}
impl activity::Answered for Above {
    fn answer(&self, model: &Model, agent: AgentId, to: &MailId) -> Answer {
        let its = questions_of(model, agent).find(|(mail, _)| *mail == to.to_string());
        its.map_or(Answer::NotYours, |(_, said)| match said {
            None => Answer::ToCome,
            Some(said) => Answer::Over(ReplyNews { mail: *to, from: agent, reply: Reply::Text(Text::new(said).unwrap()) }),
        })
    }
    fn is_owed(&self, model: &Model, agent: AgentId) -> bool {
        questions_of(model, agent).any(|(_, said)| said.is_none())
    }
}

/// One view is there or isn't, and `engine::stand_in` shows its own.
pub fn comes_or_goes(view: ViewName, see: &See<'_>, into: &mut Views) {
    engine::stand_in::shows(view, see, into);
    engine::testing::probe::comes_or_goes(view, see, into);
}

/// Every command as it is, but for those that are a script.
pub(crate) fn handlers(command: &Command) -> Box<dyn AnyCommand + '_> {
    is_a_script(command).map_or_else(|| tables::handlers(command), |it| it as _)
}
/// The words of a script that are about a domain.
pub fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
    let two = || with.split_once(' ').unwrap_or((with, ""));
    match what {
        "bell" => activity::post(cx, NoticeKind::Finished, with, None),
        // (something that is only in the store, and that an undo sets back)
        "choose" => {
            let before = cx.model[Probe].row(two().0).unwrap_or("-").to_string();
            cx.model[Probe].set(two().0, two().1);
            let what = Line::new(two().0).unwrap();
            ledger::chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), what, a_script(&format!("choose {} {before}", two().0)));
        }
        "start" => return Word::Ends(starts(cx, with)),
        // (`change /w/a:x>y & /w/n~old>new`: see `parts`. With `purge` nothing of it is kept)
        "change" | "purge" if with.contains("=>") => return Word::Ends(cx.wait(on::work(Sees(with.into())), Changes { what: format!("{what} {with}"), rest: rest.into() })),
        "change" | "purge" => return Word::Ends(changes(cx, what == "change", with, vec![], rest)),
        _ => return Word::Unknown,
    }
    Word::Said
}
fn starts(cx: &mut Cx<'_>, row: &str) -> Outcome<Done> {
    // (whose it is stands in its arguments, for whoever looks at what the holder is told)
    let mut plan = plan(Speaker::Agent(AgentId::here(AGENT)));
    plan.spec.args.push(row.into());
    let child = launch(cx, row, plan)?;
    cx.wait(on::word(launch::WAIT), Started(child))
}
/// What a script wants changed, in parts with ` & ` between them. `/w/a:x>y`: a file that says x is to say y, where `-` is nothing and
/// `{a=x,b/c=y}` a folder with these files. `/w/n~x>y`: one line of a file. `/w/a=>/w/b`: it moves, as somebody `saw` it.
fn parts(text: &str, saw: Vec<Item>) -> Vec<ledger::Part> {
    let place = |path: &str| Place::new(path).unwrap();
    let line = |text: &str| (text != "-").then(|| text.as_bytes().into());
    let mut saw = saw.into_iter();
    let part = |part: &str| {
        if let Some((_, to)) = part.split_once("=>") {
            return ledger::Part::Move { item: saw.next().expect("it was looked at"), to: place(to) };
        }
        let (what, to) = part.split_once('>').expect("what it is to be");
        if let Some((at, was)) = what.split_once(':') {
            let was = new(was).map_or(ledger::Image::Nothing, |new| ledger::Image::of_new(&new));
            return ledger::Part::Whole { at: place(at), was, to: new(to) };
        }
        let (at, was) = what.split_once('~').expect("a kind of part");
        ledger::Part::Line { at: place(at), was: line(was), to: line(to) }
    };
    text.split(" & ").map(part).collect()
}
fn new(text: &str) -> Option<New> {
    let file = |text: &str| NewFile { text: text.as_bytes().into(), mode: 0o644 };
    let all = text.strip_prefix('{').and_then(|all| all.strip_suffix('}'));
    let files = |all: &str| all.split(',').filter_map(|one| one.split_once('=')).map(|(way, text)| (Way::new(way).unwrap(), file(text))).collect();
    match (text, all) {
        ("-", _) => None,
        (_, Some(all)) => Some(New::Folder(NewFolder { mode: 0o755, files: files(all) })),
        _ => Some(New::File(file(text))),
    }
}
/// The rest of a script that changes files. The row `kind` says what they are.
fn changes(cx: &mut Cx<'_>, is_kept: bool, text: &str, saw: Vec<Item>, rest: &str) -> Outcome<Done> {
    let kind = if cx.model[Probe].row("kind") == Some("settings") { LedgerKind::Settings } else { LedgerKind::Skill };
    let (action, summary) = (Line::new("saved").unwrap(), Some(Words::new(text)));
    let on = ledger::change(cx, ledger::Change { kind, action, summary, why: None, parts: parts(text, saw), is_kept })?;
    go_on(cx, on, rest)
}
#[derive(Debug, Clone, PartialEq)]
struct Changes {
    what: String,
    rest: String,
}
impl Step for Changes {
    type Came = Vec<Item>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Item>, Refusal>) -> Outcome<Done> {
        let (how, text) = self.what.split_once(' ').expect("it has parts");
        changes(cx, how == "change", text, came?, &self.rest)
    }
}
/// What is to move, as it is now.
#[derive(Debug, PartialEq)]
struct Sees(String);
impl Work for Sees {
    type Made = Vec<Item>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<Item>, Refusal> {
        let mut seen = vec![];
        for (from, _) in self.0.split(" & ").filter_map(|part| part.split_once("=>")) {
            let Found { real, is } = outside.files().at(&Place::new(from).unwrap(), Last::Itself)?;
            seen.push(Item { at: real, is: is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Nothing is there to be moved."))? });
        }
        Ok(seen)
    }
}
