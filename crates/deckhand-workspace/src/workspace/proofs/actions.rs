//! File acts through a real command, with a disk that somebody else can change between turns.

use super::*;
use deckhand_protocol::command::{CommandArgs, files::*};

pub(super) fn here() -> (Desk, Someone, Disk) {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    let mut who = desk.window();
    desk.watch(&mut who, &[ViewName::Confirmations]);
    let disk = files(&desk);
    (desk, who, disk)
}
pub(super) fn work(desk: &mut Desk) {
    for _ in 0..100 {
        if !desk.is_at_work("") {
            return;
        }
        desk.works("");
    }
    panic!("work didn't end");
}
pub(super) fn yes(desk: &mut Desk, who: &mut Someone) -> String {
    let (ask, words, token) = desk.question(who).expect("the user is asked");
    desk.asks(who, ConfirmAccept { ask, token });
    desk.hears(who);
    words
}
pub(super) fn end<C: CommandArgs>(desk: &mut Desk, who: &mut Someone) -> Result<C::Reply, ErrorCode> {
    work(desk);
    let answers: Vec<_> = desk
        .hears(who)
        .into_iter()
        .filter_map(|message| match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer.read::<C>().map_err(|why| why.code())),
            _ => None,
        })
        .collect();
    assert_eq!(answers.len(), 1, "{answers:?}");
    answers.into_iter().next().unwrap()
}
pub(super) fn run<C: CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, ErrorCode> {
    desk.hears(who);
    desk.asks(who, command);
    end::<C>(desk, who)
}
fn trash(names: &[&str]) -> FileTrash {
    FileTrash { paths: names.iter().map(|name| arg(&format!("/w/site/{name}"))).collect(), undoable: Some(true) }
}
#[test]
fn a_batch_checks_every_name_and_tells_the_truth_about_each_move() {
    let (mut desk, mut who, disk) = here();
    disk.ignores_case(true);
    disk.put("/w/site/a", "one");
    disk.name("/w/site/a", "/w/site/b");
    disk.put("/w/site/d/c", "two");
    disk.put("/w/site/e", "three");
    for last in ["gone", ".git", "../other", "d"] {
        UNSAVED.set((last == "d").then(|| place("/w/site/d/c")));
        assert!(run(&mut desk, &mut who, trash(&["a", last])).is_err());
        assert!(disk.get("/w/site/a").is_some());
    }
    UNSAVED.set(None);
    desk.asks(&mut who, trash(&["d/c", "a", "A", "e", "d", "b"]));
    desk.works("Inspect");
    disk.put_anew("/w/site/e", "mine");
    let got = end::<FileTrash>(&mut desk, &mut who).unwrap();
    assert_eq!(got.trashed.iter().map(|it| it.path.as_str()).collect::<Vec<_>>(), ["/w/site/a", "/w/site/d", "/w/site/b"]);
    assert_eq!(got.failed.iter().map(|it| it.path.as_str()).collect::<Vec<_>>(), ["/w/site/e"]);
    assert_eq!(disk.get("/w/site/e").unwrap(), b"mine");
    for it in got.trashed {
        assert!(disk.thing(it.path.as_str()).is_none());
        let back = FileRestore { trash: it.trash.unwrap() };
        assert_eq!(run(&mut desk, &mut who, back.clone()).unwrap().path, it.path);
        assert!(run(&mut desk, &mut who, back).is_err());
    }
    assert_eq!(disk.get("/w/site/d/c").unwrap(), b"two");
}
#[test]
fn consent_is_for_the_very_item_not_just_its_name() {
    let (mut desk, mut who, disk) = here();
    disk.has_the_systems_trash(false);
    disk.put("/w/site/a", "before");
    desk.asks(&mut who, trash(&["a"]));
    work(&mut desk);
    disk.put_anew("/w/site/a", "after");
    yes(&mut desk, &mut who);
    work(&mut desk);
    assert_eq!(disk.get("/w/site/a").unwrap(), b"after");
    yes(&mut desk, &mut who);
    let got = end::<FileTrash>(&mut desk, &mut who).unwrap();
    assert!(got.trashed[0].trash.is_none());
}
#[test]
pub(super) fn only_the_last_two_hundred_items_of_this_run_come_back() {
    let (mut desk, mut who, disk) = here();
    let names = (0..201).map(|n| n.to_string()).collect::<Vec<_>>();
    let mut ids = vec![];
    for group in names.chunks(200) {
        for name in group {
            disk.put(format!("/w/site/{name}"), "a");
        }
        let command = trash(&group.iter().map(String::as_str).collect::<Vec<_>>());
        let moved = run(&mut desk, &mut who, command).unwrap();
        ids.extend(moved.trashed.into_iter().map(|it| it.trash.unwrap()));
    }
    let restore = |i: usize| FileRestore { trash: ids[i] };
    assert!(run(&mut desk, &mut who, restore(0)).is_err());
    disk.put("/w/site/1", "somebody else's");
    assert!(run(&mut desk, &mut who, restore(1)).is_err());
    assert_eq!(disk.get("/w/site/1").unwrap(), b"somebody else's");
    disk.delete("/w/site/1");
    run(&mut desk, &mut who, restore(1)).unwrap();
    desk.restart(Ends::Killed);
    let mut who = desk.window();
    assert!(run(&mut desk, &mut who, restore(200)).is_err());
}
#[test]
fn a_move_there_and_back_preserves_the_file_and_never_replaces_another() {
    let (mut desk, mut who, disk) = here();
    let (a, b) = (arg("/w/site/d/a"), arg("/w/site/new/b"));
    run(&mut desk, &mut who, FileCreateFolder { path: arg("/w/site/d") }).unwrap();
    run(&mut desk, &mut who, FileCreate { path: a.clone() }).unwrap();
    disk.put(a.as_str(), "first");
    let before = disk.thing(a.as_str());
    let mv = FileMove { from: a.clone(), to: b.clone() };
    run(&mut desk, &mut who, mv.clone()).unwrap();
    run(&mut desk, &mut who, FileMove { from: b.clone(), to: a.clone() }).unwrap();
    assert_eq!(disk.thing(a.as_str()), before);
    disk.put(b.as_str(), "mine");
    assert!(run(&mut desk, &mut who, mv).is_err());
    assert_eq!(disk.get(b.as_str()).unwrap(), b"mine");
    disk.link("/w/site/escape", "/outside");
    disk.folder("/outside");
    assert!(run(&mut desk, &mut who, FileCreate { path: arg("/w/site/escape/new") }).is_err());
    assert!(disk.thing("/outside/new").is_none());
}
#[test]
fn a_copy_names_everything_it_left_out_and_never_follows_a_link() {
    let (mut desk, mut who, disk) = here();
    disk.put("/w/site/src/a", "a");
    disk.put("/w/site/src/.GiT/config", "not copied");
    disk.put("/outside/a", "untouched");
    disk.link("/w/site/src/link", "/outside");
    disk.pipe("/w/site/src/pipe");
    let copy = FileCopy { from: arg("/w/site/src"), to: arg("/w/site/src"), unique: Some(true) };
    let got = run(&mut desk, &mut who, copy.clone()).unwrap();
    assert_eq!((got.path.as_str(), got.copied.get(), got.skipped.len()), ("/w/site/src copy", 3, 2));
    assert!(disk.thing("/w/site/src copy/link").unwrap().link.is_some());
    assert!(disk.get("/w/site/src copy/.GiT/config").is_none());
    disk.has_room(Some(1));
    let got = run(&mut desk, &mut who, copy).unwrap();
    assert!(got.stopped.is_some());
    assert_eq!((got.copied.get(), got.failed.len()), (1, 2));
    assert_eq!(disk.get("/outside/a").unwrap(), b"untouched");
}

