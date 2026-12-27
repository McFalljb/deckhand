//! What the domains do for a script of the tests (`engine::testing::probe`), and whoever owns programs there.

use deckhand_protocol::{
    agent::{Reply, ReplyNews},
    authority::{Is, Target},
    command::{
        Command,
        desk::{Done, NoticeKind},
        library::LedgerKind,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId, TabId},
    policy::Reach,
    text::{Line, Text},
    view::{ViewName, Views},
};
use std::time::Duration;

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
    launch::{
        Owner,
        testing::{launched, starts},
    },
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
pub use crate::{
    engine::testing::probe::*,
    launch::testing::{AGENT, closes, gone, launch, owner, plan, spec},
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
            let is_an_agents = |model: &Model, whose: &Owner| match whose {
                Owner::Tab(tab) => model[Sessions].tab(*tab).is_ok_and(|tab| tab.agent.is_some()),
                Owner::Agent(agent) => model[Sessions].has_child(*agent),
                _ => false,
            };
            launched(cx, news, is_an_agents);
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
            ledger::chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), what, None, |_| a_script(&format!("choose {} {before}", two().0)));
        }
        "start" => return Word::Ends(starts(cx, with)),
        // (`change /w/a:x>y & /w/n~old>new`: see `parts`. With `purge` nothing of it is kept)
        "change" | "purge" if with.contains("=>") => return Word::Ends(cx.wait(on::work(Sees(with.into())), Changes { what: format!("{what} {with}"), rest: rest.into() })),
        "change" | "purge" => return Word::Ends(changes(cx, what == "change", with, vec![], rest)),
        _ => return Word::Unknown,
    }
    Word::Said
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
