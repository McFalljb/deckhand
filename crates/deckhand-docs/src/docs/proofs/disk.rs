//! What was typed is there after whatever happens, and nothing is written over a text that nobody saw.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use deckhand_protocol::{
    command::files::{CompareWith, DiskState, DocCompare, DocKeep, DocRecover, DocRecoverReply, DocReload, DocSave, DocSaveReply, DocState, DocStateReply, RecoverAction},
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
    docs::Docs,
    engine::testing::disk::Steps,
    limits::{COPIES_BYTES_MAX, COPY_BYTES_MAX, COPY_WAIT},
    workspace,
};

/// Where this machine's own disk is used, and nothing with a made-up one.
fn root(desk: &Desk) -> Option<PathBuf> {
    desk.there.0.borrow().machine.as_ref().map(|(root, _)| root.clone())
}
/// In the project's folder, or from the root on.
fn site(desk: &Desk, name: &str) -> Place {
    let path = if name.starts_with('/') { name.to_owned() } else { path(name) };
    Place::new(root(desk).map_or(path.clone(), |root| root.join(&path[1..]).to_str().unwrap().into()).trim_end_matches('/')).unwrap()
}
fn lies_in(desk: &Desk, folder: &Place) -> Vec<(PathBuf, Vec<u8>)> {
    if root(desk).is_some() {
        let all = std::fs::read_dir(folder.path()).into_iter().flatten().map(|entry| entry.unwrap().path());
        return all.map(|path| (path.clone(), std::fs::read(path).unwrap())).collect();
    }
    let all = desk.there.0.borrow().files.all().into_iter().map(|(path, _, text)| (path, text));
    all.filter(|(path, _)| path.parent() == Some(folder.path())).collect()
}
/// What each of our own copies says, whoever has it, by its name.
fn by_name(desk: &Desk) -> BTreeMap<String, (Head, String)> {
    let is_whole = |path: &Path| path.extension().is_some_and(|end| end == "txt");
    let copies = lies_in(desk, &folder(desk.model())).into_iter().filter(|(path, _)| is_whole(path));
    let read = |(path, bytes): (PathBuf, Vec<u8>)| {
        let line = bytes.iter().position(|byte| *byte == b'\n').unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        (name, (serde_json::from_slice(&bytes[..line]).unwrap(), String::from_utf8(bytes[line + 1..].to_vec()).unwrap()))
    };
    copies.map(read).collect()
}
fn on_drive(desk: &Desk) -> Vec<(Head, String)> {
    by_name(desk).into_values().collect()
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
    let folders = ["a.md", OUT].map(|name| site(desk, name).folder().unwrap());
    desk.does(|cx| cx.tell(workspace::News::OnDisk(folders.into())));
}
fn gets(desk: &Desk, name: &str) -> Option<String> {
    let at = site(desk, name);
    let bytes = if root(desk).is_some() { std::fs::read(at.path()).ok() } else { desk.there.0.borrow().files.get(at.path()) };
    bytes.map(|text| String::from_utf8(text).unwrap())
}
/// Each text that the user can get back from there.
fn in_the_trash(desk: &Desk) -> BTreeSet<String> {
    let all = lies_in(desk, &site(desk, &format!("{HOME}/.local/share/Trash/files")));
    all.into_iter().map(|(_, text)| String::from_utf8(text).unwrap()).collect()
}
fn puts(desk: &Desk, name: &str, text: &str) {
    let at = site(desk, name);
    if root(desk).is_some() { std::fs::write(at.path(), text).unwrap() } else { desk.there.0.borrow().files.put(at.path(), text) }
}
fn takes(desk: &Desk, name: &str) {
    let at = site(desk, name);
    if root(desk).is_some() { std::fs::remove_file(at.path()).unwrap() } else { desk.there.0.borrow().files.delete(at.path()) }
}
fn links(desk: &Desk, name: &str, to: &str) {
    let (at, to) = (site(desk, name), site(desk, to));
    if root(desk).is_some() { std::os::unix::fs::symlink(to.path(), at.path()).unwrap() } else { desk.there.0.borrow().files.link(at.path(), to.path()) }
}
/// Of the project's folder. With 0o300 a save can't promise that it lasts.
fn mode(desk: &Desk, mode: u32) {
    let at = site(desk, "");
    if root(desk).is_some() { std::fs::set_permissions(at.path(), std::fs::Permissions::from_mode(mode)).unwrap() } else { desk.there.0.borrow().files.mode(at.path(), mode) }
}
fn file(desk: &Desk) -> Option<String> {
    gets(desk, "a.md")
}
fn put(desk: &Desk, text: &str) {
    puts(desk, "a.md", text);
}
fn steps(desk: &Desk) -> Steps {
    let world = desk.there.0.borrow();
    world.machine.as_ref().map_or_else(|| world.files.steps().clone(), |(_, steps)| steps.clone())
}
fn on_disk_now(desk: &Desk, doc: DocId) -> DiskState {
    desk.model()[Docs].doc(doc).unwrap().state()
}
fn is_unsaved(desk: &Desk) -> bool {
    desk.model()[Docs].unsaved().next().is_some()
}
/// What it comes to, once all is done that it waits for.
fn comes_to(desk: &mut Desk, who: &mut Someone, command: impl Into<Command>) -> Result<Final, ErrorCode> {
    desk.asks(who, command);
    all_work(desk);
    last_answer(desk, who)
}
fn last_answer(desk: &mut Desk, who: &mut Someone) -> Result<Final, ErrorCode> {
    let answer = desk.hears_until(who, is_final).into_iter().rfind(is_final).expect("an answer");
    match answer.clone() {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Ok(it) }), .. }) | CoreMessage::Finished(Finished { answer: Final::Ok(it), .. }) => Ok(Final::Ok(it)),
        _ => Err(is_refused(Heard::of(answer))),
    }
}
fn saves(desk: &mut Desk, page: &mut Page, replacing: Option<deckhand_protocol::command::files::OnDisk>) -> Result<DocSaveReply, ErrorCode> {
    let rev = desk.model()[Docs].doc(page.doc).unwrap().rev;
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
        cx.model[Workspace].allow(folder.clone(), true, false);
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
pub(super) fn what_isnt_kept_says_why_and_holds_the_core_up() {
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
            let left = COPIES_BYTES_MAX - desk.model()[Docs].copies_bytes() - HEAD_BYTES;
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

/// Whatever a drive makes of a file in a power cut: what is broken isn't offered, and takes nothing else with it.
#[test]
fn a_broken_copy_leaves_the_others_alone() {
    let (mut desk, _) = after_a_crash();
    let files = desk.there.0.borrow().files.clone();
    let at = folder(desk.model());
    let (whole, _, text) = files.all().into_iter().find(|(path, ..)| path.parent() == Some(at.path()) && path.extension().is_some()).unwrap();
    let name = whole.file_stem().unwrap().to_str().unwrap().to_owned();
    let next = String::from_utf8(text).unwrap().replace("\"instead_of\":[]", &format!("\"instead_of\":[\"{name}\"]"));
    assert!(next.contains(&name));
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
pub(super) fn what_becomes_of_a_copy_says_its_file() {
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
    later(&mut desk, 500);
    all_work(&mut desk);
    assert_eq!((texts(&desk), desk.there.0.borrow().files.get(&beside).is_some()), (set(&["theirs"]), true));
    recovers(&mut desk, &mut page.who, &rows[0].0, RecoverAction::Discard).unwrap();
    assert_eq!(desk.there.0.borrow().files.get(&beside), None);
    assert!(desk.there.0.borrow().files.all().iter().any(|(at, _, text)| at.starts_with(format!("{HOME}/.local/share/Trash")) && text == b"theirs"));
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

// ---- a disk that can't promise, a file with more names, and secrets

/// Its folder can't be opened, so a save there can't promise that it lasts.
fn saves_for_now(desk: &mut Desk, page: &mut Page) {
    mode(desk, 0o300);
    desk.hears(&mut page.who);
    let rev = desk.model()[Docs].doc(page.doc).unwrap().rev;
    desk.asks(&mut page.who, DocSave { doc: page.doc, rev, replacing: None });
    desk.works("Save");
}
/// A text that is saved on a disk that can't promise it isn't kept before its copy is there, whether somebody has it open or not.
#[test]
fn a_save_that_may_not_last_is_kept_only_with_its_copy() {
    for closes in [false, true] {
        let mut desk = desk_with("a.md", "text");
        let mut page = Page::window(&mut desk, "a.md");
        types(&mut desk, page.doc, "my ");
        saves_for_now(&mut desk, &mut page);
        assert_eq!((is_unsaved(&desk), are_kept(desk.model())), (false, Kept::NotYet));
        if closes {
            desk.hears(&mut page.who);
            desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: None });
            let told = last_answer(&mut desk, &mut page.who).unwrap().read::<DocClose>().unwrap();
            assert!(!told.closed && told.why.unwrap().as_str().contains("can't promise"));
            later(&mut desk, 0);
        } else {
            desk.does(hurry);
        }
        assert_eq!(are_kept(desk.model()), Kept::NotYet);
        desk.works("Keeps");
        assert_eq!((are_kept(desk.model()), texts(&desk)), (Kept::All, set(&["my text"])));
    }
}
/// They have the same bound as all that nobody has open, and the first goes first.
#[test]
fn so_many_documents_stay_for_their_copies_and_no_more() {
    let mut desk = desk_with("a.md", "text");
    let docs = ["1.md", "2.md", "3.md", "4.md", "5.md"].map(|name| {
        there_is(&mut desk, name, "x".repeat(DOCS_LEFT_BYTES_MAX / 5));
        let mut page = Page::browser(&mut desk, name);
        types(&mut desk, page.doc, "my ");
        saves_for_now(&mut desk, &mut page);
        desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: None });
        desk.later(Duration::from_secs(1));
        all_work(&mut desk);
        mode(&desk, 0o755);
        page.doc
    });
    assert_eq!(docs.map(|doc| is_open(&desk, doc)), [false, true, true, true, true]);
}
/// All room for copies is taken but for one text of about so many bytes.
fn almost_full() -> (Desk, usize) {
    let mut desk = desk_with("a.md", "text");
    let one = "y".repeat(COPY_BYTES_MAX - 1000);
    for n in 0..COPIES_BYTES_MAX as usize / COPY_BYTES_MAX - 1 {
        desk.does(|cx| takes_over(cx, place(&format!("{n}.md")), &format!("{n}{one}"), NOTHING, Wall::at(0)).unwrap());
        all_work(&mut desk);
    }
    let left = (COPIES_BYTES_MAX - desk.model()[Docs].copies_bytes() - HEAD_BYTES) as usize - 100;
    (desk, left)
}
/// The next copy of a text takes the place of the last one, so it needs no room of its own.
#[test]
fn whoever_types_on_is_kept_though_the_room_is_almost_taken() {
    let (mut desk, left) = almost_full();
    let page = Page::window(&mut desk, "a.md");
    for text in ["z".repeat(left / 3 * 2).as_str(), "x"] {
        types(&mut desk, page.doc, text);
        later(&mut desk, 500);
        all_work(&mut desk);
        assert_eq!(are_kept(desk.model()), Kept::All);
    }
}
/// What is in its file takes no room from what is nowhere else.
#[test]
fn copies_of_saved_texts_leave_room_for_the_others() {
    let (mut desk, left) = almost_full();
    for name in ["s1.md", "s2.md"] {
        there_is(&mut desk, name, "base");
        let mut page = Page::window(&mut desk, name);
        types(&mut desk, page.doc, &"z".repeat(left));
        saves_for_now(&mut desk, &mut page);
        desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: None });
        all_work(&mut desk);
        mode(&desk, 0o700);
    }
    let page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "x");
    later(&mut desk, 500);
    all_work(&mut desk);
    assert_eq!(are_kept(desk.model()), Kept::All);
    let of = |name| on_drive(&desk).iter().filter(|(head, _)| head.path == place(name)).count();
    assert_eq!(["a.md", "s1.md", "s2.md"].map(of), [1, 1, 1]);
}
#[test]
fn a_save_that_lasts_ends_the_copy_of_one_that_may_not() {
    let mut desk = desk_with("a.md", "v0");
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "v1 ");
    saves_for_now(&mut desk, &mut page);
    desk.asks(&mut page.who, DocClose { doc: page.doc, which: OrAll::ALL, losing: None });
    all_work(&mut desk);
    mode(&desk, 0o700);
    let mut page = Page::window(&mut desk, "a.md");
    types(&mut desk, page.doc, "v2 ");
    saves(&mut desk, &mut page, None).unwrap();
    all_work(&mut desk);
    desk.restart(Ends::PowerCut);
    let mut who = begins(&mut desk);
    assert_eq!((offered(&mut desk, &mut who).len(), texts(&desk).len()), (0, 0));
}
/// It is the user's file: it stays where it is until they put it into the Trash, and that waits for nothing of ours, nor we for it.
#[test]
fn what_is_beside_a_file_stays_the_users() {
    let beside = path(".a.md.deckhand-0123456789abcdef.tmp");
    for (name, beside) in [("a.md", beside.clone()), (".env", path("..env.deckhand-0123456789abcdef.tmp"))] {
        let mut desk = desk_with(name, "text");
        desk.there.0.borrow().files.put(&beside, "theirs");
        desk.there.0.borrow().files.link(path("link.md"), path(name));
        let mut page = Page::window(&mut desk, name);
        let copy = offered(&mut desk, &mut page.who)[0].0.clone();
        recovers(&mut desk, &mut page.who, &copy, RecoverAction::Restore).unwrap();
        let _other = desk.window();
        later(&mut desk, 500);
        all_work(&mut desk);
        assert_eq!(desk.there.0.borrow().files.get(&beside).as_deref(), Some(&b"theirs"[..]));
        let mut page = Page::window(&mut desk, "link.md");
        assert_eq!((page.copy.as_str(), offered(&mut desk, &mut page.who).len()), ("theirstext".strip_suffix("text").unwrap(), 1));
        // Somebody has removed it meanwhile.
        desk.there.0.borrow().files.delete(&beside);
        recovers(&mut desk, &mut page.who, &copy, RecoverAction::Discard).unwrap();
        assert_eq!(offered(&mut desk, &mut page.who).len(), 0);
    }
}
#[test]
fn a_copy_can_be_seen_when_its_file_cant_be_read() {
    let bad: [fn(&Desk); 3] = [
        |desk| desk.there.0.borrow().files.mode(path("a.md"), 0),
        |desk| desk.there.0.borrow().files.put(path("a.md"), &b"\x7fELF\0\0\x01"[..]),
        |desk| {
            takes(desk, "a.md");
            desk.there.0.borrow().files.folder(path("a.md"));
        },
    ];
    for makes_bad in bad {
        let (mut desk, mut who) = after_a_crash();
        makes_bad(&desk);
        let copy = offered(&mut desk, &mut who)[0].0.clone();
        let both = recovers(&mut desk, &mut who, &copy, RecoverAction::Compare).unwrap();
        assert_eq!((said(&mut desk, &who, both.text.as_ref()).as_deref(), both.disk, both.diverged), (Some("my text"), None, Some(true)));
    }
}
/// A copy is as secret as its file was when it was made, whatever has become of the file.
#[test]
fn copies_of_secrets_and_of_files_elsewhere_are_for_the_user_here() {
    let (mut desk, mut who) = after_a_crash();
    let mut far = agent(&mut desk, 1);
    assert_eq!((offered(&mut desk, &mut far).len(), offered(&mut desk, &mut who).len()), (0, 1));

    let hidden = |desk: &mut Desk, who: &mut Someone, name: &str| {
        let mut browser = desk.browser();
        let copy = offered(desk, who)[0].0.clone();
        assert_eq!(offered(desk, &mut browser), vec![]);
        for is_gone in [false, true] {
            if is_gone {
                takes(desk, name);
            }
            for action in [RecoverAction::Discard, RecoverAction::Compare, RecoverAction::Restore] {
                recovers(desk, &mut browser, &copy, action).unwrap_err();
            }
        }
        assert_eq!(offered(desk, who).len(), 1);
    };
    let mut desk = desk_with("a.md", "in");
    puts(&desk, OUT, "private");
    links(&desk, "link.md", OUT);
    let page = Page::window(&mut desk, "link.md");
    types(&mut desk, page.doc, "more ");
    later(&mut desk, 500);
    all_work(&mut desk);
    desk.restart(Ends::Killed);
    let mut who = begins(&mut desk);
    hidden(&mut desk, &mut who, "link.md");

    // Nobody knows how secret it was: a core of another version made the copy.
    for unknown in ["null", "{\"real\":\"/w/site/a.md\",\"sign_in\":\"Unheard\"}"] {
        let (mut desk, _) = after_a_crash();
        let files = desk.there.0.borrow().files.clone();
        let (at, _, whole) = files.all().into_iter().find(|(at, ..)| at.parent() == Some(folder(desk.model()).path())).unwrap();
        let whole = String::from_utf8(whole).unwrap();
        let (start, end) = (whole.find("\"opened\":").unwrap() + 9, whole.find(",\"rev\"").unwrap());
        files.put(at, format!("{}{unknown}{}", &whole[..start], &whole[end..]));
        desk.restart(Ends::Killed);
        let mut who = begins(&mut desk);
        hidden(&mut desk, &mut who, "a.md");
    }

    let mut desk = desk_with(".env", "A=1");
    puts(&desk, "..env.deckhand-0123456789abcdef.tmp", "A=2");
    let mut page = Page::window(&mut desk, ".env");
    hidden(&mut desk, &mut page.who, ".env");

    // By either of its names.
    let mut desk = desk_with("dev.txt", "A=1");
    links(&desk, ".env", "dev.txt");
    let page = Page::window(&mut desk, ".env");
    types(&mut desk, page.doc, "B=2 ");
    later(&mut desk, 500);
    all_work(&mut desk);
    assert_eq!(on_drive(&desk), vec![]);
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

/// A link stands where its file was: that is another file. Whoever has the document open sees nothing of it, and a save doesn't go there.
#[test]
fn a_document_follows_no_link_that_wasnt_there() {
    // (a sign-in is never read, so nobody knows more of the document's own file than before)
    for (to, state) in [("/w/other.md".to_owned(), DiskState::Missing), (format!("{HOME}/.codex/auth.json"), DiskState::Same)] {
        let mut desk = desk_with("a.md", "text");
        let mut page = Page::window(&mut desk, "a.md");
        puts(&desk, &to, "theirs");
        takes(&desk, "a.md");
        links(&desk, "a.md", &to);
        hint(&mut desk);
        all_work(&mut desk);
        assert_eq!((text(&desk, page.doc).as_str(), on_disk_now(&desk, page.doc)), ("text", state), "{to}");
        types(&mut desk, page.doc, "my ");
        assert!(saves(&mut desk, &mut page, None).is_err(), "{to}");
        assert_eq!(gets(&desk, &to).as_deref(), Some("theirs"), "{to}");
    }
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
    assert_eq!((other.doc, desk.model()[Docs].open.len()), (page.doc, 1));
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

/// By which name somebody opens a file, and which one that is. What is in one for secrets says `hush`.
struct Site(&'static str, &'static str);
const SITES: [Site; 5] = [Site("a.md", "a.md"), Site("link.md", "a.md"), Site("out.md", OUT), Site(".env", ".env"), Site(".env.dev", "dev.txt")];
/// It is in no project, so only whoever sits here hears of it.
const OUT: &str = "/w/private/diary.txt";
const REALS: [&str; 4] = ["a.md", OUT, ".env", "dev.txt"];
const LEFT: &str = ".deckhand-0123456789abcde";
fn is_secret(real: &str) -> bool {
    matches!(real, ".env" | "dev.txt")
}

/// The number says which document, or which copy.
#[derive(Debug, Clone)]
enum Does {
    Types(usize),
    Waits(u16),
    Saves {
        of: usize,
        replaces: bool,
        meanwhile: bool,
    },
    Writes {
        real: usize,
        hint: bool,
    },
    Deletes(usize),
    Reloads(usize),
    Keeps(usize),
    Closes {
        of: usize,
        losing: bool,
    },
    Opens(usize),
    Restores(usize),
    Discards(usize),
    /// A save that was cut short has left another text beside the file.
    Leaves {
        secret: bool,
    },
    /// The file is a link to another one with the same text, for a while.
    Turns,
    /// Whether the disk with the files can promise to keep them.
    Syncs(bool),
    /// The disk with the files doesn't answer, and then the core ends.
    Hangs {
        power: bool,
    },
    /// Somebody wants the core to end, and does so once all is kept.
    Quits {
        power: bool,
    },
    Ends {
        power: bool,
    },
    /// The core is killed so many changes of the disk from now on.
    DiesAfter(u8, bool),
}
fn does() -> impl Strategy<Value = Does> {
    let flags = any::<(bool, bool)>;
    prop_oneof![
        8 => (0..4usize).prop_map(Does::Types),
        6 => (0..900u16).prop_map(Does::Waits),
        3 => (0..4usize, flags()).prop_map(|(of, (replaces, meanwhile))| Does::Saves { of, replaces, meanwhile }),
        2 => (0..4usize, any::<bool>()).prop_map(|(real, hint)| Does::Writes { real, hint }),
        1 => (0..4usize).prop_map(Does::Deletes),
        1 => (0..4usize).prop_map(Does::Reloads),
        1 => (0..4usize).prop_map(Does::Keeps),
        2 => (0..4usize, any::<bool>()).prop_map(|(of, losing)| Does::Closes { of, losing }),
        3 => (0..SITES.len()).prop_map(Does::Opens),
        2 => (0..4usize).prop_map(Does::Restores),
        3 => (0..4usize).prop_map(Does::Discards),
        3 => any::<bool>().prop_map(|secret| Does::Leaves { secret }),
        1 => Just(Does::Turns),
        2 => any::<bool>().prop_map(Does::Syncs),
        1 => any::<bool>().prop_map(|power| Does::Hangs { power }),
        2 => any::<bool>().prop_map(|power| Does::Quits { power }),
        1 => any::<bool>().prop_map(|power| Does::Ends { power }),
        2 => (0..12u8, any::<bool>()).prop_map(|(after, power)| Does::DiesAfter(after, power)),
    ]
}

/// What a document said from then on.
struct Was {
    since: u64,
    text: String,
    is_unsaved: bool,
    /// Its file had it, until another program wrote there.
    is_theirs: bool,
}
struct Open {
    real: &'static str,
    doc: DocId,
    was: Vec<Was>,
}
impl Open {
    /// What it said in the last so many milliseconds, and right before.
    fn recent(&self, now: u64, most: u64) -> &[Was] {
        &self.was[self.was.iter().rposition(|was| was.since + most <= now).unwrap_or(0)..]
    }
}
/// It knows of each text where it has to be: in its document, in its file, or in one copy. When a core has ended, what is offered is just
/// that: no text less, and none more.
struct Judge {
    desk: Desk,
    me: Someone,
    browser: Someone,
    /// Each document of this core, also once nobody has it open: it is to be in its file then.
    open: Vec<Open>,
    /// What the user saw of the files, or put there.
    saw: BTreeSet<String>,
    /// Those of earlier cores that were offered, and nobody took away.
    offered: BTreeSet<String>,
    /// Somebody gave them up, and this core may not have taken their copies away yet.
    given_up: BTreeSet<String>,
    /// What saves have left beside the files.
    left: BTreeMap<String, String>,
    syncs: bool,
    /// What was saved while it can't: a power cut can still take that.
    unsure: BTreeSet<String>,
    /// Those of them over which newer text was typed and thrown away, and when that was if by *Reload*, which has a copy made again.
    /// **A power cut may take them** (`Doc::unsure` says so): it needs a disk that can't promise, text that somebody threw away, and a cut
    /// before the disk has written the save. That isn't worth a second reason for a copy to stay.
    /// (The only other one is in `trashed`: a text that the user put into the Trash before its document had a copy of it may be only there
    /// after a cut or a kill, if it can be read there.)
    bared: BTreeMap<String, Option<u64>>,
    trashed: BTreeSet<String>,
    /// What was brought back from beside a file, and in which core. It stays there, so each of them can have a copy of it.
    brought: BTreeSet<(u64, String)>,
    typed: usize,
    reached: BTreeSet<&'static str>,
}
impl Judge {
    fn new(mut desk: Desk) -> Self {
        for real in REALS {
            puts(&desk, real, &format!("text of {real}{} ", if is_secret(real) { " hush" } else { "" }));
        }
        for Site(name, real) in SITES.iter().filter(|it| it.0 != it.1) {
            links(&desk, name, real);
        }
        let (me, browser) = (begins(&mut desk), desk.browser());
        let (open, left, bared, brought, [saw, offered, given_up, unsure, trashed]) = Default::default();
        let mut it = Self { desk, me, browser, open, saw, offered, given_up, left, syncs: true, unsure, bared, trashed, brought, typed: 0, reached: BTreeSet::new() };
        it.opens(0);
        it
    }
    fn now(&self) -> u64 {
        self.desk.there.0.borrow().now
    }
    fn next(&mut self, what: &str, real: &str) -> String {
        self.typed += 1;
        format!("{what}{}{} ", self.typed, if is_secret(real) { " hush" } else { "" })
    }
    /// Whether it still lies beside a file: to bring it back doesn't take it from there.
    fn is_left(&self, text: &str) -> bool {
        self.left.values().any(|left| left == text)
    }
    fn doc(&self, of: usize) -> Option<DocId> {
        let doc = self.open.get(of)?.doc;
        is_open(&self.desk, doc).then_some(doc)
    }
    fn is_unsaved(&self, doc: DocId) -> bool {
        self.desk.model()[Docs].doc(doc).unwrap().is_unsaved()
    }
    /// Another program writes there, or takes the file away.
    fn writes(&mut self, real: &str, text: Option<&str>) {
        match text {
            Some(text) => puts(&self.desk, real, text),
            None => takes(&self.desk, real),
        }
        self.open.iter_mut().filter(|it| it.real == real).flat_map(|it| &mut it.was).for_each(|was| was.is_theirs |= !was.is_unsaved);
    }
    /// Notes how the texts are, and what the user can see.
    fn has_texts(&mut self) {
        let now = self.now();
        for it in &mut self.open {
            let Ok(doc) = self.desk.model()[Docs].doc(it.doc) else { continue };
            let (text, is_unsaved) = (text(&self.desk, it.doc), doc.is_unsaved());
            if !is_unsaved {
                self.saw.insert(text.clone());
            }
            if it.was.last().is_none_or(|was| (&was.text, was.is_unsaved) != (&text, is_unsaved)) {
                it.was.push(Was { since: now, text, is_unsaved, is_theirs: false });
            }
        }
    }
    /// All jobs are done but those that `hang`, and no save among them wrote over what nobody saw. If the core was killed, the next one is there.
    fn works(&mut self, hangs: bool) -> bool {
        const FILES: [&str; 6] = ["Save(", "LooksBeside", "LooksAgain", "Reads", "Fetches", "Discards"];
        for _ in 0..200 {
            self.desk.later(Duration::ZERO);
            let (cores, before) = (self.desk.cores(), REALS.map(|real| gets(&self.desk, real)));
            let all = ["Scans", "Keeps", "Clears"].into_iter().chain(FILES.into_iter().filter(|_| !hangs));
            let Some(job) = all.into_iter().find(|job| self.desk.is_at_work(job)) else { return true };
            self.desk.works(job);
            for (real, before) in REALS.iter().zip(before) {
                if gets(&self.desk, real) != before && self.desk.cores() == cores {
                    assert!(before.as_ref().is_none_or(|before| self.saw.contains(before)), "{before:?} was written over, and nobody saw it");
                    let text = gets(&self.desk, real).unwrap();
                    // (the other folder can always promise it)
                    let lasts = self.syncs || *real == OUT;
                    _ = if lasts { self.unsure.remove(&text) } else { self.unsure.insert(text) };
                    self.reached.insert(if lasts { "saved" } else { "saved for now" });
                }
            }
            if self.desk.cores() != cores {
                self.reached.insert("killed in the middle");
                self.begins_again(2000);
                return false;
            }
            self.has_texts();
            let copies = texts(&self.desk);
            self.bared.retain(|text, _| !copies.contains(text));
            self.trashed.retain(|text| !copies.contains(text));
        }
        panic!("there is always more to do");
    }
    /// The offered texts by the names of their copies, and what is beside the files.
    fn rows(&mut self) -> (BTreeMap<String, String>, BTreeSet<String>) {
        let copies = by_name(&self.desk);
        assert!(copies.values().all(|(_, text)| !text.contains("hush")), "a secret is on the drive");
        let rows = offered(&mut self.desk, &mut self.me).into_iter().map(|(name, _)| name);
        let (left, ours): (Vec<_>, Vec<_>) = rows.partition(|name| name.contains(LEFT));
        let theirs = offered(&mut self.desk, &mut self.browser);
        let is_near = |name: &str| if name.contains(LEFT) { !name.contains(".env") } else { !copies[name].0.path.path().ends_with("out.md") };
        theirs.iter().for_each(|(name, _)| assert!(is_near(name), "a browser hears of {name}"));
        (ours.into_iter().map(|name| (name.clone(), copies[&name].1.clone())).collect(), left.into_iter().collect())
    }
    /// A core has ended. Whatever a document said in the last `most` milliseconds is in its file, or is offered.
    fn begins_again(&mut self, most: u64) {
        let now = self.now();
        steps(&self.desk).forget();
        (self.me, self.browser) = (begins(&mut self.desk), self.desk.browser());
        let (rows, _) = self.rows();
        let offered: BTreeSet<_> = rows.values().cloned().collect();
        for text in &offered {
            let (times, cores) = (rows.values().filter(|it| *it == text).count(), self.brought.iter().filter(|(_, it)| it == text).count());
            assert!(times <= cores.max(1), "a text is offered twice: {rows:?}");
        }
        let files = REALS.map(|real| gets(&self.desk, real));
        let trash = &self.trashed & &in_the_trash(&self.desk);
        let is_in_a_file = |text: &String| files.iter().flatten().any(|file| file == text);
        assert!(!self.syncs || !offered.iter().any(is_in_a_file), "its file has it: {offered:?}");
        let gone: Vec<_> = self.offered.iter().filter(|text| !offered.contains(*text) && !is_in_a_file(text)).collect();
        assert!(gone.is_empty(), "{gone:?} was offered, and only {offered:?} is there");
        let mut may = &self.offered | &self.given_up;
        for it in self.open.iter().filter(|it| !is_secret(it.real)) {
            let recent = it.recent(now, most);
            let is_there = |was: &Was| offered.contains(&was.text) || self.is_left(&was.text) || is_in_a_file(&was.text) || was.is_theirs;
            let texts: Vec<_> = recent.iter().map(|was| (was.since, &was.text, was.is_unsaved)).collect();
            if !recent.iter().any(is_there) && recent.iter().any(|was| trash.contains(&was.text)) {
                self.reached.insert("in the Trash");
                continue;
            }
            assert!(recent.iter().any(is_there), "{texts:?} of {} is lost at {now}: {offered:?} is offered, and {files:?} is there", it.real);
            may.extend(recent.iter().map(|was| was.text.clone()));
        }
        // (what was saved, and may not last, can be offered beside a newer one for as long as its copy is there: its file says the same)
        may.extend(self.unsure.iter().filter(|text| !self.syncs && is_in_a_file(text)).cloned());
        let more: Vec<_> = offered.difference(&may).collect();
        assert!(more.is_empty(), "{more:?} is offered, and nobody misses it");
        (self.offered, self.given_up, self.unsure, self.open) = (offered, BTreeSet::new(), BTreeSet::new(), vec![]);
        self.bared.clear();
        self.trashed.clear();
        self.reached.insert("began again");
        self.opens(self.typed % SITES.len());
    }
    fn restarts(&mut self, power: bool, most: u64) {
        // (a made-up disk loses nothing in a power cut, so what it could lose is asked before)
        let (now, copies) = (self.now(), texts(&self.desk));
        for it in self.open.iter().filter(|it| power && !is_secret(it.real)) {
            let lasts = |was: &Was| copies.contains(&was.text) || self.is_left(&was.text) || was.is_theirs || !was.is_unsaved && !self.unsure.contains(&was.text);
            let recent = it.recent(now, most);
            let may_go = |was: &Was| self.bared.get(&was.text).is_some_and(|at| at.is_none_or(|at| now < at + most));
            if !recent.iter().any(lasts) && recent.iter().any(may_go) {
                self.reached.insert("bared");
                continue;
            }
            // (whether it can be read there is asked after the cut)
            assert!(recent.iter().any(|was| lasts(was) || self.trashed.contains(&was.text)), "a power cut takes {:?} of {}", recent.last().unwrap().text, it.real);
        }
        // (one that newer text has replaced with a copy of its own may go)
        let all = by_name(&self.desk);
        let replaced: BTreeSet<_> = all.values().flat_map(|(head, _)| &head.instead_of).collect();
        let stays = all.iter().filter(|(name, (_, text))| !replaced.contains(name) && self.unsure.contains(text));
        let unsure: BTreeSet<_> = stays.map(|(_, (_, text))| text.clone()).collect();
        self.desk.restart(if power { Ends::PowerCut } else { Ends::Killed });
        self.begins_again(most);
        assert!(self.syncs || unsure.is_subset(&texts(&self.desk)), "the disk still can't promise it: {unsure:?}");
    }
    fn opens(&mut self, site: usize) {
        let Site(name, real) = SITES[site];
        if gets(&self.desk, real).is_none() {
            let text = self.next("anew", real);
            self.writes(real, Some(&text));
        }
        let target = by_path(&self.desk, &self.me, &self::site(&self.desk, name));
        self.desk.hears(&mut self.me);
        let is_read = self.desk.model()[Docs].at(&self::site(&self.desk, name)).is_none();
        let doc = asks_to_open(&mut self.desk, &mut self.me, target, true).0.doc;
        if !self.open.iter().any(|it| it.doc == doc) {
            // (what the one before it said is in its file)
            self.gives_up(real);
            self.open.push(Open { real, doc, was: vec![] });
        }
        self.has_texts();
        let (file, (_, rows)) = (gets(&self.desk, real), self.rows());
        let its = self.left.iter().filter(|(name, text)| is_read && name.starts_with(&format!(".{real}")) && Some(*text) != file.as_ref());
        its.for_each(|(name, _)| assert!(!self.syncs || rows.contains(name), "{name} is beside its file, and nobody is told"));
    }
    /// If newer text is thrown away now: what was saved before that, and may not last.
    fn under(&self, of: usize, doc: DocId) -> Option<String> {
        let saved = gets(&self.desk, self.open[of].real).filter(|text| self.unsure.contains(text));
        saved.filter(|_| self.is_unsaved(doc))
    }
    fn gives_up(&mut self, real: &str) {
        let gone = self.open.extract_if(.., |it| it.real == real);
        self.given_up.extend(gone.flat_map(|it| it.was).map(|was| was.text));
    }
    fn begins_with(&mut self, command: impl Into<Command>) {
        self.desk.hears(&mut self.me);
        self.desk.asks(&mut self.me, command);
    }
    fn asks(&mut self, command: impl Into<Command>) -> bool {
        self.begins_with(command);
        self.works(false)
    }
    /// What the user wants with a copy, and whether it was done. `None`: the core was killed.
    fn recovers(&mut self, copy: &str, action: RecoverAction) -> Option<Result<Final, ErrorCode>> {
        self.asks(DocRecover { copy: copy.into(), action }).then(|| last_answer(&mut self.desk, &mut self.me))
    }
    /// One of what is offered: its name, its text if it is one of ours, and its file.
    fn one_of(&mut self, n: usize) -> Option<(String, Option<String>, usize)> {
        let (ours, left) = self.rows();
        let copies = by_name(&self.desk);
        let site = |name: &str| SITES.iter().position(|it| copies[name].0.path == site(&self.desk, it.0)).expect("one of ours");
        let ours = ours.into_iter().map(|(name, text)| (name.clone(), Some(text), site(&name)));
        let all: Vec<_> = ours.chain(left.into_iter().map(|name| (name.clone(), None, if name.contains(".env") { 3 } else { 0 }))).collect();
        (!all.is_empty()).then(|| all[n % all.len()].clone())
    }
    /// The file is a link to another one with the same text for a while: nobody writes there.
    fn turns(&mut self) {
        let Some(text) = gets(&self.desk, "a.md") else { return };
        steps(&self.desk).forget();
        takes(&self.desk, "a.md");
        puts(&self.desk, "other.md", &text);
        links(&self.desk, "a.md", "other.md");
        for replacing in [None, None, Some(has(hash_of(text.as_bytes())))] {
            if let Some(of) = self.open.iter().position(|it| it.real == "a.md")
                && let Some(doc) = self.doc(of)
            {
                let rev = self.desk.model()[Docs].doc(doc).unwrap().rev;
                self.asks(DocSave { doc, rev, replacing });
            }
            hint(&mut self.desk);
            self.works(false);
            assert_eq!(gets(&self.desk, "other.md").as_ref(), Some(&text), "it was written through a link");
        }
        takes(&self.desk, "a.md");
        let text = self.next("turned back", "a.md");
        self.writes("a.md", Some(&text));
    }
    /// Whoever wants to end the core asks whether all is kept. Then nothing is lost, not even what was typed just now.
    fn quits(&mut self, power: bool) {
        self.desk.does(hurry);
        let cores = self.desk.cores();
        for _ in 0..50 {
            match are_kept(self.desk.model()) {
                Kept::All => {
                    self.reached.insert("quit");
                    return self.restarts(power, 0);
                }
                Kept::Never(doc, _) => {
                    let of = self.open.iter().find(|it| it.doc == doc).unwrap();
                    return assert!(is_secret(of.real) && self.is_unsaved(doc), "{} could be kept", of.real);
                }
                Kept::NotYet => {}
            }
            self.desk.later(Duration::ZERO);
            let job = ["Keeps", "Clears"].into_iter().find(|job| self.desk.is_at_work(job)).expect("somebody sees to it");
            self.desk.works(job);
            if self.desk.cores() != cores {
                return self.begins_again(2000);
            }
        }
        panic!("it is never kept");
    }
    /// Nothing comes back from the disk with the files. Our own copies don't wait for that.
    fn hangs(&mut self, power: bool) {
        steps(&self.desk).forget();
        if let Some(copy) = self.rows().1.into_iter().next() {
            self.begins_with(DocRecover { copy, action: RecoverAction::Discard });
        }
        if let Some(doc) = self.doc(0) {
            let rev = self.desk.model()[Docs].doc(doc).unwrap().rev;
            self.begins_with(DocSave { doc, rev, replacing: None });
        }
        (0..self.open.len()).for_each(|of| self.types(of));
        for _ in 0..20 {
            later(&mut self.desk, 100);
            self.works(true);
        }
        self.reached.insert("hung");
        self.restarts(power, 2000);
    }
    fn types(&mut self, of: usize) {
        if let Some(doc) = self.doc(of) {
            let text = self.next("mine", self.open[of].real);
            types(&mut self.desk, doc, &text);
            self.has_texts();
        }
    }
    fn does(&mut self, what: &Does) {
        let some = |of: &usize, it: &Self| of % it.open.len();
        let doc = |of: &usize, it: &Self| it.doc(some(of, it)).map(|doc| (some(of, it), doc, it.desk.model()[Docs].doc(doc).unwrap().rev));
        match what {
            Does::Types(of) => self.types(some(of, self)),
            Does::Waits(ms) => {
                for _ in 0..ms / 100 {
                    later(&mut self.desk, 100);
                    self.works(false);
                }
            }
            Does::Saves { of, replaces, meanwhile } => {
                let Some((of, doc, rev)) = doc(of, self) else { return };
                let real = self.open[of].real;
                let there = gets(&self.desk, real);
                let replacing = replaces.then(|| there.as_ref().map_or(NOTHING, |text| has(hash_of(text.as_bytes()))));
                self.saw.extend(there.filter(|_| *replaces));
                self.begins_with(DocSave { doc, rev, replacing });
                if *meanwhile {
                    let text = self.next("theirs", real);
                    self.writes(real, Some(&text));
                    self.reached.insert("written meanwhile");
                }
                self.works(false);
            }
            Does::Writes { real, hint: is_told } => {
                let text = self.next("theirs", REALS[*real]);
                self.writes(REALS[*real], Some(&text));
                if *is_told {
                    hint(&mut self.desk);
                }
                self.works(false);
            }
            Does::Deletes(real) => {
                if gets(&self.desk, REALS[*real]).is_some() {
                    self.writes(REALS[*real], None);
                }
                hint(&mut self.desk);
                self.works(false);
            }
            Does::Reloads(of) => {
                let Some((of, doc, rev)) = doc(of, self) else { return };
                let (under, now) = (self.under(of, doc), self.now());
                if self.asks(DocReload { doc, losing: Some(rev) }) && !self.is_unsaved(doc) {
                    self.bared.extend(under.map(|text| (text, Some(now))));
                }
            }
            Does::Keeps(of) => {
                // (what they were told of is what they decide about)
                hint(&mut self.desk);
                if self.works(false)
                    && let Some((of, doc, _)) = doc(of, self)
                {
                    self.saw.extend(gets(&self.desk, self.open[of].real));
                    self.asks(DocKeep { doc });
                }
            }
            Does::Closes { of, losing } => {
                let Some((of, doc, rev)) = doc(of, self) else { return };
                let (is_lost, real, under) = (*losing && self.is_unsaved(doc), self.open[of].real, self.under(of, doc));
                if self.asks(DocClose { doc, which: OrAll::ALL, losing: losing.then_some(rev) }) && !is_open(&self.desk, doc) {
                    self.reached.insert("closed");
                    if is_lost {
                        self.bared.extend(under.map(|text| (text, None)));
                        self.gives_up(real);
                        self.opens(self.typed % SITES.len());
                    }
                }
            }
            Does::Opens(site) => self.opens(*site),
            Does::Restores(n) => {
                let Some((copy, text, site)) = self.one_of(*n) else { return };
                let is_typed_in = |it: &&Open| it.real == SITES[site].1 && is_open(&self.desk, it.doc) && self.is_unsaved(it.doc);
                let is_typed_in = self.open.iter().find(is_typed_in).is_some();
                if let Some(Ok(_)) = self.recovers(&copy, RecoverAction::Restore) {
                    assert!(!is_typed_in, "it took the place of a text that wasn't saved");
                    if let Some(text) = text {
                        self.offered.remove(&text);
                        self.given_up.insert(text);
                        self.reached.insert("restored");
                    } else {
                        self.brought.insert((self.desk.cores(), self.left[&copy].clone()));
                    }
                    self.opens(site);
                }
            }
            Does::Discards(n) => {
                let Some((copy, text, _)) = self.one_of(*n) else { return };
                // (if the core is killed right then, it is one or the other)
                self.given_up.extend(text.clone());
                let is_kept = self.offered.clone();
                text.iter().for_each(|text| _ = self.offered.remove(text));
                let done = self.recovers(&copy, RecoverAction::Discard);
                if done.as_ref().is_some_and(Result::is_err) {
                    self.offered = is_kept;
                }
                if text.is_none() && (matches!(done, Some(Ok(_))) || gets(&self.desk, &copy).is_none()) {
                    let copies = texts(&self.desk);
                    self.trashed.extend(self.left.remove(&copy).filter(|text| !copies.contains(text)));
                    self.reached.insert("trashed");
                }
            }
            Does::Leaves { secret } => {
                let real = if *secret { ".env" } else { "a.md" };
                let (name, text) = (format!(".{real}{LEFT}{:x}.tmp", self.left.len() % 16), self.next("left", real));
                puts(&self.desk, &name, &text);
                self.left.insert(name, text);
            }
            Does::Turns => self.turns(),
            Does::Syncs(it) => {
                self.syncs = *it;
                mode(&self.desk, if *it { 0o755 } else { 0o300 });
            }
            Does::Hangs { power } => self.hangs(*power),
            Does::Quits { power } => self.quits(*power),
            Does::Ends { power } => self.restarts(*power, 2000),
            Does::DiesAfter(after, power) => {
                self.desk.there.0.borrow_mut().loses_power = *power;
                steps(&self.desk).dies_in_all(usize::from(*after));
            }
        }
        self.desk.hears(&mut self.me);
        let texts: BTreeSet<_> = self.rows().0.into_values().collect();
        assert!(self.offered.is_subset(&texts), "an offered copy went by itself: {:?}, {texts:?}", self.offered);
        let gone: Vec<_> = self.left.keys().filter(|name| gets(&self.desk, name).is_none()).collect();
        assert!(gone.is_empty(), "nobody put {gone:?} into the Trash");
        let mut files: Vec<_> = self.desk.model()[Docs].open.iter().map(|(_, doc)| &doc.opened.real).collect();
        files.sort();
        assert!(files.windows(2).all(|two| two[0] != two[1]), "two documents of one file");
    }
}
/// So many of the usual number of orders, each on a desk of its own. What happened in them: `all_happened`.
fn in_any_order(part: u32, desk: impl Fn() -> Desk) -> BTreeSet<&'static str> {
    let reached = RefCell::new(BTreeSet::new());
    let config = ProptestConfig { cases: ProptestConfig::default().cases / part, failure_persistence: None, ..ProptestConfig::default() };
    let done = TestRunner::new(config).run(&prop::collection::vec(does(), 1..40), |all| {
        let mut judge = Judge::new(desk());
        all.iter().for_each(|what| judge.does(what));
        judge.restarts(true, 2000);
        reached.borrow_mut().extend(judge.reached);
        Ok(())
    });
    done.unwrap_or_else(|why| panic!("{why}"));
    reached.into_inner()
}
fn all_happened(mut reached: BTreeSet<&'static str>) {
    // (these are too rare for each run: `a_power_cut_takes_only_what_was_given_up` is about them)
    reached.retain(|it| !["bared", "in the Trash"].contains(it));
    let all = ["began again", "closed", "hung", "killed in the middle", "quit", "restored", "saved", "saved for now", "trashed", "written meanwhile"];
    assert_eq!(reached, all.into());
}
#[test]
fn what_was_typed_two_seconds_ago_is_there_whatever_happens() {
    // (beside each other: each has a disk of its own)
    let half = || in_any_order(4, || desk_with("a.md", ""));
    let reached = std::thread::scope(|scope| {
        let halves = [half; 2].map(|half| scope.spawn(half));
        halves.into_iter().flat_map(|it| it.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect()
    });
    all_happened(reached);
}
/// What the judge lets go, and nothing beside it.
#[test]
fn a_power_cut_takes_only_what_was_given_up() {
    use self::Does::*;
    let (closes, cut, killed) = (|| Closes { of: 0, losing: true }, || Ends { power: true }, || Ends { power: false });
    let saved = || vec![Syncs(false), Types(0), Waits(600), Saves { of: 0, replaces: false, meanwhile: false }, Waits(899), Waits(899), Waits(899)];
    let brought = || vec![Leaves { secret: false }, Types(0), Hangs { power: false }, Restores(1)];
    for (first, last, may_go) in [
        (saved(), vec![cut()], None),
        (saved(), vec![Types(0), closes(), Opens(0), cut()], Some("bared")),
        (saved(), vec![Types(0), Reloads(0), cut()], Some("bared")),
        (saved(), vec![Types(0), Reloads(0), Waits(600), cut()], None),
        (saved(), vec![Types(0), Waits(600), Waits(899), Waits(899), cut()], None),
        (saved(), vec![Types(0), closes(), Opens(0), killed()], None),
        (brought(), vec![Discards(1), cut()], Some("in the Trash")),
        (brought(), vec![Discards(1), killed()], Some("in the Trash")),
        (brought(), vec![Waits(600), Discards(1), cut()], None),
    ] {
        let mut judge = Judge::new(desk_with("a.md", ""));
        first.iter().chain(&last).for_each(|what| judge.does(what));
        assert_eq!(judge.reached.iter().find(|it| ["bared", "in the Trash"].contains(it)), may_go.as_ref(), "{last:?}");
    }
}
/// The same with this machine's own disk, which syncs for each copy: so only by hand, and never on somebody's Mac.
/// `cargo nextest run --run-ignored only -p deckhand-docs on_this_machines_own_disk_too`
#[test]
#[ignore = "needs: a disk that may sync thousands of times, so never somebody's Mac"]
fn it_is_there_on_this_machines_own_disk_too() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let reached = in_any_order(4, || {
        let _ = std::fs::set_permissions(root.join(&path("")[1..]), std::fs::Permissions::from_mode(0o755));
        for folder in [&HOME[1..], "w"] {
            let _ = std::fs::remove_dir_all(root.join(folder));
        }
        for folder in [&path("")[1..], "w/private"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        Desk::on_this_machine(&root)
    });
    all_happened(reached);
}

#[test]
fn doc_image_streams_only_a_picture_named_by_the_current_open_text() {
    use deckhand_protocol::{command::files::DocImage, image::ImageKind, limits::IMAGE_BYTES_MAX};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join(&path("shots")[1..])).unwrap();
    let mut desk = Desk::on_this_machine(&root);
    let who = begins(&mut desk);
    let picture = "shots/a b&雪#1.bin";
    put(&desk, &format!("![one](<{picture}> \"title\") ![](../escape) ![](link) ![](.env) ![](big) ![](bad) ![](shots)\n`![](hidden)`\n```\n![](hidden)\n```"));
    let gif = "GIF89adata";
    for name in [picture, "../escape", ".env", "hidden"] {
        puts(&desk, name, gif);
    }
    puts(&desk, "bad", "<svg/>");
    links(&desk, "link", "../escape");
    puts(&desk, "big", gif);
    std::fs::OpenOptions::new().write(true).open(site(&desk, "big").path()).unwrap().set_len(IMAGE_BYTES_MAX + 1).unwrap();
    let target = by_path(&desk, &who, &site(&desk, "a.md"));
    let mut page = Page::of(&mut desk, who, target);
    let doc = page.doc;
    let mut get = |doc, source: &str| {
        desk.asks(&mut page.who, DocImage { doc, source: source.into() });
        if desk.is_at_work("ImageRead") {
            desk.works("ImageRead");
        }
        last_answer(&mut desk, &mut page.who).map(|answer| {
            let reply = answer.read::<DocImage>().unwrap();
            (reply.kind, desk.bytes(page.who.link, &reply.image))
        })
    };
    assert_eq!(get(doc, picture), Ok((ImageKind::Gif, gif.as_bytes().to_vec())));
    assert_eq!(get(DocId::here(999), picture), Err(ErrorCode::NotFound));
    assert_eq!(get(doc, "hidden"), Err(ErrorCode::NotInDocument));
    assert_eq!(get(doc, "bad"), Err(ErrorCode::NotAnImage));
    assert_eq!(get(doc, "big"), Err(ErrorCode::TooLarge));
    for denied in ["../escape", "link", ".env", "shots"] {
        assert!(get(doc, denied).is_err(), "{denied}");
    }
}
