//! What comes from GitHub, and what isn't let in.

use deckhand_protocol::command::desk::{UpdateCheck, UpdateDownload, UpdateSkip};

use super::*;
use crate::engine::testing::Ends;

const DATA: &str = "/home/ada/.local/share/deckhand";
impl Mac {
    fn with_offer(it: &Published) -> Self {
        let mut mac = Self::new();
        mac.offers(it);
        mac
    }
    /// The user's app is as it was, nothing is beside it, and of all downloads there is only this core's empty folder.
    fn has_only_the_old_one(&self) {
        assert_eq!(self.applications(), [("Deckhand.app".into(), OLD.into())]);
        let left: Vec<_> = self.disk().tree(DATA).into_iter().filter(|it| it.starts_with("updates/")).collect();
        assert!(left.len() <= 2 && left.iter().all(|it| it.ends_with("/ 700")), "{left:?}");
    }
}

#[test]
fn a_release_comes_beside_the_app() {
    let it = Published::new(NEW);
    let mut mac = Mac::with_offer(&it);
    mac.downloads();
    assert_eq!((mac.view().state, mac.view().per_cent), (UpdateState::Downloading, Some(0)));
    assert_eq!(mac.says(UpdateDownload {}), [Done], "it is on its way");
    assert_eq!(mac.says(UpdateSkip {}), refused(ErrorCode::Busy));
    let folder = mac.job(|it: &fetch::Gets| run_of(&it.zip)).1;
    mac.disk().put(format!("{folder}/deckhand-2.5.1-macos-arm64.zip"), &it.zip[..it.zip.len() / 2]);
    mac.later(1);
    mac.desk.works("Sizes");
    assert_eq!(mac.view().per_cent, Some(49));
    mac.disk().delete(format!("{DATA}/updates"));

    mac.prepares(&it, None);
    mac.desk.works("Gets");
    let view = mac.view();
    assert_eq!((view.state, view.per_cent, view.problem, view.signed), (UpdateState::Ready, None, None, true));
    assert!(view.effects.is_some());
    mac.tidies();
    let staged = mac.staged();
    assert!(staged.starts_with("/Applications/.deckhand-update-2.5.1-"), "{staged}");
    assert_eq!(mac.applications(), [(staged[14..].into(), NEW.into()), ("Deckhand.app".into(), OLD.into())]);
    assert_eq!(mac.disk().tree(DATA).len(), 2, "the download is gone: {:?}", mac.disk().tree(DATA));
}

/// A look by hand doesn't lose it, whatever that finds. Skipping it throws it away.
#[test]
fn what_is_ready_stays_until_the_user_doesnt_want_it() {
    let mut mac = Mac::with_update();
    let ready = mac.attempt().stage;
    for (says, end) in [(Published::new("2.6.0").says(), End::Code(0)), (vec![], End::Code(6)), (Published::new(NEW).says(), End::Code(0))] {
        assert_eq!(mac.says(UpdateCheck {}), [Pending]);
        assert_eq!(mac.state(), UpdateState::Ready);
        mac.finds(&says, end);
        mac.desk.answer(&mut mac.window);
        let view = mac.view();
        assert_eq!((view.state, view.version.unwrap().as_str(), mac.attempt().stage == ready), (UpdateState::Ready, NEW, true));
    }
    assert_eq!(mac.says(UpdateSkip {}), [Done]);
    mac.tidies();
    mac.has_only_the_old_one();
}

#[test]
fn an_update_without_a_signature_is_offered_and_never_got() {
    let mut mac = Mac::with_offer(&Published { sig: None, ..Published::new(NEW) });
    let view = mac.view();
    assert_eq!((view.state, view.signed), (UpdateState::Available, false));
    assert_eq!(mac.says(UpdateDownload {}), refused(ErrorCode::NotNow));
    assert!(!mac.desk.is_at_work("Gets"));
    // One without a checksum has its signature, and that is enough.
    let it = Published { sum: None, ..Published::new(NEW) };
    let mut mac = Mac::with_offer(&it);
    mac.gets(&it, None);
    assert_eq!(mac.state(), UpdateState::Ready);
}

