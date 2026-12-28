//! The steps of a script that are about panes and what is in them: the mouse in a terminal's cells, a
//! line between two panes, a window's size, links, text to click. What each means: the old window's header
//! (`git show 3968ede7:src/autotest.odin`).

use deckhand_terminal::{LinkTarget, TerminalView};
use gpui_kit::{ExternalPaths, FileDropEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, point, px, size};

use super::*;
use crate::autotest::split_path;

impl Desk<'_> {
    pub(super) fn pane_step(&mut self, verb: &str, rest: &str) -> HostStep {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let number = |text: &str| text.parse::<f32>().ok();
        match (verb, &args[..]) {
            ("mousecell", [what, col, row, how @ ..]) => match (number(col), number(row)) {
                (Some(col), Some(row)) => self.mousecell(what, (col, row), how),
                _ => HostStep::Failed(format!("mousecell: no cell {col} {row}")),
            },
            ("divider", ["pane", slot, "clicks", "2"]) => self.divider(slot, None),
            ("divider", ["pane", slot, by]) if number(by).is_some() => self.divider(slot, number(by)),
            ("resize", [w, h]) => match (number(w), number(h)) {
                (Some(w), Some(h)) => {
                    self.in_window(|window, _| window.resize(size(px(w), px(h))));
                    HostStep::Done
                }
                _ => HostStep::Failed(format!("resize: no size {w} {h}")),
            },
            ("clickmd", _) => self.click_text(rest),
            ("dragnode", _) => {
                let (from, to) = split_path(rest);
                let (to, how) = split_path(to);
                self.drag_node(from, to, how)
            }
            ("dropnode", _) => {
                let (to, paths) = split_path(rest);
                self.drop_files(to, paths)
            }
            _ => HostStep::Unknown,
        }
    }

    pub(super) fn pane_check(&mut self, verb: &str, rest: &str) -> Option<Result<String, String>> {
        let same = |got: String, want: &str| if got == want { Ok(got) } else { Err(format!("got {got:?}, want {want:?}")) };
        Some(match verb {
            "assert_pane_cols" => self.pane_cols(rest),
            "assert_pane_selection" => {
                let (slot, want) = rest.split_once(' ').unwrap_or((rest, ""));
                self.in_pane(slot, |terminal| terminal.selection_text()).and_then(|got| same(got, want))
            }
            "assert_link" => {
                self.request_frame(); // it is looked up as it is drawn
                self.in_pane("", |terminal| {
                    terminal.hovered_link().map_or("-".into(), |link| match &link.target {
                        LinkTarget::Url(url) => url.clone(),
                        LinkTarget::File(file) => file.path.display().to_string(),
                    })
                })
                .and_then(|got| same(got, rest))
            }
            "assert_opened" => same(self.app.update(self.cx, |app, _| app.machine().opened.clone()), rest),
            _ => return self.markdown_check(verb, rest),
        })
    }

    /// The terminal that pane SLOT shows; "": the one with the keyboard.
    fn terminal_of(&mut self, slot: &str) -> Result<Entity<TerminalView>, String> {
        let surfaces = self.app.read(self.cx).surfaces.clone().ok_or("the window shows no tabs yet")?;
        let tab = if slot.is_empty() { surfaces.read(self.cx).active_tab() } else { self.pane(slot)?["active_tab"].as_u64().unwrap_or(0) };
        surfaces.read(self.cx).terminal(tab).cloned().ok_or_else(|| format!("pane {slot:?} shows no terminal"))
    }

    fn in_pane<T>(&mut self, slot: &str, read: impl FnOnce(&TerminalView) -> T) -> Result<T, String> {
        Ok(read(self.terminal_of(slot)?.read(self.cx)))
    }

    /// The session's pane SLOT, as the core has it.
    fn pane(&mut self, slot: &str) -> Result<Value, String> {
        let state = self.state();
        let session = state["open_sessions"].as_array().into_iter().flatten().find(|s| s["id"] == state["current_session"]);
        let panes = session.and_then(|s| s["panes"].as_array()).into_iter().flatten();
        panes.into_iter().find(|p| slot.parse::<u64>().is_ok_and(|slot| p["slot"] == slot)).cloned().ok_or_else(|| format!("no pane {slot}"))
    }

    /// The program of the pane has the columns that fit in the place the core has for the pane.
    fn pane_cols(&mut self, slot: &str) -> Result<String, String> {
        self.request_frame();
        let width = self.pane(slot)?["rect"]["w"].as_f64().ok_or_else(|| format!("pane {slot} has no place"))?;
        let (cols, fits) = self.in_pane(slot, |t| (t.terminal().map(|t| t.cols()), t.cols_in(px(width as f32))))?;
        if cols.is_some() && cols == fits { Ok(format!("pane {slot}: {cols:?} columns")) } else { Err(format!("pane {slot} has {cols:?} columns, and its {width} points fit {fits:?}")) }
    }

    fn mousecell(&mut self, what: &str, (col, row): (f32, f32), how: &[&str]) -> HostStep {
        let slot = how.iter().find_map(|word| word.strip_prefix("pane=")).unwrap_or_default();
        self.request_frame();
        let at = match self.in_pane(slot, |terminal| terminal.cell_center(col, row)) {
            Ok(Some(at)) => at,
            Ok(None) => return HostStep::Missing(format!("pane {slot:?}: its terminal is not drawn yet")),
            Err(why) => return HostStep::Missing(why),
        };
        let modifiers = Modifiers { shift: how.contains(&"shift"), platform: how.contains(&"cmd"), control: how.contains(&"ctrl"), ..Modifiers::default() };
        // macOS says what is held before what the mouse does with it
        if self.in_window(|window, _| window.modifiers()) != Some(modifiers) {
            self.event(PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, ..Default::default() }));
        }
        // GPUI makes a ⌃-click a right click on a Mac (gpui_macos, handle_view_event)
        let (left, modifiers) = match modifiers.control && cfg!(target_os = "macos") {
            true => (MouseButton::Right, Modifiers { control: false, ..modifiers }),
            false => (MouseButton::Left, modifiers),
        };
        match what {
            "down" => self.press_at(at, left, modifiers, 1),
            "up" => self.release_at(at, left, modifiers, 1),
            "move" => self.move_to(at, Some(MouseButton::Left), modifiers),
            "hover" => self.move_to(at, None, modifiers),
            "click" | "rclick" => {
                let button = if what == "click" { left } else { MouseButton::Right };
                self.move_to(at, None, modifiers);
                self.press_at(at, button, modifiers, 1);
                self.release_at(at, button, modifiers, 1);
            }
            _ => return HostStep::Failed(format!("mousecell: no {what:?}")),
        }
        HostStep::Done
    }

    /// The line right of pane SLOT, or below it: pulled `by` points, or double-clicked.
    fn divider(&mut self, slot: &str, by: Option<f32>) -> HostStep {
        let pane = match self.pane(slot) {
            Ok(pane) => format!("pane-{}", pane["id"]),
            Err(why) => return HostStep::Missing(why),
        };
        let Some(shown) = self.nodes(&pane).into_iter().next() else { return HostStep::Missing(format!("pane {slot} is not laid out")) };
        let splits: Vec<_> = shown.path().iter().rev().map(ToString::to_string).filter(|id| id.starts_with("split-")).collect();
        // the innermost split with the pane on its first side
        let line = splits.iter().find_map(|split| {
            let line = self.nodes(&split.replacen("split-", "divider-", 1)).into_iter().next()?;
            let (at, pane) = (line.bounds().center(), shown.bounds());
            (at.x >= pane.right() || at.y >= pane.bottom()).then_some(line.bounds())
        });
        let Some(line) = line else { return HostStep::Missing(format!("no line after pane {slot}")) };
        let (from, none) = (line.center(), Modifiers::default());
        self.move_to(from, None, none);
        let Some(by) = by else {
            for count in 1..=2 {
                self.press_at(from, MouseButton::Left, none, count);
                self.release_at(from, MouseButton::Left, none, count);
            }
            return HostStep::Done;
        };
        let to = |part: f32| if line.size.width < line.size.height { from + point(px(by * part), px(0.0)) } else { from + point(px(0.0), px(by * part)) };
        self.press_at(from, MouseButton::Left, none, 1);
        for step in 1..=8 {
            self.request_frame();
            self.move_to(to(step as f32 / 8.0), Some(MouseButton::Left), none);
        }
        self.request_frame();
        self.release_at(to(1.0), MouseButton::Left, none, 1);
        HostStep::Done
    }

    /// The middle of the first text on screen that has TEXT in it.
    fn click_text(&mut self, text: &str) -> HostStep {
        // (in a preview, a text that can be read is a whole paragraph)
        let at = self.in_markdown(text);
        let at = at.or_else(|| self.in_drawn(|window| test_support::texts(window).iter().find(|t| t.visible() && t.text().contains(text)).map(|t| t.bounds().center())).flatten());
        let Some(at) = at else { return HostStep::Missing(format!("no {text:?} is drawn")) };
        let none = Modifiers::default();
        self.move_to(at, None, none);
        self.press_at(at, MouseButton::Left, none, 1);
        self.request_frame(); // a finger is slower than a frame, and the preview counts on it
        self.release_at(at, MouseButton::Left, none, 1);
        HostStep::Done
    }

    /// Drag to the middle or an edge of a visible node, independent of window size.
    fn drag_node(&mut self, from: &str, to: &str, how: &str) -> HostStep {
        let from = match self.node_point(from, 0) {
            Ok(from) => from.at,
            Err(why) => return HostStep::Missing(why),
        };
        let Some(target) = self.nodes(to).into_iter().next().filter(|node| node.visible()) else { return HostStep::Missing(format!("no visible {to}")) };
        let bounds = target.bounds();
        let mut to = bounds.center();
        match how {
            "left" => to.x -= bounds.size.width * 0.4,
            "right" => to.x += bounds.size.width * 0.4,
            "up" => to.y -= bounds.size.height * 0.4,
            "down" => to.y += bounds.size.height * 0.4,
            "" | "esc" => {}
            _ => return HostStep::Failed(format!("unknown dragnode target {how}")),
        }
        let none = Modifiers::default();
        self.move_to(from, None, none);
        self.press_at(from, MouseButton::Left, none, 1);
        for step in 1..=8 {
            self.request_frame();
            self.move_to(from + (to - from) * (step as f32 / 8.0), Some(MouseButton::Left), none);
        }
        self.request_frame();
        if how == "esc" {
            self.key(Keystroke::parse("escape").expect("a key"));
        }
        self.release_at(to, MouseButton::Left, none, 1);
        HostStep::Done
    }

    /// Files from the Finder, let go on the node. (Their paths have no spaces.)
    fn drop_files(&mut self, to: &str, paths: &str) -> HostStep {
        let position = match self.node_point(to, 0) {
            Ok(to) => to.at,
            Err(why) => return HostStep::Missing(why),
        };
        let paths = ExternalPaths(paths.split_whitespace().map(Into::into).collect());
        for event in [FileDropEvent::Entered { position, paths }, FileDropEvent::Pending { position }, FileDropEvent::Submit { position }] {
            self.request_frame();
            self.event(PlatformInput::FileDrop(event));
        }
        HostStep::Done
    }

    pub(super) fn press_at(&mut self, position: Point<Pixels>, button: MouseButton, modifiers: Modifiers, click_count: usize) {
        self.event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }));
    }

    pub(super) fn release_at(&mut self, position: Point<Pixels>, button: MouseButton, modifiers: Modifiers, click_count: usize) {
        self.event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count }));
    }

    pub(super) fn move_to(&mut self, position: Point<Pixels>, pressed_button: Option<MouseButton>, modifiers: Modifiers) {
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, modifiers }));
    }
}
