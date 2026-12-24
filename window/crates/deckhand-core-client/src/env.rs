//! The environment the lifecycle reads, injectable for tests. Test hooks (DECKHAND_DATA_DIR,
//! DECKHAND_RUNTIME_DIR, DECKHAND_SCRIPT, ...) are read only when `test_hooks` is on, as the Odin
//! window's hook_env reads them only in TEST_HOOKS builds; their old PI_DESK_ names count too.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    DataDir,
    RuntimeDir,
    Script,
    FirstRun,
    HolderDirect,
    CoreHandover,
    AskAnswer,
    PathDirs,
    TestAsid,
    SeparateCore,
    Quiet,
    GpuLag,
}

impl Hook {
    pub fn name(self) -> &'static str {
        match self {
            Hook::DataDir => "DECKHAND_DATA_DIR",
            Hook::RuntimeDir => "DECKHAND_RUNTIME_DIR",
            Hook::Script => "DECKHAND_SCRIPT",
            Hook::FirstRun => "DECKHAND_FIRST_RUN",
            Hook::HolderDirect => "DECKHAND_HOLDER_DIRECT",
            Hook::CoreHandover => "DECKHAND_CORE_HANDOVER",
            Hook::AskAnswer => "DECKHAND_ASK_ANSWER",
            Hook::PathDirs => "DECKHAND_PATH_DIRS",
            Hook::TestAsid => "DECKHAND_TEST_ASID",
            Hook::SeparateCore => "DECKHAND_SEPARATE_CORE",
            Hook::Quiet => "DECKHAND_QUIET",
            Hook::GpuLag => "DECKHAND_TEST_GPU_LAG_MS",
        }
    }
}

/// Every test hook the Odin builds register (test_hooks.odin's HOOK_ENV), the ones this window
/// reads and the rest: none ever comes from the login shell or reaches a tab.
pub const HOOK_ENV: &[&str] = &[
    "DECKHAND_SCRIPT",
    "DECKHAND_SCRIPT_FAIL_FAST",
    "DECKHAND_SCRIPT_STEP",
    "DECKHAND_WAIT_AUDIT",
    "DECKHAND_QUIET",
    "DECKHAND_SCALE",
    "DECKHAND_FIRST_RUN",
    "DECKHAND_DATA_DIR",
    "DECKHAND_RUNTIME_DIR",
    "DECKHAND_CMD",
    "DECKHAND_REAL_PI",
    "DECKHAND_CLAUDE_CMD",
    "DECKHAND_CLAUDE_BIN",
    "DECKHAND_CLAUDE_PLUGIN",
    "DECKHAND_CODEX_CMD",
    "DECKHAND_CODEX_BIN",
    "DECKHAND_PI_INTEGRATION",
    "DECKHAND_PI_PACKAGE",
    "DECKHAND_INSTALL_CMD",
    "DECKHAND_TEST_GPU_LAG_MS",
    "DECKHAND_HOLDER_DIRECT",
    "DECKHAND_HOLDER_SYSTEMD",
    "DECKHAND_HOLDER_REV",
    "DECKHAND_TEMP_ROOTS",
    "DECKHAND_DEBUG_BROWSER",
    "DECKHAND_CEF_OFFLINE",
    "DECKHAND_LOG_COMMANDS",
    "DECKHAND_PATH_DIRS",
    "DECKHAND_UPDATE_URL",
    "DECKHAND_UPDATE_DOWNLOAD",
    "DECKHAND_UPDATE_VERSION",
    "DECKHAND_UPDATE_APP",
    "DECKHAND_PROTO_LOG",
    "DECKHAND_SEPARATE_CORE",
    "DECKHAND_CORE_HANDOVER",
    "DECKHAND_HUB_WITHOUT_SSHD",
    "DECKHAND_WEB_ADMIN_ANYWHERE",
    "DECKHAND_ASK_ANSWER",
    "DECKHAND_TEST_SSH",
    "DECKHAND_TEST_CORE_RELEASE",
    "DECKHAND_TEST_CORE_VERSION",
    "DECKHAND_TEST_ASID",
    "DECKHAND_TEST_AGY_RELEASE",
    "DECKHAND_TEST_AGY_BIN_DIR",
    "DECKHAND_TEST_AGY_SIGNED",
    "DECKHAND_CLAUDE_MANAGED_DIR",
    "DECKHAND_AGY_CMD",
    "DECKHAND_AGY_BIN",
    "DECKHAND_COPILOT_CMD",
    "DECKHAND_COPILOT_BIN",
    "DECKHAND_COPILOT_PLUGIN",
    "DECKHAND_MOD_HOST_BIN",
];

