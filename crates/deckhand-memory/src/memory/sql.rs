//! `memory.sql`: one query of somebody's own, over a copy of what they see and nothing else.

use deckhand_files::sqlite::{
    memory::Most,
    query::{QueryLimits, Value},
};
use deckhand_protocol::{
    authority::{Is, Target},
    command::library::{Cell, MemorySql, SqlReply},
    error::{ErrorCode, Refusal},
    text::Line,
};

use super::{
    Memory, Owner, Sees,
    ask::{Ask, Before, Got, Question, asks, tells},
    index::finds,
    note::{about, notes},
};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::PAGE_BYTES_MAX,
    workspace,
};

/// So many rows, if they don't say how many, and at most.
const ROWS: u32 = 50;
const ROWS_MAX: u32 = 1000;
/// The newest that one query looks at.
const MOST: Most = if cfg!(test) { Most { chats: 50, entries: 50 } } else { Most { chats: 2000, entries: 20_000 } };
pub(super) const BLOCKS_MAX: usize = if cfg!(test) { 20 } else { 2000 };
const LIMITS: QueryLimits =
    QueryLimits { sql_bytes: 16 << 10, value_bytes: 256 << 10, columns: 100, depth: 50, selects: 20, steps: 100_000_000, rows: ROWS as usize, bytes: PAGE_BYTES_MAX, memory: 256 << 20 };

impl Question for MemorySql {
    type Reply = SqlReply;
    fn ask(&self, cx: &Cx<'_>, sees: &Sees) -> Result<Ask, Refusal> {
        let Some(query) = &self.query else { return Ok(Ask::Tables) };
        let rows = self.limit.map_or(ROWS, |limit| limit.get().min(ROWS_MAX)) as usize;
        if self.conversation.as_ref().is_some_and(|it| it.machine.is_some()) {
            return Err(Refusal::new(ErrorCode::BadArguments, "That conversation is on another machine."));
        }
        let see = cx.see();
        let mut copy = finds(cx.model, cx.now(), sees);
        copy.labels = if see.is_elsewhere() {
            let folders = notes(cx.model, sees)?.filter_map(|(_, note)| match &note.owner {
                Owner::Folder(at) | Owner::Project(at) => Some(at),
                Owner::Everyone | Owner::Unknown => None,
            });
            Some(workspace::mains(cx.model).map(|(_, at)| at).chain(folders).map(|at| (at.clone().into(), see.named(at))).collect())
        } else {
            None
        };
        Ok(Ask::Sql {
            sees: copy,
            query: query.as_str().into(),
            only: self.conversation.as_ref().map(|it| it.local.to_string()),
            most: MOST,
            blocks: (vec![], true),
            limits: QueryLimits { rows, ..LIMITS },
        })
    }
    fn answer(self, _: &mut Cx<'_>, _: Before, got: Got) -> Outcome<SqlReply> {
        Ok(match got {
            Got::Tables(tables) => SqlReply { columns: vec![], rows: vec![], truncated: false, chats_left_out: false, tables: Some(tables) },
            Got::Rows(answer, is_cut) => {
                let answer = answer?;
                SqlReply {
                    columns: answer.columns.iter().map(|name| Line::cleaned(&tells(name)).as_str().into()).collect(),
                    rows: answer.rows.into_iter().map(|row| row.into_iter().map(cell).collect()).collect(),
                    truncated: answer.is_cut,
                    chats_left_out: is_cut,
                    tables: None,
                }
            }
            _ => unreachable!("a query was asked"),
        }
        .into())
    }
}
fn cell(value: Value) -> Cell {
    match value {
        Value::Null => Cell::Nothing(()),
        Value::Integer(n) => Cell::whole(n),
        Value::Real(n) => Cell::Number(n),
        Value::Text(text) => Cell::Text(tells(&text)),
        Value::Blob(bytes) => Cell::Text(format!("({} bytes)", bytes.len())),
    }
}
impl Handle<Memory> for MemorySql {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Deckhand, |_| Ok(()))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SqlReply> {
        asks(cx, self)
    }
}
