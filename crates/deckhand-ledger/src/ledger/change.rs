//! One change, from whoever wants it to its end.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_files::secrets::hidden;
use deckhand_protocol::{
    command::{Command, desk::Done, library::LedgerKind},
    error::{ErrorCode, Refusal},
    id::ChangeId,
    text::Line,
};

use super::{
    Came, Due, Ledger, Left, News, Piece, Put, Row, Stands, check, folder,
    grants::{self, Under},
    image::{Image, hash},
    is_within, propose, purge,
    spot::{Known, Spot, UNSEEN},
    undo,
    work::{Act, Back, Broke, Clear, Instead, Moves, NotBack, NotReady, Order, Prepare, Ready, Route, Text, To, Todo},
};
use crate::{
    engine::{
        Cx, On, Outcome, Step, Unasked,
        io::files::{Item, New, NewFolder},
        on,
    },
    limits::{BACK_AGAIN, CHANGE_WAIT, CHANGES_KEPT_MAX, FOLDER_BYTES_MAX, FOLDER_DEPTH_MAX, FOLDER_ENTRIES_MAX, HASHED_FILE_BYTES_MAX, LAST_CHANGES_MAX, PARTS_MAX},
    model::{
        Model,
        place::{Place, Words},
    },
};

/// Something that somebody wants changed, whole.
#[derive(Debug)]
pub struct Change {
    pub kind: LedgerKind,
    /// A word for it: *saved*, *archived*.
    pub action: Line,
    pub summary: Option<Words>,
    pub why: Option<Words>,
    /// No two of them are about the same place, but for two lines of one file.
    pub parts: Vec<Part>,
    /// `false`: nothing of what was there before stays anywhere in the ledger, not from earlier changes either. It can't be undone.
    pub is_kept: bool,
}
#[derive(Debug)]
pub enum Part {
    /// All of what is at a place: what somebody saw there, and what is to be there. `None`: nothing. A text that takes the place of a
    /// text leaves the file its permissions, and follows a link to it.
    Whole { at: Place, was: Image, to: Option<New> },
    /// Like `Whole`, but at exactly this real place. No link on the way, also if one is put there while a change waits.
    Direct { at: Place, was: Image, to: Option<New> },
    /// A new copy at exactly this place. Rolls back with the change if it fails, but stays when the user takes the rest back.
    Archive { at: Place, copy: New },
    /// One line of a file that others write, too, without its line end. A new one comes at the end. The file is made if it isn't there.
    Line { at: Place, was: Option<Arc<[u8]>>, to: Option<Arc<[u8]>> },
    /// To a place where nothing is, on the same disk. What is in a folder goes with it, whatever that is by then, and comes back with it.
    Move { item: Item, to: Place },
    /// A reviewed tree or file, at precisely these two places. Neither path may be redirected.
    DirectMove { item: Item, to: Place, image: Image },
}

/// A change that this core is at. All its places are its own.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Begun {
    /// A worker looks at everything. It isn't stored yet, and has no parts.
    Draft(Draft),
    Acts {
        is_kept: bool,
    },
    GoesBack {
        why: Refusal,
    },
    /// It broke off, and the user is just saying that what is there is right: this record.
    Settled(ChangeId),
}
/// Whoever changes a change, or judges what is at its places, holds it before that. So there is only ever one.
fn holds(cx: &mut Cx<'_>, id: ChangeId, who: Begun) -> Result<(), Refusal> {
    let is_free = match cx.model[Ledger].begun.get(&id) {
        None => true,
        // (the same one goes on)
        Some(Begun::Draft(_)) => matches!(who, Begun::Acts { .. }),
        Some(Begun::Acts { .. }) => matches!(who, Begun::GoesBack { .. }),
        Some(Begun::GoesBack { .. } | Begun::Settled(_)) => false,
    };
    if is_free {
        cx.model[Ledger].begun.insert(id, who);
        return Ok(());
    }
    Err(isnt_over())
}
/// What `Start` says, but for the work.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Draft {
    order: Arc<Order>,
    pub(super) row: Arc<Row>,
    /// Of its folder.
    name: String,
    is_kept: bool,
    takes_from: Vec<ChangeId>,
    instead_of: Option<ChangeId>,
    settles: Option<ChangeId>,
}
impl Begun {
    pub(super) fn draft(&self) -> Option<&Draft> {
        if let Self::Draft(draft) = self { Some(draft) } else { None }
    }
}

