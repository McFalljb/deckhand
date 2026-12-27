//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::CHILDREN_MAX => crate::sessions::proofs::agents::children::sixteen_work_at_once_for_one_and_the_refusal_names_them,
        W::ITEMS_MAX | W::ITEMS_KEPT_MAX => crate::mail::proofs::items::twenty_wait_and_fifty_more_are_kept,
        W::ITEM_NAME_BYTES_MAX | W::ITEM_LINE_BYTES_MAX | W::ITEM_ABOUT_BYTES_MAX | W::ITEM_CONTEXT_BYTES_MAX => crate::mail::proofs::items::what_is_too_long_is_refused_and_not_cut,
        W::ANSWER_BYTES_MAX => crate::mail::proofs::items::it_says_which_answers_it_takes,
        W::PANELS_MAX | W::PANEL_ROWS_MAX => crate::mail::proofs::panels::sixteen_panels_have_two_hundred_rows,
        W::ACP_LINE_BYTES_MAX => crate::acp::proofs::framing::line_limit_holds_including_final_newline_chunk,
        W::ACP_STDERR_LINE_BYTES_MAX => crate::acp::proofs::framing::stderr_buffer_bounded_and_detects_sign_in_line,
        W::ACP_PENDING_REQUESTS_MAX => crate::acp::proofs::permissions::bidirectional_requests_out_of_order_and_pending_limit,
        W::ACP_OUTBOX_BYTES_MAX => crate::acp::proofs::framing::non_reading_child_never_blocks_sibling_and_outbox_is_bounded,
        W::ACP_TOOL_CALLS_MAX | W::ACP_TOOL_PATHS_MAX => crate::acp::proofs::permissions::accumulated_evidence_adds_paths_and_enforces_tool_limits,
        W::ACP_EARLY_COMMANDS_MAX => crate::acp::proofs::framing::named_exceptions_table_early_commands_sign_in_and_dual_initialize,
        W::ACP_CHAT_ITEMS_MAX => crate::acp::proofs::recovery::chat_view_shows_empty_entry_per_agent_selector_redacts_and_enforces_cap,
        W::ACP_CANCEL_GRACE => crate::acp::proofs::recovery::cancel_waits_for_server_or_kills_after_cancel_grace,
    }
};
