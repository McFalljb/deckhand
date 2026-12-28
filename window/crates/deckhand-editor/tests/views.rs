//! The views in a window without a screen, driven by keys and clicks, against a reference core.
#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::desk::Desk;
use common::{Core, Rng, side_by_side};
use deckhand_editor::blame::{Blame, BlameCommit, Blames};
use deckhand_editor::code_editor::{CodeEditorView, EditorEvent};
use deckhand_editor::diff_view::{DiffView, HunkAction};
use deckhand_editor::doc_store::{Comparison, Recover, Recoverable, StoreEvent};
use deckhand_editor::doc_sync::DocCommand;
use deckhand_editor::git_marks::{self, GitBase, GitMarkKind};
use deckhand_editor::image_view::{ImagePlace, ImageView, Picture, Zoom, size_text};
use deckhand_editor::local_images::{self, IMAGES_MAX, LocalImages, Places};
use deckhand_editor::markdown_view::{MarkdownEvent, MarkdownMode, MarkdownView};
use deckhand_editor::ops::Op;
use deckhand_editor::palette::EditorPalette;
use deckhand_kit::CodeCommand;
use gpui_kit::component::diff::{DiffFile, DiffFileStatus, DiffMode, DiffSide};
use gpui_kit::component::input::{GutterColumn, InputHitArea};
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Context, Entity, EntityInputHandler as _, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Rgba, SvgRenderer, Window, canvas,
    point, px, size,
};

const AGENT: u64 = 3 << 56;

fn selections(desk: &mut Desk, view: &Entity<CodeEditorView>) -> Vec<(std::ops::Range<usize>, bool)> {
    desk.cx.update(|cx| view.read(cx).editor().read(cx).selections())
}

#[test]
fn keys_type_undo_redo_and_save_through_the_core() {
    let mut desk = Desk::new(Core::new("fn main() {\r\n}\r\n"));
    let (window, view) = desk.editor("/p/main.rs");
    assert_eq!(desk.shown(&view), "fn main() {\r\n}\r\n");
    desk.on(window, |w, cx| {
        w.press("cmd-right", cx);
        w.press("enter", cx);
        w.input("é()", cx);
    });
    desk.settle();
    assert_eq!(desk.core.text, "fn main() {\r\n    é()\r\n}\r\n", "the file's own line ends, and its indent");
    assert_eq!(desk.shown(&view), desk.core.text);
    assert_eq!(desk.unsaved(), ["/p/main.rs"]);
    // an undo is the core's: what an agent wrote meanwhile stays
    desk.agent(AGENT, vec![Op::new(0, 0, "// hi\r\n")]);
    desk.on(window, |w, cx| {
        w.press("cmd-z", cx);
        w.press("cmd-z", cx);
    });
    desk.settle();
    assert_eq!(desk.core.text, "// hi\r\nfn main() {\r\n}\r\n");
    assert_eq!(desk.shown(&view), desk.core.text);
    desk.on(window, |w, cx| {
        w.press("cmd-shift-z", cx);
        w.press("cmd-shift-z", cx);
        w.press("cmd-s", cx);
    });
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("// hi\r\nfn main() {\r\n    é()\r\n}\r\n"));
    assert_eq!(desk.shown(&view), desk.core.text);
    assert!(desk.unsaved().is_empty());
}

/// What a right click in the text offers, each chosen as the system's menu does: its action, in the window. (No
/// scene can: that menu would open on the user's own screen.)
#[test]
fn a_right_clicks_menu_acts_on_the_text() {
    let text = "hello\nworld\n";
    let mut desk = Desk::new(Core::new(text));
    let (window, view) = desk.editor("/p/a.txt");
    let items = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).context_items(cx));
    let grey = |desk: &mut Desk| items(desk).into_iter().flatten().filter(|(_, enabled, _)| !enabled).map(|(label, ..)| label.to_string()).collect::<Vec<_>>();
    let choose = |desk: &mut Desk, label: &str| {
        let (_, enabled, does) = items(desk).into_iter().flatten().find(|(own, ..)| own == label).unwrap_or_else(|| panic!("no {label}"));
        assert!(enabled, "{label}");
        desk.on(window, |w, cx| w.dispatch_action(does, cx));
        desk.settle();
    };
    assert_eq!(grey(&mut desk), ["Cut", "Copy"], "nothing is selected");
    choose(&mut desk, "Select all");
    assert_eq!(selections(&mut desk, &view)[0].0, 0..text.len());
    assert_eq!(grey(&mut desk), Vec::<String>::new());
    choose(&mut desk, "Copy");
    assert_eq!(desk.cx.update(|cx| cx.read_from_clipboard()).and_then(|item| item.text()).as_deref(), Some(text));
    choose(&mut desk, "Indent");
    assert_ne!(desk.core.text, text);
    choose(&mut desk, "Outdent");
    assert_eq!(desk.core.text, text);
    choose(&mut desk, "Cut");
    assert_eq!(desk.core.text, "");
    choose(&mut desk, "Paste");
    assert_eq!(desk.core.text, text);
}

#[test]
fn another_clients_edits_leave_the_caret_and_the_lines_in_view_where_they_are() {
    let text: String = (0..12_000).map(|i| format!("line {i}\n")).collect();
    let mut desk = Desk::new(Core::new(&text));
    let (window, view) = desk.editor("/p/long.txt");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to(6000, 3, cx)));
    desk.on(window, |_, _| {});
    let rows = desk.cx.update(|cx| editor.read(cx).visible_row_range()).unwrap();
    assert!(rows.contains(&5999) && rows.len() < 100, "only the lines in view are laid out: {rows:?}");
    assert_eq!(desk.cx.update(|cx| view.read(cx).cursor(cx)), (6000, 3));
    // lines above go in; then the caret's own line changes before it
    desk.agent(AGENT, vec![Op::new(0, 0, "x\ny\n"), Op::new(7, 7, "")]);
    desk.on(window, |_, _| {});
    let now = desk.cx.update(|cx| editor.read(cx).visible_row_range()).unwrap();
    assert_eq!((now.start, now.end), (rows.start + 1, rows.end + 1));
    assert_eq!(desk.cx.update(|cx| view.read(cx).cursor(cx)), (6001, 3));
    assert_eq!(desk.shown(&view), desk.core.text);
    // the user reads elsewhere: an edit does not scroll back to the caret
    desk.on(window, |_, cx| editor.update(cx, |e, cx| e.set_scroll_offset(Default::default(), cx)));
    desk.agent(AGENT, vec![Op::new(desk.core.text.len(), 0, "end")]);
    desk.on(window, |_, _| {});
    assert_eq!(desk.cx.update(|cx| editor.read(cx).visible_row_range()).unwrap().start, 0);
}

/// Edits as the component makes them, in two views of one document, among an agent's, undo and
/// slow replies: everyone ends with the core's bytes.
#[test]
fn two_views_and_an_agent_end_with_the_cores_text() {
    const PIECES: [&str; 8] = ["a", "\n", "é", "😀", "xyz\n", "", "日本", "\r\n"];
    side_by_side(0..40, |seed| {
        let mut rng = Rng(seed);
        let eol = if seed % 2 == 0 { "\n" } else { "\r\n" };
        let mut desk = Desk::new(Core::new(&format!("one{eol}twé{eol}three{eol}")));
        let (first, a) = desk.editor("/p/a.txt");
        let doc = desk.document("/p/a.txt", 2);
        let (second, b) = desk.window(move |window, cx| CodeEditorView::new(doc, window, cx));
        desk.settle();
        for _ in 0..40 {
            let (window, view) = if rng.chance(50) { (first, &a) } else { (second, &b) };
            match rng.below(10) {
                0..5 => {
                    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
                    // up to three in one go: their events come after the last
                    let edits: Vec<_> = (0..1 + rng.below(3)).map(|_| (rng.next() as usize, rng.below(4), PIECES[rng.below(8)])).collect();
                    desk.on(window, |window, cx| {
                        editor.update(cx, |e, cx| {
                            for (from, to, piece) in edits {
                                let at = from % (e.text().len() + 1);
                                e.set_selected_range(at..(at + to).min(e.text().len()), cx);
                                e.replace(piece, window, cx);
                            }
                        });
                    });
                }
                5 => {
                    let text = desk.core.text.clone();
                    let at = (0..=rng.below(text.len() + 1)).rev().find(|&i| common::str_boundary(&text, i)).unwrap();
                    desk.agent(if rng.chance(50) { 5 } else { AGENT }, vec![Op::new(at, 0, "+é")]);
                }
                6 => desk.cx.update(|cx| view.update(cx, |v, cx| v.undo(cx))),
                _ => {
                    desk.core_step();
                }
            }
            desk.cx.run_until_parked();
        }
        desk.settle();
        assert_eq!(desk.shown(&a), desk.core.text, "seed {seed}");
        assert_eq!(desk.shown(&b), desk.core.text, "seed {seed}");
        if eol == "\r\n" {
            assert_eq!(desk.core.text.matches('\n').count(), desk.core.text.matches("\r\n").count(), "seed {seed}: a lone line feed");
        }
    });
}

#[test]
fn unsaved_text_outlives_the_view_and_the_window() {
    let mut desk = Desk::new(Core::new("saved\n"));
    let (window, view) = desk.editor("/p/a.md");
    desk.keys(window, |w, cx| w.input("né😀w ", cx)); // not sent yet
    drop(view);
    desk.cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    desk.cx.run_until_parked();
    // the view alone went: the document still has it, and a new view shows it
    let (_, view) = desk.editor("/p/a.md");
    assert_eq!(desk.shown(&view), "né😀w saved\n");
    assert_eq!(desk.unsaved(), ["/p/a.md"]);
    // the whole process goes: the core has it
    let core = desk.core;
    drop(desk.cx);
    let mut desk = Desk::new(core);
    let (window, view) = desk.editor("/p/a.md");
    assert_eq!(desk.shown(&view), "né😀w saved\n");
    assert_eq!(desk.unsaved(), ["/p/a.md"]);
    desk.keys(window, |w, cx| w.press("cmd-s", cx));
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("né😀w saved\n"));
    assert!(desk.unsaved().is_empty());
}

#[test]
fn a_composition_is_not_disturbed_and_goes_as_what_it_became() {
    let mut desk = Desk::new(Core::new("ab"));
    let (window, view) = desk.editor("/p/a.txt");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    let compose = |desk: &mut Desk, text: &'static str| {
        desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, text, None, window, cx)));
    };
    desk.keys(window, |w, cx| w.press("right", cx));
    compose(&mut desk, "に");
    compose(&mut desk, "にほ");
    desk.agent(AGENT, vec![Op::new(0, 0, "> "), Op::new(2, 0, "!")]);
    assert_eq!(desk.shown(&view), "aにほb", "the agent's edit waits");
    assert_eq!(desk.core.text, "> ab!", "and nothing half-composed goes out");
    desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_text_in_range(None, "日本", window, cx)));
    desk.settle();
    assert_eq!(desk.core.text, "> a日本b!");
    assert_eq!(desk.shown(&view), desk.core.text);
    // one given up leaves nothing, and what waited comes
    compose(&mut desk, "x");
    desk.agent(AGENT, vec![Op::new(0, 2, "")]);
    desk.on(window, |window, cx| {
        editor.update(cx, |e, cx| {
            e.replace_and_mark_text_in_range(None, "", None, window, cx);
            e.unmark_text(window, cx);
        })
    });
    desk.settle();
    assert_eq!(desk.core.text, "a日本b!");
    assert_eq!(desk.shown(&view), desk.core.text);
}

#[test]
fn many_carets_find_and_go_to_line() {
    let mut desk = Desk::new(Core::new("foo bar\nfoo\nbar foo\n"));
    let (window, view) = desk.editor("/p/a.txt");
    desk.on(window, |w, cx| {
        for _ in 0..3 {
            w.press("cmd-d", cx); // the word, then each next one
        }
        w.input("q", cx);
    });
    desk.settle();
    assert_eq!(desk.core.text, "q bar\nq\nbar q\n");
    assert_eq!(desk.core.edits, 1, "one batch");
    assert_eq!(selections(&mut desk, &view).len(), 3);
    desk.keys(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    assert_eq!(desk.core.text, "foo bar\nfoo\nbar foo\n");
    // each caret's edit is its own: what an agent writes between them stays between them
    desk.keys(window, |w, cx| w.press("cmd-shift-z", cx));
    desk.settle();
    desk.on(window, |w, cx| {
        w.press("cmd-a", cx);
        w.press("left", cx);
        w.press("cmd-alt-down", cx);
        w.press("cmd-alt-down", cx);
    });
    desk.settle();
    desk.keys(window, |w, cx| w.input("-", cx));
    let rev = desk.core.rev;
    desk.core.edit(AGENT, rev, &[Op::new(5, 0, " (agent)")], 0).unwrap();
    desk.patches();
    desk.settle();
    assert_eq!(desk.core.text, "-q bar (agent)\n-q\n-bar q\n");
    assert_eq!(desk.shown(&view), desk.core.text);
    // find: the match count, and a step
    desk.on(window, |w, cx| {
        w.press("escape", cx);
        w.press("cmd-f", cx);
    });
    desk.on(window, |w, cx| {
        w.press("cmd-a", cx);
        w.input("bar", cx);
    });
    desk.settle();
    let bar = desk.cx.update(|cx| view.read(cx).finding().unwrap().clone());
    assert_eq!(desk.cx.update(|cx| bar.read(cx).found().len()), 2);
    let at = |desk: &mut Desk| desk.cx.update(|cx| bar.read(cx).current());
    let before = at(&mut desk);
    desk.keys(window, |w, cx| w.press("cmd-g", cx));
    assert_ne!(at(&mut desk), before);
    // an undo in the find field is the field's own
    desk.keys(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    assert_eq!(desk.core.text, "-q bar (agent)\n-q\n-bar q\n");
    desk.keys(window, |w, cx| w.press("escape", cx));
    // go to line
    desk.keys(window, |w, cx| w.press("cmd-l", cx));
    let before = selections(&mut desk, &view);
    desk.on(window, |w, cx| {
        w.input("2:x", cx);
        w.press("enter", cx);
    });
    assert_eq!(selections(&mut desk, &view), before, "an invalid column leaves the caret alone");
    desk.on(window, |w, cx| {
        w.press("cmd-a", cx); // correct the entry without reopening the field
        w.input("3:5", cx);
        w.press("enter", cx);
    });
    assert_eq!(desk.cx.update(|cx| view.read(cx).cursor(cx)), (3, 5));
    desk.keys(window, |w, cx| w.input("_", cx));
    desk.settle();
    assert_eq!(desk.core.text, "-q bar (agent)\n-q\n-bar_ q\n");
}

#[test]
fn every_occurrence_is_selected_at_once() {
    let mut desk = Desk::new(Core::new("foo bar\nfood xfoo\nbar foo\n"));
    let (window, view) = desk.editor("/p/a.txt");
    // the word at the caret
    desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to(3, 6, cx)));
    desk.keys(window, |w, cx| w.press("cmd-shift-l", cx));
    assert_eq!(selections(&mut desk, &view).len(), 4);
    desk.keys(window, |w, cx| w.input("q", cx));
    desk.settle();
    assert_eq!(desk.core.text, "q bar\nqd xq\nbar q\n");
    // no word there: nothing changes
    desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to(4, 1, cx)));
    let before = selections(&mut desk, &view);
    desk.keys(window, |w, cx| w.press("cmd-shift-l", cx));
    assert_eq!(selections(&mut desk, &view), before);

    // a limit of the component's (`merge_overlapping`): matches that touch are one selection
    let mut desk = Desk::new(Core::new("foo\nfoofoo\n"));
    let (window, view) = desk.editor("/p/a.txt");
    desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to(1, 1, cx)));
    desk.keys(window, |w, cx| w.press("cmd-shift-l", cx));
    assert_eq!(selections(&mut desk, &view).len(), 2);
}

