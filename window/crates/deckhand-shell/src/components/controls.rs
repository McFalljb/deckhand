//! Tier 1: layout with the theme's spacing, text, and controls.

use deckhand_kit::{
    Badge, BrandMark, BrandMarkSize, Button, ButtonVariant, Checkbox, CodeEditor, Divider, EmptyState, HighlightedText, IconButton, Input, Kbd, KeyValueRow, KitThemeExt as _, ScrollArea, SearchInput,
    SectionHeader, SegmentedControl, Select, StatusPill, Switch, Tabs, TextArea, Tooltip, fuzzy_match,
};
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, TestSupportExt as _,
    component::{
        Disableable as _, Sizable as _, h_flex,
        input::{EditorState, InputState, MoveDown, MoveUp, TextareaState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use gpui_shell::{ComponentCallbackArgument, ComponentDescriptor, MethodDescriptor, anyhow};

use super::{
    states::{DrawnSelect, SelectSlot},
    *,
};

const ALIGN: &[&str] = &["start", "center", "end", "stretch", "baseline"];
const JUSTIFY: &[&str] = &["start", "center", "end", "between"];
const WEIGHTS: &[&str] = &["normal", "medium", "semibold"];
const BRAND_SIZES: &[&str] = &["sm", "md", "lg", "xl"];

/// A screen reader's name, unless what is visible says it.
fn aria_label() -> MethodDescriptor {
    method("label", "What a screen reader calls it. An input without one uses its placeholder.", vec![text("label")])
}

fn stacks() -> Vec<MethodDescriptor> {
    vec![switch("mono", "Sets the value in the code font."), switch("stacked", "Puts the name over the value: for a narrow column.")]
}

fn size() -> MethodDescriptor {
    method("size", "Its height: 24, 28 (`md`, as it comes) or 34 px.", vec![one_of("size", SIZES)])
}

pub(super) fn spacing_methods() -> Vec<MethodDescriptor> {
    vec![
        method("spacing", "The gap between its children.", vec![one_of("space", SPACES)]),
        method("inset", "The space inside its edges: all four, or left and right, then top and bottom.", vec![one_of("space", SPACES), optional(one_of("vertical", SPACES))]),
        method("align", "How its children sit across it.", vec![one_of("align", ALIGN)]),
        method("justify", "How its children share its length.", vec![one_of("justify", JUSTIFY)]),
    ]
}

/// The layout methods, over a box that may have a spacing and an inset of its own.
pub(super) fn spaced(built: &Said, mut this: Div, cx: &App) -> Div {
    if let Some(name) = built.text("spacing") {
        this = this.gap(space(&name, cx));
    }
    if let Some(call) = built.call("inset") {
        let x = as_text(given(call, 0)).unwrap_or_default();
        let y = as_text(given(call, 1)).unwrap_or(x.clone());
        this = this.px(space(&x, cx)).py(space(&y, cx));
    }
    this = match built.text("align").as_deref() {
        Some("start") => this.items_start(),
        Some("center") => this.items_center(),
        Some("end") => this.items_end(),
        Some("stretch") => this.items_stretch(),
        Some("baseline") => this.items_baseline(),
        _ => this,
    };
    match built.text("justify").as_deref() {
        Some("start") => this.justify_start(),
        Some("center") => this.justify_center(),
        Some("end") => this.justify_end(),
        Some("between") => this.justify_between(),
        _ => this,
    }
}

pub(super) fn boxed(mut built: Built, make: impl FnOnce(&Said, &App) -> Div) -> anyhow::Result<AnyElement> {
    let this = built.themed(|said, cx| spaced(said, make(said, cx), cx))?;
    built.finish(this)
}

fn button(this: Button, built: Built) -> anyhow::Result<AnyElement> {
    let this = dressed(this, &built);
    built.finish_in_box(this)
}

fn dressed(mut this: Button, built: &Built) -> Button {
    if let Some(label) = built.text("label") {
        this = this.label(label);
    }
    if let Some(name) = built.text("icon") {
        this = if name == "pi" { this.pi_mark() } else { this.icon(icon(&name)) };
    }
    if let Some(tooltip) = built.text("tooltip") {
        this = this.tooltip(tooltip);
    }
    if let Some(variant) = built.text("variant") {
        this = this.variant(match variant.as_str() {
            "primary" => ButtonVariant::Primary,
            "ghost" => ButtonVariant::Ghost,
            "danger" => ButtonVariant::Danger,
            "subtle" => ButtonVariant::Subtle,
            _ => ButtonVariant::Secondary,
        });
    }
    this = this.size(control_size(built.text("size"))).disabled(built.request.disabled()).selected(built.request.selected()).loading(built.on("loading"));
    if let Some(click) = built.request.on_click() {
        this = this.on_click(move |event, window, cx| click.invoke(event, window, cx));
    }
    this
}

fn button_methods(own: Vec<MethodDescriptor>, for_mods: bool) -> Vec<MethodDescriptor> {
    let tooltip = (!for_mods).then(|| method("tooltip", "What pointing at it shows.", vec![text("text")]));
    let shared = [
        method("variant", "How much it stands out: `primary` is the one action a surface is for, `danger` destroys something.", vec![one_of("variant", VARIANTS)]),
        size(),
        disabled(),
        selected(),
        switch("loading", "Shows that its work is running, and takes no click."),
        on_click(),
    ];
    own.into_iter().chain(tooltip).chain(shared).collect()
}

/// A line of text in the theme's sizes and inks.
fn text_methods() -> Vec<MethodDescriptor> {
    vec![
        method("size", "`md` is what a panel is written in.", vec![one_of("size", TEXT_SIZES)]),
        method("ink", "Its colour by meaning.", vec![one_of("ink", INKS)]),
        method("weight", "Its weight.", vec![one_of("weight", WEIGHTS)]),
        switch("mono", "Sets it in the code font: paths, ids, hashes."),
        switch("wrap", "Lets it take more than one line. Without it, what does not fit is cut with an ellipsis."),
    ]
}

fn styled_text(said: &Said, cx: &App) -> Div {
    let mut this = div().min_w_0().text_size(text_size(&said.text("size").unwrap_or("md".into()), cx)).text_color(ink(&said.text("ink").unwrap_or("primary".into()), cx).hsla());
    this = match said.text("weight").as_deref() {
        Some("medium") => this.font_weight(FontWeight::MEDIUM),
        Some("semibold") => this.font_weight(FontWeight::SEMIBOLD),
        _ => this,
    };
    this.when(said.on("mono"), |this| this.font_family(cx.kit().typography().mono_family.clone())).when(!said.on("wrap"), |this| this.truncate()).child(deckhand_kit::read(said.arg_text(0)))
}

/// `label`, `size` and `disabled` of a field.
fn field_methods(own: Vec<MethodDescriptor>) -> Vec<MethodDescriptor> {
    own.into_iter().chain([aria_label(), size(), disabled()]).collect()
}

fn input(mut this: Input, mut built: Built) -> anyhow::Result<AnyElement> {
    if let Some(label) = built.text("label") {
        this = this.accessibility_label(label);
    }
    if let Some(prefix) = built.element("prefix")? {
        this = this.prefix(prefix);
    }
    if built.call("clearable").is_some() {
        this = this.clearable(built.on("clearable"));
    }
    this = this.size(control_size(built.text("size"))).disabled(built.request.disabled()).invalid(built.on("invalid"));
    let Some(step) = built.handler("on_step")? else { return built.finish_in_box(this) };
    let (up, down) = (step.clone(), step);
    let arrows = div()
        .capture_action(move |_: &MoveUp, window, cx| {
            cx.stop_propagation();
            up.call(&[ComponentCallbackArgument::Number(-1.)], window, cx);
        })
        .capture_action(move |_: &MoveDown, window, cx| {
            cx.stop_propagation();
            down.call(&[ComponentCallbackArgument::Number(1.)], window, cx);
        });
    built.finish(arrows.child(this))
}

fn input_methods() -> Vec<MethodDescriptor> {
    field_methods(vec![
        method("prefix", "Something at its start: an icon.", vec![element("element")]),
        switch("clearable", "Shows a button that empties it."),
        switch("invalid", "Outlines it as holding a value that cannot be saved. Say why beside it."),
        handler("on_step", "(by: number, cx: Context) => void", "Takes ↑ (-1) and ↓ (1): of the list the field is for."),
    ])
}

fn tabs(mut this: Tabs, built: Built) -> anyhow::Result<AnyElement> {
    this = this.selected(built.number("index").unwrap_or_default().max(0.) as usize);
    if let Some(handler) = built.handler("on_select")? {
        this = this.on_select(move |index, window, cx| handler.call(&[ComponentCallbackArgument::Number(*index as f64)], window, cx));
    }
    built.finish_in_box(this)
}

fn tabs_methods() -> Vec<MethodDescriptor> {
    vec![method("index", "The chosen one, from 0.", vec![number("index")]), handler("on_select", "(index: number, cx: Context) => void", "Runs when another one is chosen.")]
}

fn toggle_methods() -> Vec<MethodDescriptor> {
    vec![
        switch("checked", "Whether it is on."),
        method("label", "The words beside it, which switch it too.", vec![text("label")]),
        disabled(),
        handler("on_change", "(on: boolean, cx: Context) => void", "Runs when the user switches it. It shows the new value once `checked` says so."),
    ]
}

const ICON_BUTTON: &str = "A button that is only an icon. `label` is its tooltip and what a screen reader says.";

fn icon_button() -> ComponentDescriptor {
    component("IconButton", ICON_BUTTON, vec![text("id"), text("icon"), text("label")], button_methods(vec![], false), |built| {
        button(IconButton::new(built.arg_text(0), icon(&built.arg_text(1)), built.arg_text(2)), built)
    })
}

/// The kit's has a tooltip whatever is said, so a mod gets a button in a box that has the name.
fn icon_button_without_tooltip() -> ComponentDescriptor {
    component("IconButton", ICON_BUTTON, vec![text("id"), text("icon"), text("label")], button_methods(vec![], true), |built| {
        let (id, label) = (built.arg_text(0), built.arg_text(2));
        let this = dressed(Button::new(id.clone()).ghost().icon(icon(&built.arg_text(1))), &built);
        built.finish(div().id(id).role(gpui_kit::Role::Group).aria_label(label).child(this))
    })
}

/// `for_mods`: only what stays in the place it is given. A dropdown's list and a tooltip are drawn over
/// the window, where a [`crate::surface::Marked`] does not clip them; a code editor's find has tooltips
/// and the menus of its fields.
pub(super) fn all(for_mods: bool) -> Vec<ComponentDescriptor> {
    let mut all = vec![
        component("Stack", "Children in a column, with the theme's spacing.", vec![], spacing_methods(), |built| boxed(built, |_, _| v_flex())),
        component(
            "Row",
            "Children in a row, with the theme's spacing. With `on_click` it is a row of a list: it lights up under the pointer, and `selected` marks the chosen one.",
            vec![],
            spacing_methods().into_iter().chain([method("id", "An identifier for this row.", vec![text("id")]), aria_label(), selected(), disabled(), on_click()]).collect(),
            |mut built| {
                let click = built.request.on_click();
                if click.is_none() {
                    return boxed(built, |_, _| h_flex());
                }
                let (id, selected, disabled) = (built.request.element_id().clone(), built.request.selected(), built.request.disabled());
                let this = built.themed(|said, cx| {
                    let (bg, radius) = (cx.kit().palette().bg.clone(), cx.kit().radius_sm());
                    spaced(said, h_flex().rounded(radius), cx)
                        .id(id)
                        .role(gpui_kit::Role::Button)
                        // Like a Button, a clickable row owns the press, not the title bar behind it.
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| window.prevent_default())
                        .aria_selected(selected)
                        .when_some(said.text("label"), |this, label| this.aria_label(label))
                        .map(|this| match (disabled, selected) {
                            (true, _) => this.opacity(0.5),
                            (_, true) => this.relative().bg(bg.selected.hsla()).child(deckhand_kit::selection_mark(cx)),
                            _ => this.hover(|style| style.bg(bg.hover.hsla())).active(|style| style.bg(bg.active.hsla())),
                        })
                        .when(!disabled, |this| this.cursor_pointer().when_some(click, |this, click| this.on_click(move |event, window, cx| click.invoke(event, window, cx))))
                })?;
                if deckhand_kit::scripted() { built.finish(this.test_support()) } else { built.finish(this) }
            },
        ),
        component("Card", "A raised box for one thing: a column with a border.", vec![], spacing_methods(), |built| {
            boxed(built, |_, cx| {
                let (p, s) = (cx.kit().palette(), cx.kit().spacing());
                v_flex().p(px(s.md)).gap(px(s.sm)).rounded(cx.kit().radius_md()).border_1().border_color(p.border.default.hsla()).bg(p.bg.elevated.hsla())
            })
        }),
        component(
            "Section",
            "A titled group in a panel.",
            vec![text("title")],
            vec![
                method("count", "How many things are in it.", vec![number("count")]),
                method("action", "A small button at the end of the title's line. More than one is allowed.", vec![element("element")]),
                method("spacing", "The gap between its children.", vec![one_of("space", SPACES)]),
            ],
            |mut built| {
                let header = section_header(&mut built)?;
                boxed(built, |_, cx| v_flex().w_full().gap(px(cx.kit().spacing().xs)).child(header))
            },
        ),
        component(
            "Panel",
            "A whole panel's ground: a full-size column in the panel colour and text.",
            vec![],
            spacing_methods()
                .into_iter()
                .chain([method("frame", "Round a sidebar or work pane against its divider, without taking space from its contents.", vec![one_of("surface", &["sidebar", "work"])])])
                .collect(),
            |mut built| {
                let mut panel = built.themed(|said, cx| {
                    let kit = cx.kit();
                    let (p, t) = (kit.palette(), kit.typography());
                    let frame = said.text("frame");
                    let ground = if frame.as_deref() == Some("work") { p.bg.base } else { p.bg.panel };
                    spaced(said, v_flex().size_full().min_h_0().bg(ground.hsla()).text_color(p.text.primary.hsla()).text_size(px(t.md)), cx)
                        .when(frame.is_some(), |panel| panel.rounded(kit.radius_md()).overflow_hidden())
                })?;
                // Split panes share a continuous ground under their corners and divider grips.
                if built.text("frame").as_deref() == Some("sidebar") {
                    panel = panel.children(built.request.take_children()?);
                    let line = built.themed(|_, cx| cx.kit().palette().border.subtle.hsla())?;
                    return built.finish(div().size_full().min_h_0().min_w_0().bg(line).child(panel));
                }
                built.finish(panel)
            },
        ),
        component("Text", "One line of text.", vec![text("text")], text_methods(), |mut built| {
            let this = built.themed(styled_text)?;
            built.finish(this)
        }),
        component("HighlightedText", "A line of text with the parts a search matched in the accent ink.", vec![text("text"), text("query")], vec![], |built| {
            let (text, query) = (built.arg_text(0), built.arg_text(1));
            let spans = fuzzy_match(&query, &text).map(|found| found.spans).unwrap_or_default();
            built.finish_in_box(HighlightedText::new(text, spans))
        }),
        component(
            "Button",
            "A button. Say what it does with a verb: \"Create job\".",
            vec![text("id")],
            button_methods(vec![method("label", "Its words.", vec![text("label")]), method("icon", "An icon before the words, by its file's name in `assets/icons`.", vec![text("name")])], for_mods),
            |built| button(Button::new(built.arg_text(0)), built),
        ),
        if for_mods { icon_button_without_tooltip() } else { icon_button() },
        component("Badge", "A count or a word, tinted.", vec![text("text")], vec![method("tone", "Its colour by meaning.", vec![one_of("tone", TONES)])], |built| {
            let this = Badge::new(built.arg_text(0)).tone(tone(&built.text("tone").unwrap_or_default()));
            built.finish_in_box(this)
        }),
        component("StatusPill", "A state: a coloured dot and its word.", vec![one_of("tone", TONES), text("text")], vec![], |built| {
            let this = StatusPill::new(tone(&built.arg_text(0)), built.arg_text(1));
            built.finish_in_box(this)
        }),
        component("Input", "A single-line field over an `InputState`.", vec![state("state", "InputState")], input_methods(), |built| {
            let state = built.state::<Entity<InputState>>(0)?;
            input(Input::new(&state), built)
        }),
        component("SearchInput", "An `Input` that filters what is under it.", vec![state("state", "InputState")], input_methods(), |built| {
            let state = built.state::<Entity<InputState>>(0)?;
            input(SearchInput::new(&state), built)
        }),
        component(
            "TextArea",
            "A field of several lines over a `TextAreaState`.",
            vec![state("state", "TextAreaState")],
            vec![aria_label(), disabled(), method("height", "Its height in pixels.", vec![number("pixels")])],
            |built| {
                let mut this = TextArea::new(&built.state::<Entity<TextareaState>>(0)?).disabled(built.request.disabled());
                if let Some(label) = built.text("label") {
                    this = this.accessibility_label(label);
                }
                if let Some(height) = built.number("height") {
                    this = this.height(px(height));
                }
                built.finish_in_box(this)
            },
        ),
        component(
            "CodeEditor",
            "A text edited as code over a `CodeEditorState`: colours by its language, line numbers, folding, find (⌘F), several carets (⌘D), and a toolbar with Wrap, Find and where the caret is.",
            vec![state("state", "CodeEditorState")],
            vec![
                aria_label(),
                disabled(),
                method("height", "Its height in pixels, the toolbar's included: 240 as it comes.", vec![number("pixels")]),
                switch("fill", "Takes the room there is, in place of a height."),
                switch("toolbar", "Whether it has its toolbar: it does, as it comes."),
            ],
            |built| {
                let mut this = CodeEditor::new(&built.state::<Entity<EditorState>>(0)?).disabled(built.request.disabled());
                if let Some(label) = built.text("label") {
                    this = this.accessibility_label(label);
                }
                if let Some(height) = built.number("height") {
                    this = this.height(px(height));
                }
                if built.call("toolbar").is_some() {
                    this = this.toolbar(built.on("toolbar"));
                }
                if built.on("fill") {
                    return built.finish(div().flex_1().min_h_0().size_full().child(this.fill()));
                }
                built.finish_in_box(this)
            },
        ),
        component(
            "Select",
            "A dropdown over a `SelectState`.",
            vec![state("state", "SelectState")],
            field_methods(vec![
                method("placeholder", "What it says with nothing chosen.", vec![text("text")]),
                handler("on_change", "(value: string, cx: Context) => void", "Runs when the user chooses an option."),
            ]),
            |built| {
                let slot = built.state::<SelectSlot>(0)?;
                slot.on_change.replace(built.handler("on_change")?);
                let mut this = Select::new(&slot.state).size(control_size(built.text("size"))).disabled(built.request.disabled());
                if let Some(label) = built.text("label") {
                    this = this.accessibility_label(label);
                }
                if let Some(placeholder) = built.text("placeholder") {
                    this = this.placeholder(placeholder);
                }
                built.finish_in_box(DrawnSelect { slot, select: this })
            },
        ),
        component("Switch", "A setting that applies at once.", vec![text("id")], toggle_methods(), |mut built| {
            let mut this = Switch::new(built.arg_text(0)).checked(built.on("checked")).disabled(built.request.disabled());
            if let Some(own) = built.themed(|_, cx| cx.kit().area().map(|own| own.accent.hsla()))? {
                this = this.color(own);
            }
            if let Some(label) = built.text("label") {
                this = this.label(label);
            }
            if let Some(handler) = built.handler("on_change")? {
                this = this.on_click(move |on, window, cx| handler.call(&[ComponentCallbackArgument::Boolean(*on)], window, cx));
            }
            built.finish_in_box(this)
        }),
        component("Checkbox", "One of several things to include.", vec![text("id")], toggle_methods(), |built| {
            let mut this = Checkbox::new(built.arg_text(0)).checked(built.on("checked")).disabled(built.request.disabled());
            if let Some(label) = built.text("label") {
                this = this.label(label);
            }
            if let Some(handler) = built.handler("on_change")? {
                this = this.on_click(move |on, window, cx| handler.call(&[ComponentCallbackArgument::Boolean(*on)], window, cx));
            }
            built.finish_in_box(this)
        }),
        component("Tabs", "One of a few views of the same place.", vec![text("id"), texts("labels")], tabs_methods(), |built| tabs(Tabs::new(built.arg_text(0), as_texts(built.arg(1))), built)),
        component("SegmentedControl", "A mode switch: `Tabs` in one track, for two to four short words.", vec![text("id"), texts("labels")], tabs_methods(), |built| {
            tabs(SegmentedControl::new(built.arg_text(0), as_texts(built.arg(1))), built)
        }),
        component("Kbd", "A shortcut as this system writes it, from `keys.json`'s spelling: `shift-cmd-n`.", vec![text("keys")], vec![], |built| {
            let this = Kbd::new(built.arg_text(0));
            built.finish_in_box(this)
        }),
        component(
            "Icon",
            "An icon by its file's name in `assets/icons` (Deckhand's own), or a Lucide name.",
            vec![text("name")],
            vec![method("size", "12, 16 (`md`, as it comes) or 24 px.", vec![one_of("size", SIZES)]), method("ink", "Its colour by meaning.", vec![one_of("ink", INKS)])],
            |mut built| {
                let this = built.themed(|said, cx| {
                    use gpui_kit::component::Size;
                    let size = match said.text("size").as_deref() {
                        Some("sm") => Size::XSmall,
                        Some("lg") => Size::Large,
                        _ => Size::Small,
                    };
                    let name = said.arg_text(0);
                    if name == "pi" {
                        return deckhand_kit::pi_mark(size).into_any_element();
                    }
                    icon(&name).text_color(ink(&said.text("ink").unwrap_or("secondary".into()), cx).hsla()).with_size(size).into_any_element()
                })?;
                built.finish_in_box(this)
            },
        ),
        component(
            "Divider",
            "A hairline between groups.",
            vec![],
            vec![switch("vertical", "Between things in a row."), switch("accent", "The line that marks what is in front, beside or under it: two pixels, in the accent.")],
            |built| {
                let this = if built.on("vertical") { Divider::vertical() } else { Divider::horizontal() };
                let this = if built.on("accent") { this.accent() } else { this };
                if built.on("vertical") {
                    // as high as its row, whatever the row does with its other children
                    return built.finish(div().flex().flex_none().self_stretch().child(this));
                }
                built.finish_in_box(this)
            },
        ),
        component("EmptyState", "What a place shows when it has nothing: what belongs here, and the way to add it.", vec![text("title")], empty_state_methods(), |mut built| {
            let this = empty_state(&mut built)?;
            built.finish(div().size_full().child(this))
        }),
        component(
            "ScrollArea",
            "Children in a column that scrolls, filling the space there is.",
            vec![text("id")],
            vec![method("reveal", "Brings this child (from 0; -1 for none) into view when it is another one than before: the chosen row of a list.", vec![number("child")])],
            |mut built| {
                let shown = built.number("reveal").filter(|child| *child >= 0.).map(|child| child as usize);
                let this = ScrollArea::new(built.arg_text(0)).reveal(shown).children(built.request.take_children()?);
                built.finish(div().flex_1().min_h_0().size_full().child(this))
            },
        ),
        component("Tooltip", "What pointing at its children shows.", vec![text("text")], vec![method("id", "An identifier for this tooltip.", vec![text("id")])], |built| {
            let (text, id) = (built.arg_text(0), built.request.element_id().clone());
            built.finish(div().id(id).tooltip(move |window, cx| {
                let text = text.clone();
                Tooltip::element(move |_, _| deckhand_kit::read(text.clone())).build(window, cx)
            }))
        }),
        component("KeyValueRow", "A fact: its name, then its value.", vec![text("key"), text("value")], stacks(), |built| {
            let this = KeyValueRow::new(built.arg_text(0), deckhand_kit::read(built.arg_text(1)));
            let this = if built.on("mono") { this.mono() } else { this };
            let this = if built.on("stacked") { this.stacked() } else { this };
            built.finish_in_box(this)
        }),
        component("BrandMark", "Skipper, Deckhand's mark, in full colour.", vec![], vec![method("size", "18 (`sm`, as it comes), 24, 48 or 64 px.", vec![one_of("size", BRAND_SIZES)])], |built| {
            let this = BrandMark::new().size(match built.text("size").as_deref() {
                Some("md") => BrandMarkSize::Md,
                Some("lg") => BrandMarkSize::Lg,
                Some("xl") => BrandMarkSize::Xl,
                _ => BrandMarkSize::Sm,
            });
            built.finish(div().flex_none().child(this))
        }),
    ];
    if for_mods {
        all.retain(|one| !matches!(one.name(), "CodeEditor" | "Select" | "Tooltip"));
    }
    all
}

pub(super) fn section_header(built: &mut Built) -> anyhow::Result<SectionHeader> {
    let mut this = SectionHeader::new(built.arg_text(0));
    if let Some(count) = built.number("count") {
        this = this.count(count.max(0.) as usize);
    }
    for action in built.elements("action")? {
        this = this.action(action);
    }
    Ok(this)
}

fn empty_state_methods() -> Vec<MethodDescriptor> {
    vec![
        method("icon", "An icon above the title, by name.", vec![text("name")]),
        method("description", "What belongs here.", vec![text("text")]),
        method("action", "The button that adds the first one.", vec![element("element")]),
    ]
}

fn empty_state(built: &mut Built) -> anyhow::Result<EmptyState> {
    let mut this = EmptyState::new(built.arg_text(0));
    if let Some(name) = built.text("icon") {
        this = this.icon(icon(&name));
    }
    if let Some(description) = built.text("description") {
        this = this.description(description);
    }
    if let Some(action) = built.element("action")? {
        this = this.action(action);
    }
    Ok(this)
}