/// Begins a change. `C` of the `On` is the same number once it is done, and it is the last thing of its unit that is stored: news says it in
/// that very unit. A refusal instead: nothing was changed, or it says what is left. Whoever stops waiting for it doesn't have it.
///
/// What a caller keeps to. **It panics** before anything is changed if a program is wrong, and refuses what only the disk can show:
/// - **It panics** without a part, or if one is in the place of another, or in it. Two lines of one file aren't.
/// - **It panics** if a line is empty, has a line end, or comes from nothing to nothing.
/// - One thing that the user could take back by itself is one change. Many of those are a group: a change has at most 64 parts (`too_large`).
/// - `was` is what [`look`](super::look) told, or a hash that somebody was shown: if it isn't so any more, it is `stale`.
/// - A [`Move`](Part::Move) stays on its disk, and goes to where nothing is.
/// - A line is known by its text, in whatever file has that path by then. A whole file goes into whatever folder has the path then, if what is
///   said to be there is there: what is compared is the text, and not which folder it is.
pub fn change(cx: &mut Cx<'_>, change: Change) -> Result<On<ChangeId>, Refusal> {
    wants(cx, change, None).map(|(_, on)| on)
}
/// The same, with its number. `under`: the grant that answered for the user.
pub(super) fn wants(cx: &mut Cx<'_>, change: Change, under: Option<Under>) -> Result<(ChangeId, On<ChangeId>), Refusal> {
    let Change { kind, action, summary, why, parts, is_kept } = change;
    let approving = cx.done_for::<propose::Approving>();
    let proposed = approving.map(|it| it.proposed_by.clone());
    let proposal = approving.map(|it| it.proposal.clone());
    let row = Row { summary, why, under, proposed, proposal, ..Row::new(cx, kind, action.as_str()) };
    assert!(parts.iter().any(|part| !matches!(part, Part::Archive { .. })), "a copy goes with what can be taken back");
    let todo = parts.into_iter().map(todo).collect::<Result<_, _>>()?;
    begin(cx, Start { is_kept, ..Start::new(row, todo) })
}
fn todo(part: Part) -> Result<Todo, Refusal> {
    let direct = matches!(part, Part::Direct { .. });
    Ok(match part {
        Part::Archive { at, copy } => {
            assert!(matches!(copy, New::File(_)), "an archive is a copy of a file");
            can_go_back(&copy)?;
            Todo::Whole { at, was: Image::Nothing, to: To::New(copy), undoes: None, route: Route::Archive }
        }
        Part::Whole { at, was, to } | Part::Direct { at, was, to } => {
            to.iter().try_for_each(can_go_back)?;
            Todo::Whole { at, was, to: to.map_or(To::Nothing, To::New), undoes: None, route: if direct { Route::Direct } else { Route::Follow } }
        }
        Part::Line { at, was, to } => {
            assert!(was.is_some() || to.is_some(), "a line that isn't there becomes none");
            assert!(was.iter().chain(&to).all(|line| !line.is_empty() && !line.contains(&b'\n')), "that isn't one line");
            Todo::Line { at, was: was.map(|line| hash(&line)), to: to.map(Text::New), stood: None, undoes: None }
        }
        Part::DirectMove { item, to, image } => Todo::Move { from: item.at, is: Moves::Direct(item.is, image), to },
        Part::Move { item, to } => Todo::Move { from: item.at, is: Moves::Seen(item.is), to },
    })
}
/// An undo looks at all of what it takes away. So nothing new is larger than what can be looked at.
fn can_go_back(new: &New) -> Result<(), Refusal> {
    let is_small = match new {
        New::File(file) => file.text.len() <= HASHED_FILE_BYTES_MAX,
        New::Link(_) => true,
        New::Folder(NewFolder { files, .. }) => {
            let folders: BTreeSet<_> = files.iter().flat_map(|(way, _)| way.path().ancestors().skip(1)).filter(|way| !way.as_os_str().is_empty()).collect();
            let depth = folders.iter().map(|way| way.iter().count()).max().unwrap_or(0);
            let bytes = || files.iter().map(|(_, file)| file.text.len());
            bytes().all(|bytes| bytes <= HASHED_FILE_BYTES_MAX) && bytes().sum::<usize>() <= FOLDER_BYTES_MAX && files.len() + folders.len() <= FOLDER_ENTRIES_MAX && depth <= FOLDER_DEPTH_MAX
        }
    };
    if is_small { Ok(()) } else { Err(Refusal::new(ErrorCode::TooLarge, "This is more than Deckhand can keep of one thing.")) }
}

