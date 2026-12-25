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
        ("the store is an older one", row(), vec![sent(), Written, Came(0, true), done(), older()], unknown(), older()),
        ("a full disk didn't take its end", act(), vec![sent(), Written, Left(0), NotWritten, End(refused(ErrorCode::NotNow)), killed()], unknown(), NotWritten),
        ("the core ended while it acted", act(), vec![sent(), Written, Left(0), killed()], unknown(), killed()),
        ("the core ended before it could act", act(), vec![sent(), Written, killed()], unknown(), killed()),
        ("a later one was let go of", row(), vec![sent(), End(refused(ErrorCode::DiskFull)), Passed], unknown(), Passed),
        ("nobody knew, and the store never heard why", row(), vec![sent(), Passed, Unknown, NotLetGo, killed()], anew(), NotLetGo),
        ("it was sent again, and nothing came of that", act(), vec![sent(), Written, killed(), sent()], interrupted(), killed()),
        ("they heard that, and sent it once more", act(), vec![sent(), Written, End(refused(ErrorCode::NotNow)), Has, sent(), End(refused(ErrorCode::Interrupted)), sent()], interrupted(), Has),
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
/// What a full disk didn't take, a later commit has: then the store knows, whoever ends the core.
#[test]
fn what_was_paid_is_no_excuse() {
    use Was::*;
    let does = || vec![Does::acts(Leaves::Job("a".into()))];
    let ended = End(refused(ErrorCode::NotNow));
    for paid in [Written, NotOwed] {
        let record = [Sent { anew: true }, Written, Left(0), NotWritten, ended.clone(), paid, CoreEnded { older: false, lacks: false }];
        assert!(asked(does(), &record).may(&Says::NobodyKnows, &Store::default()).is_err());
    }
}
