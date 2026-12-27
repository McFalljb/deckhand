//! A core for the tests here: this domain and those that it uses. In place of those above it somebody owns what a test starts, keeps what
//! one agent asked another, has a tab without an agent, and shows the user the bell.

use deckhand_protocol::{
    agent::{Reply, ReplyNews},
    authority::{Is, Target},
    command::{
        agents::AgentStop,
        desk::{Done, NoticeKind, NoticePost},
    },
    error::Refusal,
    id::{AgentId, MailId, TabId},
    policy::Reach,
    text::{Line, Text},
    view::{NotificationsView, ViewName, Views},
};

use crate::{
    activity::{self, Activity, AllAbove, Answer, Notice},
    engine::{
        Cx, Handle, Outcome,
        above::{self, ForEngine},
        command::commands,
        testing::{Cast, cast, probe::Probe},
    },
    launch::{self, Launches},
    model::{self, Domain, Model, rows::state},
    policy::{self, Policy},
    settings::Settings,
    terminal::Terminals,
    views::See,
};

static CAST: Cast = Cast {
    is_on: policy::testing::is_on,
    at_the_end: policy::testing::check_all,
    ..cast!(Settings, Policy, Terminals, Launches, Activity, Somebody; AllAbove::new(&[], &[], &[&Somebodys], &[&Somebodys]))
};
deckhand_engine::desk!(CAST);

// ---- whom an agent asked something, and who has the tabs

/// `live["tab_9"]` is a tab without an agent, like `working The shell`, and a line `agt_1 mail_3` in `live["owed"]` is a question of agent 1
/// that is still to be answered. With an answer behind it, that has come: `agt_1 mail_3 Yes`.
struct Somebodys;
impl activity::Tabs for Somebodys {
    fn look(&self, see: &See<'_>, tab: TabId) -> Option<activity::Tab> {
        let (mark, title) = see.model[Probe].live(&tab.to_string())?.split_once(' ').expect("a dot and a title");
        let is = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
        Some(activity::Tab { mark: serde_json::from_value(mark.into()).unwrap(), title: Line::new(title).unwrap(), target: Target::new(Reach::OwnSession, is) })
    }
}
impl activity::Answered for Somebodys {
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
/// Each with its answer, if that has come.
fn questions_of(model: &Model, agent: AgentId) -> impl Iterator<Item = (String, Option<String>)> {
    let all = model[Probe].live("owed").unwrap_or_default().to_string();
    let its: Vec<_> =
        all.lines().filter_map(|line| line.strip_prefix(&format!("{agent} "))).map(|line| line.split_once(' ').map_or((line.into(), None), |(mail, said)| (mail.into(), Some(said.into())))).collect();
    its.into_iter()
}

// ---- who owns programs, and hears of agents and of the bell

state! {
    /// What it hears is in `Probe`: `live["rang"]` has the kind of each notice, and `live["untold"]` the agent that has something to be told.
    pub struct Somebody {}
}
#[allow(dead_code, reason = "it tells nothing")]
pub enum News {}
impl Domain for Somebody {
    /// The bell is for the user alone: whom else an entry is for, `toolset` knows.
    const FOR_ENGINE: ForEngine = ForEngine::Bell(above::Bell {
        shows: |see, _, _| {
            let is_user = see.who.is_user();
            Box::new(move |_| is_user)
        },
    });
    commands! { AgentStop NoticePost }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        if view == ViewName::Notifications {
            let rows: Vec<_> = activity::bell(see).filter(|_| see.who.is_user()).collect();
            into.notifications = Some(NotificationsView { unread: (rows.iter().filter(|row| !row.read).count() as u32).into(), rows });
        }
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(news) = news.of() {
            launch::testing::launched(cx, news, |_, _| false);
        }
        match news.of() {
            Some(activity::News::Rang { notice, again, .. }) => cx.model[Probe].adds("rang", &format!("{:?}{}", notice.kind, if *again { " again" } else { "" })),
            Some(activity::News::Untold(agent)) => cx.model[Probe].set_live("untold", &agent.to_string()),
            _ => {}
        }
    }
}
/// It only names one: who hears of that is shown with it.
impl Handle<Somebody> for AgentStop {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        activity::find(&cx.see(), self.agent).map(|agent| activity::target(&cx.see(), agent))
    }
    fn run(self, _: &mut Cx<'_>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Handle<Somebody> for NoticePost {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        activity::posted(cx, Notice { session: self.session, ..Notice::new(NoticeKind::Finished, self.title.as_str()) })?;
        Ok(Done {}.into())
    }
}
