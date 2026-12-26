//! What was typed is there after whatever happens, and nothing is written over a text that nobody saw.

use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use deckhand_protocol::{
    command::files::{CompareWith, DiskState, DocCompare, DocKeep, DocRecover, DocRecoverReply, DocReload, DocSave, DocSaveReply, DocStateReply, RecoverAction},
    stream::Streamed,
    text::Wall,
    view::{RecoverableRow, Recovery},
};
use proptest::{prelude::*, test_runner::TestRunner};

use super::{
    super::{
        Kept, are_kept,
        disk::{NOTHING, has, hash_of},
        hurry,
        journal::{HEAD_BYTES, Head, folder},
        takes_over,
    },
    *,
};
use crate::{
    engine::testing::disk::Steps,
    limits::{COPIES_BYTES_MAX, COPY_BYTES_MAX, COPY_WAIT},
    workspace,
};

/// Where this machine's own disk is used, and nothing with a made-up one.
fn root(desk: &Desk) -> Option<PathBuf> {
    desk.there.0.borrow().machine.as_ref().map(|(root, _)| root.clone())
}
fn site(desk: &Desk, name: &str) -> Place {
    let of = |root: PathBuf| Place::new(root.join(&path(name)[1..]).to_str().unwrap()).unwrap();
    root(desk).map_or_else(|| place(name), of)
}
/// What each of our own copies says, whoever has it.
fn on_drive(desk: &Desk) -> Vec<(Head, String)> {
    let at = folder(desk.model());
    let all: Vec<(PathBuf, Vec<u8>)> = if root(desk).is_some() {
        let all = std::fs::read_dir(at.path()).into_iter().flatten().map(|entry| entry.unwrap().path());
        all.map(|path| (path.clone(), std::fs::read(path).unwrap())).collect()
    } else {
        desk.there.0.borrow().files.all().into_iter().map(|(path, _, text)| (path, text)).collect()
    };
    let is_whole = |path: &Path| path.extension().is_some_and(|end| end == "txt");
    let copies = all.into_iter().filter(|(path, _)| path.parent() == Some(at.path()) && is_whole(path));
    let read = |bytes: Vec<u8>| {
        let line = bytes.iter().position(|byte| *byte == b'\n').unwrap();
        (serde_json::from_slice(&bytes[..line]).unwrap(), String::from_utf8(bytes[line + 1..].to_vec()).unwrap())
    };
    copies.map(|(_, bytes)| read(bytes)).collect()
}
fn texts(desk: &Desk) -> BTreeSet<String> {
    on_drive(desk).into_iter().map(|(_, text)| text).collect()
}
fn set(texts: &[&str]) -> BTreeSet<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}
/// All that workers have to do for documents, until there is nothing more. `false`: the core was killed.
fn all_work(desk: &mut Desk) -> bool {
    let cores = desk.cores();
    for _ in 0..200 {
        desk.later(Duration::ZERO);
        let Some(job) = ["Scans", "LooksBeside", "Keeps", "Clears", "Save", "LooksAgain", "Reads", "Fetches", "Discards"].into_iter().find(|job| desk.is_at_work(job)) else { return true };
        desk.works(job);
        if desk.cores() != cores {
            return false;
        }
    }
    panic!("there is always more to do");
}
fn later(desk: &mut Desk, ms: u64) {
    desk.later(Duration::from_millis(ms));
}
fn hint(desk: &mut Desk) {
    let folder = site(desk, "a.md").folder().unwrap();
    desk.does(|cx| cx.tell(workspace::News::OnDisk(vec![folder])));
}
fn file(desk: &Desk) -> Option<String> {
    let at = site(desk, "a.md");
    let bytes = if root(desk).is_some() { std::fs::read(at.path()).ok() } else { desk.there.0.borrow().files.get(at.path()) };
    bytes.map(|text| String::from_utf8(text).unwrap())
}
fn put(desk: &Desk, text: &str) {
    let at = site(desk, "a.md");
    if root(desk).is_some() { std::fs::write(at.path(), text).unwrap() } else { desk.there.0.borrow().files.put(at.path(), text) }
}
fn deletes(desk: &Desk) {
    let at = site(desk, "a.md");
    if root(desk).is_some() { std::fs::remove_file(at.path()).unwrap() } else { desk.there.0.borrow().files.delete(at.path()) }
}
fn steps(desk: &Desk) -> Steps {
    let world = desk.there.0.borrow();
    world.machine.as_ref().map_or_else(|| world.files.steps().clone(), |(_, steps)| steps.clone())
}
fn on_disk_now(desk: &Desk, doc: DocId) -> DiskState {
    desk.model().docs.doc(doc).unwrap().state()
}
fn is_unsaved(desk: &Desk) -> bool {
    desk.model().docs.unsaved().next().is_some()
}
/// What it comes to, once all is done that it waits for.
fn comes_to(desk: &mut Desk, who: &mut Someone, command: impl Into<Command>) -> Result<Final, ErrorCode> {
    desk.asks(who, command);
    all_work(desk);
    let answer = desk.hears_until(who, is_final).into_iter().rfind(is_final).expect("an answer");
    match answer.clone() {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Ok(it) }), .. }) | CoreMessage::Finished(Finished { answer: Final::Ok(it), .. }) => Ok(Final::Ok(it)),
        _ => Err(is_refused(Heard::of(answer))),
    }
}
fn saves(desk: &mut Desk, page: &mut Page, replacing: Option<deckhand_protocol::command::files::OnDisk>) -> Result<DocSaveReply, ErrorCode> {
    let rev = desk.model().docs.doc(page.doc).unwrap().rev;
    comes_to(desk, &mut page.who, DocSave { doc: page.doc, rev, replacing }).map(|answer| answer.read::<DocSave>().unwrap())
}
fn offered(desk: &mut Desk, who: &mut Someone) -> Vec<(String, RecoverableRow)> {
    desk.watch(who, &[ViewName::Recoverable]);
    who.views.views().recoverable.iter().flat_map(|table| table.0.clone()).collect()
}
fn recovers(desk: &mut Desk, who: &mut Someone, copy: &str, action: RecoverAction) -> Result<DocRecoverReply, ErrorCode> {
    comes_to(desk, who, DocRecover { copy: copy.into(), action }).map(|answer| answer.read::<DocRecover>().unwrap())
}
fn said(desk: &mut Desk, who: &Someone, text: Option<&Streamed>) -> Option<String> {
    text.map(|text| String::from_utf8(desk.bytes(who.link, text)).unwrap())
}
/// Typed at the beginning, without a client.
fn types(desk: &mut Desk, doc: DocId, text: &str) {
    writes(desk, doc, 9, 1, |_| one(0, 0, text));
}
/// The file has `text`, `my ` is typed before that and kept, and the core is killed. Then whoever is at the window.
fn after_a_crash() -> (Desk, Someone) {
    let mut desk = desk_with("a.md", "text");
    let page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    later(&mut desk, 500);
    all_work(&mut desk);
    desk.restart(Ends::Killed);
    let who = begins(&mut desk);
    (desk, who)
}
fn begins(desk: &mut Desk) -> Someone {
    let folder = site(desk, "a.md").folder().unwrap();
    desk.does(|cx| {
        cx.model.workspace.allow(folder.clone(), true, false);
        cx.show_folder(&folder);
    });
    all_work(desk);
    desk.window()
}

