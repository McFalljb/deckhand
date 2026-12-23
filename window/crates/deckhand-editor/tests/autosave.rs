//! Saves nobody asked for, and what the user's save does to the text first, in a window without a screen
//! against a reference core. And the settings, which open editors follow.
#![cfg(target_os = "macos")]

mod common;

use std::time::Duration;

use common::desk::Desk;
use common::{Core, Rng, side_by_side};
use deckhand_editor::code_editor::CodeEditorView;
use deckhand_editor::doc_store::{Document, PAUSE, RULES_WAIT, Recoverable};
use deckhand_editor::doc_sync::DocCommand;
use deckhand_editor::ops::Op;
use deckhand_editor::settings::{Autosave, EditorSettings, FileRules};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, EntityInputHandler as _};

const AGENT: u64 = 3 << 56;
const FILE: &str = "/p/a.ini"; // code, whose grammar is made in no time (Rust's takes an eighth of all these tests)

struct Page {
    desk: Desk,
    window: AnyWindowHandle,
    view: Entity<CodeEditorView>,
    doc: Entity<Document>,
}

fn set(desk: &mut Desk, change: impl FnOnce(&mut EditorSettings)) {
    let store = desk.store.clone();
    let mut settings = desk.cx.update(|cx| EditorSettings::of(cx).clone());
    change(&mut settings);
    desk.cx.update(|cx| store.update(cx, |_, cx| cx.set_global(settings)));
    desk.cx.run_until_parked();
}

/// An editor with the keyboard, of a file whose rules are known.
fn page(text: &str, change: impl FnOnce(&mut EditorSettings)) -> Page {
    let mut desk = Desk::new(Core::new(text));
    set(&mut desk, change);
    page_of(desk)
}

fn page_of(mut desk: Desk) -> Page {
    let (window, view) = desk.editor(FILE);
    let doc = desk.document(FILE, 1);
    let mut page = Page { desk, window, view, doc };
    page.rules(FileRules::default());
    page
}

fn set_rules(desk: &mut Desk, doc: &Entity<Document>, rules: FileRules) {
    desk.cx.update(|cx| {
        doc.update(cx, |d, cx| {
            let asked = d.ask_rules();
            d.set_rules(asked, rules, cx);
        })
    });
}

impl Page {
    fn rules(&mut self, rules: FileRules) {
        set_rules(&mut self.desk, &self.doc, rules);
        self.desk.settle();
    }
    /// The user is asked whether text may go, or was.
    fn deciding(&mut self, on: bool) {
        let store = self.desk.store.clone();
        self.desk.cx.update(|cx| store.update(cx, |s, cx| s.set_deciding(on, cx)));
        self.desk.cx.run_until_parked();
    }
    fn types(&mut self, text: &'static str) {
        self.desk.keys(self.window, |w, cx| w.input(text, cx));
    }
    fn press(&mut self, key: &'static str) {
        self.desk.keys(self.window, |w, cx| w.press(key, cx));
    }
    /// The saves that wait for the core.
    fn saves(&self) -> usize {
        self.desk.sent.borrow().iter().filter(|(_, c)| matches!(c, DocCommand::DocSave { .. })).count()
    }
    fn after(&mut self, time: Duration) {
        self.desk.wait(time);
        self.desk.settle();
    }
    fn disk(&self) -> &str {
        self.desk.core.disk.as_deref().unwrap()
    }
    fn caret(&mut self) -> (usize, usize) {
        self.desk.cx.update(|cx| self.view.read(cx).cursor(cx))
    }
}

const MOMENT: Duration = Duration::from_millis(600);

#[test]
fn a_pause_saves_the_text_as_it_is() {
    let mut p = page("a  \nb", |s| (s.autosave, s.trim_spaces, s.final_newline) = (Autosave::Pause, true, true));
    p.types("x ");
    p.after(MOMENT);
    p.types("y ");
    p.after(MOMENT);
    assert_eq!(p.disk(), "a  \nb", "still typing");
    p.after(MOMENT);
    assert_eq!((p.disk(), p.desk.core.text.as_str()), ("x y a  \nb", "x y a  \nb"), "only saved, whatever a save of the user's does");
    assert!(p.desk.unsaved().is_empty());
    assert_eq!(p.caret(), (1, 5));
    // undo goes back past it, and that is saved too
    let changes = |p: &mut Page, key| {
        p.press(key);
        p.desk.settle();
        p.after(PAUSE);
    };
    changes(&mut p, "cmd-z");
    assert_eq!((p.disk(), p.desk.core.text.as_str()), ("a  \nb", "a  \nb"));
    changes(&mut p, "cmd-shift-z");
    assert_eq!(p.disk(), "x y a  \nb");
    // the user's own save tidies, as a step of its own
    p.press("cmd-s");
    p.desk.settle();
    assert_eq!(p.caret(), (1, 5));
    assert_eq!(p.disk(), "x y a\nb\n");
    changes(&mut p, "cmd-z");
    assert_eq!(p.disk(), "x y a  \nb");
}

