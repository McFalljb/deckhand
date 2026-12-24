//! What an agent is doing, as everybody is told it (`docs/plans/rust-core-rewrite.md` §3.14 A). These are
//! the answers. How they follow from an agent's tasks and facts belongs beside them, and nobody else works
//! one out.

use crate::{
    caller::Caller,
    error::ErrorCode,
    id::{AskId, HasIds, SeeId, TaskId},
    macros::{one_of, union, wire},
    text::{HarnessId, Line, Wall},
};

/// At least one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<T>", into = "Vec<T>", bound(serialize = "T: Clone + serde::Serialize"))]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    pub fn new(items: Vec<T>) -> Option<Self> {
        (!items.is_empty()).then_some(Self(items))
    }
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
}
impl<T> TryFrom<Vec<T>> for NonEmpty<T> {
    type Error = &'static str;
    fn try_from(items: Vec<T>) -> Result<Self, Self::Error> {
        Self::new(items).ok_or("at least one is needed")
    }
}
impl<T> From<NonEmpty<T>> for Vec<T> {
    fn from(items: NonEmpty<T>) -> Self {
        items.0
    }
}
impl<T: HasIds> HasIds for NonEmpty<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.0.each_id(see);
    }
}
#[cfg(feature = "export")]
impl<T: ts_rs::TS + 'static> ts_rs::TS for NonEmpty<T> {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(cfg: &ts_rs::Config) -> String {
        let one = T::name(cfg);
        format!("[{one}, ...Array<{one}>]")
    }
    fn inline(cfg: &ts_rs::Config) -> String {
        Self::name(cfg)
    }
    fn visit_dependencies(visitor: &mut impl ts_rs::TypeVisitor) {
        Self::visit_generics(visitor);
    }
    fn visit_generics(visitor: &mut impl ts_rs::TypeVisitor) {
        visitor.visit::<T>();
        T::visit_generics(visitor);
    }
}
#[cfg(feature = "export")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for NonEmpty<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("NonEmpty_{}", T::schema_name()).into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "array", "items": generator.subschema_for::<T>(), "minItems": 1 })
    }
}
#[cfg(test)]
impl<T: crate::sample::Sample> crate::sample::Sample for NonEmpty<T> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(vec![T::sample(from)])
    }
}

wire! {
    /// Its tab is there again after a restart, and it starts when it is shown.
    pub struct NotStarted {}
    pub struct Working {}
    /// Its turn is over, and work it will be woken by still runs.
    pub struct WaitingOnBackground { what: NonEmpty<TaskId> }
    pub struct NeedsUser { ask: AskId }
    pub struct Parked { why: Quota ; until: Wall }
    pub struct Idle {}
    /// Who reports for it is gone or silent, so nothing is claimed.
    pub struct Unknown { since: Wall }
    pub struct Exited { outcome: Outcome }

    pub struct Quota { harness: HarnessId ; account: Line }
    pub struct Succeeded { warnings: Vec<Line> }
    pub struct Failed { code: ErrorCode ; message: Line }
    pub struct Stopped { by: Caller }
    pub struct Lost {}
}

union! {
    "state"
    /// When several fit an agent, the first of `NotStarted`, `Exited`, `Unknown`, `NeedsUser`, `Parked`, `Working`,
    /// `WaitingOnBackground`, `Idle` is the one told.
    pub enum ActivityState {
        NotStarted(NotStarted) = "not_started",
        Working(Working) = "working",
        WaitingOnBackground(WaitingOnBackground) = "waiting_on_background",
        NeedsUser(NeedsUser) = "needs_user",
        Parked(Parked) = "parked",
        Idle(Idle) = "idle",
        Unknown(Unknown) = "unknown",
        Exited(Exited) = "exited",
    }
    "result"
    /// How work ended. Done with warnings is done.
    pub enum Outcome {
        Done(Succeeded) = "done",
        Failed(Failed) = "failed",
        Stopped(Stopped) = "stopped",
        /// Nobody knows: whoever held it went away with it.
        Lost(Lost) = "lost",
    }
}

one_of! {
    /// How a program ended, by what the system says of it: whether that was good or bad is for an `Outcome`.
    pub enum Exit {
        Code(i32) = "code",
        /// It was killed by this signal, and has no code.
        Signal(i32) = "signal",
    }
}
