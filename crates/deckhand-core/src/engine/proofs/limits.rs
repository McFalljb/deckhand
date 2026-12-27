//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::CHILDREN_MAX => crate::sessions::proofs::agents::children::sixteen_work_at_once_for_one_and_the_refusal_names_them,
        W::HELD_TEXTS_MAX | W::HELD_TEXT_BYTES_MAX => crate::harness::proofs::texts::so_many_texts_wait_and_none_is_too_long,
        W::NOTES_MAX | W::NOTES_OF_ONE_MAX => crate::memory::proofs::notes::there_are_so_many_notes_at_most,
        W::PINNED_CHARS_MAX => crate::memory::proofs::notes::all_pinned_notes_of_an_agent_fit_at_its_start,
        W::NOTES_A_DAY_STRICT | W::NOTES_A_DAY_BALANCED => crate::memory::proofs::notes::agents_change_notes_so_many_times_a_day,
    }
};
