//! For the tests here: a core with terminals, the settings that they go by, and whoever wants the children (`launch`).

pub use deckhand_engine::engine::*;

pub mod testing {
    pub use deckhand_engine::engine::testing::*;

    use crate::{launch::Launches, settings::Settings, terminal::Terminals};

    static CAST: Cast = cast!(Settings, Terminals, Launches);
    deckhand_engine::desk!(CAST);
}
