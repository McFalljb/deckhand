//! `help`: what whoever asks may do now, by the program that runs. Every word of it is the catalogue's.

use std::{collections::BTreeMap, sync::LazyLock};

use deckhand_protocol::{
    authority::{asks_first, offers},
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

use super::Toolset;
use crate::engine::{Cx, Handle, Outcome, tokens::Given};

/// Of each command the line that `deckhand-gen` made of its schemas. Nothing is made of what stands there but for the one that is
/// asked for: the core has one loop, and all of them together are a megabyte.
static LINES: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
    let lines = include_str!("../../../../schema/v2/commands.schema.json").lines();
    lines.filter_map(|line| line.strip_prefix('"')?.trim_end_matches(',').split_once("\": ")).collect()
});
#[derive(Deserialize)]
struct Schemas {
    arguments: Typed,
    reply: Typed,
}
fn schemas(command: CommandName) -> Schemas {
    serde_json::from_str(LINES[command.as_str()]).expect("made by `deckhand-gen`")
}

impl Handle<Toolset> for Help {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<HelpReply> {
        let see = cx.see();
        let given = Given(see.model);
        let asker = see.who.asker(&given);
        // (what `deckhand` does by itself is for whoever runs that, and it prints its own help)
        let theirs = |named: &Named| if let Named::Command(command) = named { Some(*command).filter(|it| offers(asker, *it)) } else { None };
        let typed: Vec<_> = self.command.iter().flat_map(|words| words.as_str().split_whitespace()).map(String::from).collect();
        let text = help::help(&typed, |named| theirs(&named).is_some())?;
        let (about, is_alone) = match help::find(&typed, |named| theirs(&named).is_some())? {
            Topic::All => (Named::all().collect(), false),
            Topic::Group(_, within) => (within, false),
            Topic::One(named) => (vec![named], true),
        };
        let row = |command: CommandName| {
            let alone = is_alone.then(|| schemas(command));
            let (arguments, reply) = alone.map_or((None, None), |its| (Some(its.arguments), Some(its.reply)));
            let example = if is_alone { given::example(command).map(|it| Typed::of(&it)) } else { None };
            HelpRow { command: OrNew::Known(command), about: command.about().into(), asks_first: asks_first(asker, command), arguments, reply, example }
        };
        Ok(HelpReply { text, commands: about.iter().filter_map(theirs).map(row).collect() }.into())
    }
}
