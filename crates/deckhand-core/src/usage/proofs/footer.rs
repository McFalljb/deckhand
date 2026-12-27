//! Whose status line stands in a tab: Deckhand's, with the user's own in it, or theirs if Claude Code wouldn't run ours.

use super::*;
use crate::{
    engine::testing::disk::Disk,
    usage::{ClaudeTab, StatusLine, USERS_FOOTER, WhyTheirs, footer_at_start, users_footer},
};

struct Tabs {
    disk: Disk,
    flags: Vec<String>,
    restricted: Option<&'static str>,
}
impl Tabs {
    fn new() -> Self {
        Self { disk: Disk::default(), flags: vec![], restricted: None }
    }
    /// `user`, `project`, `local` or `managed`: the file with these settings.
    fn has(self, whose: &str, settings: &Value) -> Self {
        self.disk.put(file(whose), settings.to_string());
        self
    }
    fn flags(self, flags: &[&str]) -> Self {
        Self { flags: flags.iter().map(|flag| (*flag).to_string()).collect(), ..self }
    }
    fn with<T>(&self, look: impl FnOnce(&mut dyn crate::engine::io::files::Files, &ClaudeTab<'_>) -> T) -> T {
        let (home, folder, managed, program) = (at("/home/ada/.claude"), at("/w/site"), at("/etc/claude"), at("/opt/Deck hand/deckhand"));
        let tab = ClaudeTab { flags: &self.flags, restricted: self.restricted, home: &home, folder: Some(&folder), managed: Some(&managed), program: &program };
        look(&mut self.disk.files(), &tab)
    }
    fn starts(&self) -> StatusLine {
        self.with(|files, tab| footer_at_start(files, tab))
    }
    /// The settings that it is started with, and the user's own command.
    fn ours(&self) -> (Value, String) {
        let StatusLine::Ours { flags, users_own } = self.starts() else { panic!("Deckhand's stands there") };
        let at = flags.iter().position(|flag| flag == "--settings").unwrap();
        (serde_json::from_str(&flags[at + 1]).unwrap(), users_own)
    }
}
fn file(whose: &str) -> &'static str {
    match whose {
        "user" => "/home/ada/.claude/settings.json",
        "project" => "/w/site/.claude/settings.json",
        "local" => "/w/site/.claude/settings.local.json",
        "managed" => "/etc/claude/managed-settings.json",
        other => panic!("{other}"),
    }
}
fn footer(command: &str) -> Value {
    json!({ "statusLine": { "type": "command", "command": command } })
}

#[test]
fn deckhands_stands_there_and_the_users_own_goes_with_it() {
    let (settings, own) = Tabs::new().ours();
    assert_eq!((settings, &*own), (json!({ "statusLine": { "type": "command", "command": "'/opt/Deck hand/deckhand' statusline" } }), ""), "an empty one is said, too");
    assert_eq!(USERS_FOOTER, "DECKHAND_STATUSLINE_USER");
    let users = json!({ "statusLine": { "type": "command", "command": "~/mine.sh", "padding": 2, "refreshInterval": 0.5, "hideVimModeIndicator": true } });
    let (settings, own) = Tabs::new().has("user", &users).ours();
    assert_eq!(own, "~/mine.sh");
    assert_eq!(settings["statusLine"], json!({ "type": "command", "command": "'/opt/Deck hand/deckhand' statusline", "padding": 2, "hideVimModeIndicator": true }));
    // The other flags stay as they are.
    let StatusLine::Ours { flags, .. } = Tabs::new().flags(&["--model", "opus"]).starts() else { panic!() };
    assert_eq!([&flags[0], &flags[2], &flags[3]], ["--settings", "--model", "opus"]);
}

/// Each key by itself, as Claude Code does it: the local file's over the project's over the user's.
#[test]
fn the_users_files_go_one_over_the_other_by_each_key() {
    let tabs = Tabs::new()
        .has("user", &json!({ "statusLine": { "type": "command", "command": "user", "padding": 1 } }))
        .has("project", &json!({ "statusLine": { "command": "project" } }))
        .has("local", &json!({ "statusLine": { "padding": 3 } }));
    let (settings, own) = tabs.ours();
    assert_eq!((&*own, &settings["statusLine"]["padding"]), ("project", &json!(3)));
    for (flags, expected) in [
        (&["--setting-sources", "user"][..], "user"),
        (&["--setting-sources=project,local"], ""),
        (&["--setting-sources", "user, project"], "project"),
        (&["--setting-sources", ""], ""),
        (&["--setting-sources", "user", "--setting-sources", "project,user"], "project"),
        (&["--restricted"], ""),
    ] {
        let tabs = Tabs { disk: tabs.disk.clone(), flags: vec![], restricted: None }.flags(flags);
        assert_eq!(tabs.with(users_footer).unwrap_or_default(), expected, "{flags:?}");
    }
    for (restricted, expected) in [("1", ""), (" Yes", ""), ("0", "project"), ("", "project")] {
        let tabs = Tabs { disk: tabs.disk.clone(), flags: vec![], restricted: Some(restricted) };
        assert_eq!(tabs.with(users_footer).unwrap_or_default(), expected, "CLAUDE_CODE_RESTRICTED={restricted}");
    }
}

