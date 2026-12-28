//! The terminal's default colours, from the look on screen (`window/defaults/themes`). The core answers
//! colour queries from the shipped looks' own (src/core/term_palette.odin, which tools/theme-sync.py
//! writes from the same files).

use deckhand_kit::{Color, Palette, ThemeAppearance, ThemeRegistry};
use ghostty_sys::Rgb;

/// A colour with its opacity, for what is drawn over or under text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub color: Rgb,
    pub alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TermPalette {
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Rgb,
    /// 16..255 follow from these ([`TermPalette::colors`])
    pub ansi: [Rgb; 16],
    /// behind selected text, which keeps its colour
    pub selection: Rgb,
    /// behind the find bar's matches, and its current one
    pub find_match: Tint,
    pub find_current: Tint,
}

impl Default for TermPalette {
    fn default() -> Self {
        Self::of(ThemeRegistry::builtin().get("standard").expect("it is shipped").palette(ThemeAppearance::Dark))
    }
}

const fn rgb(c: u32) -> Rgb {
    Rgb::new((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

impl TermPalette {
    pub fn of(look: &Palette) -> Self {
        let t = &look.terminal;
        // a see-through colour as it is on the terminal's ground, which is opaque
        let on_ground = |color: Color| {
            let [r, g, b, _] = color.over(t.bg).0;
            Rgb::new(r, g, b)
        };
        let mut this = Self {
            fg: on_ground(t.fg),
            bg: on_ground(t.bg),
            cursor: on_ground(t.cursor),
            ansi: t.ansi.map(on_ground),
            selection: on_ground(t.selection),
            find_match: Tint { color: rgb(0xefbf7c), alpha: 36.0 / 255.0 },
            // Leave enough contrast for the terminal foreground over bright accents such as brass.
            find_current: Tint { color: on_ground(look.accent.primary), alpha: 0.46 },
        };
        if this.is_light() {
            this.find_match = Tint { color: rgb(0xdda018), alpha: 41.0 / 255.0 };
            this.find_current.alpha = 0.35;
        }
        this
    }

    pub fn is_light(&self) -> bool {
        Lab::of(self.fg).l < Lab::of(self.bg).l
    }

    /// All 256 colours: the 16, the 6x6x6 cube, the grey ramp. Dark: xterm's, as Ghostty's default.
    /// Light: the cube still runs dark (16) to light (231), but its corners are the look's own
    /// colours (Ghostty's `palette-generate`), so a program's "pure green" is readable on white.
    pub fn colors(&self) -> [Rgb; 256] {
        let mut p = [Rgb::default(); 256];
        p[..16].copy_from_slice(&self.ansi);
        let cube = |i: usize| (i / 36, i / 6 % 6, i % 6);
        if self.is_light() {
            // dark end (the foreground), colours 1 to 6, light end
            let mut base = [Lab::of(self.fg); 8];
            for (corner, c) in base.iter_mut().zip(self.ansi).take(7).skip(1) {
                *corner = Lab::of(c);
            }
            base[7] = Lab::of(self.bg);
            for i in 0..216 {
                let (r, g, b) = cube(i);
                let (tr, tg, tb) = (r as f32 / 5.0, g as f32 / 5.0, b as f32 / 5.0);
                let edge = |a: usize| base[a].lerp(base[a + 1], tr);
                p[16 + i] = edge(0).lerp(edge(2), tg).lerp(edge(4).lerp(edge(6), tg), tb).rgb();
            }
            for k in 0..24 {
                p[232 + k] = base[0].lerp(base[7], (k + 1) as f32 / 25.0).rgb();
            }
            return p;
        }
        let level = |v: usize| if v == 0 { 0 } else { (v * 40 + 55) as u8 };
        for i in 0..216 {
            let (r, g, b) = cube(i);
            p[16 + i] = Rgb::new(level(r), level(g), level(b));
        }
        for k in 0..24 {
            let v = (k * 10 + 8) as u8;
            p[232 + k] = Rgb::new(v, v, v);
        }
        p
    }
}

/// CIELAB (D65), as Ghostty's color.zig LAB.
#[derive(Clone, Copy)]
struct Lab {
    l: f32,
    a: f32,
    b: f32,
}

impl Lab {
    fn of(c: Rgb) -> Lab {
        let linear = |v: u8| {
            let c = f32::from(v) / 255.0;
            if c > 0.04045 { ((c + 0.055) / 1.055).powf(2.4) } else { c / 12.92 }
        };
        let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let (r, g, b) = (linear(c.r), linear(c.g), linear(c.b));
        let x = f((r * 0.412_456_4 + g * 0.357_576_1 + b * 0.180_437_5) / 0.95047);
        let y = f(r * 0.212_672_9 + g * 0.715_152_2 + b * 0.072_175);
        let z = f((r * 0.019_333_9 + g * 0.119_192 + b * 0.950_304_1) / 1.08883);
        Lab { l: 116.0 * y - 16.0, a: 500.0 * (x - y), b: 200.0 * (y - z) }
    }

    fn rgb(self) -> Rgb {
        let y = (self.l + 16.0) / 116.0;
        let (x, z) = (self.a / 500.0 + y, y - self.b / 200.0);
        let inv = |t: f32| if t * t * t > 0.008856 { t * t * t } else { (t - 16.0 / 116.0) / 7.787 };
        let (x, y, z) = (inv(x) * 0.95047, inv(y), inv(z) * 1.08883);
        let out = |v: f32| {
            let v = if v > 0.0031308 { 1.055 * v.powf(1.0 / 2.4) - 0.055 } else { 12.92 * v };
            (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
        };
        Rgb::new(out(x * 3.240_454_2 - y * 1.537_138_5 - z * 0.498_531_4), out(-x * 0.969_266 + y * 1.876_010_8 + z * 0.041_556), out(x * 0.055_643_4 - y * 0.204_025_9 + z * 1.057_225_2))
    }

    fn lerp(self, to: Lab, t: f32) -> Lab {
        Lab { l: self.l + t * (to.l - self.l), a: self.a + t * (to.a - self.a), b: self.b + t * (to.b - self.b) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_look_gives_its_terminals_colours() {
        for theme in ThemeRegistry::builtin().themes() {
            for appearance in ThemeAppearance::ALL {
                let look = theme.palette(appearance);
                let t = TermPalette::of(look);
                let p = t.colors();
                let what = format!("{} {}", theme.name, appearance.name());
                assert_eq!(t.is_light(), appearance == ThemeAppearance::Light, "{what}");
                assert_eq!(p[..16], t.ansi);
                assert_eq!(look.terminal.selection.alpha(), 255, "{what}: a selection's colour is its own, not a tint of the ground");
                if t.is_light() {
                    // the cube's dark corner is the text, its light one the page
                    assert_eq!((p[16], p[231]), (t.fg, t.bg), "{what}");
                } else {
                    assert_eq!((p[16], p[67], p[231], p[232], p[255]), (rgb(0), rgb(0x5f87af), rgb(0xffffff), rgb(0x080808), rgb(0xeeeeee)));
                }
                // text stays readable where a search is
                let Tint { color, alpha } = t.find_current;
                let tint = Color([color.r, color.g, color.b, (alpha * 255.0) as u8]);
                assert!(deckhand_kit::contrast::contrast(look.terminal.fg, &[look.terminal.bg, tint]) >= deckhand_kit::contrast::TEXT_MIN, "{what}");
            }
        }
    }

    #[test]
    fn a_users_look_gives_its_own() {
        let mut look = ThemeRegistry::builtin().get("standard").unwrap().dark.clone();
        (look.terminal.bg, look.terminal.ansi[1], look.terminal.selection) = (Color([0, 0, 0, 255]), Color([1, 2, 3, 255]), Color([255, 255, 255, 51]));
        let t = TermPalette::of(&look);
        assert_eq!((t.bg, t.ansi[1]), (rgb(0), rgb(0x010203)));
        assert_eq!(t.selection, rgb(0x333333), "a tint is laid on the ground");
    }
}
