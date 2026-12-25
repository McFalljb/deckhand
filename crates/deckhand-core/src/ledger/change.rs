//! One change, from whoever wants it to its end.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{Command, desk::Done, library::LedgerKind},
    error::{ErrorCode, Refusal},
    id::ChangeId,
    text::Line,
};

use super::{
    Due, Ledger, News, Piece, Row, Stands, folder,
    image::{Image, hash},
    is_within, undo,
    work::{Act, Back, Clear, Did, Left, Moves, NotReady, Order, Prepare, Ready, Text, To, Todo},
};
use crate::{
    engine::{
        Cx, On, Outcome, Step, Unasked,
        io::files::{Item, New},
        on,
    },
    limits::{BACK_AGAIN, CHANGE_WAIT, CHANGES_KEPT_MAX, FOLDER_BYTES_MAX, HASHED_FILE_BYTES_MAX, PARTS_MAX},
    model::{
        Model,
        place::{Place, Words},
    },
};

impl Begun {
    fn draft(&self) -> Option<&Row> {
        if let Self::Draft { row, .. } = self { Some(row) } else { None }
    }
}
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
    /// One line of a file that others write, too, without its line end. A new one comes at the end. The file is made if it isn't there.
    Line { at: Place, was: Option<Arc<[u8]>>, to: Option<Arc<[u8]>> },
    /// To a place where nothing is, on the same disk. What is in a folder goes with it, whatever that is by then, and comes back with it.
    Move { item: Item, to: Place },
}

/// A change that this core is at. All its places are its own.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Begun {
    /// A worker looks at everything. It isn't stored yet, and has no parts.
    Draft {
        order: Arc<Order>,
        row: Arc<Row>,
        is_kept: bool,
    },
    Acts {
        is_kept: bool,
    },
    GoesBack {
        why: Refusal,
    },
}

/// Begins a change. `C` of the `On` is the same number once it is done, and it is the last thing of its unit that is stored: news says it in
/// that very unit. A refusal instead: nothing was changed, or it says what is left. Whoever stops waiting for it doesn't have it.
pub fn change(cx: &mut Cx<'_>, change: Change) -> Result<On<ChangeId>, Refusal> {
    let Change { kind, action, summary, why, parts, is_kept } = change;
    let row = Row { kind, action, summary, why, by: cx.caller.clone(), at: cx.now().wall, stands: Stands::Done, parts: vec![], kept: None, undoes: None, puts_back: None, outside: vec![] };
    let todo = parts.into_iter().map(todo).collect::<Result<_, _>>()?;
    begin(cx, row, todo, vec![], is_kept).map(|(_, on)| on)
}
fn todo(part: Part) -> Result<Todo, Refusal> {
    let too_large = || Refusal::new(ErrorCode::TooLarge, "This is more than Deckhand can keep of one thing.");
    Ok(match part {
        Part::Whole { at, was, to: Some(new) } => {
            let (one, all) = match &new {
                New::File(file) => (file.text.len(), 0),
                New::Folder(folder) => (folder.files.iter().map(|(_, file)| file.text.len()).max().unwrap_or(0), folder.files.iter().map(|(_, file)| file.text.len()).sum()),
                New::Link(_) => (0, 0),
            };
            if one > HASHED_FILE_BYTES_MAX || all > FOLDER_BYTES_MAX {
                return Err(too_large());
            }
            Todo::Whole { at, was, to: To::New(new) }
        }
        Part::Whole { at, was, to: None } => Todo::Whole { at, was, to: To::Nothing },
        Part::Line { at, was, to } => {
            assert!(was.is_some() || to.is_some(), "a line that isn't there becomes none");
            assert!(was.iter().chain(&to).all(|line| !line.is_empty() && !line.contains(&b'\n')), "that isn't one line");
            Todo::Line { at, was: was.map(|line| hash(&line)), to: to.map(Text::New), stood: None }
        }
        Part::Move { item, to } => Todo::Move { from: item.at, is: Moves::Seen(item.is), to },
    })
}
pub(super) fn begin(cx: &mut Cx<'_>, row: Row, todo: Vec<Todo>, tidies: Vec<Place>, is_kept: bool) -> Result<(ChangeId, On<ChangeId>), Refusal> {
    if todo.len() > PARTS_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This is too much for one change."));
    }
    assert!(!todo.is_empty(), "a change of nothing");
    let own = folder(cx.model);
    for (n, one) in todo.iter().enumerate() {
        if one.places().any(|place| overlap(place, &own)) {
            return Err(Refusal::new(ErrorCode::WrongKind, "This is where Deckhand keeps its own."));
        }
        let is_apart = |other: &Todo| match (one, other) {
            (Todo::Line { at, .. }, Todo::Line { at: there, .. }) if at == there => true,
            _ => !one.places().any(|one| other.places().any(|other| overlap(one, other))),
        };
        assert!(todo[..n].iter().all(is_apart), "two parts of one change are about the same place");
    }
    is_free(cx.model, None, todo.iter().flat_map(Todo::places))?;
    let change: ChangeId = cx.new_id();
    // (a store that was put back gives a number twice. What the other one kept isn't this one's)
    let name = format!("{change}-{:016x}", cx.new_child().get());
    let order = Arc::new(Order { change, folder: Ledger::folder(cx.model, &name), todo, tidies });
    cx.begin(on::work(Prepare(order.clone())), Preparing(change))?;
    // (else a power cut could forget the folder, with old texts in it for ever)
    cx.model.ledger.unneeded.insert(name.clone(), ());
    cx.lasts();
    let row = Arc::new(Row { kept: Some(name), ..row });
    cx.model.ledger.begun.insert(change, Begun::Draft { order, row, is_kept });
    Ok((change, on::end_of(&change, CHANGE_WAIT)))
}
/// Something was chosen that is only in the store, like a setting for agents: in this very unit. `what`: which one, the same each time.
/// `back`: the command that sets it as it was before. An undo has that done by the rights of whoever wants it.
pub fn chosen(cx: &mut Cx<'_>, kind: LedgerKind, action: Line, what: Line, back: impl Into<Command>) -> ChangeId {
    let change = cx.new_id();
    let parts = vec![Piece::Choice { what, back: Box::new(back.into()) }];
    let row = Row { kind, action, summary: None, why: None, by: cx.caller.clone(), at: cx.now().wall, stands: Stands::Done, parts, kept: None, undoes: None, puts_back: None, outside: vec![] };
    Ledger::add(cx, change, row);
    cx.tell(News::Changed(change));
    change
}
impl Ledger {
    /// A change that no worker has to make.
    pub(super) fn add(cx: &mut Cx<'_>, id: ChangeId, row: Row) {
        cx.model.ledger.changes.insert(id, row);
        drop_oldest(cx);
    }
}