// ---- the promise

#[test]
fn what_was_typed_is_on_the_drive_soon_and_is_there_after_a_crash() {
    let mut desk = desk_with("a.md", "text");
    all_work(&mut desk);
    let page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    later(&mut desk, 499);
    assert!(!desk.is_at_work("Keeps") && are_kept(desk.model()) == Kept::NotYet);
    later(&mut desk, 1);
    let data = desk.model().engine.data().path().to_owned();
    desk.works("Keeps");
    assert_eq!((are_kept(desk.model()), texts(&desk)), (Kept::All, set(&["my text"])));
    let lines = desk.there.0.borrow().files.tree(&data);
    assert!(lines.contains(&"v2/recovery/ 700".into()) && lines.iter().any(|line| line.starts_with("v2/recovery/") && line.contains(".txt 600: ")), "only the user reads it: {lines:?}");
    assert_eq!(desk.there.0.borrow().files.unsynced(&data), Vec::<PathBuf>::new(), "a power cut takes nothing of it");

    // While somebody goes on typing it doesn't wait for quiet.
    for _ in 0..7 {
        types(&mut desk, page.doc, "x");
        later(&mut desk, 200);
        assert!(!desk.is_at_work("Keeps"));
    }
    types(&mut desk, page.doc, "x");
    later(&mut desk, 100);
    desk.works("Keeps");
    assert_eq!(texts(&desk), set(&["my text", "xxxxxxxxmy text"]), "the one before goes only now");
    all_work(&mut desk);
    assert_eq!(texts(&desk), set(&["xxxxxxxxmy text"]));

    for how in [Ends::Killed, Ends::PowerCut] {
        desk.restart(how);
        let mut who = begins(&mut desk);
        let [(copy, row)] = &offered(&mut desk, &mut who)[..] else { panic!("one is offered") };
        assert_eq!((row.path.clone(), row.bytes, row.diverged, row.missing, row.drawn), (FileArg::new(path("a.md")).unwrap(), count(15), false, false, false));
        let reply = recovers(&mut desk, &mut who, copy, RecoverAction::Restore).unwrap();
        let doc = reply.doc.unwrap();
        assert_eq!((text(&desk, doc).as_str(), reply.diverged, file(&desk).as_deref(), is_unsaved(&desk)), ("xxxxxxxxmy text", Some(false), Some("text"), true));
        assert_eq!((offered(&mut desk, &mut who).len(), texts(&desk)), (0, set(&["xxxxxxxxmy text"])), "it is there until the next one is");
        // (that one ends right here the first time)
        later(&mut desk, 500);
    }
}

/// Whoever wants to end this core knows whether anything would be lost, and unsaved text alone holds no core up.
#[test]
pub(crate) fn what_isnt_kept_says_why_and_holds_the_core_up() {
    let recovery = |desk: &Desk, who: &Someone| {
        let docs = crate::docs::docs(&See { model: desk.model(), who: &desk.caller(who).unwrap(), client: None }).unwrap();
        docs.0.into_values().next().unwrap().recovery
    };
    for (name, start, typed, says) in [
        ("a.md", "text".to_owned(), "my ".to_owned(), Recovery::Kept),
        (".env", "A=1".to_owned(), "B=2 ".to_owned(), Recovery::Sensitive),
        ("a.md", "x".repeat(COPY_BYTES_MAX), "one more".to_owned(), Recovery::TooLarge),
        ("a.md", "text".to_owned(), "x".to_owned(), Recovery::NoRoom),
    ] {
        let mut desk = desk_with(name, &start);
        all_work(&mut desk);
        if says == Recovery::NoRoom {
            let one = "y".repeat(COPY_BYTES_MAX - 1000);
            let fit = COPIES_BYTES_MAX as usize / COPY_BYTES_MAX - 1;
            for n in 0..=fit {
                desk.does(|cx| assert_eq!(takes_over(cx, place(&format!("{n}.md")), &format!("{n}{one}"), NOTHING, Wall::at(0)).is_ok(), n < fit));
                all_work(&mut desk);
            }
            let left = COPIES_BYTES_MAX - desk.model().docs.copies_bytes() - HEAD_BYTES;
            desk.does(|cx| takes_over(cx, place("last.md"), &"z".repeat(left as usize), NOTHING, Wall::at(0)).unwrap());
            all_work(&mut desk);
        }
        let page = Page::window(&mut desk, name);
        types(&mut desk, page.doc, &typed);
        later(&mut desk, 500);
        all_work(&mut desk);
        assert_eq!(recovery(&desk, &page.who), says);
        let is_kept = says == Recovery::Kept;
        assert_eq!(matches!(are_kept(desk.model()), Kept::All), is_kept);
        assert_eq!(matches!(are_kept(desk.model()), Kept::Never(doc, _) if doc == page.doc), !is_kept, "{says:?}");
        assert_eq!(on_drive(&desk).iter().any(|(head, _)| head.path == place(name)), is_kept);
        desk.leaves(&page.who);
        for _ in 0..8 {
            desk.later(REST / 4);
            all_work(&mut desk);
        }
        assert_eq!(desk.core.ending().is_some(), is_kept, "{says:?}");
    }
}