/// Find by a pattern, in a selection, and what takes the place of a match: one step each, and the parts
/// that are looked in go with the text.
#[test]
fn find_has_patterns_a_selection_and_replaces_in_one_step() {
    let mut desk = Desk::new(Core::new("a1 b2\r\na3 b4\r\na5 b6\r\n"));
    let (window, view) = desk.editor("/p/a.txt");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    let found = |desk: &mut Desk| {
        desk.settle();
        desk.cx.update(|cx| {
            let bar = view.read(cx).finding().unwrap().read(cx);
            (bar.found().iter().map(|r| r.start).collect::<Vec<_>>(), bar.current())
        })
    };
    // the first two lines are selected: too much to look for, and to look in when that is asked
    desk.on(window, |w, cx| {
        editor.update(cx, |e, cx| e.set_selected_range(0..12, cx));
        w.press("alt-cmd-f", cx);
    });
    desk.on(window, |w, cx| w.click("find-regex", cx));
    desk.on(window, |w, cx| {
        w.press("cmd-f", cx);
        w.input("([ab])(\\d)", cx);
    });
    assert_eq!(found(&mut desk), (vec![0, 3, 7, 10, 14, 17], Some(0)));
    desk.on(window, |w, cx| w.click("find-within", cx));
    assert_eq!(found(&mut desk), (vec![0, 3, 7, 10], Some(0)));
    // to the field below; the groups of the pattern
    let with = |desk: &mut Desk, keys: &'static str| {
        desk.on(window, |w, cx| w.click(keys, cx));
        desk.settle();
    };
    with(&mut desk, "find-next");
    assert_eq!(selections(&mut desk, &view)[0].0, 3..5);
    desk.on(window, |w, cx| {
        w.press("cmd-f", cx);
        w.input("([ab])(\\d)", cx);
        w.press("tab", cx);
        w.input("$2$1!", cx);
    });
    desk.settle();
    with(&mut desk, "replace-one");
    assert_eq!(desk.core.text, "a1 2b!\r\na3 b4\r\na5 b6\r\n");
    assert_eq!(found(&mut desk), (vec![0, 8, 11], Some(1)), "the next one, and the part is a byte longer");
    with(&mut desk, "replace-all");
    assert_eq!(desk.core.text, "1a! 2b!\r\n3a! 4b!\r\na5 b6\r\n");
    assert_eq!(found(&mut desk), (vec![], None));
    for text in ["a1 2b!\r\na3 b4\r\na5 b6\r\n", "a1 b2\r\na3 b4\r\na5 b6\r\n"] {
        desk.on(window, |w, cx| w.click("editor-undo", cx));
        desk.settle();
        assert_eq!((desk.shown(&view).as_str(), desk.core.text.as_str()), (text, text));
    }
    // Escape in the text closes it, and what is typed goes there
    desk.on(window, |w, cx| {
        w.press("escape", cx);
        w.input("-", cx);
    });
    desk.settle();
    assert!(desk.cx.update(|cx| view.read(cx).finding().is_none()) && desk.core.text.contains('-'));
}

/// Text the core kept when it stopped: the editor of its file, by any path the core knows it by, asks what
/// becomes of it, and only a second press throws it away.
#[test]
fn text_the_core_kept_waits_for_the_users_choice() {
    let mut desk = Desk::new(Core::new("one\n"));
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (store, out) = (desk.store.clone(), asked.clone());
    desk.cx.update(|cx| {
        cx.subscribe(&store, move |_, event: &StoreEvent, _| {
            if let StoreEvent::Recover(_, what) = event {
                out.borrow_mut().push(*what);
            }
        })
        .detach();
    });
    let (window, view) = desk.editor("/link/a.txt");
    let kept = |desk: &mut Desk, rows: &[Recoverable]| {
        desk.cx.update(|cx| store.update(cx, |s, cx| s.on_recoverable(rows, cx)));
        desk.cx.run_until_parked();
    };
    let has = |desk: &mut Desk, id: &'static str| desk.on(window, |w, _| w.try_find(id).is_some());
    let row = deckhand_editor::doc_sync::DocRow { path: "/p/a.txt".into(), ..desk.core.row() };
    desk.cx.update(|cx| store.update(cx, |s, cx| s.on_rows(&[row], cx)));
    kept(&mut desk, &[Recoverable { path: "/p/other.txt".into(), ..Default::default() }]);
    assert!(!has(&mut desk, "recover-restore"), "another file's");
    let own = Recoverable { journal_id: "j".into(), path: "/p/a.txt".into(), ..Default::default() };
    kept(&mut desk, std::slice::from_ref(&own));
    for id in ["recover-restore", "recover-compare", "recover-discard"] {
        desk.on(window, |w, cx| w.click(id, cx));
    }
    assert_eq!(*asked.borrow(), [Recover::Restore, Recover::Compare]);
    desk.on(window, |w, cx| w.click("recover-discard-now", cx));
    assert_eq!(asked.borrow().last(), Some(&Recover::Discard));
    // what it changes, in the text's place, until the user has seen it
    let doc = desk.cx.update(|cx| view.read(cx).document().clone());
    desk.cx.update(|cx| doc.update(cx, |d, cx| d.set_comparison(Some(Comparison { patch: "@@ -1 +1,2 @@\n one\n+two\n".into(), whole: true }), cx)));
    desk.cx.run_until_parked();
    assert!(!has(&mut desk, "recover-compare"));
    desk.on(window, |w, cx| w.click("recover-back", cx));
    assert!(has(&mut desk, "recover-compare"));
    // while it is there the keys are the comparison's, not those of the text behind it
    let patch = "@@ -1,2 +1,3 @@\n one\n+two\n more\n@@ -40,2 +41,3 @@\n far\n+two\n off\n";
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    let git = GitBase { head: "before\n".into(), index: None };
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(git), cx)));
    desk.wait(Duration::from_millis(1));
    desk.on(window, |w, cx| {
        editor.update(cx, |e, cx| e.focus(w, cx));
        view.update(cx, |v, cx| v.find(false, w, cx));
        editor.update(cx, |e, cx| e.focus(w, cx));
    });
    desk.cx.update(|cx| doc.update(cx, |d, cx| d.set_comparison(Some(Comparison { patch: patch.into(), whole: true }), cx)));
    desk.cx.run_until_parked();
    let diff = desk.cx.update(|cx| view.read(cx).comparison().unwrap().clone());
    let hunk = |desk: &mut Desk| desk.cx.update(|cx| diff.read(cx).current_hunk().map(|h| h.new_start));
    for (keys, at) in [("f7", 1), ("f7", 41), ("shift-f7", 1), ("alt-f5", 41)] {
        desk.keys(window, |w, cx| w.press(keys, cx));
        assert_eq!(hunk(&mut desk), Some(at), "{keys}");
    }
    assert!(desk.cx.update(|cx| view.read(cx).peeked().is_none()), "the change in the text behind it is not gone to");
    desk.keys(window, |w, cx| w.press("cmd-f", cx));
    desk.keys(window, |w, cx| w.input("two", cx));
    desk.settle();
    let found = |desk: &mut Desk| desk.cx.update(|cx| diff.read(cx).finding().map(|bar| (bar.read(cx).found().len(), bar.read(cx).current())));
    assert_eq!(found(&mut desk), Some((2, Some(0))));
    for (keys, at) in [("cmd-g", 1), ("cmd-g", 0), ("shift-cmd-g", 1)] {
        desk.keys(window, |w, cx| w.press(keys, cx));
        assert_eq!(found(&mut desk), Some((2, Some(at))), "{keys}");
    }
    desk.keys(window, |w, cx| w.press("escape", cx));
    assert!(found(&mut desk).is_none() && desk.cx.update(|cx| view.read(cx).finding().is_some()), "Escape closes the find that is seen");
    // what would change the text does nothing to one that is not seen, and back in it the keys are the text's
    desk.on(window, |w, cx| view.update(cx, |v, cx| v.run(CodeCommand::DeleteLine, w, cx)));
    assert!(desk.cx.update(|cx| !view.read(cx).document().read(cx).sync().dirty()));
    desk.on(window, |w, cx| w.click("recover-back", cx));
    desk.keys(window, |w, cx| w.press("escape", cx));
    assert!(desk.cx.update(|cx| view.read(cx).finding().is_none()));
    // not over what the user typed since
    desk.on(window, |w, cx| {
        editor.update(cx, |e, cx| e.focus(w, cx));
        w.input("x", cx);
    });
    desk.settle();
    asked.borrow_mut().clear();
    desk.on(window, |w, cx| w.click("recover-restore", cx));
    assert!(asked.borrow().is_empty());
    kept(&mut desk, &[]);
    assert!(!has(&mut desk, "recover-restore"));
}

