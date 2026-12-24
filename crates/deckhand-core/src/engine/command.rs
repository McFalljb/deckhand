//! What a command is to the engine: who may, what it warns of, and what it does.

use deckhand_protocol::{
    authority::{About, Is, Target, row},
    command::{Command, CommandArgs},
    error::Refusal,
    id::AskId,
    message::Final,
    policy::Reach,
};

use super::cx::Cx;

/// What a command, or a step of one, comes to. **Refused, it has changed nothing:** the engine takes back what it did.
pub type Outcome<R> = Result<Answer<R>, Refusal>;
pub enum Answer<R> {
    Now(R),
    /// It waits for something, and its next step answers. Only `Cx` makes one.
    Later(Later),
}
pub struct Later(pub(super) ());

impl<R> From<R> for Answer<R> {
    fn from(reply: R) -> Self {
        Self::Now(reply)
    }
}

/// What a domain writes for each of its commands.
pub trait Handle: CommandArgs {
    /// What it is about, as the core knows it. The policy decides by it, before the first step and before each later one.
    /// Left out where there is nothing to look up; elsewhere it doesn't build without.
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        const { assert!(matches!(row(Self::NAME).about, About::Itself | About::Deckhand), "this command is about something: look it up") };
        Ok(if row(Self::NAME).about == About::Itself { Target::ITSELF } else { Target::new(Reach::OwnSession, Is::Deckhand) })
    }
    /// What would be lost, whoever asks. Then the user is asked first.
    fn warns(&self, _: &Cx<'_>) -> Option<String> {
        None
    }
    /// What it does, for a question to the user.
    fn asks(&self, _: &Cx<'_>) -> String {
        Self::NAME.about().into()
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply>;
}

/// An answer, whatever command it is of.
pub(super) enum Told {
    Reply(Final),
    Later,
    Asks(AskId),
}
pub(super) trait AnyCommand {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal>;
    fn warns(&self, cx: &Cx<'_>) -> Option<String>;
    fn asks(&self, cx: &Cx<'_>) -> String;
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal>;
}
impl<C: Handle> AnyCommand for C {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Handle::about(self, cx)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<String> {
        Handle::warns(self, cx)
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        Handle::asks(self, cx)
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        Handle::run(self.clone(), cx).map(|answer| match answer {
            Answer::Now(reply) => Told::Reply(Final::ok::<C>(&reply)),
            Answer::Later(_) => Told::Later,
        })
    }
}

macro_rules! commands {
    ($( $domain:ident: $($command:ident)*; )*) => {
        pub(super) fn handler(command: &Command) -> &dyn AnyCommand {
            match command {
                $( $( Command::$command(command) => command, )* )*
                _ => unimplemented!("the stubs come after the design"),
            }
        }
    };
}
commands! {
    engine: ConfirmAccept;
    activity: NoticeList NoticeMarkRead;
    sessions: TabClose;
}
