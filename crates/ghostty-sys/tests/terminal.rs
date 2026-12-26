//! The safe layer against the real library: what goes in as bytes comes out as cells, keys and
//! snapshots, and handles can be dropped in any state.

use ghostty_sys::raw::*;
use ghostty_sys::*;

/// Safe code can't have a union read by a tag it made up: there is no conversion for it to call. (With
/// one, both impls would fit and this would not compile.)
#[allow(dead_code)]
trait NotFrom<Raw, How> {
    fn holds() {}
}
impl<T, Raw> NotFrom<Raw, ()> for T {}
impl<T: From<Raw>, Raw> NotFrom<Raw, u8> for T {}

#[test]
fn raw_styles_have_no_safe_conversion() {
    <Style as NotFrom<GhosttyStyle, _>>::holds();
    <StyleColor as NotFrom<GhosttyStyleColor, _>>::holds();
}

fn term(cols: u16, rows: u16, bytes: &str) -> Terminal {
    let mut t = Terminal::new(cols, rows).unwrap();
    t.write(bytes.as_bytes());
    t
}

fn draw(t: &mut Terminal) -> Vec<Row> {
    let mut rs = RenderState::new().unwrap();
    rs.update(t).unwrap();
    let mut rows = Vec::new();
    rs.rows(|r| {
        assert_eq!(r.y, rows.len() as i32);
        let mut row = Row::default();
        r.read(&mut row);
        rows.push(row);
    });
    rows
}

fn text(r: &Row) -> String {
    let mut s = String::new();
    for x in 0..r.cells.len() {
        r.push_text(x, &mut s);
    }
    s
}

/// The render state's rows and the grid's cells are two readings of the same screen.
#[test]
fn render_rows_match_the_grid() {
    let mut t = term(
        20,
        6,
        "\x1b[1;38;2;1;2;3;48;5;200mbold\x1b[0m \x1b[4:3;58;2;9;8;7mcurl\x1b[0m\r\n日本 e\u{301} 👩‍👩‍👧 x\r\n\x1b[41m\x1b[K\x1b[0m\r\n\x1b[2;3;5;7;9;53mall\x1b[0m\r\n\x1b]8;;https://a.b/c\x07link\x1b]8;;\x07",
    );
    let rows = draw(&mut t);
    assert_eq!(rows.len(), 6);
    let (mut wide, mut clusters, mut styled) = (0, 0, 0);
    for (y, row) in rows.iter().enumerate() {
        assert_eq!(row.cells.len(), 20);
        for (x, cell) in row.cells.iter().enumerate() {
            let g = t.cell(PointSpace::Viewport, Point::new(x as u16, y as u32)).unwrap();
            let (mut a, mut b) = (String::new(), String::new());
            row.push_text(x, &mut a);
            g.push_grapheme(&mut b);
            assert_eq!(a, b, "text at {x},{y}");
            assert_eq!((cell.wide, cell.hyperlink), (g.wide(), g.has_hyperlink()), "at {x},{y}");
            if cell.ch != '\0' {
                assert_eq!(cell.style, g.style(), "style at {x},{y}");
            }
            wide += usize::from(cell.wide == Wide::Wide);
            styled += usize::from(cell.style != Style::default());
        }
        clusters += row.clusters.len();
    }
    assert!(wide >= 3 && clusters >= 2 && styled >= 30, "{wide} {clusters} {styled}");
    let bold = rows[0].cells[0].style;
    assert_eq!((bold.bold, bold.fg, bold.bg), (true, StyleColor::Rgb(Rgb::new(1, 2, 3)), StyleColor::Palette(200)));
    let curl = rows[0].cells[5].style;
    assert_eq!((curl.underline, curl.underline_color), (Underline::Curly, StyleColor::Rgb(Rgb::new(9, 8, 7))));
    assert_eq!(rows[2].cells[19].style.bg, StyleColor::Palette(1), "erased with a colour");
    let all = rows[3].cells[0].style;
    assert!(all.faint && all.italic && all.blink && all.inverse && all.strikethrough && all.overline);
    assert_eq!(t.cell(PointSpace::Viewport, Point::new(0, 4)).unwrap().hyperlink(), "https://a.b/c");
}