/// In a preview find looks in the page, not in its source, and follows it; a diff has its lines, old and new.
#[test]
fn a_preview_and_a_diff_have_a_find_of_their_own() {
    let mut desk = Desk::new(Core::new("# A **big** bigger\n\n[big](x.md)\n"));
    let doc = desk.document("/p/a.md", 1);
    let (window, view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    desk.on(window, |w, cx| view.update(cx, |v, cx| v.find(w, cx)));
    desk.keys(window, |w, cx| w.input("big", cx));
    desk.settle();
    let bar = desk.cx.update(|cx| view.read(cx).finding().unwrap().clone());
    let state = |desk: &mut Desk| desk.cx.update(|cx| (bar.read(cx).found().len(), bar.read(cx).current()));
    assert_eq!(state(&mut desk), (3, Some(0)));
    desk.keys(window, |w, cx| w.press("enter", cx));
    desk.keys(window, |w, cx| w.press("shift-enter", cx));
    desk.keys(window, |w, cx| w.press("shift-enter", cx));
    assert_eq!(state(&mut desk), (3, Some(2)));
    desk.core.edit(AGENT, 0, &[Op::new(0, 0, "big ")], 0).unwrap();
    desk.patches();
    desk.settle();
    assert_eq!(state(&mut desk).0, 4, "the page is another");
    desk.keys(window, |w, cx| w.press("escape", cx));
    assert!(desk.cx.update(|cx| view.read(cx).finding().is_none() && view.read(cx).mode() == MarkdownMode::Preview));

    let mut desk = Desk::new(Core::new(""));
    let patch = "--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n one\n-two one\n+three\n four\n@@ -90,2 +90,3 @@\n ninety\n+one more\n end\n";
    let (window, diff) = desk.window(move |_, cx| DiffView::new(patch, cx));
    desk.on(window, |w, cx| diff.update(cx, |v, cx| v.find(w, cx)));
    desk.keys(window, |w, cx| w.input("one", cx));
    desk.settle();
    let bar = desk.cx.update(|cx| diff.read(cx).finding().unwrap().clone());
    let state = |desk: &mut Desk| desk.cx.update(|cx| (bar.read(cx).found().len(), bar.read(cx).current()));
    assert_eq!(state(&mut desk), (3, Some(0)));
    desk.on(window, |w, cx| w.click("find-previous", cx));
    assert_eq!(state(&mut desk), (3, Some(2)));
    // another patch is looked in as it comes
    desk.cx.update(|cx| diff.update(cx, |v, cx| v.set_patch("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-one\n+two\n", cx)));
    desk.settle();
    assert_eq!(state(&mut desk), (1, Some(0)));
}

/// Every line command by its key, over a CRLF file, with two carets: the core has the text the window
/// shows, and one undo each brings back what was before, though the user typed just before and after.
#[test]
fn a_line_command_is_one_undo_step_of_the_core() {
    let text = "fn a() {\r\n    one(1);\r\n\r\n    two(2);\r\n}\r\nlast";
    for (keys, want) in [
        ("cmd-/", "fn a() {\r\n    // xone(1);\r\n\r\n    // xtwo(2);\r\n}\r\nlast"),
        ("alt-cmd-/", "fn a() {\r\n    x/*  */one(1);\r\n\r\n    x/*  */two(2);\r\n}\r\nlast"),
        ("alt-up", "    xone(1);\r\nfn a() {\r\n    xtwo(2);\r\n\r\n}\r\nlast"),
        ("alt-down", "fn a() {\r\n\r\n    xone(1);\r\n}\r\n    xtwo(2);\r\nlast"),
        ("shift-alt-down", "fn a() {\r\n    xone(1);\r\n    xone(1);\r\n\r\n    xtwo(2);\r\n    xtwo(2);\r\n}\r\nlast"),
        ("shift-alt-up", "fn a() {\r\n    xone(1);\r\n    xone(1);\r\n\r\n    xtwo(2);\r\n    xtwo(2);\r\n}\r\nlast"),
        ("shift-cmd-k", "fn a() {\r\n\r\n}\r\nlast"),
        ("ctrl-j", "fn a() {\r\n    xone(1);\r\n    xtwo(2); }\r\nlast"),
    ] {
        let mut desk = Desk::new(Core::new(text));
        let (window, view) = desk.editor("/p/a.rs");
        let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
        desk.on(window, |w, cx| {
            editor.update(cx, |e, cx| e.set_selections(vec![(14..14, false), (29..29, false)], cx));
            w.input("x", cx);
        });
        let typed = desk.shown(&view);
        assert_eq!(typed.matches('x').count(), 2, "{typed:?}");
        desk.keys(window, |w, cx| w.press(keys, cx));
        desk.settle();
        assert_eq!((desk.shown(&view).as_str(), desk.core.text.as_str()), (want, want), "{keys}");
        desk.keys(window, |w, cx| w.input("y", cx));
        desk.settle();
        // (what was typed on a line that went and came back: `doc_undo` of the core moves its undo over
        // the delete, and nothing is left of it)
        let before: &[&str] = if keys == "shift-cmd-k" { &[want, &typed] } else { &[want, &typed, text] };
        for &before in before {
            desk.keys(window, |w, cx| w.press("cmd-z", cx));
            desk.settle();
            assert_eq!((desk.shown(&view).as_str(), desk.core.text.as_str()), (before, before), "{keys}");
        }
    }
}

#[test]
fn a_file_to_read_takes_no_command_that_changes_it() {
    let mut core = Core::new("a (b)\nc\n");
    core.readonly = true;
    let mut desk = Desk::new(core);
    let (window, view) = desk.editor("/p/a.rs");
    desk.on(window, |w, cx| {
        for row in deckhand_kit::code::COMMANDS.iter().filter(|row| row.command.edits() && row.command != deckhand_kit::CodeCommand::Save) {
            for keys in row.keys {
                w.press(keys, cx);
            }
        }
        w.press("shift-right", cx);
        w.input("(", cx);
    });
    desk.settle();
    assert_eq!((desk.shown(&view).as_str(), desk.core.text.as_str()), ("a (b)\nc\n", "a (b)\nc\n"));
    assert!(desk.unsaved().is_empty());
}

#[test]
fn a_typed_pair_goes_round_the_selection_and_brackets_find_each_other() {
    let mut desk = Desk::new(Core::new("call(\"a)\", [b, c]);\n"));
    let (window, view) = desk.editor("/p/a.rs");
    let (editor, tools) = desk.cx.update(|cx| (view.read(cx).editor().clone(), view.read(cx).tools().clone()));
    let select = |desk: &mut Desk, r: std::ops::Range<usize>| desk.on(window, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(r, cx)));
    let marked = |desk: &mut Desk| desk.cx.update(|cx| tools.read(cx).marked_brackets().to_vec());
    let at = |desk: &mut Desk| selections(desk, &view)[0].0.clone();
    // the bracket in the string is none
    select(&mut desk, 5..5);
    assert_eq!(marked(&mut desk), [4, 17]);
    select(&mut desk, 5..9);
    assert_eq!(marked(&mut desk), [0; 0], "a selection from there is at no bracket");
    select(&mut desk, 5..5);
    assert_eq!(marked(&mut desk), [4, 17]);
    select(&mut desk, 7..7);
    assert_eq!(marked(&mut desk), [0; 0]);
    // the other half goes with the text: a letter for another, and a whole other text of the same length
    let other = |desk: &mut Desk, text: &'static str| desk.on(window, |w, cx| editor.update(cx, |e, cx| e.set_value(text, w, cx)));
    let was = desk.cx.update(|cx| editor.read(cx).text().to_string());
    other(&mut desk, "(a) b c\n");
    desk.cx.run_until_parked();
    assert_eq!(marked(&mut desk), [0, 2]);
    other(&mut desk, "(a b) c\n");
    desk.cx.run_until_parked();
    assert_eq!(marked(&mut desk), [0, 4]);
    desk.on(window, |w, cx| {
        editor.update(cx, |e, cx| {
            e.set_selected_range(4..6, cx);
            e.replace(" )", w, cx);
            e.set_selected_range(0..0, cx);
        })
    });
    desk.cx.run_until_parked();
    assert_eq!(marked(&mut desk), [0, 5]);
    desk.on(window, |w, cx| editor.update(cx, |e, cx| e.set_value(was, w, cx)));
    // there and back, inside and outside; from between them, to the end
    for (from, to) in [(5, 17), (4, 18), (12, 16), (14, 16)] {
        select(&mut desk, from..from);
        desk.keys(window, |w, cx| w.press("cmd-|", cx));
        assert_eq!(at(&mut desk), to..to, "from {from}");
        if from != 14 {
            desk.keys(window, |w, cx| w.press("cmd-|", cx));
            assert_eq!(at(&mut desk), from..from);
        }
    }
    // the selection grows by the language, and goes back
    select(&mut desk, 12..12);
    let mut grown = vec![at(&mut desk)];
    for _ in 0..4 {
        desk.keys(window, |w, cx| w.press("ctrl-shift-cmd-right", cx));
        grown.push(at(&mut desk));
    }
    assert_eq!(grown, [12..12, 12..13, 12..16, 11..17, 5..17], "the word, what is in the brackets, with them, the arguments");
    for before in grown.iter().rev().skip(1) {
        desk.keys(window, |w, cx| w.press("ctrl-shift-cmd-left", cx));
        assert_eq!(at(&mut desk), *before);
    }
    // round a selection, which stays; in one step
    select(&mut desk, 12..13);
    desk.keys(window, |w, cx| w.input("(", cx));
    desk.keys(window, |w, cx| w.input("\"", cx));
    desk.settle();
    assert_eq!(desk.core.text, "call(\"a)\", [(\"b\"), c]);\n");
    assert_eq!(at(&mut desk), 14..15);
    desk.keys(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    assert_eq!(desk.core.text, "call(\"a)\", [(b), c]);\n");
}

#[test]
fn enter_indents_after_a_colon_where_that_opens_a_block() {
    for (path, line, want) in
        [("/p/a.py", "if x:", "if x:\n    y"), ("/p/a.yml", "on:", "on:\n    y"), ("/p/a.yml", "- run: |", "- run: |\n    y"), ("/p/a.yml", "a: 1 # b:", "a: 1 # b:\ny"), ("/p/a.rs", "a:", "a:\ny")]
    {
        let mut desk = Desk::new(Core::new(line));
        let (window, _) = desk.editor(path);
        desk.on(window, |w, cx| {
            w.press("cmd-down", cx);
            w.press("enter", cx);
            w.input("y", cx);
        });
        desk.settle();
        assert_eq!(desk.core.text, want, "{path}");
    }
    // per language: a lifetime is no string, an apostrophe no quote
    for (path, typed, want) in [("/p/a.rs", "&'a", "&'a"), ("/p/a.js", "`", "``"), ("/p/a.md", "don't \"", "don't \"")] {
        let mut desk = Desk::new(Core::new(""));
        let (window, _) = desk.editor(path);
        for c in typed.chars() {
            desk.keys(window, |w, cx| w.input(&c.to_string(), cx));
        }
        desk.settle();
        assert_eq!(desk.core.text, want, "{path}");
    }
}

#[test]
fn git_marks_follow_the_text_and_are_drawn() {
    let palette = EditorPalette::default();
    let mut desk = Desk::new(Core::new("one\n2\nthree\nfour\nfive\n"));
    desk.cx.update(|cx| palette.install(cx));
    let (window, view) = desk.editor("/p/a.txt");
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(GitBase { head: "one\r\ntwo\r\nthree\r\nfive\r\nsix\r\n".into(), index: None }), cx)));
    desk.wait(Duration::from_millis(300));
    let marks: Vec<_> = desk.cx.update(|cx| view.read(cx).marks().iter().map(|m| (m.kind, m.lines.clone(), m.old.clone())).collect());
    assert_eq!(marks, [(GitMarkKind::Modified, 1..2, 1..2), (GitMarkKind::Added, 3..4, 3..3), (GitMarkKind::Removed, 5..5, 4..5)]);
    desk.on(window, |_, _| {});
    let shot = desk.cx.capture_screenshot(window).unwrap();
    for (name, color) in [("added", palette.added), ("modified", palette.modified), ("removed", palette.removed)] {
        let c = Rgba::from(color);
        let want = [c.r, c.g, c.b].map(|v| (v * 255.).round() as i32);
        let near = |p: &image::Rgba<u8>| (0..3).all(|i| (p[i] as i32 - want[i]).abs() <= 6);
        // the bars are in the strip left of the line numbers
        assert!(shot.enumerate_pixels().any(|(x, _, p)| x < 40 && near(p)), "no {name} mark drawn");
    }
}

/// What the first line, which has the caret, shows of who wrote it: from where to where.
fn blamed(desk: &mut Desk, window: gpui_kit::AnyWindowHandle, view: &Entity<CodeEditorView>) -> Option<(f32, f32)> {
    let mut shot = |blames| {
        desk.cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.show_blame(blames, cx);
                let of = v.document().read(cx).sync().text_id();
                let commit = BlameCommit { author: "Ada".into(), subject: "word ".repeat(80), ..BlameCommit::default() };
                v.set_blame(Some(Blame { commits: vec![commit], lines: vec![Some(0); 9] }), of, cx);
            })
        });
        desk.on(window, |_, _| {});
        desk.cx.capture_screenshot(window).unwrap()
    };
    let (without, with) = (shot(Blames::Off), shot(Blames::Line));
    let points = |pixels: u32| pixels as f32 * 800. / with.width() as f32;
    // (only there: a scroll bar fades meanwhile)
    let line = desk.cx.update(|cx| view.read(cx).editor().read(cx).row_bounds(0)).unwrap();
    let drawn: Vec<u32> =
        with.enumerate_pixels().filter(|(x, y, p)| (f32::from(line.top())..f32::from(line.bottom())).contains(&points(*y)) && without.get_pixel(*x, *y) != *p).map(|(x, ..)| x).collect();
    Some((points(*drawn.iter().min()?), points(*drawn.iter().max()?)))
}

#[test]
fn who_wrote_a_line_is_beside_its_end_and_never_over_the_line_numbers() {
    let mut desk = Desk::new(Core::new(&format!("a short line\n{}\n", "long ".repeat(200))));
    let (window, view) = desk.editor("/p/a.txt");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    desk.on(window, |w, cx| editor.update(cx, |e, cx| e.set_soft_wrap(false, w, cx)));
    let mut at = |x: f32| {
        desk.on(window, |_, cx| editor.update(cx, |e, cx| e.set_scroll_offset(point(px(x), px(0.)), cx)));
        desk.on(window, |_, _| {});
        assert_eq!(desk.cx.update(|cx| editor.read(cx).scroll_offset().x), px(x), "it is scrolled so");
        blamed(&mut desk, window, &view)
    };
    let (from, to) = at(0.).unwrap();
    assert!(from > 100. && to > 770., "{from}..{to}");
    // it goes along with the text, and still has all the room there is
    let (near, end) = at(-60.).unwrap();
    assert!((from - near - 60.).abs() < 2. && end > 770., "{near}..{end} of {from}..{to}");
    // where its line is gone it has no place
    assert_eq!(at(-300.), None);
}

#[test]
fn a_change_is_shown_put_back_and_staged_from_its_mark() {
    const HEAD: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";
    let mut desk = Desk::new(Core::new("one\n2\nthree\nfour\nfive\nsix\nseven\n"));
    let (window, view) = desk.editor("/p/a.txt");
    let git = |index: &str| Some(GitBase { head: HEAD.into(), index: Some(index.into()) });
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git(HEAD), cx)));
    desk.wait(Duration::from_millis(1));
    let staging = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let heard = staging.clone();
    desk.cx.update(|cx| {
        cx.subscribe(&view, move |_, event, _| {
            if let EditorEvent::Stage { base, text, mark } = event {
                let index = base.index.clone().unwrap();
                let made = git_marks::stage(base, &text.to_string(), mark, &index).unwrap();
                heard.borrow_mut().push((index, made));
            }
        })
        .detach()
    });
    let peeked = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).peeked().map(|m| (m.lines.clone(), m.staged)));

    // a press on the mark, left of the second line's number, opens it and moves no caret
    let mark = |desk: &mut Desk| {
        let row = desk.on(window, |_, cx| view.read(cx).editor().read(cx).row_bounds(1).unwrap());
        let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
        let x = (0..60).map(|x| row.left() + px(x as f32)).find(|x| {
            let hit = desk.cx.update(|cx| editor.read(cx).hit_test(point(*x, row.center().y)));
            matches!(hit.unwrap().area, InputHitArea::Gutter { column: Some(GutterColumn::Decorations), .. })
        });
        point(x.expect("the strip of marks") + px(1.), row.center().y)
    };
    let at = mark(&mut desk);
    let click = |desk: &mut Desk, at| desk.on(window, |w, cx| w.drag(at, at, cx));
    click(&mut desk, at);
    assert_eq!(peeked(&mut desk), Some((1..2, false)));
    assert_eq!(desk.cx.update(|cx| view.read(cx).cursor(cx)), (1, 1));
    click(&mut desk, at);
    assert_eq!(peeked(&mut desk), None, "and closes it");

    // by the keyboard: from change to change, round past the end; Escape
    desk.keys(window, |w, cx| w.press("f7", cx));
    assert_eq!((peeked(&mut desk), desk.cx.update(|cx| view.read(cx).cursor(cx))), (Some((1..2, false)), (2, 1)));
    desk.keys(window, |w, cx| w.press("f7", cx));
    assert_eq!(peeked(&mut desk), Some((6..7, false)));
    desk.keys(window, |w, cx| w.press("f7", cx));
    desk.keys(window, |w, cx| w.press("shift-f7", cx));
    assert_eq!(peeked(&mut desk), Some((6..7, false)));
    desk.keys(window, |w, cx| w.press("escape", cx));
    assert_eq!(peeked(&mut desk), None);

    // staged: the index is to have this change alone; then it says so, and takes it out again
    desk.keys(window, |w, cx| w.press("shift-f7", cx));
    desk.on(window, |w, cx| w.click("peek-stage", cx));
    let one = "one\n2\nthree\nfour\nfive\nsix\n";
    assert_eq!(staging.borrow_mut().pop(), Some((HEAD.into(), one.into())));
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git(one), cx)));
    desk.wait(Duration::from_millis(1));
    assert_eq!(peeked(&mut desk), Some((1..2, true)), "the popover stays, and is of a staged change now");
    desk.on(window, |w, cx| w.click("peek-stage", cx));
    assert_eq!(staging.borrow_mut().pop(), Some((one.into(), HEAD.into())));

    // what is staged is not put back in the text: it would stay in the index, unseen
    let text = desk.core.text.clone();
    desk.on(window, |w, cx| w.click("peek-revert", cx));
    desk.on(window, |w, cx| view.update(cx, |v, cx| v.revert_change(w, cx)));
    desk.settle();
    assert_eq!((desk.core.text.clone(), peeked(&mut desk)), (text, Some((1..2, true))));

    // staged and changed again: what is not staged is meant first, and goes back to what is; both are gone to
    desk.keys(window, |w, cx| w.press("escape", cx));
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git("one\nTWO\nthree\nfour\nfive\nsix\n"), cx)));
    desk.wait(Duration::from_millis(1));
    let at = mark(&mut desk);
    click(&mut desk, at);
    assert_eq!(peeked(&mut desk), Some((1..2, false)));
    desk.keys(window, |w, cx| w.press("f7", cx));
    assert_eq!(peeked(&mut desk), Some((1..2, true)));
    desk.keys(window, |w, cx| w.press("shift-f7", cx));
    desk.on(window, |w, cx| w.click("peek-revert", cx));
    desk.settle();
    assert_eq!(desk.core.text, "one\nTWO\nthree\nfour\nfive\nsix\nseven\n");
    desk.keys(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git(HEAD), cx)));
    desk.wait(Duration::from_millis(300));
    let at = mark(&mut desk);
    click(&mut desk, at);

    // the old lines come back as an edit the user can undo; the keyboard is in the text
    desk.on(window, |w, cx| w.click("peek-revert", cx));
    desk.settle();
    assert_eq!((desk.core.text.clone(), peeked(&mut desk)), ("one\ntwo\nthree\nfour\nfive\nsix\nseven\n".into(), None));
    desk.keys(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    assert_eq!(desk.core.text, "one\n2\nthree\nfour\nfive\nsix\nseven\n");
    desk.wait(Duration::from_millis(300));

    // typing closes it: what it would do is not of these lines any more
    desk.keys(window, |w, cx| w.press("f7", cx));
    assert!(peeked(&mut desk).is_some());
    desk.keys(window, |w, cx| w.input("x", cx));
    assert_eq!(peeked(&mut desk), None);
    desk.on(window, |_, cx| view.update(cx, |v, cx| v.stage_change(cx)));
    assert!(staging.borrow().is_empty(), "nor before the marks are of the new text");
}