/// Whether a change is at this place now, or at something in it or above it: nobody else changes it meanwhile, or hands it out.
pub fn is_open(model: &Model, place: &Place) -> bool {
    open(model).any(|(_, its)| overlap(its, place))
}
fn open(model: &Model) -> impl Iterator<Item = (ChangeId, &Place)> {
    fn its(id: ChangeId, row: &Row) -> impl Iterator<Item = (ChangeId, &Place)> {
        row.at_work().flat_map(|(_, part)| part.places()).map(move |place| (id, place))
    }
    let ledger = &model.ledger;
    let drafts = ledger.begun.iter().filter_map(|(id, begun)| if let Begun::Draft { order, .. } = begun { Some((*id, order)) } else { None });
    let drafted = drafts.flat_map(|(id, order)| order.todo.iter().flat_map(Todo::places).map(move |place| (id, place)));
    drafted.chain(ledger.changes.iter().flat_map(|(id, row)| its(*id, row)))
}
fn is_free<'a>(model: &Model, own: Option<ChangeId>, places: impl IntoIterator<Item = &'a Place>) -> Result<(), Refusal> {
    let taken = places.into_iter().find(|place| open(model).any(|(id, its)| Some(id) != own && overlap(its, place)));
    let busy = |place: &Place| Refusal::new(ErrorCode::Busy, format!("Another change of {} isn't over yet.", place.name()));
    taken.map_or(Ok(()), |place| Err(busy(place)))
}
/// Whether one is the other, or in it. Some disks take `Notes` for `notes`, and nobody here can ask which: so for whoever wants to change
/// something at the same time they are the same everywhere.
pub(super) fn overlap(one: &Place, other: &Place) -> bool {
    let folded = |place: &Place| place.told().as_str().to_lowercase();
    let (one, other) = (folded(one), folded(other));
    let holds = |folder: &str, it: &str| it.strip_prefix(folder.trim_end_matches('/')).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    holds(&one, &other) || holds(&other, &one)
}

// ---- the steps
#[derive(Debug, Clone, PartialEq)]
struct Preparing(ChangeId);
#[derive(Debug, Clone, PartialEq)]
struct Acting(ChangeId);
#[derive(Debug, Clone, PartialEq)]
struct GoingBack(ChangeId);
#[derive(Debug, Clone, PartialEq)]
struct Clearing(Vec<String>);

