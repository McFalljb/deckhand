//! The exchange of the two apps, and what follows it.

use deckhand_protocol::command::desk::{UpdateDownload, UpdateInstall, UpdateSkip};

use super::{
    super::{Stage, exchange::Relaunch},
    *,
};
use crate::engine::testing::Ends;

const OPENS: &str = "/: /usr/bin/open /Applications/Deckhand.app";
impl Mac {
    fn relaunch(&self) -> Option<Relaunch> {
        if let Stage::Installed(it) = self.attempt().stage { Some(it.relaunch) } else { None }
    }
    fn window_ends(&mut self) {
        let pid = self.updates().window.get(&()).unwrap().program;
        self.desk.there.0.borrow_mut().runs.remove(&pid);
        self.desk.leaves(&self.window.clone());
    }
    fn is_exchanged(&self) {
        assert_eq!(self.applications(), [("Deckhand.app".into(), NEW.into()), ("Deckhand.app.old-2.5.0".into(), OLD.into())]);
    }
    fn isnt_exchanged(&self) {
        assert_eq!(version_at(&self.disk(), APP).as_deref(), Some(OLD));
        assert!(!self.applications().iter().any(|(name, _)| name.contains(".old")), "{:?}", self.applications());
    }
    fn restarts(&mut self, how: Ends) {
        self.desk.restart(how);
        self.desk.there.0.borrow_mut().runs.insert(program(WINDOW));
    }
}

/// The old window goes, and only then the new app is opened. The old app is kept until Deckhand was started twice.
#[test]
fn the_new_app_is_opened_in_the_place_of_the_old_one() {
    let mut mac = Mac::with_update();
    mac.exchanges();
    mac.is_exchanged();
    assert_eq!(mac.state(), UpdateState::Installing);
    mac.later(0);
    assert!(mac.is_told_to_close());
    assert_eq!(
        (mac.says(UpdateInstall { unsaved: None }), mac.says(UpdateDownload {}), mac.says(UpdateSkip {})),
        (refused(ErrorCode::AlreadyDone), refused(ErrorCode::Busy), refused(ErrorCode::Busy))
    );
    // (its link can go long before it)
    mac.desk.leaves(&mac.window.clone());
    mac.later(2);
    assert!(!mac.desk.is_at_work("Opens") && mac.relaunch() == Some(Relaunch::Closes), "macOS would show the old one");
    mac.window_ends();
    mac.later(1);
    assert_eq!(mac.relaunch(), Some(Relaunch::Opens));
    mac.to(OPENS, End::Code(0), "");
    mac.desk.works("Opens");
    assert_eq!(mac.relaunch(), Some(Relaunch::Opened));
    mac.tidies();
    mac.is_exchanged();

    mac.window = Mac::opens(&mut mac.desk, 101);
    mac.is_known(APP, Some(NEW), [true, true]);
    let view = mac.view();
    assert_eq!((view.state, view.problem, view.version), (UpdateState::UpToDate, None, None));
    mac.tidies();
    mac.is_exchanged();
    mac.another_window(102);
    mac.is_known(APP, Some(NEW), [true, true]);
    mac.tidies();
    assert_eq!(mac.applications(), [("Deckhand.app".into(), NEW.into())]);
}

/// Even if the user went back to the old version by hand, the backup is kept on the first start and goes on the second.
#[test]
fn an_old_app_goes_after_two_starts_also_after_a_downgrade() {
    let mut mac = Mac::with_update();
    mac.exchanges();
    mac.another_window(101);
    mac.is_known(APP, Some(OLD), [true, true]);
    mac.tidies();
    mac.is_exchanged();
    mac.another_window(102);
    mac.is_known(APP, Some(OLD), [true, true]);
    mac.tidies();
    assert_eq!(mac.applications(), [("Deckhand.app".into(), NEW.into())]);
}