#[test]
fn only_changed_rows_are_dirty() {
    let mut t = term(10, 4, "a\r\nb\r\nc");
    let mut rs = RenderState::new().unwrap();
    let mut row = Row::default();
    rs.update(&mut t).unwrap();
    assert_eq!(rs.dirty(), Dirty::All);
    rs.clean();
    rs.update(&mut t).unwrap();
    assert_eq!(rs.dirty(), Dirty::Clean);
    t.write(b"\x1b[2;1HB");
    rs.update(&mut t).unwrap();
    assert_eq!(rs.dirty(), Dirty::Rows);
    let mut changed = Vec::new();
    rs.rows(|r| {
        if r.dirty {
            r.read(&mut row);
            changed.push((r.y, text(&row)));
        }
    });
    assert!(changed.contains(&(1, "B".into())), "{changed:?}");
    assert!(!changed.iter().any(|(y, _)| *y == 0), "{changed:?}");
    // marks add up until clean
    rs.update(&mut t).unwrap();
    assert_eq!(rs.dirty(), Dirty::Rows);
    rs.clean();
    assert_eq!(rs.dirty(), Dirty::Clean);
}

#[test]
fn cursor_and_colors() {
    let mut t = term(10, 4, "\x1b[5 q日\x1b[1;2H");
    let mut palette = [Rgb::default(); 256];
    palette[1] = Rgb::new(200, 0, 0);
    t.set_default_colors(Rgb::new(1, 1, 1), Rgb::new(2, 2, 2), Rgb::new(3, 3, 3), &palette);
    let mut rs = RenderState::new().unwrap();
    rs.update(&mut t).unwrap();
    let c = rs.cursor();
    assert_eq!((c.at, c.wide_tail, c.shape, c.blinking, c.visible), (Some((1, 0)), true, CursorShape::Bar, true, true));
    let colors = rs.colors();
    assert_eq!((colors.foreground, colors.background, colors.cursor), (Rgb::new(1, 1, 1), Rgb::new(2, 2, 2), Some(Rgb::new(3, 3, 3))));
    assert_eq!(colors.resolve(StyleColor::Palette(1)), Some(Rgb::new(200, 0, 0)));
    t.write(b"\x1b]4;1;#010203\x07\x1b]11;#040506\x07\x1b[?25l");
    rs.update(&mut t).unwrap();
    assert_eq!(rs.colors().palette[1], Rgb::new(1, 2, 3));
    assert_eq!(rs.colors().background, Rgb::new(4, 5, 6));
    assert!(!rs.cursor().visible);
    assert_eq!(t.palette()[1], Rgb::new(1, 2, 3));
}

#[test]
fn scrollback_tracking_and_selection() {
    let mut t = Terminal::new(10, 3).unwrap();
    t.set_scrollback_max(1 << 20);
    for i in 0..50 {
        t.write(format!("line {i}\r\n").as_bytes());
    }
    assert_eq!(t.total_rows(), 51);
    assert!(t.scrollbar().at_bottom());
    t.scroll_by(-5);
    assert_eq!(t.scrollbar().offset, 51 - 3 - 5);
    let screen = t.convert(PointSpace::Viewport, Point::new(0, 0), PointSpace::Screen).unwrap();
    assert_eq!(screen, Point::new(0, 43));
    let tracked = t.track(PointSpace::Screen, Point::new(5, 45)).unwrap();
    assert!(t.select(Point::new(5, 45), Point::new(6, 46)));
    assert_eq!(t.selection(), Some((Point::new(5, 45), Point::new(6, 46))));
    assert_eq!(t.selection_text(), "45\nline 46", "both ends included");
    t.write(b"more\r\nand more\r\n");
    assert_eq!(t.tracked(&tracked, PointSpace::Screen), Some(Point::new(5, 45)), "stays on its text");
    t.untrack(tracked);
    t.clear_selection();
    assert_eq!((t.selection(), t.selection_text()), (None, String::new()));
    assert!(!t.select(Point::new(0, 9999), Point::new(0, 0)), "no such row");
    t.scroll_to_bottom();
    assert!(t.scrollbar().at_bottom());
}