impl Unasked for Preparing {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<ChangeId>(&self.0))
    }
}
impl Step for Preparing {
    type Came = Result<Ready, NotReady>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let ready = came.unwrap_or_else(|why| Err(why.into()));
        if let Err(NotReady { why, differs }) = ready.and_then(|ready| Ok(prepared(cx, self.0, ready)?)) {
            let Some(Begun::Draft { row, .. }) = cx.model.ledger.begun.remove(&self.0) else { unreachable!("it is only looked at") };
            if let Some((nth, now)) = differs {
                undo::differs(cx.model, &row, nth, now);
            }
            wakes(cx, Due::Clear, Duration::ZERO);
            cx.end_of::<ChangeId>(&self.0, &Err(why));
        }
        Ok(Done {}.into())
    }
}
/// It is stored with all its places, and then a worker does it.
fn prepared(cx: &mut Cx<'_>, id: ChangeId, ready: Ready) -> Result<(), Refusal> {
    // (only now is it known where they really are)
    is_free(cx.model, Some(id), ready.pieces.iter().flat_map(Piece::places))?;
    let Some(Begun::Draft { order, row, is_kept }) = cx.model.ledger.begun.get(&id).cloned() else { unreachable!("it is only looked at") };
    let row = Row { stands: Stands::UnderWay { left: vec![] }, parts: ready.pieces.clone(), ..(*row).clone() };
    // (then it is done with that: nothing of it is ever put back)
    let is_right = order.todo.iter().all(|todo| matches!(todo, Todo::Right { .. }));
    if !is_right {
        cx.begin(on::work(Act(order, Arc::new(ready))), Acting(id))?;
    } else if !cx.is_awaited::<ChangeId>(&id) {
        return Err(Refusal::new(ErrorCode::Cancelled, "It isn't wanted any more."));
    }
    let ledger = &mut cx.model.ledger;
    ledger.unneeded.remove(row.kept.as_ref().expect("each has a folder"));
    ledger.changes.insert(id, row);
    ledger.begun.insert(id, Begun::Acts { is_kept });
    worked(cx.model);
    if is_right {
        is_done(cx, id);
        cx.end_of(&id, &Ok(id));
    }
    Ok(())
}
impl Unasked for Acting {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<ChangeId>(&self.0))
    }
}
impl Step for Acting {
    type Came = Did;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Did, Refusal>) -> Outcome<Done> {
        let id = self.0;
        match came {
            Ok(Did::All) if cx.is_awaited::<ChangeId>(&id) => {
                is_done(cx, id);
                cx.end_of(&id, &Ok(id));
            }
            Ok(Did::All) => goes_back(cx, id, Refusal::new(ErrorCode::Cancelled, "It isn't wanted any more.")),
            Ok(Did::Broke { why, left }) => went_back(cx, id, &why, left),
            // It never began, or nobody knows how far it came, or the store doesn't take that it is done.
            Err(why) => goes_back(cx, id, why),
        }
        Ok(Done {}.into())
    }
}
fn is_done(cx: &mut Cx<'_>, id: ChangeId) {
    let Some(Begun::Acts { is_kept }) = cx.model.ledger.begun.remove(&id) else { unreachable!("this core does it") };
    let row = cx.model.ledger.changes.change(&id).expect("it is under way");
    row.stands = Stands::Done;
    let row = row.clone();
    // (else the next core could take back, after a power cut, what somebody was told is done)
    cx.lasts();
    if !is_kept {
        keeps_nothing(cx, id, &row);
    }
    if let Some(of) = row.undoes {
        undo::is_undone(cx, of, Some(id));
    }
    undo::is_seen_to(cx.model, id, &row);
    worked(cx.model);
    cx.tell(News::Changed(id));
    drop_oldest(cx);
}
/// Nor does any earlier change of the same places.
fn keeps_nothing(cx: &mut Cx<'_>, id: ChangeId, row: &Row) {
    let of_it = |it: &Row| it.parts.iter().any(|part| row.parts.iter().any(|its| its.covers(part)));
    let ids: Vec<_> = cx.model.ledger.changes.iter().filter(|(its, it)| **its == id || !it.is_under_way() && of_it(it)).map(|(id, _)| *id).collect();
    ids.into_iter().for_each(|id| forget_kept(cx, id));
}
/// It can't be undone any more.
pub(super) fn forget_kept(cx: &mut Cx<'_>, id: ChangeId) {
    let name = cx.model.ledger.changes.change(&id).and_then(|row| row.kept.take());
    if let Some(name) = name {
        cx.model.ledger.unneeded.insert(name, ());
        wakes(cx, Due::Clear, Duration::ZERO);
    }
}
fn drop_oldest(cx: &mut Cx<'_>) {
    let ledger = &cx.model.ledger;
    let more = ledger.changes.len().saturating_sub(CHANGES_KEPT_MAX);
    let undone: BTreeSet<_> =
        ledger.changes.iter().filter(|(_, row)| row.is_under_way()).filter_map(|(_, row)| row.undoes).chain(ledger.begun.iter().filter_map(|(_, it)| it.draft()?.undoes)).collect();
    let gone: Vec<_> = ledger.changes.iter().filter(|(id, row)| !row.is_under_way() && !undone.contains(id)).map(|(id, _)| *id).take(more).collect();
    for id in gone {
        forget_kept(cx, id);
        cx.model.ledger.changes.remove(&id);
    }
}

