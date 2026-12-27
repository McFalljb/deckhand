//! Whether there is something newer, and whether this app can be replaced.

use deckhand_protocol::command::desk::{UpdateCheck, UpdateDownload, UpdateInstall, UpdateLater, UpdateSetCheck, UpdateSkip};

use super::*;
use crate::engine::testing::Ends;

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
impl Mac {
    fn looks(&self) -> bool {
        self.desk.is_at_work("Looks { folder")
    }
    /// Within so much time it looks by itself, and finds this.
    fn finds_after(&mut self, seconds: u64, it: &Published) {
        let mut left = seconds;
        while left > 0 && !self.looks() {
            let step = left.min(60);
            self.later(step);
            left -= step;
        }
        assert!(self.looks(), "no look began within {seconds}s");
        self.finds(&it.says(), End::Code(0));
    }
    fn starts_anew(&mut self) {
        self.desk.restart(Ends::Killed);
        self.window = Self::opens(&mut self.desk, WINDOW);
        self.is_known(APP, Some(OLD), [true, true]);
    }
}

#[test]
fn deckhand_looks_by_itself_and_says_nothing_of_what_went_wrong() {
    let mut mac = Mac::new();
    mac.later(59);
    assert!(!mac.looks(), "a start has enough to do");
    mac.later(1);
    assert_eq!(mac.state(), UpdateState::Checking);
    mac.finds(b"", End::Code(22));
    let view = mac.view();
    assert_eq!((view.state, view.problem, view.checked), (UpdateState::UpToDate, None, None));
    // Again after an hour, then after a day, and at once if the clock went back.
    mac.later(HOUR - 1);
    assert!(!mac.looks());
    mac.finds_after(1, &Published::new(NEW));
    let view = mac.view();
    assert_eq!((view.state, view.signed, view.later, view.checked.is_some()), (UpdateState::Available, true, false, true));
    assert_eq!(view.notes.unwrap().as_str(), "https://github.com/McFalljb/deckhand/releases/tag/v2.5.1");
    mac.later(DAY - 1);
    assert!(!mac.looks());
    mac.finds_after(1, &Published::new(NEW));
    mac.desk.there.0.borrow_mut().wall -= 40 * DAY as i64 * 1000;
    mac.later(HOUR / 2);
    assert!(mac.looks());
}

#[test]
fn nobody_looks_if_the_user_doesnt_want_it_or_isnt_there() {
    let mut mac = Mac::new();
    assert_eq!(mac.says(UpdateSetCheck { on: false }), [Done]);
    assert!(!mac.view().checks);
    mac.starts_anew();
    mac.later(3 * DAY);
    assert!(!mac.looks());
    mac.offers(&Published::new(NEW));
    assert_eq!(mac.says(UpdateSetCheck { on: true }), [Done]);
    mac.desk.is_needed();
    mac.desk.hangs_up(&mac.window.clone());
    mac.later(3 * DAY);
    assert!(!mac.looks(), "without a window nobody needs a new app");
}

#[test]
fn whoever_asks_hears_what_went_wrong() {
    let mut mac = Mac::new();
    for (says, end, code) in [(&b""[..], End::Code(6), ErrorCode::ProgramFailed), (b"<html>", End::Code(0), ErrorCode::NotReadable), (b"", End::TimeUp, ErrorCode::Timeout)] {
        assert_eq!(mac.says(UpdateCheck {}), [Pending]);
        mac.finds(says, end);
        assert_eq!(mac.desk.answer(&mut mac.window), Finished(Box::new(Refused(code))));
        let view = mac.view();
        assert!(view.state == UpdateState::Failed && view.problem.is_some(), "{view:?}");
    }
    // One that is under way is theirs, too, and what went wrong before is forgotten.
    mac.later(HOUR);
    assert_eq!(mac.says(UpdateCheck {}), [Pending]);
    assert_eq!(mac.desk.there.0.borrow().jobs.values().filter(|job| format!("{job:?}").starts_with("Looks")).count(), 1);
    mac.finds(&Published::new(NEW).says(), End::Code(0));
    assert_eq!((mac.desk.answer(&mut mac.window), mac.view().problem), (Finished(Box::new(Done)), None));
}