#[test]
fn leaving_the_file_saves_it() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Leave);
    p.types("x");
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a\n", "the keyboard is still there");
    p.desk.on(p.window, |w, cx| w.blur(cx));
    p.desk.on(p.window, |_, _| {});
    p.desk.settle();
    assert_eq!(p.disk(), "xa\n");
    // its tab closes
    let editor = p.desk.cx.update(|cx| p.view.read(cx).editor().clone());
    p.desk.on(p.window, |w, cx| editor.update(cx, |e, cx| e.focus(w, cx)));
    p.types("y");
    drop((p.view, editor));
    p.desk.cx.update_window(p.window, |_, window, _| window.remove_window()).unwrap();
    p.desk.settle();
    assert_eq!(p.desk.core.disk.as_deref(), Some("xya\n"));
}

#[test]
fn nothing_is_saved_by_itself_where_it_should_not_be() {
    let pause = |s: &mut EditorSettings| (s.autosave, s.trim_spaces) = (Autosave::Pause, true);
    // off, and turned on over what waits
    let mut p = page("a\n", |_| {});
    p.types("x");
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a\n");
    set(&mut p.desk, pause);
    p.after(PAUSE);
    assert_eq!(p.disk(), "xa\n");

    // a secret, whatever is learned of it later: only the user's own save, of just that text
    let mut p = page("a  \n", pause);
    p.rules(FileRules { secret: true, ..Default::default() });
    p.rules(FileRules::default());
    let by_hand = |p: &mut Page, saved: &str| {
        p.press("cmd-down");
        p.types("x");
        p.after(PAUSE * 5);
        assert_eq!(p.disk(), "a  \n");
        p.press("cmd-s");
        p.desk.settle();
        assert_eq!(p.disk(), saved);
    };
    by_hand(&mut p, "a  \nx");
    // so too one that the core alone knows for one, by a name this window never saw
    let mut core = Core::new("a  \n");
    core.recovery = "excluded_sensitive";
    let mut desk = Desk::new(core);
    set(&mut desk, pause);
    by_hand(&mut page_of(desk), "a  \nx");
    // a file with another name, which it would lose, or on another machine: the user's own save, as any
    let mut p = page("a  \n", pause);
    p.rules(FileRules { by_hand: true, ..Default::default() });
    by_hand(&mut p, "a\nx");

    // a file whose rules are not known yet
    let mut desk = Desk::new(Core::new("a\n"));
    desk.rules = None;
    set(&mut desk, pause);
    let (window, _view) = desk.editor(FILE);
    desk.on(window, |w, cx| w.input("x", cx));
    desk.wait(PAUSE * 5);
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("a\n"));

    // text the core kept of it waits for the user's choice
    let mut p = page("a\n", pause);
    let store = p.desk.store.clone();
    let row = Recoverable { path: FILE.into(), journal_id: "j".into(), ..Default::default() };
    p.desk.cx.update(|cx| store.update(cx, |s, cx| s.on_recoverable(&[row], cx)));
    p.types("x");
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a\n");

    // a file that is gone is not made again
    let mut p = page("a\n", pause);
    p.desk.core.disk = None;
    p.types("x");
    p.after(PAUSE);
    p.types("y");
    p.desk.settle();
    p.desk.wait(PAUSE * 5);
    assert_eq!(p.saves(), 0, "not asked again");
    assert_eq!((p.desk.core.disk.as_deref(), p.desk.core.text.as_str()), (None, "xya\n"));
    p.press("cmd-s");
    p.desk.settle();
    assert_eq!(p.disk(), "xya\n", "but by the user");
}

