//! `ask_user` and `ask.answer`: a question to the user has one end, and its agent hears of that once, by the answer to its request or as
//! news. Agent 1 asks with a tool of its own, whose link may be lost, or which may be gone when the user answers.

use deckhand_protocol::{
    command::{
        agents::{AskUser, AskUserReply, Wait},
        desk::{AskAnswer, Done, RequestCancel},
    },
    id::{AskId, RequestId},
    message::{Finally, Finished, ResultMessage, Said},
    text::Text,
    view::{AskRow, Asked},
};

use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Asks,
    /// It wants to know within a minute.
    AsksBriefly,
    /// The one that was asked first.
    IsAnswered,
    IsDeclined,
    AMinuteGoes,
    TakesBack,
    /// The tool that asked is given up by its harness.
    HangsUp,
    /// Only its link is lost, and it is there again.
    Leaves,
    ComesBack,
    /// So long that nobody expects it any more.
    NeverComesBack,
    /// The agent stops for its user in its own terminal, too.
    ADialog,
    AnotherConversation,
    ProgramEnds,
    Killed,
}
const STEPS: [Step; 14] = {
    use Step::*;
    [Asks, AsksBriefly, IsAnswered, IsDeclined, AMinuteGoes, TakesBack, HangsUp, Leaves, ComesBack, NeverComesBack, ADialog, AnotherConversation, ProgramEnds, Killed]
};
#[derive(Debug, Clone, Copy)]
struct Open {
    n: usize,
    request: RequestId,
    /// In so many minutes it is over.
    minutes: Option<u32>,
    /// Whoever asked is there, or can come back.
    is_waited_for: bool,
}
struct Asking {
    team: Team,
    tool: Someone,
    is_away: bool,
    all: usize,
    open: Vec<Open>,
    has_dialog: bool,
    /// What the agent has yet to be told of an answer that nobody waited for.
    owed: Vec<String>,
    /// What the tool is told, once it is there.
    replies: Vec<String>,
}
fn ask(n: usize, timeout_ms: Option<u64>) -> AskUser {
    serde_json::from_value(json!({ "question": format!("Question {n}?"), "options": [{ "label": "Yes" }, { "label": "No" }], "timeout_ms": timeout_ms })).unwrap()
}
/// `chosen`: the places of the options in the question.
fn says(ask: AskId, chosen: &[u32], text: Option<&str>) -> AskAnswer {
    AskAnswer { ask, chosen: Some(chosen.to_vec()), text: text.map(|text| Text::new(text).unwrap()) }
}
impl Team {
    /// What waits for the user, as they see it.
    fn questions(&mut self) -> Vec<AskRow> {
        self.desk.hears(&mut self.window);
        self.window.views.views().confirmations.as_ref().unwrap().0.values().cloned().collect()
    }
    fn user(&mut self, answer: AskAnswer) -> Result<Done, Refusal> {
        self.desk.asks(&mut self.window, answer);
        super::answer::<AskAnswer>(&mut self.desk, &mut self.window)
    }
    /// How many pieces of news their `wait` had, if it is over.
    fn answered(&mut self, who: &mut Someone) -> Option<usize> {
        self.waits(0);
        self.desk.hears(who).into_iter().find_map(|message| match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer.read::<Wait>().unwrap().news.len()),
            _ => None,
        })
    }
    /// The answers that came to somebody's `ask_user`, in short.
    fn said_to(&mut self, who: &mut Someone) -> Vec<String> {
        self.waits(0);
        let finals = self.desk.hears(who).into_iter().filter_map(|message| match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
            _ => None,
        });
        // (that of a cancel says nothing of a question)
        let short = |it: Result<AskUserReply, Refusal>| match it {
            Ok(it) => Some(format!("{:?} {}", it.chosen.iter().map(|one| one.as_str()).collect::<Vec<_>>(), it.text.as_ref().map_or("", |text| text.as_str()))),
            Err(why) if why.code() == ErrorCode::Internal => None,
            Err(why) => Some(why.code().to_string()),
        };
        finals.filter_map(|answer| short(answer.read::<AskUser>())).collect()
    }
}
impl Asking {
    fn new() -> Self {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[talks(ONE, Some(false)), now(true, &[])]);
        let tool = team.a_program(1);
        Self { team, tool, is_away: false, all: 0, open: vec![], has_dialog: false, owed: vec![], replies: vec![] }
    }
    fn ends(&mut self, at: usize, reply: &str, news: Option<String>) {
        let it = self.open.remove(at);
        if it.is_waited_for {
            self.replies.push(reply.into());
        } else {
            self.owed.extend(news);
        }
    }
    fn does(&mut self, step: Step) -> bool {
        match step {
            Step::Asks | Step::AsksBriefly if !self.is_away && self.open.len() < 2 => {
                let brief = step == Step::AsksBriefly;
                let request = self.team.desk.asks(&mut self.tool, ask(self.all, brief.then_some(60_000)));
                self.open.push(Open { n: self.all, request, minutes: brief.then_some(1), is_waited_for: true });
                self.all += 1;
            }
            Step::IsAnswered | Step::IsDeclined if !self.open.is_empty() => {
                let (Open { n, is_waited_for: was_waited_for, .. }, declines) = (self.open[0], step == Step::IsDeclined);
                let all = self.team.questions();
                let ask = all.iter().find(|row| matches!(&row.asked, Asked::Question(it) if it.question.as_str() == format!("Question {n}?"))).unwrap().ask;
                let text = format!("Answer {n}.");
                let answer = if declines { says(ask, &[], None) } else { says(ask, &[0], Some(&text)) };
                self.team.user(answer.clone()).unwrap();
                assert_eq!(self.team.user(answer).unwrap_err().code(), ErrorCode::AlreadyAnswered, "it has one end");
                let (reply, news) = if declines { ("declined".into(), format!("{n} []")) } else { (format!("[\"Yes\"] {text}"), format!("{n} [\"Yes\"] {text}")) };
                // (nobody is there now, so it comes as news, and whoever comes back for it is told so)
                self.open[0].is_waited_for &= !self.is_away;
                if self.is_away && was_waited_for {
                    self.replies.push("cancelled".into());
                }
                self.ends(0, &reply, Some(news));
            }
            Step::AMinuteGoes => {
                self.team.waits(60_000);
                for at in (0..self.open.len()).rev() {
                    match &mut self.open[at].minutes {
                        Some(1) => self.ends(at, "expired", None),
                        Some(more) => *more -= 1,
                        None => {}
                    }
                }
            }
            Step::NeverComesBack if self.is_away => {
                self.team.waits(crate::limits::CLIENT_WAIT.as_millis() as u64);
                // (what was to be done within a minute is over, and nobody hears of it)
                self.open.retain(|it| it.minutes.is_none());
                self.replies.clear();
                self.open.iter_mut().for_each(|it| it.is_waited_for = false);
                (self.is_away, self.tool) = (false, self.team.a_program(1));
            }
            Step::TakesBack if !self.is_away && self.open.last().is_some_and(|it| it.is_waited_for) => {
                self.team.desk.asks(&mut self.tool, RequestCancel { request: self.open.last().unwrap().request });
                self.ends(self.open.len() - 1, "cancelled", None);
            }
            Step::HangsUp if !self.is_away => {
                self.team.desk.hangs_up(&self.tool.clone());
                self.open.iter_mut().for_each(|it| it.is_waited_for = false);
                self.tool = self.team.a_program(1);
            }
            Step::Leaves if !self.is_away => {
                self.is_away = true;
                self.team.desk.leaves(&self.tool.clone());
            }
            Step::ComesBack if self.is_away => {
                self.is_away = false;
                self.team.desk.comes_back(&mut self.tool);
            }
            Step::ADialog if !self.has_dialog => {
                self.has_dialog = true;
                self.team.reports(1, &[dialog(true)]);
            }
            Step::AnotherConversation => {
                // (a `/clear` can keep its id)
                self.team.reports(1, &[talks(ONE, Some(false)), now(true, &[])]);
                self.has_dialog = false;
                self.owed.clear();
                (0..self.open.len()).for_each(|_| self.ends(0, "cancelled", None));
            }
            Step::ProgramEnds => return self.its_program_ends(),
            Step::Killed if !self.is_away => {
                self.team.restarts();
                self.team.desk.comes_back(&mut self.tool);
                self.team.reports(1, &[now(true, &[])]);
                (self.has_dialog, self.open) = Default::default();
            }
            _ => return false,
        }
        self.is_right();
        true
    }
    /// It is the last thing that happens here.
    fn its_program_ends(&mut self) -> bool {
        self.team.ends(1, None);
        assert_eq!(self.team.questions(), [], "somebody asks who has ended");
        self.open.retain(|it| it.is_waited_for);
        if !self.is_away {
            let said = self.team.said_to(&mut self.tool);
            assert!(said.len() <= self.open.len() && said.iter().all(|it| it == "cancelled"), "{said:?}");
        }
        false
    }
    /// All that the next steps can depend on.
    fn state(&self) -> String {
        let open: Vec<_> = self.open.iter().map(|it| (it.minutes, it.is_waited_for)).collect();
        let replies: Vec<_> = self.replies.iter().map(|it| it.starts_with('[')).collect();
        format!("{} {open:?} {} {replies:?} {}", self.is_away, self.has_dialog, stands(&self.team, 1))
    }
    fn is_right(&mut self) {
        let mut shown = self.team.questions().into_iter().map(|row| match row.asked {
            Asked::Question(it) => (it.question.into_string(), row.until.is_some()),
            Asked::Terminal(it) => (it.question.into_string(), false),
            other => panic!("{other:?}"),
        });
        let mut wanted: Vec<_> = self.open.iter().map(|it| (format!("Question {}?", it.n), it.minutes.is_some())).collect();
        wanted.extend(self.has_dialog.then(|| ("May it?".into(), false)));
        wanted.sort();
        let mut shown: Vec<_> = shown.by_ref().collect();
        shown.sort();
        assert_eq!(shown, wanted, "what the user is asked");
        assert_eq!(self.team.state(1).starts_with("needs_user"), !wanted.is_empty(), "{}", self.team.state(1));
        if !self.is_away {
            let mut said = self.team.said_to(&mut self.tool);
            let mut wanted = std::mem::take(&mut self.replies);
            said.sort();
            wanted.sort();
            assert_eq!(said, wanted, "what its tool is told");
        }
        let news = self.team.is_shown_all(1).into_iter().map(|news| match news {
            NewsItem::Answer(it) => {
                let n = it.question.as_str().trim_start_matches("Question ").trim_end_matches('?').to_string();
                let text = it.text.map_or(String::new(), |text| format!(" {}", text.as_str()));
                format!("{n} {:?}{text}", it.chosen.iter().map(|one| one.as_str()).collect::<Vec<_>>())
            }
            other => panic!("{other:?}"),
        });
        assert_eq!(news.collect::<Vec<_>>(), std::mem::take(&mut self.owed), "what comes as news");
    }
}
#[test]
fn a_question_has_one_end_and_its_agent_hears_of_it_once() {
    let (states, tried) = in_orders_of(3);
    assert!(states > 40 && tried > 100, "{states} {tried}");
}
#[test]
#[ignore = "the same for long: every order there is, and not only those of three steps"]
fn a_question_has_one_end_in_every_longer_order() {
    let (states, tried) = in_orders_of(usize::MAX);
    assert!(states > 100 && tried > 700, "{states} {tried}");
}
fn in_orders_of(most: usize) -> (usize, usize) {
    let goes = |steps: &[Step]| {
        let mut asking = Asking::new();
        steps.iter().all(|step| asking.does(*step)).then(|| (asking.state(), ()))
    };
    every_way(&STEPS, most, goes, drop)
}