#[test]
fn the_browser_copies_on_its_own_device_and_restore_checks_the_note() {
    let (mut desk, mut who, disk) = here();
    let root = place("/w/site");
    desk.does(|cx| cx.show_folder(&root));
    let mut page = desk.browser();
    let handle = desk.model().engine.handle(&root).unwrap();
    disk.put("/w/site/notes", "text");
    let got = run(&mut desk, &mut page, FileCopyPath { path: arg(&format!("{handle}/notes")) }).unwrap();
    assert_eq!(got.text.as_str(), "/w/site/notes");
    for name in ["notes", "changed", "folder"] {
        let at = format!("/w/site/{name}");
        if name == "folder" {
            disk.folder(&at)
        } else {
            disk.put(&at, "text")
        }
        let id = run(&mut desk, &mut who, trash(&[name])).unwrap().trashed[0].trash.unwrap();
        let bin = format!("{HOME}/.local/share/Trash");
        match name {
            "notes" => disk.put(format!("{bin}/info/notes.trashinfo"), "another note"),
            "changed" => disk.put(format!("{bin}/files/changed"), "another text"),
            _ => disk.put(format!("{bin}/files/folder/.DS_Store"), "metadata"),
        }
        let got = run(&mut desk, &mut page, FileRestore { trash: id });
        assert_eq!(got.is_ok(), name == "folder", "{got:?}");
        assert_eq!(disk.thing(&at).is_some(), name == "folder");
    }
}