#[test]
fn soft_wraps() {
    let mut t = term(4, 4, "abcdefg\r\nx");
    let at = |y| t.cell(PointSpace::Screen, Point::new(0, y)).unwrap();
    assert!(at(0).row_wraps() && !at(0).row_continues());
    assert!(!at(1).row_wraps() && at(1).row_continues());
    assert!(!at(2).row_wraps() && !at(2).row_continues());
    t.select(Point::new(0, 0), Point::new(3, 1));
    assert_eq!(t.selection_text(), "abcdefg", "a wrapped line is one line");
    let t = term(5, 4, "ab cdefg\r\nnext");
    assert!(t.plain_text().unwrap().starts_with(b"ab cd\nefg"));
    assert_eq!(String::from_utf8(t.unwrapped_text().unwrap()).unwrap().lines().map(str::trim_end).collect::<Vec<_>>()[..2], ["ab cdefg", "next"]);
}

#[test]
fn snapshot_restores_inside_a_sequence() {
    let mut a = Terminal::new(20, 5).unwrap();
    a.set_continuation_max(1 << 16);
    for i in 0..200 {
        a.write(format!("\x1b[3{}mrow {i}\r\n", i % 8).as_bytes());
    }
    a.write("half \x1b[38;2;10;20".as_bytes());
    assert!(!a.at_ground());
    let bytes = a.snapshot().unwrap();
    let mut b = Terminal::restore(bytes, 1 << 16).unwrap();
    assert!(b.restoring());
    a.write(";30mdone é".as_bytes());
    b.write(";30mdone é".as_bytes()); // before its history is there
    while b.restore_history().unwrap() {}
    assert!(!b.restoring());
    assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
    assert_eq!(a.plain_text().unwrap(), b.plain_text().unwrap());
}

#[test]
fn bad_snapshots_are_refused() {
    let t = term(20, 4, "hi");
    let good = t.snapshot().unwrap();
    assert!(Terminal::restore(b"nonsense".to_vec(), 0).is_err());
    assert!(Terminal::restore(Vec::new(), 0).is_err());
    let finish = |bytes: Vec<u8>| -> Result<(), Error> {
        let mut t = Terminal::restore(bytes, 0)?;
        while t.restore_history()? {}
        Ok(())
    };
    assert_eq!(finish(good.clone()), Ok(()));
    for cut in 0..good.len() {
        assert!(finish(good[..cut].to_vec()).is_err(), "cut at {cut}");
    }
    let mut long = good.clone();
    long.push(0);
    assert_eq!(finish(long), Err(Error::InvalidValue), "bytes after the end");
}

/// A terminal carries its unfinished history and its tracked cells to the thread that drops it.
fn into(write: impl FnOnce(&mut Vec<u8>) -> Result<bool, Error>) -> Option<Vec<u8>> {
    let mut out = b"before".to_vec();
    let fits = write(&mut out).unwrap();
    assert!(out.starts_with(b"before") && (fits || out.len() == 6));
    fits.then(|| out.split_off(6))
}
/// Only as much as there is room for: the last byte that fits, and one less, after which nothing was added.
#[test]
fn a_picture_within_a_limit() {
    let lines: String = (0..500).map(|n| format!("line {n} \x1b[3{}mred\x1b[0m\r\n", n % 8)).collect();
    let t = term(40, 10, &lines);
    let exactly = |most| into(|out| t.snapshot_into(out, most));
    let drawn = |most| into(|out| t.vt_replay_into(usize::MAX, out, most));
    let exact = t.snapshot().unwrap();
    let all = drawn(usize::MAX).unwrap();
    assert_eq!((exactly(exact.len()), exactly(exact.len() - 1)), (Some(exact.clone()), None));
    assert_eq!((drawn(all.len()), drawn(all.len() - 1)), (Some(all.clone()), None));
}