/// A change that is about to begin.
pub(super) struct Start {
    pub row: Row,
    pub todo: Vec<Todo>,
    pub tidies: Vec<Place>,
    pub is_kept: bool,
    /// Changes in whose keeping it looks: they stay until it is over.
    pub takes_from: Vec<ChangeId>,
    /// A change of somebody else's. If something new is found there now, or it is said to be right, that one is a thing of the past.
    pub instead_of: Option<ChangeId>,
    /// One that broke off, and left something in the only place that this is about. Once this is done, that is right as it is.
    pub settles: Option<ChangeId>,
}
impl Start {
    pub fn new(row: Row, todo: Vec<Todo>) -> Self {
        Self { row, todo, tidies: vec![], is_kept: true, takes_from: vec![], instead_of: None, settles: None }
    }
}
impl Row {
    /// Of whoever asks now.
    pub(super) fn new(cx: &Cx<'_>, kind: LedgerKind, action: &str) -> Self {
        let action = Line::cleaned(action);
        Self {
            kind,
            action,
            summary: None,
            why: None,
            by: Some(cx.caller.clone()),
            at: cx.now().wall,
            stands: Stands::Done,
            parts: vec![],
            kept: None,
            undoes: None,
            undone_for: None,
            set_aside_by: None,
            as_before: None,
            over: BTreeMap::new(),
            under: None,
            group: None,
            proposed: None,
            proposal: None,
        }
    }
}
pub(super) fn begin(cx: &mut Cx<'_>, start: Start) -> Result<(ChangeId, On<ChangeId>), Refusal> {
    let Start { row, todo, tidies, is_kept, takes_from, instead_of, settles } = start;
    if todo.len() > PARTS_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This is too much for one change."));
    }
    assert!(!todo.is_empty(), "a change of nothing");
    let own = folder(cx.model);
    let spots: Vec<Vec<_>> = todo.iter().map(|one| one.places().map(|at| Spot::new(at, &UNSEEN)).collect()).collect();
    let is_one = |one: &[Spot<'_>], other: &[Spot<'_>]| one.iter().any(|one| other.iter().any(|other| one.overlaps(other)));
    if spots.iter().any(|its| is_one(its, &[Spot::new(&own, &UNSEEN)])) {
        return Err(Refusal::new(ErrorCode::WrongKind, "This is where Deckhand keeps its own."));
    }
    for (n, its) in spots.iter().enumerate() {
        let are_lines = |other: usize| matches!((&todo[n], &todo[other]), (Todo::Line { at, .. }, Todo::Line { at: there, .. }) if at == there);
        assert!((0..n).all(|other| are_lines(other) || !is_one(its, &spots[other])), "two parts of one change are about the same place");
    }
    // (which things those are, nobody has looked yet. It is asked again then: `prepared`)
    is_free(cx.model, settles.as_slice(), todo.iter().flat_map(Todo::places), &UNSEEN)?;
    // (whoever wrote them can have told a secret. It is taken out before anything is stored, and before it is cut: half a secret isn't seen)
    let clean = |words: Option<Words>| words.map(|words| Words::new(Line::cleaned(&hidden(words.told())).as_str()));
    let row = Row { summary: clean(row.summary), why: clean(row.why), ..row };
    let change: ChangeId = cx.new_id();
    // (a store that was put back gives a number twice. What the other one kept isn't this one's)
    let name = format!("{change}-{:016x}", cx.new_child().get());
    let order = Arc::new(Order { change, folder: Ledger::folder(cx.model, &name), todo, tidies });
    cx.begin(on::work(Prepare(order.clone())), Preparing(change))?;
    // (else a power cut could forget the folder, with old texts in it for ever)
    cx.model[Ledger].unneeded.insert(name.clone(), ());
    cx.lasts();
    let draft = Draft { order, row: Arc::new(row), name, is_kept, takes_from, instead_of, settles };
    holds(cx, change, Begun::Draft(draft)).expect("nobody knows of it yet");
    if let Some(broken) = settles {
        holds(cx, broken, Begun::Settled(change)).expect("`broken_at` says that nobody is at it");
    }
    Ok((change, on::end_of(&change, CHANGE_WAIT)))
}
/// Something was chosen that is only in the store, like a setting for agents: in this very unit. `what`: which one, the same each time.
/// `back`: the command that sets it as it was before, which can name this change. An undo has that done by the rights of whoever wants it,
/// and then this is that undo: so that command calls this, too, in the unit in which it sets it. (If it waits before that, and somebody
/// chooses anew, it is refused.) `undoes`: the change that this sets back, if that command knows it: then it is that undo by itself, too,
/// also if nobody asked the ledger for it. (One of another kind isn't undone by it.) **Whoever names one has asked before** whether it can go
/// back, by [`can_go_back`](super::can_go_back): it panics if it can't.
pub fn chosen(cx: &mut Cx<'_>, kind: LedgerKind, action: Line, what: Line, undoes: Option<ChangeId>, back: impl FnOnce(ChangeId) -> Command) -> ChangeId {
    assert!(undoes.is_none_or(|id| undo::why_not(cx.model, id).is_none()), "whoever names what this sets back asks `can_go_back` first");
    chooses(cx, Row::new(cx, kind, action.as_str()), what, undoes, |change| Some(back(change)))
}
/// The same of something that nothing sets back.
pub fn chosen_for_good(cx: &mut Cx<'_>, kind: LedgerKind, action: Line, what: Line) -> ChangeId {
    chooses(cx, Row::new(cx, kind, action.as_str()), what, None, |_| None)
}
/// The same for a row that is written but for its part, and `back` can be none: then it is only remembered.
pub(super) fn chooses(cx: &mut Cx<'_>, row: Row, what: Line, undoes: Option<ChangeId>, back: impl FnOnce(ChangeId) -> Option<Command>) -> ChangeId {
    let change = cx.new_id();
    let parts = vec![Piece::Choice { what, back: back(change).map(Box::new) }];
    let is_same = |id: &ChangeId| cx.model[Ledger].changes.get(id).is_some_and(|other| other.kind == row.kind && parts[0].covers(&other.parts[0]));
    let undoes = undoes.or_else(|| undo::undone_by_this(cx).map(|(id, _)| id)).filter(is_same);
    let approving = cx.done_for::<propose::Approving>().cloned();
    let proposed = approving.as_ref().map(|it| it.proposed_by.clone());
    let proposal = approving.as_ref().map(|it| it.proposal.clone());
    let by = row.by.clone();
    let row = Row { parts, undoes, proposed, proposal, ..row };
    cx.model[Ledger].changes.insert(change, row);
    undo::takes_effect(cx, change);
    if let (Some(approving), Some(by)) = (approving, by) {
        propose::is_done(cx, approving.proposal, change, by, approving.proposed_by);
    }
    drop_oldest(cx);
    cx.tell(News::Changed(change));
    change
}
/// Whether a change is at this place now, or at something in it or above it: nobody else changes it meanwhile, or hands it out. `place` is a
/// real one, as `Files::at` or [`look`](super::look) tells it: nobody asks the disk here, so a link on the way isn't seen, nor a second name of
/// a file.
pub fn is_open(model: &Model, place: &Place) -> bool {
    is_free(model, &[], [place], &UNSEEN).is_err()
}
/// All places that somebody is at, each with the change and with what is known of it.
fn open(model: &Model) -> impl Iterator<Item = (ChangeId, &Place, &Known)> {
    let ledger = &model[Ledger];
    let drafts = ledger.begun.iter().filter_map(|(id, begun)| Some((*id, &begun.draft()?.order)));
    // (nobody has looked yet which things those are)
    let drafted = drafts.flat_map(|(id, order)| order.todo.iter().flat_map(Todo::places).map(move |place| (id, place, &UNSEEN)));
    let under_way = ledger.changes.iter().filter_map(|(id, row)| if let Stands::UnderWay { known, .. } = &row.stands { Some((*id, row, known)) } else { None });
    drafted.chain(under_way.flat_map(|(id, row, known)| row.open().map(move |place| (id, place, known))))
}
/// Whether nobody else is at these places. `but`: the change that asks, and one that it settles.
fn is_free<'a>(model: &Model, but: &[ChangeId], places: impl IntoIterator<Item = &'a Place>, known: &Known) -> Result<(), Refusal> {
    let open: Vec<_> = open(model).filter(|(id, ..)| !but.contains(id)).map(|(id, at, known)| (id, Spot::new(at, known))).collect();
    let review = &model[Ledger].review;
    if review.has_unread() || review.get(&()).is_some_and(|r| r.all) {
        return Err(Refusal::new(ErrorCode::Busy, "The change history needs review."));
    }
    if open.is_empty() && review.is_empty() {
        return Ok(());
    }
    for place in places {
        let spot = Spot::new(place, known);
        if review.get(&()).is_some_and(|r| r.files.iter().any(|p| Spot::new(p, &UNSEEN).overlaps(&spot))) {
            return Err(Refusal::new(ErrorCode::Busy, "An interrupted change needs review."));
        }
        if let Some((id, _)) = open.iter().find(|(_, its)| its.overlaps(&spot)) {
            return Err(Refusal::new(ErrorCode::Busy, format!("Another change of {} isn't over yet: {id}.", place.name())));
        }
    }
    Ok(())
}

