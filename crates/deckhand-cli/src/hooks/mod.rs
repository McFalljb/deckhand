//! `deckhand hook <what>`, which a harness runs when something happens in it: what it saw goes to the core, and what the core
//! has for its agent goes back.
//!
//! **A hook holds nobody up.** It ends with 0 whatever comes, says nothing that wasn't asked for, and is over by one moment that
//! is counted from its start: reading, the link, each command and printing together.
//!
//! | To find | Look in |
//! |---|---|
//! | which hooks there are, and one from its start to its end | here |
//! | what a harness's words mean, without asking anybody | [`claude`], [`codex`] (with Copilot), [`agy`] |
//! | reading those words | [`input`] |
//! | what an agent is told in return, and how its harness wants it | [`tells`] |
//! | whether a file that was read is a skill of Deckhand's | [`skills`] |
//! | a command line without its secrets | [`secrets`] |

mod agy;
mod claude;
mod codex;
mod input;
mod secrets;
mod skills;
mod tells;
#[cfg(test)]
mod tests;

use std::{
    env, panic,
    process::exit,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Unanswered};
use deckhand_os::machine;
use deckhand_protocol::{
    agent::{ConversationFact, Fact},
    command::{agents::AgentReport, library::SkillRecordUse},
    id::SkillId,
    number::Serial,
};
use serde_json::Value;

use crate::{ask, edge, run::DONE};
use input::Input;
use tells::{Told, Way};

pub const WORD: &str = "hook";

/// For the link and the hello, whatever else there is time for.
const HELLO: Duration = Duration::from_millis(1500);
/// By then a hook is over that only reports. Its harness gives it 5 s or more.
const REPORTS: Duration = Duration::from_secs(4);
/// And one whose harness waits for its text, and gives it 10 s or more. (What was shown can still be confirmed in them.)
const TELLS: Duration = Duration::from_secs(8);
/// So long before that the core gets no more time: a command that it doesn't answer is taken back, which takes a second, and the
/// harness is still to be told.
const ENDS: Duration = Duration::from_millis(1500);