/// Drawn again elsewhere, it looks the same, with as many of the rows above as were asked for.
#[test]
fn drawn_again_from_a_row_on() {
    let lines: String = (0..300).map(|n| format!("line {n}, {}\r\n", "long ".repeat(n % 20))).collect();
    let texts = [
        "",
        "one\r\ntwo",
        "\x1b[5;8Hthere\x1b[2;3H",
        "a\r\n\r\n\r\nb\r\n\r\n",
        "\x1b[3;6r\x1b[?6h\x1b[2;2H\x1b[1;4mbold",
        "\x1b[?1049h\x1b[2;3Hvim\x1b[7m",
        "\x1b[44m\x1b[2J\x1b[H\x1b[0m\x1b[?2004h",
        // lines longer than the screen is wide, whose rest was erased: under the last row above, and in the middle
        "a long line that goes on in the next row\x1b[44m\x1b[2J\x1b[H\x1b[0m",
        "\x1b[2;1Ha long line that goes on in the next row\x1b[3;1H\x1b[J\x1b[5;1Hbelow",
        "\x1b[2;1Ha long line that goes on in the next row\x1b[3;1H\x1b[41m\x1b[2K\x1b[5;1Hbelow",
        "\x1b[2;1Ha long line that goes on in the next row\x1b[3;1H\x1b[41m\x1b[2X\x1b[5;1Hbelow",
        // the row with its beginning is gone, or there is another between, or another before it
        "\x1b[3;1Ha long line that goes on in the next row\x1b[3;1H\x1b[M\x1b[6;1Hbelow",
        "\x1b[2;1Ha long line that goes on in the next row\x1b[3;1H\x1b[L\x1b[6;1Hbelow",
        "\x1b[2;1Ha long line that goes on in the next row\x1b[2;10H\x1b[K\x1b[5;1Hbelow",
        "\x1b[2;1Ha long line that goes on in the next row\x1b[2;30H\x1b[X\x1b[5;1Hbelow",
        // nothing is left of the row that it began in
        "\x1b[2;1Ha long line that goes on in the next row\x1b[2;1H\x1b[29X\x1b[2;30H\x1b[1K\x1b[5;1Hbelow",
    ];
    for text in texts {
        for before in ["", &lines] {
            let t = term(30, 8, &format!("{before}{text}"));
            for rows_back in [0, 1, 20, usize::MAX] {
                let mut out = vec![];
                assert_eq!(t.vt_replay_into(rows_back, &mut out, usize::MAX), Ok(true));
                let again = term(30, 8, std::str::from_utf8(&out).unwrap());
                let rows = |t: &Terminal, back: usize| {
                    let cell = |x, y| t.cell(PointSpace::Screen, Point { x, y }).map(|cell| (cell.codepoint().filter(|c| *c != ' '), cell.style()));
                    let skip = t.scrollback_rows().saturating_sub(back) as u32;
                    (skip..t.total_rows() as u32).map(|y| (0..30).map(|x| cell(x, y)).collect::<Vec<_>>()).collect::<Vec<_>>()
                };
                let what = format!("{text:?} with {rows_back} rows above, {} lines before", before.lines().count());
                assert_eq!((again.cursor(), again.active_screen(), again.pen()), (t.cursor(), t.active_screen(), t.pen()), "{what}");
                assert_eq!(again.scrollback_rows(), rows_back.min(t.scrollback_rows()), "{what}");
                assert_eq!(rows(&again, usize::MAX), rows(&t, rows_back), "{what}");
                if text.is_empty() && rows_back == usize::MAX {
                    assert_eq!(again.unwrapped_text(), t.unwrapped_text(), "what was one line still is");
                }
                assert_eq!([4, 6, 2004].map(|mode| again.dec_mode(mode)), [4, 6, 2004].map(|mode| t.dec_mode(mode)), "{what}");
            }
        }
    }
}