#[test]
fn whoever_is_in_a_hurry_waits_for_no_quiet() {
    let mut desk = desk_with("a.md", "text");
    let page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    desk.does(hurry);
    desk.works("Keeps");
    assert_eq!((are_kept(desk.model()), texts(&desk)), (Kept::All, set(&["my text"])));
    // The last one who had it open leaves it.
    types(&mut desk, page.doc, "x");
    desk.leaves(&page.who);
    later(&mut desk, 0);
    desk.works("Keeps");
    assert_eq!(texts(&desk), set(&["my text", "xmy text"]));
}

#[test]
fn a_full_disk_leaves_the_copy_that_is_there() {
    let mut failed = 0;
    for after in 0.. {
        let mut desk = desk_with("a.md", "text");
        let page = Page::window(&mut desk, "a.md");
        types(&mut desk, page.doc, "my ");
        later(&mut desk, 500);
        all_work(&mut desk);
        types(&mut desk, page.doc, "x");
        later(&mut desk, 500);
        let files = desk.there.0.borrow().files.clone();
        files.fails(after, 1000);
        desk.works("Keeps");
        let is_well = files.is_well();
        assert!(texts(&desk).contains(if is_well { "xmy text" } else { "my text" }), "{after}: {:?}", texts(&desk));
        assert_eq!(are_kept(desk.model()) == Kept::All, is_well);
        // It tries again by itself.
        later(&mut desk, 5000);
        all_work(&mut desk);
        assert_eq!((are_kept(desk.model()), texts(&desk).contains("xmy text")), (Kept::All, true));
        if is_well {
            break;
        }
        failed += 1;
    }
    assert!(failed > 3, "{failed}");
}

#[test]
fn two_crashes_keep_both_copies() {
    let (mut desk, who) = after_a_crash();
    drop(who);
    let page = Page::window(&mut desk, "a.md");
    assert_eq!(page.copy, "text", "nothing is brought back by itself");
    types(&mut desk, page.doc, "other ");
    later(&mut desk, 500);
    all_work(&mut desk);
    desk.restart(Ends::Killed);
    let mut who = begins(&mut desk);
    assert_eq!((offered(&mut desk, &mut who).len(), texts(&desk)), (2, set(&["my text", "other text"])));
    // Opening, editing and saving takes none of them away.
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "third ");
    saves(&mut desk, &mut page, None).unwrap();
    later(&mut desk, 5000);
    all_work(&mut desk);
    assert_eq!((texts(&desk), file(&desk).as_deref()), (set(&["my text", "other text"]), Some("third text")));
}

/// Whatever a drive makes of a file in a power cut: what is broken isn't offered, and takes nothing else with it.
#[test]
fn a_broken_copy_leaves_the_others_alone() {
    let (mut desk, _) = after_a_crash();
    let files = desk.there.0.borrow().files.clone();
    let at = folder(desk.model());
    let (whole, _, text) = files.all().into_iter().find(|(path, ..)| path.parent() == Some(at.path()) && path.extension().is_some()).unwrap();
    let name = whole.file_stem().unwrap().to_str().unwrap().to_owned();
    let next = String::from_utf8(text).unwrap().replace("\"instead_of\":null", &format!("\"instead_of\":\"{name}\""));
    for cut in [0, 1, next.len() / 2, next.len() - 1] {
        files.put(at.path().join(format!("{cut}.txt")), &next[..cut]);
    }
    desk.restart(Ends::PowerCut);
    let mut who = begins(&mut desk);
    assert_eq!(offered(&mut desk, &mut who).into_iter().map(|(copy, _)| copy).collect::<Vec<_>>(), [name]);
}

/// The next one is there, and the one before isn't gone yet: that is one text, and not two.
#[test]
fn a_core_that_ends_between_two_copies_offers_the_last() {
    let mut desk = desk_with("a.md", "text");
    let page = Page::window(&mut desk, "a.md");
    for text in ["my ", "x"] {
        types(&mut desk, page.doc, text);
        later(&mut desk, 500);
        desk.works("Keeps");
    }
    assert_eq!(texts(&desk).len(), 2);
    desk.restart(Ends::Killed);
    let mut who = begins(&mut desk);
    assert_eq!((offered(&mut desk, &mut who).len(), texts(&desk)), (1, set(&["xmy text"])));
}

// ---- what is offered

#[test]
pub(crate) fn what_becomes_of_a_copy_says_its_file() {
    type Does = fn(&mut Desk);
    let elsewhere: Does = |desk| desk.there.0.borrow().files.rename(format!("{HOME}/site"), "/w/elsewhere");
    type Says = Option<(bool, bool)>;
    let cases: [(&str, Does, Says); 6] = [
        ("as it was", |_| {}, Some((false, false))),
        ("another text", |desk| put(desk, "theirs"), Some((true, false))),
        ("the same text", |desk| put(desk, "my text"), None),
        ("gone", |desk| desk.there.0.borrow().files.delete(path("a.md")), Some((false, true))),
        ("gone with its folder", elsewhere, Some((false, true))),
        ("it can't be read", |desk| desk.there.0.borrow().files.mode(path("a.md"), 0), Some((true, false))),
    ];
    for (name, does, says) in cases {
        for days in [0, 15] {
            let (mut desk, who) = after_a_crash();
            drop(who);
            does(&mut desk);
            desk.later(COPY_WAIT / 14 * days);
            desk.restart(Ends::PowerCut);
            let mut who = begins(&mut desk);
            all_work(&mut desk);
            let is_forgotten = name == "gone" && days == 15;
            let rows: Vec<_> = offered(&mut desk, &mut who).into_iter().map(|(_, row)| (row.diverged, row.missing)).collect();
            assert_eq!(rows, says.filter(|_| !is_forgotten).into_iter().collect::<Vec<_>>(), "{name}, {days} days");
            assert_eq!(texts(&desk).len(), usize::from(says.is_some() && !is_forgotten), "{name}, {days} days");
        }
    }
}