#[test]
fn a_file_that_changed_on_disk_stops_it_until_the_user_decides() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    p.types("x");
    p.desk.settle();
    p.desk.core.disk = Some("theirs\n".into()); // nobody was told yet
    p.after(PAUSE);
    assert_eq!((p.disk(), p.desk.core.conflict), ("theirs\n", true));
    p.types("y");
    p.desk.settle();
    p.desk.wait(PAUSE * 5);
    assert_eq!(p.saves(), 0, "not asked again");
    p.desk.on(p.window, |w, cx| w.click("keep", cx));
    p.desk.settle();
    p.after(PAUSE);
    assert_eq!(p.disk(), "xya\n", "the user kept this text");
}

fn composes(p: &mut Page, text: Option<&'static str>) {
    let editor = p.desk.cx.update(|cx| p.view.read(cx).editor().clone());
    p.desk.on(p.window, |window, cx| {
        editor.update(cx, |e, cx| match text {
            Some(text) => e.replace_and_mark_text_in_range(None, text, None, window, cx),
            None => e.replace_text_in_range(None, "日本", window, cx),
        })
    });
}

#[test]
fn a_composition_is_waited_for() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    p.types("x");
    composes(&mut p, Some("にほ"));
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a\n");
    composes(&mut p, None);
    p.after(PAUSE);
    assert_eq!(p.disk(), "x日本a\n");
    // one that ends with nothing
    p.types("y");
    composes(&mut p, Some("に"));
    p.after(PAUSE * 2);
    composes(&mut p, Some(""));
    p.after(PAUSE);
    p.after(PAUSE);
    assert_eq!(p.disk(), "x日本ya\n");
}

/// The question is asked when the save goes, not when the pause is over: what became true while the core had not
/// answered counts, and so it does when the save has to go again.
#[test]
fn what_speaks_against_it_counts_until_it_is_sent() {
    type Against = fn(&mut Page);
    let off: Against = |p| set(&mut p.desk, |s| s.autosave = Autosave::Off);
    let input: Against = |p| composes(p, Some("に"));
    let prompt: Against = |p| p.deciding(true);
    let secret: Against = |p| set_rules(&mut p.desk, &p.doc.clone(), FileRules { secret: true, ..Default::default() });
    for (i, against) in [off, input, prompt, secret].into_iter().enumerate() {
        // the pause is over, and the edit is not answered yet
        let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
        p.types("x");
        p.desk.wait(PAUSE * 2);
        assert_eq!(p.saves(), 0);
        against(&mut p);
        p.desk.settle();
        assert_eq!((p.disk(), p.desk.core.text.as_str()), ("a\n", "xa\n"), "{i}");
        // it is out, and another's edit comes before it
        let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
        p.types("x");
        p.desk.settle();
        p.desk.wait(PAUSE);
        assert_eq!(p.saves(), 1);
        p.desk.agent(AGENT, vec![Op::new(0, 0, "theirs ")]);
        against(&mut p);
        p.desk.settle();
        assert_eq!(p.disk(), "a\n", "{i}");
    }
    // with nothing against it, it goes as soon as it can
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    p.types("x");
    p.desk.wait(PAUSE * 2);
    p.desk.settle();
    assert_eq!(p.disk(), "xa\n");
    p.types("y");
    p.desk.settle();
    p.desk.wait(PAUSE);
    p.desk.agent(AGENT, vec![Op::new(0, 0, "theirs ")]);
    p.desk.settle();
    assert_eq!(p.disk(), "theirs xya\n");
}

#[test]
fn nothing_is_saved_while_the_user_is_asked_whether_it_may_go() {
    for kind in [Autosave::Pause, Autosave::Leave] {
        let mut p = page("a\n", |s| s.autosave = kind);
        p.types("x");
        p.desk.settle();
        // the prompt takes the keyboard
        p.deciding(true);
        p.desk.on(p.window, |w, cx| w.blur(cx));
        p.desk.on(p.window, |_, _| {});
        p.after(PAUSE * 5);
        assert_eq!(p.disk(), "a\n", "{kind:?}");
        // Cancel: it is as before
        p.deciding(false);
        p.after(PAUSE);
        assert_eq!(p.disk(), "xa\n", "{kind:?}");
        // Discard: the window goes with it
        let editor = p.desk.cx.update(|cx| p.view.read(cx).editor().clone());
        p.desk.on(p.window, |w, cx| editor.update(cx, |e, cx| e.focus(w, cx)));
        p.types("y");
        p.desk.settle();
        p.deciding(true);
        let disk = p.disk().to_owned();
        drop((p.view, editor));
        p.desk.cx.update_window(p.window, |_, window, _| window.remove_window()).unwrap();
        p.desk.settle();
        p.desk.wait(PAUSE * 2);
        p.desk.settle();
        assert_eq!(p.desk.core.disk, Some(disk), "{kind:?}");
    }
}