/// Nothing is opened twice, nor beside the old window: then the user is told what to do.
#[test]
fn a_window_that_doesnt_come_back_is_said() {
    let stays: fn(&mut Mac) = |mac| mac.later(31);
    let fails: fn(&mut Mac) = |mac| {
        mac.window_ends();
        mac.later(1);
        mac.to(OPENS, End::Code(1), "");
        mac.desk.works("Opens");
    };
    let core_ends: fn(&mut Mac) = |mac| mac.restarts(Ends::Killed);
    let core_ends_later: fn(&mut Mac) = |mac| {
        mac.window_ends();
        mac.later(1);
        mac.desk.restart(Ends::PowerCut);
    };
    for how in [stays, fails, core_ends, core_ends_later] {
        let mut mac = Mac::with_update();
        mac.exchanges();
        mac.later(0);
        how(&mut mac);
        mac.later(60);
        assert_eq!((mac.relaunch(), mac.desk.is_at_work("Opens")), (Some(Relaunch::ByHand), false));
        assert_eq!(mac.attempt().problem.unwrap().told(), "Deckhand 2.5.1 is installed. Quit Deckhand and open it again.");
        mac.tidies();
        mac.is_exchanged();
        mac.window = Mac::opens(&mut mac.desk, 101);
        assert_eq!((mac.relaunch(), mac.attempt().problem), (None, None), "they have");
    }
}

/// The new app is looked at once more right before. Then it is thrown away, and the old one never moved.
#[test]
fn what_was_changed_since_is_never_installed() {
    let other = codesign(&CDHASH.replace('0', "1"));
    let (old, evil) = (plist(OLD), plist(NEW).replace("dev.", "evil."));
    for twist in [(0, End::Code(1), ""), (0, End::Code(0), &*old), (0, End::Code(0), &*evil), (1, End::Code(3), ""), (2, End::Code(0), &*other), (2, End::Code(1), "")] {
        let mut mac = Mac::with_update();
        assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
        mac.checks_again(Some(twist));
        mac.desk.works("Exchanges");
        assert!(matches!(mac.desk.answer(&mut mac.window), Finished(it) if matches!(*it, Refused(_))));
        mac.tidies();
        mac.isnt_exchanged();
        assert_eq!((mac.state(), mac.applications().len()), (UpdateState::Failed, 1), "{twist:?}");
    }
}

#[test]
fn an_exchange_that_cant_be_done_leaves_the_app() {
    let no_disk: fn(&Disk, &str) = |disk, _| disk.never_exchanges();
    let changed: fn(&Disk, &str) = |disk, staged| disk.mode(staged, 0o777);
    let another: fn(&Disk, &str) = |disk, staged| {
        disk.delete(staged);
        app(disk, staged, NEW);
    };
    let gone: fn(&Disk, &str) = |disk, staged| disk.delete(staged);
    // (somebody else has put this one there)
    let theirs: fn(&Disk, &str) = |disk, _| {
        disk.delete(APP);
        app(disk, APP, OLD);
    };
    for does in [no_disk, changed, another, gone, theirs] {
        let mut mac = Mac::with_update();
        let staged = mac.staged();
        assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
        mac.checks_again(None);
        does(&mac.disk(), &staged);
        mac.desk.works("Exchanges");
        assert!(matches!(mac.desk.answer(&mut mac.window), Finished(it) if matches!(*it, Refused(_))));
        mac.tidies();
        mac.isnt_exchanged();
        assert!(mac.state() == UpdateState::Failed && !mac.is_told_to_close());
    }
}

