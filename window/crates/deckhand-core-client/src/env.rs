//! The environment the lifecycle reads, injectable for tests. Test hooks (DECKHAND_DATA_DIR,
//! DECKHAND_RUNTIME_DIR, DECKHAND_SCRIPT, ...) are read only when `test_hooks` is on, as the Odin
//! window's hook_env reads them only in TEST_HOOKS builds; their old PI_DESK_ names count too.

use std::collections::HashMap;

use deckhand_protocol::environment::{is_claudes, is_ours};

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

/// What a separate core's environment drops of what it inherits: what says who a program is, under its old name too.
pub fn env_tab_dropped(k: &str) -> bool {
    is_ours(k) || k.strip_prefix("PI_DESK_").is_some_and(|name| is_ours(&format!("DECKHAND_{name}")))
}

/// k is Deckhand's own: never taken from the login shell, and no app's or core program's. The hooks count in a release too, which never reads
/// them: that loses nothing.
pub fn env_desk_owned(k: &str) -> bool {
    is_ours(k) || k == "DECKHAND_CEF_SHARED_TEXTURE" || k.starts_with("PI_DESK_") || HOOK_ENV.contains(&k) || DEV_KNOBS.contains(&k)
}

/// Neither Deckhand's own nor a mark of the session of Claude Code that this was started in.
pub fn env_users(k: &str) -> bool {
    !is_claudes(k) && !env_desk_owned(k)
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
            // (one that is no text has to end nobody's start)
            None => std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect(),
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
        assert!(env_desk_owned("DECKHAND_UPDATE_URL") && env_desk_owned("DECKHAND_CEF_SPARE"));
        assert!(["DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "PI_DESK_X", "CLAUDECODE"].iter().all(|name| !env_users(name)) && env_users("CLAUDE_CONFIG_DIR"));
        assert!(!env_desk_owned("DECKHAND_SIGN_IDENTITY"), "the user's own switch");
        assert!(env_tab_dropped("PI_DESK_GUI_LAUNCH") && !env_tab_dropped("DECKHAND_CEF_SHARED_TEXTURE") && !env_tab_dropped("DECKHAND_DATA_DIR"));
    }
}