// A press is of what it began on: when something else is staged there before the button is let go it does
// nothing and says so, once, whether the new marks are drawn by then or not.
#[test]
fn a_press_ends_when_the_marks_are_others_before_it_does() {
    const HEAD: &str = "a\nb\nc\n";
    let git = |index: &str| Some(GitBase { head: HEAD.into(), index: Some(index.into()) });
    for button in ["peek-stage", "peek-revert"] {
        for (drawn, key) in [(true, false), (false, false), (true, true)] {
            let mut desk = Desk::new(Core::new(HEAD));
            let (window, view) = desk.editor("/p/a.txt");
            desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git("a\nB\nc\n"), cx)));
            desk.wait(Duration::from_millis(1));
            let staging = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let heard = staging.clone();
            desk.cx.update(|cx| {
                cx.subscribe(&view, move |_, event, _| {
                    if let EditorEvent::Stage { base, .. } = event {
                        heard.borrow_mut().push(base.index.clone().unwrap());
                    }
                })
                .detach()
            });
            desk.keys(window, |w, cx| w.press("f7", cx));
            let position = desk.on(window, |w, _| w.find(button).bounds().center());
            if key {
                // (the keyboard comes to it as it does to the others of a window)
                for _ in 0..40 {
                    if desk.on(window, |w, _| w.find(button).focused()) == Some(true) {
                        break;
                    }
                    desk.on(window, |w, cx| w.focus_next(cx));
                }
                assert_eq!(desk.on(window, |w, _| w.find(button).focused()), Some(true));
            }
            let event = |down: bool| match (key, down) {
                (true, true) => PlatformInput::KeyDown(KeyDownEvent { keystroke: Keystroke::parse("space").unwrap(), is_held: false, prefer_character_input: false }),
                (true, false) => PlatformInput::KeyUp(KeyUpEvent { keystroke: Keystroke::parse("space").unwrap() }),
                (false, true) => PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }),
                (false, false) => PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }),
            };
            desk.on(window, |w, cx| w.hover(button, cx));
            desk.cx.update_window(window, |_, w, cx| w.dispatch_event(event(true), cx)).unwrap();
            let up = std::rc::Rc::new(std::cell::RefCell::new((!drawn).then(|| event(false))));
            let ends = up.clone();
            desk.cx.update(|cx| {
                // (as the marks are new, and the window not drawn since)
                cx.observe(&view, move |_, cx| {
                    if let Some(event) = ends.take() {
                        window.update(cx, |_, w, cx| w.dispatch_event(event, cx)).unwrap();
                    }
                })
                .detach()
            });
            desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git("a\nD\nc\n"), cx)));
            desk.wait(Duration::from_millis(1));
            if drawn {
                desk.cx.update_window(window, |_, w, cx| w.dispatch_event(event(false), cx)).unwrap();
            }
            assert!(up.borrow().is_none());
            desk.settle();
            assert_eq!((staging.borrow().len(), &*desk.core.text), (0, HEAD), "{button}, drawn {drawn}, key {key}");
            let note = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).note().map(|n| n.to_string()));
            assert_eq!(note(&mut desk).as_deref(), Some(git_marks::STAGED_SINCE), "{button}, drawn {drawn}, key {key}");
            // the next one is of the new marks
            desk.on(window, |w, cx| w.click(button, cx));
            desk.settle();
            let done = if button == "peek-stage" { staging.borrow().first().cloned() } else { Some(desk.core.text.clone()) };
            assert_eq!(done.as_deref(), Some("a\nD\nc\n"), "{button}");
            // and that press is over: marks that come after it end none
            desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git("a\nE\nc\n"), cx)));
            desk.wait(Duration::from_millis(300));
            assert_eq!(note(&mut desk), None, "{button}, drawn {drawn}, key {key}");
        }
    }
}

// So does one an agent's edit ends, and one let go while the new marks are made.
#[test]
fn a_press_ends_when_the_text_or_what_git_has_is_another_before_it_does() {
    const TEXT: &str = "a\nb\nc\n";
    let git = |index: &str| Some(GitBase { head: "a\nB\nc\n".into(), index: Some(index.into()) });
    for (edit, button, why) in [(true, "peek-revert", "The text has changed since"), (true, "peek-stage", "The text has changed since"), (false, "peek-stage", "is being read again")] {
        let mut desk = Desk::new(Core::new(TEXT));
        let (window, view) = desk.editor("/p/a.txt");
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git("a\nB\nc\n"), cx)));
        desk.wait(Duration::from_millis(1));
        let staged = std::rc::Rc::new(std::cell::Cell::new(false));
        let heard = staged.clone();
        desk.cx.update(|cx| cx.subscribe(&view, move |_, event, _| heard.set(heard.get() || matches!(event, EditorEvent::Stage { .. }))).detach());
        desk.keys(window, |w, cx| w.press("f7", cx));
        let position = desk.on(window, |w, _| w.find(button).bounds().center());
        desk.on(window, |w, cx| w.hover(button, cx));
        let down = PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() });
        desk.cx.update_window(window, |_, w, cx| w.dispatch_event(down, cx)).unwrap();
        if edit {
            desk.on(window, |w, cx| view.update(cx, |v, cx| v.editor().update(cx, |e, cx| e.replace("x", w, cx))));
        } else {
            desk.cx.update(|cx| view.update(cx, |v, cx| (v.set_git(git("a\nD\nc\n"), cx), cx.notify())));
        }
        // (drawn, and nothing that waits is run)
        desk.cx.update_window(window, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
        let up = PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() });
        desk.cx.update_window(window, |_, w, cx| w.dispatch_event(up, cx)).unwrap();
        desk.settle();
        assert_eq!((staged.get(), desk.core.text.replace('x', "")), (false, TEXT.to_owned()), "{button}");
        let note = desk.cx.update(|cx| view.read(cx).note().map(|n| n.to_string()));
        assert!(note.as_ref().is_some_and(|note| note.contains(why)), "{button}: {note:?}");
    }
}

/// Where the strong mark of removed lines is in the picture: its middle, its top and its bottom.
fn removed_mark(desk: &mut Desk, window: gpui_kit::AnyWindowHandle, palette: &EditorPalette) -> (gpui_kit::Pixels, f32, f32) {
    desk.on(window, |_, _| {});
    let shot = desk.cx.capture_screenshot(window).unwrap();
    let scale = shot.width() as f32 / 800.;
    let c = Rgba::from(palette.removed);
    let want = [c.r, c.g, c.b].map(|v| (v * 255.).round() as i32);
    let drawn: Vec<_> = shot.enumerate_pixels().filter(|(x, _, p)| (*x as f32) < 40. * scale && (0..3).all(|i| (p[i] as i32 - want[i]).abs() <= 6)).map(|(x, y, _)| (x, y)).collect();
    (px(drawn[drawn.len() / 2].0 as f32 / scale), drawn[0].1 as f32 / scale, drawn.last().unwrap().1 as f32 / scale)
}

// At an empty last line, what was removed before it and behind it is drawn at one place: what is not staged is
// on top there, and is what a press on it and the commands at either line are of.
#[test]
fn what_is_drawn_on_top_at_an_empty_last_line_is_what_is_meant() {
    let palette = EditorPalette::default();
    let mut desk = Desk::new(Core::new("a\n"));
    desk.cx.update(|cx| palette.install(cx));
    let (window, view) = desk.editor("/p/a.txt");
    let base = GitBase { head: "a\nD\n\nE".into(), index: Some("a\n\nE".into()) };
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(base), cx)));
    desk.wait(Duration::from_millis(1));
    assert_eq!(desk.cx.update(|cx| view.read(cx).marks().iter().map(|m| (m.lines.clone(), m.staged)).collect::<Vec<_>>()), [(1..1, true), (2..2, false)]);
    let (x, top, bottom) = removed_mark(&mut desk, window, &palette);
    for y in [top, (top + bottom) / 2. - 1., (top + bottom) / 2. + 1., bottom] {
        desk.keys(window, |w, cx| w.press("escape", cx));
        desk.on(window, |w, cx| w.drag(point(x, px(y)), point(x, px(y)), cx));
        assert_eq!(desk.cx.update(|cx| view.read(cx).peeked().map(|m| (m.lines.clone(), m.staged))), Some((2..2, false)), "{y} of {top}..{bottom}");
    }
    desk.keys(window, |w, cx| w.press("escape", cx));
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let hears = heard.clone();
    desk.cx.update(|cx| {
        cx.subscribe(&view, move |_, event, _| {
            if let EditorEvent::Stage { mark, .. } = event {
                hears.borrow_mut().push(mark.staged);
            }
        })
        .detach()
    });
    for line in [1, 2] {
        desk.on(window, |_, cx| view.update(cx, |v, cx| (v.go_to(line, 1, cx), v.stage_change(cx))));
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(GitBase { head: "a\nD\n\nE".into(), index: Some("a\n\nE".into()) }), cx)));
    }
    assert_eq!(*heard.borrow(), [false, false]);
}

// Lines taken out of the middle of what is staged: the mark of that is on top, and is what a press on it and
// the commands at either line are of. A press beside it is on the staged one.
#[test]
fn what_is_drawn_on_top_is_what_is_meant() {
    let palette = EditorPalette::default();
    for act in ["press", "stage", "revert"] {
        let mut desk = Desk::new(Core::new("a\nB1\nB3\nc\n"));
        desk.cx.update(|cx| palette.install(cx));
        let (window, view) = desk.editor("/p/a.txt");
        let base = GitBase { head: "a\nb\nc\n".into(), index: Some("a\nB1\nB2\nB3\nc\n".into()) };
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(base), cx)));
        desk.wait(Duration::from_millis(1));
        let peeked = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).peeked().map(|m| (m.lines.clone(), m.staged)));
        let heard = std::rc::Rc::new(std::cell::RefCell::new(None));
        let hears = heard.clone();
        desk.cx.update(|cx| {
            cx.subscribe(&view, move |_, event, _| {
                if let EditorEvent::Stage { base, text, mark } = event {
                    *hears.borrow_mut() = git_marks::stage(base, &text.to_string(), mark, base.index.as_ref().unwrap()).ok();
                }
            })
            .detach()
        });
        match act {
            "press" => {
                let (x, top, bottom) = removed_mark(&mut desk, window, &palette);
                let rows = desk.on(window, |_, cx| [1, 2].map(|row| view.read(cx).editor().read(cx).row_bounds(row).unwrap().center().y));
                let mut press = |y| {
                    desk.keys(window, |w, cx| w.press("escape", cx));
                    desk.on(window, |w, cx| w.drag(point(x, y), point(x, y), cx));
                    peeked(&mut desk)
                };
                for y in [top, (top + bottom) / 2., bottom] {
                    assert_eq!(press(px(y)), Some((2..2, false)), "{y} of {top}..{bottom}");
                }
                for y in rows {
                    assert_eq!(press(y), Some((1..3, true)));
                }
            }
            "stage" => {
                desk.on(window, |_, cx| view.update(cx, |v, cx| (v.go_to(2, 1, cx), v.stage_change(cx))));
                assert_eq!(heard.borrow().as_deref(), Some("a\nB1\nB3\nc\n"));
            }
            _ => {
                desk.on(window, |w, cx| view.update(cx, |v, cx| (v.go_to(3, 1, cx), v.revert_change(w, cx))));
                desk.settle();
                assert_eq!(desk.core.text, "a\nB1\nB2\nB3\nc\n");
            }
        }
    }
}

// What the index has behind the last line of the text is at that line, to see, to put back and to stage.
#[test]
fn a_change_behind_the_last_line_has_its_popover_there() {
    for (staged, button) in [(false, "peek-stage"), (true, "peek-stage"), (false, "peek-revert")] {
        let mut desk = Desk::new(Core::new("a\nb"));
        let (window, view) = desk.editor("/p/a.txt");
        let base = GitBase { head: "a\nb\n".into(), index: Some("a\nb\nindex-only".into()) };
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(base), cx)));
        desk.wait(Duration::from_millis(1));
        let heard = std::rc::Rc::new(std::cell::RefCell::new(None));
        let hears = heard.clone();
        desk.cx.update(|cx| {
            cx.subscribe(&view, move |_, event, _| {
                if let EditorEvent::Stage { base, text, mark } = event {
                    *hears.borrow_mut() = git_marks::stage(base, &text.to_string(), mark, base.index.as_ref().unwrap()).ok();
                }
            })
            .detach()
        });
        for _ in 0..=usize::from(staged) {
            desk.keys(window, |w, cx| w.press("f7", cx));
        }
        assert_eq!(desk.cx.update(|cx| view.read(cx).peeked().map(|m| (m.lines.clone(), m.staged))), Some((2..2, staged)));
        let (last, top) = desk.on(window, |w, cx| (view.read(cx).editor().read(cx).row_bounds(1).unwrap(), w.find(button).bounds().top()));
        assert!((last.bottom()..last.bottom() + last.size.height).contains(&top), "right below the last line: {top:?} {last:?}");
        desk.on(window, |w, cx| w.click(button, cx));
        desk.settle();
        if button == "peek-stage" {
            assert_eq!(heard.borrow().as_deref(), Some(if staged { "a\nb\n" } else { "a\nb" }));
        } else {
            assert_eq!(desk.core.text, "a\nb\nindex-only");
        }
    }
}

// A browser's edits are on their way here: the core's word that the file is unsaved counts until they are.
#[test]
fn a_file_is_unsaved_when_the_core_is_ahead_and_says_so() {
    let mut desk = Desk::new(Core::new("one\n"));
    desk.editor("/p/a.txt");
    let store = desk.store.clone();
    let tell = |desk: &mut Desk, ahead: u64, dirty: bool| {
        let row = deckhand_editor::doc_sync::DocRow { path: "/p/a.txt".into(), rev: desk.core.rev + ahead, dirty, ..desk.core.row() };
        desk.cx.update(|cx| {
            store.update(cx, |s, cx| s.on_rows(&[row], cx));
            store.read(cx).unsaved_anywhere(cx)
        })
    };
    assert!(tell(&mut desk, 0, false).is_empty());
    assert_eq!(tell(&mut desk, 1, true), ["/p/a.txt"]);
    assert!(tell(&mut desk, 1, false).is_empty());
}

