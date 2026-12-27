//! For the tests here: a core with the policy, and with the settings: their view has it.

pub use deckhand_engine::engine::*;

pub mod testing {
    pub use deckhand_engine::engine::testing::*;
    use deckhand_settings::Settings;

    use crate::policy::Policy;
    pub use crate::policy::testing::{check_all, is_on, may};

    pub static CAST: Cast = Cast { is_on, at_the_end: check_all, ..cast!(Settings, Policy) };
    deckhand_engine::desk!(CAST);
}