// ---- the steps
#[derive(Debug, Clone, PartialEq)]
struct Preparing(ChangeId);
/// A worker is at this part.
#[derive(Debug, Clone, PartialEq)]
struct Acting {
    order: Arc<Order>,
    ready: Arc<Ready>,
    part: u32,
}
#[derive(Debug, Clone, PartialEq)]
struct GoingBack(ChangeId);
#[derive(Debug, Clone, PartialEq)]
struct Clearing(Vec<String>);

impl Unasked for Preparing {
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<ChangeId>(&self.0))
    }
}
impl Step for Preparing {
    type Came = Result<Ready, NotReady>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let id = self.0;
        let ready = came.unwrap_or_else(|why| Err(why.into()));
        if let Err(NotReady { why, found }) = ready.and_then(|ready| Ok(prepared(cx, id, ready)?)) {
            let Some(Begun::Draft(draft)) = cx.model[Ledger].begun.remove(&id) else { unreachable!("it is only looked at") };
            draft.settles.map(|broken| cx.model[Ledger].begun.remove(&broken));
            let (end, seen) = if let Some(found) = found { is_there(cx, id, draft, *found, why) } else { (Err(why), None) };
            wakes(cx, Due::Clear, Duration::ZERO);
            cx.model[Ledger].unbegun.insert(id, seen);
            grants::is_free(cx, id);
            cx.end_of::<ChangeId>(&id, &end);
        }
        // (whoever has to hear it still waits then, also if that has come. All others never will)
        let hear: BTreeSet<_> = undo::begun_by_all(cx).chain(check::begun_by_all(cx)).collect();
        cx.model[Ledger].unbegun.remove_each(|id, _| !hear.contains(id));
        Ok(Done {}.into())
    }
}
/// A worker looked at a place while nobody else was at it, and found what a change had left there, or something else. What that means for
/// whoever wanted something with that place, and what they hear. `why`: that it couldn't be done. With what was found, if it is theirs.
fn is_there(cx: &mut Cx<'_>, id: ChangeId, draft: Draft, found: Instead, why: Refusal) -> (Result<ChangeId, Refusal>, Option<Row>) {
    let (order, instead_of) = (draft.order.clone(), draft.instead_of);
    match (found, &order.todo[..]) {
        (Instead::Theirs { piece, is_kept }, todo) => {
            let (theirs, row) = is_theirs(cx, id, draft, piece, is_kept);
            (if matches!(todo, [Todo::Look { .. }]) { Ok(theirs) } else { Err(why) }, Some(row))
        }
        (Instead::Ours, todo) => {
            instead_of.into_iter().for_each(|theirs| retire(cx, theirs));
            let end = match todo {
                [Todo::Look { .. }] => Err(Refusal::new(ErrorCode::AlreadyDone, "It is as it was left.")),
                // (it is as the last change left it. So there is nothing to write down, but that this is right)
                [Todo::Right { at, .. }] if cx.is_awaited::<ChangeId>(&id) => {
                    draft.settles.into_iter().for_each(|broken| settle(cx, broken, at));
                    check::last_of(cx.model, at).map(|(last, _)| last).ok_or(why)
                }
                _ => Err(why),
            };
            (end, None)
        }
    }
}
/// That is a change by nobody that is known, with the number of the one that looked: nobody was ever told of that. The same thing seen again
/// is the same change. Which one it is, and what it says: with too many newer ones it is pushed out at once.
fn is_theirs(cx: &mut Cx<'_>, id: ChangeId, draft: Draft, piece: Piece, is_kept: bool) -> (ChangeId, Row) {
    if let Some((last, row)) = draft.instead_of.and_then(|last| Some((last, cx.model[Ledger].changes.get(&last)?))) {
        if row.parts[..] == [piece.clone()] && (row.kept.is_some() || !is_kept) {
            return (last, row.clone());
        }
        retire(cx, last);
    }
    if is_kept {
        cx.model[Ledger].unneeded.remove(&draft.name);
    }
    let row = Row { by: None, summary: None, why: None, undoes: None, parts: vec![piece], kept: is_kept.then_some(draft.name), ..Row::new(cx, draft.row.kind, "changed") };
    cx.model[Ledger].changes.insert(id, row.clone());
    undo::takes_effect(cx, id);
    drop_oldest(cx);
    (id, row)
}
/// What somebody else had done isn't so any more. Its number undoes nothing from now on.
pub(super) fn retire(cx: &mut Cx<'_>, id: ChangeId) {
    if cx.model[Ledger].changes.get(&id).is_some_and(|row| row.is_theirs() && row.stands == Stands::Done) {
        forget_kept(cx, id);
        cx.model[Ledger].changes.change(&id).expect("just found").stands = Stands::Undone { by: None };
        undo::sets_right(cx);
        cx.model[Ledger].changes.remove(&id);
    }
}
/// It is stored with all its places, and then workers do it, one part after the other.
fn prepared(cx: &mut Cx<'_>, id: ChangeId, ready: Ready) -> Result<(), Refusal> {
    let Some(Begun::Draft(draft)) = cx.model[Ledger].begun.get(&id).cloned() else { unreachable!("it is only looked at") };
    if !cx.is_awaited::<ChangeId>(&id) {
        return Err(not_wanted());
    }
    grants::answers_still(cx.model, id, &draft.row)?;
    // (only now is it known which things they really are)
    let its = [Some(id), draft.settles].into_iter().flatten().collect::<Vec<_>>();
    is_free(cx.model, &its, ready.pieces.iter().flat_map(Piece::places), &ready.known)?;
    // (as are the names: `begin` knew those that it was told, and a link leads elsewhere. The later of two has the higher number, always)
    let is_older = |row: &Row| row.parts.iter().any(|part| ready.pieces.iter().any(|its| its.covers(part)));
    if cx.model[Ledger].changes.iter().rev().take_while(|(other, _)| **other > id).any(|(_, row)| is_older(row)) {
        return Err(Refusal::new(ErrorCode::Stale, "It was changed again in the meantime."));
    }
    let row = Row { parts: ready.pieces.clone(), kept: Some(draft.name.clone()), ..(*draft.row).clone() };
    if draft.order.todo.iter().all(|todo| matches!(todo, Todo::Right { .. })) {
        // (nothing of it is ever put back: so this is all of it, in one unit)
        let ledger = &mut cx.model[Ledger];
        ledger.unneeded.remove(&draft.name);
        ledger.begun.remove(&id);
        ledger.changes.insert(id, row);
        if let Some(broken) = draft.settles {
            cx.model[Ledger].begun.remove(&broken);
            ready.pieces[0].places().for_each(|at| settle(cx, broken, at));
        }
        if let Some(theirs) = draft.instead_of {
            retire(cx, theirs);
        }
        is_over(cx, id);
        return Ok(());
    }
    let row = Row { stands: Stands::UnderWay { came: BTreeMap::from([(0, Came::Begun)]), left: vec![], known: ready.known.clone() }, ..row };
    does(cx, draft.order, Arc::new(ready), 0)?;
    cx.model[Ledger].unneeded.remove(&draft.name);
    cx.model[Ledger].changes.insert(id, row);
    holds(cx, id, Begun::Acts { is_kept: draft.is_kept })
}
/// A worker does this part. **In the same unit the row has to say that it begins:** the worker leaves once the drive has that ([`Act`] acts).
fn does(cx: &mut Cx<'_>, order: Arc<Order>, ready: Arc<Ready>, part: u32) -> Result<(), Refusal> {
    cx.begin(on::work(Act { order: order.clone(), ready: ready.clone(), part }), Acting { order, ready, part })
}
/// So far this part is now. `None`: nothing of it is anywhere. **The drive has that before anything else is done with this change:** after a
/// power cut the way back goes by what the row says. If it can't be stored, that is what the row said before.
fn came_to(cx: &mut Cx<'_>, id: ChangeId, part: u32, now: Option<Came>) {
    cx.lasts();
    let Some(Row { stands: Stands::UnderWay { came, .. }, .. }) = cx.model[Ledger].changes.change(&id) else { unreachable!("it is under way") };
    match now {
        Some(now) => _ = came.insert(part, now),
        None => _ = came.remove(&part),
    }
}
/// In the unit in which it is done.
fn is_over(cx: &mut Cx<'_>, id: ChangeId) {
    // (else the next core could take back, after a power cut, what somebody was told is done)
    cx.lasts();
    undo::takes_effect(cx, id);
    grants::is_done(cx, id);
    let approved = cx.model[Ledger].changes.get(&id).and_then(|row| Some((row.proposal.clone()?, row.by.clone()?, row.proposed.clone()?)));
    if let Some((proposal, by, proposed_by)) = approved {
        propose::is_done(cx, proposal, id, by, proposed_by);
    }
    cx.tell(News::Changed(id));
    drop_oldest(cx);
    cx.end_of(&id, &Ok(id));
}
impl Unasked for Acting {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.is_granted_still(cx).is_ok()
    }
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<ChangeId>(&self.order.change))
    }
}
impl Step for Acting {
    type Came = Result<Option<Put>, Broke>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let (id, part) = (self.order.change, self.part);
        let done = match came {
            Ok(Ok(put)) => {
                came_to(cx, id, part, Some(Came::Did(put.map(Box::new))));
                self.goes_on(cx)
            }
            Ok(Err(Broke { why, came })) => {
                came_to(cx, id, part, came);
                Err(why)
            }
            // The row said that it begins, and it never did. So nobody touches its place.
            Err(why) if cx.never_left() => {
                came_to(cx, id, part, None);
                Err(self.is_granted_still(cx).err().unwrap_or(why))
            }
            // Nobody knows what became of it, or the store doesn't take that. So what the row says holds: it has begun.
            Err(why) => Err(why),
        };
        done.unwrap_or_else(|why| goes_back(cx, id, why));
        Ok(Done {}.into())
    }
}
impl Acting {
    /// Asked before each part, for the user can have taken it back while the one before was written.
    fn is_granted_still(&self, cx: &Cx<'_>) -> Result<(), Refusal> {
        let id = self.order.change;
        grants::answers_still(cx.model, id, cx.model[Ledger].changes.get(&id).expect("it is under way"))
    }
    fn goes_on(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        let still = self.is_granted_still(cx);
        let Self { order, ready, part } = self;
        let (id, next) = (order.change, part + 1);
        if !cx.is_awaited::<ChangeId>(&id) {
            return Err(not_wanted());
        }
        if next as usize == ready.pieces.len() {
            is_done(cx, id);
        } else {
            still?;
            does(cx, order, ready, next)?;
            came_to(cx, id, next, Some(Came::Begun));
        }
        Ok(())
    }
}
fn is_done(cx: &mut Cx<'_>, id: ChangeId) {
    let Some(Begun::Acts { is_kept }) = cx.model[Ledger].begun.remove(&id) else { unreachable!("this core does it") };
    let row = cx.model[Ledger].changes.change(&id).expect("it is under way");
    let Stands::UnderWay { came, .. } = std::mem::replace(&mut row.stands, Stands::Done) else { unreachable!("it is under way") };
    // (each has its place as the disk writes it)
    for (n, came) in came {
        if let (Piece::Whole { at, .. } | Piece::Moved { to: at, .. }, Came::Did(Some(put))) = (&mut row.parts[n as usize], came) {
            *at = put.at;
        }
    }
    if !is_kept {
        purge::of(cx.model, id).into_iter().for_each(|id| forget_kept(cx, id));
    }
    is_over(cx, id);
}
/// It can't be undone any more.
pub(super) fn forget_kept(cx: &mut Cx<'_>, id: ChangeId) {
    let name = cx.model[Ledger].changes.change(&id).and_then(|row| row.kept.take());
    if let Some(name) = name {
        cx.model[Ledger].unneeded.insert(name, ());
        wakes(cx, Due::Clear, Duration::ZERO);
    }
}
/// First those go that say nothing any more of how anything is now: they were undone, or later ones lie over all of them. **The last change of
/// a thing has room of its own,** so a thousand others don't push it out. What a change under way needs, or an undo of many, isn't counted
/// and doesn't go.
fn drop_oldest(cx: &mut Cx<'_>) {
    if cx.model[Ledger].changes.len() <= CHANGES_KEPT_MAX.min(LAST_CHANGES_MAX) {
        return;
    }
    let ledger = &cx.model[Ledger];
    let mut needed: BTreeSet<_> = undo::all_to_be_undone(cx).into_iter().chain(undo::undone_by_this(cx).map(|(id, _)| id)).collect();
    needed.extend(ledger.changes.iter().filter(|(_, row)| row.is_under_way()).flat_map(|(id, row)| [*id].into_iter().chain(row.undoes)));
    needed.extend(ledger.begun.iter().filter_map(|(_, begun)| begun.draft()).flat_map(|draft| draft.takes_from.iter().chain(&draft.instead_of)));
    let (last, over): (Vec<_>, Vec<_>) = ledger.changes.iter().filter(|(id, _)| !needed.contains(id)).partition(|(_, row)| row.in_effect().next().is_some());
    let too_many = |all: Vec<(&ChangeId, &Row)>, most: usize| all[..all.len().saturating_sub(most)].iter().map(|(id, _)| **id).collect::<Vec<_>>();
    for id in [too_many(over, CHANGES_KEPT_MAX), too_many(last, LAST_CHANGES_MAX)].concat() {
        forget_kept(cx, id);
        cx.model[Ledger].changes.remove(&id);
    }
}