// HEAD moves to a much shorter text while the popover is open: the window draws before the marks of that are made.
#[test]
fn the_marks_and_what_git_has_are_always_of_each_other() {
    let lines = |n: usize| (0..n).map(|n| format!("{n}\n")).collect::<String>();
    let mut desk = Desk::new(Core::new(&lines(30).replace("28\n", "x\n")));
    let (window, view) = desk.editor("/p/a.txt");
    let git = |head: String| Some(GitBase { index: Some(head.clone()), head });
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(git(lines(30)), cx)));
    desk.wait(Duration::from_millis(1));
    desk.keys(window, |w, cx| w.press("f7", cx));
    assert_eq!(desk.cx.update(|cx| view.read(cx).peeked().map(|m| m.old.clone())), Some(28..29));
    let staging = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let heard = staging.clone();
    desk.cx.update(|cx| {
        cx.subscribe(&view, move |_, event, _| {
            if let EditorEvent::Stage { base, mark, .. } = event {
                heard.borrow_mut().push((base.head.clone(), mark.old.clone()));
            }
        })
        .detach()
    });
    desk.on(window, |w, cx| {
        view.update(cx, |v, cx| v.set_git(git(lines(2)), cx));
        w.render_frame(cx);
        view.update(cx, |v, cx| v.stage_change(cx));
    });
    assert!(staging.borrow().is_empty(), "what is seen is not what git has any more");
    desk.wait(Duration::from_millis(1));
    assert_eq!(desk.cx.update(|cx| view.read(cx).marks().iter().map(|m| (m.old.start, m.old.end)).collect::<Vec<_>>()), [(2, 2)]);
    // no git any more: no marks at once, and none come late
    desk.cx.update(|cx| view.update(cx, |v, cx| (v.set_git(git(lines(3)), cx), v.set_git(None, cx))));
    desk.wait(Duration::from_millis(300));
    assert!(desk.cx.update(|cx| view.read(cx).marks().is_empty() && !view.read(cx).has_git()));
}

#[test]
fn a_conflict_asks_and_keep_mine_saves_over_it() {
    let mut desk = Desk::new(Core::new("mine\n"));
    let (window, view) = desk.editor("/p/a.txt");
    desk.keys(window, |w, cx| w.input("x", cx));
    desk.settle();
    desk.core.write_disk("theirs\n");
    desk.keys(window, |w, cx| w.press("cmd-s", cx));
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("theirs\n"));
    desk.on(window, |w, cx| w.click("keep", cx));
    desk.settle();
    desk.on(window, |w, cx| {
        assert!(w.try_find("keep").is_none(), "the question goes");
        w.press("cmd-s", cx);
    });
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("xmine\n"));
    assert_eq!(desk.shown(&view), "xmine\n");
}

#[test]
fn a_composition_replaces_nothing_an_agent_changed_meanwhile() {
    let mut desk = Desk::new(Core::new("abcd"));
    let (window, view) = desk.editor("/p/a.txt");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    desk.keys(window, |w, cx| w.press("right", cx));
    desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, "にほん", None, window, cx)));
    desk.agent(AGENT, vec![Op::new(3, 1, "D")]);
    desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_text_in_range(None, "日本", window, cx)));
    let edit = desk.sent.borrow().back().map(|(_, command)| command.clone());
    let Some(DocCommand::DocEdit { ops, .. }) = edit else { panic!("{edit:?}") };
    assert_eq!(ops.iter().map(|o| (o.at, o.del, o.ins.as_str())).collect::<Vec<_>>(), [(1, 0, "日本")]);
    desk.settle();
    assert_eq!(desk.core.text, "a日本bcD");
    assert_eq!(desk.shown(&view), desk.core.text);
}

/// An input method that is given up tells of no edit, though a selection it took the place of is gone: the
/// document has what is seen, however it ends, and an undo has the words back.
#[test]
fn a_composition_given_up_leaves_the_document_what_is_seen() {
    const WAS: &str = "hello world\n";
    // what the input method and the keys do, one after the other: "" gives up, "<" and "^" are keys
    let ways: [&[&str]; 8] = [&["ni", ""], &["ni", "n", ""], &["ni", "^", ""], &["ni", "^"], &["ni", "<"], &["ni", "<", ""], &[""], &["ni", "", "に", ""]];
    let cases = ways.iter().flat_map(|w| (0..8).map(move |n| (*w, n & 1 > 0, n & 2 > 0, n & 4 > 0)));
    side_by_side(cases, |(steps, selects, at_once, remote)| {
        let how = format!("{steps:?} selects {selects} at once {at_once} remote {remote}");
        let mut desk = Desk::new(Core::new(WAS));
        let (window, view) = desk.editor("/p/a.txt");
        let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
        desk.on(window, |w, cx| {
            editor.update(cx, |e, cx| {
                e.focus(w, cx);
                e.set_selected_range(if selects { 0..5 } else { 5..5 }, cx);
            })
        });
        let mark = |text: &str, w: &mut Window, cx: &mut App| editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, text, None, w, cx));
        let step = |step: &str, w: &mut Window, cx: &mut App| match step {
            "<" => w.press("backspace", cx),
            "^" => w.press("escape", cx),
            text => mark(text, w, cx),
        };
        if at_once {
            // (nobody sees it compose)
            desk.on(window, |w, cx| steps.iter().for_each(|s| step(s, w, cx)));
        }
        for (n, s) in steps.iter().enumerate().filter(|_| !at_once) {
            desk.on(window, |w, cx| step(s, w, cx));
            if n == 0 && remote {
                desk.agent(AGENT, vec![Op::new(11, 0, "!")]);
            }
        }
        desk.settle();
        let shown = desk.shown(&view);
        assert_eq!(shown, desk.core.text, "{how}");
        assert_eq!(shown.contains('!'), remote && !at_once, "{how}");
        assert_eq!(desk.unsaved().is_empty(), shown == WAS, "{how}: {shown:?}");
        if steps == ["ni", ""] {
            assert_eq!(shown.replace('!', ""), if selects { " world\n" } else { WAS }, "{how}");
        }
        // whatever is typed next goes where it is seen, and undone the words are there
        desk.keys(window, |w, cx| w.input("x", cx));
        desk.settle();
        assert_eq!(desk.shown(&view), desk.core.text, "{how}");
        for _ in 0..4 {
            desk.keys(window, |w, cx| w.press("cmd-z", cx));
            desk.settle();
        }
        assert_eq!(desk.shown(&view), desk.core.text, "{how}");
        assert_eq!(desk.core.text.replace('!', ""), WAS, "{how}");
    });
}

#[test]
fn a_save_waits_for_the_composition_to_end() {
    let mut desk = Desk::new(Core::new("ab"));
    let (window, view) = desk.editor("/p/a.txt");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    let mark = |desk: &mut Desk, text: &'static str| desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, text, None, window, cx)));
    desk.keys(window, |w, cx| w.input("x", cx));
    mark(&mut desk, "にほ");
    desk.on(window, |window, cx| view.update(cx, |v, cx| v.save(window, cx)));
    desk.settle();
    assert_eq!((desk.core.text.as_str(), desk.core.disk.as_deref()), ("xab", Some("ab")), "nothing unfinished goes out, nor to disk");
    desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_text_in_range(None, "日本", window, cx)));
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("x日本ab"), "saved when it is over");
    // given up: saved without it, and once
    desk.keys(window, |w, cx| w.input("y", cx));
    mark(&mut desk, "z");
    desk.on(window, |window, cx| view.update(cx, |v, cx| v.save(window, cx)));
    desk.on(window, |window, cx| editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, "", None, window, cx)));
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("x日本yab"));
    desk.keys(window, |w, cx| w.input("q", cx));
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("x日本yab"));
    assert_eq!(desk.unsaved(), ["/p/a.txt"]);
    // the view goes in the middle of one
    mark(&mut desk, "z");
    desk.on(window, |window, cx| view.update(cx, |v, cx| v.save(window, cx)));
    drop((view, editor));
    desk.cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("x日本yqab"));
}

/// "/p/link.txt" leads to "/p/a.txt": the core answers both with one document.
#[test]
fn a_file_opened_by_two_paths_is_one_document() {
    let mut desk = Desk::new(Core::new("text\n"));
    let (first, a) = desk.editor("/p/a.txt");
    desk.keys(first, |w, cx| w.input("1", cx)); // not sent yet
    let link = desk.document("/p/link.txt", 2);
    let shown = link.clone();
    let (second, b) = desk.window(move |window, cx| CodeEditorView::new(shown, window, cx));
    desk.settle();
    assert_eq!(desk.core.attached, [1, 2]);
    assert_eq!((desk.shown(&a), desk.shown(&b)), ("1text\n".into(), "1text\n".into()));
    let one = desk.document("/p/a.txt", 1);
    // asked for again by the other path: the core says once more that it is this file
    let again = desk.document("/p/link.txt", 2);
    desk.settle();
    // typed in either, at once and before any reply: both have it, and the core has it once
    desk.keys(first, |w, cx| w.input("2", cx));
    let editor = desk.cx.update(|cx| b.read(cx).editor().clone());
    desk.on(second, |w, cx| {
        editor.update(cx, |e, cx| e.focus(w, cx));
        w.press("cmd-down", cx);
        w.input("3", cx);
    });
    assert_eq!((desk.shown(&a), desk.shown(&b)), ("12text\n3".into(), "12text\n3".into()));
    let states = desk.cx.update(|cx| [&one, &link, &again].map(|d| (d.read(cx).sync().text().to_string(), d.read(cx).sync().dirty(), d.read(cx).sync().rev())));
    assert!(states[0] == states[1] && states[0] == states[2], "{states:?}");
    desk.settle();
    assert_eq!(desk.core.text, "12text\n3");
    assert_eq!(desk.unsaved().len(), 1);
    // an agent's edit, a save and an undo from the second
    desk.agent(AGENT, vec![Op::new(0, 0, "> ")]);
    assert_eq!((desk.shown(&a), desk.shown(&b)), ("> 12text\n3".into(), "> 12text\n3".into()));
    desk.keys(second, |w, cx| w.press("cmd-s", cx));
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("> 12text\n3"));
    assert!(desk.unsaved().is_empty());
    assert!(!desk.cx.update(|cx| link.read(cx).sync().dirty()));
    // the first tab goes: the second goes on
    desk.cx.update(|cx| one.update(cx, |d, cx| d.act(cx, |s| s.close_tab(1, false))));
    desk.settle();
    assert_eq!(desk.core.attached, [2]);
    desk.agent(AGENT, vec![Op::new(0, 2, "")]);
    assert_eq!(desk.shown(&b), "12text\n3");
}

/// A save makes the file anew under its own name: a hard link still has the old one, and is another
/// document when it is opened again.
#[test]
fn a_hard_link_opened_after_a_save_is_a_document_of_its_own() {
    let mut desk = Desk::new(Core::new("text\n"));
    desk.links = vec!["/p/link.txt"];
    let (window, view) = desk.editor("/p/a.txt");
    let link = desk.document("/p/link.txt", 2);
    desk.settle();
    assert_eq!(desk.core.attached, [1, 2], "one document so far");
    desk.cx.update(|cx| link.update(cx, |d, cx| d.act(cx, |s| s.close_tab(2, false))));
    desk.on(window, |w, cx| {
        w.input("new ", cx);
        w.press("cmd-s", cx);
    });
    desk.settle();
    assert_eq!(desk.core.disk.as_deref(), Some("new text\n"));

    let shown = desk.document("/p/link.txt", 2);
    let (window, other) = desk.window(move |window, cx| CodeEditorView::new(shown, window, cx));
    desk.settle();
    assert_eq!((desk.shown(&other), desk.shown(&view)), ("text\n".into(), "new text\n".into()));
    let editor = desk.cx.update(|cx| other.read(cx).editor().clone());
    desk.on(window, |w, cx| {
        editor.update(cx, |e, cx| e.focus(w, cx));
        w.input("old ", cx);
        w.press("cmd-s", cx);
    });
    desk.settle();
    assert_eq!((desk.shown(&other), desk.shown(&view)), ("old text\n".into(), "new text\n".into()));
    assert_eq!((desk.core.disk.as_deref(), desk.apart[0].1.disk.as_deref()), (Some("new text\n"), Some("old text\n")));
}

/// Two files with unsaved text that are one when the core is back. One had changed for that, so the
/// text of both waits for the user, though an edit of the other was on its way.
#[test]
fn two_documents_that_became_one_file_wait_for_the_user_together() {
    let mut desk = Desk::new(Core::new("text\n"));
    desk.apart = vec![("/p/link.txt", Core::new("old\n"))];
    desk.apart[0].1.id = 100;
    let (first, a) = desk.editor("/p/a.txt");
    desk.keys(first, |w, cx| w.input("1", cx));
    let (second, b) = {
        let doc = desk.document("/p/link.txt", 2);
        desk.window(move |window, cx| CodeEditorView::new(doc, window, cx))
    };
    desk.settle();
    let editor = desk.cx.update(|cx| b.read(cx).editor().clone());
    desk.on(second, |w, cx| {
        editor.update(cx, |e, cx| e.focus(w, cx));
        w.input("2", cx);
    });
    desk.settle();
    assert_eq!((desk.shown(&a), desk.shown(&b)), ("1text\n".into(), "2old\n".into()));

    let store = desk.store.clone();
    desk.cx.update(|cx| store.update(cx, |s, cx| s.link_lost(cx)));
    desk.core.restart(false);
    desk.apart.clear();
    desk.cx.update(|cx| store.update(cx, |s, cx| s.link_up(false, cx)));
    desk.core_step(); // a.txt is as it was: its edit goes out
    assert!(matches!(desk.sent.borrow().back(), Some((_, DocCommand::DocEdit { .. }))));
    desk.settle();
    let text = desk.shown(&a);
    assert!(text.contains('1') && text.contains('2') && text == desk.shown(&b), "{text:?} {:?}", desk.shown(&b));
    for view in [&a, &b] {
        desk.cx.update(|cx| {
            let sync = view.read(cx).document().read(cx).sync();
            sync.check().unwrap();
            assert!(sync.conflict() && sync.dirty());
        });
    }
    desk.on(first, |w, cx| w.click("keep", cx));
    desk.settle();
    assert_eq!((desk.shown(&b), &desk.core.text), (text.clone(), &text));
    assert!(!desk.cx.update(|cx| b.read(cx).document().read(cx).sync().conflict()));
}

/// The core took both tabs' views away with the close of tab 0, before it was known that they are
/// of one document.
#[test]
fn a_file_opened_by_another_path_while_its_last_view_closes_is_attached() {
    let mut desk = Desk::new(Core::new("text\n"));
    let first = desk.document("/p/a.txt", 0);
    desk.settle();
    let link = desk.document("/p/link.txt", 2);
    desk.cx.update(|cx| first.update(cx, |d, cx| d.act(cx, |s| s.close_tab(0, false))));
    assert_eq!(desk.sent.borrow().len(), 2, "the open, then the close");
    desk.settle();
    assert_eq!((desk.core.attached.as_slice(), desk.core.live), (&[2][..], true));
    desk.agent(AGENT, vec![Op::new(0, 0, "> ")]);
    assert_eq!(desk.cx.update(|cx| link.read(cx).sync().text().to_string()), "> text\n");
}

#[test]
fn a_conflict_told_before_the_document_opens_is_shown() {
    let mut core = Core::new("a\n");
    let rev = core.rev;
    core.edit(AGENT, rev, &[Op::new(0, 0, "x")], 0).unwrap();
    core.write_disk("theirs\n");
    let mut desk = Desk::new(core);
    let doc = desk.document("/p/a.txt", 1);
    desk.rows(); // State first, then doc_open's result
    let (window, _view) = desk.window(move |window, cx| CodeEditorView::new(doc, window, cx));
    desk.settle();
    desk.on(window, |w, _| assert!(w.try_find("keep").is_some(), "the conflict's buttons"));
}

