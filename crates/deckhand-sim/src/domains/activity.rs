//! `deckhand_core::activity`: the bell (who posts, who reads, and what each bell shows), and what an agent is told. For that `AGENT` is a
//! command line of an agent whose harness has hooks. It keeps its own list of what happened and what came.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_core::activity::{self, Known, New, Voice};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Reporter,
    agent::{News, NewsItem},
    caller::{AgentRole, Placement},
    command::{
        Command,
        agents::{AgentReport, Wait},
        desk::{NoticeKind, NoticeMarkRead},
    },
    error::ErrorCode,
    id::AgentId,
    message::{ClientMessage, Final, NewsSeen},
    number::{Count, Serial},
    view::ViewName,
    which::{NoticesOf, OrAll},
};
use serde_json::json;

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::{AGENT, Run},
};

#[derive(Default)]
pub struct Activity {
    /// The number of each thing that happened and was stored: it stands in the title.
    happened: BTreeSet<u64>,
    all: u64,
    /// What came, by the numbers that Deckhand gave it.
    came: BTreeMap<u64, u64>,
    /// The last number that came, and that nobody has confirmed.
    unconfirmed: Option<u64>,
    /// The requests that can bring some, and whose answer nobody has looked at.
    asked: Vec<usize>,
    /// How often a core began with less than there was. Then a number can be another thing's.
    lost: u64,
}
impl Lane for Activity {
    const STEPS: &[Step<Self>] = &[
        ("rings", 5, Self::rings),
        ("is_read", 5, Self::is_read),
        ("happens", 10, Self::happens),
        ("is_taken_back", 2, Self::is_taken_back),
        ("reports", 8, Self::reports),
        ("waits", 8, Self::waits),
        ("confirms", 6, Self::confirms),
        ("is_spoken_with", 5, Self::is_spoken_with),
        ("goes_on", 1, Self::goes_on),
    ];
    const SOMETIMES: &[&str] =
        &["news came with a `wait`", "news came with a report", "the same news came again", "a `wait` was over without any", "news couldn't be shown", "only the first of some news was shown"];

    fn always(&mut self, run: &mut Run) {
        if self.lost != run.lost {
            // (what it was told by that store can go from there at any time)
            let (happened, came) = (there(run).into_iter().map(|(_, n)| n).collect(), rows_that_are(run, "shown").into_iter().collect());
            *self = Self { happened, came, all: self.all, lost: run.lost, ..Self::default() };
        }
        let over: Vec<_> = self.asked.extract_if(.., |n| run.judge.book[*n].is_heard).collect();
        for n in over {
            let asked = &run.judge.book[n];
            let Some(end @ Final::Ok(_)) = asked.end.clone() else { continue };
            let (news, with) = match asked.command {
                Command::Wait(_) => (end.read::<Wait>().expect("its own reply").news, "news came with a `wait`"),
                _ => (end.read::<AgentReport>().expect("its own reply").news.unwrap_or_default(), "news came with a report"),
            };
            match news.last() {
                Some(last) => self.unconfirmed = Some(last.seq.get()),
                None if with.contains("wait") => run.reached("a `wait` was over without any"),
                None => continue,
            }
            if !news.is_empty() {
                run.reached(with);
            }
            numbers(&news).for_each(|(seq, n)| self.comes(run, seq, n));
        }
    }
    /// Whoever has a bell sees what the disk has: all of it, newest first. And whatever happened came to its agent, or is there for it.
    fn at_rest(&mut self, run: &mut Run) {
        let stored = run.rows("notices");
        let unread = stored.values().filter(|row| row["read"] == false).count();
        for (who, views) in run.who_see(ViewName::Notifications) {
            let bell = views.notifications.as_ref().expect("they asked for it");
            assert_eq!((bell.rows.len(), bell.unread.get()), (stored.len(), unread as u64), "{who} has another bell than the disk");
        }
        let there = there(run);
        for n in &self.happened {
            assert!(self.came.values().any(|it| it == n) || there.iter().any(|(_, it)| it == n), "{n} happened, and its agent is never told");
        }
        there.into_iter().for_each(|(seq, n)| self.has_one_number(seq, n));
    }
}