#[test]
fn to_bring_a_text_back_is_no_permission_to_write_over_the_file() {
    for is_open_already in [false, true] {
        let (mut desk, mut who) = after_a_crash();
        put(&desk, "theirs");
        if is_open_already {
            assert_eq!(Page::browser(&mut desk, "a.md").copy, "theirs");
        }
        let copy = offered(&mut desk, &mut who)[0].0.clone();
        let both = recovers(&mut desk, &mut who, &copy, RecoverAction::Compare).unwrap();
        assert_eq!((both.diverged, both.missing, both.doc), (Some(true), Some(false), None));
        assert_eq!((said(&mut desk, &who, both.text.as_ref()).as_deref(), said(&mut desk, &who, both.disk.as_ref()).as_deref()), (Some("my text"), Some("theirs")));
        let reply = recovers(&mut desk, &mut who, &copy, RecoverAction::Restore).unwrap();
        assert_eq!((reply.diverged, on_disk_now(&desk, reply.doc.unwrap())), (Some(true), DiskState::Changed));
        let mut page = Page::of(&mut desk, who, DocTarget::Doc(DocOfId { doc: reply.doc.unwrap(), for_tab: None }));
        assert_eq!((saves(&mut desk, &mut page, None), page.copy.as_str(), file(&desk).as_deref()), (Err(ErrorCode::Conflict), "my text", Some("theirs")));
        let undone = comes_to(&mut desk, &mut page.who, DocUndo { doc: page.doc }).unwrap();
        assert_eq!((undone.read::<DocUndo>().unwrap().rev, text(&desk, page.doc).as_str()), (count(2), "theirs"));
    }
}

#[test]
fn a_text_comes_back_only_where_nothing_is_lost_by_it() {
    let (mut desk, mut who) = after_a_crash();
    let copy = offered(&mut desk, &mut who)[0].0.clone();
    desk.there.0.borrow().files.delete(path("a.md"));
    assert_eq!(recovers(&mut desk, &mut who, &copy, RecoverAction::Restore), Err(ErrorCode::NotFound));
    let compared = recovers(&mut desk, &mut who, &copy, RecoverAction::Compare).unwrap();
    assert_eq!((said(&mut desk, &who, compared.text.as_ref()).as_deref(), compared.missing, compared.disk), (Some("my text"), Some(true), None));
    put(&desk, "text");
    let target = by_path(&desk, &who, &place("a.md"));
    let page = Page::of(&mut desk, who, target);
    let (doc, mut who) = (page.doc, page.who);
    types(&mut desk, doc, "x");
    assert_eq!(recovers(&mut desk, &mut who, &copy, RecoverAction::Restore), Err(ErrorCode::UnsavedChanges));
    assert_eq!((text(&desk, doc).as_str(), offered(&mut desk, &mut who).len()), ("xtext", 1));
    recovers(&mut desk, &mut who, &copy, RecoverAction::Discard).unwrap();
    assert_eq!((offered(&mut desk, &mut who).len(), recovers(&mut desk, &mut who, &copy, RecoverAction::Discard)), (0, Err(ErrorCode::NotFound)));
}

/// What a save put aside right before its core was killed is another program's text, and only there.
#[test]
fn a_text_that_a_save_left_beside_the_file_is_offered() {
    let mut desk = desk_with("a.md", "text");
    let beside = path(".a.md.deckhand-0123456789abcdef.tmp");
    for (at, text) in [(beside.clone(), "theirs"), (path(".a.md.deckhand-0000000000000001.tmp"), "text"), (path(".b.md.deckhand-0123456789abcdef.tmp"), "of another")] {
        desk.there.0.borrow().files.put(at, text);
    }
    all_work(&mut desk);
    let mut page = Page::window(&mut desk, "a.md");
    let rows = offered(&mut desk, &mut page.who);
    assert_eq!(rows.iter().map(|(_, row)| (row.bytes, row.diverged)).collect::<Vec<_>>(), [(count(6), true)]);
    let compared = comes_to(&mut desk, &mut page.who, DocCompare { doc: page.doc, with: CompareWith::Recovery }).unwrap().read::<DocCompare>().unwrap();
    assert_eq!((said(&mut desk, &page.who, Some(&compared.text)).as_deref(), compared.rev), (Some("theirs"), count(0)));
    recovers(&mut desk, &mut page.who, &rows[0].0, RecoverAction::Restore).unwrap();
    assert!(desk.there.0.borrow().files.get(&beside).is_some(), "the drive doesn't have the next one yet");
    later(&mut desk, 500);
    all_work(&mut desk);
    assert_eq!((texts(&desk), desk.there.0.borrow().files.get(&beside)), (set(&["theirs"]), None));
}

/// Neither text is lost if somebody opens the file, or types in it, while the copy is being read.
#[test]
fn what_happens_while_a_copy_is_read_loses_neither_text() {
    for (does, comes) in [("nothing", None), ("opens", None), ("types", Some(ErrorCode::UnsavedChanges)), ("saves", None)] {
        let (mut desk, mut who) = after_a_crash();
        let copy = offered(&mut desk, &mut who)[0].0.clone();
        desk.asks(&mut who, DocRecover { copy: copy.clone(), action: RecoverAction::Restore });
        if does != "nothing" {
            let mut browser = Page::browser(&mut desk, "a.md");
            if does != "opens" {
                types(&mut desk, browser.doc, "theirs ");
            }
            if does == "saves" {
                desk.asks(&mut browser.who, DocSave { doc: browser.doc, rev: count(1), replacing: None });
                desk.works("Save");
            }
        }
        all_work(&mut desk);
        let last = desk.hears_until(&mut who, is_final).into_iter().rfind(is_final).unwrap();
        let doc = desk.model().docs.open.iter().map(|(id, _)| *id).next().unwrap();
        if let Some(code) = comes {
            assert_eq!((is_refused(Heard::of(last)), text(&desk, doc).as_str(), offered(&mut desk, &mut who).len()), (code, "theirs text", 1), "{does}");
            continue;
        }
        let was_saved = does == "saves";
        assert_eq!(text(&desk, doc), "my text", "{does}");
        assert_eq!((file(&desk).as_deref(), on_disk_now(&desk, doc) == DiskState::Changed), (Some(if was_saved { "theirs text" } else { "text" }), was_saved), "{does}: it is no permission");
        assert!(texts(&desk).contains("my text"));
    }
}

/// Whoever asks while a copy is being written, and the text is another one by then, isn't told that all is kept.
#[test]
fn a_copy_that_is_being_written_is_none_yet() {
    let mut desk = desk_with("a.md", "text");
    let page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    later(&mut desk, 500);
    assert!(desk.is_at_work("Keeps") && are_kept(desk.model()) == Kept::NotYet);
    types(&mut desk, page.doc, "x");
    desk.works("Keeps");
    assert_eq!((are_kept(desk.model()), texts(&desk)), (Kept::NotYet, set(&["my text"])));
    desk.does(hurry);
    assert_eq!(are_kept(desk.model()), Kept::NotYet);
    desk.works("Keeps");
    assert_eq!((are_kept(desk.model()), texts(&desk).contains("xmy text")), (Kept::All, true));
}