/// Each thing that can be wrong, at each place where it is looked for. Nothing of it stays, the user hears which it was, and they can try again.
#[test]
fn whatever_is_wrong_with_it_nothing_of_it_stays() {
    const DONE: End = End::Code(0);
    const NO: End = End::Code(1);
    fn nothing(_: &Disk, _: &str) {}
    let good = Published::new(NEW);
    let other_key = {
        let manifest = Manifest { version: NEW.parse().unwrap(), asset: Asset::App(CDHASH.parse().unwrap()), digest: Digest::of(&*good.zip).unwrap() };
        PrivateKey::from_seed([8; 32]).sign(&manifest)
    };
    let of_another_file = good.sum.clone().unwrap().replace("deckhand-2.5.1", "deckhand-2.5.0");
    let is = |sig: Option<String>, sum: Option<String>| Published { sig, sum, ..good.clone() };
    let with = |sig: &str, sum: &str| is(Some(sig.into()), Some(sum.into()));
    let (sig, sum) = (good.sig.clone().unwrap(), good.sum.clone().unwrap());
    let holds = |names: &[&str]| Published::of(NEW, zip(names));
    let published = [
        (with(&other_key, &sum), "can't be trusted"),
        (with("nothing\n", &sum), "can't be trusted"),
        (with(&Published::new("2.5.2").sig.unwrap(), &sum), "can't be trusted"),
        (with(&sig.replace("0123", "3210"), &sum), "can't be trusted"),
        (with(&sig, &of_another_file), "is of another file"),
        (with(&sig, &sum.replace(&sum[..8], "00000000")), "isn't what its checksum says"),
        (holds(&["Deckhand.app/", "evil"]), "something else than Deckhand.app"),
        (holds(&["Deckhand.app/../../evil"]), "leads out of it"),
    ];
    // (the app's folder in the download, and the copy)
    type Case<'a> = (Runs, fn(&Disk, &str), End, &'a str);
    let twists: [Case<'_>; 29] = [
        (Runs::Sig, nothing, End::Code(22), "signature can't be downloaded"),
        (Runs::Sig, |disk, at| disk.put(format!("{at}/app.sig"), vec![b'a'; 5000]), DONE, ""),
        (Runs::Sum, nothing, End::Code(22), "checksum can't be downloaded"),
        (Runs::Zip, nothing, End::Code(56), "can't be downloaded"),
        (Runs::Zip, nothing, End::TimeUp, "took too long"),
        (Runs::Zip, |disk, at| disk.put(format!("{at}/deckhand-2.5.1-macos-arm64.zip"), "short"), DONE, "has 5 bytes"),
        (Runs::Unpack, nothing, NO, "can't be unpacked"),
        (Runs::Unpack, |disk, at| disk.put(format!("{at}/unpacked/evil"), ""), DONE, "something else than Deckhand.app"),
        (Runs::Unpack, |disk, at| disk.delete(format!("{at}/unpacked/Deckhand.app")), DONE, "something else than Deckhand.app"),
        (
            Runs::Unpack,
            |disk, at| {
                disk.rename(format!("{at}/unpacked/Deckhand.app"), format!("{at}/real"));
                disk.link(format!("{at}/unpacked/Deckhand.app"), "../real")
            },
            DONE,
            "isn't a folder",
        ),
        (Runs::Unpack, |disk, at| disk.link(format!("{at}/unpacked/Deckhand.app/out"), "../../x"), DONE, "leads out of the app"),
        (Runs::Unpack, |disk, at| disk.link(format!("{at}/unpacked/Deckhand.app/nowhere"), "Contents/none"), DONE, "leads out of the app, or nowhere"),
        (Runs::Unpack, |disk, at| disk.pipe(format!("{at}/unpacked/Deckhand.app/pipe")), DONE, "neither a file"),
        (Runs::Unpack, |disk, at| disk.mode(format!("{at}/unpacked/Deckhand.app/Contents/MacOS/deckhand"), 0o4755), DONE, "special permission"),
        (Runs::Narrow, |disk, at| disk.mode(format!("{at}/unpacked/Deckhand.app/Contents"), 0o775), DONE, "written to by others"),
        (Runs::Narrow, nothing, NO, "can't be unpacked"),
        (Runs::Unpack, |disk, at| disk.delete(format!("{at}/unpacked/Deckhand.app/Contents/MacOS/deckhand")), DONE, "has no program"),
        (Runs::Unpack, |disk, at| disk.mode(format!("{at}/unpacked/Deckhand.app/Contents/MacOS/deckhand"), 0o644), DONE, "has no program"),
        (Runs::Plist, nothing, NO, "doesn't say what it is"),
        (Runs::Verify, nothing, NO, "signature isn't good"),
        (Runs::Says, nothing, NO, "signature can't be read"),
        (Runs::Copy, nothing, NO, "beside the one that runs"),
        (Runs::Copy, |disk, at| disk.put(format!("{at}/Contents/x"), vec![]), End::Stopped, "stopped"),
        (Runs::NarrowCopy, |disk, at| disk.mode(at, 0o777), DONE, "written to by others"),
        (Runs::NarrowCopy, |disk, at| disk.link(format!("{at}/out"), "/etc/passwd"), DONE, "leads out of the app"),
        (Runs::NarrowCopy, nothing, NO, "beside the one that runs"),
        (Runs::CopyPlist, nothing, NO, "doesn't say what it is"),
        (Runs::CopyVerify, nothing, NO, "signature isn't good"),
        (Runs::CopySays, nothing, NO, "signature can't be read"),
    ];
    let mut mac = Mac::new();
    for (it, why) in published {
        mac.offers(&it);
        mac.gets(&it, None);
        let view = mac.view();
        let problem = view.problem.expect(why);
        assert!(view.state == UpdateState::Failed && problem.as_str().contains(why), "{why}: {problem:?}");
        assert!(!problem.as_str().contains("/home"), "{problem:?}");
        mac.tidies();
        mac.has_only_the_old_one();
    }
    mac.offers(&good);
    for (which, does, end, why) in twists {
        mac.gets(&good, Some((which, does, end)));
        let view = mac.view();
        let problem = view.problem.expect(why);
        assert!(view.state == UpdateState::Failed && problem.as_str().contains(why), "{which:?}, {why}: {problem:?}");
        assert!(!problem.as_str().contains("/home"), "{problem:?}");
        mac.tidies();
        mac.has_only_the_old_one();
    }
    // (nor is it offered less)
    mac.gets(&good, None);
    assert_eq!(mac.state(), UpdateState::Ready);
}