#[test]
fn what_the_user_said_no_to_comes_back_only_if_they_ask() {
    let (mut mac, it, newer) = (Mac::new(), Published::new(NEW), Published::new("2.6.0"));
    mac.finds_after(60, &it);
    assert_eq!(mac.says(UpdateLater {}), [Done]);
    mac.finds_after(DAY + HOUR / 2, &it);
    assert!(mac.view().later, "the same one, by itself");
    mac.starts_anew();
    assert!(mac.view().later);
    mac.offers(&it);
    assert!(!mac.view().later);
    assert_eq!(mac.says(UpdateLater {}), [Done]);
    mac.finds_after(DAY + HOUR / 2, &newer);
    assert!(!mac.view().later, "another one");

    assert_eq!(mac.says(UpdateSkip {}), [Done]);
    mac.starts_anew();
    mac.finds_after(DAY + HOUR / 2, &newer);
    let view = mac.view();
    assert_eq!((view.state, view.version), (UpdateState::UpToDate, None));
    assert_eq!((mac.says(UpdateSkip {}), mac.says(UpdateDownload {})), (refused(ErrorCode::NotNow), refused(ErrorCode::NotNow)));
    mac.offers(&newer);
    assert_eq!(mac.state(), UpdateState::Available);
}

#[test]
fn an_older_release_is_no_update() {
    for version in [OLD, "2.4.9"] {
        let mut mac = Mac::new();
        mac.finds_after(60, &Published::new(version));
        let view = mac.view();
        assert_eq!((view.state, view.version, view.signed), (UpdateState::UpToDate, None, false));
    }
}

/// It goes to one address over https, with nothing of the user's, and reads none of their settings for curl.
#[test]
fn github_is_told_nothing_but_the_version() {
    let mut mac = Mac::new();
    mac.later(60);
    let (question, folder) = mac.job(|it: &look::Looks| run_of(&it.gets));
    let expected = "/usr/bin/curl -q --silent --show-error --fail --location --max-redirs 5 --proto =https --proto-redir =https \
        --max-filesize 1048576 --connect-timeout 20 --max-time 60 --user-agent Deckhand/2.5.0 --output release.json -- https://api.github.com/repos/McFalljb/deckhand/releases/latest";
    assert_eq!(question, format!("{folder}: {expected}"));
    let env = mac.job(|it: &look::Looks| it.gets.by(|run| Ok(run.env.clone())).unwrap());
    assert_eq!(env.get("https_proxy").map(String::as_str), Some("http://proxy:1"));
    assert!(env.keys().all(|name| !name.contains("TOKEN") && !name.starts_with("DECKHAND")), "{env:?}");
}

#[test]
fn an_app_that_cant_be_replaced_says_why_and_still_looks() {
    let cases = [
        ("/private/var/folders/a/AppTranslocation/B/d/Deckhand.app", [false, false], "App Translocation"),
        ("/Volumes/Deckhand/Deckhand.app", [false, false], "disk image"),
        ("/Applications/Deckhand.app", [false, true], "write to the folder"),
        ("/Applications/Deckhand.app", [true, false], "write to Deckhand's app"),
        ("/w/deckhand/build/Deckhand.app", [true, true], "checkout"),
    ];
    for (at, writes, why) in cases {
        let mut mac = Mac::with_app_at(at);
        mac.disk().put("/w/deckhand/build.sh", "");
        assert_eq!(mac.says(UpdateCheck {}), refused(ErrorCode::NotNow), "nobody knows its version yet");
        mac.is_known(at, Some(OLD), writes);
        let view = mac.view();
        assert!(view.cannot.as_ref().is_some_and(|it| it.as_str().contains(why)), "{at}: {view:?}");
        mac.offers(&Published::new(NEW));
        assert_eq!(mac.says(UpdateDownload {}), refused(ErrorCode::NotNow), "{at}");
    }
    // Wherever it is, and whatever its name.
    let mut mac = Mac::with_app_at("/home/ada/Apps/My desk.app");
    mac.is_known("/home/ada/Apps/My desk.app", Some(OLD), [true, true]);
    assert_eq!(mac.view().cannot, None);
}