// ---- saving

#[test]
fn nothing_is_written_over_a_text_that_nobody_saw() {
    let mut desk = desk_with("a.md", "text");
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    put(&desk, "theirs");
    for _ in 0..3 {
        assert_eq!((saves(&mut desk, &mut page, None), file(&desk).as_deref()), (Err(ErrorCode::Conflict), Some("theirs")));
        assert_eq!(on_disk_now(&desk, page.doc), DiskState::Changed);
    }
    // What somebody saw isn't there any more.
    let seen = has(hash_of(b"theirs"));
    put(&desk, "newer");
    assert_eq!((saves(&mut desk, &mut page, Some(seen)), file(&desk).as_deref()), (Err(ErrorCode::Conflict), Some("newer")));
    let compared = comes_to(&mut desk, &mut page.who, DocCompare { doc: page.doc, with: CompareWith::Disk }).unwrap().read::<DocCompare>().unwrap();
    assert_eq!(said(&mut desk, &page.who, Some(&compared.text)).as_deref(), Some("newer"));
    let saved = saves(&mut desk, &mut page, Some(has(hash_of(b"newer")))).unwrap();
    assert_eq!((saved, file(&desk).as_deref()), (DocSaveReply { saved: count(1), disk: hash_of(b"my text") }, Some("my text")));
    // One that is gone isn't made anew by itself.
    types(&mut desk, page.doc, "x");
    desk.there.0.borrow().files.delete(path("a.md"));
    assert_eq!((saves(&mut desk, &mut page, None), file(&desk), on_disk_now(&desk, page.doc)), (Err(ErrorCode::Conflict), None, DiskState::Missing));
    saves(&mut desk, &mut page, Some(NOTHING)).unwrap();
    assert_eq!((file(&desk).as_deref(), on_disk_now(&desk, page.doc)), (Some("xmy text"), DiskState::Same));
}

#[test]
fn a_save_that_ends_says_only_what_became_of_its_own_revision() {
    let mut desk = desk_with("a.md", "text");
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "a ");
    desk.asks(&mut page.who, DocSave { doc: page.doc, rev: count(1), replacing: None });
    types(&mut desk, page.doc, "b ");
    desk.works("Save");
    assert_eq!((file(&desk).as_deref(), is_unsaved(&desk)), (Some("a text"), true));
    later(&mut desk, 500);
    all_work(&mut desk);
    desk.hears(&mut page.who);
    let copies = on_drive(&desk);
    assert_eq!((copies[0].0.base.clone(), copies[0].1.as_str(), copies.len()), (has(hash_of(b"a text")), "b a text", 1));
    assert_eq!(comes_to(&mut desk, &mut page.who, DocSave { doc: page.doc, rev: count(1), replacing: None }), Err(ErrorCode::Stale));
    saves(&mut desk, &mut page, None).unwrap();
    all_work(&mut desk);
    assert_eq!((file(&desk).as_deref(), is_unsaved(&desk), texts(&desk).len()), (Some("b a text"), false, 0));
}

/// A disk that can't promise to keep a text: its copy stays, also when the document is closed.
#[test]
fn what_a_power_cut_could_still_take_keeps_its_copy() {
    for is_quick in [false, true] {
        let mut desk = desk_with("a.md", "text");
        let mut page = Page::window(&mut desk, "a.md");
        types(&mut desk, page.doc, "my ");
        desk.there.0.borrow().files.mode(path(""), 0o300);
        desk.asks(&mut page.who, DocSave { doc: page.doc, rev: count(1), replacing: None });
        desk.works("Save");
        if !is_quick {
            later(&mut desk, 500);
            all_work(&mut desk);
        }
        assert!(!is_unsaved(&desk));
        desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: None });
        all_work(&mut desk);
        assert_eq!((is_open(&desk, page.doc), texts(&desk)), (false, set(&["my text"])));
        page.reads(&mut desk);
        let size = desk.there.0.borrow().files.all().into_iter().find(|(path, ..)| path.extension().is_some_and(|end| end == "txt")).unwrap().1.size;
        assert_eq!((desk.model().docs.copies_bytes(), offered(&mut desk, &mut page.who).len()), (size, 0), "it counts, and isn't offered");
        // The file is still what it was: so it isn't offered, and goes only once the machine was started anew.
        desk.restart(Ends::Killed);
        let mut who = begins(&mut desk);
        assert_eq!((offered(&mut desk, &mut who).len(), texts(&desk).len()), (0, 1));
        desk.restart(Ends::PowerCut);
        begins(&mut desk);
        assert_eq!(texts(&desk).len(), 0);
    }
}

/// Of v1's `doc_credentials_never_journaled_nor_written`: the file is a link to somewhere else by now.
#[test]
fn a_save_goes_through_no_link_that_wasnt_there() {
    let mut desk = desk_with("a.md", "text");
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    let files = desk.there.0.borrow().files.clone();
    let sign_in = format!("{HOME}/.codex/auth.json");
    files.put(&sign_in, "text");
    files.delete(path("a.md"));
    files.link(path("a.md"), &sign_in);
    for replacing in [None, Some(NOTHING), Some(has(hash_of(b"text")))] {
        assert!(saves(&mut desk, &mut page, replacing).is_err());
        assert_eq!((files.get(&sign_in).as_deref(), is_unsaved(&desk)), (Some(&b"text"[..]), true));
    }
    // The same for a file that anybody may write: the first time nobody knew.
    files.delete(path("a.md"));
    files.put("/w/other.md", "text");
    files.link(path("a.md"), "/w/other.md");
    assert_eq!((saves(&mut desk, &mut page, Some(has(hash_of(b"text")))), files.get("/w/other.md").as_deref()), (Err(ErrorCode::Conflict), Some(&b"text"[..])));
}

/// Of v1's `doc_save_is_atomic` and `doc_save_refuses_newer_and_read_only_files`.
#[test]
fn a_save_keeps_the_files_permissions_and_refuses_one_that_is_read_only() {
    let mut desk = desk_with("a.md", "text");
    let files = desk.there.0.borrow().files.clone();
    files.mode(path("a.md"), 0o751);
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "my ");
    saves(&mut desk, &mut page, None).unwrap();
    assert_eq!(files.tree(path("")), ["a.md 751: my text"]);
    files.mode(path("a.md"), 0o444);
    types(&mut desk, page.doc, "x");
    assert_eq!((saves(&mut desk, &mut page, None), file(&desk).as_deref(), is_unsaved(&desk)), (Err(ErrorCode::NoAccess), Some("my text"), true));
}

