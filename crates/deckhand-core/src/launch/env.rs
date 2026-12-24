//! What a program finds in its environment, worked out from what it is for, and from nothing else.

use std::collections::BTreeMap;

/// Where a program that Deckhand started reaches it, and as whom.
pub const SOCKET: &str = "DECKHAND_SOCKET";
pub const TOKEN: &str = "DECKHAND_TOKEN";

/// The user's own environment, as their login shell has it.
pub type UsersOwn = BTreeMap<String, String>;

/// What it is for.
#[derive(Clone, PartialEq, Eq)]
pub enum For {
    /// The user, who sits at it: a shell, an agent. It has all that is theirs.
    User,
    /// Nobody is there: a job, its script, a service, a program of a plugin's. It has only what every program needs, and the
    /// names of the user's in `passes` that whoever approved it saw. `path`: where it looks for programs, if not where the
    /// user does. What only one program needs isn't here: whoever starts that passes it by name.
    Nobody { path: Option<String>, passes: Vec<String> },
}
/// `sets` counts more than what is the user's: a value, or that it is to have none.
#[derive(Clone, PartialEq, Eq)]
pub struct Env {
    pub is_for: For,
    pub sets: BTreeMap<String, Option<String>>,
}

const FOR_ALL: [&str; 6] = ["HOME", "USER", "LOGNAME", "LANG", "TMPDIR", "SHELL"];
const PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Which terminal Deckhand itself was started from.
const TERMINALS: [&str; 11] = ["TERM", "COLORTERM", "STY", "TERM_PROGRAM*", "LC_TERMINAL*", "TMUX*", "KITTY_*", "GHOSTTY_*", "ITERM_*", "WEZTERM_*", "VTE_*"];
/// What a running Claude Code tells the programs that it starts: which session they are in, and how to reach it.
const CLAUDES: [&str; 11] = [
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_PID",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_REMOTE_SESSION_ID",
    "CLAUDE_JOB_DIR",
    "CLAUDE_CODE_SESSION_*",
    "CLAUDE_CODE_MESSAGING_*",
];
/// What Deckhand sets for its own, and an earlier one did. **Exactly these:** the user can have a `DECKHAND_…` of their own.
const OURS: [&str; 28] = [
    SOCKET,
    TOKEN,
    "DECKHAND_CONTROL_TOKEN",
    "DECKHAND_SHOTS_DIR",
    "DECKHAND_CLAUDE_TOKEN",
    "DECKHAND_CLAUDE_TAB",
    "DECKHAND_CLAUDE_ACCOUNT",
    "DECKHAND_CLAUDE_READONLY",
    "DECKHAND_CLI",
    "DECKHAND_CODEX_ACCOUNT",
    "DECKHAND_COPILOT_SESSION",
    "DECKHAND_STATUSLINE_USER",
    "DECKHAND_STATUSLINE_DEPTH",
    "DECKHAND_APP",
    "DECKHAND_NOTES_DIR",
    "DECKHAND_EXPECT_CWD",
    "DECKHAND_EXPECT_DEV_INO",
    "DECKHAND_JOB",
    "DECKHAND_RUN",
    "DECKHAND_RUN_DIR",
    "DECKHAND_SCHEDULED_AT",
    "DECKHAND_STEPS_DIR",
    "DECKHAND_PREV",
    "DECKHAND_NO_TOOLS",
    "DECKHAND_AGY_MANAGED_ONLY",
    "DECKHAND_GUI_LAUNCH",
    "PI_KIT_READONLY",
    "PI_KIT_NOTES_DIR",
];

/// Whether a list has this name. One that ends in `*` stands for all that begin so.
fn is_in(names: &[&str], name: &str) -> bool {
    names.iter().any(|it| it.strip_suffix('*').map_or(*it == name, |begins| name.starts_with(begins)))
}

