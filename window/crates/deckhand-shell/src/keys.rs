//! `keys.json`: an action's id and its shortcut, or `null` for none.

use std::collections::BTreeMap;

use deckhand_kit::{ACTIONS, ActionSpec, action};
use gpui_kit::{Keystroke, OperatingSystem};

/// The menus' own and the ones a text field needs (`window/src/menubar.rs`): no action can have them.
const MENU_KEYS: [&str; 13] =
    ["cmd-h", "alt-cmd-h", "cmd-m", "ctrl-cmd-f", "alt-cmd-f", "cmd-g", "shift-cmd-g", "cmd-z", "shift-cmd-z", "cmd-x", "cmd-c", "cmd-v", "cmd-a"];
/// The way back from a broken layout or keys file.
const RESET_KEYS: &str = "ctrl-alt-shift-escape";

/// What `secondary-` is: cmd here, ctrl elsewhere.
const OS: OperatingSystem = if cfg!(target_os = "macos") { OperatingSystem::Mac } else { OperatingSystem::Linux };

/// Every action's shortcut now.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Keys(BTreeMap<&'static str, String>);

/// A shortcut in the one order of its modifiers, to compare.
fn canonical(keys: &str) -> Result<Vec<Keystroke>, String> {
    let strokes = keys.split_whitespace().map(|stroke| {
        let stroke = Keystroke::parse_with_os(stroke, OS).map_err(|_| format!("`{keys}` is not a shortcut: write one as `shift-cmd-n`"))?;
        Ok(Keystroke { key_char: None, ..stroke })
    });
    let strokes = strokes.collect::<Result<Vec<_>, String>>()?;
    let first = strokes.first().ok_or("an empty shortcut; `null` is none")?;
    let m = first.modifiers;
    let function = first.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok());
    if !(m.platform || m.control || m.alt || function) {
        return Err(format!("`{keys}` would take a key that is typed: it needs cmd, ctrl or alt"));
    }
    Ok(strokes)
}

impl Keys {
    /// The keys of `sources`, a later file over an earlier one. A file that gives a shortcut to one
    /// action takes it from the action that had it.
    pub fn parse<'a>(sources: impl IntoIterator<Item = &'a str>) -> Result<Self, String> {
        let mut keys = Self::default();
        for source in sources {
            keys.merge(source)?;
        }
        Ok(keys)
    }

    fn merge(&mut self, source: &str) -> Result<(), String> {
        let given: BTreeMap<String, Option<String>> = serde_json::from_str(source).map_err(|error| error.to_string())?;
        let taken = MENU_KEYS.iter().chain([&RESET_KEYS]).map(|keys| canonical(keys).expect("they are shortcuts")).collect::<Vec<_>>();
        let mut own: Vec<(&'static str, Vec<Keystroke>, String)> = Vec::new();
        for (id, keys) in given {
            let id = action(&id).ok_or_else(|| format!("there is no action `{id}`"))?.id;
            self.0.remove(id);
            let Some(keys) = keys else { continue };
            let strokes = canonical(&keys).map_err(|why| format!("{id}: {why}"))?;
            if taken.contains(&strokes) {
                return Err(format!("{id}: `{keys}` is the window's own"));
            }
            if let Some((other, ..)) = own.iter().find(|(_, theirs, _)| *theirs == strokes) {
                return Err(format!("`{keys}` is given to both {other} and {id}"));
            }
            own.push((id, strokes, keys));
        }
        self.0.retain(|_, keys| canonical(keys).is_ok_and(|had| !own.iter().any(|(_, strokes, _)| *strokes == had)));
        self.0.extend(own.into_iter().map(|(id, _, keys)| (id, keys)));
        Ok(())
    }

    /// For `menubar::install`.
    pub fn shortcut(&self, action: &ActionSpec) -> Option<String> {
        self.0.get(action.id).cloned()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'static ActionSpec, &str)> {
        ACTIONS.iter().filter_map(|spec| Some((spec, self.0.get(spec.id)?.as_str())))
    }
}

/// The files of one folder that hold keys, for this platform: `keys.json`, then `keys-linux.json`.
pub fn files() -> [String; 2] {
    ["keys.json".into(), format!("keys-{}.json", std::env::consts::OS)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../../../defaults/keys.json");

    #[test]
    fn the_shipped_keys_are_the_actions_defaults() {
        let keys = Keys::parse([SHIPPED]).unwrap();
        for spec in ACTIONS {
            assert_eq!(keys.shortcut(spec).as_deref(), spec.default_shortcut, "{}", spec.id);
        }
        assert_eq!(keys.iter().count(), ACTIONS.iter().filter(|a| a.default_shortcut.is_some()).count());
    }

    #[test]
    fn the_menus_own_shortcuts_are_the_menu_bars() {
        let menubar = include_str!("../../../src/menubar.rs");
        let own = &menubar[menubar.find("let own: [").unwrap()..];
        let own = &own[..own.find("];").unwrap()];
        let listed: Vec<&str> = own.split("(\"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
        assert!(listed.len() >= 7, "{listed:?}");
        for keys in listed {
            assert!(MENU_KEYS.contains(&keys), "{keys}");
        }
    }

    #[test]
    fn a_users_keys_win_and_wrong_ones_say_why() {
        let user = |source: &str| Keys::parse([SHIPPED, source]);
        let keys = user(r#"{"settings": "cmd-k", "new_menu": null}"#).unwrap();
        let of = |id: &str| keys.shortcut(action(id).unwrap());
        assert_eq!((of("settings").as_deref(), of("palette"), of("new_menu")), (Some("cmd-k"), None, None), "the action that had it loses it");
        assert_eq!(of("close_tab").as_deref(), Some("cmd-w"));
        for (source, why) in [
            (r#"{"no_such": "cmd-y"}"#, "no action `no_such`"),
            (r#"{"palette": "cmd-nothing-x-y"}"#, "not a shortcut"),
            (r#"{"palette": "x"}"#, "is typed"),
            (r#"{"palette": ""}"#, "empty"),
            (r#"{"palette": "cmd-c"}"#, "the window's own"),
            (r#"{"palette": "shift-alt-ctrl-escape"}"#, "the window's own"),
            (r#"{"palette": "shift-cmd-y", "settings": "cmd-shift-y"}"#, "both"),
            (r#"{"palette": 3}"#, "invalid type"),
        ] {
            let error = user(source).unwrap_err();
            assert!(error.contains(why), "{source}: {error}");
        }
    }
}