#[test]
fn a_rule_of_somebody_else_keeps_a_text_out_of_its_file() {
    let mut desk = desk_with("no-tabs.md", "text");
    let mut page = Page::window(&mut desk, "no-tabs.md");
    types(&mut desk, page.doc, "\t");
    assert_eq!((saves(&mut desk, &mut page, None), is_unsaved(&desk)), (Err(ErrorCode::BadArguments), true));
}

// ---- following the file

#[test]
fn a_document_follows_its_file_until_somebody_types() {
    let mut desk = desk_with("a.md", "text");
    let mut page = Page::window(&mut desk, "a.md");
    assert!(desk.there.0.borrow().watched.contains(&place("a.md").folder().unwrap()));
    put(&desk, "text of theirs");
    hint(&mut desk);
    all_work(&mut desk);
    page.reads(&mut desk);
    assert_eq!((page.copy.as_str(), page.saved, page.rev, is_unsaved(&desk)), ("text of theirs", Some(count(1)), count(1), false));
    // What couldn't be looked at isn't gone, and what is gone takes no text along.
    let files = desk.there.0.borrow().files.clone();
    files.fails(0, 1000);
    hint(&mut desk);
    all_work(&mut desk);
    files.is_well();
    assert_eq!(on_disk_now(&desk, page.doc), DiskState::Same);
    files.delete(path("a.md"));
    hint(&mut desk);
    all_work(&mut desk);
    assert_eq!((on_disk_now(&desk, page.doc), text(&desk, page.doc).as_str(), is_unsaved(&desk)), (DiskState::Missing, "text of theirs", false));
    put(&desk, "text of theirs");
    hint(&mut desk);
    all_work(&mut desk);
    assert_eq!(on_disk_now(&desk, page.doc), DiskState::Same);

    types(&mut desk, page.doc, "my ");
    put(&desk, "newer");
    hint(&mut desk);
    all_work(&mut desk);
    page.reads(&mut desk);
    assert_eq!((page.copy.as_str(), on_disk_now(&desk, page.doc), file(&desk).as_deref()), ("my text of theirs", DiskState::Changed, Some("newer")));
    let reload = |losing| DocReload { doc: page.doc, losing };
    assert_eq!(comes_to(&mut desk, &mut page.who, reload(None)), Err(ErrorCode::UnsavedChanges));
    assert_eq!(comes_to(&mut desk, &mut page.who, reload(Some(count(1)))), Err(ErrorCode::UnsavedChanges));
    comes_to(&mut desk, &mut page.who, reload(Some(count(2)))).unwrap();
    assert_eq!((text(&desk, page.doc).as_str(), is_unsaved(&desk), on_disk_now(&desk, page.doc)), ("newer", false, DiskState::Same));
    // It can be taken back.
    comes_to(&mut desk, &mut page.who, DocUndo { doc: page.doc }).unwrap();
    assert_eq!((text(&desk, page.doc).as_str(), is_unsaved(&desk)), ("my text of theirs", true));
}

/// v1's `doc_disk_text_not_applied_is_never_clean`.
#[test]
fn a_text_that_cant_be_taken_leaves_the_document_as_it_is() {
    for bytes in [&b"a line in Latin-1: caf\xe9 au lait\r\n"[..], b"\x7fELF\0\0\x01"] {
        let mut desk = desk_with("a.md", "text");
        let mut page = Page::window(&mut desk, "a.md");
        desk.there.0.borrow().files.put(path("a.md"), bytes);
        hint(&mut desk);
        all_work(&mut desk);
        let reload = DocReload { doc: page.doc, losing: None };
        assert_eq!(comes_to(&mut desk, &mut page.who, reload), Err(ErrorCode::NotReadable));
        assert_eq!((text(&desk, page.doc).as_str(), on_disk_now(&desk, page.doc)), ("text", DiskState::Changed));
        types(&mut desk, page.doc, "my ");
        assert_eq!(saves(&mut desk, &mut page, None), Err(ErrorCode::Conflict));
        assert_eq!(desk.there.0.borrow().files.get(path("a.md")).as_deref(), Some(bytes));
    }
}

/// Only the user has to do with what a crash left, and nobody saves what they may not write.
#[test]
fn an_agent_gets_at_no_copy_and_at_no_file_far_away() {
    let (mut desk, mut who) = after_a_crash();
    let copy = offered(&mut desk, &mut who)[0].0.clone();
    let mut far = agent(&mut desk, 1);
    for action in [RecoverAction::Compare, RecoverAction::Restore, RecoverAction::Discard] {
        assert_eq!(recovers(&mut desk, &mut far, &copy, action), Err(ErrorCode::UserOnly));
    }
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::OwnSession)));
    let target = by_path(&desk, &who, &place("a.md"));
    let page = Page::of(&mut desk, who, target);
    types(&mut desk, page.doc, "my ");
    let code = comes_to(&mut desk, &mut far, DocSave { doc: page.doc, rev: count(1), replacing: None }).unwrap_err();
    assert!(matches!(code, ErrorCode::OutOfReach | ErrorCode::NotPermitted), "{code:?}");
    assert_eq!((file(&desk).as_deref(), texts(&desk)), (Some("text"), set(&["my text"])));
}

#[test]
fn whoever_keeps_their_text_has_seen_the_other_one() {
    let mut desk = desk_with("a.md", "text");
    let mut page = Page::window(&mut desk, "a.md");
    assert_eq!(comes_to(&mut desk, &mut page.who, DocKeep { doc: page.doc }), Err(ErrorCode::NotNow));
    types(&mut desk, page.doc, "my ");
    put(&desk, "theirs");
    hint(&mut desk);
    all_work(&mut desk);
    comes_to(&mut desk, &mut page.who, DocKeep { doc: page.doc }).unwrap();
    put(&desk, "newer");
    assert_eq!((saves(&mut desk, &mut page, None), file(&desk).as_deref()), (Err(ErrorCode::Conflict), Some("newer")), "they saw another one");
    comes_to(&mut desk, &mut page.who, DocKeep { doc: page.doc }).unwrap();
    saves(&mut desk, &mut page, None).unwrap();
    assert_eq!(file(&desk).as_deref(), Some("my text"));
}