#[test]
fn a_copy_that_loses_its_core_never_exposes_half_a_file() {
    let mut killed = 0;
    for step in 0..35 {
        let (mut desk, mut who, disk) = here();
        for name in ["a", "b/c"] {
            disk.put(format!("/w/site/src/{name}"), "a whole text")
        }
        desk.asks(&mut who, FileCopy { from: arg("/w/site/src"), to: arg("/w/site/out"), unique: None });
        desk.works("InspectCopy");
        disk.dies(step);
        desk.works("Copy {");
        let finished = disk.is_well();
        if !finished {
            killed += 1;
        }
        for name in ["a", "b/c"] {
            let source = disk.get(format!("/w/site/src/{name}"));
            assert_eq!(source.as_deref(), Some(&b"a whole text"[..]));
            let made = disk.get(format!("/w/site/out/{name}"));
            if made.is_some() || finished {
                assert_eq!(made, source)
            }
        }
        if finished {
            break;
        }
    }
    assert!(killed >= 3);
}

#[test]
fn a_move_follows_open_folders_and_the_window_reveals_the_new_file() {
    use deckhand_protocol::message::CallWhat;
    let mut desk = Desk::new();
    files(&desk).put("/w/site/before/note", "mine");
    let mut who = trees::a_window(&mut desk, "/w/site");
    trees::opens(&mut desk, &mut who, "/w/site/before", true).unwrap();
    run(&mut desk, &mut who, FileMove { from: arg("/w/site/before"), to: arg("/w/site/after") }).unwrap();
    assert_eq!(trees::rows(&mut desk, &mut who), ["after/", "  note"]);
    let path = arg("/w/site/after/note");
    desk.asks(&mut who, FileRevealOutside { path: path.clone() });
    work(&mut desk);
    let call = desk.hears(&mut who).into_iter().find_map(|m| if let CoreMessage::Call(it) = m { Some(it) } else { None }).unwrap();
    assert!(matches!(call.what,CallWhat::Reveal(it) if it.path.as_str()==path.as_str()));
    desk.answers(&who, call.call, Final::ok::<FileRevealOutside>(&deckhand_protocol::command::desk::Done {}));
    end::<FileRevealOutside>(&mut desk, &mut who).unwrap();
}

#[test]
fn no_copy_through_a_replaced_parent_or_over_an_existing_target() {
    let (mut desk, mut who, disk) = here();
    disk.put("/outside/a", "private");
    disk.put("/w/site/from/a", "source");
    disk.put("/w/site/to/a", "kept");
    let copy = FileCopy { from: arg("/w/site/from/a"), to: arg("/w/site/to/a"), unique: None };
    assert_eq!(run(&mut desk, &mut who, copy.clone()).unwrap_err(), ErrorCode::AlreadyExists);
    assert_eq!(disk.get("/w/site/to/a").unwrap(), b"kept");
    disk.delete("/w/site/to/a");
    desk.asks(&mut who, copy);
    desk.works("InspectCopy");
    disk.rename("/w/site/from", "/w/site/kept");
    disk.link("/w/site/from", "/outside");
    assert_eq!(end::<FileCopy>(&mut desk, &mut who).unwrap_err(), ErrorCode::Stale);
    assert!(disk.thing("/w/site/to/a").is_none());
    disk.put("/outside/.env", "not copied");
    let copy = FileCopy { from: arg("/outside"), to: arg("/w/site/import"), unique: None };
    let got = run(&mut desk, &mut who, copy).unwrap();
    assert_eq!(got.skipped.len(), 1);
    assert!(disk.thing("/w/site/import/.env").is_none());
    assert_eq!(disk.get("/w/site/import/a").unwrap(), b"private");
}

