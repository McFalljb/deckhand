//! Each limit when it is full.

use super::*;

#[test]
fn one_client_too_many_is_told_so() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    // (they count from the start, whether they have said hello or not)
    let more: Vec<_> = (1..crate::limits::LINKS_MAX).map(|_| desk.connects(&a_browser().0)).collect();
    let kind = deckhand_protocol::hello::Client::Window(deckhand_protocol::hello::WindowHello { token: Secret::new(WINDOW) });
    let full = desk.opens(Peer::Program { line: vec![], ours: testing::signed("1.0.0") }, kind).err().map(|refusal| refusal.code());
    assert_eq!(full, Some(ErrorCode::TooManyLinks));
    desk.turn(Event::Closed { link: more[0], by_them: false });
    desk.window();
    desk.runs(&mut agent, "set a 1");
    assert_eq!(desk.answer(&mut agent), Done);
}

#[test]
fn a_client_and_a_caller_have_so_many_things_open_at_once() {
    use crate::limits::{ASKS_PER_CALLER_MAX, PENDING_PER_CLIENT_MAX};
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut agent, mut other) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let id = desk.runs(&mut agent, "wait");
    (1..PENDING_PER_CLIENT_MAX).for_each(|_| _ = desk.runs(&mut agent, "wait"));
    assert_eq!(desk.heard(&mut agent), vec![Pending; PENDING_PER_CLIENT_MAX]);
    desk.runs(&mut agent, "set a 1; wait");
    assert_eq!((desk.answer(&mut agent), row(&desk, "a")), (Refused(ErrorCode::QueueFull), None));
    desk.runs(&mut other, "wait");
    assert_eq!(desk.answer(&mut other), Pending, "it is each client's own");
    desk.asks(&mut agent, RequestCancel { request: id });
    desk.runs(&mut agent, "wait");
    assert_eq!(desk.heard(&mut agent), [Done, finished(Refused(ErrorCode::Cancelled)), Pending]);

    // A caller that comes with new clients doesn't get more questions to the user by that.
    desk.does(|cx| cx.model.probe.set("lost", "x"));
    let mut first = desk.agent(3, Level::Free);
    (0..ASKS_PER_CALLER_MAX).for_each(|n| _ = desk.runs(&mut first, &format!("set a {n}")));
    assert!(desk.heard(&mut first).iter().all(|it| matches!(it, Asks(..))));
    let mut second = desk.agent(3, Level::Free);
    desk.runs(&mut second, "set b 1");
    assert_eq!(desk.answer(&mut second), Refused(ErrorCode::QueueFull));
    (0..=ASKS_PER_CALLER_MAX).for_each(|n| _ = desk.runs(&mut window, &format!("set a {n}")));
    assert!(desk.heard(&mut window).iter().all(|it| matches!(it, Asks(..))), "the user may ask themselves");
}

#[test]
fn answers_are_kept_for_so_long_and_no_longer() {
    use crate::limits::{ANSWER_STORED_BYTES_MAX, ANSWERS_KEPT_MAX};
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let ids: Vec<_> = (0..=ANSWERS_KEPT_MAX).map(|_| desk.runs(&mut agent, "set a 1")).collect();
    let client = |desk: &Desk| desk.core.clients.0[&agent.run].again(Count::default()).1.count();
    assert_eq!(client(&desk), ANSWERS_KEPT_MAX);
    let mut away = agent.clone();
    desk.comes_back(&mut away);
    assert_eq!(away.welcome.again.map(|again| again.after), Some(1.into()), "the first one is gone, and it is told so");
    assert_eq!([ids[0], ids[1]].map(|id| outcome_of(&desk, &agent, id)), ["unknown", "done"]);

    // One that is too large for the store is said once, and later only that it was done.
    let asked = |id| Asked::new(&Model::default(), id, agent.welcome.caller.clone(), None, a_script("x"), UnitNo::default());
    let answer = |bytes: usize| Final::Ok(deckhand_protocol::message::WithReply { reply: deckhand_protocol::json::Typed::of(&"x".repeat(bytes)) });
    let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
    for (bytes, end) in [(ANSWER_STORED_BYTES_MAX - 2, false), (ANSWER_STORED_BYTES_MAX, true)] {
        let record = Record::over(&asked(id), &answer(bytes), true);
        assert_eq!((record.end == requests::End::Untold, matches!(record.again(), Final::Refused(it) if it.refusal.code() == ErrorCode::AlreadyDone)), (end, end));
    }
    // A code that pairs a browser isn't written down at all.
    let pairs = Asked::new(&Model::default(), id, agent.welcome.caller.clone(), None, deckhand_protocol::command::desk::WebPair {}.into(), UnitNo::default());
    assert_eq!(Record::over(&pairs, &answer(1), true).end, requests::End::Untold);
}
fn outcome_of(desk: &Desk, client: &Someone, id: RequestId) -> &'static str {
    match desk.core.model.engine.requests.get(&id).map(|record| (record.by == client.welcome.caller, &record.end)) {
        Some((true, requests::End::Over(Final::Ok(_)))) => "done",
        None if !desk.core.model.engine.never_ran(id) => "unknown",
        other => panic!("{other:?}"),
    }
}