// ---- the way back
/// A worker puts back what was there before. The same if it has never begun.
fn goes_back(cx: &mut Cx<'_>, id: ChangeId, why: Refusal) {
    // (the first reason is the one that somebody wants to hear)
    if !matches!(cx.model.ledger.begun.get(&id), Some(Begun::GoesBack { .. })) {
        cx.model.ledger.begun.insert(id, Begun::GoesBack { why });
    }
    // (one that didn't end in time may still be at it)
    let is_at_it = cx.is_at_work(|step: &Acting| step.0 == id) || cx.is_at_work(|step: &GoingBack| step.0 == id);
    let row = cx.model.ledger.changes.get(&id).expect("it is under way");
    let folder = Ledger::folder(cx.model, row.kept.as_ref().expect("it is under way"));
    let job = Back(id, folder, row.at_work().map(|(n, part)| (n, part.clone())).collect());
    if is_at_it || cx.begin(on::work(job), GoingBack(id)).is_err() {
        wakes(cx, Due::Back(id), BACK_AGAIN);
    }
}
impl Unasked for GoingBack {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
impl Step for GoingBack {
    type Came = Vec<Left>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Left>, Refusal>) -> Outcome<Done> {
        let id = self.0;
        match came {
            Ok(left) => {
                let Some(Begun::GoesBack { why }) = cx.model.ledger.begun.get(&id).cloned() else { unreachable!("it goes back") };
                went_back(cx, id, &why, left);
            }
            // (nobody knows how far that came, and it can be done again)
            Err(_) => wakes(cx, Due::Back(id), BACK_AGAIN),
        }
        Ok(Done {}.into())
    }
}
/// All of it is as it was before, but for what is left.
fn went_back(cx: &mut Cx<'_>, id: ChangeId, why: &Refusal, left: Vec<Left>) {
    worked(cx.model);
    cx.model.ledger.begun.remove(&id);
    if left.is_empty() {
        forget_kept(cx, id);
        cx.model.ledger.changes.remove(&id);
        cx.tell(News::WentBack(id));
        return cx.end_of::<ChangeId>(&id, &Err(why.clone()));
    }
    if left.iter().any(|it| !it.theirs) {
        wakes(cx, Due::Back(id), BACK_AGAIN);
    }
    let row = cx.model.ledger.changes.change(&id).expect("it is under way");
    let named: Vec<_> = left.iter().map(|it| it.why.told()).collect();
    let told = Refusal::new(ErrorCode::Interrupted, format!("{} Not all of it could be put back: {} It is in the list of changes as {id}.", why.message(), named.join(" ")));
    if row.stands != (Stands::UnderWay { left: left.clone() }) {
        row.stands = Stands::UnderWay { left };
    }
    cx.end_of::<ChangeId>(&id, &Err(told));
}
/// Tries once more to put back what is left. It never ends well: its row is gone, if nothing is left then.
pub(super) fn again(cx: &mut Cx<'_>, id: ChangeId) -> Result<On<ChangeId>, Refusal> {
    match cx.model.ledger.begun.get(&id) {
        // (whoever waits for the end of that would keep it alive, and take it for the end of its undo)
        Some(Begun::Acts { .. }) => return Err(isnt_over()),
        Some(_) => {}
        None => _ = cx.model.ledger.due.insert(Due::Back(id), Moment(0)),
    }
    Ok(on::end_of(&id, CHANGE_WAIT))
}
pub(super) fn isnt_over() -> Refusal {
    Refusal::new(ErrorCode::Busy, "This change isn't over yet.")
}

