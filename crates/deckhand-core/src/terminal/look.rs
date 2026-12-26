//! A terminal's colours: what a program hears when it asks for them, and whether they are light or dark. They are the
//! core's own, from the looks that Deckhand is shipped with, whatever a client draws with.
#![cfg_attr(not(test), expect(dead_code, reason = "`child` starts terminals with it"))]

use ghostty_sys::Rgb;
use serde::Deserialize;

use crate::model::Model;

/// The files that the window and the web page draw with, by `settings::LOOKS`.
const SHIPPED: [(&str, &str); 4] = [
    ("deckhand", include_str!("../../../../window/defaults/themes/deckhand.json")),
    ("standard", include_str!("../../../../window/defaults/themes/standard.json")),
    ("warm", include_str!("../../../../window/defaults/themes/warm.json")),
    ("ghostty", include_str!("../../../../window/defaults/themes/ghostty.json")),
];

#[derive(Deserialize)]
struct Theme {
    dark: Mode,
    light: Mode,
}
#[derive(Deserialize)]
struct Mode {
    terminal: Colours,
}
#[derive(Deserialize)]
struct Colours {
    fg: Hex,
    bg: Hex,
    cursor: Hex,
    ansi: [Hex; 16],
}
#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "String")]
struct Hex(Rgb);

impl TryFrom<String> for Hex {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6);
        let [_, r, g, b] = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok()).ok_or("a colour is #rrggbb")?.to_be_bytes();
        Ok(Self(Rgb { r, g, b }))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub(super) light: bool,
    pub(super) fg: Rgb,
    pub(super) bg: Rgb,
    pub(super) cursor: Rgb,
    pub(super) palette: [Rgb; 256],
}

impl Look {
    /// That of all terminals now. It is another one after `settings::News::Colours`.
    pub fn now(model: &Model) -> Self {
        let (theme, light) = model.settings.colours();
        Self::of(theme, light)
    }
    /// `theme`: one of `settings::LOOKS`. The core doesn't read a look that the user made: here it has the colours of the shipped one
    /// whose place it takes.
    pub fn of(theme: &str, light: bool) -> Self {
        let (_, file) = SHIPPED.iter().find(|(shipped, _)| *shipped == theme).expect("a shipped look");
        let theme: Theme = serde_json::from_str(file).expect("a shipped look, and a test reads each");
        let its = if light { theme.light } else { theme.dark }.terminal;
        Self { light, fg: its.fg.0, bg: its.bg.0, cursor: its.cursor.0, palette: palette(&its, light) }
    }
}

/// The look's 16, a cube of 6 by 6 by 6, and 24 greys. In a dark look the cube and the greys are xterm's. In a light one
/// they still go from dark to light, but between the look's own colours, as Ghostty's `palette-generate` does it: what a
/// program calls pure green can be read on white, then.
fn palette(its: &Colours, light: bool) -> [Rgb; 256] {
    let mut all = [Rgb::default(); 256];
    for (one, own) in all.iter_mut().zip(&its.ansi) {
        *one = own.0;
    }
    let cube = |at: usize| [at / 36, at / 6 % 6, at % 6];
    if light {
        let [black, white] = [its.fg, its.bg].map(|it| Lab::of(it.0));
        let [red, green, yellow, blue, magenta, cyan] = [1, 2, 3, 4, 5, 6].map(|n| Lab::of(its.ansi[n].0));
        for at in 0..216 {
            let [r, g, b] = cube(at).map(|step| step as f32 / 5.0);
            let without_blue = black.to(red, r).to(green.to(yellow, r), g);
            let with_blue = blue.to(magenta, r).to(cyan.to(white, r), g);
            all[16 + at] = without_blue.to(with_blue, b).rgb();
        }
        for step in 0..24 {
            all[232 + step] = black.to(white, (step + 1) as f32 / 25.0).rgb();
        }
    } else {
        for at in 0..216 {
            let [r, g, b] = cube(at).map(|step| if step == 0 { 0 } else { step as u8 * 40 + 55 });
            all[16 + at] = Rgb { r, g, b };
        }
        for step in 0..24 {
            let grey = step as u8 * 10 + 8;
            all[232 + step] = Rgb { r: grey, g: grey, b: grey };
        }
    }
    all
}

/// CIELAB (D65), where halfway between two colours looks halfway.
#[derive(Clone, Copy)]
struct Lab {
    l: f32,
    a: f32,
    b: f32,
}

fn linear(part: u8) -> f32 {
    let part = f32::from(part) / 255.0;
    if part > 0.04045 { ((part + 0.055) / 1.055).powf(2.4) } else { part / 12.92 }
}

