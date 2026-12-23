//! WCAG 2 contrast over composited colours.
//!
//! A theme paints translucent layers (hover, selection, status tints) over opaque surfaces, so a
//! pair's contrast is only true once those layers are flattened. [`audit`] flattens every pair the
//! kit draws and says what each one needs; `cargo test -p deckhand-kit` runs it over all shipped
//! appearances, and `deckhand check` can run it over a user's theme.

use crate::theme::{Area, Color, Palette};

/// WCAG AA for text.
pub const TEXT_MIN: f64 = 4.5;
/// WCAG AA for focus rings, the edges of controls and other non-text indicators.
pub const INDICATOR_MIN: f64 = 3.0;

/// The library paints the band around a focused control in `ring` at half opacity (its
/// `FOCUS_RING_OPACITY`), whatever alpha the token has. Rounded down, so the audit errs low.
const FOCUS_RING_ALPHA: u8 = 127;

/// `border.focus` as the focus ring paints it.
pub fn painted_focus_ring(focus: Color) -> Color {
    let [r, g, b, _] = focus.0;
    Color([r, g, b, FOCUS_RING_ALPHA])
}

/// An opaque sRGB colour, channels 0..=255, unrounded so stacked layers lose nothing.
pub type Flat = [f64; 3];

/// `layers` (bottom first) flattened in sRGB space, as GPUI blends them. The bottom one should be
/// opaque, as [`Palette::require_opaque`] checks; black shows through one that is not.
pub fn flatten(layers: &[Color]) -> Flat {
    layers.iter().fold([0.; 3], |under, layer| over(*layer, under))
}

fn over(top: Color, under: Flat) -> Flat {
    let [r, g, b, a] = top.0.map(f64::from);
    let a = a / 255.;
    [r * a + under[0] * (1. - a), g * a + under[1] * (1. - a), b * a + under[2] * (1. - a)]
}

