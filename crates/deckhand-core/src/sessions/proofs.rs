//! What sessions, tabs and panes promise, judged by what a client is shown and what is stored.

mod every;

use std::collections::BTreeSet;

use deckhand_protocol::{command::desk::Direction, id::SplitId};

use super::{tree::Tree, *};

fn a_tab(session: u64) -> Tab {
    Tab { session: SessionId::here(session), title: Line::new("a shell").unwrap(), child: None }
}
