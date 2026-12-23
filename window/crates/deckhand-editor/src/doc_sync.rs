//! The window's side of one core document (src/core/doc_service.odin holds the text and is the one
//! sequencer; the wire: src/core/doc_wire.odin; the Odin window's own side: src/doc_client.odin).
//! No GPUI and no socket here: [`DocSync::poll`] gives the next command to send, and replies and
//! patches come in through [`DocSync::on_reply`] and [`DocSync::on_patch`].
//!
//! ```text
//! conf ──queue[0]──queue[1]──…──▶ text ──outbox[view]──▶ a view's own text
//! ```
//!
//! `conf` is the core's text at `rev`. What the user did since waits in `queue`, in order: edits
//! (one item per undo group) and commands between them (undo, save, …), so an undo or a save acts
//! on exactly the text the user saw. One command is out at a time, always the queue's front.
//! Another client's batch lands on `conf` and is moved over every queued edit, with the core's own
//! rule (the lower link_serial's insert first at one place), then over what each view has not
//! taken yet. A revision gap, a batch that does not fit, a stale base or a lost reply opens the
//! document again and puts the unsent edits back on its text.
//!
//! When a core that has nothing of the unsaved text opened a file that had changed, the document is
//! *held*: `conf` goes on following the core, but `text` is the user's alone, tied to it by nothing,
//! and no edit or save waits or goes, until the user keeps the text, reloads, or closes the last tab.
//! So it is too when a snapshot is so different that whether it has what our unsent edits take out
//! cannot be told. (What they put in goes in all the same, and what is new there stays.) And so when the
//! core has forgotten whether it took an edit: Compare has the file then, not what others did unsaved.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use deckhand_wire::WindowCommand;
use deckhand_wire::doc::{DocOp, DocPatch, doc_serial_parse};
use deckhand_wire::msg::out;
use deckhand_wire::result::CommandResult;
use gpui_kit::component::input::Rope;
use serde::{Deserialize, Serialize};

use crate::ops::{self, Op};
use crate::settings::{Tidied, Tidy, tidied};

/// doc_edit's limits as the core has them (DOC_BATCH_OPS_MAX) and as doc_client.odin sends them
/// (DOC_PART_MAX: half of DOC_BATCH_BYTES_MAX).
pub const BATCH_OPS_MAX: usize = 1000;
pub const BATCH_BYTES_MAX: usize = 512 << 10;
/// Typing within this joins one undo step (EDITOR_UNDO_BURST).
const UNDO_BURST: Duration = Duration::from_millis(1000);
/// A doc_open that failed waits this long before the next try, doubling.
const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_MAX: Duration = Duration::from_secs(5);

const STALE_BASE: &str = "stale_base";
const MISSING: &str = "the file is gone from disk";

/// A document command, as the core decodes it (src/core/command_table.odin).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DocCommand {
    DocOpen {
        path: String,
        #[serde(skip_serializing_if = "is_zero")]
        tab_id: u64,
        attach: bool,
        interactive: bool,
    },
    DocEdit {
        doc_id: u64,
        base_rev: u64,
        ops: Vec<DocOp>,
        group: u64,
    },
    DocSave {
        doc_id: u64,
        rev: u64,
        #[serde(skip_serializing_if = "String::is_empty")]
        overwrite_disk: String,
    },
    DocReload {
        doc_id: u64,
    },
    DocKeep {
        doc_id: u64,
    },
    DocUndo {
        doc_id: u64,
    },
    DocRedo {
        doc_id: u64,
    },
    DocCompare {
        doc_id: u64,
        against: String,
    },
    DocClose {
        doc_id: u64,
        #[serde(skip_serializing_if = "is_zero")]
        tab_id: u64,
        discard: bool,
    },
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl DocCommand {
    /// The whole message for [`deckhand_wire::Transport::send_json`]. The reply is the
    /// `CoreMsg::Result` with this `id`. A reload goes as the window's own command: the user chose
    /// it, so the core does not ask again.
    pub fn frame(&self, id: &str) -> String {
        match self {
            DocCommand::DocReload { doc_id } => out::window_command(id, &WindowCommand::DocReload { doc_id: *doc_id, confirm: String::new() }, true),
            _ => out::command(id, &serde_json::to_string(self).expect("a document command always encodes"), true, ""),
        }
    }
}

/// doc_open's data.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Snapshot {
    doc_id: u64,
    rev: u64,
    saved_rev: u64,
    dirty: bool,
    readonly: bool,
    eol: String,
    link_serial: String,
    mine_rev: u64,
    history_rev: u64,
    text: String,
}

/// The fields of the other commands' data that matter here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Ack {
    rev: u64,
    saved_rev: u64,
    text: String,
}

/// State.docs' row of a document (Doc_Row): what changes without a doc.patch, such as a save from
/// a browser or a file that changed on disk.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DocRow {
    pub id: u64,
    pub path: String,
    /// The editor tabs that show it.
    pub tabs: Vec<u64>,
    pub rev: u64,
    pub saved_rev: u64,
    pub dirty: bool,
    pub conflict: bool,
    pub missing: bool,
    /// Whether the core keeps its unsaved text (Doc_Recovery); "excluded_sensitive": it may hold a secret.
    pub recovery: String,
}

