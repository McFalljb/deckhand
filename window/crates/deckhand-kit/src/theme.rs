//! Deckhand's themes: 4 looks × dark/light, one JSON file each (`window/defaults/themes`).
//!
//! The JSON is canonical. This module parses it into typed tokens, projects them onto
//! `gpui_component::Theme` so every component control follows, and keeps the active look in a
//! global that kit elements read with [`KitThemeExt::kit`]. `tools/theme-sync.py` copies the same
//! files' terminal palettes into the Odin core.

use std::{
    cell::Cell,
    fmt,
    rc::Rc,
    str::FromStr,
    sync::{Arc, LazyLock},
};

use gpui_kit::{
    App, Background, BoxShadow, Global, Hsla, Pixels, Rgba, SharedString, TextSystem,
    component::{Theme, ThemeConfig, ThemeMode},
    font, linear_color_stop, linear_gradient, point, px,
};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::contrast;

const BUILTIN: [&str; 4] = [
    include_str!("../../../defaults/themes/standard.json"),
    include_str!("../../../defaults/themes/deckhand.json"),
    include_str!("../../../defaults/themes/ghostty.json"),
    include_str!("../../../defaults/themes/warm.json"),
];

/// The look a fresh install, and any unknown name, gets.
pub const DEFAULT_THEME: &str = "deckhand";

/// An sRGB colour with alpha, kept as the bytes the theme file names so contrast is exact.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn alpha(self) -> u8 {
        self.0[3]
    }

    /// This colour composited over an opaque one. The result is always opaque.
    pub fn over(self, ground: Color) -> Color {
        let [r, g, b] = contrast::flatten(&[ground, self]).map(|v| v.round() as u8);
        Color([r, g, b, 255])
    }

    pub fn hsla(self) -> Hsla {
        let [r, g, b, a] = self.0.map(|v| f32::from(v) / 255.);
        Rgba { r, g, b, a }.into()
    }
}

impl From<Color> for Hsla {
    fn from(color: Color) -> Self {
        color.hsla()
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b, a] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")?;
        if a == 255 { Ok(()) } else { write!(f, "{a:02x}") }
    }
}

impl FromStr for Color {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let error = || format!("{s:?} is not a #rrggbb or #rrggbbaa colour");
        let hex = s.strip_prefix('#').filter(|h| matches!(h.len(), 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(error)?;
        let mut out = [255; 4];
        for (i, channel) in out.iter_mut().take(hex.len() / 2).enumerate() {
            *channel = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| error())?;
        }
        Ok(Self(out))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
    }
}

