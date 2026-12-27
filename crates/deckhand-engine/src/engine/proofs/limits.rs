//! Each limit when it is full.

use super::*;
use crate::engine::io::Outside;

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
    desk.does(|cx| cx.model[Probe].set("lost", "x"));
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
    let asked = |id| Asked::new(&Model::new(CAST.domains), id, agent.welcome.caller.clone(), None, a_script("x"), UnitNo::default());
    let answer = |bytes: usize| Final::Ok(deckhand_protocol::message::WithReply { reply: deckhand_protocol::json::Typed::of(&"x".repeat(bytes)) });
    let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
    for (bytes, end) in [(ANSWER_STORED_BYTES_MAX - 2, false), (ANSWER_STORED_BYTES_MAX, true)] {
        let record = Record::over(&asked(id), &answer(bytes), true);
        assert_eq!((record.end == requests::End::Untold, matches!(record.again(), Final::Refused(it) if it.refusal.code() == ErrorCode::AlreadyDone)), (end, end));
    }
    // A code that pairs a browser isn't written down at all, nor what a page says, logs or loads.
    for secret in [CommandName::WebPair, CommandName::BrowserRead, CommandName::BrowserConsole, CommandName::BrowserNetwork] {
        let command = testing::commands::one_of_each().remove(&secret).unwrap();
        let asked = Asked::new(&Model::new(CAST.domains), id, agent.welcome.caller.clone(), None, command, UnitNo::default());
        assert_eq!(Record::over(&asked, &answer(1), true).end, requests::End::Untold, "{secret}");
    }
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

/// And the next unit reads as many again.
#[test]
fn a_unit_reads_so_much_of_the_store_and_no_more() {
    use crate::limits::FAR_READS_MAX;
    let mut desk = Desk::new();
    let reads = |cx: &mut Cx<'_>, most: usize| (0..most).try_for_each(|n| Probe::read_far(cx, &n.to_string()).map(drop));
    for (most, is_too_much) in [(FAR_READS_MAX, false), (FAR_READS_MAX + 1, true), (FAR_READS_MAX, false)] {
        assert_eq!(desk.tries(|cx| reads(cx, most)).err().map(|why| why.code()), is_too_much.then_some(ErrorCode::TooLarge));
    }
}

#[test]
fn a_list_of_accounts_that_is_too_long_or_in_use_stays_as_it_is() {
    let (disk, file) = (testing::disk::Disk::default(), Place::new("/w/accounts.json").unwrap());
    let changes = |disk: &testing::disk::Disk| {
        let mut was_asked = false;
        let mut change = |_: &mut serde_json::Map<String, serde_json::Value>| {
            was_asked = true;
            false
        };
        let came = testing::a_worker(disk.files()).accounts(&file, &mut change).map_err(|why| why.code());
        (came, was_asked)
    };
    let long = |bytes: usize| format!("{{{}}}", " ".repeat(bytes - 2));
    disk.put(file.path(), long(crate::limits::ACCOUNTS_BYTES_MAX));
    assert_eq!(changes(&disk), (Ok(()), true));
    disk.put(file.path(), long(crate::limits::ACCOUNTS_BYTES_MAX + 1));
    assert!(matches!(changes(&disk), (Err(_), false)));
    disk.put(file.path(), "[]");
    assert_eq!(changes(&disk), (Err(ErrorCode::NotReadable), false));
    disk.put(file.path(), "{}");
    disk.put("/w/accounts.json.lock", r#"{"pid":1}"#);
    assert_eq!(changes(&disk), (Err(ErrorCode::Busy), false));
}

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> Option<fn()> = |of| {
    use crate::limits::Which as W;
    Some(match of {
        W::LINKS_MAX => one_client_too_many_is_told_so,
        W::INBOX_MESSAGES_MAX | W::INBOX_BYTES_MAX => inbox::tests::a_full_queue_stops_its_own_link_only,
        W::APP_EARLY_BYTES_MAX => links::an_app_that_says_too_much_before_it_is_let_in_is_refused,
        W::OUTBOX_VIEW_BYTES_MAX => outbox::tests::the_whole_view_comes_where_the_first_change_was,
        W::OUTBOX_BYTES_MAX => outbox::tests::one_large_message_always_fits,
        W::OUTBOX_FRAMES_BYTES_MAX => outbox::tests::terminals_go_on_once_little_of_them_waits,
        W::PENDING_PER_CLIENT_MAX | W::ASKS_PER_CALLER_MAX => a_client_and_a_caller_have_so_many_things_open_at_once,
        W::ANSWERS_KEPT_MAX | W::ANSWER_STORED_BYTES_MAX => answers_are_kept_for_so_long_and_no_longer,
        W::ANSWERS_KEPT_BYTES_MAX => super::super::links::tests::the_oldest_answers_go_when_all_are_too_large,
        W::EVENTS_KEPT_MAX => events::tests::whoever_missed_some_is_told_which,
        W::EVENTS_KEPT_BYTES_MAX => events::tests::many_large_ones_push_each_other_out,
        W::CLIENTS_KEPT_MAX => of_too_many_clients_the_store_forgets_the_old_ones_and_says_so,
        W::CLIENTS_AWAY_MAX => ends::of_too_many_that_are_away_the_first_goes,
        W::ACCOUNTS_BYTES_MAX => a_list_of_accounts_that_is_too_long_or_in_use_stays_as_it_is,
        W::UNITS_PER_TURN_MAX => waits::what_never_ends_lets_the_others_go_on,
        W::FAR_READS_MAX => a_unit_reads_so_much_of_the_store_and_no_more,
        W::HELLO_WAIT => links::before_its_hello_a_link_is_nobody,
        W::CALL_WAIT | W::PAGE_WAIT | W::PERSON_WAIT | W::ASKED_WAIT_MAX => waits::a_call_has_as_long_as_what_it_does_takes,
        W::QUEUE_WAIT => waits::whoever_gets_no_place_is_told_so,
        W::CANCEL_WAIT => waits::a_job_is_cancelled_and_its_place_is_its_own_until_it_ends,
        W::CLIENT_WAIT => ends::nothing_is_kept_of_a_client_that_doesnt_come_back,
        W::WRITE_AGAIN => waits::work_that_nobody_asked_for_is_done_once_and_a_failing_disk_doesnt_make_it_spin,
        W::REST => return None, // (what a core is needed for is the domains' to say: deckhand-core's `proofs/rests.rs`)
    })
};
