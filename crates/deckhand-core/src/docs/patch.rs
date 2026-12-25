//! Telling those who have a document open what became of it.
//!
//! **Nobody misses a batch without a word.** A link gets every one, in order. One that is too large for a message goes as
//! `doc.anew`. A link that isn't read is cut by its outbox (`engine/outbox.rs`), and then its views are gone, too: the client
//! comes back, and has to open the document again.

use std::{collections::BTreeSet, sync::Arc};

use deckhand_protocol::{
    id::DocId,
    limits::FRAME_BYTES_MAX,
    message::{CoreMessage, DocAnew, DocPatch, write},
    number::Serial,
};

use super::{
    edit::{self, Edit},
    open,
};
use crate::{
    engine::{Cx, io::LinkId},
    workspace::{self, For},
};

/// The batch that made its last revision, to everybody with a view of it. `not_to`: whoever has it already.
pub fn tell(cx: &mut Cx<'_>, id: DocId, by: Serial, edits: &Arc<[Edit]>, not_to: Option<LinkId>) {
    let links: BTreeSet<LinkId> = cx.model.docs.views.iter().filter(|((doc, ..), _)| *doc == id).map(|((_, link, _), _)| *link).collect();
    if links.iter().all(|link| Some(*link) == not_to) {
        return;
    }
    let doc = cx.model.docs.open.get(&id).expect("it was just changed");
    let (rev, place) = (doc.rev, doc.place.clone());
    let patch = CoreMessage::DocPatch(DocPatch { doc: id, rev, by, changes: edit::tell(edits), saved: doc.saved });
    let anew = CoreMessage::DocAnew(DocAnew { doc: id, rev });
    let message = if fits(&patch, edits) { patch } else { anew.clone() };
    for link in links.into_iter().filter(|link| Some(*link) != not_to) {
        let who = cx.model.engine.links().find(|(it, _)| **it == link).and_then(|(_, link)| link.caller.clone());
        if who.is_some_and(|who| workspace::reach(cx.model, &who, &place, For::Read).is_ok()) {
            cx.send(link, message.clone());
        } else {
            // (it isn't theirs to read any more: when they open it, they are told why)
            open::forget(cx, id, |of, _| of == link);
            cx.send(link, anew.clone());
        }
    }
}

/// Whether it fits into a frame. Only a very large one is written out to see.
fn fits(patch: &CoreMessage, edits: &[Edit]) -> bool {
    const FRAME: usize = FRAME_BYTES_MAX as usize;
    // (a byte takes at most six in JSON, `\u0000`, and the rest of a change less than a hundred)
    let at_most = edits.iter().map(|edit| 6 * edit.insert.len() + 100).sum::<usize>() + 1000;
    at_most <= FRAME || write(patch).len() <= FRAME
}
