//! The copies on this machine's own drive of texts that aren't in their files, or may not last there: what was typed is there after a crash, a
//! power cut, an update or a *Quit*.
//!
//! One file each in `v2/recovery`, 0600 in 0700: a line about it ([`Head`]), then the whole text. **None is ever written over.** The next
//! one is made whole under a new name, and only when the drive surely has it does the one before go. So a full disk, or a kill at any
//! step, leaves the last good one. (v1 added each edit to its file. With the whole text there is nothing to play back, and nothing that can
//! be torn. The largest text that is kept takes 8 MiB every 1.5 s while somebody types in it.)
//!
//! **`Docs::copies` has every copy, and nobody else has one.** [`Why`] says whose it is, and with that when it goes:
//!
//! | Copy | It goes | If a core ends, the next one |
//! |---|---|---|
//! | `Of` a document, on its way | if it fails: the document tries again | finds the one before it, or both, and then this one says which it replaced |
//! | `Of` a document, on the drive | once the next one is there, or nobody needs it | offers it, unless its file has it |
//! | `Offered`: `recover` | when the user says so, or once its text is in its file | offers it again |
//! | `Beside` a file | never by itself: it is the user's | finds it with its file |
//! | `Goes` | with the next job | may offer it once more |

use super::{Doc, Docs, disk::hash_of, recover, text::Text};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Item, Last, Listed, New, NewFile, NewFolder, SignIn},
        },
        on,
    },
    limits::{COPIES_BYTES_MAX, COPY_BYTES_MAX, WRITE_AGAIN},
    model::{Model, place::Place},
    workspace::{self, For, Opened, Reached},
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::Done,
        files::{DiskState, OnDisk},
    },
    error::{ErrorCode, Refusal},
    id::DocId,
    number::Count,
    text::{Sha256, Wall},
    view::Recovery,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{collections::BTreeSet, fmt, time::Duration};

/// After so much quiet a text is copied.
pub const QUIET: Duration = Duration::from_millis(500);
/// And while somebody goes on typing, so often. The rest of the 2 s that are promised is for the drive.
pub const AT_LEAST_EVERY: Duration = Duration::from_millis(1500);

/// A text that isn't, or may not be, in its file.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    pub head: Head,
    pub bytes: u64,
    pub at: At,
    pub why: Why,
}
/// Where it is.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    OnItsWay(Text),
    There(Item),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// Of what somebody types in this document.
    Of(DocId),
    /// To the user, and how its file is. `None`: nobody has looked yet.
    Offered(Option<DiskState>),
    /// A save has left it beside its file. It is the user's, and not in our own folder.
    Beside,
    /// Nobody needs it any more.
    Goes,
}
/// What a copy says of itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub path: Place,
    /// Where that led, and how secret it was. `None`: nobody knows, or can read it, so only whoever sits here hears of it.
    #[serde(default, deserialize_with = "if_known")]
    pub opened: Option<Opened>,
    pub rev: Count,
    pub at: Wall,
    /// What the text began from.
    pub base: OnDisk,
    /// Of the text. The drive's one has it; here nobody knows it until then.
    pub hash: Sha256,
    /// The copies that this one is in the place of. If one of them is there, too, a core ended between the two.
    #[serde(default)]
    pub instead_of: Vec<String>,
}
fn if_known<'de, D: Deserializer<'de>>(it: D) -> Result<Option<Opened>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(it)?).ok())
}
impl Copy {
    pub fn new(head: Head, text: Text, why: Why) -> Self {
        Self { head, bytes: text.len() as u64, at: At::OnItsWay(text), why }
    }
    /// Whether this caller may know of it: it is as secret as its file was when it was made.
    pub fn reach(&self, model: &Model, who: &Caller, what: For) -> Result<Reached, Refusal> {
        let unknown = || Opened { real: self.head.path.clone(), sign_in: SignIn::Private };
        workspace::reach_opened(model, who, &self.head.path, &self.head.opened.clone().unwrap_or_else(unknown), what)
    }
    pub fn item(&self) -> Option<&Item> {
        if let At::There(item) = &self.at { Some(item) } else { None }
    }
}