// ---- what can be said to it

#[test]
fn only_what_was_asked_for_can_be_answered() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let mut tool = team.a_program(1);
    // What it asks, what of an answer is wrong, and what of it comes.
    let options = json!([{ "label": "Yes" }, { "label": "No" }, { "label": "Later" }]);
    for (more, refused, takes, comes) in [
        (json!({}), vec![], (vec![], Some("Port 3000.")), "[] Port 3000."),
        (json!({ "only_options": true }), vec![], (vec![], Some("It is.")), "[] It is."),
        (json!({ "options": options }), vec![(vec![3], None), (vec![0, 1], None)], (vec![0, 0], None), "[\"Yes\"] "),
        (json!({ "options": options }), vec![], (vec![], Some("Both.")), "[] Both."),
        (json!({ "options": options, "only_options": true }), vec![(vec![0], Some("But.")), (vec![], Some("No idea."))], (vec![2], Some("  ")), "[\"Later\"] "),
        (json!({ "options": options, "several": true }), vec![(vec![0, u32::MAX], None)], (vec![1, 0], Some("Soon.")), "[\"Yes\", \"No\"] Soon."),
    ] {
        let mut ask = json!({ "question": "Which?" });
        ask.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        team.desk.asks(&mut tool, serde_json::from_value::<AskUser>(ask.clone()).unwrap());
        let row = team.questions().pop().unwrap();
        let Asked::Question(shown) = &row.asked else { panic!("{row:?}") };
        assert_eq!(shown.free_text, more.get("options").is_none() || more.get("only_options").is_none(), "{ask}");
        for (chosen, text) in refused {
            assert_eq!(team.user(says(row.ask, &chosen, text)).unwrap_err().code(), ErrorCode::BadArguments, "{chosen:?} {text:?} to {ask}");
        }
        team.user(says(row.ask, &takes.0, takes.1)).unwrap();
        assert_eq!(team.said_to(&mut tool), [comes]);
    }
}

