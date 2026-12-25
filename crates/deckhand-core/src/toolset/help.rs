//! `help`: what whoever asks may do now, by the program that runs. Every word of it is the catalogue's.

use deckhand_protocol::{
    authority::{Target, Verdict, decide, offers},
    catalogue::{
        given::{self, Named},
        help::{self, Topic},
    },
    command::{
        CommandName,
        desk::{Help, HelpReply, HelpRow},
    },
    json::Typed,
    version::OrNew,
};
use serde::Deserialize;

use crate::engine::{Cx, Handle, Outcome, tokens::Given};

/// Of each command, in a line of its own.
const SCHEMAS: &str = include_str!("../../../../schema/v2/commands.schema.json");
#[derive(Deserialize)]
struct Schemas {
    arguments: Typed,
    reply: Typed,
}
/// Its line is found and passed on, and nothing is made of what stands there: the core has one loop, and all of them together
/// are a megabyte.
fn schemas(command: CommandName) -> Schemas {
    let name = format!("\n\"{command}\": ");
    let from = SCHEMAS.find(&name).expect("every command has a line") + name.len();
    let line = SCHEMAS[from..].lines().next().unwrap_or_default();
    serde_json::from_str(line.trim_end_matches(',')).expect("made by `deckhand-gen`")
}

impl Handle for Help {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<HelpReply> {
        let see = cx.see();
        let given = Given(see.model);
        let asker = see.who.asker(&given);
        // (what `deckhand` does by itself is for whoever runs that, and it prints its own help)
        let theirs = |named: &Named| if let Named::Command(command) = named { Some(*command).filter(|it| offers(asker, *it)) } else { None };
        let typed: Vec<_> = self.command.iter().flat_map(|words| words.as_str().split_whitespace()).map(String::from).collect();
        let text = help::help(&typed, |named| theirs(&named).is_some())?;
        let (about, is_alone) = match help::find(&typed)? {
            Topic::All => (Named::all().collect(), false),
            Topic::Group(_, within) => (within, false),
            Topic::One(named) => (vec![named], true),
        };
        let row = |command: CommandName| {
            let with_loss = Target { harmless: false, ..Target::easiest(command) };
            let alone = is_alone.then(|| schemas(command));
            let (arguments, reply) = alone.map_or((None, None), |its| (Some(its.arguments), Some(its.reply)));
            HelpRow {
                command: OrNew::Known(command),
                about: command.about().into(),
                asks_first: decide(asker, command, &with_loss) == Verdict::Ask,
                arguments,
                reply,
                example: given::example(command).filter(|_| is_alone).map(|it| Typed::of(&it)),
            }
        };
        Ok(HelpReply { text, commands: about.iter().filter_map(theirs).map(row).collect() }.into())
    }
}