/// When a document's text is to be copied, and why the last try failed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Journal {
    /// Since when a change isn't in a copy.
    waits: Option<Waits>,
    failed: Option<(Refusal, Moment)>,
}
/// The first and the last change that no copy has, and whether one is to be made without waiting for quiet.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Waits {
    first: Moment,
    last: Moment,
    is_hurried: bool,
}
/// Whether all text that isn't in its file for sure is on the drive: whoever ends this core, or has another take over, asks that before.
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    All,
    /// It will be in a moment: [`hurry`].
    NotYet,
    /// This one isn't, and nobody knows when it will be. So this core is needed as long as nobody has saved it, or given it up.
    Never(DocId, Refusal),
}
/// Of no text that is known yet.
pub const NO_HASH: Sha256 = Sha256([0; 32]);
pub const END: &str = ".txt";
pub fn folder(model: &Model) -> Place {
    model.engine.data().inside("v2/recovery").expect("a folder in ours")
}

#[cfg(any(test, feature = "testing"))]
impl Journal {
    pub fn waiting() -> Self {
        Self { waits: Some(Waits::default()), ..Self::default() }
    }
}
impl Doc {
    /// Why its text is kept nowhere but in its file.
    fn unkept(&self, model: &Model) -> Option<(Recovery, Refusal)> {
        let refuse = |why, code, text: &str| Some((why, Refusal::new(code, format!("{} {text}", self.place.name()))));
        if self.is_secret(model) {
            return refuse(Recovery::Sensitive, ErrorCode::CredentialsFile, "can hold a key or a password, so no copy of its text is kept.");
        }
        if self.text.len() > COPY_BYTES_MAX {
            return refuse(Recovery::TooLarge, ErrorCode::TooLarge, "is too large for a copy of its text.");
        }
        self.journal.failed.as_ref().map(|(why, _)| (Recovery::NoRoom, why.clone()))
    }
    fn is_secret(&self, model: &Model) -> bool {
        self.reach(model, &Caller::UserHere {}, For::Journal).is_err()
    }
    pub(super) fn recovery(&self, model: &Model) -> Recovery {
        self.unkept(model).map_or(Recovery::Kept, |(why, _)| why)
    }
    /// Whether it needs a copy: its file doesn't have this text, or can lose it in a power cut.
    pub(super) fn needs_copy(&self) -> bool {
        self.is_unsaved() || self.unsure == Some(self.rev)
    }
}
impl Docs {
    fn copies_of(&self, id: DocId) -> impl Iterator<Item = (&String, &Copy)> {
        self.copies.iter().filter(move |(_, copy)| copy.why == Why::Of(id))
    }
    /// The room that is taken: by each text that is nowhere else, once.
    pub(super) fn copies_bytes(&self) -> u64 {
        let replaced: BTreeSet<_> = self.copies.iter().flat_map(|(_, copy)| &copy.head.instead_of).collect();
        let counts = |(name, copy): &(&String, &Copy)| match copy.why {
            Why::Of(id) => !replaced.contains(name) && self.open.get(&id).is_some_and(Doc::is_unsaved),
            Why::Offered(_) => true,
            Why::Beside | Why::Goes => false,
        };
        self.copies.iter().filter(counts).map(|(_, copy)| copy.bytes + HEAD_BYTES).sum()
    }
    /// Puts one on its way. `Err`: there is no room, and whoever asked takes it back.
    fn sends(&mut self, name: &str, copy: Copy) -> Result<(), Refusal> {
        self.copies.insert(name.to_owned(), copy);
        let has_room = self.copies_bytes() <= COPIES_BYTES_MAX;
        has_room.then_some(()).ok_or_else(|| Refusal::new(ErrorCode::DiskFull, "There is no room for one more copy of unsaved text."))
    }
}
/// Whether the drive has all that no file has for sure.
pub fn are_kept(model: &Model) -> Kept {
    let mut all = Kept::All;
    let is_kept = |id, doc: &Doc| model[Docs].copies_of(id).any(|(_, copy)| copy.item().is_some() && copy.head.rev == doc.rev);
    for (id, doc) in model[Docs].open.iter().filter(|(id, doc)| doc.needs_copy() && !is_kept(**id, doc)) {
        match doc.unkept(model) {
            None => all = Kept::NotYet,
            Some((_, why)) if doc.is_unsaved() => return Kept::Never(*id, why),
            // (its file has it, and more can't be done)
            Some(_) => {}
        }
    }
    all
}
/// Every text that has no copy yet gets one now, and not only after a moment of quiet.
pub fn hurry(cx: &mut Cx<'_>) {
    cx.model[Docs].open.change_each(|_, doc| {
        doc.journal.waits = doc.journal.waits.map(|waits| Waits { is_hurried: true, ..waits });
        doc.journal.failed = None;
    });
    due(cx);
}
/// Its text is another one, or what it began from, or whether its file has it.
pub fn changed(cx: &mut Cx<'_>, id: DocId) {
    let now = cx.now().mono;
    let doc = cx.model[Docs].doc(id).expect("it is open");
    let has_one = cx.model[Docs].copies_of(id).any(|(_, copy)| copy.head.rev == doc.rev);
    let (needs, waits) = (doc.needs_copy(), (doc.is_unsaved() || !has_one) && !doc.is_secret(cx.model));
    let journal = &mut cx.model[Docs].open.change(&id).expect("just seen").journal;
    if !needs {
        *journal = Journal::default();
        ends(cx, id, None);
    } else if waits {
        journal.waits = Some(Waits { last: now, ..journal.waits.unwrap_or(Waits { first: now, last: now, is_hurried: false }) });
    }
    // (else it is saved, but not for sure, and the copy of just this text stays. And a secret gets none)
}
/// The last one who had it open has left it.
pub fn is_left(cx: &mut Cx<'_>, id: DocId) {
    let journal = &mut cx.model[Docs].open.change(&id).expect("it is open").journal;
    journal.waits = journal.waits.map(|waits| Waits { is_hurried: true, ..waits });
}
/// Nobody needs the copies of this document any more, but for this one.
pub fn ends(cx: &mut Cx<'_>, id: DocId, but: Option<&str>) {
    cx.model[Docs].copies.change_each(|name, copy| {
        if copy.why == Why::Of(id) && Some(&**name) != but {
            copy.why = Why::Goes;
        }
    });
}

