//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::CHILDREN_MAX => crate::sessions::proofs::agents::children::sixteen_work_at_once_for_one_and_the_refusal_names_them,
        W::HELD_TEXTS_MAX | W::HELD_TEXT_BYTES_MAX => crate::harness::proofs::texts::so_many_texts_wait_and_none_is_too_long,
    }
};