/// Every token is required and an unknown one is refused, so a typo in a theme file is an error
/// with a line number, never a silently missing colour.
macro_rules! tokens {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $ty:ty),+ $(,)? })+) => {
        $($(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($(#[$field_doc])* pub $field: $ty),+ })+
    };
}

tokens! {
    /// `bg.*`. The first five are opaque surfaces; hover, active and selected are layers over them.
    BgTokens {
        /// The work area.
        base: Color,
        /// Sidebars, rails and page headers.
        panel: Color,
        /// Modals, popovers, cards and toasts.
        elevated: Color,
        /// Wells inside a surface: tracks, badges, secondary buttons.
        subtle: Color,
        input: Color,
        hover: Color,
        active: Color,
        selected: Color,
        /// The scrim behind a modal.
        overlay: Color,
    }
    /// `text.*`.
    TextTokens { primary: Color, secondary: Color, muted: Color, link: Color, on_accent: Color }
    /// `border.*`. Only `strong` and `focus` carry meaning on their own (3:1); the others divide.
    BorderTokens { subtle: Color, default: Color, strong: Color, focus: Color }
    /// `accent.*`. `primary`, `hover` and `active` are fills under `text.on_accent`; `text` and
    /// `secondary` are inks.
    AccentTokens { primary: Color, hover: Color, active: Color, subtle: Color, text: Color, secondary: Color }
    /// `status.*`. Each status is an ink and the tint it sits on; danger also has a solid fill.
    StatusTokens {
        success: Color,
        success_subtle: Color,
        warning: Color,
        warning_subtle: Color,
        danger: Color,
        danger_subtle: Color,
        info: Color,
        info_subtle: Color,
        danger_solid: Color,
        danger_solid_hover: Color,
        danger_solid_active: Color,
        on_danger: Color,
    }
    /// One area's own colours: the ink and fill of its accent, the ground of its header, the row that
    /// is chosen, and the line under its header.
    AreaColors { accent: Color, band: Color, selected: Color, line: Color }
    /// `area.*`: the parts of Deckhand that are known by their colour ([`Area`]).
    AreaTokens { atlas: AreaColors, dock: AreaColors }
    /// `selection.*`: selected text.
    SelectionTokens { background: Color }
    /// `syntax.*`: code inks, the terminal's ANSI hues moved just far enough to read on the active
    /// line and under a selection. The rest of a highlight theme comes from the other inks.
    SyntaxTokens { keyword: Color, function: Color, string: Color, constant: Color, r#type: Color, tag: Color }
    /// One drop shadow.
    Shadow { y: f32, blur: f32, color: Color }
    /// `elevation.*`: resting controls, popovers, modals.
    ElevationTokens { low: Shadow, medium: Shadow, high: Shadow }
    /// The terminal's 16 ANSI colours and defaults.
    TerminalPalette { fg: Color, bg: Color, cursor: Color, selection: Color, ansi: [Color; 16] }
    /// One appearance of a look.
    Palette {
        bg: BgTokens,
        text: TextTokens,
        border: BorderTokens,
        accent: AccentTokens,
        status: StatusTokens,
        /// None in a look from before there were any: its areas have its own accent.
        area: Option<AreaTokens>,
        selection: SelectionTokens,
        syntax: SyntaxTokens,
        elevation: ElevationTokens,
        terminal: TerminalPalette,
    }
    /// `spacing.*`, logical px.
    SpacingTokens { xxs: f32, xs: f32, sm: f32, md: f32, lg: f32, xl: f32, xxl: f32 }
    /// `radius.*`, logical px.
    RadiusTokens { sm: f32, md: f32, lg: f32 }
    /// `typography.*`, logical px.
    TypographyTokens { ui_family: SharedString, mono_family: SharedString, xs: f32, sm: f32, md: f32, lg: f32, xl: f32, mono: f32, line_height: f32 }
    /// One look: a theme file.
    DeckhandTheme {
        /// The wire name (`set_theme`).
        name: SharedString,
        label: SharedString,
        description: SharedString,
        spacing: SpacingTokens,
        radius: RadiusTokens,
        typography: TypographyTokens,
        dark: Palette,
        light: Palette,
    }
}

impl Shadow {
    pub fn to_box_shadow(&self) -> BoxShadow {
        BoxShadow { color: self.color.into(), offset: point(px(0.), px(self.y)), blur_radius: px(self.blur), spread_radius: px(0.), inset: false }
    }
}

impl Palette {
    /// Continue the top of the sidebars' 10% accent wash over the panel ground.
    /// Keep both ends close to that tint, even on a very wide window.
    pub fn title_gradient(&self) -> Background {
        let stop = |alpha, at| linear_color_stop(self.bg.panel.hsla().blend(self.accent.primary.hsla().opacity(alpha)), at);
        linear_gradient(180., stop(0.10, 0.), stop(0.085, 1.))
    }

    /// Refuses a see-through colour where the kit paints a ground: what is behind it is not ours,
    /// so nothing on it could be promised to read.
    pub fn require_opaque(&self) -> Result<(), String> {
        let Self { bg, accent, status, terminal, .. } = self;
        let grounds = [
            ("bg.base", bg.base),
            ("bg.panel", bg.panel),
            ("bg.elevated", bg.elevated),
            ("bg.subtle", bg.subtle),
            ("bg.input", bg.input),
            ("accent.primary", accent.primary),
            ("accent.hover", accent.hover),
            ("accent.active", accent.active),
            ("status.danger_solid", status.danger_solid),
            ("status.danger_solid_hover", status.danger_solid_hover),
            ("status.danger_solid_active", status.danger_solid_active),
            ("terminal.bg", terminal.bg),
        ];
        let areas = Area::ALL.into_iter().filter_map(|area| Some((area, self.area(area)?)));
        let areas = areas.flat_map(|(area, own)| [("accent", own.accent), ("band", own.band), ("selected", own.selected)].map(|(token, color)| (format!("area.{}.{token}", area.name()), color)));
        match grounds.into_iter().map(|(token, color)| (token.to_string(), color)).chain(areas).find(|(_, color)| color.alpha() != 255) {
            Some((token, color)) => Err(format!("{token} must be opaque, not {color}")),
            None => Ok(()),
        }
    }

    /// The colours `area` has of its own.
    pub fn area(&self, area: Area) -> Option<&AreaColors> {
        let areas = self.area.as_ref()?;
        Some(match area {
            Area::Atlas => &areas.atlas,
            Area::Dock => &areas.dock,
        })
    }

    /// This palette inside `area`: its accent and what is chosen are the area's, the rest is as it was.
    pub fn within(&self, area: Area) -> Self {
        let mut this = self.clone();
        if let Some(&AreaColors { accent, band, selected, .. }) = self.area(area) {
            let toward_band = |alpha| Color([accent.0[0], accent.0[1], accent.0[2], alpha]).over(band);
            this.accent = AccentTokens { primary: accent, hover: toward_band(0xe6), active: toward_band(0xd0), subtle: selected, text: accent, ..self.accent.clone() };
            (this.text.on_accent, this.bg.selected) = (band, selected);
        }
        this
    }

    /// Every syntax name the kit colours, and its ink.
    pub fn syntax_inks(&self) -> [(&'static str, Color); 22] {
        let s = &self.syntax;
        [
            ("attribute", s.r#type),
            ("boolean", s.constant),
            ("comment", self.text.muted),
            ("comment_doc", self.text.muted),
            ("constant", s.constant),
            ("constructor", s.r#type),
            ("enum", s.r#type),
            ("function", s.function),
            ("keyword", s.keyword),
            ("link_text", self.text.link),
            ("link_uri", self.text.link),
            ("number", s.constant),
            ("operator", self.text.secondary),
            ("property", self.accent.secondary),
            ("punctuation", self.text.secondary),
            ("string", s.string),
            ("string.escape", s.constant),
            ("tag", s.tag),
            ("text.literal", s.string),
            ("title", self.accent.text),
            ("type", s.r#type),
            ("variant", s.r#type),
        ]
    }
}

impl DeckhandTheme {
    /// Parses a theme file and checks what its types cannot say ([`Palette::require_opaque`]).
    pub fn from_json(source: &str) -> Result<Self, serde_json::Error> {
        let theme: Self = serde_json::from_str(source)?;
        for appearance in ThemeAppearance::ALL {
            theme.palette(appearance).require_opaque().map_err(|e| serde::de::Error::custom(format!("{}: {e}", appearance.name())))?;
        }
        Ok(theme)
    }

    pub fn palette(&self, appearance: ThemeAppearance) -> &Palette {
        match appearance {
            ThemeAppearance::Dark => &self.dark,
            ThemeAppearance::Light => &self.light,
        }
    }

    /// The `gpui_component` colours of one appearance, by their theme-file names.
    fn component_colors(&self, appearance: ThemeAppearance) -> Value {
        let p = self.palette(appearance);
        let (bg, text, border, accent, status) = (&p.bg, &p.text, &p.border, &p.accent, &p.status);
        let ansi = &p.terminal.ansi;
        let clear = "#00000000";
        let s = |c: Color| c.to_string();
        // A button's fill replaces its resting one, so its state layers are flattened onto that.
        let (raised_hover, raised_active) = (bg.hover.over(bg.subtle), bg.active.over(bg.subtle));
        json!({
            "background": s(bg.base),
            "foreground": s(text.primary),
            "border": s(border.default),
            "input.border": s(border.strong),
            "ring": s(border.focus),
            "caret": s(accent.text),
            "overlay": s(bg.overlay),
            "window.border": s(border.default),
            "selection.background": s(p.selection.background),
            "muted.background": s(bg.subtle),
            "muted.foreground": s(text.muted),
            "accent.background": s(bg.hover),
            "accent.foreground": s(text.primary),
            "popover.background": s(bg.elevated),
            "popover.foreground": s(text.primary),
            "group_box.background": s(bg.panel),
            "group_box.foreground": s(text.primary),
            "accordion.background": s(bg.base),
            "description_list.label.background": s(bg.panel),
            "description_list.label.foreground": s(text.secondary),
            "primary.background": s(accent.primary),
            "primary.hover.background": s(accent.hover),
            "primary.active.background": s(accent.active),
            "primary.foreground": s(text.on_accent),
            "secondary.background": s(bg.subtle),
            "secondary.hover.background": s(raised_hover),
            "secondary.active.background": s(raised_active),
            "secondary.foreground": s(text.primary),
            "button.background": s(bg.subtle),
            "button.hover.background": s(raised_hover),
            "button.active.background": s(raised_active),
            "button.foreground": s(text.primary),
            "button.danger.background": s(status.danger_solid),
            "button.danger.hover.background": s(status.danger_solid_hover),
            "button.danger.active.background": s(status.danger_solid_active),
            "button.danger.foreground": s(status.on_danger),
            "danger.background": s(status.danger_solid),
            "danger.hover.background": s(status.danger_solid_hover),
            "danger.active.background": s(status.danger_solid_active),
            "danger.foreground": s(status.on_danger),
            // The component layer reads these as inks too (icons, outlines), so they are the inks,
            // and what sits on them is the work area.
            "success.background": s(status.success),
            "success.foreground": s(bg.base),
            "warning.background": s(status.warning),
            "warning.foreground": s(bg.base),
            "info.background": s(status.info),
            "info.foreground": s(bg.base),
            "link": s(text.link),
            "link.hover": s(text.link),
            "link.active": s(text.link),
            "list.background": clear,
            "list.hover.background": s(bg.hover),
            "list.active.background": s(bg.selected),
            "list.active.border": s(border.focus),
            "list.even.background": clear,
            "list.head.background": s(bg.panel),
            "list.highlight.foreground": s(accent.text),
            "table.background": clear,
            "table.hover.background": s(bg.hover),
            "table.active.background": s(bg.selected),
            "table.active.border": s(border.focus),
            "table.even.background": s(bg.hover),
            "table.head.background": s(bg.panel),
            "table.head.foreground": s(text.secondary),
            "table.foot.background": s(bg.panel),
            "table.foot.foreground": s(text.secondary),
            "table.row.border": s(border.subtle),
            "tab.background": clear,
            "tab.foreground": s(text.secondary),
            "tab.active.background": s(bg.base),
            "tab.active.foreground": s(text.primary),
            "tab_bar.background": s(bg.panel),
            "tab_bar.segmented.background": s(bg.subtle),
            "sidebar.background": s(bg.panel),
            "sidebar.foreground": s(text.primary),
            "sidebar.border": s(border.subtle),
            "sidebar.accent.background": s(bg.selected),
            "sidebar.accent.foreground": s(text.primary),
            "sidebar.primary.background": s(accent.primary),
            "sidebar.primary.foreground": s(text.on_accent),
            "title_bar.background": s(bg.panel),
            "title_bar.border": s(border.subtle),
            "status_bar.background": s(bg.panel),
            "status_bar.border": s(border.subtle),
            "scrollbar.background": clear,
            "scrollbar.thumb.background": s(border.default),
            "scrollbar.thumb.hover.background": s(border.strong),
            "switch.background": s(border.strong),
            "switch.thumb.background": s(bg.base),
            "slider.background": s(accent.primary),
            "slider.thumb.background": s(text.on_accent),
            "progress.bar.background": s(accent.primary),
            "skeleton.background": s(bg.subtle),
            "drag.border": s(border.focus),
            "drop_target.background": s(accent.subtle),
            "chart.1": s(accent.primary),
            "chart.2": s(accent.secondary),
            "chart.3": s(ansi[5]),
            "chart.4": s(ansi[2]),
            "chart.5": s(ansi[3]),
            "base.red": s(status.danger),
            "base.green": s(status.success),
            "base.yellow": s(status.warning),
            "base.blue": s(status.info),
            "base.magenta": s(ansi[5]),
            "base.cyan": s(ansi[6]),
        })
    }

    /// Editor and Markdown colours.
    fn component_highlight(&self, appearance: ThemeAppearance) -> Value {
        let p = self.palette(appearance);
        let syntax: serde_json::Map<_, _> = p.syntax_inks().into_iter().map(|(name, ink)| (name.to_string(), json!({ "color": ink.to_string() }))).collect();
        json!({
            "editor.background": p.bg.base.to_string(),
            "editor.foreground": p.text.primary.to_string(),
            "editor.active_line.background": p.bg.hover.to_string(),
            "editor.line_number": p.text.muted.to_string(),
            "editor.active_line_number": p.text.primary.to_string(),
            "error": p.status.danger.to_string(),
            "warning": p.status.warning.to_string(),
            "info": p.status.info.to_string(),
            "success": p.status.success.to_string(),
            "hint": p.text.muted.to_string(),
            "syntax": syntax,
        })
    }

    /// `typography`: this look's, as the user has it ([`Preferences::typography`]).
    fn component_config(&self, appearance: ThemeAppearance, typography: &TypographyTokens) -> ThemeConfig {
        let config = json!({
            "name": format!("{} {}", self.label, appearance.name()),
            "mode": appearance.name(),
            "font.family": typography.ui_family,
            "mono_font.family": typography.mono_family,
            "mono_font.size": typography.mono,
            "radius": self.radius.md as usize,
            "radius.lg": self.radius.lg as usize,
            "shadow": true,
            "colors": self.component_colors(appearance),
            "highlight": self.component_highlight(appearance),
        });
        serde_json::from_value(config).expect("the kit writes a valid component theme")
    }
}

/// A part of Deckhand that is known by its colour, whichever look is on: Atlas, and the Dry Docks. What
/// is drawn in one ([`AreaScope`](crate::AreaScope)) takes its accent and its selection from
/// [`Palette::within`], and a header there is on its band.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    Atlas,
    Dock,
}

impl Area {
    pub const ALL: [Self; 2] = [Self::Atlas, Self::Dock];

    pub fn name(self) -> &'static str {
        match self {
            Self::Atlas => "atlas",
            Self::Dock => "dock",
        }
    }
}

/// Dark or light, once "follow the system" is resolved.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeAppearance {
    #[default]
    Dark,
    Light,
}

impl ThemeAppearance {
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

impl From<gpui_kit::WindowAppearance> for ThemeAppearance {
    fn from(appearance: gpui_kit::WindowAppearance) -> Self {
        if ThemeMode::from(appearance).is_dark() { Self::Dark } else { Self::Light }
    }
}

/// The chrome's text size (the core's `Text_Size`). A look is drawn for `Default`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextSize {
    Small,
    Medium,
    #[default]
    Default,
    Large,
}

impl TextSize {
    /// By the core's name for it; the default for any other.
    pub fn from_name(name: &str) -> Self {
        match name {
            "small" => Self::Small,
            "medium" => Self::Medium,
            "large" => Self::Large,
            _ => Self::Default,
        }
    }

    /// What it adds to body text and to small text: 12/11, 13/11, 14/12 and 15/13 px in the shipped looks.
    fn steps(self) -> (f32, f32) {
        match self {
            Self::Small => (-2., -1.),
            Self::Medium => (-1., -1.),
            Self::Default => (0., 0.),
            Self::Large => (1., 1.),
        }
    }
}

/// What the user set beside the look. It outlives a change of the look.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Preferences {
    pub text_size: TextSize,
    /// The size of terminals and editors in points; 0: the look's own.
    pub code_size: f32,
    pub reduce_motion: bool,
    /// The system's setting, beside the user's own for this window.
    pub system_reduces_motion: bool,
}

impl Preferences {
    /// `theme`'s type in these sizes, its code font one that is there.
    fn typography(&self, theme: &DeckhandTheme, text: &TextSystem) -> TypographyTokens {
        let (body, small) = self.text_size.steps();
        let own = &theme.typography;
        let mut this = TypographyTokens { mono_family: installed_mono(theme.wanted_mono(), text), md: own.md + body, lg: own.lg + body, xl: own.xl + body, sm: own.sm + small, ..own.clone() };
        this.xs = if small > 0. { own.xs + small } else { own.xs.min(this.sm) }; // (the smallest there is gets no smaller)
        if self.code_size > 0. {
            this.mono = self.code_size;
        }
        this
    }
}

/// Code fonts in the order they are looked for, after a look's own.
const MONO_FAMILIES: &[&str] =
    if cfg!(target_os = "macos") { &["SF Mono", ".AppleSystemUIFontMonospaced", "JetBrains Mono", "Menlo", "Monaco"] } else { &["JetBrains Mono", "DejaVu Sans Mono", "Liberation Mono", "monospace"] };
/// Said when none of them is there: every Mac has Menlo, and fontconfig always finds a `monospace`.
const LAST_MONO: &str = if cfg!(target_os = "macos") { "Menlo" } else { "monospace" };

/// `wanted` if it is installed and its cells are all as wide, else the first code font that is. GPUI
/// draws a family that is not there in a proportional one, without bold or italic, and says nothing.
pub fn installed_mono(wanted: &str, text: &TextSystem) -> SharedString {
    // (a family that cannot be there resolves to what every missing one does)
    let missing = text.resolve_font(&font("deckhand-no-such-font"));
    let is_mono = |family: &&str| {
        let id = text.resolve_font(&font(family.to_string()));
        let width = |ch| f32::from(text.layout_width(id, px(14.), ch));
        id != missing && ['i', '0'].into_iter().all(|ch| (width(ch) - width('M')).abs() < 0.5)
    };
    std::iter::once(wanted).chain(MONO_FAMILIES.iter().copied()).find(is_mono).unwrap_or(LAST_MONO).to_string().into()
}

impl DeckhandTheme {
    /// The code font to look for first. Deckhand and Ghostty are drawn for JetBrains Mono; their files
    /// name Menlo, which is there for what reads them without asking.
    fn wanted_mono(&self) -> &str {
        match (self.name.as_ref(), self.typography.mono_family.as_ref()) {
            ("deckhand" | "ghostty", "Menlo") => "JetBrains Mono",
            (_, own) => own,
        }
    }
}

/// The look and appearance on screen. Read it with [`KitThemeExt::kit`].
#[derive(Clone, Debug)]
pub struct ActiveTheme {
    pub theme: Arc<DeckhandTheme>,
    pub appearance: ThemeAppearance,
    pub preferences: Preferences,
    typography: TypographyTokens,
    /// What is drawn now is in this area. A cell: a draw changes it on its way in and out, which is no
    /// change of the look for anybody to hear of.
    area: Rc<Cell<Option<Area>>>,
    /// The look's colours in each of [`Area::ALL`].
    within: Rc<[Palette; 2]>,
}

/// Whatever is drawn from here on is in `area`, or in none. Gives back where it was: go back there with
/// another call before the draw ends, as [`AreaScope`](crate::AreaScope) does. It is the kit's own colours
/// that change: a library's control the kit does not colour stays in the look's accent.
pub fn enter_area(area: Option<Area>, cx: &App) -> Option<Area> {
    cx.kit().area.replace(area)
}

impl Global for ActiveTheme {}

impl ActiveTheme {
    /// The look's colours, in the area that is being drawn.
    pub fn palette(&self) -> &Palette {
        match self.area.get() {
            Some(area) => &self.within[area as usize],
            None => self.theme.palette(self.appearance),
        }
    }

    /// The own colours of the area that is being drawn.
    pub fn area(&self) -> Option<&AreaColors> {
        self.palette().area(self.area.get()?)
    }

    pub fn spacing(&self) -> &SpacingTokens {
        &self.theme.spacing
    }

    /// The look's, in the user's sizes and a code font that is installed.
    pub fn typography(&self) -> &TypographyTokens {
        &self.typography
    }

    pub fn radius_sm(&self) -> Pixels {
        px(self.theme.radius.sm)
    }

    pub fn radius_md(&self) -> Pixels {
        px(self.theme.radius.md)
    }

    pub fn radius_lg(&self) -> Pixels {
        px(self.theme.radius.lg)
    }
}

/// `cx.kit()`: the active theme.
pub trait KitThemeExt {
    fn kit(&self) -> &ActiveTheme;
}

impl KitThemeExt for App {
    fn kit(&self) -> &ActiveTheme {
        self.global::<ActiveTheme>()
    }
}

// Only the compiled bytes can supply host recovery chrome. A personal file may shadow a
// shipped name in the ordinary picker without changing these arcs.
static SHIPPED: LazyLock<[Arc<DeckhandTheme>; 4]> = LazyLock::new(|| BUILTIN.map(|source| Arc::new(DeckhandTheme::from_json(source).expect("shipped themes are valid"))));

/// The looks on offer: the shipped four, then the user's (`~/.../themes/<name>.json`).
#[derive(Clone, Debug)]
pub struct ThemeRegistry {
    themes: Vec<Arc<DeckhandTheme>>,
}

impl Global for ThemeRegistry {}

impl ThemeRegistry {
    pub fn builtin() -> Self {
        Self { themes: SHIPPED.to_vec() }
    }

    pub fn shipped(name: &str) -> Option<&'static Arc<DeckhandTheme>> {
        SHIPPED.iter().find(|theme| theme.name == name)
    }

    pub fn themes(&self) -> &[Arc<DeckhandTheme>] {
        &self.themes
    }

    /// The name a look goes by now: Standard and Deckhand took the place of two, which saved
    /// preferences and the core still have.
    pub fn current_name(name: &str) -> &str {
        match name {
            "graphite" => "standard",
            "study06" => "deckhand",
            name => name,
        }
    }

    /// A look by its wire name, a former one too.
    pub fn get(&self, name: &str) -> Option<&Arc<DeckhandTheme>> {
        let name = Self::current_name(name);
        self.themes.iter().find(|theme| theme.name == name)
    }

    /// Adds a look, or replaces the one with its name. A file that is not valid changes nothing,
    /// so a broken edit keeps the last good look.
    pub fn load(&mut self, source: &str) -> Result<Arc<DeckhandTheme>, serde_json::Error> {
        let theme = Arc::new(DeckhandTheme::from_json(source)?);
        match self.themes.iter_mut().find(|t| t.name == theme.name) {
            Some(slot) => *slot = theme.clone(),
            None => self.themes.push(theme.clone()),
        }
        Ok(theme)
    }
}

/// Puts a look on screen: the kit's tokens and every `gpui_component` control, in all windows.
/// An unknown name shows the default look.
pub fn apply_theme(name: &str, appearance: ThemeAppearance, cx: &mut App) {
    let registry = cx.global::<ThemeRegistry>();
    let theme = registry.get(name).or_else(|| ThemeRegistry::shipped(DEFAULT_THEME)).expect("the default look is always registered").clone();
    apply_resolved(theme, appearance, cx);
}

/// A host-verified look, without making it addressable through a generic setting.
pub fn apply_resolved(theme: Arc<DeckhandTheme>, appearance: ThemeAppearance, cx: &mut App) {
    let preferences = cx.try_global::<ActiveTheme>().map(|now| now.preferences).unwrap_or_default();
    show(theme, appearance, preferences, cx);
}

/// Changes what the user set beside the look, on screen too.
pub fn set_preferences(change: impl FnOnce(&mut Preferences), cx: &mut App) {
    let ActiveTheme { theme, appearance, preferences: was, .. } = cx.kit().clone();
    let mut now = was;
    change(&mut now);
    if now != was {
        show(theme, appearance, now, cx);
    }
}

fn show(theme: Arc<DeckhandTheme>, appearance: ThemeAppearance, preferences: Preferences, cx: &mut App) {
    let typography = preferences.typography(&theme, cx.text_system());
    let (dark, light) = (theme.component_config(ThemeAppearance::Dark, &typography), theme.component_config(ThemeAppearance::Light, &typography));
    let within = Rc::new(Area::ALL.map(|area| theme.palette(appearance).within(area)));
    cx.set_global(ActiveTheme { theme, appearance, preferences, typography, area: Rc::default(), within });
    cx.set_reduce_motion(preferences.reduce_motion || preferences.system_reduces_motion); // every animation asks this, a terminal's shine too
    Theme::update(cx, |component| {
        component.dark_theme = Rc::new(dark);
        component.light_theme = Rc::new(light);
    });
    let mode = match appearance {
        ThemeAppearance::Dark => ThemeMode::Dark,
        ThemeAppearance::Light => ThemeMode::Light,
    };
    Theme::change(mode, None, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_looks_ship_in_order_and_legacy_names_resolve() {
        let registry = ThemeRegistry::builtin();
        let names: Vec<_> = registry.themes().iter().map(|t| t.name.to_string()).collect();
        assert_eq!(names, ["standard", "deckhand", "ghostty", "warm"]);
        assert_eq!(registry.get("graphite").unwrap().name, "standard");
        assert_eq!(registry.get("study06").unwrap().name, "deckhand");
        assert!(registry.get("nope").is_none());
    }

    #[test]
    fn surfaces_are_opaque_and_state_layers_are_not() {
        for theme in ThemeRegistry::builtin().themes() {
            for appearance in ThemeAppearance::ALL {
                let bg = &theme.palette(appearance).bg;
                assert!([bg.base, bg.panel, bg.elevated, bg.subtle, bg.input].iter().all(|c| c.alpha() == 255));
                assert!([bg.hover, bg.active, bg.selected, bg.overlay].iter().all(|c| c.alpha() < 255));
            }
        }
    }

    #[test]
    fn a_broken_file_is_refused_and_keeps_the_last_good_look() {
        let mut registry = ThemeRegistry::builtin();
        let good = BUILTIN[0].replace("\"label\": \"Standard\"", "\"label\": \"Mine\"");
        registry.load(&good).unwrap();
        assert_eq!((registry.themes().len(), registry.get("standard").unwrap().label.as_ref()), (4, "Mine"));
        assert_eq!(ThemeRegistry::shipped("standard").unwrap().label.as_ref(), "Standard");
        for bad in [good.replace("\"panel\"", "\"pannel\""), good.replace("#141415", "#14141"), good.replace("#141415", "red"), "{".into()] {
            assert!(registry.load(&bad).is_err());
            assert_eq!(registry.get("standard").unwrap().label.as_ref(), "Mine");
        }
        registry.load(&good.replace("\"name\": \"standard\"", "\"name\": \"mine\"")).unwrap();
        assert_eq!(registry.themes().len(), 5);
    }

    #[test]
    fn a_translucent_ground_is_refused_and_keeps_the_last_good_look() {
        let mut registry = ThemeRegistry::builtin();
        let source = BUILTIN[1];
        let last_good = registry.get("deckhand").unwrap().clone();

        // Every ground, in both appearances.
        let grounds = ["bg.base", "bg.panel", "bg.elevated", "bg.subtle", "bg.input", "accent.primary", "accent.hover", "accent.active"];
        let fills = ["status.danger_solid", "status.danger_solid_hover", "status.danger_solid_active", "terminal.bg"];
        for appearance in ThemeAppearance::ALL {
            for token in grounds.into_iter().chain(fills) {
                let mut theme: Value = serde_json::from_str(source).unwrap();
                let (section, name) = token.split_once('.').unwrap();
                theme[appearance.name()][section][name] = "#26303c80".into();
                let error = registry.load(&theme.to_string()).unwrap_err().to_string();
                assert_eq!(error, format!("{}: {token} must be opaque, not #26303c80", appearance.name()));
                assert!(Arc::ptr_eq(registry.get("deckhand").unwrap(), &last_good));
            }
        }
        assert_eq!(registry.themes().len(), 4);
    }

    /// A palette built by hand skips the file's checks. Bridging it must still not panic.
    #[test]
    fn a_translucent_palette_does_not_panic() {
        let mut theme = DeckhandTheme::from_json(BUILTIN[1]).unwrap();
        theme.dark.bg.subtle = "#26303c80".parse().unwrap();
        theme.component_config(ThemeAppearance::Dark, &theme.typography);
        assert!(contrast::audit(&theme.dark).unwrap_err().contains("bg.subtle"));
    }

    /// A user's look from before the areas had colours still loads: its areas are in its own accent.
    #[test]
    fn a_look_without_areas_has_them_in_its_own_accent() {
        let mut source: Value = serde_json::from_str(BUILTIN[1]).unwrap();
        for appearance in ThemeAppearance::ALL {
            source[appearance.name()].as_object_mut().unwrap().remove("area");
        }
        let theme = DeckhandTheme::from_json(&source.to_string()).unwrap();
        assert_eq!(theme.dark.within(Area::Atlas), theme.dark);
        for theme in ThemeRegistry::builtin().themes() {
            for appearance in ThemeAppearance::ALL {
                let palette = theme.palette(appearance);
                let [atlas, dock] = Area::ALL.map(|area| palette.within(area).accent.primary);
                assert!(atlas != dock && atlas != palette.accent.primary && dock != palette.accent.primary, "{}", theme.name);
            }
        }
    }

    /// In an area the kit's accent is the area's, and outside again it is not.
    #[test]
    fn an_area_is_entered_and_left() {
        let mut cx = gpui_kit::HeadlessAppContext::new(Arc::new(gpui_kit::NoopTextSystem::new()));
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            for appearance in ThemeAppearance::ALL {
                apply_theme("warm", appearance, cx);
                let now = |cx: &App| (cx.kit().palette().accent.primary, cx.kit().area().map(|own| own.band));
                let own = cx.kit().theme.palette(appearance).clone();
                let inside = |area| own.area(area).map(|own| (own.accent, Some(own.band))).unwrap();
                assert_eq!(now(cx), (own.accent.primary, None));
                assert_eq!(enter_area(Some(Area::Atlas), cx), None);
                assert_eq!(now(cx), inside(Area::Atlas));
                assert_eq!(enter_area(Some(Area::Dock), cx), Some(Area::Atlas));
                assert_eq!(now(cx), inside(Area::Dock));
                assert_eq!(enter_area(None, cx), Some(Area::Dock));
                assert_eq!(now(cx), (own.accent.primary, None));
            }
        });
    }

    #[test]
    fn colours_round_trip() {
        for hex in ["#010203", "#01020304", "#ffffff"] {
            assert_eq!(hex.parse::<Color>().unwrap().to_string(), hex);
        }
        assert!("#12é45".parse::<Color>().is_err());
    }

    #[test]
    fn the_users_sizes_and_motion_stay_over_every_look() {
        let mut cx = gpui_kit::HeadlessAppContext::new(Arc::new(gpui_kit::NoopTextSystem::new()));
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
            for name in ["standard", "deckhand", "ghostty", "warm"] {
                apply_theme(name, ThemeAppearance::Dark, cx);
                for (size, body, small, least) in [("small", 12., 11., 11.), ("medium", 13., 11., 11.), ("default", 14., 12., 11.), ("large", 15., 13., 12.)] {
                    set_preferences(|p| p.text_size = TextSize::from_name(size), cx);
                    let t = cx.kit().typography();
                    assert_eq!((t.md, t.sm, t.xs), (body, small, least), "{name} {size}");
                    assert!(t.md < t.lg && t.lg < t.xl && t.mono == 14., "{name} {size}: {t:?}");
                }
            }
            set_preferences(|p| (p.code_size, p.reduce_motion) = (17., true), cx);
            apply_theme("warm", ThemeAppearance::Light, cx);
            assert_eq!((cx.kit().typography().mono, cx.kit().typography().md, cx.reduce_motion()), (17., 15., true));
            assert_eq!(Theme::global(cx).mono_font_size, px(17.), "the editors'");
            set_preferences(|p| (p.reduce_motion, p.system_reduces_motion) = (false, true), cx);
            assert!(cx.reduce_motion(), "either asks for it");
            set_preferences(|p| *p = Preferences::default(), cx);
            assert_eq!((Theme::global(cx).mono_font_size, cx.reduce_motion()), (px(14.), false));
        });
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn code_is_never_drawn_in_a_font_that_is_missing_or_proportional() {
        use gpui_kit::{FontStyle, FontWeight};
        let text = TextSystem::new(Arc::new(gpui_platform_apple::AppleTextSystem::new()));
        let width = |id, ch| f32::from(text.layout_width(id, px(14.), ch));
        assert_eq!(installed_mono("Menlo", &text), "Menlo", "one that is there");
        for wanted in ["No Such Mono", "Helvetica", ".SystemUIFont", "JetBrains Mono"] {
            let family = installed_mono(wanted, &text);
            assert!(!["No Such Mono", "Helvetica", ".SystemUIFont"].contains(&family.as_ref()), "{wanted}: {family}");
            let face = |weight, style| text.resolve_font(&gpui_kit::Font { weight, style, ..font(family.clone()) });
            let faces =
                [face(FontWeight::NORMAL, FontStyle::Normal), face(FontWeight::BOLD, FontStyle::Normal), face(FontWeight::NORMAL, FontStyle::Italic), face(FontWeight::BOLD, FontStyle::Italic)];
            for (i, id) in faces.into_iter().enumerate() {
                assert!(!faces[..i].contains(&id), "{family}: face {i} is another's");
                assert!((width(id, 'i') - width(id, 'M')).abs() < 0.5, "{family}: face {i}");
            }
        }
    }

    /// The component layer ignores theme keys it does not know, so a misspelt one would silently
    /// fall back to a colour nobody checked.
    #[test]
    fn every_bridged_key_reaches_the_component_theme() {
        for theme in ThemeRegistry::builtin().themes() {
            for appearance in ThemeAppearance::ALL {
                let config = serde_json::to_value(theme.component_config(appearance, &theme.typography)).unwrap();
                for (key, value) in theme.component_colors(appearance).as_object().unwrap() {
                    assert_eq!(&config["colors"][key], value, "colors.{key}");
                }
                for (key, value) in theme.component_highlight(appearance)["syntax"].as_object().unwrap() {
                    assert!(config["highlight"]["syntax"][key].is_object(), "syntax.{key} {value}");
                }
            }
        }
    }
}