/// Git, or a replace, changes files on the disk, and another begins before it ends.
#[test]
fn nothing_is_saved_by_itself_while_files_are_changed_on_the_disk() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    p.types("x");
    let store = p.desk.store.clone();
    let hold = |p: &mut Page, on| p.desk.cx.update(|cx| store.update(cx, |s, cx| s.hold_saves(on, cx)));
    hold(&mut p, true);
    hold(&mut p, true);
    p.deciding(true);
    p.deciding(false);
    hold(&mut p, false);
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a\n");
    hold(&mut p, false);
    p.after(PAUSE);
    assert_eq!(p.disk(), "xa\n");
}

/// What another client typed is not this user's to save, also when they pressed Undo over it.
#[test]
fn an_undo_that_changed_nothing_owes_no_save() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    p.desk.agent(AGENT, vec![Op::new(0, 0, "theirs ")]);
    for key in ["cmd-z", "cmd-shift-z"] {
        p.press(key);
        p.after(PAUSE * 2);
        assert_eq!((p.disk(), p.desk.core.text.as_str()), ("a\n", "theirs a\n"), "{key}");
    }
    p.types("x");
    p.after(PAUSE);
    assert_ne!(p.disk(), "a\n", "but with this user's");
}

#[test]
fn the_users_save_waits_for_the_projects_word_but_not_long() {
    let open = || {
        let mut desk = Desk::new(Core::new("a  \n"));
        desk.rules = None;
        set(&mut desk, |s| s.trim_spaces = true);
        let (window, _view) = desk.editor(FILE);
        let doc = desk.document(FILE, 1);
        desk.on(window, |w, cx| {
            w.input("x", cx);
            w.press("cmd-s", cx);
        });
        desk.settle();
        assert_eq!(desk.core.disk.as_deref(), Some("a  \n"), "not known yet");
        (desk, doc, window, _view)
    };
    let (mut desk, doc, ..) = open();
    set_rules(&mut desk, &doc, FileRules { final_newline: Some(false), ..Default::default() });
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("xa\n"));
    let (mut desk, doc, ..) = open();
    set_rules(&mut desk, &doc, FileRules { trim_spaces: Some(false), ..Default::default() });
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("xa  \n"));
    let (mut desk, ..) = open();
    desk.wait(RULES_WAIT);
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("xa  \n"), "it never came: as it is");
}

#[test]
fn a_refused_one_takes_back_only_what_it_was_for() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    p.types("x");
    p.desk.settle();
    p.desk.wait(PAUSE);
    p.types("y"); // it is out already
    p.desk.core.refuse_save = Some("the settings are not complete");
    p.desk.settle();
    p.desk.core.refuse_save = None;
    p.after(PAUSE);
    assert_eq!(p.disk(), "xya\n");
    // with nothing typed since, it is not asked again
    p.desk.core.refuse_save = Some("the settings are not complete");
    p.types("z");
    p.after(PAUSE);
    p.desk.core.refuse_save = None;
    p.after(PAUSE * 5);
    assert_eq!((p.disk(), p.saves()), ("xya\n", 0));
}

