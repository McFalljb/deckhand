//! Box lines (light, heavy, rounded corners) and block elements, drawn at the cell's size so they join
//! across cells whatever the font's line height (src/text_sprites.odin). Dashes, double lines and
//! diagonals come from the font.

use gpui_kit::{Bounds, Corners, Edges, Hsla, PaintQuad, Pixels, Window, fill, point, px, size};

use crate::grid::Metrics;

/// Arms per character: up, right, down, left. 0 none, 1 light, 2 heavy; dots: not drawn here.
const ARMS_2500: &[u8] = b"0101020210102020................................0110021001200220\
0011001200210022110012002100220010011002200120021110121021101120\
2120221012202220101110122011102120212012102220220111011202110212\
0121012202210222110111021201120221012102220122021111111212111212\
211111212121211222111122122122121222212222212222";
const ARMS_2574: &[u8] = b"000110000100001000022000020000200201102001022010";

fn arms(c: char) -> Option<[u8; 4]> {
    let c = c as usize;
    let table = match c {
        0x2500..=0x254b => &ARMS_2500[(c - 0x2500) * 4..],
        0x2574..=0x257f => &ARMS_2574[(c - 0x2574) * 4..],
        _ => return None,
    };
    let a = table.first_chunk::<4>()?;
    (a[0] != b'.').then(|| a.map(|d| d - b'0'))
}

/// Whether `c` is drawn here.
pub fn drawn(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}') && (matches!(c, '\u{256d}'..='\u{2570}' | '\u{2580}'..='\u{259f}') || arms(c).is_some())
}

/// Whether a row of `c` is one `c` as wide as all of them.
pub fn tiles(c: char) -> bool {
    matches!(c, '─' | '━' | '\u{2580}'..='\u{2588}' | '\u{2591}'..='\u{2594}')
}

/// Draws `c` over `cells`.
pub fn paint(c: char, cells: Bounds<Pixels>, color: Hsla, m: &Metrics, window: &mut Window) {
    let mut out = |q: PaintQuad| window.paint_quad(q);
    draw(c, cells, color, m.scale, m.light(), &mut out);
}