/// Wherever this core is killed, and also if the power goes with it: under its name there is always a whole app, and the old one is
/// there until the new one was started twice.
#[test]
fn whatever_ends_it_the_user_has_an_app() {
    let (mut installed, mut not) = (0, 0);
    for loses_power in [false, true] {
        for after in 0.. {
            let mut mac = Mac::with_update();
            mac.desk.there.0.borrow_mut().loses_power = loses_power;
            assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
            mac.checks_again(None);
            mac.disk().steps().dies_in_all(after);
            let cores = mac.desk.cores();
            mac.desk.works("Exchanges");
            mac.disk().steps().forget();
            if mac.desk.cores() == cores {
                mac.is_exchanged();
                break;
            }
            mac.desk.there.0.borrow_mut().runs.insert(program(WINDOW));
            let there = |mac: &Mac| {
                let all = mac.applications();
                assert!(all.iter().any(|(name, version)| name == "Deckhand.app" && !version.is_empty()), "{after}: {all:?}");
                assert!(all.iter().any(|(_, version)| version == OLD), "{after}: {all:?}");
            };
            there(&mac);
            mac.tidies();
            there(&mac);
            match mac.attempt().stage {
                Stage::Ready(_) => {
                    not += 1;
                    mac.isnt_exchanged();
                    assert_eq!(mac.applications().len(), 2, "it can be tried again");
                }
                Stage::Installed(it) => {
                    installed += 1;
                    assert_eq!((it.relaunch, version_at(&mac.disk(), APP).as_deref()), (Relaunch::ByHand, Some(NEW)));
                    // The old one is thrown away in its time, wherever it was left.
                    for pid in [101, 102] {
                        there(&mac);
                        mac.window = Mac::opens(&mut mac.desk, pid);
                        mac.is_known(APP, Some(NEW), [true, true]);
                        mac.tidies();
                    }
                    assert_eq!(mac.applications(), [("Deckhand.app".into(), NEW.into())], "{after}");
                }
                other => panic!("{after}: {other:?}"),
            }
        }
    }
    assert!(installed >= 2 && not >= 4, "{installed} and {not}");
}
/// The same if the core is gone before, or after, anything of its own is stored or leaves.
#[test]
fn whatever_the_core_has_stored_the_next_one_finds_out() {
    let mut stages = std::collections::BTreeSet::new();
    for after in 0.. {
        let mut mac = Mac::with_update();
        mac.desk.there.0.borrow_mut().lives = Some(after);
        mac.desk.asks(&mut mac.window, UpdateInstall { unsaved: None });
        if mac.desk.is_at_work("Exchanges") {
            mac.checks_again(None);
            mac.desk.works("Exchanges");
        }
        if !mac.desk.there.0.borrow().is_dead {
            break;
        }
        mac.restarts(Ends::PowerCut);
        mac.tidies();
        let all = mac.applications();
        assert!(all.len() == 2 && all.iter().any(|(_, version)| version == OLD), "{after}: {all:?}");
        match mac.attempt().stage {
            Stage::Ready(_) => mac.isnt_exchanged(),
            Stage::Installed(_) => assert_eq!(version_at(&mac.disk(), APP).as_deref(), Some(NEW)),
            other => panic!("{after}: {other:?}"),
        }
        stages.insert(matches!(mac.attempt().stage, Stage::Ready(_)));
    }
    assert_eq!(stages.len(), 2, "it was killed before the exchange, and after it");
}

/// Somebody else has changed the app while nobody looked. Nobody guesses then, and nothing is thrown away.
#[test]
fn what_nobody_knows_is_left_as_it_is() {
    let mut mac = Mac::with_update();
    assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
    mac.restarts(Ends::Killed);
    mac.disk().rename(APP, "/Applications/Mine.app");
    app(&mac.disk(), APP, "2.4.0");
    let before = mac.applications();
    mac.tidies();
    assert_eq!((mac.attempt().stage, mac.applications()), (Stage::Nothing, before));
    assert!(mac.attempt().problem.is_some());
}

/// What has the name already is the user's. The old app stays where the new one was, and goes in its time.
#[test]
fn a_name_that_is_taken_is_never_used() {
    let mut mac = Mac::with_update();
    mac.disk().put("/Applications/Deckhand.app.old-2.5.0/mine", "mine");
    let staged = mac.staged();
    mac.exchanges();
    assert_eq!(version_at(&mac.disk(), &staged).as_deref(), Some(OLD));
    mac.tidies();
    assert_eq!((version_at(&mac.disk(), &staged).as_deref(), version_at(&mac.disk(), APP).as_deref()), (Some(OLD), Some(NEW)));
    for pid in [101, 102] {
        mac.another_window(pid);
        mac.is_known(APP, Some(NEW), [true, true]);
        mac.tidies();
    }
    assert_eq!(mac.disk().thing(&staged), None);
    assert_eq!(mac.disk().get("/Applications/Deckhand.app.old-2.5.0/mine").as_deref(), Some(&b"mine"[..]));
}