struct Hook {
    word: &'static str,
    /// The words of its harness, and what they say. The last one is the conversation that Deckhand started it with.
    saw: fn(&str, Input<'_>, Option<&str>) -> Option<Saw>,
    most: Duration,
    /// What its harness has to hear in any case.
    answer: &'static str,
    way: Way,
}
/// What there is to tell the core. Nothing at all: it isn't even asked for a link.
enum Saw {
    Report {
        conversation: Option<ConversationFact>,
        facts: Vec<Fact>,
    },
    Uses(SkillId),
    /// The agent read this file. It can be a skill's.
    Reads(String),
}
impl Saw {
    fn report(conversation: Option<ConversationFact>, facts: Vec<Fact>) -> Option<Self> {
        (!facts.is_empty()).then_some(Self::Report { conversation, facts })
    }
}

const fn claude(word: &'static str, most: Duration, way: Way) -> Hook {
    Hook { word, saw: claude::saw, most, answer: "", way }
}
const fn codex(word: &'static str, answer: &'static str, way: Way) -> Hook {
    Hook { word, saw: codex::saw, most: TELLS, answer, way }
}
const fn agy(word: &'static str, most: Duration, answer: &'static str, way: Way) -> Hook {
    Hook { word, saw: agy::saw, most, answer, way }
}
/// Not here: `policy-guard`, which plugins from before still call, and `tool-error-recall`, for which the core has no command
/// yet. They do nothing, like every word that nobody knows.
const HOOKS: &[Hook] = &[
    claude("session-start", TELLS, Way::Start),
    claude("prompt-submit", TELLS, Way::Prompt { looks: "open each with the Read tool" }),
    claude("stop", TELLS, Way::Silent),
    claude("stop-failure", TELLS, Way::Silent),
    claude("notification", TELLS, Way::Silent),
    claude("model", REPORTS, Way::Silent),
    claude("todos", REPORTS, Way::Silent),
    claude("task-created", REPORTS, Way::Silent),
    claude("task-completed", REPORTS, Way::Silent),
    claude("task-update", REPORTS, Way::Silent),
    claude("agent-launch", REPORTS, Way::Silent),
    claude("agent-tool", REPORTS, Way::Silent),
    claude("subagent-start", REPORTS, Way::Silent),
    claude("subagent-stop", REPORTS, Way::Silent),
    claude("bash-bg", REPORTS, Way::Silent),
    claude("skill-use", REPORTS, Way::Silent),
    codex("codex-session-start", "", Way::StartUntitled),
    codex("codex-prompt-submit", "", Way::Prompt { looks: "look at each image file" }),
    codex("codex-permission", "", Way::Silent),
    codex("codex-stop", "", Way::Silent),
    codex("copilot-session-start", "{}", Way::StartPlain),
    codex("copilot-prompt-submit", "", Way::Silent),
    codex("copilot-stop", "", Way::Silent),
    codex("copilot-notification", "", Way::Silent),
    agy("agy-session-start", TELLS, "{}", Way::StartStep),
    agy("agy-post-tool-use", REPORTS, "{}", Way::Silent),
    agy("agy-subagent-pre", REPORTS, r#"{"decision":"allow"}"#, Way::Silent),
    agy("agy-subagent-post", REPORTS, "{}", Way::Silent),
    agy("agy-stop", REPORTS, "{}", Way::Silent),
];

pub fn run(typed: &[String]) -> u8 {
    // (before all else: of two hooks the core goes by the one that began later)
    let (began, start) = (machine::awake(), Instant::now());
    let hook = typed.first().and_then(|word| HOOKS.iter().find(|hook| hook.word == word));
    let until = start + hook.map_or(REPORTS, |hook| hook.most);
    answers_a_panic(hook.map_or("", |hook| hook.answer));
    let input = edge::input_until(until - ENDS);
    if let Some(hook) = hook {
        let told = input.filter(|_| hook.is_in_deckhand()).and_then(|input| hook.asks(&input, began, until - ENDS));
        let text = told.as_ref().map_or(hook.answer, |told| &told.text);
        if says(text, until)
            && let Some(told) = told
        {
            told.was_shown(until);
        }
    }
    DONE
}

/// Whether the harness has all of it.
fn says(text: &str, until: Instant) -> bool {
    HAS_SPOKEN.store(true, Ordering::Relaxed);
    text.is_empty() || edge::print_until(text, until)
}
static HAS_SPOKEN: AtomicBool = AtomicBool::new(false);
/// A mistake in here isn't the harness's: it hears what it has to, and nothing else. (The program that is shipped ends at a panic,
/// and nothing after it would run.)
fn answers_a_panic(answer: &'static str) {
    panic::set_hook(Box::new(move |_| {
        if !HAS_SPOKEN.load(Ordering::Relaxed) {
            edge::print_until(answer, Instant::now() + Duration::from_millis(500));
        }
        exit(DONE.into())
    }));
}

impl Hook {
    /// Anywhere else a hook does nothing. Nor does one of Antigravity's if Deckhand speaks with it itself, and hears all of this there.
    fn is_in_deckhand(&self) -> bool {
        let is_spoken_with = self.word.starts_with("agy-") && env::var_os("DECKHAND_AGY_ACP").is_some_and(|it| it == "1");
        edge::token().is_some() && !is_spoken_with
    }

    /// Tells the core what it saw. What comes back is what its harness is told, if there is anything.
    fn asks(&self, input: &[u8], began: u64, until: Instant) -> Option<Told> {
        let input: Value = serde_json::from_slice(input).ok()?;
        let started_with = env::var("DECKHAND_COPILOT_SESSION").ok();
        let (conversation, facts) = match (self.saw)(self.word, Input::of(&input), started_with.as_deref())? {
            Saw::Report { conversation, facts } => (conversation, facts),
            Saw::Uses(skill) => return uses(skill, until),
            Saw::Reads(path) => return uses(skills::at(&path)?, until),
        };
        let takes_news = matches!(self.way, Way::Prompt { .. }).then_some(true);
        let report = AgentReport { facts, conversation, began: Serial::new(began), takes_news };
        let mut core = connect(until)?;
        let reply = done(core.call(report.clone(), until))?;
        self.way.tells(core, reply, report, until)
    }
}
/// The core counts one once for each conversation.
fn uses(skill: SkillId, until: Instant) -> Option<Told> {
    done(connect(until)?.call(SkillRecordUse { skill, version: None, asked_by_user: None }, until))?;
    None
}

fn connect(until: Instant) -> Option<Client> {
    ask::connect(until.min(Instant::now() + HELLO)).ok()
}
/// Whatever else came of it, a hook has nobody to tell.
fn done<R>(answer: Result<Answer<R>, Unanswered>) -> Option<R> {
    if let Ok(Answer::Done(done)) = answer { Some(done.reply) } else { None }
}