impl Lab {
    fn of(it: Rgb) -> Self {
        let [r, g, b] = [it.r, it.g, it.b].map(linear);
        let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let x = f((r * 0.412_456_4 + g * 0.357_576_1 + b * 0.180_437_5) / 0.95047);
        let y = f(r * 0.212_672_9 + g * 0.715_152_2 + b * 0.072_175);
        let z = f((r * 0.019_333_9 + g * 0.119_192 + b * 0.950_304_1) / 1.08883);
        Self { l: 116.0 * y - 16.0, a: 500.0 * (x - y), b: 200.0 * (y - z) }
    }
    fn rgb(self) -> Rgb {
        let y = (self.l + 16.0) / 116.0;
        let back = |t: f32| if t * t * t > 0.008856 { t * t * t } else { (t - 16.0 / 116.0) / 7.787 };
        let (x, y, z) = (back(self.a / 500.0 + y) * 0.95047, back(y), back(y - self.b / 200.0) * 1.08883);
        let part = |v: f32| {
            let v = if v > 0.0031308 { 1.055 * v.powf(1.0 / 2.4) - 0.055 } else { 12.92 * v };
            (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
        };
        Rgb { r: part(x * 3.240_454_2 - y * 1.537_138_5 - z * 0.498_531_4), g: part(-x * 0.969_266 + y * 1.876_010_8 + z * 0.041_556), b: part(x * 0.055_643_4 - y * 0.204_025_9 + z * 1.057_225_2) }
    }
    fn to(self, other: Self, far: f32) -> Self {
        let mix = |a: f32, b: f32| a + far * (b - a);
        Self { l: mix(self.l, other.l), a: mix(self.a, other.a), b: mix(self.b, other.b) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{Handle, testing::Desk},
        settings,
    };
    use deckhand_protocol::settings::Setting;

    const fn rgb(it: u32) -> Rgb {
        let [_, r, g, b] = it.to_be_bytes();
        Rgb { r, g, b }
    }
    /// WCAG 2's, from 1 to 21.
    fn contrast(one: Rgb, other: Rgb) -> f32 {
        let bright = |it: Rgb| 0.2126 * linear(it.r) + 0.7152 * linear(it.g) + 0.0722 * linear(it.b);
        let (one, other) = (bright(one), bright(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }
    fn every_look() -> impl Iterator<Item = (&'static str, Look)> {
        SHIPPED.iter().flat_map(|(name, _)| [false, true].map(|light| (*name, Look::of(name, light))))
    }

    #[test]
    fn a_look_has_the_colours_it_is_shipped_with() {
        assert_eq!(Look::of("standard", false).fg, rgb(0xd4d4d8));
        assert_eq!(Look::of("standard", false).palette[4], rgb(0x7aa2f7));
        assert_eq!(Look::of("standard", true).cursor, rgb(0x18181b));
        assert_eq!(Look::of("warm", false).bg, rgb(0x1b1815));
        assert_eq!(Look::of("ghostty", false).bg, rgb(0x282c34));
        assert_eq!(Look::of("ghostty", true).bg, rgb(0xffffff));
        assert_eq!(Look::of("deckhand", false).bg, rgb(0x111419));
        assert_eq!(SHIPPED.map(|(name, _)| name), settings::LOOKS);
        assert_ne!(Look::of("warm", true), Look::of("deckhand", true));
    }
    /// What the user chose, and what the system is, come to the colours that a program is told.
    #[test]
    fn terminals_look_as_the_settings_say() {
        use deckhand_protocol::{command::desk::SettingSet, settings::Appearance, text::Line};
        let mut desk = Desk::new();
        assert_eq!(Look::now(desk.model()), Look::of("deckhand", false));
        for (set, is) in [(Setting::Theme(Line::cleaned("graphite")), ("standard", false)), (Setting::Appearance(Appearance::System), ("standard", false))] {
            desk.does(|cx| _ = SettingSet { setting: set }.run(cx).unwrap());
            assert_eq!(Look::now(desk.model()), Look::of(is.0, is.1));
        }
        desk.does(|cx| settings::system_is(cx, true));
        assert_eq!(Look::now(desk.model()), Look::of("standard", true));
    }
    #[test]
    fn the_other_240_colours_follow_from_the_first() {
        for (name, look) in every_look() {
            let all = look.palette;
            if look.light {
                // from the text's colour to the page's, with the look's own in the corners
                let corners = [(16, look.fg), (196, all[1]), (46, all[2]), (226, all[3]), (21, all[4]), (201, all[5]), (51, all[6]), (231, look.bg)];
                for (at, own) in corners {
                    assert_eq!(all[at], own, "{name} {at}");
                }
            } else {
                let xterms = [(16, 0), (17, 0x00005f), (67, 0x5f87af), (196, 0xff0000), (231, 0xffffff), (232, 0x080808), (255, 0xeeeeee)];
                for (at, its) in xterms {
                    assert_eq!(all[at], rgb(its), "{name} {at}");
                }
            }
            let greys = all[232..].iter().map(|it| u32::from(it.r) + u32::from(it.g) + u32::from(it.b));
            assert!(greys.is_sorted_by(|a, b| a < b), "{name}");
        }
    }
    #[test]
    fn every_look_can_be_read() {
        for (name, look) in every_look() {
            let of = |it| contrast(it, look.bg);
            assert!(of(look.fg) >= 4.5 && of(look.cursor) >= 3.0, "{name}, light: {}", look.light);
            assert_eq!(look.light, Lab::of(look.fg).l < Lab::of(look.bg).l, "{name}");
            for at in [1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14] {
                // (the first eight are what text is written in on a light page)
                let least = if look.light && at < 8 { 4.5 } else { 3.0 };
                assert!(of(look.palette[at]) >= least, "{name}, light: {}, colour {at}: {}", look.light, of(look.palette[at]));
            }
        }
    }
}
