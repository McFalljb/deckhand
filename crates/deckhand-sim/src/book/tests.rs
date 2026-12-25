//! Each excuse stands on one entry of the record. With it the word is right, and without it, or after the end was said once
//! more, the same word breaks a rule.

use deckhand_core::{engine::testing::What as Leaves, probe::a_script};
use deckhand_protocol::id::StoreEpoch;
use serde_json::json;

use super::*;

fn asked(does: Vec<Does>, record: &[Was]) -> Asked {
    let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
    let mut asked = Asked::new(id, 0, a_script("as `does` says"), does, None);
    record.iter().for_each(|was| asked.notes(was.clone()));
    asked
}
fn refused(code: ErrorCode) -> End {
    End::Refused(Refusal::new(code, "Because."))
}

#[test]
fn every_excuse_has_its_entry() {
    use Was::*;
    let row = || vec![Does::row("probe", &"k", json!("1"))];
    let act = || vec![Does::acts(Leaves::Job("a".into())), Does::row("probe", &"k", json!("1"))];
    let done = || End(super::End::Done(Some(json!({}))));
    let sent = || Sent { anew: true };
    let killed = || CoreEnded { older: false, lacks: false };
    let older = || CoreEnded { older: true, lacks: true };
    let unknown = || Says::NobodyKnows;
    let interrupted = || Says::End(refused(ErrorCode::Interrupted));
    let anew = || Says::NeverRan;
    // What it was, what it does, its record, what is said, and the entry that makes that right.
    let cases = [
        ("its client has the answer", row(), vec![sent(), Written, Came(0, true), done(), Has], unknown(), Has),
        ("nobody came for an hour", row(), vec![sent(), Written, Came(0, true), done(), LetGo], unknown(), LetGo),
        ("nor could that be stored", act(), vec![sent(), Asks, LetGo, NotLetGo], unknown(), LetGo),
        ("the store is an older one", row(), vec![sent(), Written, Came(0, true), done(), older()], unknown(), older()),
        ("a full disk didn't take its end", act(), vec![sent(), Written, Left(0), NotWritten, End(refused(ErrorCode::NotNow)), killed()], unknown(), NotWritten),
        ("the core ended while it acted", act(), vec![sent(), Written, Left(0), killed()], unknown(), killed()),
        ("the core ended before it could act", act(), vec![sent(), Written, killed()], unknown(), killed()),
        ("a later one was let go of", row(), vec![sent(), End(refused(ErrorCode::DiskFull)), Passed], unknown(), Passed),
        ("nobody knew, and the store never heard why", row(), vec![sent(), Passed, Unknown, NotLetGo, killed()], anew(), NotLetGo),
        ("it was sent again, and nothing came of that", act(), vec![sent(), Written, killed(), sent()], interrupted(), killed()),
        ("they heard that, and sent it once more", act(), vec![sent(), Written, End(refused(ErrorCode::NotNow)), Has, sent(), End(refused(ErrorCode::Interrupted)), sent()], interrupted(), Has),
        (
            "it got the same refusal twice, and that was never stored",
            act(),
            vec![sent(), Written, NotWritten, End(refused(ErrorCode::DiskFull)), sent(), End(refused(ErrorCode::DiskFull)), killed()],
            unknown(),
            NotWritten,
        ),
    ];
    for (name, does, record, says, reason) in cases {
        let store = Store::default();
        assert_eq!(asked(does.clone(), &record).may(&says, &store), Ok(()), "{name}");
        let without: Vec<_> = record.iter().filter(|was| **was != reason).cloned().collect();
        assert!(asked(does.clone(), &without).may(&says, &store).is_err(), "{name}, and without its reason");
        // An end that was said after that is known again.
        let known: Vec<_> = record.iter().filter(|was| !matches!(was, End(_))).cloned().chain([Written, done()]).collect();
        if !matches!(reason, Passed | NotLetGo) {
            assert!(asked(does, &known).may(&unknown(), &store).is_err(), "{name}, and its end was said since");
        }
    }
}
/// What a full disk didn't take, a later commit has: then the store knows, whoever ends the core. It also knows what was stored
/// whole with its end, and that of which nothing had left.
#[test]
fn what_is_known_is_no_excuse() {
    use Was::*;
    let (sent, killed) = (Sent { anew: true }, CoreEnded { older: false, lacks: false });
    let (act, row) = (|| vec![Does::acts(Leaves::Job("a".into()))], || vec![Does::row("probe", &"k", json!("1"))]);
    let paid = |by: Was| vec![sent.clone(), Written, Left(0), NotWritten, End(refused(ErrorCode::NotNow)), by, killed.clone()];
    let whole = vec![sent.clone(), Written, Came(0, true), killed.clone()];
    let acted = vec![sent.clone(), Written, Left(0), Came(0, true), Written, killed.clone()];
    let never_stored = vec![sent.clone(), Asks, LetGo, NotLetGo, killed.clone()];
    for (does, record) in [(act(), paid(Written)), (act(), paid(NotOwed)), (act(), acted), (row(), never_stored), (row(), whole.clone()), (row(), vec![sent.clone(), killed.clone()])] {
        assert!(asked(does, &record).may(&Says::NobodyKnows, &Store::default()).is_err(), "{record:?}");
    }
    // An act that came is no end yet. If something stood against the rest, that is what the store has.
    let mut on_a_full_disk = asked(act(), &[sent.clone(), Written, Left(0), Came(0, true), NotWritten, Written]);
    on_a_full_disk.reaches(ErrorCode::DiskFull);
    assert_eq!(on_a_full_disk.may(&Says::End(refused(ErrorCode::Interrupted)), &Store::default()), Ok(()));
    // Unless somebody can say no after that row: then it wasn't the end.
    let mut asked = asked(row(), &whole);
    asked.says.push(ErrorCode::NotNow);
    assert_eq!(asked.may(&Says::NobodyKnows, &Store::default()), Ok(()));
}
#[test]
fn an_older_store_can_know_what_nobody_knew() {
    use Was::*;
    let (sent, lacks) = (Sent { anew: true }, CoreEnded { older: true, lacks: true });
    let (interrupted, declined) = (End(refused(ErrorCode::Interrupted)), End(refused(ErrorCode::Declined)));
    let let_go = [sent.clone(), Written, Came(0, true), LetGo, Written, Unknown, Sent { anew: false }, interrupted.clone()];
    let store = Store::from([(("probe".into(), "\"k\"".into()), "\"1\"".into())]);
    let done = || Says::End(super::End::Done(Some(json!({}))));
    let row = || vec![Does::row("probe", &"k", json!("1"))];
    assert!(asked(row(), &let_go).may(&done(), &store).is_err(), "it was said that nobody knows");
    assert_eq!(asked(row(), &[&let_go[..], std::slice::from_ref(&lacks)].concat()).may(&done(), &store), Ok(()));
    let said_no = [sent.clone(), Written, declined, Has, Written, sent, interrupted];
    let no = || Says::End(refused(ErrorCode::Declined));
    assert!(asked(row(), &said_no).may(&no(), &Store::default()).is_err());
    assert_eq!(asked(row(), &[&said_no[..], &[lacks]].concat()).may(&no(), &Store::default()), Ok(()));
    // Nor did this store ever hear that it was let go of. (The same core still says that nobody knows.)
    let [sent, written, declined, has, _, sent_again, interrupted] = said_no;
    let not_stored = [sent, written, declined, has, NotLetGo, sent_again, interrupted, CoreEnded { older: false, lacks: false }];
    assert_eq!(asked(row(), &not_stored).may(&no(), &Store::default()), Ok(()));
    assert!(asked(row(), &not_stored[..7]).may(&no(), &Store::default()).is_err());
}
/// They heard that nobody knows. The next core has a reason of its own to say so: the one that ended while it acted.
#[test]
fn whoever_heard_that_nobody_knows_can_hear_it_in_other_words() {
    use Was::*;
    let (sent, again, killed) = (Sent { anew: true }, Sent { anew: false }, CoreEnded { older: false, lacks: false });
    let heard = End(refused(ErrorCode::Interrupted));
    let does = || vec![Does::acts(Leaves::Job("a".into()))];
    let record = [sent, Written, Left(0), killed.clone(), Written, LetGo, NotLetGo, Unknown, again.clone(), heard, killed, again];
    let said = Says::End(super::End::Refused(Refusal::new(ErrorCode::Interrupted, "In other words.")));
    assert_eq!(asked(does(), &record).may(&said, &Store::default()), Ok(()));
}
#[test]
fn what_was_all_done_before_the_cancel_is_done() {
    use Was::*;
    let (sent, no) = (Sent { anew: true }, Unwanted { by_rights: true });
    let act = || vec![Does::acts(Leaves::Job("a".into()))];
    let done = Says::End(super::End::Done(Some(json!({}))));
    assert_eq!(asked(act(), &[sent.clone(), Written, Left(0), Came(0, true), no.clone()]).may(&done, &Store::default()), Ok(()));
    assert!(asked(act(), &[sent, Written, Left(0), no, Came(0, true)]).may(&done, &Store::default()).is_err());
}
/// It asks again, and that question stays open, also when it would lose again what the first yes was for.
#[test]
fn a_yes_that_is_out_of_date_leaves_a_question_open() {
    let would_lose = |what: &str| Store::from([(("probe".into(), "\"lost\"".into()), json!(what).to_string())]);
    let act = Does::acts(Leaves::Job("a".into())).loses("probe", &"lost");
    let mut asked = asked(vec![act], &[Was::Sent { anew: true }, Was::Asks]);
    asked.is_agreed("npm would be lost".into(), &would_lose("vim"));
    assert!(asked.may_ask());
    asked.is_agreed("vim would be lost".into(), &would_lose("npm"));
    assert!(asked.may_ask(), "only the last yes counts");
    asked.is_agreed("npm would be lost".into(), &would_lose("npm"));
    assert!(!asked.may_ask());
    assert!(asked.begins(0, &would_lose("npm")).is_ok() && asked.begins(0, &would_lose("vim")).is_err());
}
/// The disk was full, so only the core that ended knew of the cancel. That a later one lets go of it says nothing of that.
#[test]
fn a_cancel_that_was_never_stored_wasnt_stored_by_a_later_core() {
    use Was::*;
    let (sent, killed) = (Sent { anew: true }, CoreEnded { older: false, lacks: false });
    let done = End(super::End::Done(Some(json!({}))));
    let interrupted = Says::End(refused(ErrorCode::Interrupted));
    let cancel = |record: &[Was]| {
        let mut asked = asked(Does::nothing("it only cancels"), record);
        asked.about = Some(About::Unwants(0, ErrorCode::Cancelled));
        asked.may(&interrupted, &Store::default())
    };
    let end = [Passed, Written, CoreEnded { older: true, lacks: false }, Sent { anew: false }];
    assert_eq!(cancel(&[&[sent.clone(), NotWritten, done.clone(), killed.clone()][..], &end].concat()), Ok(()));
    assert!(cancel(&[&[sent, Written, done, killed][..], &end].concat()).is_err(), "it was stored, and nothing says why it is gone");
}
