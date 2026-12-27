//! Changing a document's text: `doc.edit`, `doc.undo` and `doc.redo`. The core puts every batch in one order, and moves it over
//! what came since the text that its author had.

use std::sync::Arc;

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::files::{DocEdit, DocEditReply, DocRedo, DocRevReply, DocUndo},
    error::{ErrorCode, Refusal},
    id::{ClientId, DocId},
    limits::DOC_BYTES_MAX,
    number::{Count, Serial},
};

use super::{
    Docs, about,
    edit::{self, Edit, transform},
    journal, open, patch,
    undo::{self, Batch, Group, Revs, Whose, taken_back},
};
use crate::{
    engine::{Cx, Handle, Outcome},
    workspace::For,
};

/// Batches of a document that an edit can still be moved over. Whoever has an older text opens it anew.
pub const HISTORY_MAX: u64 = 4096;
/// And what they take together, for one document. The last one is always there.
pub const HISTORY_BYTES_MAX: usize = 64 << 20;

/// Whoever changes a text.
pub struct Author {
    pub whose: Whose,
    pub by: Serial,
}
impl Author {
    pub fn of(cx: &Cx<'_>) -> Self {
        Self { whose: Whose { caller: cx.caller.clone(), tab: cx.at().0 }, by: serial(cx.caller, cx.client()) }
    }
}
/// The order of texts that are put in at one place: the lower comes first. So what the user types in the window comes before a
/// browser's, and that before an agent's. Each run of a client has its own, however often its link is lost. The core's is 0.
fn serial(who: &Caller, client: Option<ClientId>) -> Serial {
    let kind = match who {
        Caller::Core {} => 0,
        Caller::UserHere {} => 1,
        Caller::UserInBrowser { .. } => 2,
        Caller::UserElsewhere { .. } => 3,
        Caller::Agent { .. } | Caller::Sandboxed { .. } | Caller::Script {} | Caller::Plugin { .. } | Caller::App { .. } | Caller::TabHost { .. } => 4,
    };
    let run = client.map_or(0, |client| client.0 & ((1 << 60) - 1));
    Serial::new(kind << 60 | run).expect("less than 2^63")
}

/// What a batch is to the undo.
pub enum How {
    Edit(Option<Serial>),
    /// The whole text is another one now: its file's, or that of a copy. Whoever asked for it can take that back. If nobody did, since the
    /// document follows its file, nobody can.
    Another {
        is_in_file: bool,
    },
    /// These were done, and are taken back.
    Undoes(Revs),
    /// These took something back, and are taken back.
    Redoes(Revs),
}

/// Makes the next revision: the whole batch, or nothing of it. `edits` are of the text as it is.
pub fn take(cx: &mut Cx<'_>, id: DocId, author: Author, edits: Vec<Edit>, how: How) -> Result<Count, Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    let text = doc.text.after(&edits);
    if text.len() as u64 > DOC_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "The document would be too large."));
    }
    let Author { whose, by } = author;
    let back = doc.text.inverse(&edits).into();
    let edits: Arc<[Edit]> = edits.into();
    // (whoever changes it gets their answer instead, but for what they can't know: what an undo came to)
    let not_to = if matches!(how, How::Edit(_)) { cx.link() } else { None };
    let docs = &mut cx.model[Docs];
    let doc = docs.open.change(&id).expect("just seen");
    doc.text = text;
    doc.rev = Count::new(doc.rev.get() + 1).expect("nobody types so much");
    let (rev, new) = (doc.rev, Revs::one(doc.rev.get()));
    let (caller, is_asked) = (whose.caller.clone(), whose.caller != Caller::Core {});
    if let How::Another { is_in_file: true } = how {
        // (whoever is told of this batch is told that it is saved)
        doc.saved = Some(rev);
    }
    let undoes = match how {
        How::Another { .. } if !is_asked => None,
        How::Another { .. } => {
            undo::push(&mut doc.undo, Group { whose, by, group: None, revs: new });
            None
        }
        How::Edit(group) => {
            if doc.redo.iter().any(|it| it.whose == whose) {
                Arc::make_mut(&mut doc.redo).retain(|it| it.whose != whose);
            }
            if !group.is_some_and(|group| undo::goes_on(&mut doc.undo, &whose, by, group, rev.get())) {
                undo::push(&mut doc.undo, Group { whose, by, group, revs: new });
            }
            None
        }
        How::Undoes(revs) => {
            undo::push(&mut doc.redo, Group { whose, by, group: None, revs: new });
            Some(revs)
        }
        How::Redoes(revs) => {
            undo::push(&mut doc.undo, Group { whose, by, group: None, revs: new });
            Some(revs)
        }
    };
    let batch = Batch { caller, by, edits: edits.clone(), back, undoes };
    doc.history_bytes += batch.bytes();
    docs.history.insert((id, rev), batch);
    while rev.get() - doc.oldest.get() > HISTORY_MAX || doc.history_bytes > HISTORY_BYTES_MAX && doc.oldest.get() + 1 < rev.get() {
        doc.oldest = Count::new(doc.oldest.get() + 1).expect("not newer than the last");
        doc.history_bytes -= docs.history.remove(&(id, doc.oldest)).expect("the history has it").bytes();
    }
    patch::tell(cx, id, by, &edits, not_to);
    if is_asked {
        open::seen(cx, id);
    }
    journal::changed(cx, id);
    Ok(rev)
}