// ---- diffs ----

/// `git diff` of: a changed file with two hunks far apart, an added, a deleted, an empty and a
/// binary one, and one renamed.
const PATCH: &str = "\
diff --git a/src/one.rs b/src/one.rs
index 1..2 100644
--- a/src/one.rs
+++ b/src/one.rs
@@ -1,4 +1,4 @@ fn top()
 fn one() {
-    let x = 1;
+    let x = 22;
 }
 // é
@@ -40,3 +40,4 @@
 a
+--- not a header
 b
 c
diff --git a/new.txt b/new.txt
new file mode 100644
index 0..1
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+first
+second
\\ No newline at end of file
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 1..0
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-bye
diff --git a/empty.txt b/empty.txt
new file mode 100644
index 0..0
diff --git a/pic.png b/pic.png
index 1..2 100644
Binary files a/pic.png and b/pic.png differ
diff --git a/a.txt b/b.txt
similarity index 100%
rename from a.txt
rename to b.txt
";

fn diff(desk: &mut Desk, patch: &'static str) -> (gpui_kit::AnyWindowHandle, Entity<DiffView>) {
    desk.window(move |_, cx| DiffView::new(patch, cx))
}

#[test]
fn a_diff_has_its_files_and_hunks_in_either_mode() {
    let mut desk = Desk::new(Core::new(""));
    let (window, view) = diff(&mut desk, PATCH);
    let state = desk.cx.update(|cx| view.read(cx).state().clone());
    for mode in [DiffMode::Unified, DiffMode::Split] {
        desk.on(window, |w, cx| w.click(if mode == DiffMode::Split { "split" } else { "unified" }, cx));
        assert_eq!(desk.cx.update(|cx| view.read(cx).mode(cx)), mode);
        desk.cx.capture_screenshot(window).unwrap();
    }
    desk.cx.update(|cx| {
        let files = state.read(cx).files();
        let about: Vec<_> = files.iter().map(|f| (f.path().as_ref(), f.status(), f.additions(), f.deletions(), f.is_binary())).collect();
        use DiffFileStatus::{Added, Deleted, Modified, Renamed};
        assert_eq!(
            about,
            [
                ("src/one.rs", Modified, 2, 1, false),
                ("new.txt", Added, 2, 0, false),
                ("gone.txt", Deleted, 0, 1, false),
                ("empty.txt", Added, 0, 0, false),
                ("pic.png", Modified, 0, 0, true),
                ("b.txt", Renamed, 0, 0, false)
            ]
        );
        let hunks = view.read(cx).hunks();
        let headers: Vec<_> = hunks.iter().map(|h| (h.path.as_ref(), h.header.as_str())).collect();
        assert_eq!(headers, [("src/one.rs", "@@ -1,4 +1,4 @@ fn top()"), ("src/one.rs", "@@ -40,3 +40,4 @@"), ("new.txt", "@@ -0,0 +1,2 @@"), ("gone.txt", "@@ -1 +0,0 @@")]);
        assert_eq!((hunks[0].first.side(), hunks[0].first.line(), hunks[0].last.side(), hunks[0].last.line()), (DiffSide::Original, 2, DiffSide::Modified, 2));
        assert_eq!((hunks[1].first.line(), hunks[1].last.line()), (41, 41));
        // each stands alone as a patch
        for h in hunks {
            let alone = DiffFile::parse(&h.patch).unwrap_or_else(|e| panic!("{e}:\n{}", h.patch));
            assert_eq!((alone.len(), alone[0].path()), (1, &h.path));
            assert!(state.read(cx).has_line(&h.first) && state.read(cx).has_line(&h.last));
        }
        let whole: usize = hunks.iter().map(|h| DiffFile::parse(&h.patch).unwrap()[0].additions()).sum();
        assert_eq!(whole, files.iter().map(|f| f.additions()).sum::<usize>());
    });
}

#[test]
fn hunks_are_gone_to_in_turn_and_acted_on() {
    let mut desk = Desk::new(Core::new(""));
    let (window, view) = diff(&mut desk, PATCH);
    let done = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let act = |name: &'static str| {
        let done = done.clone();
        HunkAction::new(name, move |h, _, _| done.borrow_mut().push((name, h.path.to_string(), h.header.clone())))
    };
    let actions = vec![act("Stage"), act("Revert")];
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_hunk_actions(actions, cx)));
    let at = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).current_hunk().map(|h| h.header.clone()));
    let mut seen = Vec::new();
    for _ in 0..5 {
        desk.on(window, |w, cx| w.click("next-hunk", cx));
        seen.push(at(&mut desk).unwrap());
    }
    assert_eq!(seen[0], "@@ -1,4 +1,4 @@ fn top()");
    assert_eq!(seen[0], seen[4], "round past the end");
    assert_eq!(seen.iter().collect::<std::collections::HashSet<_>>().len(), 4);
    // where it was is kept as lines are broken and unbroken
    for _ in 0..2 {
        desk.on(window, |w, cx| w.click("wrap", cx));
    }
    assert_eq!(at(&mut desk), seen.last().cloned());
    desk.on(window, |w, cx| w.click("previous-hunk", cx));
    assert_eq!(at(&mut desk).as_deref(), Some("@@ -1 +0,0 @@"));
    desk.on(window, |w, cx| {
        let focus = view.focus_handle(cx);
        w.focus(&focus, cx);
        w.press("f7", cx);
        w.render_frame(cx);
        w.click("hunk-0-0", cx);
        w.click("hunk-1-1", cx);
    });
    assert_eq!(*done.borrow(), [("Stage", "src/one.rs".to_owned(), "@@ -1,4 +1,4 @@ fn top()".to_owned()), ("Revert", "src/one.rs".to_owned(), "@@ -40,3 +40,4 @@".to_owned())]);
}

/// The core sends a file's hunks alone, and its path apart (changes_diff_read).
#[test]
fn hunks_with_no_file_header_are_shown_and_acted_on() {
    let tracked = &PATCH[PATCH.find("@@ -1,4").unwrap()..PATCH.find("diff --git a/new.txt").unwrap()];
    let untracked = "@@ -0,0 +1,2 @@ new file\n+first\n+--- second\n";
    let removed = "@@ -1,2 +0,0 @@\n-a\n-b\n";
    let mut desk = Desk::new(Core::new(""));
    let (window, view) = diff(&mut desk, "");
    let done = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let act = |name: &'static str| {
        let done = done.clone();
        HunkAction::new(name, move |h, _, _| done.borrow_mut().push((name, h.path.to_string(), h.header.clone(), h.patch.clone())))
    };
    let actions = vec![act("Stage"), act("Revert")];
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_hunk_actions(actions, cx)));
    let odd = "a dir/\"q\"\tü.rs";
    for (path, patch, status, counts, headers) in [
        ("src/one.rs", tracked, DiffFileStatus::Modified, (2, 1), &["@@ -1,4 +1,4 @@ fn top()", "@@ -40,3 +40,4 @@"][..]),
        ("two words.txt", untracked, DiffFileStatus::Added, (2, 0), &["@@ -0,0 +1,2 @@ new file"]),
        ("emptied.txt", removed, DiffFileStatus::Modified, (0, 2), &["@@ -1,2 +0,0 @@"]),
        (odd, tracked, DiffFileStatus::Modified, (2, 1), &["@@ -1,4 +1,4 @@ fn top()", "@@ -40,3 +40,4 @@"]),
    ] {
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch_for_path(path, patch, cx)));
        desk.on(window, |w, cx| {
            let v = view.read(cx);
            assert_eq!(v.error(), None, "{path}");
            let files = v.state().read(cx).files();
            assert_eq!((files.len(), files[0].path().as_ref(), files[0].status()), (1, path, status));
            assert_eq!((files[0].additions(), files[0].deletions()), counts);
            assert_eq!(v.hunks().iter().map(|h| h.header.as_str()).collect::<Vec<_>>(), headers);
            for h in v.hunks() {
                let alone = DiffFile::parse(&h.patch).unwrap_or_else(|e| panic!("{e}:\n{}", h.patch));
                assert_eq!((alone.len(), alone[0].path().as_ref()), (1, path));
                assert!(v.state().read(cx).has_line(&h.first) && v.state().read(cx).has_line(&h.last));
            }
            // as `git apply` takes it (tried by hand: a space, a quote and a new file)
            let head = match path {
                "two words.txt" => "--- /dev/null\n+++ b/two words.txt\t\n@@ ",
                "src/one.rs" => "--- a/src/one.rs\n+++ b/src/one.rs\n@@ ",
                "emptied.txt" => "--- a/emptied.txt\n+++ b/emptied.txt\n@@ ",
                _ => "--- \"a/a dir/\\042q\\042\\011\\303\\274.rs\"\n+++ \"b/a dir/\\042q\\042\\011\\303\\274.rs\"\n@@ ",
            };
            assert!(v.hunks().iter().all(|h| h.patch.starts_with(head)), "{}", v.hunks()[0].patch);
            w.click("hunk-0-0", cx);
            w.click("hunk-0-1", cx);
        });
        desk.cx.capture_screenshot(window).unwrap();
        let (header, patch) = desk.cx.update(|cx| (view.read(cx).hunks()[0].header.clone(), view.read(cx).hunks()[0].patch.clone()));
        assert_eq!(std::mem::take(&mut *done.borrow_mut()), ["Stage", "Revert"].map(|name| (name, path.to_owned(), header.clone(), patch.clone())));
    }
    // no path given: shown all the same; and a whole diff keeps its own
    let paths = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).hunks().iter().map(|h| h.path.to_string()).collect::<Vec<_>>());
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch(tracked, cx)));
    assert_eq!(paths(&mut desk), ["changes", "changes"]);
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch_for_path("other", PATCH, cx)));
    assert_eq!(paths(&mut desk), ["src/one.rs", "src/one.rs", "new.txt", "gone.txt"]);
}

#[test]
fn nothing_a_cut_and_a_wrong_patch_are_shown_as_such() {
    let mut desk = Desk::new(Core::new(""));
    let (window, view) = diff(&mut desk, "");
    let state = |desk: &mut Desk| {
        desk.on(window, |w, cx| {
            w.press("f7", cx); // nowhere to go
            let v = view.read(cx);
            (v.hunks().len(), v.state().read(cx).files().len(), v.error().map(str::to_owned))
        })
    };
    assert_eq!(state(&mut desk), (0, 0, None));
    let cut = &PATCH[..PATCH.find(" b\n c\n").unwrap()];
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch(cut, cx)));
    assert_eq!(state(&mut desk), (2, 1, None), "cut at the core's limit: what there is");
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch("not a diff", cx)));
    let (hunks, files, error) = state(&mut desk);
    assert!((hunks, files) == (0, 0) && error.is_some());
    // Windows line ends, and no Git header
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch("--- a/x\r\n+++ b/x\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n--- a/y\r\n+++ b/y\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n", cx)));
    assert_eq!(state(&mut desk), (2, 2, None));
    assert_eq!(desk.cx.update(|cx| view.read(cx).hunks()[1].path.to_string()), "y");
}

#[test]
fn a_fold_opens_and_closes_and_far_hunks_scroll_in() {
    let mut body = String::new();
    for i in 1..=400 {
        body += &if i == 5 || i == 390 { format!("-old {i}\n+new {i}\n") } else { format!(" line {i}\n") };
    }
    let patch: &'static str = format!("--- a/l.txt\n+++ b/l.txt\n@@ -1,400 +1,400 @@\n{body}").leak();
    let mut desk = Desk::new(Core::new(""));
    let (window, view) = diff(&mut desk, patch);
    let state = desk.cx.update(|cx| view.read(cx).state().clone());
    let top = |desk: &mut Desk| desk.on(window, |_, cx| state.read(cx).top_visible_line(DiffSide::Modified).map(|p| p.line()));
    let far = gpui_kit::component::diff::DiffLinePosition::new("l.txt", DiffSide::Modified, 390);
    let go = |desk: &mut Desk| desk.cx.update(|cx| state.update(cx, |s, cx| s.scroll_to_line(far.clone(), cx)));
    go(&mut desk);
    let folded = top(&mut desk).unwrap();
    assert!(folded <= 387, "folded, all of it nearly fits: {folded}");
    desk.on(window, |w, cx| w.click("expand", cx));
    go(&mut desk);
    let open = top(&mut desk).unwrap();
    desk.on(window, |w, cx| w.click("collapse", cx));
    assert!(open > 300, "{folded} {open}");
}

/// Staging a hunk leaves the ones below it where they are on screen; another file starts at its top.
#[test]
fn a_diff_that_is_read_again_stays_where_it_was_scrolled_to() {
    let hunk = |old: usize, new: usize| {
        let near = |from: usize| (from..from + 3).map(|n| format!(" line {n}\n")).collect::<String>();
        let added: String = (0..30).map(|n| format!("+added {n}\n")).collect();
        format!("@@ -{old},6 +{new},36 @@\n{}{added}{}", near(new), near(new + 33))
    };
    let (before, after) = ([hunk(1, 1), hunk(101, 131), hunk(201, 261)].concat(), [hunk(131, 131), hunk(231, 261)].concat());
    let mut desk = Desk::new(Core::new(""));
    let (window, view) = diff(&mut desk, "");
    let show = |desk: &mut Desk, path: &str, patch: &str| {
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_patch_for_path(path, patch, cx)));
        desk.on(window, |_, _| {});
        desk.on(window, |_, cx| view.read(cx).state().read(cx).top_visible_line(DiffSide::Modified).map(|at| at.line()))
    };
    show(&mut desk, "a.rs", &before);
    desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to_hunk(1, cx)));
    desk.on(window, |_, _| {});
    let near = show(&mut desk, "a.rs", &after).unwrap();
    assert!((131..=136).contains(&near), "{near}");
    assert!(show(&mut desk, "b.rs", &before).unwrap() < 5);
}

// ---- Markdown ----