// ---- the bell
impl Activity {
    /// Once, or so often that a slow reader's link has no room for the next.
    fn rings(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let many = dice.one_of([1, 1, 2, 9])?;
        (0..many).for_each(|_| run.does(|cx| activity::post(cx, NoticeKind::Finished, "Done", None)));
        Some(())
    }
    /// Of the notices that they see, which can be old ones by now.
    fn is_read(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (who, views) = dice.one_of(run.who_see(ViewName::Notifications))?;
        let one = dice.one_of(&views.notifications.as_ref()?.rows)?.notice;
        let is_read = Does::shared("notices", &one, json!({"read": true}));
        let is_an_agent = run.is_an_agent(who);
        let asked = run.asks(who, NoticeMarkRead { which: OrAll::This(NoticesOf::Notice(one)) }, vec![is_read]);
        if is_an_agent {
            asked.because(ErrorCode::NotPermitted);
        }
        Some(())
    }
}

// ---- what an agent is told
const WHY: &str = "it is about what the agent does and is told, and this lane keeps that itself";
fn agent() -> AgentId {
    AgentId::here(1_u64)
}
fn known() -> Known {
    Known { tab: None, session: None, placement: Placement::Host, account: None, folder: None, title: None, result_file: None }
}
/// Something that happened: a task of its own has ended.
fn an_event(n: u64) -> NewsItem {
    let task = json!({ "task": format!("task_{}", 1_000 + n), "kind": "command", "title": n.to_string(), "started": 0, "ended": 1 });
    serde_json::from_value(json!({ "kind": "task", "task": task })).expect("a task that ended")
}
/// Which it is. (`None`: a task of its harness, which ended with its program.)
fn number(news: &NewsItem) -> Option<u64> {
    let NewsItem::Task(it) = news else { panic!("nobody told it {news:?}") };
    it.task.title.as_str().parse().ok()
}
/// Each with the number that Deckhand gave it.
fn numbers(news: &[News]) -> impl Iterator<Item = (u64, u64)> {
    news.iter().filter_map(|it| Some((it.seq.get(), number(&it.news)?)))
}
/// What the store has to tell it, or told it last.
fn there(run: &Run) -> Vec<(u64, u64)> {
    ["shown", "given", "waits"].into_iter().flat_map(|is| rows_that_are(run, is)).collect()
}
fn rows_that_are(run: &Run, is: &str) -> Vec<(u64, u64)> {
    let rows = run.rows("agent_news").into_values().filter(|row| row["is"] == is);
    let rows: Vec<_> = rows.map(|mut row| serde_json::from_value(row["news"].take()).expect("a row")).collect();
    numbers(&rows).collect()
}
fn is_there(run: &Run, n: u64) -> bool {
    there(run).iter().any(|(_, it)| *it == n)
}
impl Activity {
    /// It is there, and its program runs. (An older store may have nothing of it.)
    fn runs(run: &mut Run) -> Did {
        if activity::does(run.desk.model(), agent()).is_none() {
            // (an agent comes before it can ask for anything. In this world it could since the beginning)
            if run.judge.book.iter().any(|asked| asked.who == AGENT && asked.lives()) {
                return None;
            }
            let new = New { role: AgentRole::TabAgent, harness: "claude".parse().expect("a harness"), parent: None, reporter: Reporter::Hooks, answers: false, known: known() };
            run.does(|cx| {
                activity::comes(cx, agent(), new);
                activity::began(cx, agent(), ChildKey::new(1).expect("a key"));
            });
        }
        // (a full disk doesn't take it)
        (run.is_here(AGENT) && activity::does(run.desk.model(), agent()).is_some()).then_some(())
    }
    fn comes(&mut self, run: &mut Run, seq: u64, n: u64) {
        assert!(self.happened.contains(&n), "it is told {n}, which never happened or was taken back");
        self.has_one_number(seq, n);
        if self.came.insert(seq, n).is_some() {
            run.reached("the same news came again");
        }
    }
    fn has_one_number(&self, seq: u64, n: u64) {
        assert!(self.came.iter().all(|(other, its)| (*other == seq) == (*its == n)), "{n} is told as {seq}, and it came as {:?}", self.came);
    }
    fn happens(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::runs(run)?;
        let (n, voice) = (self.all, if dice.below(4) == 0 { Voice::Quiet } else { Voice::Wakes });
        self.all += 1;
        run.does(|cx| activity::tell(cx, agent(), an_event(n), voice));
        if is_there(run, n) {
            self.happened.insert(n);
        }
        Some(())
    }
    fn is_taken_back(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        Self::runs(run)?;
        let n = *self.happened.last()?;
        let mut was_there = false;
        run.does(|cx| was_there = activity::withdraw(cx, agent(), |it| number(it) == Some(n)));
        assert!(!was_there || !self.came.values().any(|it| *it == n), "{n} came, and nobody has it, they say");
        if was_there && !is_there(run, n) {
            self.happened.remove(&n);
        }
        Some(())
    }
    /// A hook that can show its agent a text: a turn begins or ends, and something runs beside it.
    fn reports(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::runs(run)?;
        let fact = match dice.below(3) {
            0 => json!({ "fact": "turn_began" }),
            1 => json!({ "fact": "turn_ended", "how": "finished" }),
            _ => json!({ "fact": "task_began", "task": "build", "kind": "command", "title": "build" }),
        };
        let facts = vec![serde_json::from_value(fact).expect("a fact")];
        let report = AgentReport { facts, conversation: None, began: Serial::new(run.now() * 1_000_000), takes_news: Some(true) };
        self.asks(run, report, Does::nothing(WHY));
        Some(())
    }
    fn waits(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::runs(run)?;
        let seen = self.unconfirmed.filter(|_| dice.below(2) == 0);
        let wait: Wait = serde_json::from_value(json!({ "timeout_ms": 5_000, "seen": seen })).expect("a wait");
        // (what it says that it was shown is stored, and then the rest is waited for)
        let does = seen.map_or(Does::nothing(WHY), |seq| vec![Does::shared("agent_news", &(agent(), seq), json!({ "is": "shown" })).perhaps()]);
        self.asks(run, wait, does);
        Some(())
    }
    fn asks(&mut self, run: &mut Run, command: impl Into<Command>, does: Vec<Does>) {
        self.asked.push(run.next_request());
        let asked = run.asks(AGENT, command, does);
        // (another `wait` or a hook closes one, and an older store may not know the agent, or that it was told)
        [ErrorCode::Cancelled, ErrorCode::NotFound, ErrorCode::BadArguments].into_iter().for_each(|code| _ = asked.because(code));
    }
    fn confirms(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let seq = self.unconfirmed.take_if(|_| run.is_here(AGENT))?;
        run.says(AGENT, &ClientMessage::NewsSeen(NewsSeen { seq: Count::new(seq).expect("a number") }));
        Some(())
    }
    /// Whoever speaks with its harness gives it what there is, and all of it is shown, or the first of it, or none.
    fn is_spoken_with(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::runs(run)?;
        let mut news = vec![];
        run.does(|cx| news = activity::takes(cx, agent()));
        let (first, last) = (news.first()?.seq, news.last()?.seq);
        let row = run.rows("agent_news").remove(&json!([agent(), last]).to_string());
        if row.is_none_or(|row| row["is"] != "given") {
            // (with a full disk nobody was given it)
            return Some(());
        }
        numbers(&news).for_each(|(seq, n)| self.comes(run, seq, n));
        match dice.below(3) {
            0 => {
                run.does(|cx| activity::wasnt_shown(cx, agent()));
                run.reached("news couldn't be shown");
            }
            1 if first < last => {
                run.does(|cx| _ = activity::was_shown(cx, agent(), first));
                run.reached("only the first of some news was shown");
            }
            _ => run.does(|cx| _ = activity::was_shown(cx, agent(), last)),
        }
        Some(())
    }
    /// Its program ends, and another one goes on.
    fn goes_on(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::runs(run)?;
        let key = ChildKey::new(2 + dice.below(1_000)).expect("a key");
        run.does(|cx| {
            activity::ended(cx, agent());
            activity::again(cx, agent(), known(), false);
            activity::began(cx, agent(), key);
        });
        Some(())
    }
}