#[test]
fn of_too_many_clients_the_store_forgets_the_old_ones_and_says_so() {
    let mut desk = Desk::new();
    let (mut agent, mut old) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let before = desk.runs(&mut old, "set a 1");
    let mine = desk.runs(&mut agent, "set a 1");
    desk.hears(&mut agent);
    desk.leaves(&old);
    desk.does(|cx| {
        for client in 0..crate::limits::CLIENTS_KEPT_MAX as u64 {
            cx.model.engine.let_go.insert(1 << 32 | client, LetGo { up_to: 1 });
        }
    });
    desk.later(crate::limits::CLIENT_WAIT);
    assert!(desk.core.model.engine.let_go.len() < 2);
    desk.runs(&mut agent, "set a 2");
    assert_eq!((desk.answer(&mut agent), outcome(&mut desk, &mut agent, mine)), (Done, "done"), "whoever is here goes on as before");
    desk.comes_back(&mut old);
    assert_eq!(outcome(&mut desk, &mut old, before), "unknown");
}

/// What is known of whoever can still come back stays, whether they are connected or not. Else they would be told that
/// nothing was done.
#[test]
fn a_new_epoch_forgets_nobody_who_can_come_back() {
    let mut desk = Desk::new();
    let (mut away, mut gone) = (desk.agent(1, Level::Free), desk.agent(2, Level::Free));
    let id = desk.runs(&mut away, "set a 1");
    desk.hears(&mut away);
    desk.has(&away);
    desk.runs(&mut away, "wait");
    desk.runs(&mut gone, "set a 1");
    desk.leaves(&gone);
    desk.later(Duration::from_secs(1));
    desk.leaves(&away);
    let mut silent = desk.agent(3, Level::Free);
    desk.does(|cx| (0..crate::limits::CLIENTS_KEPT_MAX as u64).for_each(|n| _ = cx.model.engine.let_go.insert(1 << 32 | n, LetGo { up_to: 1 })));
    let epoch = desk.core.model.engine.epoch();
    desk.later(crate::limits::CLIENT_WAIT - Duration::from_secs(1));
    assert_ne!(desk.core.model.engine.epoch(), epoch);
    desk.runs(&mut silent, "set b 1");
    assert_eq!(desk.answer(&mut silent), Done, "its hello said which client it is");
    desk.comes_back(&mut away);
    assert_eq!(outcome(&mut desk, &mut away, id), "unknown");
    // One that can't be read counts as everything.
    desk.does(|cx| _ = cx.model.engine.let_go.insert(77, LetGo { up_to: 1 }));
    desk.there.0.borrow_mut().store.insert(("let_go".into(), "77".into()), "{}".into());
    desk.restart(Ends::Killed);
    let epoch = desk.core.model.engine.epoch();
    assert!(!desk.core.model.engine.never_ran(RequestId { epoch, client: 77, seq: 9.into() }));
}