/// The rules are being read again: the ones before are nothing to save by.
#[test]
fn no_save_goes_by_rules_that_may_be_old() {
    type Answers = fn(&mut Document, u64, u64, &mut gpui_kit::Context<Document>);
    let saved_by = |answers: Answers| {
        let mut p = page("a  \n", |s| s.trim_spaces = true);
        p.types("x");
        p.desk.settle();
        let asked = p.desk.cx.update(|cx| p.doc.update(cx, |d, _| (d.ask_rules(), d.ask_rules())));
        p.press("cmd-s");
        p.desk.settle();
        assert_eq!(p.disk(), "a  \n", "not known yet");
        p.desk.cx.update(|cx| p.doc.update(cx, |d, cx| answers(d, asked.0, asked.1, cx)));
        p.desk.settle();
        p.disk().to_owned()
    };
    fn trim(on: bool) -> FileRules {
        FileRules { trim_spaces: Some(on), ..Default::default() }
    }
    assert_eq!(saved_by(|d, _, last, cx| d.set_rules(last, trim(false), cx)), "xa  \n");
    assert_eq!(saved_by(|d, _, last, cx| d.set_rules(last, FileRules::default(), cx)), "xa\n", "the same as before");
    assert_eq!(saved_by(|d, first, _, cx| d.set_rules(first, trim(true), cx)), "a  \n", "only the last counts");
    // none comes: each save waits its time, and goes as it is
    let mut p = page("a  \n", |s| s.trim_spaces = true);
    p.desk.cx.update(|cx| p.doc.update(cx, |d, _| d.ask_rules()));
    for saved in ["xa  \n", "xxa  \n"] {
        p.types("x");
        p.press("cmd-s");
        p.after(RULES_WAIT);
        assert_eq!(p.disk(), saved);
    }
    // and one by itself waits for them
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    let asked = p.desk.cx.update(|cx| p.doc.update(cx, |d, _| d.ask_rules()));
    p.types("x");
    p.after(PAUSE * 2);
    assert_eq!(p.disk(), "a\n");
    p.desk.cx.update(|cx| p.doc.update(cx, |d, cx| d.set_rules(asked, FileRules::default(), cx)));
    p.after(PAUSE);
    assert_eq!(p.disk(), "xa\n");
}

#[test]
fn a_late_answer_takes_no_newer_ones_place() {
    let mut p = page("a\n", |_| {});
    let of = |size| FileRules { tab_size: Some(size), ..Default::default() };
    let now = p.desk.cx.update(|cx| {
        p.doc.update(cx, |d, cx| {
            let (first, second, third) = (d.ask_rules(), d.ask_rules(), d.ask_rules());
            [(first, 8), (third, 2), (second, 6)].map(|(asked, size)| {
                d.set_rules(asked, of(size), cx);
                d.rules().unwrap().tab_size
            })
        })
    });
    assert_eq!(now, [None, Some(2), Some(2)], "only the one asked for last");
}

#[test]
fn while_a_save_is_out_no_other_waits_behind_it() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    for text in ["1", "2", "3", "4"] {
        p.types(text);
        if text == "1" {
            p.desk.settle();
        }
        p.desk.wait(PAUSE * 2); // the core says nothing to the save
    }
    assert_eq!(p.saves(), 1);
    let mut saves = 0;
    for _ in 0..3 {
        loop {
            saves += usize::from(matches!(p.desk.sent.borrow().front(), Some((_, DocCommand::DocSave { .. }))));
            if !p.desk.core_step() {
                break;
            }
        }
        p.desk.wait(PAUSE);
    }
    assert_eq!((p.disk(), saves), ("1234a\n", 2), "the one that was out, and one for all that was typed since");
}

/// Quick typing, an agent, another program that writes the file, undo and late answers, in any order:
/// nobody's text is written over, one save is out at a time, none changes the text, and in the end the file has it.
#[test]
fn any_order_of_typing_and_answers_loses_nothing() {
    let ends = side_by_side(0..24, any_order);
    let [conflicts, saved, spaces] = [0, 1, 2].map(|i| ends.iter().filter(|end| end[i]).count());
    assert!(conflicts > 2 && saved > 6 && spaces > 2, "{conflicts} {saved} {spaces}");
}

