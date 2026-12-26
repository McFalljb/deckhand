//! `deckhand help`: what the catalogue says of the commands, for whoever asks. Which of them they may use the core knows. If it
//! can't be asked, all of them are shown, and that is said.

use deckhand_protocol::{
    catalogue::{given::Named, help},
    command::CommandName,
    error::Refusal,
};

use crate::show::text::quoted;

/// `may`: what this caller may use, or why nobody could say. (The system or the core said that.) `shell`: they can run this
/// program, which does a few things by itself, for everybody.
pub fn help(typed: &[String], may: Result<&dyn Fn(CommandName) -> bool, String>, shell: bool) -> Result<String, Refusal> {
    let text = help::help(typed, |named| match (named, &may) {
        (Named::Command(command), Ok(may)) => may(command),
        (Named::Command(_), Err(_)) => true,
        (Named::Own(_), _) => shell,
    })?;
    Ok(match may {
        Ok(_) => text,
        Err(why) => format!("{text}\nThis is all there is, for Deckhand couldn't be asked what you may use of it: {}\n", quoted(&why)),
    })
}