// ---- the way back
/// A worker puts back what was there before. The same if it has never begun.
fn goes_back(cx: &mut Cx<'_>, id: ChangeId, why: Refusal) {
    // (the first reason is the one that somebody wants to hear)
    if !matches!(cx.model[Ledger].begun.get(&id), Some(Begun::GoesBack { .. })) && holds(cx, id, Begun::GoesBack { why }).is_err() {
        // (the user is just saying what is right there)
        return wakes(cx, Due::Back(id), BACK_AGAIN);
    }
    // (one that didn't end in time may still be at it)
    let is_at_it = cx.is_at_work(|step: &Acting| step.order.change == id) || cx.is_at_work(|step: &GoingBack| step.0 == id);
    let row = cx.model[Ledger].changes.get(&id).expect("it is under way");
    let folder = Ledger::folder(cx.model, row.kept.as_ref().expect("it is under way"));
    let job = Back { change: id, folder, which: row.came().map(|(n, came)| (n, row.parts[n as usize].clone(), came.clone())).collect() };
    if is_at_it || cx.begin(on::work(job), GoingBack(id)).is_err() {
        wakes(cx, Due::Back(id), BACK_AGAIN);
    }
}
impl Unasked for GoingBack {}
impl Step for GoingBack {
    type Came = Vec<(u32, NotBack)>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let id = self.0;
        match came {
            Ok(left) => {
                let Some(Begun::GoesBack { why }) = cx.model[Ledger].begun.get(&id).cloned() else { unreachable!("it goes back") };
                went_back(cx, id, &why, left);
            }
            // (nobody knows how far that came, and it can be done again)
            Err(_) => wakes(cx, Due::Back(id), BACK_AGAIN),
        }
        Ok(Done {}.into())
    }
}
/// All of it is as it was before, but for what is left. What that changes in the row, or that it goes, lasts: as in [`came_to`].
fn went_back(cx: &mut Cx<'_>, id: ChangeId, why: &Refusal, stays: Vec<(u32, NotBack)>) {
    cx.model[Ledger].begun.remove(&id);
    grants::unbind(cx, id);
    if stays.is_empty() {
        cx.lasts();
        forget_kept(cx, id);
        cx.model[Ledger].changes.remove(&id);
        grants::is_free(cx, id);
        return cx.end_of::<ChangeId>(&id, &Err(why.clone()));
    }
    if stays.iter().any(|(_, it)| !it.theirs) {
        wakes(cx, Due::Back(id), BACK_AGAIN);
    }
    let row = cx.model[Ledger].changes.change(&id).expect("it is under way");
    let named: Vec<_> = stays.iter().map(|(_, it)| it.why.message()).collect();
    let told = Refusal::new(ErrorCode::Interrupted, format!("{} Not all of it could be put back: {} It is in the list of changes as {id}.", why.message(), named.join(" ")));
    let Stands::UnderWay { came, known, .. } = &row.stands else { unreachable!("it is under way") };
    let left = stays.iter().map(|(part, it)| Left { part: *part, why: Words::new(it.why.message()), theirs: it.theirs }).collect();
    let came = stays.into_iter().map(|(part, it)| (part, it.came.unwrap_or_else(|| came[&part].clone()))).collect();
    let stands = Stands::UnderWay { came, left, known: known.clone() };
    if row.stands != stands {
        row.stands = stands;
        cx.lasts();
    }
    cx.end_of::<ChangeId>(&id, &Err(told));
}
/// Tries once more to put back what is left. It never ends well: its row is gone, if nothing is left then.
pub(super) fn again(cx: &mut Cx<'_>, id: ChangeId) -> Result<On<ChangeId>, Refusal> {
    match cx.model[Ledger].begun.get(&id) {
        Some(Begun::GoesBack { .. }) => {}
        None => {
            cx.model[Ledger].due.remove(&Due::Back(id));
            goes_back(cx, id, interrupted());
        }
        // (whoever waits for the end of one that goes on would keep it alive, and take that for the end of its undo)
        Some(_) => return Err(isnt_over()),
    }
    Ok(on::end_of(&id, CHANGE_WAIT))
}
fn not_wanted() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "It isn't wanted any more.")
}
fn interrupted() -> Refusal {
    Refusal::new(ErrorCode::Interrupted, "It was interrupted.")
}
pub(super) fn isnt_over() -> Refusal {
    Refusal::new(ErrorCode::Busy, "This change isn't over yet.")
}

