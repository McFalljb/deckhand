//! What Deckhand knows: one value, and what the engine asks of each part of it. **Nothing here names a domain:** a core is given all of
//! them once, at its start ([`Domains`]).

pub mod place;
pub mod rows;
#[cfg(any(test, feature = "testing"))]
mod testing;

use std::{
    any::{Any, TypeId, type_name},
    cell::Cell,
    collections::BTreeMap,
    marker::PhantomData,
    ops::{Index, IndexMut},
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::Command,
    id::ClientId,
    view::{ViewName, Views},
};

use crate::{
    engine::{
        Cx, Now, Own,
        above::{Above, ForEngine},
        command::AnyCommand,
    },
    views::See,
};
use rows::{Change, State, Table};

/// What the engine asks of a domain. All of it may be left out.
#[allow(unused_variables, reason = "the names say what each is given")]
pub trait Domain: State {
    /// The core has read its store, and nobody is connected yet.
    fn start(cx: &mut Cx<'_>) {}
    /// Something happened in a domain that this one uses. In the same turn, after the handler. It is told everything, and only those
    /// that stand above a domain can name its news.
    fn hear(cx: &mut Cx<'_>, news: &News) {}
    /// When it wants to be woken, worked out from what it and those below it know. `due` is called then, in a unit of its own.
    fn next(model: &Model, now: Now) -> Option<Moment> {
        None
    }
    fn due(cx: &mut Cx<'_>) {}
    /// Whether it needs a core, also with nobody there: a job that is to run tonight, web access that is on. Without anybody who
    /// does, the core ends after `limits::REST`. It is asked after every turn. Not of a program that runs: `launch` says that.
    fn keeps_awake(model: &Model, now: Now) -> bool {
        false
    }
    /// Whether it keeps something for this run of a client, who then finds it when they come back within the hour. Else, or once that
    /// is over, it hears that they have left (`links::News::Left`), and lets go of it.
    fn keeps_for(&self, client: ClientId) -> bool {
        false
    }
    /// Its invariants. After every turn of every test.
    fn check(model: &Model) {}

    // ---- what a core has of it that is put together of parts, as each package's tests do (`engine::testing::cast`). It stands here, and
    // whoever stands above writes none of it again. (The program has tables of all, so that nothing is left out: deckhand-core's `tables.rs`)
    /// What it does for the engine.
    const FOR_ENGINE: ForEngine = ForEngine::Nothing;
    /// Its own, by `commands! { … }`.
    fn command(command: &Command) -> Option<Box<dyn AnyCommand + '_>> {
        None
    }
    /// Makes this view, or fills in what is its own once those below have made it.
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {}
    /// Of a view that it makes: `Domains::names_agents`.
    fn names_agents(view: ViewName) -> bool {
        false
    }
}

/// The `News` of a domain, or of the engine's links: `state!` says it of the one beside it.
#[diagnostic::on_unimplemented(message = "`{Self}` is no domain's news, so nobody would hear it", note = "tell the `News` that stands beside the domain's `state!`")]
pub trait IsNews: Any {}
/// What a domain, or the engine's links, tells those that use it: `if let Some(settings::News::Colours) = news.of()`.
pub struct News(Box<dyn Any>);
impl News {
    pub fn new(news: impl IsNews) -> Self {
        Self(Box::new(news))
    }
    pub fn of<N: Any>(&self) -> Option<&N> {
        self.0.downcast_ref()
    }
}

/// All that a core is put together of, below whom nobody knows of it. The program has one of these, and a domain's tests have one with
/// only that domain and those that it uses.
pub struct Domains {
    /// In their order: each hears, starts and is woken after those that it uses.
    pub parts: &'static [Part],
    /// Whoever does it.
    pub commands: fn(&Command) -> Box<dyn AnyCommand + '_>,
    /// Builds one view. What a domain has no view of yet is left out.
    pub views: fn(ViewName, &See<'_>, &mut Views),
    /// Whether it can name an agent, or a tab that one is in.
    pub names_agents: fn(ViewName) -> bool,
    pub above: Above,
}
/// One domain, for `Domains::parts`.
pub struct Part {
    new: fn() -> Box<dyn Slot>,
    pub start: fn(&mut Cx<'_>),
    pub hear: fn(&mut Cx<'_>, &News),
    pub next: fn(&Model, Now) -> Option<Moment>,
    pub due: fn(&mut Cx<'_>),
    keeps_awake: fn(&Model, Now) -> bool,
    check: fn(&Model),
    pub for_engine: ForEngine,
    pub command: fn(&Command) -> Option<Box<dyn AnyCommand + '_>>,
    pub view: fn(ViewName, &See<'_>, &mut Views),
    pub names_agents: fn(ViewName) -> bool,
}
impl Part {
    pub const fn of<D: Domain>() -> Self {
        Self {
            new: || Box::new(D::default()),
            start: D::start,
            hear: D::hear,
            next: D::next,
            due: D::due,
            keeps_awake: D::keeps_awake,
            check: D::check,
            for_engine: D::FOR_ENGINE,
            command: D::command,
            view: D::view,
            names_agents: D::names_agents,
        }
    }
}
/// A domain's state, whatever is in it.
trait Slot: Any {
    fn each_of_its(&self, see: &mut dyn FnMut(&dyn Table));
    fn each_of_its_mut(&mut self, see: &mut dyn FnMut(&mut dyn Table));
    fn keeps_some(&self, client: ClientId) -> bool;
}
impl<D: Domain> Slot for D {
    fn each_of_its(&self, see: &mut dyn FnMut(&dyn Table)) {
        self.each_table(see);
    }
    fn each_of_its_mut(&mut self, see: &mut dyn FnMut(&mut dyn Table)) {
        self.each_table_mut(see);
    }
    fn keeps_some(&self, client: ClientId) -> bool {
        self.keeps_for(client)
    }
}
/// It in the model. A turn goes only over the tables of those that somebody has opened, so **nobody gets a state to change but by `open`,
/// or to read but by `look`**, and `check_tables` holds that.
struct Held {
    state: Box<dyn Slot>,
    /// The place of its first table among all.
    first: usize,
    /// Somebody could change it since the last `settle`.
    is_open: bool,
    /// Somebody could look at it since the last `take_seen`.
    was_looked_at: Cell<bool>,
}
impl Held {
    fn look(&self) -> &dyn Slot {
        self.was_looked_at.set(true);
        &*self.state
    }
    fn open(&mut self) -> &mut dyn Slot {
        self.is_open = true;
        self.was_looked_at.set(true);
        &mut *self.state
    }
}

/// Names a domain's state: `cx.model[Settings]`. `state!` makes one beside each, of the same name.
pub struct Key<S>(PhantomData<fn() -> S>);
impl<S> Key<S> {
    #[allow(clippy::new_without_default, reason = "there is one of each, a constant")]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

/// Every domain's state, each in a slot of its own that is found by its type. Its tables are the domain's own: others use what its
/// `mod.rs` offers.
pub struct Model {
    pub engine: Own,
    domains: &'static Domains,
    slots: Vec<Held>,
    /// Where each is.
    at: BTreeMap<TypeId, usize>,
    /// Of every table, as it was at the last `settle`.
    generations: Vec<u64>,
    /// The store lacks something: only after a commit that failed.
    owes: bool,
}
impl<S: Domain> Index<Key<S>> for Model {
    type Output = S;
    #[inline]
    fn index(&self, _: Key<S>) -> &S {
        self.slot(TypeId::of::<S>()).and_then(|slot| (slot as &dyn Any).downcast_ref()).unwrap_or_else(|| isnt_here(type_name::<S>()))
    }
}
impl<S: Domain> IndexMut<Key<S>> for Model {
    #[inline]
    fn index_mut(&mut self, _: Key<S>) -> &mut S {
        self.slot_mut(TypeId::of::<S>()).and_then(|slot| (slot as &mut dyn Any).downcast_mut()).unwrap_or_else(|| isnt_here(type_name::<S>()))
    }
}
fn isnt_here(state: &str) -> ! {
    panic!("this core was put together without {state}: `Domains::parts`, or `Above::others`")
}

impl Model {
    pub fn new(domains: &'static Domains) -> Self {
        let (engine, mut generations) = (Own::default(), vec![]);
        engine.each_table(&mut |table| generations.push(table.generation()));
        let each = |part: &Part| {
            let (state, first) = ((part.new)(), generations.len());
            state.each_of_its(&mut |table| generations.push(table.generation()));
            Held { state, first, is_open: false, was_looked_at: Cell::new(false) }
        };
        let slots: Vec<_> = domains.parts.iter().map(each).collect();
        let at: BTreeMap<_, _> = slots.iter().enumerate().map(|(at, slot)| ((&*slot.state as &dyn Any).type_id(), at)).collect();
        assert_eq!(at.len(), slots.len(), "a domain is in there twice");
        Self { engine, domains, slots, at, generations, owes: false }
    }
    /// (Not generic: only the thin shells around it are compiled in each package that uses them.)
    fn slot(&self, state: TypeId) -> Option<&dyn Slot> {
        self.at.get(&state).map(|at| self.slots[*at].look())
    }
    fn slot_mut(&mut self, state: TypeId) -> Option<&mut dyn Slot> {
        self.at.get(&state).map(|at| self.slots[*at].open())
    }
    /// Whether this core has it at all: a package's tests can turn `testing` on for a core without `Probe`.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn has<S: Domain>(&self, _: Key<S>) -> bool {
        self.slot(TypeId::of::<S>()).is_some()
    }
    pub(crate) fn domains(&self) -> &'static Domains {
        self.domains
    }
    /// What the engine and the views ask of the domains. **It is theirs alone:** a domain that had it could call each one above it.
    pub(crate) fn above(&self) -> &'static Above {
        &self.domains.above
    }
    /// What this core was given of a domain's own, for that one: a table whose type is the domain's (`Above::others`). It stops without
    /// one, if only an empty one, and doesn't go on without whoever should have been asked.
    pub fn given<T: Any>(&self) -> &'static T {
        let is = |it: &&'static (dyn Any + Sync)| (*it as &dyn Any).downcast_ref();
        self.domains.above.others.iter().find_map(is).unwrap_or_else(|| isnt_here(type_name::<T>()))
    }
    /// The engine's, then each domain's: always in the same order.
    fn each_table(&self, see: &mut dyn FnMut(&dyn Table)) {
        self.engine.each_table(see);
        self.slots.iter().for_each(|slot| slot.state.each_of_its(see));
    }
    pub fn each_table_mut(&mut self, see: &mut dyn FnMut(&mut dyn Table)) {
        self.engine.each_table_mut(see);
        self.slots.iter_mut().for_each(|slot| slot.state.each_of_its_mut(see));
    }
    /// The same without the domains that nobody has opened since the last `settle`: no table of theirs is touched.
    pub(crate) fn each_open(&self, see: &mut dyn FnMut(&dyn Table)) {
        self.engine.each_table(see);
        self.each_open_of_the_domains(see);
    }
    fn each_open_mut(&mut self, see: &mut dyn FnMut(&mut dyn Table)) {
        self.engine.each_table_mut(see);
        self.slots.iter_mut().filter(|slot| slot.is_open).for_each(|slot| slot.state.each_of_its_mut(see));
    }
    fn each_open_of_the_domains(&self, see: &mut dyn FnMut(&dyn Table)) {
        self.slots.iter().filter(|slot| slot.is_open).for_each(|slot| slot.state.each_of_its(see));
    }
    /// The tables that somebody has looked at since this was last asked: the place of each, and its generation.
    pub(crate) fn take_seen(&self) -> Vec<(usize, u64)> {
        let (mut seen, at) = (vec![], Cell::new(0));
        let mut see = |table: &dyn Table| {
            let at = at.replace(at.get() + 1);
            if table.take_seen() {
                seen.push((at, table.generation()));
            }
        };
        self.engine.each_table(&mut see);
        for slot in self.slots.iter().filter(|slot| slot.was_looked_at.take()) {
            at.set(slot.first);
            slot.state.each_of_its(&mut see);
        }
        seen
    }
    /// Of every table, by its place.
    pub(crate) fn generations(&self) -> &[u64] {
        &self.generations
    }
    pub fn next(&self, now: Now) -> Option<Moment> {
        Own::next(self, now).into_iter().chain(self.domains.parts.iter().filter_map(|part| (part.next)(self, now))).min()
    }
    pub fn keeps_awake(&self, now: Now) -> bool {
        self.domains.parts.iter().any(|part| (part.keeps_awake)(self, now)) || Own::keeps_awake(self, now)
    }
    pub fn keeps_for(&self, client: ClientId) -> bool {
        self.slots.iter().any(|slot| slot.look().keeps_some(client))
    }
    pub fn check(&self) {
        self.check_tables();
        self.domains.parts.iter().for_each(|part| (part.check)(self));
    }
    /// That no table is missed by what goes only over some of them.
    fn check_tables(&self) {
        for slot in &self.slots {
            assert!(!slot.is_open, "a domain stayed open after settle");
            slot.state.each_of_its(&mut |table| {
                assert!(!table.touched(), "{:?} was changed, and nobody opened its domain: that is never stored", table.kept());
                assert!(slot.was_looked_at.get() || !table.take_seen(), "{:?} was looked at, and no view would know", table.kept());
            });
        }
        let mut now = vec![];
        self.each_table(&mut |table| now.push(table.generation()));
        assert_eq!(now, self.generations, "a table was changed, and no view would know");
        assert_eq!(self.owes, !self.all_owed().is_empty(), "the store lacks something, and nobody knows");
    }
    pub fn is_touched(&self) -> bool {
        let mut is_touched = false;
        self.each_open(&mut |table| is_touched |= table.touched());
        is_touched
    }
    /// Whether a domain has changed something that is stored. What the engine writes down for itself, like a question or the
    /// last id, is nothing that anybody wanted.
    pub(crate) fn has_lasting_change(&self) -> bool {
        let mut has = false;
        self.each_open_of_the_domains(&mut |table| has |= table.touched() && table.kept().is_some());
        has
    }
    /// Whether all that was changed can be taken back.
    pub(crate) fn can_undo(&self) -> bool {
        let mut can = true;
        self.each_open(&mut |table| can &= table.can_undo() || !table.touched());
        can
    }
    /// (What was opened stays so until `settle`: a `Loose` table is still touched.)
    pub fn undo(&mut self) {
        self.each_open_mut(&mut |table| table.undo());
    }
    /// What the store lacks.
    pub fn owed(&self) -> Vec<Change> {
        if self.owes { self.all_owed() } else { vec![] }
    }
    fn all_owed(&self) -> Vec<Change> {
        let mut owed = vec![];
        self.each_table(&mut |table| table.owed(&mut owed));
        owed
    }
    pub fn owes(&self) -> bool {
        self.owes
    }
    /// What was changed stays, and the next commit stores it.
    pub(crate) fn owe(&mut self) {
        self.each_open_mut(&mut |table| table.owe());
        self.owes = !self.all_owed().is_empty();
    }
    pub fn paid(&mut self) {
        if std::mem::take(&mut self.owes) {
            self.engine.each_table_mut(&mut |table| table.paid());
            self.slots.iter_mut().for_each(|slot| slot.state.each_of_its_mut(&mut |table| table.paid()));
        }
    }
    pub fn settle(&mut self) {
        let Self { engine, slots, generations, .. } = self;
        let at = Cell::new(0);
        let mut settle = |table: &mut dyn Table| {
            table.settle();
            generations[at.replace(at.get() + 1)] = table.generation();
        };
        engine.each_table_mut(&mut settle);
        for slot in slots.iter_mut().filter(|slot| slot.is_open) {
            at.set(slot.first);
            slot.state.each_of_its_mut(&mut settle);
            slot.is_open = false;
        }
    }
}