/// Whoever adds a limit names the test here that shows what happens when it is full. It doesn't build without.
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::{ledger::proofs as ledger, limits::Which as W, terminal::full as full_terminals};
    match of {
        W::ENDED_AGENTS_KEPT_MAX => crate::activity::proofs::those_that_ended_are_kept_for_a_while_and_go_with_whoever_started_them,
        W::NEWS_WAITING_MAX => crate::activity::proofs::told::of_more_news_than_that_the_oldest_go_and_that_is_said,
        W::TASK_RESULT_BYTES_MAX => crate::activity::proofs::told::what_a_piece_promises_is_there,
        W::HELD_TEXTS_MAX | W::HELD_TEXT_BYTES_MAX => crate::harness::proofs::texts::so_many_texts_wait_and_none_is_too_long,
        W::WATCHES_MAX => crate::activity::proofs::watched::an_agent_watches_so_many,
        W::FOR_USER_MAX => crate::activity::proofs::watched::nobody_waits_for_ever,
        W::RESULT_WAIT => crate::activity::proofs::a_result_on_its_way_is_waited_for_before_anybody_is_told_that_it_failed,
        W::LINKS_MAX => one_client_too_many_is_told_so,
        W::INBOX_MESSAGES_MAX | W::INBOX_BYTES_MAX => inbox::tests::a_full_queue_stops_its_own_link_only,
        W::APP_EARLY_BYTES_MAX => links::an_app_that_says_too_much_before_it_is_let_in_is_refused,
        W::OUTBOX_VIEW_BYTES_MAX => outbox::tests::the_whole_view_comes_where_the_first_change_was,
        W::OUTBOX_BYTES_MAX => outbox::tests::one_large_message_always_fits,
        W::OUTBOX_FRAMES_BYTES_MAX => outbox::tests::terminals_go_on_once_little_of_them_waits,
        W::VIEWER_CREDIT => full_terminals::only_so_many_bytes_are_on_their_way,
        W::VIEWER_BEHIND_MAX => full_terminals::a_picture_takes_the_place_of_too_much_that_waits,
        W::OUTPUT_KEPT_MAX => full_terminals::whoever_comes_back_in_time_goes_on_where_it_was,
        W::PICTURE_AGAIN | W::PICTURE_AGAIN_MAX => full_terminals::a_picture_that_cant_be_made_is_tried_again,
        W::OUTPUT_WAITS_MAX => full_terminals::of_what_a_slow_terminal_hasnt_read_the_oldest_goes_and_it_says_so,
        W::PICTURE_FOR_BROWSER_MAX | W::PICTURE_FOR_MACHINE_MAX | W::PICTURE_FOR_WINDOW_MAX => full_terminals::a_picture_has_its_limit,
        W::INPUT_WAITS_MAX => full_terminals::a_program_that_doesnt_read_gets_no_paste_with_a_hole_in_it,
        W::INPUT_AHEAD_MAX => full_terminals::the_holder_is_told_no_more_than_the_program_is_about_to_read,
        W::TYPISTS_MAX => full_terminals::of_too_many_typists_the_one_that_has_been_away_for_longest_is_forgotten,
        W::PENDING_PER_CLIENT_MAX | W::ASKS_PER_CALLER_MAX => a_client_and_a_caller_have_so_many_things_open_at_once,
        W::ANSWERS_KEPT_MAX | W::ANSWER_STORED_BYTES_MAX => answers_are_kept_for_so_long_and_no_longer,
        W::ANSWERS_KEPT_BYTES_MAX => crate::engine::links::tests::the_oldest_answers_go_when_all_are_too_large,
        W::EVENTS_KEPT_MAX => events::tests::whoever_missed_some_is_told_which,
        W::EVENTS_KEPT_BYTES_MAX => events::tests::many_large_ones_push_each_other_out,
        W::CLIENTS_KEPT_MAX => of_too_many_clients_the_store_forgets_the_old_ones_and_says_so,
        W::CLIENTS_AWAY_MAX => ends::of_too_many_that_are_away_the_first_goes,
        W::CHECKOUTS_MAX => crate::workspace::proofs::of_a_repository_only_so_many_checkouts_are_known,
        W::RECENT_FOLDERS_MAX => crate::workspace::proofs::the_first_recent_folder_goes_when_there_are_too_many,
        W::TREE_ROOTS_MAX => crate::workspace::proofs::of_too_many_trees_the_first_shows_its_own_folder_again,
        W::FOLDERS_OPEN_MAX => crate::workspace::proofs::trees::a_tree_is_kept_and_has_a_bound,
        W::CLOSE_RULES_MAX => crate::settings::proofs::only_so_many_harnesses_have_a_rule_of_their_own,
        W::CONTROL_TOKENS_MAX => crate::settings::proofs::control::only_so_many_control_tokens_are_good_at_once,
        W::NOTICES_MAX | W::NOTICE_POSTS_EVERY => crate::activity::the_bell_holds_so_many_and_takes_one_post_in_so_long,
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
        W::UNITS_PER_TURN_MAX => waits::what_never_ends_lets_the_others_go_on,
        W::HELLO_WAIT => links::before_its_hello_a_link_is_nobody,
        W::CALL_WAIT | W::PAGE_WAIT | W::PERSON_WAIT | W::ASKED_WAIT_MAX => waits::a_call_has_as_long_as_what_it_does_takes,
        W::QUEUE_WAIT => waits::whoever_gets_no_place_is_told_so,
        W::CANCEL_WAIT => waits::a_job_is_cancelled_and_its_place_is_its_own_until_it_ends,
        W::CLIENT_WAIT => ends::nothing_is_kept_of_a_client_that_doesnt_come_back,
        W::REST => rests::a_core_that_nobody_needs_ends_after_ten_minutes_without_a_break,
        W::WRITE_AGAIN => waits::work_that_nobody_asked_for_is_done_once_and_a_failing_disk_doesnt_make_it_spin,
    }
};