pub fn may_write(cx: &Cx<'_>, id: DocId) -> Result<(), Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    if doc.reach(cx.model, cx.caller, For::Write)?.readonly || doc.lossy {
        return Err(Refusal::new(ErrorCode::NoAccess, format!("{} can only be read here.", cx.see().named(&doc.place))));
    }
    Ok(())
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The document has changed too much since. Open it again, and make the edit on that text.")
}

impl Handle<Docs> for DocEdit {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Write)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocEditReply> {
        let bad = |why: &str| Refusal::new(ErrorCode::BadArguments, why);
        may_write(cx, self.doc)?;
        let (doc, author) = (cx.model[Docs].doc(self.doc)?, Author::of(cx));
        if self.changes.is_empty() && self.group.is_none() {
            return Err(bad("An edit without a step has at least one change."));
        }
        if self.base_rev > doc.rev {
            return Err(bad("The document has no such revision."));
        }
        if self.base_rev < doc.oldest {
            return Err(stale());
        }
        let since = cx.model[Docs].since(self.doc, self.base_rev);
        let len = since.iter().rev().fold(doc.text.len(), |len, (_, batch)| edit::len_before(len, &batch.edits));
        let edits = edit::read(self.changes, len).ok_or_else(|| bad("The changes aren't in order, overlap, or are outside of the text."))?;
        let edits = since.iter().fold(edits, |edits, (_, batch)| transform(&edits, &batch.edits, author.by < batch.by));
        let rebased = !since.is_empty();
        if !doc.text.takes(&edits) {
            // (moved, it can come between a `\r` and a `\n` that weren't one line end before)
            return Err(if rebased { stale() } else { bad("A change begins or ends inside a letter or a line end.") });
        }
        let rev = take(cx, self.doc, author, edits, How::Edit(self.group))?;
        Ok(DocEditReply { rev, rebased }.into())
    }
}

/// Takes back somebody's last group, or what they took back last. All of it or nothing, as one batch.
pub fn takes_back(cx: &mut Cx<'_>, id: DocId, author: Author, redo: bool) -> Outcome<DocRevReply> {
    let refuse = |why: &str| Refusal::new(ErrorCode::NotNow, why);
    may_write(cx, id)?;
    let doc = cx.model[Docs].doc(id)?;
    let stack = if redo { &doc.redo } else { &doc.undo };
    let at = stack.iter().rposition(|it| it.whose == author.whose);
    let at = at.ok_or_else(|| refuse(if redo { "There is nothing to redo." } else { "There is nothing to undo." }))?;
    let revs = stack[at].revs.clone();
    let too_much = || refuse("Too much was written since for this to be taken back.");
    if revs.first() <= doc.oldest.get() {
        return Err(too_much());
    }
    let edits = taken_back(&cx.model[Docs].since(id, doc.oldest), &revs).ok_or_else(too_much)?;
    if !doc.text.takes(&edits) {
        return Err(refuse("What was written since stands in the way of taking this back."));
    }
    let doc = cx.model[Docs].open.change(&id).expect("just seen");
    Arc::make_mut(if redo { &mut doc.redo } else { &mut doc.undo }).remove(at);
    // (the others may have deleted all of it by now. It is taken back all the same, and can be done again in its turn)
    let rev = take(cx, id, author, edits, if redo { How::Redoes(revs) } else { How::Undoes(revs) })?;
    Ok(DocRevReply { rev }.into())
}
impl Handle<Docs> for DocUndo {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Write)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocRevReply> {
        takes_back(cx, self.doc, Author::of(cx), false)
    }
}
impl Handle<Docs> for DocRedo {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Write)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocRevReply> {
        takes_back(cx, self.doc, Author::of(cx), true)
    }
}
