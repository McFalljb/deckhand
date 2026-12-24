//! What Deckhand knows: one value, private fields, and a generation for each section.

pub mod rows;

use crate::engine::{Cx, Now};
use deckhand_holder_wire::Moment;
use rows::{State, Table};

/// What the engine asks of a domain. All of it may be left out.
#[allow(unused_variables, reason = "the names say what each is given")]
pub trait Domain: State {
    /// The core has read its store, and nobody is connected yet.
    fn start(cx: &mut Cx<'_>) {}
    /// Something happened in a domain that this one uses. In the same turn, after the handler.
    fn hear(cx: &mut Cx<'_>, news: &News) {}
    /// When it wants to be woken, worked out from what it knows. `due` is called then.
    fn next(&self, now: Now) -> Option<Moment> {
        None
    }
    fn due(cx: &mut Cx<'_>) {}
    /// Its invariants. After every turn of every test.
    fn check(model: &Model) {}
}

macro_rules! domains {
    ($( $(#[$m:meta])* $name:ident: $state:ident [$($uses:ident)*]; )*) => {
        /// Every domain's state. Its fields are the domain's own: others use what its `mod.rs` offers.
        #[derive(Default)]
        pub struct Model { pub(crate) engine: crate::engine::Own, $( $(#[$m])* pub(crate) $name: crate::$name::$state ),* }

        /// What a domain tells those that use it.
        pub enum News { $( $state(crate::$name::News) ),* }
        $( impl From<crate::$name::News> for News {
            fn from(news: crate::$name::News) -> Self { Self::$state(news) }
        } )*

        impl Model {
            pub(crate) fn tables(&self) -> Vec<&dyn Table> {
                [self.engine.tables(), $( self.$name.tables() ),*].into_iter().flatten().collect()
            }
            pub(crate) fn tables_mut(&mut self) -> Vec<&mut dyn Table> {
                [self.engine.tables_mut(), $( self.$name.tables_mut() ),*].into_iter().flatten().collect()
            }
            pub(crate) fn next(&self, now: Now) -> Option<Moment> {
                [$( self.$name.next(now) ),*].into_iter().flatten().min()
            }
            pub fn check(&self) {
                $( <crate::$name::$state as Domain>::check(self); )*
            }
        }
        pub(crate) fn start(cx: &mut Cx<'_>) {
            $( <crate::$name::$state as Domain>::start(cx); )*
        }
        pub(crate) fn due(cx: &mut Cx<'_>) {
            $( if cx.model.$name.next(cx.now()).is_some_and(|at| at <= cx.now().mono) { <crate::$name::$state as Domain>::due(cx) } )*
        }
        pub(crate) fn hear(cx: &mut Cx<'_>, news: &News) {
            $( if false $( || matches!(news, News::$uses(_)) )* { <crate::$name::$state as Domain>::hear(cx, news) } )*
        }
    };
}

domains! {
    // Each may call those on its line, and hears their news. They stand above it, so there are no circles.
    docs: Docs [];
    terminal: Terminals [];
    activity: Activity [];
    sessions: Sessions [Docs Terminals Activity];
}
