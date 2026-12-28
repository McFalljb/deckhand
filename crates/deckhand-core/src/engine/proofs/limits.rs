//! How much there can be of what the domains here keep.

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    use crate::mail::proofs::messages;
    match of {
        W::COMMENTS_MAX | W::COMMENT_TEXT_BYTES_MAX | W::COMMENT_LABEL_BYTES_MAX => crate::comments::proofs::only_the_oldest_resolved_note_makes_room,
        W::COMMENT_IMAGES_MAX | W::COMMENT_IMAGE_BYTES_MAX => crate::comments::proofs::pictures_are_bounded_but_the_words_stay,
        W::PLUGIN_FILES_MAX | W::PLUGIN_BYTES_MAX | W::PLUGIN_DEPTH_MAX | W::PLUGIN_MANIFEST_MAX | W::PLUGIN_WORKER_MAX => crate::plugins::proofs::package_bounds,
        W::PLUGIN_ACTIONS_MAX | W::PLUGIN_EVENTS_MAX | W::PLUGIN_PANES_MAX | W::PLUGIN_THEMES_MAX | W::PLUGIN_LAYOUTS_MAX | W::PLUGIN_PANEL_OVERRIDES_MAX | W::PLUGIN_LINKS_MAX => {
            crate::plugins::proofs::manifest_bounds
        }
        W::PLUGIN_BARS_MAX | W::PLUGIN_BAR_BYTES_MAX | W::PLUGIN_STYLES_MAX | W::PLUGIN_ORDER_MAX => crate::plugins::proofs::surface_bounds,
        W::PLUGIN_CHOICES_MAX | W::PLUGIN_GESTURE_MS | W::PLUGIN_PROMPT_MS_MAX => crate::plugins::proofs::prompt_bounds,
        W::PLUGIN_KEYS_MAX | W::PLUGIN_VALUE_MAX | W::PLUGIN_STORE_MAX => crate::plugins::proofs::store_bounds,
        W::PLUGIN_WORKER_MEMORY | W::PLUGIN_WORKER_STEPS | W::PLUGIN_WORKER_MS => crate::plugins::proofs::worker_budget,
        W::PLUGIN_LOG_MAX => crate::plugins::proofs::metric_tail,
        W::PLUGIN_STRIKES => crate::plugins::proofs::strikes,
        W::PLUGIN_EXECS_MAX | W::PLUGIN_QUEUE_MAX | W::PLUGIN_RESULTS_MAX | W::PLUGIN_RESULT_MS => crate::plugins::proofs::exec_bounds,
        W::PLUGIN_EXEC_MS_MAX | W::PLUGIN_STREAM_MAX | W::PLUGIN_ENV_NAME_MAX | W::PLUGIN_ENV_MAX => crate::plugins::proofs::exec_streams,
        W::AGENT_PLUGINS_MAX => crate::plugins::proofs::oldest_first,
        W::MAIL_BYTES_MAX => messages::a_body_is_private_and_cannot_end_its_fence,
        W::MAIL_UNREAD_MAX | W::MAIL_QUESTIONS_MAX | W::MAIL_KEPT_MAX => messages::room_is_not_made_by_forgetting_a_question,
        W::MAIL_LIFE => messages::a_question_has_one_end,
        W::MAIL_RATE => messages::a_burst_then_one_more,
        W::PEER_TABS_MAX => crate::sessions::proofs::agents::children::peer_tabs_are_limited_per_owner_not_over_a_lifetime,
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
