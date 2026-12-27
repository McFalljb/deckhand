//! Harnesses that are asked in the tests of this domain and of those above it. No program runs: what it would print stands in a file, a
//! line for each message.

use std::time::Duration;

use deckhand_protocol::error::Refusal;

use super::{ANSWER_WAIT, Account, Answer, Claude, Codex, Next, OUTPUT_MAX, Reads, Talk};
use crate::{
    engine::{
        Cx, On,
        io::{Effect, Outside, Pool, Work, files::Over},
        on,
    },
    model::place::Place,
};

/// What the harness of this account prints: `claude`, or `claude-work` for `/home/ada/.claude-work`.
pub fn says(account: &str) -> Place {
    Place::new(&format!("/srv/says/{account}")).expect("a name")
}
pub struct Scripted(&'static str);
pub const CLAUDE: Scripted = Scripted("claude");
pub const CODEX: Scripted = Scripted("codex");

impl Reads for Scripted {
    fn harness(&self) -> &'static str {
        self.0
    }
    fn asks(&self, _: &mut Cx<'_>, account: &Account) -> Result<On<Answer>, Refusal> {
        let name = account.of.folder.as_ref().map_or_else(|| self.0.to_owned(), |folder| folder.name().trim_start_matches('.').to_owned());
        Ok(on::work(Asks { harness: self.0, name, home: account.home.clone(), is_default: account.of.folder.is_none() }))
    }
}
#[derive(PartialEq)]
struct Asks {
    harness: &'static str,
    /// Its folder's without the dot, so that a test can tell two apart.
    name: String,
    home: Place,
    is_default: bool,
}
impl std::fmt::Debug for Asks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Asks({})", self.name)
    }
}
impl Work for Asks {
    type Made = Answer;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = ANSWER_WAIT;
    fn work(self, outside: &mut dyn Outside) -> Result<Answer, Refusal> {
        let output = outside.files().read(&says(&self.name), OUTPUT_MAX, Over::Refuse)?.bytes;
        let codex = || Codex::new(self.home.clone(), self.home.clone(), self.is_default);
        let mut talk: Box<dyn Talk> = if self.harness == "claude" { Box::new(Claude::default()) } else { Box::new(codex()) };
        for line in output.split(|byte| *byte == b'\n') {
            if let Next::Is(answer) = talk.hears(line) {
                return answer;
            }
        }
        Err(talk.ended())
    }
}