/// Whoever isn't told what is said in a conversation sees that its agent needs the user, and not for what. And nobody answers for them.
#[test]
fn a_question_is_shown_to_the_user_alone() {
    let mut team = Team::new();
    for n in [1, 2] {
        team.starts(n, new(n));
        team.reports(n, &[now(true, &[])]);
    }
    let mut tool = team.a_program(1);
    let secret = concat!("ghp_", "0123456789abcdefghijABCDEFGHIJ012345");
    team.desk.asks(&mut tool, serde_json::from_value::<AskUser>(json!({ "question": format!("Is {secret} right?"), "options": [{ "label": "Yes", "about": secret }] })).unwrap());
    let row = team.questions().pop().unwrap();
    assert!(!serde_json::to_string(&row).unwrap().contains(secret) && !format!("{:?}", team.desk.model()[Activity].asks.iter().collect::<Vec<_>>()).contains(secret));
    assert_eq!((row.tab, row.session, row.project), (Some(TabId::here(1_u64)), Some(SessionId::here(1_u64)), Some(ProjectId::here(1_u64))));
    for token in [testing::for_agent(1), testing::for_agent(2), testing::for_script()] {
        let mut who = team.desk.program(token);
        team.desk.asks(&mut who, says(row.ask, &[0], None));
        assert_eq!(answer::<AskAnswer>(&mut team.desk, &mut who).unwrap_err().code(), ErrorCode::UserOnly);
    }
    for (who, sees) in
        [(&Caller::Script {}, 1), (&Caller::UserHere {}, 1), (&Caller::Plugin { plugin: "notes".parse().unwrap() }, 0), (&Caller::Agent { agent: agent(2), role: AgentRole::TabAgent }, 0)]
    {
        let mut all = Default::default();
        in_confirmations(&See { model: team.desk.model(), who, client: None }, &mut all);
        assert_eq!(all.0.len(), sees, "{who:?}");
    }
}