/// It says of itself that it is something else, or macOS does, though its files are all there.
#[test]
fn an_app_that_is_another_one_isnt_let_in() {
    let whole = plist(NEW);
    let others = [plist("2.5.0"), whole.replace("dev.deckhand.app", "com.evil"), whole.replace("\ndeckhand", "\n../deckhand"), whole.replace("\ndeckhand", "\nother"), "dev.deckhand.app\n".into()];
    let plists = others.map(|says| (0, says)).into_iter();
    let hashes = ["", "CDHash=", &codesign(&CDHASH.replace('0', "1"))].map(|says| (1, says.to_owned()));
    for (which, says) in plists.chain(hashes) {
        for is_copy in [false, true] {
            let it = Published::new(NEW);
            let mut mac = Mac::with_offer(&it);
            mac.downloads();
            let run = mac.job(|it: &fetch::Gets| {
                let of = if is_copy { &it.copied } else { &it.unpacked };
                asks(if which == 0 { &of.plist } else { &of.says })
            });
            // (the first answer to a question is the one that it gets)
            mac.to(&run, End::Code(0), &says);
            mac.prepares(&it, None);
            mac.desk.works("Gets");
            assert_eq!(mac.state(), UpdateState::Failed, "{says:?}, {is_copy}");
            mac.tidies();
            mac.has_only_the_old_one();
        }
    }
}

/// What came for an app that isn't the window's any more is for nobody.
#[test]
fn what_comes_too_late_is_thrown_away() {
    for is_same in [true, false] {
        let it = Published::new(NEW);
        let mut mac = Mac::with_offer(&it);
        mac.downloads();
        mac.prepares(&it, None);
        if !is_same {
            // Somebody has put another copy in its place, and opens that.
            mac.disk().delete(APP);
            app(&mac.disk(), APP, OLD);
        }
        mac.another_window(101);
        mac.is_known(APP, Some(OLD), [true, true]);
        assert_eq!(mac.state(), if is_same { UpdateState::Downloading } else { UpdateState::Available });
        mac.desk.works("Gets");
        assert_eq!(mac.state(), if is_same { UpdateState::Ready } else { UpdateState::Available });
        mac.tidies();
        if !is_same {
            mac.has_only_the_old_one();
        }
    }
}
/// The same if it was updated by hand meanwhile.
#[test]
fn what_is_there_already_isnt_kept_ready() {
    let mut mac = Mac::with_update();
    mac.another_window(101);
    mac.is_known(APP, Some(NEW), [true, true]);
    assert_eq!(mac.state(), UpdateState::UpToDate);
    mac.tidies();
    mac.has_only_the_old_one();
}