impl DocRow {
    /// The core's word that the file may hold a secret; so too one that this window does not know.
    fn is_secret(&self) -> bool {
        !matches!(self.recovery.as_str(), "eligible" | "excluded_size" | "excluded_readonly" | "off_storage")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SyncEvent {
    /// The first snapshot is here.
    Opened,
    /// The views have batches to take ([`DocSync::take_remote`]).
    Remote,
    Saved,
    /// The user's save left the text as it is: tidying it could not have been undone in one step.
    /// Said once of a document.
    Untidied,
    /// What became of the save, reload or keep that [`DocSync::save_op`], [`DocSync::reload_op`] or
    /// [`DocSync::keep_op`] gave this number: said once of each, however often the core was asked,
    /// and of one that never went to it too.
    OpOver {
        op: u64,
        end: OpEnd,
    },
    /// The file changed on disk under unsaved edits: compare, then reload or keep.
    Conflict,
    /// doc_compare's text.
    Compared {
        against: String,
        text: String,
    },
    /// A command the core refused, for the status line.
    Failed(String),
    /// The core will not open the file (binary, too large, a credential …).
    Refused(String),
    /// The last view is closed; the document can go.
    Closed,
}

/// How a save, a reload or a keep ended.
#[derive(Clone, Debug, PartialEq)]
pub enum OpEnd {
    /// The core did it, and the text here has it from this revision on.
    Done(u64),
    /// The file changed on disk: compare, then reload or keep.
    Conflict,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ViewId(u32);

/// A batch a view has to take. `own`: this window's undo or redo, so its caret goes there.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub ops: Vec<Op>,
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Edit {
        ops: Vec<Op>,
        group: u64,
    },
    Undo,
    Redo,
    /// `auto`: nobody asked for it. It never waits here: it goes at once ([`DocSync::autosave`]), and one
    /// that has to go again is asked for again. And a file that is gone stays gone.
    Save {
        op: u64,
        overwrite: &'static str,
        auto: bool,
        tidying: Tidying,
    },
    /// `over`: the text it gives up, when it was asked for while the document was held, and what
    /// was typed into it since.
    Reload {
        op: u64,
        over: Option<(Rope, Vec<Op>)>,
    },
    Keep {
        op: u64,
    },
    Compare(String),
    Close {
        tab: u64,
        discard: bool,
    },
}

/// What a save changes in the text first, as far as it is done. The change is a batch of its own on the very
/// text it was made for, or it is not made: a batch moved over another's edit could take what is no space at
/// a line's end any more. Until the core has it, it is in no text here.
#[derive(Clone, Debug, PartialEq)]
enum Tidying {
    /// The save waits to be told ([`DocSync::tidy_saves`]).
    Unknown,
    /// Once everything before the save is answered.
    Asked(Tidy),
    /// The batch is out.
    Sent(Vec<Op>),
    /// The core has it, but the text was another by then: it is taken back, and the text here is not the
    /// core's until it is opened again.
    Moved,
    /// Done, or it is not to be: the file is written.
    Over,
}

impl Item {
    /// It may go while the document is held: it neither needs our text in the core nor changes it,
    /// or it is the user's word to give that text up.
    fn passes_hold(&self) -> bool {
        matches!(self, Item::Compare(_) | Item::Close { .. } | Item::Reload { over: Some(_), .. })
    }

    /// Its number, when somebody may wait for its end ([`SyncEvent::OpOver`]).
    fn op(&self) -> Option<u64> {
        match self {
            Item::Save { op, .. } | Item::Reload { op, .. } | Item::Keep { op } => Some(*op),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sent {
    Open {
        tab: u64,
    },
    /// The queue's front, sent on this revision. `all`: a close of every view the core has of ours.
    Front {
        rev: u64,
        all: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Typing,
    Delete,
    Other,
}

/// The typing the next edit may join: one undo step.
struct Burst {
    kind: Kind,
    carets: Vec<usize>,
    at: Instant,
}

/// Batches sent, taken and re-opened: tests check that each path ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub sent: usize,
    pub acks: usize,
    pub patches: usize,
    pub snapshots: usize,
    pub retries: usize,
}

pub struct DocSync {
    path: String,
    /// Each tab showing the document, and whether the core has its attachment.
    tabs: Vec<(u64, bool)>,
    /// The core still has an attachment for tab 0, whose view closed before the others: a doc_close
    /// with no tab takes every one of ours, so it goes with the last (doc_detach).
    stray_zero: bool,
    online: bool,
    doc_id: u64,
    serial: u64,
    rev: u64,
    saved_rev: u64,
    core_dirty: bool,
    readonly: bool,
    conflict: bool,
    missing: bool,
    /// The core's word on whether the file may hold a secret (None: it has not said yet).
    secret: Option<bool>,
    /// The file had changed when a core that knows nothing of our unsaved text opened it, or a
    /// snapshot was too different to move our edits over: `text` is that text, apart from `conf`,
    /// and the queue has only items that [`Item::passes_hold`].
    held: bool,
    /// The file's text as last known (None: not known).
    disk: Option<Rope>,
    /// State's row, of a revision or a snapshot still on its way here.
    row: Option<DocRow>,
    eol: String,
    conf: Rope,
    queue: VecDeque<Item>,
    text: Numbered,
    outboxes: BTreeMap<ViewId, Vec<Batch>>,
    sent: Option<(u64, Sent)>,
    /// The front edit's reply was lost: the next snapshot says whether the core took it.
    unsure: bool,
    /// Lost the thread: open again before anything else goes out.
    need_open: bool,
    /// `conf` is a revision of this very core's document.
    same_core: bool,
    open_fails: u32,
    retry_at: Option<Instant>,
    /// The core refused an edit: nothing goes until the user edits again.
    refused_edit: bool,
    refused: Option<String>,
    burst: Option<Burst>,
    last_group: u64,
    /// How often the user changed the text here.
    changes: u64,
    /// A save was given up ([`DocSync::give_up_save`]), and nothing was typed since the text was read back from
    /// the core: nobody has seen what it is now.
    gave_up: bool,
    /// [`SyncEvent::Untidied`] was said.
    untidied: bool,
    events: Vec<SyncEvent>,
    pub counts: Counts,
    /// What a difference of two texts may take ([`ops::changes_within`]). Tests have it give up at any
    /// point: it may cost some fineness, never text.
    pub diff_steps: usize,
    /// How many such searches gave up.
    pub gave_up_searches: Cell<usize>,
}

/// Where a document's commands go. The window puts [`deckhand_wire::Transport`] behind it.
pub trait DocSink {
    /// Sends one command as message `id` ([`DocCommand::frame`]); its reply comes back through
    /// [`crate::doc_store::DocStore::on_result`]. False: there is no link now.
    fn send(&self, id: &str, command: &DocCommand) -> bool;
}

impl<F: Fn(&str, &DocCommand) -> bool> DocSink for F {
    fn send(&self, id: &str, command: &DocCommand) -> bool {
        self(id, command)
    }
}

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
/// The numbers of saves, reloads and keeps: as [`NEXT_VIEW`], no two the same in any document.
static NEXT_OP: AtomicU64 = AtomicU64::new(1);
/// Views' ids: no two the same in any document, so that [`DocSync::adopt`] can take them over.
static NEXT_VIEW: AtomicU32 = AtomicU32::new(1);

fn next_op() -> u64 {
    NEXT_OP.fetch_add(1, Ordering::Relaxed)
}

/// A text and its number, which goes with every change of it.
struct Numbered {
    text: Rope,
    id: u64,
}

impl Numbered {
    fn new(text: Rope) -> Self {
        static TEXTS: AtomicU64 = AtomicU64::new(1);
        Self { text, id: TEXTS.fetch_add(1, Ordering::Relaxed) }
    }

    fn apply(&mut self, ops: &[Op]) {
        if !ops.is_empty() {
            ops::apply(&mut self.text, ops);
            *self = Self::new(std::mem::take(&mut self.text));
        }
    }
}

impl std::ops::Deref for Numbered {
    type Target = Rope;

    fn deref(&self) -> &Rope {
        &self.text
    }
}

impl DocSync {
    /// The document of the file at `path`, shown in editor tab `tab` (0: not a tab's).
    pub fn new(path: impl Into<String>, tab: u64) -> Self {
        Self {
            path: path.into(),
            tabs: vec![(tab, false)],
            stray_zero: false,
            online: true,
            doc_id: 0,
            serial: 0,
            rev: 0,
            saved_rev: 0,
            core_dirty: false,
            readonly: false,
            conflict: false,
            missing: false,
            secret: None,
            held: false,
            disk: None,
            row: None,
            eol: "\n".into(),
            conf: Rope::new(),
            queue: VecDeque::new(),
            text: Numbered::new(Rope::new()),
            outboxes: BTreeMap::new(),
            sent: None,
            unsure: false,
            need_open: true,
            same_core: true,
            open_fails: 0,
            retry_at: None,
            refused_edit: false,
            refused: None,
            burst: None,
            last_group: 0,
            changes: 0,
            gave_up: false,
            untidied: false,
            events: Vec::new(),
            counts: Counts::default(),
            diff_steps: ops::DIFF_STEPS,
            gave_up_searches: Cell::default(),
        }
    }

    // ---- what the document is ----

    pub fn path(&self) -> &str {
        &self.path
    }
    /// 0 until the first snapshot.
    pub fn doc_id(&self) -> u64 {
        self.doc_id
    }
    /// The id the core that runs now has for it (0: not known yet).
    pub(crate) fn live_id(&self) -> u64 {
        if self.same_core { self.doc_id } else { 0 }
    }
    pub fn rev(&self) -> u64 {
        self.rev
    }
    pub fn saved_rev(&self) -> u64 {
        self.saved_rev
    }
    /// The text the user sees: the core's with everything not sent yet.
    pub fn text(&self) -> &Rope {
        &self.text
    }
    /// Which text that is, by a number no other has in this window: what was made of a text is known to be
    /// of it without reading both.
    pub fn text_id(&self) -> u64 {
        self.text.id
    }
    pub fn is_open(&self) -> bool {
        self.doc_id != 0
    }
    pub fn readonly(&self) -> bool {
        self.readonly
    }
    /// The file's own line ending ("\n" or "\r\n").
    pub fn eol(&self) -> &str {
        &self.eol
    }
    /// The file changed on disk under unsaved edits.
    pub fn conflict(&self) -> bool {
        self.conflict || self.held
    }
    /// The file is gone from disk; a save makes it again.
    pub fn missing(&self) -> bool {
        self.missing
    }
    /// Why the core would not open the file.
    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }
    /// Unsaved changes: the core's, or edits it has not got yet.
    pub fn dirty(&self) -> bool {
        self.core_dirty || self.held || self.has_edits()
    }
    /// Everything the user did has reached the core.
    pub fn settled(&self) -> bool {
        !self.held && self.queue.is_empty() && self.sent.is_none() && !self.need_open
    }
    pub fn tabs(&self) -> impl Iterator<Item = u64> + '_ {
        self.tabs.iter().map(|t| t.0)
    }
    /// How often the user changed the text here: another number, another change.
    pub fn changes(&self) -> u64 {
        self.changes
    }
    /// Whether the core says that the file may hold a secret. None: it has not said yet.
    pub fn secret(&self) -> Option<bool> {
        self.secret
    }
    /// Whether the text is unsaved, and could be written with nobody asked: nothing waits for the user to decide.
    pub fn may_autosave(&self) -> bool {
        self.dirty() && !(self.readonly || self.conflict() || self.missing || self.refused_edit || self.closing() || self.gave_up)
    }
    /// Whether what is asked for now goes at once: nothing is on its way, and nothing waits.
    pub fn idle(&self) -> bool {
        self.online && self.settled() && self.tabs.iter().all(|t| t.1)
    }
    fn has_edits(&self) -> bool {
        self.queue.iter().any(|i| matches!(i, Item::Edit { .. }))
    }
    fn difference(&self, a: &Rope, b: &Rope) -> Vec<Op> {
        self.compared(a, b).0
    }
    /// The difference, and whether the search for it got to its end.
    fn compared(&self, a: &Rope, b: &Rope) -> (Vec<Op>, bool) {
        let (ops, exact) = ops::changes_within(a, b, self.diff_steps);
        self.gave_up_searches.update(|n| n + usize::from(!exact));
        (ops, exact)
    }
    fn front_out(&self) -> bool {
        matches!(self.sent, Some((_, Sent::Front { .. })))
    }

    // ---- held ----

    /// From now on `text` is the user's to decide about. A reload asked for before gave up another
    /// text, not this one.
    fn hold(&mut self) {
        let stays = |i: &Item| i.passes_hold() && !matches!(i, Item::Reload { .. });
        if self.front_out() && !self.queue.front().is_some_and(stays) {
            self.lose_reply(); // whatever the core made of it, the next snapshot has it
        }
        self.unsure = false;
        self.refused_edit = false;
        self.burst = None;
        self.drop_queued(stays, &OpEnd::Conflict);
        if !std::mem::replace(&mut self.held, true) {
            self.events.push(SyncEvent::Conflict);
        }
    }

    /// The text is to be the document's: it goes as one edit of the core's, before anything that is
    /// not out yet (a close must not go without it).
    fn release_hold(&mut self) {
        self.release(self.difference(&self.conf, &self.text));
    }

    /// [`Self::release_hold`], when it is known what the text has that the core's has not.
    fn release(&mut self, mine: Vec<Op>) {
        self.held = false;
        if !mine.is_empty() {
            self.last_group += 1;
            self.queue.insert(usize::from(self.front_out()), Item::Edit { ops: mine, group: self.last_group });
        }
        self.assert_len();
    }

    // ---- views ----

    /// Another view of the text as it is now; its later changes come through [`Self::take_remote`].
    pub fn add_view(&mut self) -> ViewId {
        let id = ViewId(NEXT_VIEW.fetch_add(1, Ordering::Relaxed));
        self.outboxes.insert(id, Vec::new());
        id
    }

    pub fn remove_view(&mut self, view: ViewId) {
        self.outboxes.remove(&view);
    }

    /// Whether [`Self::take_remote`] has something for `view`.
    pub fn has_remote(&self, view: ViewId) -> bool {
        self.outboxes.get(&view).is_some_and(|batches| !batches.is_empty())
    }

    /// The batches `view` has not taken yet, in order. A view that cannot take them now (an input
    /// method is composing) leaves them: its own edits are moved over them meanwhile.
    pub fn take_remote(&mut self, view: ViewId) -> Vec<Batch> {
        self.outboxes.get_mut(&view).map(std::mem::take).unwrap_or_default()
    }

    /// The user's edit in `view`, on that view's text. False: not taken (not open, read-only, or
    /// not an edit of its text), and the view must show [`Self::text`] again.
    pub fn local_edit(&mut self, view: ViewId, ops: Vec<Op>, now: Instant) -> bool {
        if !self.is_open() || self.readonly {
            return false;
        }
        let Some(outbox) = self.outboxes.get_mut(&view) else { return false };
        let len = outbox.iter().fold(self.text.len() as isize, |n, r| n - ops::delta(&r.ops));
        if !ops::shape(&ops, len.max(0) as usize) {
            return false;
        }
        let mut mine = ops;
        for theirs in outbox.iter_mut() {
            (mine, theirs.ops) = ops::cross(&mine, &theirs.ops, true);
        }
        if !mine.iter().all(|o| self.text.is_char_boundary(o.at) && self.text.is_char_boundary(o.end())) {
            // never: the view's text is this one without its outbox. Show it this text again.
            outbox.clear();
            return false;
        }
        if mine.is_empty() {
            return true;
        }
        self.text.apply(&mine);
        self.deliver(&mine, Some(view), false);
        self.changes += 1;
        self.gave_up &= self.need_open;
        if self.held {
            for item in &mut self.queue {
                if let Item::Reload { over: Some((_, since)), .. } = item {
                    *since = ops::compose(since, &mine);
                }
            }
            return true;
        }
        let group = self.undo_group(&mine, now);
        self.refused_edit = false;
        self.queue_edit(mine, group);
        true
    }

    /// An edit that a command makes, not the user in a text they see: nothing follows from it for the autosave.
    pub fn replace_edit(&mut self, view: ViewId, ops: Vec<Op>, now: Instant) -> bool {
        let gave_up = self.gave_up;
        let took = self.local_edit(view, ops, now);
        self.gave_up = gave_up;
        took
    }

    /// The user's edit on [`Self::text`], which has it, waits to go.
    fn queue_edit(&mut self, mine: Vec<Op>, group: u64) {
        let front_out = self.front_out() || self.unsure;
        let joins = self.queue.len() > usize::from(front_out);
        match self.queue.back_mut() {
            Some(Item::Edit { ops, group: g }) if joins && *g == group => *ops = ops::compose(ops, &mine),
            _ => self.queue.push_back(Item::Edit { ops: mine, group }),
        }
        self.drop_empty_edits(); // typed and deleted again
        self.assert_len();
    }

    /// The core joins a group only by its id: never one an earlier window used.
    fn new_group(&mut self) -> u64 {
        let micros = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
        self.last_group = micros.max(self.last_group + 1);
        self.last_group
    }

    /// A run of typing, or of deleting, at the same carets is one undo step.
    fn undo_group(&mut self, ops: &[Op], now: Instant) -> u64 {
        let kind = if ops.iter().all(|o| o.del == 0 && !o.ins.contains('\n')) {
            Kind::Typing
        } else if ops.iter().any(|o| !o.ins.is_empty()) {
            Kind::Other
        } else {
            Kind::Delete
        };
        let joins = self.burst.as_ref().is_some_and(|b| {
            let carets = || b.carets.iter().copied();
            let here = ops.iter().map(|o| o.at).eq(carets()) || (kind == Kind::Delete && ops.iter().map(Op::end).eq(carets()));
            kind != Kind::Other && kind == b.kind && here && now.duration_since(b.at) < UNDO_BURST
        });
        let group = if joins { self.last_group } else { self.new_group() };
        let mut shift = 0isize;
        let carets = ops
            .iter()
            .map(|o| {
                let at = o.at.saturating_add_signed(shift) + o.ins.len();
                shift += o.ins.len() as isize - o.del as isize;
                at
            })
            .collect();
        self.burst = Some(Burst { kind, carets, at: now });
        group
    }

    /// The next edit starts an undo step, wherever it is.
    pub fn end_burst(&mut self) {
        self.burst = None;
    }

    // ---- what the user asks ----

    fn ask(&mut self, item: Item) {
        self.burst = None;
        self.queue.push_back(item);
    }
    /// Only what `stays` is still to go; what has a number and does not ends so.
    fn drop_queued(&mut self, mut stays: impl FnMut(&Item) -> bool, end: &OpEnd) {
        let events = &mut self.events;
        self.queue.retain(|i| {
            let stay = stays(i);
            if let (false, Some(op)) = (stay, i.op()) {
                events.push(SyncEvent::OpOver { op, end: end.clone() });
            }
            stay
        });
    }
    /// Undoes this window's last step; other clients' edits stay. The text comes back as a patch.
    /// Nothing while held: the core's steps are not of this text.
    pub fn undo(&mut self) {
        if !self.held {
            self.ask(Item::Undo);
        }
    }
    /// As [`Self::undo`].
    pub fn redo(&mut self) {
        if !self.held {
            self.ask(Item::Redo);
        }
    }
    pub fn save(&mut self) {
        self.save_op(Some(Tidy::default()));
    }
    /// [`Self::save`], and the number [`SyncEvent::OpOver`] tells its end by. None: held, so there
    /// is no save. `tidy`: what it does to the text first; None: that is not known yet, and it waits
    /// for [`Self::tidy_saves`].
    pub fn save_op(&mut self, tidy: Option<Tidy>) -> Option<u64> {
        if self.held {
            self.events.push(SyncEvent::Conflict); // as the core answers one
            return None;
        }
        self.refused_edit = false;
        let op = next_op();
        self.ask(Item::Save { op, overwrite: "", auto: false, tidying: tidy.map_or(Tidying::Unknown, Tidying::Asked) });
        Some(op)
    }
    /// Whether a save waits to be told what it does to the text.
    pub fn waits_for_tidy(&self) -> bool {
        self.queue.iter().any(|i| matches!(i, Item::Save { tidying: Tidying::Unknown, .. }))
    }
    pub fn tidy_saves(&mut self, tidy: Tidy) {
        for item in &mut self.queue {
            if let Item::Save { tidying: tidying @ Tidying::Unknown, .. } = item {
                *tidying = Tidying::Asked(tidy);
            }
        }
    }
    /// A save nobody asked for, of the text as it is. Whoever asks has looked whether it may go
    /// ([`Self::may_autosave`]) and goes ([`Self::idle`]): None if not. The core refuses it over a file that is
    /// another by now, as it does any, and this one makes no file that is gone.
    pub fn autosave(&mut self) -> Option<u64> {
        if !(self.idle() && self.may_autosave()) {
            return None;
        }
        let op = next_op();
        self.ask(Item::Save { op, overwrite: "", auto: true, tidying: Tidying::Over });
        Some(op)
    }
    /// The file's text replaces the document's; the user chose it. Text that is held stays until the
    /// core has done it: it may refuse, or never answer.
    pub fn reload(&mut self) {
        self.reload_op();
    }
    /// [`Self::reload`], and the number [`SyncEvent::OpOver`] tells its end by: that of the one it
    /// joins, when the text is held and a reload is asked for already.
    pub fn reload_op(&mut self) -> u64 {
        if self.held {
            for item in &mut self.queue {
                if let Item::Reload { op, over } = item {
                    *over = Some((self.text.clone(), Vec::new())); // what was typed between goes too
                    return *op;
                }
            }
        }
        let op = next_op();
        self.ask(Item::Reload { op, over: self.held.then(|| (self.text.clone(), Vec::new())) });
        op
    }
    /// The core reloaded the file, and `over` was held: `conf` is the text, with what was `typed`
    /// since the reload was asked for. It stays held when `conf` is so different that whether it has
    /// what was taken out since cannot be told.
    fn give_up(&mut self, over: &Rope, typed: &[Op]) {
        let (back, exact) = self.compared(over, &self.conf);
        if !exact && ops::overlap(typed, &back, false) {
            self.events.push(SyncEvent::Conflict);
            return;
        }
        let (mut typed, back) = ops::cross(typed, &back, true);
        // (what was taken out and typed again is no edit, where the reloaded text has it)
        typed.retain(|o| self.conf.slice(o.at..o.end()) != *o.ins);
        self.text.apply(&back);
        self.deliver(&back, None, false);
        self.release(typed);
    }
    /// The conflict goes and the text stays, unsaved: the next save writes over the file.
    pub fn keep_mine(&mut self) {
        self.keep_op();
    }
    /// [`Self::keep_mine`], and the number [`SyncEvent::OpOver`] tells its end by. None: there is
    /// nothing to ask the core, only the text to send.
    pub fn keep_op(&mut self) -> Option<u64> {
        if self.held {
            let mut out = self.front_out();
            self.drop_queued(|i| std::mem::take(&mut out) || !matches!(i, Item::Reload { .. }), &OpEnd::Failed("not reloaded: the text here was kept instead".into()));
            self.release_hold();
            if !self.conflict {
                return None; // one found here is not the core's: it has read the file as it is now
            }
        }
        let op = next_op();
        self.ask(Item::Keep { op });
        Some(op)
    }
    /// `against`: "disk" or "recovery"; the text comes as [`SyncEvent::Compared`].
    pub fn compare(&mut self, against: &str) {
        self.ask(Item::Compare(against.into()));
    }
    /// Shows the document in another tab too.
    pub fn open_tab(&mut self, tab: u64) {
        if !self.tabs().any(|t| t == tab) {
            self.tabs.push((tab, false));
        }
    }
    /// The tab closed: its typing goes first, then its view. With `discard`, the last one's unsaved
    /// text goes too (the user confirmed); else the core keeps it.
    pub fn close_tab(&mut self, tab: u64, discard: bool) {
        if self.tabs().any(|t| t == tab) {
            self.ask(Item::Close { tab, discard });
        }
    }
    /// Every tab is closing: a file opened again now is another document.
    pub fn closing(&self) -> bool {
        self.tabs().all(|tab| self.queue.iter().any(|i| matches!(i, Item::Close { tab: t, .. } if *t == tab)))
    }
    /// Every tab is closing and its unsaved text is to go: not unsaved work any more.
    pub fn discarding(&self) -> bool {
        self.tabs().all(|tab| self.queue.iter().any(|i| matches!(i, Item::Close { tab: t, discard: true } if *t == tab)))
    }

    // ---- the link ----

    /// The link to the core is gone: a reply still out never comes.
    pub fn link_lost(&mut self) {
        self.online = false;
        self.need_open = true;
        self.lose_reply();
    }

    /// The link is back. `same_core`: the core that ran before (a restarted one gives out its
    /// document ids again, and its history says nothing of ours).
    pub fn link_up(&mut self, same_core: bool) {
        self.online = true;
        self.need_open = true;
        self.same_core &= same_core;
        self.open_fails = 0;
        self.retry_at = None;
        if !same_core {
            self.detached();
            self.row = None;
        }
    }

    /// The core has none of our attachments.
    fn detached(&mut self) {
        self.stray_zero = false;
        for t in &mut self.tabs {
            t.1 = false;
        }
    }

    fn lose_reply(&mut self) {
        let Some((_, Sent::Front { .. })) = self.sent.take() else { return };
        self.need_open = true;
        if let Some(Tidying::Sent(_) | Tidying::Moved) = self.tidying() {
            return self.give_up_save();
        }
        match self.queue.front() {
            Some(Item::Edit { .. }) => self.unsure = true,
            Some(Item::Save { auto: true, .. }) => drop(self.queue.pop_front()),
            Some(Item::Save { .. } | Item::Close { .. }) => {} // done again: neither does harm twice
            _ => {
                // an undo or a reload may have run: never twice
                let op = self.queue.pop_front().and_then(|i| i.op());
                self.events.extend(op.map(|op| SyncEvent::OpOver { op, end: OpEnd::Failed("the core did not answer".into()) }));
            }
        }
    }

    /// The save's own batch may be in the core's text, where nobody meant it: nothing is written, neither by
    /// this save nor by those behind it nor by itself, until the user goes on in the text as it was read back.
    fn give_up_save(&mut self) {
        let why = "The file was not saved: Deckhand could not make sure of the text while tidying it. Look at it, and save it again";
        self.drop_queued(|i| !matches!(i, Item::Save { .. }), &OpEnd::Failed(why.into()));
        self.events.push(SyncEvent::Failed(why.into()));
        (self.need_open, self.gave_up) = (true, true);
    }

    /// How far the save at the queue's front is with the text.
    fn tidying(&mut self) -> Option<&mut Tidying> {
        match self.queue.front_mut() {
            Some(Item::Save { tidying, .. }) => Some(tidying),
            _ => None,
        }
    }

    /// The batch a save sends first, on the text as the core has it now. None: the text is as it should be,
    /// or cannot be tidied in one step that can be undone, or the user went on typing, or the core has not said
    /// that the file holds no secret.
    fn tidy_front(&mut self) -> Option<DocCommand> {
        let Some(Tidying::Asked(tidy)) = self.tidying().cloned() else { return None };
        let ops = match tidied(&self.conf, tidy, &self.eol) {
            _ if self.has_edits() || self.secret != Some(false) => Vec::new(),
            Tidied::Ops(ops) => ops,
            Tidied::TooMuch => {
                if !std::mem::replace(&mut self.untidied, true) {
                    self.events.push(SyncEvent::Untidied);
                }
                Vec::new()
            }
        };
        let wire: Vec<DocOp> = ops.iter().map(Op::to_wire).collect();
        *self.tidying()? = if ops.is_empty() { Tidying::Over } else { Tidying::Sent(ops) };
        // (always a step of its own: one undo gives the text back as it was)
        (!wire.is_empty()).then(|| DocCommand::DocEdit { doc_id: self.doc_id, base_rev: self.rev, ops: wire, group: self.new_group() })
    }

    /// When [`Self::poll`] has something to send only later (a doc_open that failed).
    pub fn retry_at(&self) -> Option<Instant> {
        self.retry_at.filter(|_| self.online && self.sent.is_none())
    }

    /// The next command to send, with the number its reply must carry.
    pub fn poll(&mut self, now: Instant) -> Option<(u64, DocCommand)> {
        if let Some(why) = self.refused.clone() {
            self.drop_queued(|i| i.op().is_none(), &OpEnd::Failed(why));
            // the core has no view of it to close
            for item in std::mem::take(&mut self.queue) {
                if let Item::Close { tab, .. } = item {
                    self.tab_closed(tab);
                }
            }
            return None;
        }
        if !self.online || self.sent.is_some() {
            return None;
        }
        let first = self.tabs.first()?.0;
        let fresh = self.tabs.iter().find(|t| !t.1).map(|t| t.0);
        let (sent, cmd) = if let Some(Tidying::Moved) = self.tidying() {
            (Sent::Front { rev: self.rev, all: false }, DocCommand::DocUndo { doc_id: self.doc_id })
        } else if self.need_open || fresh.is_some() {
            if self.retry_at.is_some_and(|t| now < t) {
                return None;
            }
            self.retry_at = None;
            let tab = fresh.unwrap_or(first);
            (Sent::Open { tab }, DocCommand::DocOpen { path: self.path.clone(), tab_id: tab, attach: true, interactive: true })
        } else {
            let cmd = self.front_command()?;
            (Sent::Front { rev: self.rev, all: matches!(cmd, DocCommand::DocClose { tab_id: 0, .. }) }, cmd)
        };
        let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        self.sent = Some((id, sent));
        Some((id, cmd))
    }

    fn front_command(&mut self) -> Option<DocCommand> {
        let doc_id = self.doc_id;
        loop {
            self.drop_empty_edits(); // one refused after another's batch left nothing of it
            if self.refused_edit {
                // only a close that gives the edit up may pass it
                let ix = self.queue.iter().position(|i| matches!(i, Item::Close { discard: true, .. }))?;
                let close = self.queue.remove(ix)?;
                self.queue.push_front(close);
            }
            if self.tabs.len() == 1 || !matches!(self.queue.front(), Some(Item::Close { tab: 0, .. })) {
                break;
            }
            self.queue.pop_front();
            self.stray_zero = true;
            self.tab_closed(0);
        }
        if self.held && self.tabs.len() == 1 && !self.discarding() && matches!(self.queue.front(), Some(Item::Close { discard: false, .. })) {
            self.release_hold(); // closed with no decision: the core keeps the text, unsaved
        }
        if let Some(Item::Edit { ops, group }) = self.queue.front_mut() {
            let group = *group;
            let (part, rest) = ops::split(ops::snap(&self.conf, std::mem::take(ops)), BATCH_OPS_MAX, BATCH_BYTES_MAX);
            let wire = part.iter().map(Op::to_wire).collect();
            *ops = part;
            if !rest.is_empty() {
                self.queue.insert(1, Item::Edit { ops: rest, group });
            }
            self.counts.sent += 1;
            return Some(DocCommand::DocEdit { doc_id, base_rev: self.rev, ops: wire, group });
        }
        if let Some(Tidying::Unknown) = self.tidying() {
            return None;
        }
        if let Some(edit) = self.tidy_front() {
            return Some(edit);
        }
        Some(match self.queue.front()? {
            Item::Edit { .. } => unreachable!("taken above"),
            Item::Undo => DocCommand::DocUndo { doc_id },
            Item::Redo => DocCommand::DocRedo { doc_id },
            Item::Save { overwrite, .. } => DocCommand::DocSave { doc_id, rev: self.rev, overwrite_disk: (*overwrite).into() },
            Item::Reload { .. } => DocCommand::DocReload { doc_id },
            Item::Keep { .. } => DocCommand::DocKeep { doc_id },
            Item::Compare(against) => DocCommand::DocCompare { doc_id, against: against.clone() },
            Item::Close { tab, discard } => {
                let last = self.tabs.len() == 1;
                DocCommand::DocClose { doc_id, tab_id: if last && self.stray_zero { 0 } else { *tab }, discard: *discard && last }
            }
        })
    }

    pub fn take_events(&mut self) -> Vec<SyncEvent> {
        std::mem::take(&mut self.events)
    }

    /// The reply to request `id` (None: it will not come). False: not this document's request.
    pub fn on_reply(&mut self, id: u64, result: Option<&CommandResult>, now: Instant) -> bool {
        if self.sent.is_none_or(|(sent, _)| sent != id) {
            return false;
        }
        let Some(r) = result.filter(|r| !r.pending) else {
            if matches!(self.sent, Some((_, Sent::Open { .. }))) {
                self.open_failed("the core did not answer", now);
            }
            self.lose_reply();
            return true;
        };
        let (_, sent) = self.sent.take().expect("checked above");
        match sent {
            Sent::Open { tab } => match serde_json::from_str::<Snapshot>(r.data_text()) {
                Ok(s) if r.ok && s.doc_id != 0 => self.on_snapshot(tab, s),
                _ if !r.ok && !self.is_open() => {
                    self.refused = Some(r.error.clone());
                    self.events.push(SyncEvent::Refused(r.error.clone()));
                }
                _ => self.open_failed(if r.ok { "the document did not open" } else { &r.error }, now),
            },
            Sent::Front { rev, all } => self.on_front(rev, all, r),
        }
        self.take_row();
        self.assert_len();
        true
    }

    fn open_failed(&mut self, why: &str, now: Instant) {
        self.need_open = true;
        self.retry_at = Some(now + (RETRY_FIRST * (1 << self.open_fails.min(16))).min(RETRY_MAX));
        self.open_fails += 1;
        if self.open_fails == 1 {
            self.events.push(SyncEvent::Failed(why.into()));
        }
    }

    fn on_front(&mut self, sent_rev: u64, all: bool, r: &CommandResult) {
        let ack: Ack = serde_json::from_str(r.data_text()).unwrap_or_default();
        let mut front = self.queue.pop_front().expect("the front is out");
        if !r.ok && r.error == "no such document" && !matches!(front, Item::Close { .. }) {
            // the core let it go: open it again, then this
            if !matches!(front, Item::Save { auto: true, .. }) {
                self.queue.push_front(front);
            }
            self.need_open = true;
            if let Some(Tidying::Sent(_) | Tidying::Moved) = self.tidying() {
                self.give_up_save();
            }
            return;
        }
        if let Item::Save { tidying: tidying @ (Tidying::Sent(_) | Tidying::Moved), .. } = &mut front {
            let stays = *tidying == Tidying::Moved && !r.ok;
            match std::mem::replace(tidying, Tidying::Over) {
                Tidying::Sent(ops) if r.ok && self.rev == sent_rev && ack.rev == self.rev + 1 && !self.has_edits() => {
                    ops::apply(&mut self.conf, &ops);
                    (self.rev, self.core_dirty) = (ack.rev, true);
                    self.rebase_queue(ops, false, false);
                }
                // another's edit came before it, or the user went on typing
                Tidying::Sent(_) if r.ok => {
                    *tidying = Tidying::Moved;
                    self.need_open = true;
                }
                Tidying::Sent(_) => self.need_open |= r.error == STALE_BASE,
                _ => {} // it is taken back, and the text comes with the snapshot
            }
            self.queue.push_front(front);
            if stays {
                self.give_up_save();
            }
            return;
        }
        match front {
            Item::Edit { ops, .. } if r.ok => {
                // as it is now: moved over the patches that came before this reply, as the core did
                ops::apply(&mut self.conf, &ops);
                self.core_dirty = true;
                self.counts.acks += 1;
                if ack.rev == self.rev + 1 { self.rev = ack.rev } else { self.need_open = true }
            }
            Item::Edit { .. } => {
                self.queue.push_front(front);
                if r.error == STALE_BASE {
                    self.need_open = true;
                } else if self.rev != sent_rev {
                    self.counts.retries += 1; // moved over a batch the core had and we had not: once more
                } else {
                    // nothing after it can go either
                    self.refused_edit = true;
                    self.drop_queued(|i| matches!(i, Item::Edit { .. } | Item::Close { .. }), &OpEnd::Failed(r.error.clone()));
                    self.events.push(SyncEvent::Failed(r.error.clone()));
                }
            }
            Item::Close { tab, .. } => {
                if all {
                    self.detached(); // a tab opened meanwhile attaches again
                }
                self.tab_closed(tab);
            }
            Item::Save { op, .. } if r.ok => {
                self.saved_rev = ack.saved_rev;
                self.core_dirty = self.rev != ack.saved_rev;
                self.need_open |= ack.saved_rev > self.rev; // it saved a batch we never got
                (self.conflict, self.missing) = (false, false);
                self.disk = (self.rev == ack.saved_rev).then(|| self.conf.clone());
                self.events.extend([SyncEvent::Saved, SyncEvent::OpOver { op, end: OpEnd::Done(self.rev) }]);
            }
            Item::Save { op, auto: true, .. } if r.error.starts_with(MISSING) => {
                self.missing = true;
                self.events.push(SyncEvent::OpOver { op, end: OpEnd::Failed(r.error.clone()) });
            }
            Item::Save { overwrite: ref mut overwrite @ "", .. } if r.error.starts_with(MISSING) => {
                *overwrite = "missing";
                self.queue.push_front(front);
            }
            Item::Save { auto, .. } if r.error.contains("is not the document's") => {
                if !auto {
                    self.queue.push_front(front); // a patch came meanwhile, or never did
                }
                self.counts.retries += 1;
                self.need_open |= self.rev == sent_rev;
            }
            Item::Save { op, .. } if r.error.starts_with("conflict:") => {
                self.conflict = true;
                self.events.extend([SyncEvent::Conflict, SyncEvent::OpOver { op, end: OpEnd::Conflict }]);
            }
            Item::Undo | Item::Redo if r.error.starts_with("nothing to ") => {}
            _ if !r.ok => {
                self.events.push(SyncEvent::Failed(r.error.clone()));
                self.events.extend(front.op().map(|op| SyncEvent::OpOver { op, end: OpEnd::Failed(r.error.clone()) }));
            }
            Item::Undo | Item::Redo => self.need_open |= ack.rev > self.rev, // its patch came before this
            Item::Save { .. } => unreachable!("done or refused, above"),
            Item::Reload { op, over } => {
                if let Some((over, since)) = over.filter(|_| self.held) {
                    self.give_up(&over, &since);
                }
                self.need_open |= ack.rev > self.rev;
                (self.saved_rev, self.core_dirty, self.conflict) = (ack.rev, false, false);
                self.disk = (self.rev == ack.rev).then(|| self.conf.clone());
                // (held: what was typed since could not be moved over the file's text)
                self.events.push(SyncEvent::OpOver { op, end: if self.held { OpEnd::Conflict } else { OpEnd::Done(ack.rev) } });
            }
            Item::Keep { op } => {
                (self.conflict, self.core_dirty, self.disk) = (false, true, None);
                self.events.push(SyncEvent::OpOver { op, end: OpEnd::Done(self.rev) });
            }
            Item::Compare(against) => self.events.push(SyncEvent::Compared { against, text: ack.text }),
        }
    }

    fn tab_closed(&mut self, tab: u64) {
        self.tabs.retain(|t| t.0 != tab);
        if self.tabs.is_empty() {
            self.events.push(SyncEvent::Closed);
        }
    }

    /// Another client's batch (or our own undo, a reload): on `conf`, then over everything queued.
    pub fn on_patch(&mut self, p: &DocPatch) {
        if !self.is_open() || p.doc_id != self.doc_id || self.need_open || p.rev <= self.rev {
            return; // a snapshot on its way holds it, or we have it
        }
        // (an edit of ours is answered, not told: this is our undo or redo, and it did change the text)
        self.changes += u64::from(p.origin_serial == self.serial);
        let theirs = ops::from_wire(&p.ops).filter(|o| p.rev == self.rev + 1 && !p.resnap && ops::valid(&self.conf, o));
        let Some(theirs) = theirs else {
            self.need_open = true;
            return;
        };
        ops::apply(&mut self.conf, &theirs);
        (self.rev, self.saved_rev, self.core_dirty) = (p.rev, p.saved_rev, p.dirty);
        if !p.dirty {
            self.disk = Some(self.conf.clone());
        }
        self.counts.patches += 1;
        if !self.held {
            // the core's order: a batch goes after an earlier one at one place unless its serial is
            // lower, and ours are all later than this one
            self.rebase_queue(theirs, p.origin_serial > self.serial, p.origin_serial == self.serial);
        }
        self.take_row();
    }

    /// `theirs` (on the text before the queue) moved over the queue, and every queued edit over it.
    fn rebase_queue(&mut self, mut theirs: Vec<Op>, theirs_after: bool, own: bool) {
        for item in &mut self.queue {
            if let Item::Edit { ops, .. } = item {
                (theirs, *ops) = ops::cross(&theirs, ops, theirs_after);
            }
        }
        self.drop_empty_edits();
        self.burst = None;
        self.text.apply(&theirs);
        self.deliver(&theirs, None, own);
        self.assert_len();
    }

    /// Edits with nothing left in them (never the one that is out).
    fn drop_empty_edits(&mut self) {
        let keep = usize::from(self.front_out() || self.unsure);
        let mut i = 0;
        self.queue.retain(|item| {
            i += 1;
            i <= keep || !matches!(item, Item::Edit { ops, .. } if ops.is_empty())
        });
    }

    /// Takes over `other`, which turned out to be of the same document under another path: its
    /// tabs, its views and what was done in them. The core has one replica of ours to keep up. What
    /// waits for the user in either waits in both.
    pub(crate) fn adopt(&mut self, mut other: DocSync) {
        let (ours, exact) = match !self.held && self.conf == other.conf {
            true => (self.queued_as_one(), true),
            false => self.compared(&other.conf, &self.text),
        };
        let mine = if other.held { self.difference(&other.conf, &other.text) } else { other.queued_as_one() };
        // (both may have the file's own text in what they put there; coarse, what one took out may be back)
        let held = self.held || other.held || ops::overlap(&mine, &ours, exact);
        let (mine, ahead) = ops::cross(&mine, &ours, true);
        self.gave_up |= other.gave_up;
        if !mine.is_empty() {
            self.text.apply(&mine);
            self.deliver(&mine, None, false);
            self.last_group = self.last_group.max(other.last_group) + 1;
            self.burst = None;
            if !held {
                self.queue.push_back(Item::Edit { ops: mine, group: self.last_group });
            }
        }
        for (view, mut outbox) in std::mem::take(&mut other.outboxes) {
            if !ahead.is_empty() {
                outbox.push(Batch { ops: ahead.clone(), own: false });
            }
            self.outboxes.insert(view, outbox);
        }
        // (no save of it has gone further than to wait: it was only just opened)
        self.queue.extend(other.queue.into_iter().filter(|item| !matches!(item, Item::Edit { .. } | Item::Save { auto: true, .. })));
        if held {
            self.hold();
        }
        for tab in other.tabs {
            match self.tabs.iter_mut().find(|t| t.0 == tab.0) {
                Some(have) => have.1 |= tab.1,
                None => self.tabs.push(tab),
            }
        }
        self.stray_zero |= other.stray_zero;
        self.assert_len();
    }

    fn deliver(&mut self, ops: &[Op], from: Option<ViewId>, own: bool) {
        if ops.is_empty() {
            return;
        }
        for (view, outbox) in &mut self.outboxes {
            if Some(*view) != from {
                outbox.push(Batch { ops: ops.to_vec(), own });
            }
        }
        self.events.push(SyncEvent::Remote);
    }

    fn on_snapshot(&mut self, tab: u64, s: Snapshot) {
        let new = Rope::from_str(&s.text);
        let first = !self.is_open();
        // opened from the file, by a core that has nothing of our text
        let fresh = !self.same_core || s.doc_id != self.doc_id;
        let mut known = !fresh;
        if std::mem::take(&mut self.unsure) {
            if known && s.mine_rev > self.rev {
                // the core took it
                if let Some(Item::Edit { ops, .. }) = self.queue.pop_front() {
                    ops::apply(&mut self.conf, &ops);
                }
            } else if s.history_rev > self.rev {
                known = false; // not known either way
            }
        }
        if fresh {
            self.detached();
            (self.conflict, self.missing) = (false, false);
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.0 == tab) {
            t.1 = true;
        }
        let unsaved = self.dirty();
        if self.held {
            self.conf = new;
        } else if known || new == self.conf {
            // (a new core with the text our edits are of: they go as they are, but what others did there is not
            // what the user gave up)
            if !known && unsaved {
                self.drop_queued(|i| !matches!(i, Item::Reload { .. } | Item::Keep { .. }), &OpEnd::Failed("the document was opened again: try again".into()));
            }
            let (theirs, exact) = self.compared(&self.conf, &new);
            self.conf = new;
            if !exact && ops::overlap(&self.queued_as_one(), &theirs, false) {
                self.hold(); // what we took out may be in it still, and would be back with nobody told
            } else if !theirs.is_empty() {
                self.rebase_queue(theirs, false, false);
            }
        } else if !first && unsaved {
            // another core, or a batch nobody can say was taken: what the user sees wins whole …
            // … unless the file is not as we knew it, so that a save would write over a change
            // nobody has seen (the core has read it: it knows of no conflict), or the same core has
            // what others did since
            let as_known = fresh && self.disk.as_ref() == Some(&new);
            self.conf = new;
            if !as_known && self.conf != *self.text {
                self.hold();
            } else {
                self.burst = None;
                self.drop_queued(|i| matches!(i, Item::Close { .. } | Item::Save { .. }), &OpEnd::Failed("the document was opened again: try again".into()));
                self.release_hold(); // as text that was held and is kept
            }
        } else {
            let theirs = self.difference(&self.text, &new);
            self.conf = new;
            self.rebase_queue(theirs, false, false); // no edits queued: nothing of ours to keep
        }
        (self.doc_id, self.rev, self.saved_rev, self.core_dirty) = (s.doc_id, s.rev, s.saved_rev, s.dirty);
        if !s.dirty {
            self.disk = Some(self.conf.clone());
        } else if fresh {
            self.disk = None;
        }
        self.readonly = s.readonly;
        self.serial = doc_serial_parse(&s.link_serial).unwrap_or(0);
        if !s.eol.is_empty() {
            self.eol = s.eol;
        }
        self.same_core = true;
        self.need_open = false;
        self.open_fails = 0;
        self.counts.snapshots += 1;
        if first {
            self.events.push(SyncEvent::Opened);
        }
    }

    /// State.docs' row: a save, a conflict or a "keep" that made no batch. One that is ahead of the
    /// text here (a snapshot, a patch or a reply is on its way) waits for it.
    pub fn on_row(&mut self, row: &DocRow) {
        if row.id == self.doc_id {
            self.secret = Some(self.secret == Some(true) || row.is_secret());
        }
        self.row = Some(row.clone());
        self.take_row();
    }

    fn take_row(&mut self) {
        if self.need_open || self.row.as_ref().is_some_and(|r| r.id == self.doc_id && r.rev > self.rev) {
            return;
        }
        let Some(row) = self.row.take().filter(|r| r.id == self.doc_id && r.rev == self.rev) else { return };
        let was = self.conflict;
        (self.saved_rev, self.core_dirty, self.conflict, self.missing) = (row.saved_rev, row.dirty, row.conflict, row.missing);
        if !row.dirty {
            self.disk = Some(self.conf.clone());
        }
        if self.conflict && !was {
            self.events.push(SyncEvent::Conflict);
        }
    }

    fn queued_ops(&self) -> impl Iterator<Item = &Vec<Op>> {
        self.queue.iter().filter_map(|i| if let Item::Edit { ops, .. } = i { Some(ops) } else { None })
    }

    fn queued_as_one(&self) -> Vec<Op> {
        self.queued_ops().fold(Vec::new(), |all, o| ops::compose(&all, o))
    }

    /// After every change: the lengths add up (held, the text is apart).
    fn assert_len(&self) {
        if self.held {
            return;
        }
        let want = self.queued_ops().fold(self.conf.len() as isize, |n, o| n + ops::delta(o));
        assert_eq!(self.text.len() as isize, want, "{}: the text is not the core's with the queued edits", self.path);
    }

    /// Every invariant, on the texts themselves (tests, after each step).
    pub fn check(&self) -> Result<(), String> {
        if self.held {
            if let Some(item) = self.queue.iter().find(|i| !i.passes_hold()) {
                return Err(format!("held for the user to decide, with this to go: {item:?}"));
            }
            if self.unsure || self.refused_edit {
                return Err("held, and waiting for an edit".into());
            }
            for item in &self.queue {
                if let Item::Reload { over: Some((over, since)), .. } = item {
                    let mut text = over.clone();
                    ops::apply(&mut text, since);
                    if text != *self.text {
                        return Err(format!("a reload does not know what was typed since: {since:?}"));
                    }
                }
            }
        }
        let mut text = self.conf.clone();
        for ops in self.queued_ops() {
            if !ops::shape(ops, text.len()) {
                return Err(format!("a queued edit does not fit its text: {ops:?}"));
            }
            ops::apply(&mut text, ops);
        }
        if !self.held && text != *self.text {
            return Err("the text is not the core's with the queued edits".into());
        }
        if self.front_out() && self.queue.is_empty() {
            return Err("a command is out, but the queue is empty".into());
        }
        let out = usize::from(self.front_out());
        if self.queue.iter().skip(out).any(|i| matches!(i, Item::Save { auto: true, .. })) {
            return Err("a save nobody asked for waits".into());
        }
        if self.queue.iter().skip(1).any(|i| matches!(i, Item::Save { tidying: Tidying::Sent(_) | Tidying::Moved, .. })) {
            return Err("a save behind others is with the text already".into());
        }
        if self.unsure && !(self.need_open && matches!(self.queue.front(), Some(Item::Edit { .. }))) {
            return Err("unsure of an edit that is not the front, or with no snapshot asked for".into());
        }
        if self.saved_rev > self.rev && !self.need_open {
            return Err(format!("saved_rev {} is past rev {}", self.saved_rev, self.rev));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document the core has as `text`, with `ops` done here, and no search that finds anything.
    fn edited(rev: u64, text: &str, ops: Vec<Op>) -> (DocSync, ViewId) {
        let mut sync = DocSync::new(format!("/p/{rev}"), rev + 1);
        sync.diff_steps = 0;
        let (view, now) = (sync.add_view(), Instant::now());
        let (id, _) = sync.poll(now).unwrap();
        let data = serde_json::json!({"doc_id": 7, "rev": rev, "text": text});
        let opened = CommandResult { data: Some(serde_json::value::to_raw_value(&data).unwrap()), ..CommandResult::ok() };
        assert!(sync.on_reply(id, Some(&opened), now));
        sync.take_remote(view);
        assert!(sync.local_edit(view, ops, now));
        (sync, view)
    }

    #[test]
    fn two_edited_documents_that_are_one_file_are_merged_or_asked_about() {
        let (x, y) = (vec![Op::new(0, 0, "X"), Op::new(5, 1, "")], vec![Op::new(1, 1, ""), Op::new(6, 0, "Y")]);
        let all = |ins: &str| vec![Op::new(0, 6, ins)];
        // (the text the second was opened with, what was done in each, what comes of it unless the user is asked)
        for (text, one, two, merged) in
            [("abcdef", x.clone(), y.clone(), Some("XacdeY")), ("abcdef", x.clone(), x.clone(), Some("XXabcde")), ("abcdef", all("XabcdefY"), all("PabcdefQ"), None), ("abcdefg", x, y, None)]
        {
            let (mut first, _) = edited(0, "abcdef", one);
            let (second, view) = edited(1, text, two);
            let mut shown = second.text().clone();
            first.adopt(second);
            first.check().unwrap();
            assert_eq!(first.conflict(), merged.is_none(), "{text} {merged:?}");
            assert!(merged.is_none_or(|merged| *first.text() == *merged), "{:?}", first.text());
            first.take_remote(view).iter().for_each(|batch| ops::apply(&mut shown, &batch.ops));
            assert!(shown == *first.text(), "{shown:?}");
        }
    }
}