#[test]
fn the_preview_follows_the_live_text_and_its_links_go_out() {
    let text = "# Title\n\nSome **bold** `code` and [a link](docs/other.md#part).\n\n- one\n- two\n\n> quoted\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n";
    let mut desk = Desk::new(Core::new(text));
    let doc = desk.document("/p/readme.md", 1);
    let (window, view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = events.clone();
    desk.cx.update(|cx| cx.subscribe(&view, move |_, event: &MarkdownEvent, _| out.borrow_mut().push(event.clone())).detach());
    let rendered = |desk: &mut Desk| desk.on(window, |_, cx| view.read(cx).preview().read(cx).rendered_text().as_str().to_owned());
    let shown = rendered(&mut desk);
    for part in ["Title", "Some bold code and a link", "one", "quoted", "1", "fn main() {}"] {
        assert!(shown.contains(part), "{part:?} in {shown:?}");
    }
    assert!(!shown.contains("**") && !shown.contains("```"));
    // what else is done with this very file, whatever the window's own actions are about just now
    let ran = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let runs = ran.clone();
    desk.cx.update(|cx| {
        cx.on_action(move |run: &deckhand_kit::RunAction, _: &mut App| runs.borrow_mut().push(run.spec().id.to_string()));
    });
    for button in ["markdown-find", "markdown-edit", "markdown-reveal"] {
        desk.on(window, |w, cx| w.click(button, cx));
    }
    assert!(ran.borrow().is_empty(), "{ran:?}");
    assert!(desk.on(window, |_, cx| view.read(cx).finding().is_some()));
    assert_eq!(events.take(), [MarkdownEvent::Edit, MarkdownEvent::Reveal]);

    // the source is the same document: typed there, seen in the preview, unsaved
    desk.on(window, |w, cx| w.click("source", cx));
    desk.keys(window, |w, cx| w.input("X", cx));
    desk.settle();
    assert!(desk.core.text.starts_with("X# Title"));
    desk.keys(window, |w, cx| w.press("cmd-shift-v", cx));
    assert!(rendered(&mut desk).contains("X# Title"), "no heading any more");
    assert_eq!(desk.unsaved(), ["/p/readme.md"]);
    // and an agent's edit, with the preview up
    desk.agent(AGENT, vec![Op::new(0, 1, "")]);
    assert!(rendered(&mut desk).starts_with("Title"));
    assert_eq!(*events.borrow(), [MarkdownEvent::ModeChanged(MarkdownMode::Source), MarkdownEvent::ModeChanged(MarkdownMode::Preview)]);
    events.borrow_mut().clear();

    // a real click on the link: where the pointer finds it
    'found: for y in (60..240).step_by(10) {
        for x in (180..300).step_by(20) {
            let at = point(px(x as f32), px(y as f32));
            desk.on(window, |w, cx| w.drag(at, at, cx));
            if !events.borrow().is_empty() {
                break 'found;
            }
        }
    }
    assert_eq!(*events.borrow(), [MarkdownEvent::LinkClicked("docs/other.md#part".into())]);
}

#[test]
fn the_toolbar_wraps_finds_goes_to_a_line_and_saves() {
    let mut desk = Desk::new(Core::new(&format!("{}\nlast\n", "word ".repeat(200))));
    let (window, view) = desk.editor("/p/a.rs");
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    let wraps = |desk: &mut Desk| desk.cx.update(|cx| view.read(cx).soft_wrap(cx));
    // the second line is right under the first, or under all the rows it wraps into
    let rows = |desk: &mut Desk| {
        desk.on(window, |_, cx| {
            let e = editor.read(cx);
            ((e.row_bounds(1).unwrap().top() - e.row_bounds(0).unwrap().top()) / e.line_height().unwrap()).round() as usize
        })
    };
    assert_eq!((wraps(&mut desk), rows(&mut desk)), (false, 1), "code is not wrapped until it is asked for");
    desk.on(window, |w, cx| w.click("editor-wrap", cx));
    assert!(wraps(&mut desk) && rows(&mut desk) > 3);
    desk.keys(window, |w, cx| w.press("alt-z", cx));
    assert_eq!((wraps(&mut desk), rows(&mut desk)), (false, 1));
    assert_eq!(desk.core.edits, 0, "a wrap is no edit, and the key types nothing");

    // More has what the bar has not the room for, and what it does is done here
    desk.on(window, |w, cx| w.click("editor-more", cx));
    desk.on(window, |w, cx| {
        w.press("down", cx);
        w.press("down", cx);
        w.press("enter", cx);
    });
    desk.on(window, |w, cx| {
        w.input("2:3", cx);
        w.press("enter", cx);
    });
    assert_eq!(desk.cx.update(|cx| view.read(cx).cursor(cx)), (2, 3));
    // nothing to save yet
    desk.on(window, |w, cx| w.click("editor-save", cx));
    assert!(desk.sent.borrow().is_empty());
    desk.keys(window, |w, cx| w.input("X", cx));
    desk.settle();
    assert_eq!(desk.unsaved(), ["/p/a.rs"]);
    desk.on(window, |w, cx| w.click("editor-save", cx));
    desk.settle();
    assert!(desk.core.disk.as_deref().unwrap().ends_with("laXst\n") && desk.unsaved().is_empty());

    desk.on(window, |w, cx| w.click("editor-find", cx));
    assert!(desk.cx.update(|cx| view.read(cx).finding().is_some()));
}

/// The bar's undo is the core's; what it cannot show in a narrow pane it hides whole.
#[test]
fn the_toolbar_steps_back_and_forth() {
    let mut desk = Desk::new(Core::new("one\n"));
    let (window, view) = desk.editor("/p/a.rs");
    desk.keys(window, |w, cx| w.input("X", cx));
    desk.settle();
    for (id, want) in [("editor-undo", "one\n"), ("editor-redo", "Xone\n")] {
        desk.on(window, |w, cx| w.click(id, cx));
        desk.settle();
        assert_eq!((desk.shown(&view).as_str(), desk.core.text.as_str()), (want, want), "{id}");
    }
}

struct Narrow(Entity<CodeEditorView>);

impl Render for Narrow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div().w(px(300.)).h_full().child(self.0.clone())
    }
}

#[test]
fn a_files_long_name_gives_way_to_the_tools() {
    // what is right of the name in a narrow bar, whatever the name is
    let tools = |path: &str| {
        let mut desk = Desk::new(Core::new("one\n"));
        let doc = desk.document(path, 1);
        let (window, _) = desk.window(move |window, cx| Narrow(cx.new(|cx| CodeEditorView::new(doc, window, cx))));
        desk.settle();
        let save = desk.on(window, |w, _| w.find("editor-save").bounds());
        assert!(save.right() <= px(300.), "{save:?}");
        let shot = desk.cx.capture_screenshot(window).unwrap();
        let scale = shot.width() as f32 / 800.;
        let at = |v: gpui_kit::Pixels| (f32::from(v) * scale) as u32;
        image::imageops::crop_imm(&shot, at(save.left()), at(save.top()), at(save.size.width), at(save.size.height)).to_image()
    };
    assert!(tools("/p/a.rs") == tools("/p/a-name-that-is-much-too-long-for-this-pane-of-the-window.rs"), "the name is drawn over the tools");
}

#[test]
fn a_read_only_file_says_why() {
    let mut core = Core::new("one\r\n\ttwo\r\n");
    core.readonly = true;
    let mut desk = Desk::new(core);
    let (_, view) = desk.editor("/p/a.rs");
    desk.settle();
    assert_eq!(desk.cx.update(|cx| view.read(cx).readonly_why().cloned()).as_deref(), Some("not editable"));
    assert!(desk.cx.update(|cx| view.read(cx).indent().hard_tabs));
    assert_eq!(desk.core.text, "one\r\n\ttwo\r\n");
}