/// Whether the core is at it now, or will be by itself.
pub(super) fn is_at_work(model: &Model, id: ChangeId) -> bool {
    model.ledger.begun.get(&id).is_some()
}
/// The user has said that what is at this place is right. So a change that couldn't put it back needs nothing more there. Whether there
/// was one.
pub(super) fn settle(cx: &mut Cx<'_>, at: &Place) -> bool {
    let is_its = |row: &Row, it: &Left| row.parts.get(it.part as usize).is_some_and(|part| part.places().any(|place| place == at));
    let of = |(id, row): (&ChangeId, &Row)| match &row.stands {
        Stands::UnderWay { left } if left.iter().any(|it| is_its(row, it)) && !is_at_work(cx.model, *id) => Some(*id),
        _ => None,
    };
    let Some(id) = cx.model.ledger.changes.iter().find_map(of) else { return false };
    let row = cx.model.ledger.changes.get(&id).expect("just found").clone();
    let Stands::UnderWay { mut left } = row.stands.clone() else { return false };
    left.retain(|it| !is_its(&row, it));
    if left.is_empty() {
        // (what it kept of that place is what the user doesn't want back)
        forget_kept(cx, id);
        cx.model.ledger.changes.remove(&id);
        cx.model.ledger.due.remove(&Due::Back(id));
        cx.tell(News::WentBack(id));
    } else {
        // It is asked no more what is there, so the next try passes it over.
        let row = cx.model.ledger.changes.change(&id).expect("just found");
        row.stands = Stands::UnderWay { left };
    }
    true
}

// ---- what the core does by itself
/// What the core before this one left in the middle.
pub(super) fn start(cx: &mut Cx<'_>) {
    let open: Vec<_> = cx.model.ledger.changes.iter().filter(|(_, row)| row.is_under_way()).map(|(id, _)| *id).collect();
    open.into_iter().for_each(|id| wakes(cx, Due::Back(id), Duration::ZERO));
    if !cx.model.ledger.unneeded.is_empty() {
        wakes(cx, Due::Clear, Duration::ZERO);
    }
}
fn wakes(cx: &mut Cx<'_>, what: Due, after: Duration) {
    let at = cx.now().mono.after(after);
    cx.model.ledger.due.insert(what, at);
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    for what in cx.model.ledger.due.remove_each(|_, at| *at <= now) {
        match what {
            Due::Back(id) if cx.model.ledger.changes.get(&id).is_some_and(Row::is_under_way) => goes_back(cx, id, Refusal::new(ErrorCode::Interrupted, "It was interrupted.")),
            Due::Back(_) => {}
            Due::Clear => clears(cx),
        }
    }
}
fn clears(cx: &mut Cx<'_>) {
    let ledger = &cx.model.ledger;
    let begun: BTreeSet<_> = ledger.begun.iter().filter_map(|(_, begun)| begun.draft()?.kept.clone()).collect();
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
impl Unasked for Clearing {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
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
                cx.model.ledger.unneeded.remove(name);
            }
        }
        Ok(Done {}.into())
    }
}
/// See `Ledger::worked`.
fn worked(model: &mut Model) {
    let before = model.ledger.worked.get(&()).copied().unwrap_or(0);
    model.ledger.worked.insert((), before + 1);
}

/// What always holds.
pub(super) fn check(model: &Model) {
    let ledger = &model.ledger;
    assert!(ledger.changes.iter().filter(|(_, row)| !row.is_under_way()).count() <= CHANGES_KEPT_MAX + ledger.begun.len(), "more changes than are kept");
    let mut kept = BTreeSet::new();
    for (id, row) in ledger.changes.iter() {
        assert!(!row.parts.is_empty(), "{id} changed nothing");
        assert!(row.kept.is_none() || kept.insert(row.kept.clone()) && ledger.unneeded.get(row.kept.as_ref().expect("just looked")).is_none(), "{id} shares its folder, or that goes");
        assert!(!row.is_under_way() || row.kept.is_some(), "{id} couldn't go back");
        let Stands::UnderWay { left } = &row.stands else { continue };
        let is_seen_to = ledger.begun.get(id).is_some() || ledger.due.get(&Due::Back(*id)).is_some();
        assert!(is_seen_to || !left.is_empty() && left.iter().all(|it| it.theirs), "{id} is under way, and nobody is at it");
    }
    let own: Vec<_> = open(model).collect();
    for (n, (id, place)) in own.iter().enumerate() {
        // (two drafts can turn out to be about one place. The second one is refused then)
        assert!(own[..n].iter().all(|(other, its)| other == id || !(is_within(its, place) || is_within(place, its))), "{id} and another change are at one place");
    }
}
