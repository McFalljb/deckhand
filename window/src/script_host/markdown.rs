//! The steps of a script that are about the Markdown preview on screen.

use deckhand_editor::markdown_view::MarkdownView;
use gpui_kit::component::text::CaretAffinity;
use gpui_kit::{Pixels, Point, point, px};

use super::*;

impl Desk<'_> {
    pub(super) fn markdown_check(&mut self, verb: &str, rest: &str) -> Option<Result<String, String>> {
        Some(match verb {
            // (a part of what is shown: the text is long)
            "assert_md" | "assert_not_md" => self.markdown().and_then(|view| {
                let text = view.read(self.cx).preview().read(self.cx).rendered_text();
                let text = text.as_str();
                if text.contains(rest) == (verb == "assert_md") { Ok(format!("{rest:?}")) } else { Err(format!("{rest:?}, and it shows {:?}", text.chars().take(400).collect::<String>())) }
            }),
            // how many images are held for it; none for a tab that is no preview
            "assert_image_textures" => {
                self.request_frame();
                let shown = self.markdown().map_or(0, |view| view.read(self.cx).images().read(self.cx).shown());
                if shown.to_string() == rest { Ok(format!("{shown} images")) } else { Err(format!("got {shown}, want {rest}")) }
            }
            _ => return None,
        })
    }

    fn markdown(&mut self) -> Result<Entity<MarkdownView>, String> {
        let surfaces = self.app.read(self.cx).surfaces.clone().ok_or("the window shows no tabs yet")?;
        let surfaces = surfaces.read(self.cx);
        surfaces.active_tab().and_then(|tab| surfaces.markdown(tab)).cloned().ok_or_else(|| "no Markdown tab is in front".into())
    }

    /// Where the preview on screen shows TEXT: the middle of its first line.
    pub(super) fn in_markdown(&mut self, text: &str) -> Option<Point<Pixels>> {
        self.request_frame();
        let view = self.markdown().ok()?;
        let preview = view.read(self.cx).preview().read(self.cx);
        let start = preview.rendered_text().source().find(text)?;
        let [from, to] = [(start, CaretAffinity::Downstream), (start + text.len(), CaretAffinity::Upstream)].map(|(at, side)| preview.bounds_for_source_offset(at, side));
        Some(from?.center() + point((to?.left() - from?.left()) / 2.0, px(0.0)))
    }
}