#[test]
fn a_development_build_is_never_updated() {
    for version in [Some("0.0.0-dev"), None] {
        let mut mac = Mac::with_app_at(APP);
        mac.is_known(APP, version, [true, true]);
        assert_eq!(mac.view().cannot.unwrap().as_str(), "This is a development build: it isn't updated.");
        assert_eq!(mac.says(UpdateCheck {}), refused(ErrorCode::NotNow));
        mac.later(2 * DAY);
        assert!(!mac.looks());
    }
    // Nor is a window that isn't in an app.
    let mut mac = Mac::with_app_at(APP);
    mac.names("/usr/local/bin/deckhand-window");
    mac.desk.works("Looks { is_translocated");
    assert!(mac.view().cannot.is_some());
}

#[test]
fn on_linux_the_mac_does_it() {
    let mut desk = Desk::new();
    let mut window = Mac::opens(&mut desk, WINDOW);
    desk.later(Duration::from_secs(DAY));
    assert!(desk.there.0.borrow().jobs.is_empty());
    let commands: [Command; 6] =
        [UpdateCheck {}.into(), UpdateSkip {}.into(), UpdateLater {}.into(), UpdateDownload {}.into(), UpdateInstall { unsaved: None }.into(), UpdateSetCheck { on: false }.into()];
    for command in commands {
        desk.asks(&mut window, command.clone());
        assert_eq!(desk.heard(&mut window), refused(ErrorCode::NotNow), "{command:?}");
    }
    let update = &window.views.views().status.as_ref().unwrap().update;
    assert!(update.cannot.as_ref().unwrap().as_str().contains("the Mac that installed it"));
}

/// What a newer Deckhand has written of an update isn't touched, whatever the user wants.
#[test]
fn an_update_that_only_a_newer_one_can_read_is_left_alone() {
    let mut mac = Mac::with_update();
    let row = (String::from("update"), String::from("null"));
    mac.desk.there.0.borrow_mut().store.insert(row.clone(), r#"{"stage":{"flying":{}}}"#.into());
    let before = mac.applications();
    mac.desk.restart(Ends::Killed);
    mac.window = Mac::opens(&mut mac.desk, WINDOW);
    mac.later(HOUR);
    assert_eq!((mac.says(UpdateCheck {}), mac.says(UpdateSkip {})), (refused(ErrorCode::CoreOutdated), refused(ErrorCode::CoreOutdated)));
    assert!(mac.desk.there.0.borrow().jobs.is_empty());
    assert_eq!((mac.applications(), mac.desk.there.0.borrow().store[&row].as_str()), (before, r#"{"stage":{"flying":{}}}"#));
}

#[test]
fn only_the_user_updates_deckhand() {
    let mut mac = Mac::new();
    mac.offers(&Published::new(NEW));
    let mut agent = mac.desk.agent(1, deckhand_protocol::policy::Level::Free);
    mac.desk.may(1, deckhand_protocol::policy::Level::Free, Some(deckhand_protocol::policy::Reach::AllLocal));
    mac.desk.watch(&mut agent, &[ViewName::Status]);
    mac.desk.hears(&mut agent);
    assert_eq!(agent.views.views().status.as_ref().unwrap().update.state, UpdateState::Available);
    let all: [Command; 6] = [UpdateCheck {}.into(), UpdateSkip {}.into(), UpdateLater {}.into(), UpdateDownload {}.into(), UpdateInstall { unsaved: None }.into(), UpdateSetCheck { on: false }.into()];
    for command in all {
        mac.desk.asks(&mut agent, command.clone());
        assert_eq!(mac.desk.heard(&mut agent), refused(ErrorCode::UserOnly), "{command:?}");
    }
    let mut browser = mac.desk.browser();
    for command in [Command::from(UpdateInstall { unsaved: None }), UpdateSetCheck { on: false }.into()] {
        mac.desk.asks(&mut browser, command.clone());
        assert_eq!(mac.desk.heard(&mut browser), refused(ErrorCode::UserOnly), "{command:?}");
    }
}