#[test]
fn a_file_with_two_names_is_one_document() {
    let mut desk = desk_with("a.md", "text");
    desk.there.0.borrow().files.link(path("b.md"), path("a.md"));
    let page = Page::window(&mut desk, "a.md");
    let mut other = Page::browser(&mut desk, "b.md");
    assert_eq!((other.doc, desk.model().docs.open.len()), (page.doc, 1));
    types(&mut desk, page.doc, "my ");
    saves(&mut desk, &mut other, None).unwrap();
    assert_eq!((file(&desk).as_deref(), desk.there.0.borrow().files.itself(path("b.md")).is_some()), (Some("my text"), true));
}

#[test]
fn the_state_of_a_document_is_told() {
    let mut desk = desk_with("a.rs", "one\ntwo");
    let mut page = Page::window(&mut desk, "a.rs");
    types(&mut desk, page.doc, "x");
    let mut agent = agent(&mut desk, 1);
    let target = by_path(&desk, &agent, &place("a.rs"));
    let state: DocStateReply = comes_to(&mut desk, &mut agent, DocState { target }).unwrap().read::<DocState>().unwrap();
    assert_eq!((state.doc, state.rev, state.saved, state.lines, state.bytes, state.disk, state.tab), (page.doc, count(1), Some(count(0)), count(2), count(8), DiskState::Same, None));
    page.reads(&mut desk);
}

// ---- in any order