fn when(doc: &Doc) -> Option<Moment> {
    let Waits { first, last, is_hurried } = doc.journal.waits?;
    let due = if is_hurried { first } else { last.after(QUIET).min(first.after(AT_LEAST_EVERY)) };
    Some(doc.journal.failed.as_ref().map_or(due, |(_, again)| due.max(*again)))
}
pub fn next(model: &Model) -> Option<Moment> {
    let docs = &model[Docs];
    let at_once = docs.copies.iter().any(|(_, copy)| copy.why == Why::Goes || copy.item().is_none()).then(Moment::default);
    docs.open.iter().filter_map(|(_, doc)| when(doc)).chain(at_once).min().filter(|_| docs.is_at_drive.is_empty())
}
/// One text at a time goes to the drive, as it is when the drive is free, and with it goes what nobody needs any more.
pub fn due(cx: &mut Cx<'_>) {
    if !cx.model[Docs].is_at_drive.is_empty() {
        return;
    }
    let now = cx.now().mono;
    let first = cx.model[Docs].open.iter().filter_map(|(id, doc)| Some((when(doc)?, *id))).min().filter(|(at, _)| *at <= now);
    if let Some((_, id)) = first {
        copies(cx, id);
    }
    let docs = &mut cx.model[Docs];
    docs.copies.remove_each(|_, copy| copy.why == Why::Goes && copy.item().is_none());
    let text = |(name, copy): (&String, &Copy)| if let At::OnItsWay(text) = &copy.at { Some((name.clone(), copy.head.clone(), text.clone())) } else { None };
    // (what somebody types goes first, before what was handed in)
    let make = docs.copies.iter().filter(|(_, copy)| copy.item().is_none()).min_by_key(|(_, copy)| !matches!(copy.why, Why::Of(_))).and_then(text);
    let clears: Vec<_> = docs.copies.iter().filter(|(_, copy)| copy.why == Why::Goes).filter_map(|(_, copy)| copy.item().cloned()).collect();
    if make.is_none() && clears.is_empty() {
        return;
    }
    let did = Did { made: make.as_ref().map(|(name, ..)| name.clone()), clears: clears.clone() };
    docs.is_at_drive.insert((), ());
    if let Err(why) = cx.begin(on::work(Keeps { folder: folder(cx.model), make, clears }), did.clone()) {
        let _ = did.go_on(cx, Err(why));
    }
}
/// Its text as it is now is to go to the drive.
fn copies(cx: &mut Cx<'_>, id: DocId) {
    let (at, name) = (cx.now().wall, cx.nonce());
    let doc = cx.model[Docs].open.change(&id).expect("just seen");
    doc.journal = Journal::default();
    let doc = doc.clone();
    // (else `unkept` says why. The next change looks again)
    if doc.text.len() <= COPY_BYTES_MAX {
        let instead_of = cx.model[Docs].copies_of(id).map(|(name, _)| name.clone()).collect();
        let head = Head { path: doc.place, opened: Some(doc.opened), rev: doc.rev, at, base: doc.disk, hash: NO_HASH, instead_of };
        if let Err(why) = cx.model[Docs].sends(&name, Copy::new(head, doc.text, Why::Of(id))) {
            fails(cx, &name, why);
        }
    }
}
/// This one isn't on the drive. Its document tries again in a while.
fn fails(cx: &mut Cx<'_>, name: &str, why: Refusal) {
    let now = cx.now().mono;
    if let Some(Copy { why: Why::Of(id), .. }) = cx.model[Docs].copies.remove(&name.to_owned()) {
        let journal = &mut cx.model[Docs].open.change(&id).expect("else it went").journal;
        journal.waits = journal.waits.or(Some(Waits { first: now, last: now, is_hurried: true }));
        journal.failed = Some((why, now.after(WRITE_AGAIN)));
    }
}
/// Offers a text that isn't from here, as if a core before this one had kept it: what it was to be saved as, what it began from, and when
/// it was kept. (`Err`: it isn't, and why. What becomes of the writing, the view `recoverable` says.)
pub fn takes_over(cx: &mut Cx<'_>, path: Place, text: &str, base: OnDisk, at: Wall) -> Result<(), Refusal> {
    let hash = hash_of(text.as_bytes());
    if cx.model[Docs].copies.iter().any(|(_, copy)| copy.head.path == path && copy.head.hash == hash) {
        return Ok(());
    }
    if text.len() > COPY_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This text is too large for a copy."));
    }
    let head = Head { path, opened: None, rev: Count::default(), at, base, hash, instead_of: vec![] };
    let name = cx.nonce();
    cx.model[Docs].sends(&name, Copy::new(head, Text::new(text), Why::Offered(None))).inspect_err(|_| _ = cx.model[Docs].copies.remove(&name))
}
/// More than a [`Head`] takes. (a path has at most 4 KiB, and a byte of it at most six in JSON)
pub const HEAD_BYTES: u64 = 32 << 10;