#[test]
fn a_note_wraps_and_its_source_has_one_toolbar() {
    let mut desk = Desk::new(Core::new("# Title\n"));
    let doc = desk.document("/p/AGENTS.md", 1);
    let (window, view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    let source = desk.cx.update(|cx| view.read(cx).source().clone());
    let has = |desk: &mut Desk, id: &'static str| desk.on(window, |w, _| w.find_all(id).len());
    assert_eq!(desk.cx.update(|cx| (source.read(cx).soft_wrap(cx), source.read(cx).language().clone())), (true, "markdown".into()));
    assert_eq!((has(&mut desk, "preview"), has(&mut desk, "editor-wrap")), (1, 0), "a preview has no lines to wrap");
    desk.on(window, |w, cx| w.click("source", cx));
    assert_eq!((has(&mut desk, "preview"), has(&mut desk, "editor-wrap")), (1, 1));
    desk.on(window, |w, cx| w.click("editor-wrap", cx));
    assert!(!desk.cx.update(|cx| source.read(cx).soft_wrap(cx)));
}

#[test]
fn a_section_link_scrolls_the_preview() {
    let text: &'static str = format!("[down](#far-away)\n\n{0}## Far away\n\n{0}", "filler\n\n".repeat(300)).leak();
    let mut desk = Desk::new(Core::new(text));
    let doc = desk.document("/p/a.md", 1);
    let (window, view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    desk.on(window, |_, _| {});
    let top = |desk: &mut Desk| desk.on(window, |_, cx| view.read(cx).preview().read(cx).list_state().logical_scroll_top().item_ix);
    assert_eq!(top(&mut desk), 0);
    desk.cx.update(|cx| view.update(cx, |v, cx| assert!(!v.scroll_to_heading("nowhere", cx))));
    desk.cx.update(|cx| view.update(cx, |v, cx| v.follow("#far%2Daway", cx)));
    for _ in 0..5 {
        desk.on(window, |_, _| {});
    }
    assert_eq!(top(&mut desk), 301, "the heading, and its section below it");
}

#[test]
fn a_local_image_shows_in_the_preview() {
    let dir = scratch("md");
    std::fs::write(dir.join("a.png"), png(200, 200)).unwrap();
    let mut desk = Desk::new(Core::new("![here](a.png)\n"));
    let doc = desk.document(&dir.join("a.md").to_string_lossy(), 1);
    let (window, _view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    let red = drawn(&mut desk, window, RED);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(red > 1000, "{red}");
}

#[test]
fn a_preview_shows_no_secret_and_opens_no_file_an_svg_names() {
    let dir = scratch("md-hostile");
    std::fs::create_dir_all(dir.join(".ssh")).unwrap();
    std::fs::write(dir.join(".ssh/key.png"), png(200, 200)).unwrap();
    std::fs::write(dir.join("red.png"), png(200, 200)).unwrap();
    std::os::unix::fs::symlink(dir.join(".ssh/key.png"), dir.join("innocent.png")).unwrap();
    let svg = hostile_svg(&dir.join("red.png"));
    std::fs::write(dir.join("a.svg"), &svg).unwrap();
    std::fs::write(dir.join("a.png"), &svg).unwrap(); // GPUI's loader would take it for an SVG
    let mut desk = Desk::new(Core::new("![1](.ssh/key.png) ![2](innocent.png)\n\n![3](a.png)\n\n![4](a.svg)\n"));
    let doc = desk.document(&dir.join("a.md").to_string_lossy(), 1);
    let (window, _view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    assert!(drawn(&mut desk, window, GREEN) > 100, "the SVG's own shapes, once");
    let shot = desk.cx.capture_screenshot(window).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(shot.pixels().filter(|p| p.0 == RED).count(), 0, "a file the document may not show");
}

/// The images asked for in a draw, as the preview's text asks for them.
struct Shown {
    images: Entity<LocalImages>,
    paths: Vec<PathBuf>,
    got: std::rc::Rc<std::cell::RefCell<Vec<Option<bool>>>>,
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.got.borrow_mut().clear();
        let (images, paths, got) = (self.images.clone(), self.paths.clone(), self.got.clone());
        let ask = move |_, window: &mut Window, cx: &mut App| {
            for path in &paths {
                let image = images.update(cx, |i, cx| i.get(path, window, cx));
                got.borrow_mut().push(image.map(|i| i.is_ok()));
            }
        };
        canvas(ask, |_, _, _, _| {}).size_full()
    }
}

#[test]
fn a_document_holds_so_many_images_and_so_many_bytes() {
    let dir = scratch("md-budget");
    let paths: Vec<PathBuf> = (0..4).map(|i| dir.join(format!("{i}.png"))).collect();
    paths.iter().for_each(|p| std::fs::write(p, png(10, 10)).unwrap());
    const ONE: usize = 10 * 10 * 4;
    let mut desk = Desk::new(Core::new(""));
    let images = desk.cx.update(|cx| cx.new(|cx| LocalImages::new(Places::under("/nobody"), ONE * 2 + 1, cx)));
    let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let view = Shown { images: images.clone(), paths: paths[..3].to_vec(), got: got.clone() };
    let (window, view) = desk.window(move |_, _| view);
    let show = |desk: &mut Desk, some: Vec<PathBuf>| {
        desk.cx.update(|cx| view.update(cx, |v, cx| (v.paths, _) = (some, cx.notify())));
        for frame in 0..12_000 {
            desk.on(window, |w, cx| w.simulate_next_frame(cx));
            assert!(desk.cx.update(|cx| images.read(cx).held()) <= ONE * 2 + 1);
            if frame > 2 && got.borrow().iter().all(Option::is_some) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        got.borrow().iter().map(|i| i.expect("loaded")).collect::<Vec<_>>()
    };
    assert_eq!(show(&mut desk, paths[..3].to_vec()), [true, true, false], "two fit");
    // off the screen they make room, and what had none gets it when it is back
    assert_eq!(show(&mut desk, paths[3..].to_vec()), [true]);
    assert_eq!(show(&mut desk, paths[2..].to_vec()), [true, true]);
    assert_eq!(show(&mut desk, paths[..2].to_vec()), [true, true]);
    // distinct images: so many, whatever they are
    let many: Vec<PathBuf> = (0..IMAGES_MAX + 10).map(|i| dir.join(format!("no-{i}.png"))).chain([paths[0].clone(), paths[2].clone()]).collect();
    let shown = show(&mut desk, many);
    assert_eq!((shown[IMAGES_MAX + 10], shown[IMAGES_MAX + 11]), (true, false), "one there already, one too many");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What is on screen stays there until its new version was read.
#[test]
fn an_image_that_changed_on_disk_is_read_again() {
    let dir = scratch("md-changes");
    let path = dir.join("a.png");
    std::fs::write(&path, png(10, 10)).unwrap();
    let mut desk = Desk::new(Core::new(""));
    let images = desk.cx.update(|cx| cx.new(|cx| LocalImages::new(Places::under("/nobody"), 20 * 20 * 4, cx)));
    let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let view = Shown { images: images.clone(), paths: vec![path.clone()], got: got.clone() };
    let (window, _view) = desk.window(move |_, _| view);
    let mut until = |held: usize, shows: bool, blank: bool| {
        for _ in 0..12_000 {
            desk.on(window, |w, cx| w.simulate_next_frame(cx));
            assert!(blank || got.borrow()[0].is_some(), "it went before the next was there");
            if (desk.cx.update(|cx| images.read(cx).held()), got.borrow()[0]) == (held, Some(shows)) {
                return desk.cx.update(|cx| images.update(cx, |images, cx| images.files_changed(cx)));
            }
            std::thread::sleep(Duration::from_millis(5));
            desk.cx.update(|cx| images.update(cx, |images, cx| images.files_changed(cx)));
        }
        panic!("not {held} bytes and {shows}");
    };
    until(400, true, true);
    std::fs::write(&path, png(20, 20)).unwrap();
    until(1600, true, false);
    std::fs::remove_file(&path).unwrap();
    until(0, false, false);
    std::fs::write(&path, png(10, 10)).unwrap();
    until(400, true, false);
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- images ----

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// A new folder of this test's own.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("deckhand-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Code is as large as the theme on screen has it, in an editor and in Markdown's source alike.
#[test]
fn code_follows_the_themes_size_while_it_is_open() {
    let mut desk = Desk::new(Core::new("one\ntwo\nthree\n"));
    let (editor, _) = desk.editor("/p/a.txt");
    let doc = desk.document("/p/readme.md", 1);
    let (markdown, _) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    desk.on(markdown, |w, cx| w.click("source", cx));
    let mut ink = |window, points: f32| {
        desk.on(window, |_, cx| gpui_kit::component::Theme::update(cx, |theme| theme.mono_font_size = px(points)));
        desk.on(window, |_, _| {});
        let shot = desk.cx.capture_screenshot(window).unwrap();
        let ground = *shot.get_pixel(shot.width() - 40, shot.height() - 40);
        // (under the toolbar, whose words are the interface's)
        let code = 40 * shot.width() / 800;
        shot.enumerate_pixels().filter(|(_, y, p)| *y > code && (0..3).any(|c| p[c].abs_diff(ground[c]) > 90)).count()
    };
    for window in [editor, markdown] {
        let (small, large) = (ink(window, 12.), ink(window, 24.));
        assert!(small > 50 && large > small * 2, "{small} {large}");
    }
}

/// How many pixels of `color` the window shows, once it shows any.
fn drawn(desk: &mut Desk, window: gpui_kit::AnyWindowHandle, color: [u8; 4]) -> usize {
    for _ in 0..300 {
        desk.on(window, |_, _| {});
        let shot = desk.cx.capture_screenshot(window).unwrap();
        let n = shot.pixels().filter(|p| p.0 == color).count();
        if n > 0 {
            return n;
        }
        std::thread::sleep(Duration::from_millis(10)); // the file is read on a real thread
    }
    0
}

/// A green corner, and over the rest a picture from `path` in every way an SVG can name one.
fn hostile_svg(path: &Path) -> String {
    let path = path.display();
    let nested = format!("%3Csvg xmlns='http://www.w3.org/2000/svg' width='90' height='90'%3E%3Cimage href='{path}' width='90' height='90'/%3E%3C/svg%3E");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100">
<filter id="f"><feImage href="{path}"/></filter>
<image href="/etc/passwd" width="90" height="90"/>
<image href="{path}" width="90" height="90"/>
<image xlink:href="{path}" width="90" height="90"/>
<image href="file://{path}" width="90" height="90"/>
<image href="data:image/svg+xml,{nested}" width="90" height="90"/>
<rect width="90" height="90" fill="none" filter="url(#f)"/>
<rect x="90" y="90" width="10" height="10" fill="#0f0"/>
</svg>"##
    )
}

fn encoded(color: [u8; 3], format: image::ImageFormat) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(7, 5, image::Rgb(color)).write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// Red, then green, then blue.
fn animated_gif() -> Vec<u8> {
    let mut out = Vec::new();
    let mut gif = image::codecs::gif::GifEncoder::new(&mut out);
    for color in [RED, GREEN, [0, 0, 255, 255]] {
        gif.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(7, 5, image::Rgba(color)))).unwrap();
    }
    drop(gif);
    out
}

/// The same, from still ones: no encoder here writes an animated WebP.
fn animated_webp() -> Vec<u8> {
    let chunk = |name: &[u8], data: &[u8]| [name, &(data.len() as u32).to_le_bytes(), data, &vec![0; data.len() % 2]].concat();
    let mut body = [&b"WEBP"[..], &chunk(b"VP8X", &[2, 0, 0, 0, 6, 0, 0, 4, 0, 0]), &chunk(b"ANIM", &[0; 6])].concat();
    for color in [[255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        let still = encoded(color, image::ImageFormat::WebP);
        assert_eq!(&still[12..16], b"VP8L");
        body.extend(chunk(b"ANMF", &[&[0, 0, 0, 0, 0, 0, 6, 0, 0, 4, 0, 0, 100, 0, 0, 0][..], &still[12..]].concat()));
    }
    chunk(b"RIFF", &body)
}

fn svg_renderer() -> SvgRenderer {
    SvgRenderer::new(std::sync::Arc::new(()))
}

#[test]
fn an_animation_is_its_first_frame() {
    // the files are what they are said to be
    use image::AnimationDecoder as _;
    let gif = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(animated_gif())).unwrap();
    let webp = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(animated_webp())).unwrap();
    assert_eq!((gif.into_frames().count(), webp.into_frames().count()), (3, 3));

    let dir = scratch("frames");
    for (name, bytes) in [("a.gif", animated_gif()), ("a.webp", animated_webp())] {
        std::fs::write(dir.join(name), &bytes).unwrap();
        let picture = Picture::decode(name, bytes.clone(), svg_renderer()).unwrap();
        let embedded = local_images::load(&dir.join(name), &Places::under("/nobody"), &svg_renderer()).unwrap();
        for image in [&picture.image, &embedded] {
            assert_eq!(image.frame_count(), 1, "{name}");
            assert_eq!(image.as_bytes(0).unwrap(), [0, 0, 255, 255].repeat(7 * 5), "{name}: red, as GPUI has it");
        }
        // the frames after the first are not even read
        let cut = bytes[..bytes.len() * 2 / 3].to_vec();
        assert_eq!(Picture::decode(name, cut, svg_renderer()).unwrap().image.frame_count(), 1, "{name}, cut");
    }
    // a small file with a large screen
    let mut wide = animated_gif();
    wide[6..10].copy_from_slice(&[0xff; 4]);
    assert!(Picture::decode("a.gif", wide, svg_renderer()).unwrap_err().contains("too large"));
    let mut wide = animated_webp();
    wide[24..30].copy_from_slice(&[0xff, 0x3f, 0, 0xff, 0x3f, 0]); // 16384 x 16384
    assert!(Picture::decode("a.webp", wide, svg_renderer()).unwrap_err().contains("too large"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_svg_reaches_nothing_outside_itself() {
    let dir = scratch("svg");
    let secret = dir.join("red.png");
    std::fs::write(&secret, encoded([255, 0, 0], image::ImageFormat::Png)).unwrap();
    let svg = hostile_svg(&secret);
    let has = |image: &gpui_kit::RenderImage, bgra: [u8; 4]| image.as_bytes(0).unwrap().as_chunks::<4>().0.contains(&bgra);
    const RED_BGRA: [u8; 4] = [0, 0, 255, 255];
    // the test's own proof: GPUI's renderer does open it
    let theirs = svg_renderer().render_single_frame(svg.as_bytes(), 1.).unwrap();
    assert!(has(&theirs, RED_BGRA));

    let ours = Picture::decode("a.svg", svg.clone().into_bytes(), svg_renderer()).unwrap();
    assert_eq!((ours.width, ours.height), (100, 100));
    assert!(has(&ours.image, GREEN) && !has(&ours.image, RED_BGRA));
    std::fs::write(dir.join("a.svg"), &svg).unwrap();
    std::fs::write(dir.join("a.png"), &svg).unwrap();
    let load = |name: &str| local_images::load(&dir.join(name), &Places::under("/nobody"), &svg_renderer());
    let embedded = load("a.svg").unwrap();
    assert!(has(&embedded, GREEN) && !has(&embedded, RED_BGRA));
    // an SVG by another name is none
    assert_eq!(load("a.png").unwrap_err(), "not an image");
    assert!(Picture::decode("a.png", svg.into_bytes(), svg_renderer()).unwrap_err().contains("not an image"));
    // a file from its own text stays, up to a size; entities and gzip do not
    let inline = |bytes: &[u8]| {
        let percent: String = bytes.iter().map(|b| format!("%{b:02x}")).collect();
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><image href="data:image/png,{percent}" width="9" height="9"/></svg>"#);
        Picture::decode("a.svg", svg.into_bytes(), svg_renderer()).unwrap()
    };
    assert!(has(&inline(&std::fs::read(&secret).unwrap()).image, RED_BGRA));
    let mut bomb = Vec::new();
    image::GrayImage::from_pixel(5000, 5000, image::Luma([255])).write_to(&mut std::io::Cursor::new(&mut bomb), image::ImageFormat::Png).unwrap();
    assert!(!has(&inline(&bomb).image, [255; 4]));
    let entity = r#"<!DOCTYPE svg [<!ENTITY a SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><text>&a;</text></svg>"#;
    for refused in [entity.as_bytes(), &[0x1f, 0x8b, 8, 0]] {
        assert!(Picture::decode("a.svg", refused.to_vec(), svg_renderer()).is_err());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_svgs_text_is_drawn() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="30"><text x="2" y="24" font-family="system-ui" font-size="24" fill="#0f0">HI</text></svg>"##;
    let picture = Picture::decode("a.svg", svg.as_bytes().to_vec(), svg_renderer()).unwrap();
    assert!(picture.image.as_bytes(0).unwrap().as_chunks::<4>().0.iter().filter(|p| **p == GREEN).count() > 50);
}

/// `w` x `h`: the left half red, the right half clear.
fn png(w: u32, h: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 0, 0]) });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn an_image_is_decoded_fitted_and_zoomed() {
    let mut desk = Desk::new(Core::new(""));
    let bytes = png(1600, 400);
    let len = bytes.len() as u64;
    let (window, view) = desk.window(move |_, cx| ImageView::from_bytes("a.png", bytes, cx));
    desk.settle();
    desk.on(window, |_, _| {});
    let (caption, scale) = desk.on(window, |_, cx| (view.read(cx).caption().unwrap(), view.read(cx).scale()));
    assert_eq!(caption, format!("PNG · 1600 × 400 px · {}", size_text(len)));
    assert_eq!(scale, 0.5, "fitted to 800 points");
    let shot = desk.cx.capture_screenshot(window).unwrap();
    let (w, h) = (shot.width(), shot.height());
    assert_eq!(shot.get_pixel(w / 4, h / 2).0, [255, 0, 0, 255]);
    let clear: std::collections::HashSet<_> = (0..60).map(|i| shot.get_pixel(w * 3 / 4 + i, h / 2).0).collect();
    assert!(clear.len() >= 2 && clear.iter().all(|p| p[0] == p[1] || p[0].abs_diff(p[1]) < 12), "the checkerboard shows through: {clear:?}");

    desk.on(window, |w, cx| w.click("zoom-actual", cx));
    assert_eq!(desk.on(window, |_, cx| view.read(cx).place().zoom), Zoom::Scale(1.));
    desk.on(window, |w, cx| w.drag(point(px(400.), px(200.)), point(px(300.), px(260.)), cx));
    // wider than the pane: moved; not as high: stays in the middle
    assert_eq!(desk.on(window, |_, cx| view.read(cx).place().pan), point(px(-100.), px(0.)));
    desk.on(window, |w, cx| w.drag(point(px(700.), px(200.)), point(px(10.), px(200.)), cx));
    assert_eq!(desk.on(window, |_, cx| view.read(cx).place().pan.x), px(-400.), "no gap at the edge");
    desk.on(window, |w, cx| w.click("zoom-in", cx));
    assert_eq!(desk.on(window, |_, cx| view.read(cx).scale()), 1.25);
    desk.on(window, |w, cx| {
        w.click("zoom-out", cx);
        w.click("zoom-out", cx);
    });
    assert!((desk.on(window, |_, cx| view.read(cx).scale()) - 0.8).abs() < 0.001);
    desk.on(window, |w, cx| w.click("zoom-fit", cx));
    assert_eq!(desk.on(window, |_, cx| view.read(cx).place()), ImagePlace::default());
}

#[test]
fn every_format_and_what_is_none() {
    let mut desk = Desk::new(Core::new(""));
    let gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;".to_vec();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="20"><rect width="30" height="20" fill="red"/></svg>"#.to_vec();
    let red = |format| {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(7, 5, image::Rgb([255, 0, 0])).write_to(&mut out, format).unwrap();
        out.into_inner()
    };
    let mut huge = png(2, 2);
    huge[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]); // 65536 x 65536
    let small = png(3, 2);
    let cases = [
        ("a.png", small.clone(), Ok((3, 2))),
        ("really-a-png.jpg", small.clone(), Ok((3, 2))),
        ("a.jpg", red(image::ImageFormat::Jpeg), Ok((7, 5))),
        ("a.webp", red(image::ImageFormat::WebP), Ok((7, 5))),
        ("a.gif", gif, Ok((1, 1))),
        ("a.svg", svg, Ok((30, 20))),
        ("huge.png", huge, Err("too large")),
        ("cut.png", small[..small.len() / 2].to_vec(), Err("Can't display")),
        ("text.png", b"hello".to_vec(), Err("not an image")),
        ("empty.png", vec![], Err("not an image")),
    ];
    for (name, bytes, want) in cases {
        let (window, view) = desk.window(move |_, cx| ImageView::from_bytes(name, bytes, cx));
        desk.settle();
        desk.on(window, |w, cx| {
            let view = view.read(cx);
            match want {
                Ok(side) => assert_eq!(view.picture().map(|p| (p.width, p.height)), Some(side), "{name}: {:?}", view.error()),
                Err(why) => assert!(view.error().is_some_and(|e| e.contains(why)), "{name}: {:?}", view.error()),
            }
            w.remove_window();
        });
    }
    let dir = std::env::temp_dir();
    let (_, view) = desk.window(move |_, cx| ImageView::open(dir, cx));
    desk.settle();
    assert_eq!(desk.cx.update(|cx| view.read(cx).error().map(str::to_owned)).as_deref(), Some("This is not a file."));
}

/// The point under the pointer stays there, and no gap opens at an edge, whatever is done.
#[test]
fn zooming_keeps_the_point_under_the_pointer() {
    let mut rng = Rng(3);
    let mut kept = 0;
    for _ in 0..5000 {
        let side = |rng: &mut Rng| px(1. + rng.below(3000) as f32);
        let (image, pane) = (size(side(&mut rng), side(&mut rng)), size(side(&mut rng), side(&mut rng)));
        let mut place = ImagePlace::default();
        let fit = place.bounds(image, pane);
        assert!(fit.size.width <= pane.width + px(0.1) && fit.size.height <= pane.height + px(0.1) && place.scale(image, pane) <= 1.);
        for _ in 0..6 {
            let at = point(pane.width * (rng.below(100) as f32 / 100.), pane.height * (rng.below(100) as f32 / 100.));
            let was = place.bounds(image, pane);
            if rng.chance(30) {
                place.pan_by(point(px(rng.below(400) as f32 - 200.), px(rng.below(400) as f32 - 200.)), image, pane);
            } else {
                place.zoom_by(0.5 + rng.below(20) as f32 / 10., at, image, pane);
                let now = place.bounds(image, pane);
                let fills = |b: gpui_kit::Bounds<gpui_kit::Pixels>| b.origin.x < px(-1.) && b.right() > pane.width + px(1.);
                if fills(was) && fills(now) {
                    let part = |b: gpui_kit::Bounds<gpui_kit::Pixels>| (at.x - b.origin.x) / b.size.width;
                    assert!((part(was) - part(now)).abs() < 0.002, "{was:?} {now:?} {at:?}");
                    kept += 1;
                }
            }
            let now = place.bounds(image, pane);
            for (origin, shown, pane) in [(now.origin.x, now.size.width, pane.width), (now.origin.y, now.size.height, pane.height)] {
                let slack = px(0.02) + shown * 0.0001;
                if shown <= pane {
                    assert!((origin - (pane - shown) / 2.).abs() <= slack, "one that fits is centred");
                } else {
                    assert!(origin <= slack && origin + shown >= pane - slack, "no gap");
                }
            }
        }
    }
    assert!(kept > 500, "{kept}");
}
