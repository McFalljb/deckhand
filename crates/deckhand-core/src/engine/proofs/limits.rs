//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::COMMENTS_MAX | W::COMMENT_TEXT_BYTES_MAX | W::COMMENT_LABEL_BYTES_MAX => crate::comments::proofs::only_the_oldest_resolved_note_makes_room,
        W::COMMENT_IMAGES_MAX | W::COMMENT_IMAGE_BYTES_MAX => crate::comments::proofs::pictures_are_bounded_but_the_words_stay,
        W::CHILDREN_MAX => crate::sessions::proofs::agents::children::sixteen_work_at_once_for_one_and_the_refusal_names_them,
        W::ITEMS_MAX | W::ITEMS_KEPT_MAX => crate::mail::proofs::items::twenty_wait_and_fifty_more_are_kept,
        W::ITEM_NAME_BYTES_MAX | W::ITEM_LINE_BYTES_MAX | W::ITEM_ABOUT_BYTES_MAX | W::ITEM_CONTEXT_BYTES_MAX => crate::mail::proofs::items::what_is_too_long_is_refused_and_not_cut,
        W::ANSWER_BYTES_MAX => crate::mail::proofs::items::it_says_which_answers_it_takes,
        W::PANELS_MAX | W::PANEL_ROWS_MAX => crate::mail::proofs::panels::sixteen_panels_have_two_hundred_rows,
    }
};