/// Whoever asked is gone, and the agent waits for whatever comes: an answer can still come.
#[test]
fn a_wait_lasts_as_long_as_the_user_can_answer() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let (tool, mut own) = (&mut team.a_program(1), team.a_program(1));
    team.desk.asks(tool, ask(0, None));
    team.desk.hangs_up(&tool.clone());
    let mut waits = |team: &mut Team| {
        team.desk.asks(&mut own, serde_json::from_value::<Wait>(json!({})).unwrap());
        let row = team.questions().pop();
        let before = team.answered(&mut own);
        row.inspect(|row| _ = team.user(says(row.ask, &[0], None)).unwrap());
        (before, team.answered(&mut own))
    };
    assert_eq!(waits(&mut team), (None, Some(1)));
    team.is_shown_all(1);
    assert_eq!(waits(&mut team), (Some(0), None), "nothing is to come any more");
}

// T1
#[test]
fn an_answer_the_user_gave_does_not_become_not_run() {
    use deckhand_protocol::command::desk::{RequestOutcome, RequestOutcomeReply};

    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let mut tool = team.a_program(1);
    let request = team.desk.asks(&mut tool, ask(0, None));
    let question = team.questions().pop().unwrap();
    team.user(says(question.ask, &[0], None)).unwrap();
    // The tool has not read its answer.
    team.restarts();
    team.desk.comes_back(&mut tool);
    team.desk.asks(&mut tool, RequestOutcome { request });
    let outcome = team.desk.reply::<RequestOutcome>(&mut tool);
    assert!(matches!(outcome, RequestOutcomeReply::Done(_)), "{outcome:?}");
}