#[test]
fn a_batch_never_acts_on_its_first_name_until_the_last_one_is_checked() {
    let (mut desk, mut who, disk) = here();
    let names = (0..500).map(|i| format!("/w/site/{i}")).collect::<Vec<_>>();
    for at in &names[..499] {
        disk.put(at, "text")
    }
    let mut paths = names.iter().map(|at| arg(at)).collect::<Vec<_>>();
    let command = |paths| FileTrash { paths, undoable: Some(true) };
    assert_eq!(run(&mut desk, &mut who, command(paths.clone())).unwrap_err(), ErrorCode::NotFound);
    assert!(names[..499].iter().all(|path| disk.thing(path).is_some()));
    disk.put(&names[499], "text");
    paths.push(paths[0].clone());
    assert_eq!(run(&mut desk, &mut who, command(paths.clone())).unwrap_err(), ErrorCode::BadArguments);
    paths.pop();
    desk.asks(&mut who, command(paths));
    desk.works("InspectTrash");
    let (ask, words, _) = desk.question(&mut who).unwrap();
    assert!(words.len() < 310 && words.contains("495 more"));
    desk.asks(&mut who, deckhand_protocol::command::desk::ConfirmCancel { ask });
    assert!(names.iter().all(|path| disk.thing(path).is_some()));
}

#[test]
fn a_running_tab_and_a_late_collision_leave_the_originals_alone() {
    let (mut desk, mut who, disk) = here();
    disk.put("/w/site/runs/nested/file", "ours");
    let at = arg("/w/site/runs");
    let mv = FileMove { from: at, to: arg("/w/site/other") };
    world::RUNNING.set(Some(place("/w/site/runs/nested")));
    assert_eq!(run(&mut desk, &mut who, mv.clone()).unwrap_err(), ErrorCode::Busy);
    assert_eq!(run(&mut desk, &mut who, trash(&["runs"])).unwrap_err(), ErrorCode::Busy);
    world::RUNNING.set(None);
    desk.asks(&mut who, mv);
    desk.works("Inspect");
    disk.put("/w/site/other", "another");
    assert!(end::<FileMove>(&mut desk, &mut who).is_err());
    assert_eq!(disk.get("/w/site/other").unwrap(), b"another");
    assert_eq!(disk.get("/w/site/runs/nested/file").unwrap(), b"ours");
}

#[test]
fn trash_reserves_a_new_name_and_never_overwrites_somebody_elses_note() {
    let (mut desk, mut who, disk) = here();
    let info = format!("{HOME}/.local/share/Trash/info/a.trashinfo");
    disk.put(&info, "mine");
    disk.put("/w/site/a", "yours");
    let receipt = run(&mut desk, &mut who, trash(&["a"])).unwrap();
    let note = format!("{HOME}/.local/share/Trash/info/a.2.trashinfo");
    assert!(disk.get(&note).is_some());
    run(&mut desk, &mut who, FileRestore { trash: receipt.trashed[0].trash.unwrap() }).unwrap();
    assert!(disk.get(&note).is_none());
    assert_eq!(disk.get(&info).unwrap(), b"mine");
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(16))]
    #[test]
    fn copies_across_a_full_disk_match_their_receipts(sizes in proptest::collection::vec(1usize..32,1..8),room in 1u64..100,case in proptest::bool::ANY) {
        let (mut desk,mut who,disk)=here();
        disk.ignores_case(case);
        for (i,n) in sizes.iter().enumerate(){disk.put(format!("/w/site/src/{i}"),vec![b'x';*n]);}
        disk.name("/w/site/src/0","/w/site/src/also");
        disk.link("/w/site/src/link","/elsewhere");
        disk.put("/w/site/src/locked/text","private");disk.mode("/w/site/src/locked",0);
        disk.has_room(Some(room));
        let got=run(&mut desk,&mut who,FileCopy{from:arg("/w/site/src"),to:arg("/w/site/dst"),unique:None}).unwrap();
        let mut made=1;
        for name in (0..sizes.len()).map(|n|n.to_string()).chain(["also".into(),"link".into(),"locked".into()]){
            let to=format!("/w/site/dst/{name}");
            let from=format!("/w/site/src/{name}");
            assert!(disk.thing(&from).is_some());
            if disk.thing(&to).is_some(){made+=1;assert_eq!(disk.get(&to),disk.get(&from));}
            else {assert!(got.failed.iter().any(|it|it.path.as_str()==name));}
        }
        assert_eq!(got.copied.get(),made);
    }
}