fn draw(c: char, cells: Bounds<Pixels>, color: Hsla, scale: f32, light: i32, out: &mut dyn FnMut(PaintQuad)) {
    let device = |v: Pixels| (f32::from(v) * scale).round() as i32;
    let (w, h) = (device(cells.size.width), device(cells.size.height));
    // a rectangle in device pixels from the cells' top left
    let area = |x0: i32, y0: i32, x1: i32, y1: i32| {
        let at = |v: i32| px(v as f32 / scale);
        Bounds { origin: cells.origin + point(at(x0), at(y0)), size: size(at((x1 - x0).max(0)), at((y1 - y0).max(0))) }
    };
    let mut rect = |x0, y0, x1, y1| out(fill(area(x0, y0, x1, y1), color));
    let start = |room: i32, t: i32| (room - t) / 2;
    let part = |of: i32, eighths: i32| (of as f32 * eighths as f32 / 8.0).round() as i32;

    if let Some(a) = arms(c) {
        let [up, right, down, left] = a.map(|n| i32::from(n) * light);
        // an arm reaches over the strokes it crosses
        let (vertical, horizontal) = (up.max(down), right.max(left));
        if up > 0 {
            let t = horizontal.max(up);
            rect(start(w, up), 0, start(w, up) + up, start(h, t) + t);
        }
        if down > 0 {
            rect(start(w, down), start(h, horizontal.max(down)), start(w, down) + down, h);
        }
        if left > 0 {
            let t = vertical.max(left);
            rect(0, start(h, left), start(w, t) + t, start(h, left) + left);
        }
        if right > 0 {
            rect(start(w, vertical.max(right)), start(h, right), w, start(h, right) + right);
        }
        return;
    }
    let n = c as i32;
    match c {
        '╭' | '╮' | '╯' | '╰' => {
            // two sides of a rounded rectangle whose others lie outside the arc: a quarter circle with
            // the straight parts to the cell's edges
            let (x, y) = (start(w, light), start(h, light));
            let t = px(light as f32 / scale);
            let (to_right, to_bottom) = (matches!(c, '╭' | '╰'), matches!(c, '╭' | '╮'));
            let bounds = area(if to_right { x } else { 0 }, if to_bottom { y } else { 0 }, if to_right { w } else { x + light }, if to_bottom { h } else { y + light });
            let radius = (cells.size.width.min(cells.size.height) + t) / 2.0;
            let (mut corners, mut widths) = (Corners::<Pixels>::default(), Edges::<Pixels>::default());
            *match c {
                '╭' => &mut corners.top_left,
                '╮' => &mut corners.top_right,
                '╯' => &mut corners.bottom_right,
                _ => &mut corners.bottom_left,
            } = radius.min(bounds.size.width).min(bounds.size.height);
            *if to_right { &mut widths.left } else { &mut widths.right } = t;
            *if to_bottom { &mut widths.top } else { &mut widths.bottom } = t;
            out(PaintQuad { corner_radii: corners, border_widths: widths, border_color: color, ..fill(bounds, gpui_kit::transparent_black()) });
        }
        '\u{2580}' => rect(0, 0, w, h / 2),
        '\u{2581}'..='\u{2588}' => rect(0, h - part(h, n - 0x2580), w, h),
        '\u{2589}'..='\u{258f}' => rect(0, 0, part(w, 0x2590 - n), h),
        '\u{2590}' => rect(w / 2, 0, w, h),
        '\u{2591}'..='\u{2593}' => out(fill(area(0, 0, w, h), color.opacity((n - 0x2590) as f32 * 64.0 / 255.0))),
        '\u{2594}' => rect(0, 0, w, part(h, 1)),
        '\u{2595}' => rect(w - part(w, 1), 0, w, h),
        '\u{2596}'..='\u{259f}' => {
            // quadrants: upper left 1, upper right 2, lower left 4, lower right 8
            let q = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(n - 0x2596) as usize];
            let (x, y) = (w / 2, h / 2);
            for (bit, r) in [(1, [0, 0, x, y]), (2, [x, 0, w, y]), (4, [0, y, x, h]), (8, [x, y, w, h])] {
                if q & bit != 0 {
                    rect(r[0], r[1], r[2], r[3]);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixels `c` covers in a 9 by 20 cell, as rectangles.
    fn quads(c: char) -> Vec<PaintQuad> {
        let mut out = Vec::new();
        let cells = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(9.0), px(20.0)) };
        draw(c, cells, gpui_kit::black(), 1.0, 1, &mut |q| out.push(q));
        out
    }

    fn covers(c: char, x: f32, y: f32) -> bool {
        quads(c).iter().any(|q| q.bounds.contains(&point(px(x + 0.5), px(y + 0.5))))
    }

    /// Characters that connect at an edge meet there: the same pixels of it are covered.
    #[test]
    fn lines_meet_at_the_cell_edges() {
        let edges = |c: char| -> [Vec<bool>; 4] {
            [
                (0..9).map(|x| covers(c, x as f32, 0.0)).collect(),
                (0..20).map(|y| covers(c, 8.0, y as f32)).collect(),
                (0..9).map(|x| covers(c, x as f32, 19.0)).collect(),
                (0..20).map(|y| covers(c, 0.0, y as f32)).collect(),
            ]
        };
        let mut checked = 0;
        for c in ('\u{2500}'..='\u{257f}').filter(|c| drawn(*c)) {
            let Some(a) = arms(c) else { continue };
            for (side, (weight, edge)) in a.iter().zip(edges(c)).enumerate() {
                let straight = [['│', '─', '│', '─'], ['┃', '━', '┃', '━']];
                let want = if *weight == 0 { vec![false; edge.len()] } else { edges(straight[usize::from(*weight) - 1][side])[side].clone() };
                assert_eq!(edge, want, "{c} side {side}");
                checked += 1;
            }
        }
        assert_eq!(checked, (76 - 8 + 12) * 4);
    }

    #[test]
    fn blocks_fill_their_part() {
        assert!(covers('█', 0.0, 0.0) && covers('█', 8.0, 19.0));
        assert!(covers('▀', 8.0, 9.0) && !covers('▀', 0.0, 10.0));
        assert!(covers('▄', 0.0, 10.0) && !covers('▄', 0.0, 9.0));
        assert!(covers('▌', 0.0, 5.0) && !covers('▌', 8.0, 5.0));
        assert!(covers('▚', 0.0, 0.0) && covers('▚', 8.0, 19.0) && !covers('▚', 8.0, 0.0));
        assert!((quads('▒')[0].background.as_solid().unwrap().a - 0.5).abs() < 0.01);
        assert!(!drawn('═') && !drawn('┄') && !drawn('╱') && !drawn('a'));
        for c in ('\u{2500}'..='\u{259f}').filter(|c| drawn(*c)) {
            assert!(!quads(c).is_empty(), "{c}");
        }
    }
}