/// Whether the core is at it now, or will be by itself.
pub(super) fn is_at_work(model: &Model, id: ChangeId) -> bool {
    model[Ledger].begun.get(&id).is_some()
}
/// The change that broke off and left something at this place, if nobody is at it now: only the user can say what is right there.
pub(super) fn broken_at(model: &Model, at: &Place) -> Option<ChangeId> {
    let is_it = |(id, row): &(&ChangeId, &Row)| matches!(&row.stands, Stands::UnderWay { left, .. } if !left.is_empty()) && !is_at_work(model, **id) && row.open().any(|its| its == at);
    model[Ledger].changes.iter().find(is_it).map(|(id, _)| *id)
}
/// The user has said that what is at this place is right. So that change needs nothing more there.
pub(super) fn settle(cx: &mut Cx<'_>, id: ChangeId, right: &Place) {
    let Some(row) = cx.model[Ledger].changes.get(&id).cloned() else { return };
    let Stands::UnderWay { mut came, mut left, known } = row.stands else { return };
    cx.lasts();
    came.retain(|n, came| !row.parts[*n as usize].places().chain(came.at()).any(|its| its == right));
    left.retain(|it| came.contains_key(&it.part));
    if left.is_empty() {
        // (what it kept of that place is what the user doesn't want back)
        forget_kept(cx, id);
        cx.model[Ledger].changes.remove(&id);
        cx.model[Ledger].due.remove(&Due::Back(id));
        // (something of it was there until now)
        grants::is_used(cx, id);
    } else {
        // (the next try passes it over)
        cx.model[Ledger].changes.change(&id).expect("just found").stands = Stands::UnderWay { came, left, known };
    }
}