/// Whether it ended in a conflict, saved, and saved with spaces that a user's save would take.
fn any_order(seed: u64) -> [bool; 3] {
    const PIECES: [&str; 5] = ["a", " ", "\n", "b  \n", "é"];
    let mut rng = Rng(seed);
    let kind = if seed.is_multiple_of(2) { Autosave::Pause } else { Autosave::Leave };
    let mut p = page("one\ntwo\n", |s| (s.autosave, s.trim_spaces, s.final_newline) = (kind, true, true));
    // what is on disk and who put it there: only another program's, once the core was told, is a save's to replace
    let mut foreign: Option<String> = None;
    let mut agents = 0;
    for step in 0..60 {
        match rng.below(12) {
            0..5 => p.types(PIECES[rng.below(5)]),
            5 => p.press(if rng.chance(70) { "cmd-z" } else { "cmd-shift-z" }),
            6 => p.press(["up", "down", "left", "cmd-down"][rng.below(4)]),
            7 if seed.is_multiple_of(3) => {
                let at = [0, p.desk.core.text.len()][rng.below(2)];
                p.desk.agent(AGENT, vec![Op::new(at, 0, "agent  \n")]);
                agents += 1;
            }
            8 if rng.chance(15) && foreign.is_none() => {
                let text = format!("theirs {step}\n");
                p.desk.core.disk = Some(text.clone());
                foreign = Some(text);
            }
            9 => p.desk.wait(PAUSE / 2),
            _ => {
                p.desk.core_step();
            }
        }
        assert!(p.saves() <= 1, "seed {seed}: two saves at once");
        let overwrites = p.desk.sent.borrow().iter().any(|(_, c)| matches!(c, DocCommand::DocSave { overwrite_disk, .. } if !overwrite_disk.is_empty()));
        assert!(!overwrites, "seed {seed}");
        for (_, command) in p.desk.sent.borrow().iter() {
            if let DocCommand::DocEdit { ops, .. } = command {
                assert!(ops.iter().all(|o| !o.ins.is_empty()), "seed {seed}: only what is typed is sent");
            }
        }
        if let Some(text) = &foreign {
            assert_eq!(p.disk(), text, "seed {seed}: another program's text was written over");
        }
    }
    p.desk.settle();
    p.desk.on(p.window, |w, cx| w.blur(cx));
    p.desk.on(p.window, |_, _| {});
    for _ in 0..3 {
        p.after(PAUSE);
    }
    let text = p.desk.core.text.clone();
    assert_eq!(p.desk.shown(&p.view), text, "seed {seed}");
    match foreign {
        Some(theirs) => {
            assert_eq!(p.disk(), theirs, "seed {seed}");
            [p.desk.core.conflict, false, false]
        }
        // (what only an agent wrote is not the user's to save)
        None if p.desk.core.dirty() => {
            assert!(agents > 0, "seed {seed}: {text:?}");
            [false; 3]
        }
        None => {
            assert_eq!(p.disk(), text, "seed {seed}");
            [false, true, text.contains("b  \n")]
        }
    }
}

#[test]
fn open_editors_follow_the_settings_and_the_files_own_word() {
    let mut p = page("", |_| {});
    let look = |p: &mut Page| {
        p.desk.cx.update(|cx| {
            let view = p.view.read(cx);
            let editor = view.editor().read(cx);
            let tab = editor.indent_tab_size();
            (tab.tab_size, tab.hard_tabs, view.soft_wrap(cx))
        })
    };
    assert_eq!(look(&mut p), (4, false, false), "as it was");
    set(&mut p.desk, |s| (s.tab_size, s.hard_tabs, s.wrap_code) = (8, true, true));
    assert_eq!(look(&mut p), (8, true, true));
    p.press("tab");
    p.desk.settle();
    assert_eq!(p.desk.core.text, "\t");
    // the project's own word goes before the settings
    p.rules(FileRules { tab_size: Some(3), hard_tabs: Some(false), ..Default::default() });
    assert_eq!(look(&mut p), (3, false, true));
    p.press("tab");
    p.desk.settle();
    assert!(p.desk.core.text.ends_with("  "), "{:?}", p.desk.core.text);
    // a wrap turned over in this editor stays while another setting changes
    p.desk.on(p.window, |window, cx| p.view.update(cx, |v, cx| v.set_soft_wrap(false, window, cx)));
    set(&mut p.desk, |s| s.line_numbers = false);
    assert_eq!(look(&mut p), (3, false, false));
    // and the text's own indent, where the project says nothing
    let mut p = page("a\n  b\n    c\n", |s| (s.tab_size, s.hard_tabs) = (8, true));
    assert_eq!(look(&mut p), (2, false, false));
    let mut p = page("a\n\tb\n", |s| s.tab_size = 8);
    assert_eq!(look(&mut p), (8, true, false));
}

#[test]
fn markdown_keeps_its_line_breaks_unless_the_project_says_otherwise() {
    let mut desk = Desk::new(Core::new("a  \nb\n"));
    set(&mut desk, |s| s.trim_spaces = true);
    let (window, _view) = desk.editor("/p/a.md");
    let doc = desk.document("/p/a.md", 1);
    let save = |desk: &mut Desk, rules: FileRules| {
        set_rules(desk, &doc, rules);
        desk.on(window, |w, cx| {
            w.press("cmd-down", cx);
            w.input("c", cx);
            w.press("cmd-s", cx);
        });
        desk.settle();
        desk.core.disk.clone().unwrap()
    };
    assert_eq!(save(&mut desk, FileRules::default()), "a  \nb\nc");
    assert_eq!(save(&mut desk, FileRules { trim_spaces: Some(true), ..Default::default() }), "a\nb\ncc");
}