/// After a crash nobody can tell what came of a question that the user was shown. Of a `wait` nobody has noticed anything, so whoever asks can
/// wait again.
#[test]
fn what_the_user_was_shown_was_done_and_an_open_wait_never_was() {
    use deckhand_protocol::command::desk::{RequestOutcome, RequestOutcomeReply};
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &["build"])]);
    let mut tool = team.a_program(1);
    let asked = team.desk.asks(&mut tool, ask(0, None));
    let waits = team.desk.asks(&mut tool, Wait { any: None, timeout_ms: None, seen: None });
    assert_eq!(team.desk.heard(&mut tool), [Heard::Pending, Heard::Pending]);
    team.restarts();
    team.desk.comes_back(&mut tool);
    let mut became = |request| {
        team.desk.asks(&mut tool, RequestOutcome { request });
        team.desk.reply::<RequestOutcome>(&mut tool)
    };
    assert!(matches!([became(asked), became(waits)], [RequestOutcomeReply::Unknown(_), RequestOutcomeReply::NotRun(_)]));
}

// T7
#[test]
fn a_wait_ends_when_the_last_abandoned_question_expires() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let mut tool = team.a_program(1);
    let mut own = team.a_program(1);
    team.desk.asks(&mut tool, ask(0, Some(60_000)));
    team.desk.hangs_up(&tool);
    team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen: None });
    assert_eq!(team.answered(&mut own), None);
    team.waits(60_000);
    assert!(team.questions().is_empty());
    assert_eq!(team.answered(&mut own), Some(0));
}

// T11
#[test]
fn an_explicit_cancel_on_another_link_takes_the_question_away() {
    for is_full in [false, true] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[now(true, &[])]);
        let mut tool = team.a_program(1);
        let mut other = team.a_program(1);
        let request = team.desk.asks(&mut tool, ask(0, None));
        assert_eq!(team.questions().len(), 1);
        team.desk.leaves(&tool);
        assert_eq!(team.questions().len(), 1);
        team.desk.there.0.borrow_mut().trouble = is_full.then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        team.desk.asks(&mut other, RequestCancel { request });
        team.desk.reply::<RequestCancel>(&mut other);
        assert!(team.questions().is_empty(), "the disk is full: {is_full}");
        assert!(!team.state(1).starts_with("needs_user"));
    }
}

#[test]
fn a_browser_can_choose_the_option_that_it_was_shown() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let mut tool = team.a_program(1);
    let mut browser = team.desk.browser();
    team.desk.watch(&mut browser, &[ViewName::Confirmations]);
    let question = serde_json::from_value::<AskUser>(json!({
        "question":"Which build?",
        "options":[{"label":"/work/a/build"},{"label":"Skip"}],
        "only_options":true
    }))
    .unwrap();
    team.desk.asks(&mut tool, question);
    team.desk.hears(&mut browser);
    let row = browser.views.views().confirmations.as_ref().unwrap().0.values().next().unwrap();
    let Asked::Question(it) = &row.asked else { panic!() };
    assert_eq!(it.options[0].label.as_str(), "build", "it isn't told where that is");
    let answer_from_browser = says(row.ask, &[0], None);
    team.desk.asks(&mut browser, answer_from_browser);
    answer::<AskAnswer>(&mut team.desk, &mut browser).unwrap();
    assert_eq!(team.said_to(&mut tool), ["[\"/work/a/build\"] "]);
}

