//! Which names Deckhand sets in a program's environment, found where they are set.

use std::{collections::BTreeSet, fs, path::Path};

use deckhand_protocol::environment::OURS;

/// Each with the place that sets it, and how.
const SET: [(&str, &str, &str); 30] = [
    ("DECKHAND_AGY_MANAGED_ONLY", "crates/deckhand-core/src/library/give/antigravity.rs", "env.push((\"DECKHAND_AGY_MANAGED_ONLY\".into(), "),
    ("DECKHAND_AGY_MANAGED_ONLY", "crates/deckhand-core/src/library/give/pi.rs", "env.push((\"DECKHAND_AGY_MANAGED_ONLY\".into(), "),
    ("DECKHAND_INSTRUCTIONS_FILE", "crates/deckhand-core/src/library/give/antigravity.rs", "env.push((\"DECKHAND_INSTRUCTIONS_FILE\".into(), "),
    ("DECKHAND_INSTRUCTIONS_FILE", "crates/deckhand-core/src/library/give/claude.rs", "env.push((\"DECKHAND_INSTRUCTIONS_FILE\".into(), "),
    ("DECKHAND_INSTRUCTIONS_FILE", "crates/deckhand-core/src/library/give/codex.rs", "env.push((\"DECKHAND_INSTRUCTIONS_FILE\".into(), "),
    ("DECKHAND_INSTRUCTIONS_FILE", "crates/deckhand-core/src/library/give/copilot.rs", "env.push((\"DECKHAND_INSTRUCTIONS_FILE\".into(), "),
    ("DECKHAND_INSTRUCTIONS_FILE", "crates/deckhand-core/src/library/give/pi.rs", "env.push((\"DECKHAND_INSTRUCTIONS_FILE\".into(), "),
    ("DECKHAND_PI_SKILL_DIRS", "crates/deckhand-core/src/library/give/pi.rs", "env.push((\"DECKHAND_PI_SKILL_DIRS\".into(), "),
    ("DECKHAND_TOOLS_OFF", "crates/deckhand-core/src/library/give/pi.rs", "env.push((\"DECKHAND_TOOLS_OFF\".into(), "),
    ("DECKHAND_CLI", "crates/deckhand-core/src/agents/antigravity/mod.rs", "(\"DECKHAND_CLI\".into(), "),
    ("DECKHAND_CLI", "crates/deckhand-core/src/agents/copilot/mod.rs", "(\"DECKHAND_CLI\".into(), "),
    ("DECKHAND_CLI", "crates/deckhand-core/src/jobs/script.rs", "\"DECKHAND_CLI\""),
    ("DECKHAND_COPILOT_SESSION", "crates/deckhand-core/src/agents/copilot/mod.rs", "(\"DECKHAND_COPILOT_SESSION\".into(), "),
    ("DECKHAND_JOB", "crates/deckhand-core/src/jobs/agent.rs", "(\"DECKHAND_JOB\".into(), "),
    ("DECKHAND_JOB", "crates/deckhand-core/src/jobs/script.rs", "(\"DECKHAND_JOB\".into(), "),
    ("DECKHAND_OUT", "crates/deckhand-core/src/jobs/agent.rs", "(\"DECKHAND_OUT\".into(), "),
    ("DECKHAND_PREV", "crates/deckhand-core/src/jobs/script.rs", "(\"DECKHAND_PREV\".into(), "),
    ("DECKHAND_RUN", "crates/deckhand-core/src/jobs/agent.rs", "(\"DECKHAND_RUN\".into(), "),
    ("DECKHAND_RUN", "crates/deckhand-core/src/jobs/script.rs", "(\"DECKHAND_RUN\".into(), "),
    ("DECKHAND_RUN_DIR", "crates/deckhand-core/src/jobs/agent.rs", "(\"DECKHAND_RUN_DIR\".into(), "),
    ("DECKHAND_RUN_DIR", "crates/deckhand-core/src/jobs/script.rs", "(\"DECKHAND_RUN_DIR\".into(), "),
    ("DECKHAND_SCHEDULED_AT", "crates/deckhand-core/src/jobs/script.rs", "(\"DECKHAND_SCHEDULED_AT\".into(), "),
    ("DECKHAND_STEPS_DIR", "crates/deckhand-core/src/jobs/agent.rs", "(\"DECKHAND_STEPS_DIR\".into(), "),
    ("DECKHAND_STEPS_DIR", "crates/deckhand-core/src/jobs/script.rs", "(\"DECKHAND_STEPS_DIR\".into(), "),
    ("PI_KIT_READONLY", "crates/deckhand-core/src/jobs/agent.rs", "(\"PI_KIT_READONLY\".into(), "),
    ("DECKHAND_SOCKET", "crates/deckhand-launch/src/launch/mod.rs", "(environment::SOCKET, "),
    ("DECKHAND_SOCKET", "crates/deckhand-core/src/tabhost/bridge.rs", "(\"DECKHAND_SOCKET\".into(), "),
    ("DECKHAND_TOKEN", "crates/deckhand-launch/src/launch/mod.rs", "(environment::TOKEN, "),
    ("DECKHAND_TOKEN", "crates/deckhand-core/src/tabhost/bridge.rs", "(\"DECKHAND_TOKEN\".into(), "),
    ("DECKHAND_STATUSLINE_DEPTH", "crates/deckhand-cli/src/statusline.rs", ".env(DEPTH, "),
];
const SET_APP: (&str, &str, &str) = ("DECKHAND_APP", "window/crates/deckhand-app-tab/src/wire.rs", "[(\"DECKHAND_APP\", \"1\")]");
/// Where one is only read.
const READ: [(&str, &str); 26] = [
    ("DECKHAND_SOCKET", "crates/deckhand-fake-app/src/engine.rs"),
    ("DECKHAND_TOKEN", "crates/deckhand-fake-app/src/engine.rs"),
    ("DECKHAND_AGY_ACP", "crates/deckhand-cli/src/hooks/mod.rs"),
    ("DECKHAND_COPILOT_SESSION", "crates/deckhand-cli/src/hooks/mod.rs"),
    ("DECKHAND_STATUSLINE_USER", "crates/deckhand-cli/src/statusline.rs"),
    ("DECKHAND_STATUSLINE_USER", "crates/deckhand-core/src/usage/footer.rs"),
    ("DECKHAND_CEF_SHARED_TEXTURE", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_CLAUDE_TOKEN", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_CONTROL_TOKEN", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_GUI_LAUNCH", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_MOD_TOKEN", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_SOCKET", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_TOKEN", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_VERSION", "crates/deckhand-cli/src/diagnostics.rs"),
    ("DECKHAND_VERSION", "crates/deckhand-cli/src/run.rs"),
    ("DECKHAND_VERSION", "crates/deckhand-serve/src/versions/mod.rs"),
    ("PI_KIT_NOTES_DIR", "crates/deckhand-cli/src/hooks/skills.rs"),
    // (only its tests set it, and only a build with assertions reads it)
    ("DECKHAND_TEST_HURRY", "crates/deckhand-cli/src/edge.rs"),
    ("DECKHAND_SOCKET", "window/crates/deckhand-core-client/src/ctl/v2.rs"),
    ("DECKHAND_TOKEN", "window/crates/deckhand-core-client/src/ctl/v2.rs"),
    ("DECKHAND_GUI_LAUNCH", "window/crates/deckhand-core-client/src/login_env.rs"),
    ("DECKHAND_SCRIPT_FAIL_FAST", "window/src/autotest.rs"),
    ("DECKHAND_SCRIPT_STEP", "window/src/autotest.rs"),
    ("DECKHAND_CEF_SHARED_TEXTURE", "window/src/surfaces.rs"),
    ("DECKHAND_NO_CEF", "window/src/surfaces.rs"),
    ("DECKHAND_CEF_OFFLINE", "window/src/surfaces.rs"),
];
/// The window's own list of the switches that it reads.
const SWITCHES: &str = "window/crates/deckhand-core-client/src/env.rs";

/// Every name of that kind in the crates' own code, with its file: not in their tests, nor in what the import knows.
fn named(root: &Path, folder: &Path, found: &mut BTreeSet<(String, String)>) {
    for entry in fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
        let name = entry.file_name().unwrap().to_str().unwrap();
        if entry.is_dir() {
            if !["proofs", "tests", "import_v1", "matrix"].contains(&name) {
                named(root, &entry, found);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") && !["proofs.rs", "environment.rs"].contains(&name) {
            let text = fs::read_to_string(&entry).unwrap();
            let own = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
            let is_one = |word: &&str| {
                let name = ["DECKHAND_", "PI_KIT_"].iter().find_map(|begins| word.strip_prefix(begins));
                name.is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
            };
            // (Windows has a backslash between them)
            let file = entry.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
            found.extend(own.split('"').filter(is_one).map(|word| (word.to_owned(), file.clone())));
        }
    }
}

/// **Whoever sets a name puts it into `OURS`,** so that no program inherits it, and into `SET`. One that nobody sets isn't there.
#[test]
fn what_deckhand_sets_is_what_nobody_inherits() {
    let all_set = SET.into_iter().chain([SET_APP]);
    assert_eq!(all_set.clone().map(|(name, ..)| name).collect::<BTreeSet<_>>(), OURS.into());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, file, sets) in all_set.clone() {
        assert!(fs::read_to_string(root.join(file)).unwrap().contains(sets), "{file} doesn't set {name} any more");
    }
    let mut found = BTreeSet::new();
    let crates = ["crates", "window/crates"].into_iter().flat_map(|all| fs::read_dir(root.join(all)).unwrap());
    let sources = crates.map(|entry| entry.unwrap().path().join("src")).filter(|its| its.is_dir());
    for its in sources.chain([root.join("window/src")]) {
        named(&root, &its, &mut found);
    }
    found.retain(|(_, file)| file != SWITCHES);
    // (a launch sets its two by the names of `environment.rs`)
    let known = all_set.map(|(name, file, _)| (name, file)).filter(|(_, file)| !file.starts_with("crates/deckhand-launch/")).chain(READ);
    assert_eq!(found, known.map(|(name, file)| (name.to_owned(), file.to_owned())).collect(), "somebody sets or reads another one, or one elsewhere");
}