// ---- on the drive

/// Makes one copy, waits until the drive has it, and takes away what nobody needs.
#[derive(Clone, PartialEq)]
struct Keeps {
    folder: Place,
    make: Option<(String, Head, Text)>,
    clears: Vec<Item>,
}
impl Work for Keeps {
    type Made = Option<Item>;
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Option<Item>, Refusal> {
        let files = outside.files();
        // (what can't be removed is offered once more after the next start)
        self.clears.into_iter().for_each(|item| _ = files.remove(&Listed::only(item)));
        self.make.map(|(name, head, text)| make(files, &self.folder, &name, head, &text)).transpose()
    }
}
/// The folder for them is there.
fn is_ready(files: &mut dyn Files, folder: &Place) -> Result<(), Refusal> {
    let not_made = |not| files::not_made("The folder for copies of unsaved text", &not);
    // (nobody else gets into `v2`: whoever starts a core sees to that)
    if files.at(folder, Last::Itself)?.is.is_some() {
        return Ok(());
    }
    let (mut made, above) = files::folders_above(files, folder);
    above.map_err(not_made)?;
    made.push(files.make(folder, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(not_made)?);
    // (their names, too: without them nobody finds the copy after a power cut)
    made.into_iter().try_for_each(|folder| files.keep(&Listed::only(folder))).map_err(not_made)
}
/// Encode the header (including its newline) of an offline recovery copy. The caller appends
/// the exact text whose size and hash were checked here. Never infer access from the path.
pub fn recovery_header(path: Place, base: OnDisk, at: Wall, rev: Count, text: &str) -> Result<Vec<u8>, Refusal> {
    if text.len() > COPY_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "Unsaved text exceeds the recovery limit."));
    }
    encode_head(Head { path, opened: None, rev, at, base, hash: NO_HASH, instead_of: vec![] }, text.as_bytes())
}
fn encode_head(head: Head, text: &[u8]) -> Result<Vec<u8>, Refusal> {
    let head = Head { hash: hash_of(text), ..head };
    let mut all = serde_json::to_vec(&head).expect("a line");
    if all.len() >= HEAD_BYTES as usize {
        return Err(Refusal::new(ErrorCode::TooLarge, "Recovery header exceeds the limit."));
    }
    all.push(b'\n');
    Ok(all)
}
fn make(files: &mut dyn Files, folder: &Place, name: &str, head: Head, text: &Text) -> Result<Item, Refusal> {
    is_ready(files, folder)?;
    let not_made = |not| files::not_made("A copy of unsaved text", &not);
    let (at, text) = (folder.inside(&format!("{name}{END}")).expect("a name"), text.bytes());
    let mut all = encode_head(head, &text)?;
    all.extend_from_slice(&text);
    let (item, kept) = files.make_kept(&at, &New::File(NewFile { text: all.into(), mode: 0o600 })).map_err(not_made)?;
    if let Err(why) = kept {
        // (the one before is still there, and stays)
        let _ = files.remove(&Listed::only(item));
        return Err(not_made(why.into()));
    }
    Ok(item)
}
/// (without the texts: this ends in logs)
impl fmt::Debug for Keeps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Keeps({:?}, {} go)", self.make.as_ref().map(|it| &it.0), self.clears.len())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Did {
    made: Option<String>,
    clears: Vec<Item>,
}
impl Unasked for Did {}
impl Step for Did {
    type Came = Option<Item>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Option<Item>, Refusal>) -> Outcome<Done> {
        cx.model[Docs].is_at_drive.remove(&());
        cx.model[Docs].copies.remove_each(|_, copy| copy.item().is_some_and(|item| self.clears.contains(item)));
        let Some(name) = self.made else { return Ok(Done {}.into()) };
        match came {
            Ok(item) => lands(cx, &name, item.expect("it was to make one")),
            Err(why) => fails(cx, &name, why),
        }
        Ok(Done {}.into())
    }
}
/// The drive has it. So those before it can go.
fn lands(cx: &mut Cx<'_>, name: &str, item: Item) {
    let copy = cx.model[Docs].copies.change(&name.to_owned()).expect("only its job takes it away");
    copy.at = At::There(item);
    match copy.why {
        Why::Of(id) => ends(cx, id, Some(name)),
        _ => recover::looks(cx, name),
    }
}

pub fn check(model: &Model) {
    let docs = &model[Docs];
    for (name, copy) in docs.copies.iter() {
        assert!(copy.item().is_some() || copy.why != Why::Beside, "{name} is the user's, and nobody makes it");
        if let Why::Of(id) = copy.why {
            assert!(docs.open.get(&id).is_some_and(Doc::needs_copy), "{name} is a copy for nobody");
        }
    }
    for (id, doc) in docs.open.iter().filter(|(_, doc)| doc.needs_copy()) {
        let is_known = doc.journal.waits.is_some() || doc.unkept(model).is_some() || docs.copies_of(*id).any(|(_, copy)| copy.head.rev == doc.rev);
        assert!(is_known, "nobody sees to a copy of {id}");
    }
}
