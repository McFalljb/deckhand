//! Icons: Deckhand's own from `window/defaults/assets/icons`, then the library's whole catalog.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        /// Deckhand's own icons, by the path an [`deckhand_kit::Icon`] asks for.
        const ICONS: &[(&str, &[u8])] = &[$((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../../../defaults/assets/icons/", $name, ".svg")))),*];
    };
}

icons!["antigravity", "app-tab", "browser", "claude", "codex", "copilot", "deckhand", "dry-dock", "pencil", "pi", "split-h", "split-v", "terminal", "worktree"];

/// The window's `AssetSource`: `Application::with_assets(DeckhandAssets)`.
#[derive(Clone, Copy, Default)]
pub struct DeckhandAssets;

impl DeckhandAssets {
    /// Whether an `Icon` of this name draws something.
    pub fn has_icon(name: &str) -> bool {
        matches!(Self.load(&format!("icons/{name}.svg")), Ok(Some(_)))
    }
}

impl AssetSource for DeckhandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ICONS.iter().find(|(own, _)| *own == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all: Vec<SharedString> = ICONS.iter().filter(|(own, _)| own.starts_with(path)).map(|(own, _)| (*own).into()).collect();
        all.extend(gpui_kit::assets::AllAssets.list(path)?.into_iter().filter(|name| !ICONS.iter().any(|(own, _)| *own == name.as_ref())));
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deckhands_icons_come_first_and_each_file_is_one() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../defaults/assets/icons");
        let mut files: Vec<String> = std::fs::read_dir(dir).unwrap().map(|entry| format!("icons/{}", entry.unwrap().file_name().into_string().unwrap())).collect();
        files.sort();
        assert_eq!(files, ICONS.iter().map(|(path, _)| path.to_string()).collect::<Vec<_>>());
        for (path, bytes) in ICONS {
            let text = std::str::from_utf8(bytes).unwrap();
            assert!(text.starts_with("<svg") && text.contains("viewBox") && !text.contains("href"), "{path}");
            assert_eq!(DeckhandAssets.load(path).unwrap().unwrap(), *bytes);
        }
        assert!(DeckhandAssets::has_icon("pencil"));
        assert!(DeckhandAssets::has_icon("folder"), "the library's");
        // one its components do not use themselves
        assert!(matches!(gpui_kit::assets::Assets.load("icons/anchor.svg"), Err(_) | Ok(None)) && DeckhandAssets::has_icon("anchor"));
        assert!(!DeckhandAssets::has_icon("no-such-icon"));
        // what the panels' tests, which have no library, take for it
        let mut library: Vec<String> = gpui_kit::assets::AllAssets.list("icons/").unwrap().iter().filter_map(|name| Some(name.strip_prefix("icons/")?.strip_suffix(".svg")?.to_string())).collect();
        library.sort();
        assert_eq!(include_str!("../../../defaults/tests/library-icons.txt").lines().collect::<Vec<_>>(), library, "write the library's names to window/defaults/tests/library-icons.txt");
        let listed = DeckhandAssets.list("icons/").unwrap();
        assert_eq!(listed.iter().filter(|name| *name == "icons/terminal.svg").count(), 1);
    }
}