/// By now its name has something else, that somebody has put there.
#[test]
fn only_what_was_deckhands_is_thrown_away() {
    let mut mac = Mac::with_update();
    let staged = mac.staged();
    mac.disk().delete(&staged);
    mac.disk().put(format!("{staged}/mine"), "mine");
    assert_eq!(mac.says(UpdateSkip {}), [Done]);
    mac.tidies();
    assert_eq!((mac.disk().get(format!("{staged}/mine")).as_deref(), mac.attempt().rubbish), (Some(&b"mine"[..]), vec![]));
}

#[test]
fn an_in_place_upgrade_is_never_downgraded() {
    let mut mac = Mac::with_update();
    assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
    mac.checks_again(None);
    let before = mac.disk().thing(APP).unwrap();
    mac.disk().put(format!("{APP}/Contents/Info.plist"), "3.0.0");
    assert!(before.is_still(&mac.disk().thing(APP).unwrap()));
    mac.desk.works("Exchanges");
    mac.tidies();
    assert_eq!(version_at(&mac.disk(), APP).as_deref(), Some("3.0.0"));
    assert_eq!(mac.state(), UpdateState::Failed);
    assert!(!mac.is_told_to_close());
}

#[test]
fn a_full_store_doesnt_strand_the_exchange() {
    let mut mac = Mac::with_update();
    assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
    mac.checks_again(None);
    mac.full_during("Exchanges");
    mac.is_exchanged();
    mac.space_returns();
    assert_eq!(mac.relaunch(), Some(Relaunch::ByHand));
    assert!(mac.desk.heard(&mut mac.window).iter().any(|it| matches!(it, Finished(_))));
}

#[test]
fn open_succeeded_but_no_window_came() {
    for restart in [true, false] {
        let mut mac = Mac::with_update();
        mac.exchanges();
        mac.window_ends();
        mac.later(1);
        mac.to(OPENS, End::Code(0), "");
        mac.desk.works("Opens");
        assert_eq!(mac.relaunch(), Some(Relaunch::Opened));
        if restart {
            mac.restarts(Ends::Killed);
        } else {
            mac.later(60);
        }
        assert_eq!(mac.relaunch(), Some(Relaunch::ByHand));
        let mut browser = mac.desk.browser();
        mac.desk.watch(&mut browser, &[ViewName::Status]);
        mac.desk.hears(&mut browser);
        let update = &browser.views.views().status.as_ref().unwrap().update;
        assert_eq!(update.state, UpdateState::Failed);
        assert!(update.problem.as_ref().unwrap().as_str().contains("open it again"));
        assert!(!mac.desk.is_at_work("Opens"));
    }
}

#[test]
fn unreadable_checks_dont_prevent_attempt_recovery() {
    for stage in ["downloading", "exchanging", "closing"] {
        let mut mac = if stage == "downloading" {
            let mut mac = Mac::new();
            mac.offers(&Published::new(NEW));
            mac.downloads();
            mac
        } else {
            let mut mac = Mac::with_update();
            if stage == "closing" {
                mac.exchanges();
            } else {
                assert_eq!(mac.says(UpdateInstall { unsaved: None }), [Pending]);
            }
            mac
        };
        let row = (String::from("update_checks"), String::from("null"));
        mac.desk.there.0.borrow_mut().store.insert(row.clone(), r#"{"are_off":"unknown"}"#.into());
        mac.restarts(Ends::Killed);
        mac.tidies();
        match stage {
            "exchanging" => assert!(matches!(mac.attempt().stage, Stage::Ready(_))),
            "downloading" => assert_eq!(mac.attempt().stage, Stage::Nothing),
            _ => assert_eq!(mac.relaunch(), Some(Relaunch::ByHand)),
        }
        mac.window = Mac::opens(&mut mac.desk, WINDOW);
        assert_eq!(mac.says(UpdateDownload {}), refused(ErrorCode::CoreOutdated));
        assert_eq!(mac.desk.there.0.borrow().store[&row], r#"{"are_off":"unknown"}"#);
    }
}