#[test]
fn where_claude_code_wouldnt_run_it_everything_stays_as_it_is() {
    let theirs = |tabs: Tabs, why: WhyTheirs| assert_eq!(tabs.starts(), StatusLine::Theirs(why));
    let off = json!({ "disableAllHooks": true });
    theirs(Tabs::new().has("managed", &footer("company")), WhyTheirs::Managed);
    theirs(Tabs::new().has("managed", &json!({ "allowManagedHooksOnly": true })), WhyTheirs::Managed);
    theirs(Tabs::new().has("managed", &off), WhyTheirs::HooksOff);
    theirs(Tabs::new().has("project", &off), WhyTheirs::HooksOff);
    theirs(Tabs::new().flags(&["--settings", r#"{"disableAllHooks":true}"#]), WhyTheirs::HooksOff);
    theirs(Tabs::new().flags(&["--settings", "/w/mine.json"]), WhyTheirs::OwnSettings);
    theirs(Tabs::new().flags(&["--settings", &footer("flag").to_string()]), WhyTheirs::OwnSettings);
    theirs(Tabs::new().flags(&["--settings"]), WhyTheirs::OwnSettings);
    theirs(Tabs::new().flags(&["--setting-sources", "everything"]), WhyTheirs::BadSources);
    theirs(Tabs::new().flags(&["--setting-sources"]), WhyTheirs::BadSources);
    // More of the company's, in its folder. What is hidden there doesn't count.
    let company = Tabs::new();
    company.disk.put("/etc/claude/managed-settings.d/.old.json", footer("old").to_string());
    assert!(matches!(company.starts(), StatusLine::Ours { .. }));
    company.disk.put("/etc/claude/managed-settings.d/10.json", footer("company").to_string());
    theirs(company, WhyTheirs::Managed);
    // One that isn't read says nothing, and the last one that does counts.
    let on = json!({ "disableAllHooks": false });
    assert!(matches!(Tabs::new().has("project", &off).flags(&["--setting-sources", "user"]).starts(), StatusLine::Ours { .. }));
    assert!(matches!(Tabs::new().has("user", &off).has("local", &on).starts(), StatusLine::Ours { .. }));
}

/// The user's own `--settings` are kept, in their place.
#[test]
fn deckhands_goes_into_settings_that_the_user_gives() {
    for flags in [&["--model", "opus", "--settings", r#"{"model":"x"}"#][..], &["--model", "opus", r#"--settings={"model":"x"}"#]] {
        let StatusLine::Ours { flags: after, .. } = Tabs::new().flags(flags).starts() else { panic!("{flags:?}") };
        assert_eq!((after.len(), &after[..2]), (flags.len(), &["--model".to_string(), "opus".to_string()][..]));
        let settings = after.last().unwrap();
        let settings: Value = serde_json::from_str(settings.strip_prefix("--settings=").unwrap_or(settings)).unwrap();
        assert_eq!((&settings["model"], settings["statusLine"].is_object()), (&json!("x"), true));
    }
}

/// Many keep their settings elsewhere. A pipe there would never end, and what isn't JSON says nothing.
#[test]
fn a_settings_file_can_be_a_link_and_is_never_waited_for() {
    let tabs = Tabs::new();
    tabs.disk.put("/home/ada/dotfiles/claude.json", footer("linked").to_string());
    tabs.disk.link(file("user"), "/home/ada/dotfiles/claude.json");
    tabs.disk.pipe(file("project"));
    tabs.disk.put(file("local"), "{ this is no JSON");
    assert_eq!(tabs.with(users_footer).as_deref(), Some("linked"));
}

/// Whoever put Deckhand's into their settings by hand doesn't get it in itself.
#[test]
fn deckhands_is_never_the_users_own() {
    let ours = "'/opt/Deck hand/deckhand' statusline";
    assert_eq!(Tabs::new().has("user", &footer(&format!("  {ours} "))).with(users_footer), None);
    let theirs = "~/bin/deckhand-wrapper statusline";
    assert_eq!(Tabs::new().has("user", &footer(theirs)).with(users_footer).as_deref(), Some(theirs));
    let other = json!({ "statusLine": { "type": "text", "command": "x" } });
    assert_eq!(Tabs::new().has("user", &other).with(users_footer), None);
}