/// All of a program's environment. `own` is what `launch` gives it, and nobody else can.
pub(super) fn of(users: &UsersOwn, env: Env, own: BTreeMap<&str, String>) -> BTreeMap<String, String> {
    let users_have = |name: &str| users.get(name).filter(|_| !is_in(&CLAUDES, name) && !is_in(&OURS, name)).cloned();
    let is_for_user = env.is_for == For::User;
    let mut all = BTreeMap::new();
    match env.is_for {
        For::User => {
            all.extend(users.keys().filter(|name| !is_in(&TERMINALS, name)).filter_map(|name| Some((name.clone(), users_have(name)?))));
            all.extend([("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "Deckhand")].map(|(name, is)| (name.into(), is.into())));
            // (Pi doesn't know this terminal, and would print a link as plain text, broken over rows. Never `FORCE_HYPERLINK`:
            // some programs would write links into pipes and files, too.)
            all.entry("PI_HYPERLINKS".into()).or_insert("1".into());
        }
        For::Nobody { path, passes } => {
            all.extend(FOR_ALL.iter().filter_map(|name| Some((name.to_string(), users_have(name)?))));
            all.insert("PATH".into(), path.or(users_have("PATH")).filter(|path| !path.is_empty()).unwrap_or(PATH.into()));
            for name in passes {
                if let (false, Some(is)) = (all.contains_key(&name), users_have(&name)) {
                    all.insert(name, is);
                }
            }
        }
    }
    for (name, is) in env.sets {
        match is {
            Some(is) => drop(all.insert(name, is)),
            None => drop(all.remove(&name)),
        }
    }
    // An app that was opened from the Dock has no language, and then its programs take every text for ASCII.
    if is_for_user && !["LANG", "LC_ALL", "LC_CTYPE"].iter().any(|name| all.get(*name).is_some_and(|is| !is.is_empty())) {
        all.insert("LANG".into(), "en_US.UTF-8".into());
    }
    all.extend(own.into_iter().map(|(name, is)| (name.into(), is)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(all: &[(&str, &str)]) -> UsersOwn {
        all.iter().map(|(name, is)| (name.to_string(), is.to_string())).collect()
    }
    fn for_user(users: &[(&str, &str)], sets: &[(&str, Option<&str>)]) -> UsersOwn {
        let sets = sets.iter().map(|(name, is)| (name.to_string(), is.map(String::from))).collect();
        of(&map(users), Env { is_for: For::User, sets }, BTreeMap::new())
    }
    /// What every program of the user's has, whatever they have themselves.
    const ALWAYS: [(&str, &str); 5] = [("COLORTERM", "truecolor"), ("LANG", "en_US.UTF-8"), ("PI_HYPERLINKS", "1"), ("TERM", "xterm-256color"), ("TERM_PROGRAM", "Deckhand")];

    /// v1's own cases, and what is nearly called so and stays the user's.
    #[test]
    fn the_user_has_all_that_is_theirs_and_nothing_that_isnt() {
        assert_eq!(for_user(&[], &[]), map(&ALWAYS));
        let theirs = [
            ("PATH", "/home/ada/bin"),
            ("DECKHAND_SIGN_IDENTITY", "ada"),
            ("DECKHAND_RELEASE", "1"),
            ("DECKHAND_CEF_SHARED_TEXTURE", "0"),
            ("CLAUDE_CONFIG_DIR", "/w/claude"),
            ("CLAUDE_CODE_SESSIONEND_HOOKS_TIMEOUT_MS", "5"),
            ("CLAUDE_EFFORT", "high"),
            ("ANTHROPIC_API_KEY", "k"),
            ("TERMINFO", "/t"),
            ("STYLE", "x"),
            ("PI_KIT_OTHER", "1"),
            ("BASH_FUNC_f%%", "() { :\n}"),
        ];
        let others = [
            ("TERM", "xterm-ghostty"),
            ("TERM_PROGRAM_VERSION", "1"),
            ("LC_TERMINAL", "iTerm2"),
            ("TMUX", "/tmp/tmux"),
            ("TMUX_PANE", "%1"),
            ("STY", "1.x"),
            ("COLORTERM", "x"),
            ("KITTY_WINDOW_ID", "1"),
            ("GHOSTTY_BIN_DIR", "/g"),
            ("ITERM_SESSION_ID", "1"),
            ("WEZTERM_PANE", "1"),
            ("VTE_VERSION", "1"),
        ];
        assert_eq!(for_user(&[&theirs[..], &others].concat(), &[]), map(&[&theirs[..], &ALWAYS].concat()));
    }

    /// The names once more, as v1 has them (`DESK_SET_ENV`, `DESK_WORKAROUND_ENV`, the two lists of `login_env.odin`, `child_env`,
    /// `jobs_script.odin`). Nobody inherits one, also not who asks for it by name. What is nearly called so is the user's.
    #[test]
    fn who_a_program_is_and_where_it_runs_is_never_inherited() {
        let deckhands = "SOCKET TOKEN CONTROL_TOKEN SHOTS_DIR CLAUDE_TOKEN CLAUDE_TAB CLAUDE_ACCOUNT CLI CODEX_ACCOUNT COPILOT_SESSION CLAUDE_READONLY \
            STATUSLINE_USER STATUSLINE_DEPTH APP NOTES_DIR EXPECT_CWD EXPECT_DEV_INO JOB RUN RUN_DIR SCHEDULED_AT NO_TOOLS AGY_MANAGED_ONLY GUI_LAUNCH \
            STEPS_DIR PREV";
        let others = "PI_KIT_READONLY PI_KIT_NOTES_DIR \
            CLAUDECODE CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_ENTRYPOINT CLAUDE_CODE_EXECPATH CLAUDE_PID CLAUDE_CODE_SSE_PORT CLAUDE_CODE_BRIDGE_SESSION_ID \
            CLAUDE_CODE_REMOTE_SESSION_ID CLAUDE_JOB_DIR";
        let exactly: Vec<_> = deckhands.split_whitespace().map(|name| format!("DECKHAND_{name}")).chain(others.split_whitespace().map(String::from)).collect();
        let begin_so = ["CLAUDE_CODE_SESSION_", "CLAUDE_CODE_MESSAGING_"];
        assert_eq!(OURS.len() + CLAUDES.len(), exactly.len() + begin_so.len(), "a name is in one list only: there, or here");

        let nearly = exactly.iter().flat_map(|name| [format!("{name}_2"), format!("MY_{name}"), name[..name.len() - 1].into()]);
        let nearly = nearly.chain(begin_so.map(|name| name.trim_end_matches('_').into())).chain(["DECKHAND_CEF_SHARED_TEXTURE".into()]);
        let theirs: UsersOwn = nearly.map(|name| (name, "1".into())).collect();
        let never = exactly.iter().cloned().chain(begin_so.iter().flat_map(|name| [format!("{name}ID"), format!("{name}X")]));
        let has: UsersOwn = theirs.clone().into_iter().chain(never.map(|name| (name, "1".into()))).collect();
        assert_eq!(of(&has, Env { is_for: For::User, sets: BTreeMap::new() }, BTreeMap::new()), theirs.clone().into_iter().chain(map(&ALWAYS)).collect());
        let nobody = Env { is_for: For::Nobody { path: None, passes: has.keys().cloned().collect() }, sets: BTreeMap::new() };
        assert_eq!(of(&has, nobody, BTreeMap::new()), theirs.into_iter().chain(map(&[("PATH", PATH)])).collect());
    }

    #[test]
    fn a_language_is_there_and_links_can_be_switched_off() {
        for (users, lang) in [
            (vec![("LANG", "")], Some("en_US.UTF-8")),
            (vec![("LANG", ""), ("LC_ALL", ""), ("LC_CTYPE", "")], Some("en_US.UTF-8")),
            (vec![("LANG", "de_DE.UTF-8")], Some("de_DE.UTF-8")),
            (vec![("LC_ALL", "C")], None),
            (vec![("LC_CTYPE", "UTF-8")], None),
        ] {
            assert_eq!(for_user(&users, &[]).get("LANG").map(String::as_str), lang, "{users:?}");
        }
        assert_eq!(for_user(&[("PI_HYPERLINKS", "0")], &[])["PI_HYPERLINKS"], "0");
    }

    /// An account has a home of its own, or the one that is there without any.
    #[test]
    fn what_is_set_takes_the_place_of_the_users() {
        let users = [("CLAUDE_CONFIG_DIR", "/w/claude"), ("CODEX_HOME", "/w/codex")];
        let all = for_user(&users, &[("CLAUDE_CONFIG_DIR", Some("/w/second")), ("CODEX_HOME", None), ("LANG", Some("C"))]);
        assert_eq!((all["CLAUDE_CONFIG_DIR"].as_str(), all.get("CODEX_HOME"), all["LANG"].as_str()), ("/w/second", None, "C"));
        // But nobody sets who a program is.
        let sets = [(TOKEN.to_string(), Some("mine".to_string()))].into();
        assert_eq!(of(&map(&[]), Env { is_for: For::User, sets }, [(TOKEN, "its own".into())].into())[TOKEN], "its own");
    }

    /// A job, a script, a service and a plugin's program: what each program needs, and what somebody has approved.
    #[test]
    fn where_nobody_sits_a_program_has_little() {
        let basics = [("HOME", "/home/ada"), ("USER", "ada"), ("LOGNAME", "ada"), ("LANG", "C"), ("TMPDIR", "/t"), ("SHELL", "/bin/zsh")];
        let users = [&basics[..], &[("PATH", "/home/ada/bin"), ("API_KEY", "k"), ("OTHER_KEY", "o"), ("EDITOR", "vi")]].concat();
        let has = |path: Option<&str>, passes: &[&str], sets: &[(&str, &str)]| {
            let is_for = For::Nobody { path: path.map(String::from), passes: passes.iter().map(|name| name.to_string()).collect() };
            let sets = sets.iter().map(|(name, is)| (name.to_string(), Some(is.to_string()))).collect();
            of(&map(&users), Env { is_for, sets }, BTreeMap::new())
        };
        let with = |more: &[(&str, &str)]| map(&[&basics[..], more].concat());
        assert_eq!(has(None, &[], &[]), with(&[("PATH", "/home/ada/bin")]));
        assert_eq!(has(Some("/jobs/bin"), &["API_KEY", "GONE", "PATH"], &[]), with(&[("PATH", "/jobs/bin"), ("API_KEY", "k")]), "a name that is there already isn't replaced");
        assert_eq!(has(Some(""), &[], &[("HOME", "/h"), ("DECKHAND_JOB", "j")]), {
            let mut all = with(&[("PATH", PATH), ("DECKHAND_JOB", "j")]);
            all.insert("HOME".into(), "/h".into());
            all
        });
    }
}
