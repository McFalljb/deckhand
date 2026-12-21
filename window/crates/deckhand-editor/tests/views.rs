//! The views in a window without a screen, driven by keys and clicks, against a reference core.
#![cfg(target_os = "macos")]

mod common;

use std::time::Duration;

use common::desk::Desk;
use common::{Core, Rng};
use deckhand_editor::code_editor::CodeEditorView;
use deckhand_editor::diff_view::{DiffView, HunkAction};
use deckhand_editor::git_marks::{GitMark, GitMarkKind};
use deckhand_editor::image_view::{ImagePlace, ImageView, Zoom, size_text};
use deckhand_editor::markdown_view::{MarkdownEvent, MarkdownMode, MarkdownView};
use deckhand_editor::ops::Op;
use deckhand_editor::palette::EditorPalette;
use gpui_kit::component::diff::{DiffFile, DiffFileStatus, DiffMode, DiffSide};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, EntityInputHandler as _, Focusable as _, Rgba, point, px, size};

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
    for seed in 0..40u64 {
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
    }
}

#[test]
fn unsaved_text_outlives_the_view_and_the_window() {
    let mut desk = Desk::new(Core::new("saved\n"));
    let (window, view) = desk.editor("/p/a.md");
    desk.on(window, |w, cx| w.input("né😀w ", cx)); // not sent yet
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
    desk.on(window, |w, cx| w.press("cmd-s", cx));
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
    desk.on(window, |w, cx| w.press("right", cx));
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
    desk.on(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    assert_eq!(desk.core.text, "foo bar\nfoo\nbar foo\n");
    // each caret's edit is its own: what an agent writes between them stays between them
    desk.on(window, |w, cx| w.press("cmd-shift-z", cx));
    desk.settle();
    desk.on(window, |w, cx| {
        w.press("cmd-a", cx);
        w.press("left", cx);
        w.press("cmd-alt-down", cx);
        w.press("cmd-alt-down", cx);
    });
    desk.settle();
    desk.on(window, |w, cx| w.input("-", cx));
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
    let editor = desk.cx.update(|cx| view.read(cx).editor().clone());
    assert_eq!(desk.cx.update(|cx| editor.read(cx).search_session().matcher.len()), 2);
    let at = |desk: &mut Desk| desk.cx.update(|cx| editor.read(cx).search_session().matcher.current_match_index());
    let before = at(&mut desk);
    desk.on(window, |w, cx| w.press("cmd-g", cx));
    assert_ne!(at(&mut desk), before);
    // an undo in the find field is the field's own
    desk.on(window, |w, cx| w.press("cmd-z", cx));
    desk.settle();
    assert_eq!(desk.core.text, "-q bar (agent)\n-q\n-bar q\n");
    desk.on(window, |w, cx| w.press("escape", cx));
    // go to line
    desk.on(window, |w, cx| w.press("cmd-l", cx));
    desk.on(window, |w, cx| {
        w.input("3:5", cx);
        w.press("enter", cx);
    });
    assert_eq!(desk.cx.update(|cx| view.read(cx).cursor(cx)), (3, 5));
    desk.on(window, |w, cx| w.input("_", cx));
    desk.settle();
    assert_eq!(desk.core.text, "-q bar (agent)\n-q\n-bar_ q\n");
}

#[test]
fn git_marks_follow_the_text_and_are_drawn() {
    let palette = EditorPalette::default();
    let mut desk = Desk::new(Core::new("one\n2\nthree\nfour\nfive\n"));
    desk.cx.update(|cx| palette.install(cx));
    let (window, view) = desk.editor("/p/a.txt");
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_head(Some("one\r\ntwo\r\nthree\r\nfive\r\nsix\r\n".into()), cx)));
    desk.wait(Duration::from_millis(300));
    let mark = |kind, lines| GitMark { kind, lines };
    let marks = desk.cx.update(|cx| view.read(cx).marks().to_vec());
    assert_eq!(marks, [mark(GitMarkKind::Modified, 1..2), mark(GitMarkKind::Added, 3..4), mark(GitMarkKind::Removed, 5..5)]);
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

#[test]
fn a_conflict_asks_and_keep_mine_saves_over_it() {
    let mut desk = Desk::new(Core::new("mine\n"));
    let (window, view) = desk.editor("/p/a.txt");
    desk.on(window, |w, cx| w.input("x", cx));
    desk.settle();
    desk.core.write_disk("theirs\n");
    desk.on(window, |w, cx| w.press("cmd-s", cx));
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

    // the source is the same document: typed there, seen in the preview, unsaved
    desk.on(window, |w, cx| w.click("source", cx));
    desk.on(window, |w, cx| w.input("X", cx));
    desk.settle();
    assert!(desk.core.text.starts_with("X# Title"));
    desk.on(window, |w, cx| w.press("cmd-shift-v", cx));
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
fn a_section_link_scrolls_the_preview() {
    let text: &'static str = format!("[down](#far-away)\n\n{}## Far away\n\nend\n", "filler\n\n".repeat(300)).leak();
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
    assert!(top(&mut desk) > 200, "{}", top(&mut desk));
}

#[test]
fn a_local_image_shows_in_the_preview() {
    let dir = std::env::temp_dir().join(format!("deckhand-md-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.png"), png(200, 200)).unwrap();
    let mut desk = Desk::new(Core::new("![here](a.png)\n"));
    let doc = desk.document(&dir.join("a.md").to_string_lossy(), 1);
    let (window, _view) = desk.window(move |window, cx| MarkdownView::new(doc, window, cx));
    desk.settle();
    let mut red = 0;
    for _ in 0..200 {
        desk.on(window, |_, _| {});
        let shot = desk.cx.capture_screenshot(window).unwrap();
        red = shot.pixels().filter(|p| p.0 == [255, 0, 0, 255]).count();
        if red > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10)); // the file is read on a real thread
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(red > 1000, "{red}");
}

// ---- images ----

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
