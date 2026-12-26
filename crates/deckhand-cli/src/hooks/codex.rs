//! What the hooks of Codex and Copilot say: nearly what Claude Code's do, and less. Neither says what still runs in the
//! background, so nothing is said of that.

use deckhand_protocol::agent::{ConversationFact, Fact};

use super::{
    Saw,
    claude::{conversation, notification, starts},
    input::Input,
};

/// `started_with`: the conversation that Deckhand started Copilot with, whose first hook can leave it out.
pub fn saw(word: &str, input: Input<'_>, started_with: Option<&str>) -> Option<Saw> {
    let named = || conversation(["session_id", "sessionId"].into_iter().find_map(|name| uuid(input.text(name))));
    let facts = match word {
        // (no turn is over by it: Codex says it with the first prompt)
        "codex-session-start" => return begins(input, named()?),
        "copilot-session-start" => return begins(input, named().or_else(|| conversation(uuid(started_with.map(str::trim))))?),
        "codex-prompt-submit" | "copilot-prompt-submit" => vec![input.turn()],
        "codex-stop" | "copilot-stop" => vec![input.end()],
        "codex-permission" => vec![notification("permission_prompt")?],
        "copilot-notification" => vec![notification(input.text("notification_type").or_else(|| input.text("type"))?)?],
        _ => return None,
    };
    Saw::report(named(), facts)
}
fn begins(input: Input<'_>, conversation: ConversationFact) -> Option<Saw> {
    let (conversation, facts): (_, Vec<Fact>) = starts(input, Some(conversation), "model");
    Some(Saw::Report { conversation, facts })
}
/// Both name theirs so: 32 hex digits in five groups.
fn uuid(id: Option<&str>) -> Option<&str> {
    id.filter(|id| id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() }))
}