/// During the download, verification, copy and cleanup.
#[test]
fn a_core_that_is_killed_in_the_middle_leaves_nothing() {
    let it = Published::new(NEW);
    let cuts = [0, 4, 8, 12, 16, 18, 20, 22, 24, 26, 28, 30, 32];
    assert!(cuts.len() <= 32, "everyday crash budget exceeded");
    for after in cuts {
        assert!(killed(&it, after));
    }
}

#[test]
#[ignore = "the same for long: every cut during a download"]
fn every_download_cut() {
    let it = Published::new(NEW);
    let count = (0..).take_while(|after| killed(&it, *after)).count();
    assert!(count > 20, "it is killed at {count} places");
}

/// Wherever this core is killed, the next one has the user's app, throws away what was begun, and can begin anew.
fn killed(it: &Published, after: usize) -> bool {
    let mut mac = Mac::with_offer(it);
    mac.downloads();
    mac.prepares(it, None);
    mac.disk().steps().dies_in_all(after);
    let cores = mac.desk.cores();
    mac.desk.works("Gets");
    mac.disk().steps().forget();
    if mac.desk.cores() == cores {
        return false;
    }
    assert_eq!(version_at(&mac.disk(), APP).as_deref(), Some(OLD));
    mac.tidies();
    mac.has_only_the_old_one();
    assert_eq!(mac.attempt().stage, super::super::Stage::Nothing, "after {after}");
    if after.is_multiple_of(8) {
        mac.window = Mac::opens(&mut mac.desk, WINDOW);
        mac.is_known(APP, Some(OLD), [true, true]);
        mac.gets(it, None);
        assert_eq!(mac.state(), UpdateState::Ready, "after {after}");
    }
    true
}

/// What is ready stays so, also after a power cut.
#[test]
fn what_is_ready_is_so_for_the_next_core() {
    let mut mac = Mac::with_update();
    let staged = mac.staged();
    assert!(mac.disk().unsynced(&staged).is_empty());
    assert!(!mac.disk().unsynced("/Applications").contains(&"/Applications".into()));
    mac.desk.restart(Ends::PowerCut);
    mac.tidies();
    assert_eq!((mac.staged(), version_at(&mac.disk(), &staged).as_deref()), (staged, Some(NEW)));
}

/// Others who can write there could put something else in its place. And a link there leads somebody else's files to be thrown away.
#[test]
fn a_folder_that_isnt_private_is_never_used() {
    let folders: [fn(&Disk); 2] = [|disk| disk.folder(format!("{DATA}/updates")), |disk| disk.link(format!("{DATA}/updates"), "/w/theirs")];
    for makes in folders {
        let mut mac = Mac::new();
        mac.tidies();
        mac.disk().put("/w/theirs/x", "theirs");
        makes(&mac.disk());
        assert_eq!(mac.says(UpdateCheck {}), [Pending]);
        mac.desk.works("Looks { folder");
        assert_eq!(mac.desk.answer(&mut mac.window), Finished(Box::new(Refused(ErrorCode::NoAccess))));
        mac.desk.restart(Ends::Killed);
        mac.tidies();
        assert_eq!(mac.disk().get("/w/theirs/x").as_deref(), Some(&b"theirs"[..]));
    }
}

#[test]
fn a_name_is_not_ownership_of_a_download() {
    for interrupted in [true, false] {
        let mut mac = Mac::with_offer(&Published::new(NEW));
        assert_eq!(mac.says(UpdateDownload {}), [Done]);
        let super::super::Stage::Downloading(to) = mac.attempt().stage else { panic!() };
        let mine = to.staged.path().join("mine");
        if interrupted {
            mac.desk.works("Reserves");
            mac.disk().delete(to.staged.path());
        }
        mac.disk().put(&mine, "mine");
        if interrupted {
            mac.desk.restart(Ends::Killed);
        } else {
            mac.desk.works("Reserves");
            assert_eq!(mac.state(), UpdateState::Failed);
        }
        mac.tidies();
        assert_eq!(mac.disk().get(mine), Some(b"mine".to_vec()));
    }
}

#[test]
fn a_full_store_doesnt_strand_the_download() {
    let it = Published::new(NEW);
    let mut mac = Mac::with_offer(&it);
    mac.tidies();
    mac.downloads();
    mac.prepares(&it, None);
    mac.full_during("Gets");
    assert_eq!(mac.applications().len(), 2, "the copy completed");
    mac.space_returns();
    assert_eq!(mac.state(), UpdateState::Failed);
    mac.has_only_the_old_one();
    mac.gets(&it, None);
    assert_eq!(mac.state(), UpdateState::Ready);
}