// ---- what the core does by itself
/// What the core before this one left in the middle.
pub(super) fn start(cx: &mut Cx<'_>) {
    undo::sets_right(cx);
    let open: Vec<_> = cx.model[Ledger].changes.iter().filter(|(_, row)| row.is_under_way()).map(|(id, _)| *id).collect();
    open.into_iter().for_each(|id| wakes(cx, Due::Back(id), Duration::ZERO));
    if !cx.model[Ledger].unneeded.is_empty() {
        wakes(cx, Due::Clear, Duration::ZERO);
    }
}
fn wakes(cx: &mut Cx<'_>, what: Due, after: Duration) {
    let at = cx.now().mono.after(after);
    cx.model[Ledger].due.insert(what, at);
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    for what in cx.model[Ledger].due.remove_each(|_, at| *at <= now) {
        match what {
            Due::Back(id) if cx.model[Ledger].changes.get(&id).is_some_and(Row::is_under_way) => goes_back(cx, id, interrupted()),
            Due::Back(_) => {}
            Due::Clear => clears(cx),
        }
    }
}
fn clears(cx: &mut Cx<'_>) {
    let ledger = &cx.model[Ledger];
    let begun: BTreeSet<_> = ledger.begun.iter().filter_map(|(_, begun)| Some(begun.draft()?.name.clone())).collect();
    // (one whose worker didn't end in time can still make it)
    let is_made = |name: &String| cx.is_at_work(|step: &Preparing| name.starts_with(&format!("{}-", step.0)));
    let (wait, names): (Vec<_>, Vec<_>) = ledger.unneeded.iter().map(|(name, ())| name.clone()).filter(|name| !begun.contains(name)).partition(is_made);
    if !wait.is_empty() {
        wakes(cx, Due::Clear, BACK_AGAIN);
    }
    let folders: Vec<_> = names.iter().map(|name| Ledger::folder(cx.model, name)).collect();
    if !folders.is_empty() && cx.begin(on::work(Clear(folders)), Clearing(names)).is_err() {
        wakes(cx, Due::Clear, BACK_AGAIN);
    }
}
impl Unasked for Clearing {}
impl Step for Clearing {
    type Came = Vec<bool>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<bool>, Refusal>) -> Outcome<Done> {
        if came.is_err() {
            wakes(cx, Due::Clear, BACK_AGAIN);
        }
        // (what couldn't go is tried again by the next core, or with the next one that goes)
        for (name, is_gone) in self.0.iter().zip(came.unwrap_or_default()) {
            if is_gone {
                cx.model[Ledger].unneeded.remove(name);
            }
        }
        Ok(Done {}.into())
    }
}