/// WCAG relative luminance, 0 (black) to 1 (white).
pub fn relative_luminance(color: Flat) -> f64 {
    let [r, g, b] = color.map(|v| {
        let v = v / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The contrast of `ink` painted over `layers` (bottom first), 1 to 21.
pub fn contrast(ink: Color, layers: &[Color]) -> f64 {
    let ground = flatten(layers);
    let (a, b) = (relative_luminance(over(ink, ground)), relative_luminance(ground));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// One pair the kit draws, and the ratio it needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub what: String,
    pub ratio: f64,
    pub required: f64,
}

impl Check {
    pub fn passes(&self) -> bool {
        self.ratio >= self.required
    }
}

/// Every pair of a palette the kit can draw: all text, badges and pills on all surfaces in every
/// interaction state, filled controls, text selections, code, focus rings as painted, control
/// borders and the terminal. Disabled controls are exempt, as in WCAG 1.4.3. A palette with a
/// translucent ground has no contrast to measure and is an error. All of it is asked again inside each
/// [`Area`], where the accent and the selection are others, and on its band too.
pub fn audit(p: &Palette) -> Result<Vec<Check>, String> {
    p.require_opaque()?;
    let mut out = pairs(p, None);
    for area in Area::ALL {
        if let Some(own) = p.area(area) {
            out.extend(pairs(&p.within(area), Some(own.band)).into_iter().map(|check| Check { what: format!("{}: {}", area.name(), check.what), ..check }));
        }
    }
    Ok(out)
}

/// The pairs of a palette, with the band of the area it is of.
fn pairs(p: &Palette, band: Option<Color>) -> Vec<Check> {
    let mut out = Vec::new();
    let mut check = |what: String, ink: Color, layers: &[Color], required: f64| out.push(Check { what, ratio: contrast(ink, layers), required });

    let mut surfaces = vec![("base", p.bg.base), ("panel", p.bg.panel), ("elevated", p.bg.elevated), ("subtle", p.bg.subtle), ("input", p.bg.input)];
    surfaces.extend(band.map(|band| ("band", band)));
    let states = [("rest", None), ("hover", Some(p.bg.hover)), ("active", Some(p.bg.active)), ("selected", Some(p.bg.selected)), ("accent.subtle", Some(p.accent.subtle))];
    let tones = [
        ("accent", p.accent.text, p.accent.subtle),
        ("success", p.status.success, p.status.success_subtle),
        ("warning", p.status.warning, p.status.warning_subtle),
        ("danger", p.status.danger, p.status.danger_subtle),
        ("info", p.status.info, p.status.info_subtle),
    ];
    let mut inks = vec![
        ("text.primary", p.text.primary),
        ("text.secondary", p.text.secondary),
        ("text.muted", p.text.muted),
        ("text.link", p.text.link),
        ("accent.text", p.accent.text),
        ("accent.secondary", p.accent.secondary),
    ];
    // The accent's ink is in the list already.
    inks.extend(tones.into_iter().skip(1).map(|(name, ink, _)| (name, ink)));
    let selection = p.selection.background;

    for (surface, ground) in surfaces {
        for (state, layer) in states {
            let layers: Vec<Color> = std::iter::once(ground).chain(layer).collect();
            for (ink, color) in &inks {
                check(format!("{ink} on {surface} ({state})"), *color, &layers, TEXT_MIN);
            }
            // `accent.subtle` is itself the tint of a pill or a button, never a row with pills on it.
            for (name, ink, tint) in tones.into_iter().filter(|_| state != "accent.subtle") {
                let tinted: Vec<Color> = layers.iter().copied().chain([tint]).collect();
                check(format!("{name} pill on {surface} ({state})"), ink, &tinted, TEXT_MIN);
            }
            check(format!("border.focus on {surface} ({state})"), p.border.focus, &layers, INDICATOR_MIN);
            check(format!("focus ring on {surface} ({state})"), painted_focus_ring(p.border.focus), &layers, INDICATOR_MIN);
            check(format!("border.strong on {surface} ({state})"), p.border.strong, &layers, INDICATOR_MIN);
        }
        for (ink, color) in &inks {
            check(format!("{ink} on {surface} (text selection)"), *color, &[ground, selection], TEXT_MIN);
        }
    }
    // The editor is on `base` and its active line is `hover`; a Markdown code block is on `subtle`.
    let (line, code) = (p.bg.hover, p.bg.subtle);
    // what find found; the current match is framed, or `base` on `warning` (below)
    let found = p.status.warning_subtle;
    for (ink, color) in &inks {
        check(format!("{ink} on the active line (text selection)"), *color, &[p.bg.base, line, selection], TEXT_MIN);
    }
    for (name, ink) in p.syntax_inks() {
        for (place, layers) in [
            ("in the editor", &[p.bg.base][..]),
            ("on the active line", &[p.bg.base, line]),
            ("in a selection", &[p.bg.base, selection]),
            ("on the active line, selected", &[p.bg.base, line, selection]),
            ("found", &[p.bg.base, found]),
            ("found, on the active line", &[p.bg.base, line, found]),
            ("in a code block", &[code]),
            ("in a code block, selected", &[code, selection]),
        ] {
            check(format!("syntax {name} {place}"), ink, layers, TEXT_MIN);
        }
    }
    for (state, fill) in [("rest", p.accent.primary), ("hover", p.accent.hover), ("active", p.accent.active)] {
        check(format!("text.on_accent ({state})"), p.text.on_accent, &[fill], TEXT_MIN);
    }
    check("the current match".into(), p.bg.base, &[p.status.warning], TEXT_MIN);
    for (state, fill) in [("rest", p.status.danger_solid), ("hover", p.status.danger_solid_hover), ("active", p.status.danger_solid_active)] {
        check(format!("status.on_danger ({state})"), p.status.on_danger, &[fill], TEXT_MIN);
    }

    let term = &p.terminal;
    check("terminal.fg".into(), term.fg, &[term.bg], TEXT_MIN);
    check("terminal.fg (selection)".into(), term.fg, &[term.bg, term.selection], TEXT_MIN);
    check("terminal.cursor".into(), term.cursor, &[term.bg], INDICATOR_MIN);
    for i in (1..=6).chain(9..=14) {
        check(format!("terminal.ansi[{i}]"), term.ansi[i], &[term.bg], INDICATOR_MIN);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeAppearance, ThemeRegistry};

    fn c(hex: &str) -> Color {
        hex.parse().unwrap()
    }

    #[test]
    fn matches_published_wcag_values() {
        assert!((contrast(c("#000000"), &[c("#ffffff")]) - 21.).abs() < 1e-9);
        assert!((contrast(c("#ffffff"), &[c("#ffffff")]) - 1.).abs() < 1e-9);
        // #767676 is the lightest grey that passes AA on white; #777777 is the first that fails.
        assert!(contrast(c("#767676"), &[c("#ffffff")]) >= TEXT_MIN);
        assert!(contrast(c("#777777"), &[c("#ffffff")]) < TEXT_MIN);
        // Order does not matter for opaque pairs.
        assert_eq!(contrast(c("#123456"), &[c("#abcdef")]), contrast(c("#abcdef"), &[c("#123456")]));
    }

    #[test]
    fn layers_are_flattened_before_measuring() {
        assert_eq!(flatten(&[c("#000000"), c("#ffffff80")]), [128.; 3]);
        assert_eq!(contrast(c("#ffffff"), &[c("#000000"), c("#ffffff80")]), contrast(c("#ffffff"), &[c("#808080")]));
        // A fully transparent ink is invisible.
        assert_eq!(contrast(c("#ffffff00"), &[c("#000000")]), 1.);
    }

    #[test]
    fn a_translucent_ground_is_an_error_and_never_a_panic() {
        let mut palette = ThemeRegistry::builtin().get("deckhand").unwrap().dark.clone();
        palette.bg.subtle = c("#26303c80");
        assert!(audit(&palette).unwrap_err().contains("bg.subtle"));
        assert_eq!(flatten(&[c("#ffffff80")]), flatten(&[c("#000000"), c("#ffffff80")]));
        assert_eq!(flatten(&[]), [0.; 3]);
        assert_eq!(c("#ffffff80").over(c("#00000000")).alpha(), 255);
    }

    /// The gate: WCAG AA for every pair of all 4 themes × dark/light.
    #[test]
    fn every_shipped_appearance_passes_wcag_aa() {
        let registry = ThemeRegistry::builtin();
        let mut appearances = 0;
        let mut failures = Vec::new();
        for theme in registry.themes() {
            for appearance in ThemeAppearance::ALL {
                appearances += 1;
                let checks = audit(theme.palette(appearance)).unwrap();
                let lowest = |required: f64| checks.iter().filter(|c| c.required == required).min_by(|a, b| a.ratio.total_cmp(&b.ratio)).unwrap();
                let (text, indicator) = (lowest(TEXT_MIN), lowest(INDICATOR_MIN));
                println!(
                    "{:<9} {:<5} {} pairs, lowest text {:.2} ({}), lowest indicator {:.2} ({})",
                    theme.name,
                    appearance.name(),
                    checks.len(),
                    text.ratio,
                    text.what,
                    indicator.ratio,
                    indicator.what
                );
                failures.extend(checks.into_iter().filter(|c| !c.passes()).map(|c| format!("{} {}: {} is {:.2}, needs {}", theme.name, appearance.name(), c.what, c.ratio, c.required)));
            }
        }
        assert_eq!(appearances, 8);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// One token at a time put back to a value that once shipped and could not be read where the kit
    /// draws it. Each is caught by the pair named, so none of those pairs can leave the audit.
    #[test]
    fn the_audit_notices_one_bad_token() {
        type Break = fn(&mut Palette);
        let cases: [(&str, ThemeAppearance, &str, Break); 9] = [
            ("standard", ThemeAppearance::Dark, "text.muted on base (rest)", |p| p.text.muted = c("#5a5a63")),
            // Half of it is what the focus ring paints: 3:1 as a line, not as the ring.
            ("standard", ThemeAppearance::Light, "focus ring on base (rest)", |p| p.border.focus = c("#2563eb")),
            ("ghostty", ThemeAppearance::Dark, "danger pill on elevated (selected)", |p| (p.status.danger, p.bg.selected) = (c("#f29c9c"), c("#a493ff33"))),
            ("ghostty", ThemeAppearance::Dark, "accent pill on elevated (selected)", |p| (p.accent.text, p.bg.selected) = (c("#b9adff"), c("#a493ff33"))),
            ("ghostty", ThemeAppearance::Light, "syntax function on the active line", |p| p.syntax.function = p.terminal.ansi[4]),
            ("ghostty", ThemeAppearance::Light, "syntax function in a selection", |p| p.syntax.function = p.terminal.ansi[4]),
            ("deckhand", ThemeAppearance::Dark, "text.muted on subtle (text selection)", |p| (p.text.muted, p.selection.background) = (c("#aebaca"), c("#52c4cf47"))),
            ("deckhand", ThemeAppearance::Light, "atlas: text.muted on band (rest)", |p| p.area.as_mut().unwrap().atlas.band = c("#8f7fc0")),
            ("warm", ThemeAppearance::Dark, "dock: accent.text on panel (selected)", |p| p.area.as_mut().unwrap().dock.selected = c("#5f8f7c")),
        ];
        for (theme, appearance, pair, break_it) in cases {
            let mut palette = ThemeRegistry::builtin().get(theme).unwrap().palette(appearance).clone();
            let fails = |p: &Palette| audit(p).unwrap().iter().any(|c| c.what == pair && !c.passes());
            assert!(!fails(&palette), "{theme}: {pair}");
            break_it(&mut palette);
            assert!(fails(&palette), "{theme}: {pair} was not caught");
        }
        // As a line the old ring passed, so only the painted one can catch it.
        assert!(contrast(c("#2563eb"), &[c("#ffffff")]) >= INDICATOR_MIN);
    }
}
