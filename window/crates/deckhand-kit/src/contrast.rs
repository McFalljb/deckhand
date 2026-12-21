//! WCAG 2 contrast over composited colours.
//!
//! A theme paints translucent layers (hover, selection, status tints) over opaque surfaces, so a
//! pair's contrast is only true once those layers are flattened. [`audit`] flattens every pair the
//! kit draws and says what each one needs; `cargo test -p deckhand-kit` runs it over all shipped
//! appearances, and `deckhand check` can run it over a user's theme.

use crate::theme::{Color, Palette};

/// WCAG AA for text.
pub const TEXT_MIN: f64 = 4.5;
/// WCAG AA for focus rings, the edges of controls and other non-text indicators.
pub const INDICATOR_MIN: f64 = 3.0;

/// An opaque sRGB colour, channels 0..=255, unrounded so stacked layers lose nothing.
pub type Flat = [f64; 3];

/// `layers` (bottom first) flattened in sRGB space, as GPUI blends them. The bottom one is opaque.
pub fn flatten(layers: &[Color]) -> Flat {
    assert!(layers.first().is_some_and(|c| c.alpha() == 255), "the bottom layer must be opaque");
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

/// Every pair of a palette the kit can draw: all text on all surfaces in every interaction state,
/// filled controls, status pills, selections, focus rings, control borders and the terminal.
/// Disabled controls are exempt, as in WCAG 1.4.3.
pub fn audit(p: &Palette) -> Vec<Check> {
    let mut out = Vec::new();
    let mut check = |what: String, ink: Color, layers: &[Color], required: f64| out.push(Check { what, ratio: contrast(ink, layers), required });

    let surfaces = [("base", p.bg.base), ("panel", p.bg.panel), ("elevated", p.bg.elevated), ("subtle", p.bg.subtle), ("input", p.bg.input)];
    let states = [("rest", None), ("hover", Some(p.bg.hover)), ("active", Some(p.bg.active)), ("selected", Some(p.bg.selected)), ("accent.subtle", Some(p.accent.subtle))];
    let statuses = [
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
    inks.extend(statuses.map(|(name, ink, _)| (name, ink)));

    for (surface, ground) in surfaces {
        for (state, layer) in states {
            let layers: Vec<Color> = std::iter::once(ground).chain(layer).collect();
            for (ink, color) in &inks {
                check(format!("{ink} on {surface} ({state})"), *color, &layers, TEXT_MIN);
            }
            check(format!("border.focus on {surface} ({state})"), p.border.focus, &layers, INDICATOR_MIN);
            check(format!("border.strong on {surface} ({state})"), p.border.strong, &layers, INDICATOR_MIN);
        }
        for (name, ink, tint) in statuses {
            check(format!("{name} pill on {surface}"), ink, &[ground, tint], TEXT_MIN);
        }
        check(format!("text.primary on {surface} (text selection)"), p.text.primary, &[ground, p.selection.background], TEXT_MIN);
    }
    for (state, fill) in [("rest", p.accent.primary), ("hover", p.accent.hover), ("active", p.accent.active)] {
        check(format!("text.on_accent ({state})"), p.text.on_accent, &[fill], TEXT_MIN);
    }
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
    #[should_panic(expected = "must be opaque")]
    fn a_translucent_ground_is_refused() {
        contrast(c("#ffffff"), &[c("#00000080")]);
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
                let checks = audit(theme.palette(appearance));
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

    #[test]
    fn the_audit_notices_one_bad_token() {
        let registry = ThemeRegistry::builtin();
        let mut palette = registry.get("standard").unwrap().dark.clone();
        palette.text.muted = c("#5a5a63");
        assert!(audit(&palette).iter().any(|c| !c.passes() && c.what.starts_with("text.muted")));
    }
}
