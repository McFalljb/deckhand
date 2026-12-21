//! The environment the lifecycle reads, injectable for tests. Test hooks (DECKHAND_DATA_DIR,
//! DECKHAND_RUNTIME_DIR, DECKHAND_SCRIPT, ...) are read only when `test_hooks` is on, as the Odin
//! window's hook_env reads them only in TEST_HOOKS builds; their old PI_DESK_ names count too.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    DataDir,
    RuntimeDir,
    Script,
    HolderDirect,
    CoreHandover,
    AskAnswer,
    PathDirs,
}

impl Hook {
    pub fn name(self) -> &'static str {
        match self {
            Hook::DataDir => "DECKHAND_DATA_DIR",
            Hook::RuntimeDir => "DECKHAND_RUNTIME_DIR",
            Hook::Script => "DECKHAND_SCRIPT",
            Hook::HolderDirect => "DECKHAND_HOLDER_DIRECT",
            Hook::CoreHandover => "DECKHAND_CORE_HANDOVER",
            Hook::AskAnswer => "DECKHAND_ASK_ANSWER",
            Hook::PathDirs => "DECKHAND_PATH_DIRS",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Env {
    pub test_hooks: bool,
    /// None: the process's own environment
    vars: Option<HashMap<String, String>>,
}

impl Env {
    /// This process's environment.
    pub fn process(test_hooks: bool) -> Env {
        Env { test_hooks, vars: None }
    }

    /// A fixed environment (tests).
    pub fn fixed(test_hooks: bool, pairs: &[(&str, &str)]) -> Env {
        Env { test_hooks, vars: Some(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()) }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        match &self.vars {
            Some(m) => m.get(key).cloned(),
            None => std::env::var(key).ok(),
        }
    }

    /// Every "K=V" (for a child's environment).
    pub fn all(&self) -> Vec<(String, String)> {
        match &self.vars {
            Some(m) => {
                let mut v: Vec<_> = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                v.sort();
                v
            }
            None => std::env::vars().collect(),
        }
    }

    /// A test hook's value, set at all (an empty value counts); never in a release build.
    pub fn hook_lookup(&self, h: Hook) -> Option<String> {
        if !self.test_hooks {
            return None;
        }
        self.get(h.name()).or_else(|| self.get(&format!("PI_DESK_{}", &h.name()["DECKHAND_".len()..])))
    }

    pub fn hook(&self, h: Hook) -> String {
        self.hook_lookup(h).unwrap_or_default()
    }

    /// Test mode: a scene script runs this window.
    pub fn autotest(&self) -> bool {
        !self.hook(Hook::Script).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_only_in_test_builds_and_old_names_count() {
        let e = Env::fixed(true, &[("PI_DESK_DATA_DIR", "/old"), ("DECKHAND_SCRIPT", "s.txt")]);
        assert_eq!(e.hook(Hook::DataDir), "/old");
        assert!(e.autotest());
        let release = Env::fixed(false, &[("DECKHAND_DATA_DIR", "/d")]);
        assert_eq!(release.hook_lookup(Hook::DataDir), None);
        assert!(!release.autotest());
    }
}