#[derive(Debug, Clone)]
enum Does {
    Types,
    Waits(u16),
    Saves {
        replaces: bool,
        meanwhile: bool,
    },
    Writes {
        hint: bool,
    },
    Deletes,
    Reloads,
    Keeps,
    Closes {
        losing: bool,
    },
    Restores,
    Ends {
        power: bool,
    },
    /// The core is killed so many changes of the disk from now on.
    DiesAfter(u8, bool),
}
fn does() -> impl Strategy<Value = Does> {
    prop_oneof![
        8 => Just(Does::Types),
        6 => (0..900u16).prop_map(Does::Waits),
        3 => any::<(bool, bool)>().prop_map(|(replaces, meanwhile)| Does::Saves { replaces, meanwhile }),
        2 => any::<bool>().prop_map(|hint| Does::Writes { hint }),
        1 => Just(Does::Deletes),
        1 => Just(Does::Reloads),
        1 => Just(Does::Keeps),
        1 => any::<bool>().prop_map(|losing| Does::Closes { losing }),
        2 => Just(Does::Restores),
        1 => any::<bool>().prop_map(|power| Does::Ends { power }),
        2 => (0..12u8, any::<bool>()).prop_map(|(after, power)| Does::DiesAfter(after, power)),
    ]
}
fn opens(desk: &mut Desk, who: Someone) -> Page {
    let target = by_path(desk, &who, &site(desk, "a.md"));
    Page::of(desk, who, target)
}
/// What has to be so, whatever happens.
struct Judge {
    desk: Desk,
    page: Page,
    /// Each text since the document was opened, and since when it was that.
    was: Vec<(u64, String)>,
    /// What the user saw of the file, or put there.
    saw: BTreeSet<String>,
    /// Those that were offered, and nobody took away.
    offered: BTreeSet<String>,
    typed: usize,
    reached: BTreeSet<&'static str>,
}
impl Judge {
    fn new(desk: Desk) -> Self {
        let mut desk = desk;
        put(&desk, "text 0");
        let who = begins(&mut desk);
        let page = opens(&mut desk, who);
        let mut it = Self { desk, page, was: vec![], saw: BTreeSet::new(), offered: BTreeSet::new(), typed: 0, reached: BTreeSet::new() };
        it.has_text();
        it
    }
    fn now(&self) -> u64 {
        self.desk.there.0.borrow().now
    }
    fn next(&mut self, what: &str) -> String {
        self.typed += 1;
        format!("{what}{} ", self.typed)
    }
    /// Notes how the text is, and what the user can see.
    fn has_text(&mut self) {
        if is_open(&self.desk, self.page.doc) {
            let text = text(&self.desk, self.page.doc);
            if !is_unsaved(&self.desk) {
                self.saw.insert(text.clone());
            }
            if self.was.last().is_none_or(|(_, last)| *last != text) {
                self.was.push((self.now(), text));
            }
        }
    }
    /// All jobs are done, and no save among them wrote over what nobody saw. If the core was killed, the next one is there.
    fn works(&mut self) {
        for _ in 0..200 {
            self.desk.later(Duration::ZERO);
            let cores = self.desk.cores();
            let is_save = self.desk.is_at_work("Save(");
            let before = file(&self.desk);
            let Some(job) = ["Save(", "Scans", "LooksBeside", "Keeps", "Clears", "LooksAgain", "Reads", "Fetches", "Discards"].into_iter().find(|job| self.desk.is_at_work(job)) else { return };
            self.desk.works(job);
            if is_save && file(&self.desk) != before {
                assert!(before.as_ref().is_none_or(|before| self.saw.contains(before)), "{before:?} was written over, and nobody saw it");
                self.reached.insert("saved");
            }
            if self.desk.cores() != cores {
                self.reached.insert("killed in the middle");
                return self.begins_again();
            }
            self.has_text();
        }
        panic!("there is always more to do");
    }
    /// A core has ended. What the text was at any time in the last two seconds is there: in its file, or offered.
    fn begins_again(&mut self) {
        let now = self.now();
        steps(&self.desk).forget();
        let who = begins(&mut self.desk);
        let there = texts(&self.desk);
        assert!(self.offered.is_subset(&there), "{:?} was offered, and only {there:?} is there", self.offered);
        let last = self.was.iter().rposition(|(since, _)| since + 2000 <= now).unwrap_or(0);
        let recent: Vec<_> = self.was[last..].iter().map(|(_, text)| text).collect();
        let is_there = |text: &&String| there.contains(*text) || self.saw.contains(*text);
        assert!(recent.is_empty() || recent.iter().any(is_there), "{recent:?} is lost at {now}: there is {there:?}, and in the file {:?}", file(&self.desk));
        self.opens(who);
        self.reached.insert("began again");
    }
    fn opens(&mut self, mut who: Someone) {
        if file(&self.desk).is_none() {
            let text = self.next("anew");
            put(&self.desk, &text);
        }
        all_work(&mut self.desk);
        let rows = offered(&mut self.desk, &mut who);
        let of = |name: &String| self.desk.model().docs.copies.get(name).unwrap().hash_for_tests();
        let hashes: BTreeSet<_> = rows.iter().map(|(name, _)| of(name).0).collect();
        self.offered = texts(&self.desk).into_iter().filter(|text| hashes.contains(&hash_of(text.as_bytes()).0)).collect();
        self.page = opens(&mut self.desk, who);
        self.was.clear();
        self.has_text();
    }
    fn opens_anew(&mut self) {
        self.page.reads(&mut self.desk);
        let who = self.page.who.clone();
        self.opens(who);
    }
    fn restarts(&mut self, power: bool) {
        self.desk.restart(if power { Ends::PowerCut } else { Ends::Killed });
        self.begins_again();
    }
    fn asks(&mut self, command: impl Into<Command>) {
        self.desk.asks(&mut self.page.who, command);
        self.works();
    }
    fn does(&mut self, what: &Does) {
        let doc = self.page.doc;
        let rev = self.desk.model().docs.doc(doc).unwrap().rev;
        match what {
            Does::Types => {
                let text = self.next("mine");
                types(&mut self.desk, doc, &text);
                self.has_text();
            }
            Does::Waits(ms) => {
                for _ in 0..ms / 100 {
                    later(&mut self.desk, 100);
                    self.works();
                }
            }
            Does::Saves { replaces, meanwhile } => {
                let replacing = replaces.then(|| {
                    self.saw.extend(file(&self.desk));
                    file(&self.desk).map_or(NOTHING, |text| has(hash_of(text.as_bytes())))
                });
                self.desk.asks(&mut self.page.who, DocSave { doc, rev, replacing });
                if *meanwhile {
                    let text = self.next("theirs");
                    put(&self.desk, &text);
                    self.reached.insert("written meanwhile");
                }
                self.works();
            }
            Does::Writes { hint: is_told } => {
                let text = self.next("theirs");
                put(&self.desk, &text);
                if *is_told {
                    hint(&mut self.desk);
                }
                self.works();
            }
            Does::Deletes => {
                if file(&self.desk).is_some() {
                    deletes(&self.desk);
                }
                hint(&mut self.desk);
                self.works();
            }
            Does::Reloads => self.asks(DocReload { doc, losing: Some(rev) }),
            Does::Keeps => {
                // (what they were told of is what they decide about)
                hint(&mut self.desk);
                self.works();
                if self.page.doc == doc && is_open(&self.desk, doc) {
                    self.saw.extend(file(&self.desk));
                    self.asks(DocKeep { doc });
                }
            }
            Does::Closes { losing } => {
                self.asks(DocClose { doc, which: OrAll::ALL, losing: losing.then_some(rev) });
                if self.page.doc == doc && !is_open(&self.desk, doc) {
                    self.reached.insert("closed");
                    self.opens_anew();
                }
            }
            Does::Restores => {
                let who = &mut self.page.who;
                if let Some((copy, _)) = offered(&mut self.desk, who).pop() {
                    let text = {
                        let hash = self.desk.model().docs.copies.get(&copy).unwrap().hash_for_tests();
                        texts(&self.desk).into_iter().find(|text| hash_of(text.as_bytes()) == hash)
                    };
                    self.asks(DocRecover { copy: copy.clone(), action: RecoverAction::Restore });
                    if self.desk.model().docs.copies.get(&copy).is_none() {
                        self.offered.remove(&text.unwrap());
                        self.reached.insert("restored");
                    }
                }
            }
            Does::Ends { power } => self.restarts(*power),
            Does::DiesAfter(after, power) => {
                self.desk.there.0.borrow_mut().loses_power = *power;
                steps(&self.desk).dies_in_all(usize::from(*after));
            }
        }
        if is_open(&self.desk, self.page.doc) {
            self.page.reads(&mut self.desk);
            assert!(self.offered.is_subset(&texts(&self.desk)), "an offered copy went by itself");
        } else {
            // Nobody had it open any more, and it was saved.
            let (_, last) = self.was.last().unwrap();
            assert!(self.saw.contains(last) || file(&self.desk).as_ref() == Some(last), "{last:?} went with its document");
            self.reached.insert("went by itself");
            self.opens_anew();
        }
    }
}
fn in_any_order(part: u32, desk: impl Fn() -> Desk) {
    let reached = RefCell::new(BTreeSet::new());
    let config = ProptestConfig { cases: ProptestConfig::default().cases / part, failure_persistence: None, ..ProptestConfig::default() };
    let done = TestRunner::new(config).run(&prop::collection::vec(does(), 1..40), |all| {
        let mut judge = Judge::new(desk());
        all.iter().for_each(|what| judge.does(what));
        judge.restarts(true);
        reached.borrow_mut().extend(judge.reached);
        Ok(())
    });
    done.unwrap_or_else(|why| panic!("{why}"));
    let all = ["began again", "closed", "killed in the middle", "restored", "saved", "written meanwhile"];
    let mut reached = reached.into_inner();
    reached.remove("went by itself");
    assert_eq!(reached, all.into());
}
/// Too rare to be met each time: with no edit that could be undone, nothing keeps it.
#[test]
fn a_document_that_nobody_has_goes_once_it_is_saved() {
    let mut judge = Judge::new(desk_with("a.md", ""));
    let save = Does::Saves { replaces: false, meanwhile: false };
    for what in [Does::Deletes, Does::Keeps, Does::Closes { losing: false }, save, Does::Types] {
        assert!(!judge.reached.contains("went by itself"));
        judge.does(&what);
        if matches!(what, Does::Saves { .. }) {
            assert!(judge.reached.remove("went by itself"));
            assert_eq!(file(&judge.desk).as_deref(), Some("text 0"));
        }
    }
}
#[test]
fn what_was_typed_two_seconds_ago_is_there_whatever_happens() {
    in_any_order(1, || desk_with("a.md", ""));
}
/// The same with this machine's own disk, which syncs for each copy: so only by hand, and never on somebody's Mac.
/// `cargo nextest run --run-ignored only -p deckhand-core on_this_machines_own_disk_too`
#[test]
#[ignore = "it syncs thousands of times"]
fn it_is_there_on_this_machines_own_disk_too() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    in_any_order(4, || {
        let _ = std::fs::remove_dir_all(root.join(&HOME[1..]));
        std::fs::create_dir_all(root.join(&path("")[1..])).unwrap();
        Desk::on_this_machine(&root)
    });
}
