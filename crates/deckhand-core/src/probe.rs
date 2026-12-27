//! What the domains do for a script of the tests (`engine::testing::probe`), and whoever owns programs there.

use deckhand_protocol::{
    agent::{Reply, ReplyNews},
    authority::{Is, Target},
    command::{Command, desk::NoticeKind},
    id::{AgentId, MailId, TabId},
    policy::Reach,
    text::{Line, Text},
    view::{ViewName, Views},
};

use crate::{
    activity::{self, Answer},
    engine::{self, Cx, command::AnyCommand},
    harness,
    launch::{
        Owner,
        testing::{launched, starts},
    },
    ledger, memory,
    model::{Domain, Model, News as AnyNews, rows::state},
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
    match what {
        "bell" => activity::post(cx, NoticeKind::Finished, with, None),
        "start" => return Word::Ends(starts(cx, with)),
        _ => return ledger::testing::says(cx, what, with, rest),
    }
    Word::Said
}
