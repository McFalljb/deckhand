use deckhand_protocol::{
    id::ClientId,
    message::{ClientMessage, PaneSize},
};

use super::*;
use crate::terminal::viewers::tests::{Page, SIZE, Stage, TAB, assert_same, settle, tab};

fn columns(stage: &mut Stage, n: u64) -> Vec<u16> {
    stage.reads_input(n, 0);
    let all = stage.sizes(n);
    assert_eq!(stage.screen(n).vt.size(), *all.last().unwrap_or(&SIZE), "the emulator has the program's size");
    all.iter().map(|size| size.columns).collect()
}
/// Two that look at the first tab, and have said how much room they have: 30 columns and 60.
fn two(stage: &mut Stage) -> [Page; 2] {
    let mut pages = [Page::window(stage, TAB), Page::browser(stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(stage, &mut pages.each_mut());
    pages[1].has_room_for(60, 20);
    settle(stage, &mut pages.each_mut());
    assert!(columns(stage, 1).is_empty(), "a browser that only looks decides nothing");
    pages[0].has_room_for(30, 10);
    settle(stage, &mut pages.each_mut());
    pages
}

#[test]
fn whoever_typed_or_got_the_keyboard_last_decides() {
    let mut stage = Stage::new();
    let mut pages = two(&mut stage);
    let mut does = |stage: &mut Stage, who: usize, what: &dyn Fn(&mut Page)| {
        what(&mut pages[who]);
        settle(stage, &mut pages.each_mut());
        columns(stage, 1)
    };
    assert_eq!(does(&mut stage, 0, &|_| {}), [30], "nobody has decided: the window here does");
    assert_eq!(does(&mut stage, 1, &|page| page.gets_keyboard(true)), [30, 60]);
    assert_eq!(does(&mut stage, 0, &|page| page.has_room_for(31, 10)), [30, 60], "a layout that comes late");
    assert_eq!(does(&mut stage, 0, &|page| page.reports(b"\x1b[<65;3;4M\x1b[I\x1b[<0;3;4m\x1b[B")), [30, 60], "it only scrolled and clicked");
    assert_eq!(does(&mut stage, 0, &|page| page.types(b"k")), [30, 60, 31]);
    assert_eq!(does(&mut stage, 1, &|page| page.has_room_for(61, 20)), [30, 60, 31]);
    assert_eq!(does(&mut stage, 1, &|page| page.gets_keyboard(false)), [30, 60, 31], "to lose it decides nothing");
    assert_eq!(
        does(&mut stage, 1, &|page| {
            page.reports(b"\x1b[<0;3;4m");
            page.types(b"k");
        }),
        [30, 60, 31, 61],
        "a key beside a report of the mouse"
    );
    // The same size isn't sent on: it would end what a program draws at once (mode 2026).
    assert_eq!(does(&mut stage, 1, &|page| page.has_room_for(61, 20)), [30, 60, 31, 61]);
    assert_eq!(does(&mut stage, 1, &|page| page.types(b"kk")), [30, 60, 31, 61]);
    // Only another font: the pixels are others, and the program hears of them.
    let pixels = |page: &mut Page| page.says(crate::engine::io::OnChannel::Fits(Grid { cols: 61, rows: 20, width: 1129, height: 370 }));
    assert_eq!(does(&mut stage, 1, &pixels), [30, 60, 31, 61, 61]);
    assert_eq!(*stage.sizes(1).last().unwrap(), Size { columns: 61, rows: 20, width: 1129, height: 370 }, "the exact ones, though no cell is 18.5 wide");
}
#[test]
fn whoever_has_decided_still_does_when_it_comes_back() {
    let mut stage = Stage::new();
    let mut pages = two(&mut stage);
    pages[1].types(b"k");
    settle(&mut stage, &mut pages.each_mut());
    assert_eq!(columns(&mut stage, 1), [30, 60]);
    pages[1].loses_its_link(&mut stage);
    pages[0].has_room_for(32, 10);
    pages[0].settles(&mut stage);
    assert_eq!(columns(&mut stage, 1), [30, 60], "nobody else has typed");
    // Its page is loaded anew, on a phone that was turned.
    pages[1].forgets();
    pages[1].fits = Some(Grid { cols: 90, rows: 9, width: 0, height: 0 });
    pages[1].comes_back(&mut stage);
    pages[1].attaches();
    settle(&mut stage, &mut pages.each_mut());
    assert_eq!(columns(&mut stage, 1), [30, 60, 90]);
}

#[test]
fn a_size_that_the_holder_didnt_hear_of_is_said_again() {
    let mut stage = Stage::new();
    let mut pages = two(&mut stage);
    assert_eq!(columns(&mut stage, 1), [30]);
    stage.desk.cuts(0);
    pages[0].has_room_for(33, 10);
    pages[0].settles(&mut stage);
    assert_eq!(stage.sizes(1).len(), 1);
    stage.desk.attaches();
    assert_eq!(columns(&mut stage, 1), [30, 33]);
    stage.desk.cuts(0);
    stage.desk.attaches();
    assert_eq!(columns(&mut stage, 1), [30, 33], "it has it");
}

/// A program can set 132 columns itself. The next layout puts that right, also if it is the same as the last one. The program
/// has that size already.
#[test]
fn a_layout_corrects_columns_that_the_program_changed_itself() {
    let mut stage = Stage::new();
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    page.gets_keyboard(true);
    page.settles(&mut stage);
    stage.prints(1, b"\x1b[?40h\x1b[?3h");
    page.settles(&mut stage);
    assert_eq!((stage.screen(1).vt.terminal().cols(), stage.screen(1).vt.size()), (132, SIZE));
    page.says(crate::engine::io::OnChannel::Fits(grid(SIZE)));
    page.settles(&mut stage);
    assert_eq!(stage.screen(1).vt.terminal().cols(), SIZE.columns);
    assert_same(&stage.screen(1).vt, &page, "back to the pane's columns");
    assert!(columns(&mut stage, 1).is_empty());
}
/// Of a few pixels that make no cell larger Ghostty hears nothing, and everybody else does.
#[test]
fn viewers_hear_of_fractional_cell_changes_too() {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    let changed = Size { width: 340, ..SIZE };
    pages[0].says(crate::engine::io::OnChannel::Fits(grid(changed)));
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(1, 0);
    assert_eq!(stage.sizes(1), [changed]);
    assert!(pages.iter().all(|page| page.vt.as_ref().unwrap().size() == changed));
}

// ---- before it starts

const PANE: u64 = 5;
fn pane() -> PaneId {
    PaneId::here(PANE)
}
fn room(width: u32) -> PaneRoom {
    PaneRoom { width, height: 900, cell_w: 7.8, cell_h: 17., around_w: 0., around_h: 28. }
}
fn lays_out(stage: &mut Stage, page: &Page, cols: Option<u16>, width: Option<u32>) {
    let panes = cols.map(|cols| PaneSize { pane: pane(), grid: Grid { cols, rows: 10, width: 0, height: 0 } }).into_iter().collect();
    stage.desk.says(&page.who, &ClientMessage::Panes(Panes { panes, room: width.map(room) }));
}

#[test]
fn a_new_terminal_has_the_size_of_its_pane() {
    let mut stage = Stage::new();
    let said = Grid { cols: 44, rows: 11, width: 0, height: 0 };
    let size = |stage: &Stage, by: Option<&Page>, said, pane, beside| {
        let StartsWith { size, shown_by } = size_for(stage.desk.model(), by.map(|page| page.who.link), said, pane, beside);
        (size.columns, shown_by)
    };
    assert_eq!(size(&stage, None, None, Some(pane()), Some(tab(9))), (80, None), "nobody knows anything");
    let mut window = Page::window(&mut stage, TAB);
    window.attaches();
    window.settles(&mut stage);
    window.has_room_for(30, 10);
    window.settles(&mut stage);
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), false);
    assert_eq!(size(&stage, None, None, Some(pane()), None), (30, None), "the last one that any was given");
    assert_eq!(size(&stage, None, None, Some(pane()), Some(tab(2))), (40, None), "the one beside it");
    let [browser, machine] = [Page::browser(&mut stage, TAB), Page::machine(&mut stage, TAB)];
    lays_out(&mut stage, &machine, Some(70), None);
    lays_out(&mut stage, &browser, Some(50), None);
    let link = |page: &Page| Some(page.who.link);
    assert_eq!(size(&stage, Some(&machine), None, Some(pane()), Some(tab(2))), (70, link(&machine)), "whoever asks, if it shows that pane");
    assert_eq!(size(&stage, None, None, Some(pane()), Some(tab(2))), (50, link(&browser)), "else anybody");
    lays_out(&mut stage, &window, Some(60), None);
    assert_eq!(size(&stage, None, None, Some(pane()), Some(tab(2))), (60, link(&window)), "but the window here first");
    assert_eq!(size(&stage, None, None, Some(PaneId::here(6)), Some(tab(2))), (40, None), "nobody shows that one");
    assert_eq!(size(&stage, Some(&browser), Some(said), Some(pane()), Some(tab(2))), (44, link(&browser)), "what the command says goes before all");
    // What it says replaces all that it said, and goes with it.
    assert!(stage.desk.model().terminal.shows_pane(window.who.link, pane()));
    lays_out(&mut stage, &window, None, None);
    assert!(!stage.desk.model().terminal.shows_pane(window.who.link, pane()));
    assert_eq!(size(&stage, None, None, Some(pane()), None), (50, link(&browser)));
    stage.desk.hangs_up(&browser.who);
    assert_eq!(size(&stage, None, None, Some(pane()), None), (70, link(&machine)));
}
#[test]
fn the_room_of_the_panes_is_what_the_one_says_whose_sizes_count() {
    let mut stage = Stage::new();
    let [window, browser, machine] = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB), Page::machine(&mut stage, TAB)];
    let width = |stage: &Stage, by: Option<&Page>| {
        let client = by.map(|page| ClientId(page.who.run));
        room_for(&See { model: stage.desk.model(), who: &Caller::UserHere {}, client }).map(|room| room.width)
    };
    lays_out(&mut stage, &window, Some(60), None);
    assert_eq!(width(&stage, None), None, "nobody has said it");
    lays_out(&mut stage, &machine, Some(70), Some(700));
    lays_out(&mut stage, &browser, Some(50), Some(500));
    assert_eq!((width(&stage, None), width(&stage, Some(&machine)), width(&stage, Some(&window))), (Some(500), Some(700), Some(500)), "one that says none is asked in vain");
    lays_out(&mut stage, &window, Some(60), Some(600));
    assert_eq!((width(&stage, None), width(&stage, Some(&browser))), (Some(600), Some(500)));
    // Replaced whole, and gone with its client.
    lays_out(&mut stage, &window, Some(60), None);
    assert_eq!(width(&stage, None), Some(500));
    stage.desk.hangs_up(&browser.who);
    assert_eq!(width(&stage, None), Some(700));
    stage.desk.hangs_up(&machine.who);
    assert_eq!(width(&stage, None), None);
}
/// Also if nobody ever makes it larger or smaller. One that was only guessed is nobody's pane.
#[test]
fn the_initial_pane_size_is_known_even_before_any_resize() {
    let mut stage = Stage::new();
    let page = Page::browser(&mut stage, 2);
    let said = Grid { cols: 91, rows: 27, width: 819, height: 500 };
    let next = |stage: &Stage| size_for(stage.desk.model(), None, None, None, None).size;
    for (n, by, grid) in [(2, None, None), (3, Some(page.who.link), Some(said))] {
        let starts = size_for(stage.desk.model(), by, grid, None, None);
        stage.launches(n, starts.size);
        stage.begins(n, starts.size, Some(starts));
        assert_eq!(next(&stage), if by.is_some() { of(said) } else { DEFAULT });
    }
}
/// The one who shows its pane decides from the first moment on, and also if it only starts to look later.
#[test]
fn a_terminal_that_was_started_for_a_pane_is_theirs_who_show_it() {
    let mut stage = Stage::new();
    let [mut window, mut browser] = [Page::window(&mut stage, 2), Page::browser(&mut stage, 2)];
    lays_out(&mut stage, &browser, Some(50), None);
    let starts = size_for(stage.desk.model(), Some(browser.who.link), None, Some(pane()), None);
    stage.launches(2, starts.size);
    stage.begins(2, starts.size, Some(starts));
    stage.shows(2, Some(2), false);
    for (page, cols) in [(&mut window, 30), (&mut browser, 51)] {
        page.attaches();
        page.settles(&mut stage);
        page.has_room_for(cols, 10);
        page.settles(&mut stage);
    }
    stage.reads_input(2, 0);
    assert_eq!(stage.sizes(2).iter().map(|size| size.columns).collect::<Vec<_>>(), [51]);
}
