//! The terminal's default colours per look and appearance (src/core/term_palette.odin has the same
//! tables: the core answers colour queries from them, the window draws with them).

use ghostty_sys::Rgb;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Graphite,
    Warm,
    Ghostty,
    Study06,
}

impl Look {
    pub const ALL: [Look; 4] = [Look::Graphite, Look::Warm, Look::Ghostty, Look::Study06];

    /// By the core's name for it. The placeholder looks mirror another's (theme_core.odin).
    pub fn from_name(name: &str) -> Option<Look> {
        Some(match name.to_ascii_lowercase().as_str() {
            "graphite" | "standard" => Look::Graphite,
            "warm" => Look::Warm,
            "ghostty" => Look::Ghostty,
            "study06" | "deckhand" => Look::Study06,
            _ => return None,
        })
    }
}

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
        Self::of(Look::Graphite, false)
    }
}

const fn rgb(c: u32) -> Rgb {
    Rgb::new((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

impl TermPalette {
    pub fn of(look: Look, light: bool) -> Self {
        // foreground, background, cursor, selection, accent; the 16 colours
        #[rustfmt::skip]
        let (c, ansi): ([u32; 5], [u32; 16]) = match (look, light) {
        (Look::Graphite, false) => ([0xd4d4d8, 0x141415, 0xe4e4e7, 0x2d3e5b, 0xa5c3ff], [0x27272a, 0xe5737a, 0x8fc48a, 0xe3c07b, 0x7aa2f7, 0xc29be0, 0x6fc2c8, 0xc8c8ce, 0x5a5a63, 0xf08a90, 0xa6d6a0, 0xeed49a, 0x96b6f8, 0xd3b3ec, 0x8dd3d8, 0xededf0]),
        (Look::Warm, false) => ([0xe0d6c8, 0x1b1815, 0xede4d8, 0x503428, 0xffb88b], [0x2a2520, 0xd9705f, 0xa3b86c, 0xe3b341, 0x7fa7c9, 0xc6919f, 0x86b8a6, 0xd9cfc2, 0x6b6056, 0xea8a78, 0xb8cc83, 0xf0c766, 0x9bbcd8, 0xd7a9b5, 0xa0cbbb, 0xf2eadf]),
        (Look::Ghostty, false) => ([0xffffff, 0x282c34, 0xffffff, 0x344561, 0xa9d2ff], [0x1d1f21, 0xe69595, 0xb5bd68, 0xf0c674, 0x81a2be, 0xb294bb, 0x8abeb7, 0xc5c8c6, 0x666666, 0xe78383, 0xb5bd68, 0xf0c674, 0x81ace0, 0xb294bb, 0x8abeb7, 0xeaeaea]),
        (Look::Study06, false) => ([0xdde3ec, 0x111419, 0xe6ebf3, 0x1f2b3d, 0x9dcaff], [0x161b24, 0xe5737a, 0x7bdcc0, 0xefbf7c, 0x98c3ff, 0xc1b0ff, 0x6fc8d8, 0xc8cdd6, 0x5a6170, 0xf08a90, 0xa0e8d2, 0xf5d3a3, 0xb8d6ff, 0xd6caff, 0x93d9e5, 0xeef1f6]),
        (Look::Graphite, true) => ([0x27272a, 0xffffff, 0x18181b, 0xd6e2fb, 0x20489f], [0x27272a, 0xc42b2b, 0x2d7a2f, 0x8f6400, 0x2563eb, 0x9035c0, 0x0e7490, 0xd4d4d8, 0x71717a, 0xc33131, 0x2d782e, 0x936700, 0x3464ca, 0x9246c0, 0x087489, 0xf4f4f5]),
        (Look::Warm, true) => ([0x3a3028, 0xfbf8f3, 0x2a221b, 0xf0d8c8, 0x843617], [0x3a3028, 0xb3372a, 0x4c7520, 0x8a5f00, 0x2f6a85, 0x94496a, 0x2d7565, 0xddd3c6, 0x857869, 0xbb3a29, 0x547823, 0x976600, 0x396f91, 0xa55275, 0x287565, 0xf3ede4]),
        (Look::Ghostty, true) => ([0x4d4d4c, 0xffffff, 0x4d4d4c, 0xdbe7f7, 0x264f88], [0x1d1f21, 0xc82829, 0x5a7000, 0x8c6000, 0x4271ae, 0x8959a8, 0x28727a, 0xd6d6d6, 0x8e908c, 0xc13540, 0x657a00, 0x947000, 0x4775ad, 0x905cab, 0x29767d, 0xefefef]),
        (Look::Study06, true) => ([0x262b33, 0xffffff, 0x111827, 0xd5e2f7, 0x1747ad], [0x262b33, 0xb8352a, 0x1b7346, 0x865c00, 0x2563eb, 0x7a3fb8, 0x0b6a80, 0xd4d8df, 0x6b7484, 0xc7392b, 0x21804d, 0x966600, 0x386acf, 0x8849bf, 0x0c7991, 0xf6f7f9]),
        };
        let [fg, bg, cursor, selection, accent] = c.map(rgb);
        Self {
            fg,
            bg,
            cursor,
            ansi: ansi.map(rgb),
            selection,
            find_match: if light { Tint { color: rgb(0xdda018), alpha: 41.0 / 255.0 } } else { Tint { color: rgb(0xefbf7c), alpha: 36.0 / 255.0 } },
            find_current: Tint { color: accent, alpha: if light { 0.35 } else { 0.48 } },
        }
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
    fn looks_match_the_core() {
        let dark = |l| TermPalette::of(l, false);
        assert_eq!(dark(Look::Graphite).fg, rgb(0xd4d4d8));
        assert_eq!(dark(Look::Graphite).ansi[4], rgb(0x7aa2f7));
        assert_eq!(dark(Look::Warm).bg, rgb(0x1b1815));
        assert_eq!(dark(Look::Ghostty).bg, rgb(0x282c34));
        assert_eq!(TermPalette::of(Look::Graphite, true).cursor, rgb(0x18181b));
        assert_eq!(Look::from_name("Standard"), Some(Look::Graphite));
        assert_eq!(Look::from_name("deckhand"), Some(Look::Study06));
        for look in Look::ALL {
            for light in [false, true] {
                let t = TermPalette::of(look, light);
                let p = t.colors();
                assert_eq!(t.is_light(), light);
                assert_eq!(p[..16], t.ansi);
                if light {
                    // the cube's dark corner is the text, its light one the page
                    assert_eq!((p[16], p[231]), (t.fg, t.bg), "{look:?}");
                } else {
                    assert_eq!((p[16], p[67], p[231], p[232], p[255]), (rgb(0), rgb(0x5f87af), rgb(0xffffff), rgb(0x080808), rgb(0xeeeeee)));
                }
            }
        }
    }
}