/// An agent that asks for a key needs it as the user typed it, whichever way it comes. Once it was shown, no store has it any more.
#[test]
fn the_users_own_answer_comes_as_typed_and_is_kept_no_longer_than_that() {
    let (key, says_it) = ("hunter2", |key| format!("Use password={key} now"));
    for away in [false, true] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[now(true, &[])]);
        let mut tool = team.a_program(1);
        team.desk.asks(&mut tool, ask(0, None));
        let row = team.questions().pop().unwrap();
        if away {
            team.desk.hangs_up(&tool.clone());
        }
        team.user(says(row.ask, &[], Some(&says_it(key)))).unwrap();
        let is_kept = |team: &Team| format!("{:?}", team.desk.there.0.borrow().store).contains(key);
        assert!(is_kept(&team), "a crash now would lose it");
        let got = if away {
            let news = team.is_shown_all(1);
            let [NewsItem::Answer(it)] = &news[..] else { panic!("{news:?}") };
            it.text.as_ref().unwrap().as_str().to_string()
        } else {
            let said = team.said_to(&mut tool).pop().unwrap();
            team.desk.has(&tool);
            said
        };
        assert!(got.contains(&says_it(key)), "{got}");
        assert!(!is_kept(&team), "away: {away}");
    }
}

/// It is as long as they want, and stands nowhere else: so it comes in several pieces, one after the other.
#[test]
fn a_long_answer_of_the_users_comes_whole() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let mut tool = team.a_program(1);
    team.desk.asks(&mut tool, ask(0, None));
    let row = team.questions().pop().unwrap();
    team.desk.hangs_up(&tool.clone());
    let text = "It is \"雪\".\n".repeat(2_000);
    team.user(says(row.ask, &[1], Some(&text))).unwrap();
    let parts: Vec<_> = team.waits_for_all(1).into_iter().map(|it| if let NewsItem::Answer(it) = it.news { it } else { panic!("{it:?}") }).collect();
    let numbers: Vec<_> = parts.iter().map(|it| (it.part, it.parts, it.chosen[0].as_str())).collect();
    assert_eq!(numbers, (1..=parts.len() as u32).map(|n| (Some(n), Some(parts.len() as u32), "No")).collect::<Vec<_>>());
    assert!(parts.len() > 3 && parts.iter().map(|it| it.text.as_ref().unwrap().as_str()).collect::<String>() == text);
}

#[test]
fn answering_on_a_full_disk_rolls_back_instead_of_losing_the_answer_or_sending_uncommitted() {
    for away in [false, true] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.reports(1, &[now(true, &[])]);
        let mut tool = team.a_program(1);
        team.desk.asks(&mut tool, ask(0, None));
        let row = team.questions().pop().unwrap();
        if away {
            team.desk.leaves(&tool);
        }
        team.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        let err = team.user(says(row.ask, &[], Some("Ship it"))).unwrap_err();
        assert_eq!(err.code(), ErrorCode::DiskFull, "away={away}");
        assert_eq!(team.questions().len(), 1, "question stays open when disk is full (away={away})");
        if !away {
            assert!(team.said_to(&mut tool).is_empty(), "tool must not receive an uncommitted answer");
        }
    }
}

#[test]
fn a_secret_crossing_a_multipart_answer_boundary_is_not_kept_in_the_store() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let mut tool = team.a_program(1);
    team.desk.asks(&mut tool, ask(0, None));
    let row = team.questions().pop().unwrap();
    team.desk.hangs_up(&tool.clone());
    let secret = concat!("hunter2_", "split_boundary_secret");
    // PIECE_BYTES_MAX (7168) - BESIDE (2048) - 100 = 5020 bytes per part: "password" ends part 1, "=secret" starts part 2.
    let text = ["a".repeat(5_012).as_str(), "password", "=", secret, &"b".repeat(3_000)].concat();
    team.user(says(row.ask, &[], Some(&text))).unwrap();
    let parts = team.waits_for_all(1);
    assert!(parts.len() >= 2);
    let shown: String = parts.iter().filter_map(|p| if let NewsItem::Answer(a) = &p.news { a.text.as_ref().map(|t| t.as_str()) } else { None }).collect();
    assert_eq!(shown, text, "agent receives the answer as typed");
    let mut own = team.a_program(1);
    team.desk.asks(&mut own, Wait { any: None, timeout_ms: None, seen: None });
    let last = super::answer::<Wait>(&mut team.desk, &mut own).unwrap().last.unwrap();
    let says = |it: &deckhand_protocol::agent::News| if let NewsItem::Answer(it) = &it.news { it.text.is_none() && it.text_gone == Some(true) } else { false };
    assert!(last.len() == parts.len() && last.iter().all(says), "that they answered is known still: {last:?}");
    assert!(!format!("{:?}", team.desk.there.0.borrow().store).contains(secret), "split secret must not survive in agent_news");
}