/// Development knobs read outside hook_env (env_names.odin's env_desk_owned).
pub const DEV_KNOBS: &[&str] = &["DECKHAND_CEF_SPARE", "DECKHAND_CEF_NETLOG", "DECKHAND_HOLDER_HOOKS"];

/// What Deckhand sets for its tabs, jobs and control callers (env_names.odin's DESK_SET_ENV):
/// suffixes after DECKHAND_ / PI_DESK_.
pub const DESK_SET_ENV: &[&str] = &[
    "SOCKET",
    "TOKEN",
    "CONTROL_TOKEN",
    "SHOTS_DIR",
    "CLAUDE_TOKEN",
    "CLAUDE_TAB",
    "CLAUDE_ACCOUNT",
    "CLI",
    "CODEX_ACCOUNT",
    "COPILOT_SESSION",
    "CLAUDE_READONLY",
    "STATUSLINE_USER",
    "STATUSLINE_DEPTH",
    "APP",
    "NOTES_DIR",
    "EXPECT_CWD",
    "EXPECT_DEV_INO",
    "JOB",
    "RUN",
    "RUN_DIR",
    "SCHEDULED_AT",
    "NO_TOOLS",
    "AGY_MANAGED_ONLY",
];

/// The user's documented workarounds, read under both names (DESK_WORKAROUND_ENV).
pub const DESK_WORKAROUND_ENV: &[&str] = &["GUI_LAUNCH", "CEF_SHARED_TEXTURE"];

/// k is one Deckhand sets for a tab, job or control caller, or a workaround, under either name.
pub fn env_desk_set(k: &str) -> bool {
    let Some(suffix) = k.strip_prefix("DECKHAND_").or_else(|| k.strip_prefix("PI_DESK_")) else { return false };
    DESK_SET_ENV.contains(&suffix) || DESK_WORKAROUND_ENV.contains(&suffix)
}

/// What a tab's (and a separate core's) environment drops of what it inherits: env_desk_set's
/// names, but CEF_SHARED_TEXTURE passes (the user's workaround).
pub fn env_tab_dropped(k: &str) -> bool {
    env_desk_set(k) && k != "DECKHAND_CEF_SHARED_TEXTURE" && k != "PI_DESK_CEF_SHARED_TEXTURE"
}

/// k is Deckhand's own: env_desk_set's, any old PI_DESK_ name, every registered test hook and
/// development knob. Never taken from the login shell. (The Odin window counts the hooks only in
/// test builds; a release window never reads them, so excluding them always loses nothing.)
pub fn env_desk_owned(k: &str) -> bool {
    k.starts_with("PI_DESK_") || env_desk_set(k) || HOOK_ENV.contains(&k) || DEV_KNOBS.contains(&k)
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

    /// ...and does it out of sight, so that a scene can run while somebody uses this Mac: the app is not
    /// in the Dock, its window is never ordered in and nothing takes the keyboard. `DECKHAND_QUIET=0` shows it.
    pub fn quiet(&self) -> bool {
        self.autotest() && self.hook(Hook::Quiet) != "0"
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
        assert!(e.quiet() && !release.quiet() && !Env::fixed(true, &[]).quiet());
        assert!(!Env::fixed(true, &[("DECKHAND_SCRIPT", "s.txt"), ("DECKHAND_QUIET", "0")]).quiet());
    }

    #[test]
    fn every_hook_this_window_reads_is_registered() {
        for h in [
            Hook::DataDir,
            Hook::RuntimeDir,
            Hook::Script,
            Hook::HolderDirect,
            Hook::CoreHandover,
            Hook::AskAnswer,
            Hook::PathDirs,
            Hook::TestAsid,
            Hook::SeparateCore,
            Hook::Quiet,
            Hook::FirstRun,
            Hook::GpuLag,
        ] {
            assert!(HOOK_ENV.contains(&h.name()), "{}", h.name());
        }
        assert!(env_desk_owned("DECKHAND_UPDATE_URL") && env_desk_owned("DECKHAND_CEF_SPARE") && env_desk_owned("PI_DESK_X"));
        assert!(!env_desk_owned("DECKHAND_SIGN_IDENTITY"), "the user's own switch");
        assert!(env_tab_dropped("PI_DESK_GUI_LAUNCH") && !env_tab_dropped("DECKHAND_CEF_SHARED_TEXTURE") && !env_tab_dropped("DECKHAND_DATA_DIR"));
    }
}
