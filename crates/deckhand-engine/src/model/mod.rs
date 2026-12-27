//! What Deckhand knows: one value, and what the engine asks of each part of it. **Nothing here names a domain:** a core is given all of
//! them once, at its start ([`Domains`]).

pub mod place;
pub mod rows;

use std::{
    any::{Any, TypeId, type_name},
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
    fn keeps_awake(&self, now: Now) -> bool {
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
    fn its_tables(&self) -> Vec<&dyn Table>;
    fn its_tables_mut(&mut self) -> Vec<&mut dyn Table>;
    fn is_awake(&self, now: Now) -> bool;
    fn keeps_some(&self, client: ClientId) -> bool;
}
impl<D: Domain> Slot for D {
    fn its_tables(&self) -> Vec<&dyn Table> {
        self.tables()
    }
    fn its_tables_mut(&mut self) -> Vec<&mut dyn Table> {
        self.tables_mut()
    }
    fn is_awake(&self, now: Now) -> bool {
        self.keeps_awake(now)
    }
    fn keeps_some(&self, client: ClientId) -> bool {
        self.keeps_for(client)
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
    slots: Vec<Box<dyn Slot>>,
    /// Where each is.
    at: BTreeMap<TypeId, usize>,
}
impl<S: Domain> Index<Key<S>> for Model {
    type Output = S;
    #[inline]
    fn index(&self, _: Key<S>) -> &S {
        self.slot(TypeId::of::<S>()).and_then(<dyn Any>::downcast_ref).unwrap_or_else(|| isnt_here(type_name::<S>()))
    }
}
impl<S: Domain> IndexMut<Key<S>> for Model {
    #[inline]
    fn index_mut(&mut self, _: Key<S>) -> &mut S {
        self.slot_mut(TypeId::of::<S>()).and_then(<dyn Any>::downcast_mut).unwrap_or_else(|| isnt_here(type_name::<S>()))
    }
}
fn isnt_here(state: &str) -> ! {
    panic!("this core was put together without {state}: `Domains::parts`, or `Above::others`")
}

impl Model {
    pub fn new(domains: &'static Domains) -> Self {
        let slots: Vec<_> = domains.parts.iter().map(|part| (part.new)()).collect();
        let at: BTreeMap<_, _> = slots.iter().enumerate().map(|(at, slot)| ((&**slot as &dyn Any).type_id(), at)).collect();
        assert_eq!(at.len(), slots.len(), "a domain is in there twice");
        Self { engine: Own::default(), domains, slots, at }
    }
    /// (Not generic: only the thin shells around it are compiled in each package that uses them.)
    fn slot(&self, state: TypeId) -> Option<&dyn Any> {
        self.at.get(&state).map(|at| &*self.slots[*at] as &dyn Any)
    }
    fn slot_mut(&mut self, state: TypeId) -> Option<&mut dyn Any> {
        self.at.get(&state).map(|at| &mut *self.slots[*at] as &mut dyn Any)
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
    pub fn tables(&self) -> Vec<&dyn Table> {
        self.engine.tables().into_iter().chain(self.slots.iter().flat_map(|slot| slot.its_tables())).collect()
    }
    pub fn tables_mut(&mut self) -> Vec<&mut dyn Table> {
        self.engine.tables_mut().into_iter().chain(self.slots.iter_mut().flat_map(|slot| slot.its_tables_mut())).collect()
    }
    pub fn next(&self, now: Now) -> Option<Moment> {
        Own::next(self, now).into_iter().chain(self.domains.parts.iter().filter_map(|part| (part.next)(self, now))).min()
    }
    pub fn keeps_awake(&self, now: Now) -> bool {
        self.slots.iter().any(|slot| slot.is_awake(now)) || self.engine.keeps_awake(now)
    }
    pub fn keeps_for(&self, client: ClientId) -> bool {
        self.slots.iter().any(|slot| slot.keeps_some(client))
    }
    pub fn check(&self) {
        self.domains.parts.iter().for_each(|part| (part.check)(self));
    }
    pub fn is_touched(&self) -> bool {
        self.tables().iter().any(|table| table.touched())
    }
    /// Whether a domain has changed something that is stored. What the engine writes down for itself, like a question or the
    /// last id, is nothing that anybody wanted.
    pub(crate) fn has_lasting_change(&self) -> bool {
        let own = self.engine.tables();
        let is_own = |name| own.iter().any(|table| table.kept() == Some(name));
        self.tables().iter().any(|table| table.touched() && table.kept().is_some_and(|name| !is_own(name)))
    }
    /// Whether all that was changed can be taken back.
    pub(crate) fn can_undo(&self) -> bool {
        self.tables().iter().all(|table| table.can_undo() || !table.touched())
    }
    pub fn undo(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.undo());
    }
    /// What the store lacks.
    pub fn owed(&self) -> Vec<Change> {
        let mut owed = vec![];
        self.tables().iter().for_each(|table| table.owed(&mut owed));
        owed
    }
    pub fn owes(&self) -> bool {
        !self.owed().is_empty()
    }
    /// What was changed stays, and the next commit stores it.
    pub(crate) fn owe(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.owe());
    }
    pub fn paid(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.paid());
    }
    pub fn settle(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.settle());
    }
}
