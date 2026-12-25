//! A script's commands on their way to the core, and what became of each.

use std::time::{Duration, Instant};

use deckhand_client::{Answer, Client, Unanswered, Why};
use deckhand_protocol::{
    command::Command,
    error::{ErrorCode, Refusal},
};

use crate::sandbox::NoReply;

/// How long a question to the user waits, as the core has it (`plugin.prompt`), and what the core has beyond that to say so.
const PROMPT: Duration = Duration::from_secs(30);
const PROMPT_MAX: Duration = Duration::from_secs(60);
const PROMPT_MORE: Duration = Duration::from_secs(5);

/// Sends it, and waits for its end. Gives its reply's JSON. What the user is asked about first has none yet, and nobody waits for
/// it here: the question stays with them for as long as this link does, and what they agree to is done.
pub fn ask(core: &mut Client, command: Command, until: Instant) -> Result<String, NoReply> {
    let until = match &command {
        Command::PluginPrompt(it) => Instant::now() + it.timeout_ms.map_or(PROMPT, |ms| Duration::from_millis(ms.into()).min(PROMPT_MAX)) + PROMPT_MORE,
        _ => until,
    };
    match core.call_any(command, until) {
        Ok(Answer::Done(done)) => match done.whole() {
            Some(reply) => Ok(reply.text().into()),
            None => Err(NoReply { code: ErrorCode::Interrupted.as_str(), message: "It was done, but its text is lost. Ask for it again.".into() }),
        },
        Ok(Answer::Refused(refusal)) => Err(refusal.into()),
        Ok(Answer::Asks(question)) => Err(NoReply { code: "needs_confirmation", message: format!("The user is asked first: {}", question.summary) }),
        Err(unanswered) => Err(unanswered.into()),
    }
}

impl From<Refusal> for NoReply {
    fn from(refusal: Refusal) -> Self {
        Self { code: refusal.code().as_str(), message: refusal.message().into() }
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