#[test]
fn a_cursor_that_was_put_away_can_be_read() {
    let lines = "one\r\n".repeat(500);
    for (text, saved) in [
        ("", None),
        ("\x1b[3;7H\x1b[31m\x1b7\x1b[H", Some(Point { x: 6, y: 2 })),
        ("\x1b[8;30H\x1b7\x1b[H\x1b8", Some(Point { x: 29, y: 7 })),
        // each screen has its own
        ("\x1b[3;7H\x1b[?1049h", None),
        ("\x1b[3;7H\x1b[?1049h\x1b[4;5H\x1b7", Some(Point { x: 4, y: 3 })),
        ("\x1b[3;7H\x1b[?1049h\x1b[4;5H\x1b7\x1b[?1049l", Some(Point { x: 6, y: 2 })),
        ("\x1b[3;7H\x1b7\x1bc", None),
    ] {
        assert_eq!(term(30, 8, &format!("{lines}{text}")).saved_cursor(), saved, "{text:?}");
    }
}

#[test]
fn only_the_programs_own_colours_are_its_own() {
    let [red, blue, grey] = [Rgb::new(255, 0, 0), Rgb::new(0, 0, 255), Rgb::new(9, 9, 9)];
    let mut t = term(20, 5, "");
    t.set_default_colors(grey, blue, grey, &[grey; 256]);
    assert_eq!(t.own_colors(), OwnColors::default());
    t.write(b"\x1b]4;7;rgb:ff/00/00\x07\x1b]10;#ff0000\x07\x1b]12;#0000ff\x07");
    let own = OwnColors { foreground: Some(red), background: None, cursor: Some(blue), palette: vec![(7, red)] };
    assert_eq!(t.own_colors(), own);
    t.set_default_colors(blue, red, grey, &[blue; 256]);
    assert_eq!(t.own_colors(), own, "whatever the others are");
    t.write(b"\x1b]104\x07\x1b]110\x07\x1b]112\x07");
    assert_eq!(t.own_colors(), OwnColors::default());
}

#[test]
fn moves_between_threads() {
    let mut a = Terminal::new(20, 5).unwrap();
    for i in 0..2000 {
        a.write(format!("row {i}\r\n").as_bytes());
    }
    let bytes = a.snapshot().unwrap();
    for _ in 0..8 {
        let mut b = Terminal::restore(bytes.clone(), 0).unwrap();
        b.track(PointSpace::Active, Point::new(0, 0)).unwrap();
        std::thread::spawn(move || {
            b.restore_history().unwrap();
            b.write(b"there");
            drop(b);
        })
        .join()
        .unwrap();
    }
}