#[test]
fn a_browser_cannot_rename_a_sign_in_or_a_folder_above_it() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/home/ada"]);
    let root = place("/home/ada");
    desk.does(|cx| cx.show_folder(&root));
    let handle = desk.model().engine.handle(&root).unwrap();
    let name = |file: &str| arg(&format!("{handle}/{file}"));
    let mut who = desk.browser();
    let disk = files(&desk);
    disk.ignores_case(true);
    disk.put("/home/ada/.pi/agent/auth.json", "{}");
    disk.put("/home/ada/.credentials.json", "{}");
    for (from, to) in [(".credentials.json", ".CREDENTIALS.JSON"), (".CREDENTIALS.JSON", "text"), (".pi", "plain")] {
        let cmd = FileMove { from: name(from), to: name(to) };
        let from = format!("/home/ada/{from}");
        let before = disk.itself(&from);
        assert_eq!(run(&mut desk, &mut who, cmd).unwrap_err(), ErrorCode::CredentialsFile, "{from}");
        assert_eq!(disk.itself(&from), before);
    }
    // Project-local sign-ins aren't in the configured list of account folders.
    use crate::engine::io::files::{Files as _, Over};
    disk.put("/home/ada/x/.codex/auth.json", "{}");
    let moved = [("x/.codex", "x/codex"), ("x", "y")].map(|(from, to)| run(&mut desk, &mut who, FileMove { from: name(from), to: name(to) }).err());
    assert_eq!(moved, [Some(ErrorCode::CredentialsFile); 2]);
    let auth = place("/home/ada/x/.codex/auth.json");
    assert_eq!(disk.files().read(&auth, 32, Over::Refuse).err().map(|why| why.code()), Some(ErrorCode::CredentialsFile));
    disk.put("/home/ada/other/.pi/agent/auth.json", "{}");
    assert_eq!(run(&mut desk, &mut who, FileMove { from: name("other/.pi"), to: name("other/plain") }).unwrap_err(), ErrorCode::CredentialsFile);
    disk.put("/home/ada/free/nested/readme", "text");
    run(&mut desk, &mut who, FileMove { from: name("free"), to: name("moved") }).unwrap();
    desk.asks(&mut who, FileMove { from: name("moved"), to: name("back") });
    desk.works("Inspect");
    disk.put("/home/ada/moved/nested/.credentials.json", "{}");
    assert_eq!(end::<FileMove>(&mut desk, &mut who).unwrap_err(), ErrorCode::CredentialsFile);
    disk.put("/home/ada/readme", "text");
    run(&mut desk, &mut who, FileMove { from: name("readme"), to: name("README") }).unwrap();
}

#[test]
fn case_only_rename_and_copy_limits_are_decided_before_writing() {
    let (mut desk, mut who, disk) = here();
    disk.ignores_case(true);
    disk.put("/w/site/readme.md", "text");
    run(&mut desk, &mut who, FileMove { from: arg("/w/site/readme.md"), to: arg("/w/site/README.md") }).unwrap();
    assert_eq!(disk.itself("/w/site/readme.md").unwrap().file_name().unwrap(), "README.md");
    disk.put(format!("/w/site/deep/{}a", "d/".repeat(25)), "text");
    let copy = FileCopy { from: arg("/w/site/deep"), to: arg("/w/site/new"), unique: None };
    assert_eq!(run(&mut desk, &mut who, copy.clone()).unwrap_err(), ErrorCode::TooLarge);
    assert!(disk.thing("/w/site/new").is_none());
    assert_eq!(run(&mut desk, &mut who, FileCopy { to: arg("/w/site/deep/child"), ..copy }).unwrap_err(), ErrorCode::BadArguments);
}

#[test]
fn agent_approval_includes_the_preflight_and_one_yes_is_enough() {
    for level in [Level::Balanced, Level::Strict] {
        let (mut desk, mut window, disk) = here();
        desk.may(1, level, Some(Reach::AllLocal));
        let mut agent = desk.program(for_agent(1));
        disk.put("/w/site/a", "text");
        let to = arg("/w/site/b");
        desk.asks(&mut agent, FileCopy { from: arg("/w/site/a"), to: to.clone(), unique: None });
        work(&mut desk);
        assert!(disk.get(to.as_str()).is_none());
        assert!(yes(&mut desk, &mut window).contains("/w/site/b"));
        end::<FileCopy>(&mut desk, &mut agent).unwrap();
        assert_eq!(disk.get(to.as_str()).unwrap(), b"text");
        desk.asks(&mut agent, trash(&["b"]));
        work(&mut desk);
        assert!(yes(&mut desk, &mut window).contains("Undo may be unavailable"));
        end::<FileTrash>(&mut desk, &mut agent).unwrap();
        assert!(disk.get(to.as_str()).is_none());
    }
}
