//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::{ledger::proofs as ledger, limits::Which as W};
    match of {
        W::HELD_TEXTS_MAX | W::HELD_TEXT_BYTES_MAX => crate::harness::proofs::texts::so_many_texts_wait_and_none_is_too_long,
        W::DOCS_LEFT_BYTES_MAX => crate::docs::proofs::of_the_documents_left_the_first_goes,
        W::COPY_BYTES_MAX | W::COPIES_BYTES_MAX => crate::docs::proofs::disk::what_isnt_kept_says_why_and_holds_the_core_up,
        W::COPY_WAIT => crate::docs::proofs::disk::what_becomes_of_a_copy_says_its_file,
        W::CHANGES_KEPT_MAX | W::LAST_CHANGES_MAX => ledger::of_too_many_changes_the_oldest_goes_with_what_was_kept,
        W::PARTS_MAX | W::KEPT_TEXT_BYTES_MAX | W::HASHED_FILE_BYTES_MAX | W::FOLDER_BYTES_MAX | W::FOLDER_ENTRIES_MAX | W::FOLDER_DEPTH_MAX => ledger::what_is_too_large_to_be_kept_isnt_changed,
        W::NOTES_MAX | W::NOTES_OF_ONE_MAX => crate::memory::proofs::notes::there_are_so_many_notes_at_most,
        W::PINNED_CHARS_MAX => crate::memory::proofs::notes::all_pinned_notes_of_an_agent_fit_at_its_start,
        W::NOTES_A_DAY_STRICT | W::NOTES_A_DAY_BALANCED => crate::memory::proofs::notes::agents_change_notes_so_many_times_a_day,
        W::CHANGE_WAIT => ledger::whoever_waits_too_long_doesnt_have_it,
        W::BACK_AGAIN => ledger::what_cant_go_back_is_tried_again,
    }
};