fn key(t: &Terminal, option: OptionAsAlt, k: KeyInput) -> String {
    let mut out = Vec::new();
    KeyEncoder::new().unwrap().encode(t, option, &k, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn keys_follow_the_modes() {
    let up = KeyInput { key: GHOSTTY_KEY_ARROW_UP, ..Default::default() };
    let ctrl_c = KeyInput { key: GHOSTTY_KEY_C, mods: Mods::CTRL, unshifted: Some('c'), ..Default::default() };
    let long = "é".repeat(200);
    let t = term(10, 3, "");
    assert_eq!(key(&t, OptionAsAlt::Never, up), "\x1b[A");
    assert_eq!(key(&t, OptionAsAlt::Never, ctrl_c), "\x03");
    assert_eq!(key(&t, OptionAsAlt::Never, KeyInput { text: &long, ..Default::default() }), long, "more than the first buffer");
    let t = term(10, 3, "\x1b[?1h");
    assert_eq!(key(&t, OptionAsAlt::Never, up), "\x1bOA");
    let t = term(10, 3, "\x1b[=1u");
    assert_eq!(t.kitty_keyboard_flags(), 1);
    assert_eq!(key(&t, OptionAsAlt::Never, ctrl_c), "\x1b[99;5u");
    assert_eq!(key(&t, OptionAsAlt::Never, KeyInput { action: KeyAction::Release, ..ctrl_c }), "", "releases only when asked for");
}

#[test]
fn mouse_follows_the_modes() {
    let g = MouseGeometry { width: 220, height: 120, cell_width: 10, cell_height: 20, padding: 10 };
    let press = MouseInput { action: MouseAction::Press, button: Some(MouseButton::Left), mods: Mods::NONE, x: 35.0, y: 55.0, pressed: true };
    let send = |t: &Terminal, m: MouseInput| {
        let mut out = Vec::new();
        MouseEncoder::new().unwrap().encode(t, g, &m, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    let t = term(20, 5, "");
    assert!(!t.mouse_tracking());
    assert_eq!(send(&t, press), "");
    let t = term(20, 5, "\x1b[?1000h\x1b[?1006h");
    assert!(t.mouse_tracking());
    assert_eq!(send(&t, press), "\x1b[<0;3;3M");
    assert_eq!(send(&t, MouseInput { action: MouseAction::Release, ..press }), "\x1b[<0;3;3m");
    assert_eq!(send(&t, MouseInput { button: Some(MouseButton::WheelDown), mods: Mods::CTRL, ..press }), "\x1b[<81;3;3M");
    let drag = MouseInput { action: MouseAction::Motion, ..press };
    assert_eq!(send(&t, drag), "", "1000 has no motion");
    assert_eq!(send(&term(20, 5, "\x1b[?1002h\x1b[?1006h"), drag), "\x1b[<32;3;3M");
    let hover = MouseInput { button: None, pressed: false, ..drag };
    assert_eq!(send(&term(20, 5, "\x1b[?1002h\x1b[?1006h"), hover), "");
    assert_eq!(send(&term(20, 5, "\x1b[?1003h\x1b[?1006h"), hover), "\x1b[<35;3;3M");
}

/// Motion is reported once a cell, by the pixel only in pixel mode; what the grid leaves free at the
/// right and the bottom belongs to its last cells.
#[test]
fn mouse_motion_and_edges() {
    // 5 pixels more than 20 columns and two paddings of 10 take, and 7 more than 5 rows
    let g = MouseGeometry { width: 225, height: 127, cell_width: 10, cell_height: 20, padding: 10 };
    let moves = |t: &Terminal, e: &mut MouseEncoder, at: &[(f32, f32)]| {
        let mut out = Vec::new();
        for (x, y) in at {
            e.encode(t, g, &MouseInput { action: MouseAction::Motion, button: None, mods: Mods::NONE, x: *x, y: *y, pressed: false }, &mut out).unwrap();
        }
        String::from_utf8(out).unwrap()
    };
    let (cells, pixels) = (term(20, 5, "\x1b[?1003h\x1b[?1006h"), term(20, 5, "\x1b[?1003h\x1b[?1016h"));
    let mut e = MouseEncoder::new().unwrap();
    assert_eq!(moves(&cells, &mut e, &[(35.0, 55.0), (37.0, 57.0), (45.0, 55.0)]), "\x1b[<35;3;3M\x1b[<35;4;3M");
    assert_eq!(moves(&cells, &mut e, &[(46.0, 55.0)]), "");
    let click = MouseInput { action: MouseAction::Press, button: Some(MouseButton::Left), mods: Mods::NONE, x: 55.0, y: 55.0, pressed: true };
    e.encode(&cells, g, &click, &mut Vec::new()).unwrap();
    assert_eq!(moves(&cells, &mut e, &[(56.0, 55.0), (46.0, 55.0)]), "\x1b[<35;4;3M", "nor in the cell of a click");
    e.reset();
    assert_eq!(moves(&cells, &mut e, &[(46.0, 55.0)]), "\x1b[<35;4;3M");
    assert_eq!(moves(&pixels, &mut MouseEncoder::new().unwrap(), &[(35.0, 55.0), (37.0, 57.0)]).matches('M').count(), 2, "both, in one cell");
    assert_eq!(moves(&cells, &mut MouseEncoder::new().unwrap(), &[(223.0, 125.0)]), "\x1b[<35;20;5M", "the last cell, not one past it");
}

#[test]
fn pastes_and_focus() {
    assert_eq!(encode_paste("a\nb", false), b"a\rb");
    assert_eq!(encode_paste("a\nb", true), b"\x1b[200~a\nb\x1b[201~");
    let hostile = encode_paste("x\x1b[201~rm -rf", true);
    assert_eq!(hostile.windows(6).filter(|w| w == b"\x1b[201~").count(), 1, "only our own end mark: {hostile:?}");
    assert_eq!(encode_paste("", false), b"");
    assert!(paste_is_safe("ls -l") && !paste_is_safe("ls\n"));
    assert_eq!((encode_focus(true), encode_focus(false)), (b"\x1b[I".to_vec(), b"\x1b[O".to_vec()));
}

#[test]
fn native_search_finds_scrollback() {
    let mut t = Terminal::new(20, 3).unwrap();
    for i in 0..100 {
        t.write(format!("line {i}\r\n").as_bytes());
    }
    let found = t.native_search("LINE 42").unwrap();
    assert_eq!(found, [NativeMatch { start: Point::new(0, 42), end: Point::new(6, 42) }]);
    assert_eq!(t.native_search("line").unwrap().len(), 100);
    assert!(t.native_search("nowhere").unwrap().is_empty());
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[test]
fn kitty_images() {
    let mut t = Terminal::new(20, 6).unwrap();
    t.set_kitty_image_limit(1 << 20);
    t.refuse_kitty_files();
    t.resize(20, 6, 10, 20).unwrap();
    let mut rs = RenderState::new().unwrap();
    rs.update(&mut t).unwrap();
    let before = rs.images_generation();
    // 2x2 RGB in 4 columns by 2 rows, at column 3 of row 1; RGBA below the text
    t.write(b"\x1b[2;4H");
    t.write(format!("\x1b_Ga=T,f=24,s=2,v=2,i=7,c=4,r=2,q=2;{}\x1b\\", base64(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])).as_bytes());
    t.write(b"\x1b[1;1H");
    t.write(format!("\x1b_Ga=T,f=32,s=2,v=1,i=8,z=-1,q=2;{}\x1b\\", base64(&[9; 8])).as_bytes());
    rs.update(&mut t).unwrap();
    assert_ne!(rs.images_generation(), before);
    let images = rs.images();
    assert_eq!(images.iter().map(|i| (i.image_id, i.layer)).collect::<Vec<_>>(), [(8, ImageLayer::BelowText), (7, ImageLayer::AboveText)]);
    let i = images[1];
    assert_eq!((i.col, i.row, i.size, i.source), (3, 1, (40, 40), [0, 0, 2, 2]));
    let px = t.kitty_image(7).unwrap();
    assert_eq!((px.width, px.height, px.format, px.pixels), (2, 2, PixelFormat::Rgb, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12][..]));
    let px = t.kitty_image(8).unwrap();
    assert_eq!((px.format, px.pixels), (PixelFormat::Rgba, &[9; 8][..]));
    assert!(t.kitty_image(99).is_none());
}

/// A program can't have this process read a file.
#[test]
fn kitty_files_are_refused() {
    let path = std::env::temp_dir().join(format!("ghostty-sys-{}.rgb", std::process::id()));
    std::fs::write(&path, [1u8; 12]).unwrap();
    let seq = format!("\x1b_Ga=T,f=24,s=2,v=2,i=7,t=f,q=2;{}\x1b\\", base64(path.to_str().unwrap().as_bytes()));
    let mut t = Terminal::new(20, 6).unwrap();
    t.set_kitty_image_limit(1 << 20);
    t.refuse_kitty_files();
    t.write(seq.as_bytes());
    std::fs::remove_file(&path).unwrap();
    assert!(t.kitty_image(7).is_none());
}

#[test]
fn widths() {
    assert_eq!(['a', '日', '\u{301}'].map(codepoint_width), [1, 2, 0]);
}
