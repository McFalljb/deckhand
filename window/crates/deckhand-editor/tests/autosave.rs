//! Saves nobody asked for, and what a save does to the text first, in a window without a screen against
//! a reference core. And the settings, which open editors follow.
#![cfg(target_os = "macos")]

mod common;

use std::time::Duration;

use common::desk::Desk;
use common::{Core, Rng};
use deckhand_editor::code_editor::CodeEditorView;
use deckhand_editor::doc_store::{Document, PAUSE, Recoverable};
use deckhand_editor::doc_sync::DocCommand;
use deckhand_editor::ops::Op;
use deckhand_editor::settings::{Autosave, EditorSettings, FileRules};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, EntityInputHandler as _};

const AGENT: u64 = 3 << 56;
const FILE: &str = "/p/a.rs";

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
    let (window, view) = desk.editor(FILE);
    let doc = desk.document(FILE, 1);
    let mut page = Page { desk, window, view, doc };
    page.rules(FileRules::default());
    page
}

impl Page {
    fn rules(&mut self, rules: FileRules) {
        self.desk.cx.update(|cx| self.doc.update(cx, |d, cx| d.set_rules(rules, cx)));
        self.desk.settle();
    }
    fn types(&mut self, text: &'static str) {
        self.desk.on(self.window, |w, cx| w.input(text, cx));
    }
    fn press(&mut self, key: &'static str) {
        self.desk.on(self.window, |w, cx| w.press(key, cx));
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
fn a_pause_saves_and_undo_goes_back_past_it() {
    let mut p = page("a  \nb\n", |s| (s.autosave, s.trim_spaces, s.final_newline) = (Autosave::Pause, true, true));
    p.types("x ");
    p.after(MOMENT);
    p.types("y ");
    p.after(MOMENT);
    assert_eq!(p.disk(), "a  \nb\n", "still typing");
    p.after(MOMENT);
    assert_eq!(p.disk(), "x y a  \nb\n", "the line that is typed in stays as it is");
    assert!(p.desk.unsaved().is_empty());
    assert_eq!(p.caret(), (1, 5));
    p.press("cmd-down");
    p.types("c  ");
    p.after(PAUSE);
    assert_eq!((p.disk(), p.desk.core.text.as_str()), ("x y a\nb\nc  \n", "x y a\nb\nc  \n"));
    assert_eq!(p.caret(), (3, 4));
    // what the save did goes with what was typed before it; and the undo is saved, but not tidied
    p.press("cmd-z");
    p.desk.settle();
    assert_eq!(p.desk.core.text, "x y a  \nb\n");
    p.after(PAUSE);
    assert_eq!(p.disk(), "x y a  \nb\n");
    p.press("cmd-shift-z");
    p.desk.settle();
    assert_eq!(p.desk.core.text, "x y a\nb\nc  \n", "and can be done again");
    while p.desk.core.text != "a  \nb\n" {
        let was = p.desk.core.text.clone();
        p.press("cmd-z");
        p.desk.settle();
        assert_ne!(p.desk.core.text, was, "undo stops at a save");
    }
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
    p.press("cmd-down");
    p.types("x");
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a  \n");
    p.press("cmd-s");
    p.desk.settle();
    assert_eq!(p.disk(), "a  \nx");

    // a file whose rules are not known yet
    let mut desk = Desk::new(Core::new("a\n"));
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

#[test]
fn a_composition_is_waited_for() {
    let mut p = page("a\n", |s| (s.autosave, s.final_newline) = (Autosave::Pause, true));
    let editor = p.desk.cx.update(|cx| p.view.read(cx).editor().clone());
    p.types("x");
    p.desk.on(p.window, |window, cx| editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, "にほ", None, window, cx)));
    p.after(PAUSE * 5);
    assert_eq!(p.disk(), "a\n");
    p.desk.on(p.window, |window, cx| editor.update(cx, |e, cx| e.replace_text_in_range(None, "日本", window, cx)));
    p.after(PAUSE);
    assert_eq!(p.disk(), "x日本a\n");
}

#[test]
fn while_a_save_is_out_no_other_waits_behind_it() {
    let mut p = page("a\n", |s| s.autosave = Autosave::Pause);
    for text in ["1", "2", "3", "4"] {
        p.types(text);
        p.desk.wait(PAUSE * 2); // the core says nothing yet
    }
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
/// nobody's text is written over, one save is out at a time, and in the end the file has the text.
#[test]
fn any_order_of_typing_and_answers_loses_nothing() {
    const PIECES: [&str; 5] = ["a", " ", "\n", "b  \n", "é"];
    let (mut conflicts, mut saved, mut tidied) = (0, 0, 0);
    for seed in 0..24u64 {
        let mut rng = Rng(seed);
        let kind = if seed % 2 == 0 { Autosave::Pause } else { Autosave::Leave };
        let mut p = page("one\ntwo\n", |s| (s.autosave, s.trim_spaces, s.final_newline) = (kind, true, true));
        // what is on disk and who put it there: only another program's, once the core was told, is a save's to replace
        let mut foreign: Option<String> = None;
        let mut agents = 0;
        for step in 0..60 {
            match rng.below(12) {
                0..5 => p.types(PIECES[rng.below(5)]),
                5 => p.press(if rng.chance(70) { "cmd-z" } else { "cmd-shift-z" }),
                6 => p.press(["up", "down", "left", "cmd-down"][rng.below(4)]),
                7 if seed % 3 == 0 => {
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
                conflicts += usize::from(p.desk.core.conflict);
            }
            // (what only an agent wrote is not the user's to save)
            None if p.desk.core.dirty() => assert!(agents > 0, "seed {seed}: {text:?}"),
            None => {
                assert_eq!(p.disk(), text, "seed {seed}");
                saved += 1;
                tidied += usize::from(text.contains("b\n"));
            }
        }
    }
    assert!(conflicts > 2 && saved > 6 && tidied > 2, "{conflicts} {saved} {tidied}");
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
        desk.cx.update(|cx| doc.update(cx, |d, cx| d.set_rules(rules, cx)));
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
