//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    use crate::mail::proofs::messages;
    match of {
        W::MAIL_BYTES_MAX => messages::a_body_is_private_and_cannot_end_its_fence,
        W::MAIL_UNREAD_MAX | W::MAIL_QUESTIONS_MAX | W::MAIL_KEPT_MAX => messages::room_is_not_made_by_forgetting_a_question,
        W::MAIL_LIFE => messages::a_question_has_one_end,
        W::MAIL_RATE => messages::a_burst_then_one_more,

        W::CHILDREN_MAX => crate::sessions::proofs::agents::children::sixteen_work_at_once_for_one_and_the_refusal_names_them,
        W::ITEMS_MAX | W::ITEMS_KEPT_MAX => crate::mail::proofs::items::twenty_wait_and_fifty_more_are_kept,
        W::ITEM_NAME_BYTES_MAX | W::ITEM_LINE_BYTES_MAX | W::ITEM_ABOUT_BYTES_MAX | W::ITEM_CONTEXT_BYTES_MAX => crate::mail::proofs::items::what_is_too_long_is_refused_and_not_cut,
        W::ANSWER_BYTES_MAX => crate::mail::proofs::items::it_says_which_answers_it_takes,
        W::PANELS_MAX | W::PANEL_ROWS_MAX => crate::mail::proofs::panels::sixteen_panels_have_two_hundred_rows,
    }
};