/// What always holds.
pub(super) fn check(model: &Model) {
    let ledger = &model[Ledger];
    // (an undo of many can need all there are, and makes as many new ones)
    assert!(ledger.changes.len() <= 2 * (CHANGES_KEPT_MAX + LAST_CHANGES_MAX) + ledger.begun.len(), "more changes than are kept");
    let mut kept = BTreeSet::new();
    for (id, row) in ledger.changes.iter() {
        assert!(!row.parts.is_empty(), "{id} changed nothing");
        assert!(row.kept.is_none() || kept.insert(row.kept.clone()) && ledger.unneeded.get(row.kept.as_ref().expect("just looked")).is_none(), "{id} shares its folder, or that goes");
        assert!(!row.is_under_way() || row.kept.is_some(), "{id} couldn't go back");
        for (n, over) in &row.over {
            let is_over = |over: &Row| over.stands == Stands::Done && over.parts.iter().any(|part| part.covers(&row.parts[*n as usize]));
            assert!(row.stands == Stands::Done && over > id && ledger.changes.get(over).is_none_or(is_over), "{over} doesn't lie over {id}");
        }
        assert!(!row.is_theirs() || row.parts.len() == 1 && !row.is_under_way(), "{id} is by nobody, and no single thing that somebody saw");
        let Stands::UnderWay { came, left, .. } = &row.stands else { continue };
        assert!(came.values().filter(|came| **came == Came::Begun).count() <= 1, "{id} doesn't know of two parts how far they are");
        assert!(left.is_empty() || left.iter().map(|it| it.part).eq(came.keys().copied()), "{id} doesn't say of each part that isn't back why");
        let is_seen_to = ledger.begun.get(id).is_some() || ledger.due.get(&Due::Back(*id)).is_some();
        assert!(is_seen_to || !left.is_empty() && left.iter().all(|it| it.theirs), "{id} is under way, and nobody is at it");
    }
    assert!(undo::covered(model).is_empty(), "something newer lies over what is said to be in effect");
    for (id, begun) in ledger.begun.iter() {
        let is_by = |by: &ChangeId| ledger.begun.get(by).and_then(Begun::draft).is_some_and(|draft| draft.settles == Some(*id));
        assert!(!matches!(begun, Begun::Settled(by) if !is_by(by)), "{id} waits for a record that nobody makes");
    }
    #[cfg(test)]
    if ledger.changes.len() < 100 && !ledger.changes.has_unread() {
        // (that other way takes long for many, and needs all that ever were)
        assert_eq!(undo::in_effect(model), super::proofs::effect::in_effect(model), "what lies over what isn't what follows from the changes");
    }
    let settled = |id: ChangeId| ledger.begun.get(&id)?.draft()?.settles;
    let own: Vec<_> = open(model).collect();
    for (n, (id, place, _)) in own.iter().enumerate() {
        // (two drafts can turn out to be about one place. The second one is refused then)
        let is_apart = |other: ChangeId, its: &Place| other == *id || settled(*id) == Some(other) || settled(other) == Some(*id) || !(is_within(its, place) || is_within(place, its));
        assert!(own[..n].iter().all(|(other, its, _)| is_apart(*other, its)), "{id} and another change are at one place");
    }
}
