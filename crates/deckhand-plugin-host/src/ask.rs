//! A script's commands on their way to the core, and what became of each.

use std::time::{Duration, Instant};

use deckhand_client::{Answer, Client, Fate, Unanswered, Why};
use deckhand_protocol::{
    command::{Command, CommandName},
    error::ErrorCode,
    text::Line,
};

use crate::sandbox::NoReply;

/// How long a question to the user waits, as the core has it (`plugin.prompt`), and what the core has beyond that to say so.
const PROMPT: Duration = Duration::from_secs(30);
const PROMPT_MAX: Duration = Duration::from_secs(60);
const PROMPT_MORE: Duration = Duration::from_secs(5);

/// This program's, for the core.
pub fn version() -> Option<Line> {
    env!("CARGO_PKG_VERSION").parse().ok()
}

/// What the commands of one run came to.
///
/// **A command without an answer isn't the script's doing.** The link was lost, or the core took too long. The script hears of it as
/// an error, and may let that end its run. So whoever judges a run looks here first ([`Asked::unanswered`]). A refusal is an answer.
///
/// The core took too long only if it had some time: a command that is sent in the last half of a run's time, and runs out of that,
/// is the script's doing. Otherwise a loop without an end would be nobody's fault, as long as it goes over commands.
#[derive(Default)]
pub struct Asked {
    /// What the core has at least, before it took too long.
    fair: Duration,
    unanswered: Option<(Fate, StayedAway)>,
}
/// An answer that stayed away, and what is known of its command.
#[derive(Debug)]
pub struct StayedAway {
    pub command: CommandName,
    pub known: String,
}

impl Asked {
    /// For runs that have so much time each, and are judged.
    pub fn in_runs_of(time: Duration) -> Self {
        Self { fair: time / 2, unanswered: None }
    }

    /// Sends it, and waits for its end. Gives its reply's JSON. What the user is asked about first has none yet, and nobody waits
    /// for it here: the question stays with them, and what they agree to is done.
    pub fn ask(&mut self, core: Result<&mut Client, Why>, command: Command, until: Instant) -> Result<String, NoReply> {
        let name = command.name();
        let until = match &command {
            Command::PluginPrompt(it) => Instant::now() + it.timeout_ms.map_or(PROMPT, |ms| Duration::from_millis(ms.into()).min(PROMPT_MAX)) + PROMPT_MORE,
            _ => until,
        };
        let had = until.saturating_duration_since(Instant::now());
        let (fate, no_reply) = match core.map_err(|why| Unanswered { fate: Fate::NotRun, why }).and_then(|core| core.call_any(command, until)) {
            Ok(Answer::Refused(refusal)) => return Err(refusal.into()),
            Ok(Answer::Asks(question)) => return Err(NoReply { code: "needs_confirmation", message: format!("The user is asked first: {}", question.summary) }),
            Ok(Answer::Done(done)) => match done.whole() {
                Some(reply) => return Ok(reply.text().into()),
                None => (Fate::Done, NoReply { code: ErrorCode::Interrupted.as_str(), message: "It was done, but its text is lost. Ask for it again.".into() }),
            },
            Err(unanswered) if unanswered.why == Why::Late && had < self.fair => return Err(unanswered.into()),
            Err(unanswered) => (unanswered.fate, unanswered.into()),
        };
        // (of several, one that may have done something is worth more to know)
        if self.unanswered.as_ref().is_none_or(|(before, _)| *before == Fate::NotRun) {
            self.unanswered = Some((fate, StayedAway { command: name, known: no_reply.message.clone() }));
        }
        Err(no_reply)
    }
    /// Of the run that has just ended. The next one begins anew.
    pub fn unanswered(&mut self) -> Option<StayedAway> {
        self.unanswered.take().map(|(_, it)| it)
    }
}

impl From<Unanswered> for NoReply {
    fn from(unanswered: Unanswered) -> Self {
        let code = match &unanswered.why {
            Why::Late => ErrorCode::Timeout,
            Why::Refused(refusal) => refusal.code(),
            _ => ErrorCode::Interrupted,
        };
        Self { code: code.as_str(), message: format!("{unanswered}.") }
    }
}
