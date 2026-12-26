//! A control token: for a program that Deckhand didn't start. The user copies it at this machine's window, and pastes it into a terminal.
//!
//! It goes to that window and nowhere else, and is good from the moment the window has it until Deckhand ends (`engine::ends`).

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    command::{
        agents::Tone,
        desk::{Done, TokenCopyControl},
    },
    error::{ErrorCode, Refusal},
    message::{CallWhat, CopySecret, CoreMessage, Toast},
    number::Count,
    text::{Line, Secret, Sha256},
};

use crate::{
    engine::{
        Cx, Handle, Outcome, Step, on,
        tokens::{self, Gets, Good, Token},
    },
    launch::{SOCKET, TOKEN},
    limits::CONTROL_TOKENS_MAX,
};

/// Then it leaves the clipboard. `COPIED` says so.
const CLEARS_AFTER: Duration = Duration::from_secs(60);
const COPIED: &str = "Control token copied. Paste it into a terminal within a minute, before it leaves the clipboard, and use deckhand there. It works until you quit Deckhand.";

impl Handle for TokenCopyControl {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        has_room(cx)?;
        let secret = cx.random_secret();
        let text = CopySecret { secret: exports(&cx.socket(), &secret), clear_ms: Count::from(CLEARS_AFTER.as_millis() as u32) };
        cx.wait(on::call(None, CallWhat::CopySecret(text)), Copied(tokens::hash(&secret)))
    }
}
fn has_room(cx: &Cx<'_>) -> Result<(), Refusal> {
    let is_full = tokens::until_the_end(cx.model).count() >= CONTROL_TOKENS_MAX;
    let why = || format!("{CONTROL_TOKENS_MAX} control tokens are good already, and no more can be. Use one of those: they end when you quit Deckhand.");
    if is_full { Err(Refusal::new(ErrorCode::TooLarge, why())) } else { Ok(()) }
}
/// The window has it, and only from now on it is good. So if the window says no, goes away or takes too long, there is nothing to take
/// back.
#[derive(Debug, Clone, PartialEq)]
struct Copied(Sha256);
impl Step for Copied {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came?;
        // (others can have been copied meanwhile)
        has_room(cx)?;
        tokens::accept(cx, self.0, Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: Good::Anywhere });
        if let Some(window) = cx.link() {
            cx.send(window, CoreMessage::Toast(Toast { text: Line::cleaned(COPIED), tone: Tone::Success }));
        }
        Ok(Done {}.into())
    }
}
/// What a shell takes, whichever one it is and whatever is in the path. As v1's, without the names that it had before that.
pub(super) fn exports(socket: &str, token: &Secret) -> Secret {
    let quoted = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    Secret::new(format!("export {SOCKET}={} {TOKEN}={}\n", quoted(socket), quoted(token.reveal())))
}
