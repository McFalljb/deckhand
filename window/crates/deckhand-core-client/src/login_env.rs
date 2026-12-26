//! The user's environment for a window that was opened from the Dock, the Finder or by `open`. The system gives such a program
//! hardly any, so it asks the user's login shell for theirs, before anything else runs. Nothing here prints or logs a value.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use deckhand_protocol::environment::is_claudes;

use crate::env::{Env, Hook, env_users};
use crate::run::{Variables, run};

/// How long the shell may take, each time that it is asked.
pub const WITHIN: Duration = Duration::from_secs(4);
/// Around its answer. The shell is told the two halves, so whoever repeats what it was told says no mark.
const MARK: [&str; 2] = ["__deckhand_", "env_7f3a9c__"];
/// All that is on the `PATH` of a program that the system started.
const SYSTEMS: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
/// Of the shell that was asked, and not of the user.
const SHELLS: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];
/// Only a program that Claude Code started has one of these.
const FROM_CLAUDE: [&str; 3] = ["CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID"];

#[derive(Debug, PartialEq, Eq)]
pub struct LoginEnv {
    /// It was opened from the Dock or the like, so the shell was asked.
    pub gui: bool,
    pub env: Variables,
}

/// This process's own, but for a name that isn't one.
pub fn of_this_process() -> Variables {
    std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok().filter(|name| !name.contains('='))?, value))).collect()
}

/// What this process's environment should be. `now`: what it was started with, by `parent`. `asks`: [`ask`], or a test's.
pub fn startup(env: &Env, now: &Variables, parent: i32, asks: &dyn Fn(&Path, &Variables) -> Option<Variables>) -> LoginEnv {
    let from_claude = FROM_CLAUDE.iter().any(|name| now.contains_key(*name));
    let gui = match env.get("DECKHAND_GUI_LAUNCH").as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => !env.autotest() && (parent == 1 || is_bare(&folders(now)) || from_claude),
    };
    let own = without(now, is_claudes);
    if !gui {
        return LoginEnv { gui, env: own };
    }
    // What a session of Claude Code was set to is that session's. The user's own is what the shell says
    let asked = if from_claude { without(&own, |name| name.starts_with("CLAUDE_")) } else { own.clone() };
    let shell = env.get("SHELL").filter(|shell| shell.starts_with('/')).unwrap_or_else(|| "/bin/zsh".into());
    let usual = usual_folders(env);
    let env = match asks(Path::new(&shell), &asked) {
        Some(shells) => merged(asked, shells, &usual),
        None => merged(own, Variables::new(), &usual),
    };
    LoginEnv { gui, env }
}

fn without(all: &Variables, goes: impl Fn(&str) -> bool) -> Variables {
    all.iter().filter(|(name, _)| !goes(name)).map(|(name, value)| (name.clone(), value.clone())).collect()
}

/// As in a terminal: what the shell says counts, and what it doesn't name stays. `PATH` is the shell's, then what was on it here.
/// If the shell didn't make one, the usual folders come behind it.
fn merged(mut all: Variables, shells: Variables, usual: &[PathBuf]) -> Variables {
    let (theirs, own) = (folders(&shells), folders(&all));
    let more: Vec<_> = if is_bare(&theirs) { usual.iter().filter(|folder| folder.is_dir()).cloned().collect() } else { vec![] };
    all.extend(shells);
    let mut seen = BTreeSet::new();
    let path = theirs.into_iter().chain(own).chain(more).filter(|folder| seen.insert(folder.clone()));
    all.insert("PATH".into(), std::env::join_paths(path).expect("each comes from such a list, or has no colon"));
    all
}

fn folders(all: &Variables) -> Vec<PathBuf> {
    all.get("PATH").into_iter().flat_map(std::env::split_paths).filter(|folder| !folder.as_os_str().is_empty()).collect()
}
fn is_bare(path: &[PathBuf]) -> bool {
    path.iter().all(|folder| SYSTEMS.iter().any(|system| folder == Path::new(system)))
}

/// Where agents and what they need are mostly installed.
fn usual_folders(env: &Env) -> Vec<PathBuf> {
    if let Some(folders) = env.hook_lookup(Hook::PathDirs) {
        return std::env::split_paths(&folders).collect();
    }
    let whole = |name: &str| env.get(name).map(PathBuf::from).filter(|folder| folder.is_absolute());
    let pi = whole("PI_CODING_AGENT_DIR").map(|folder| folder.join("bin"));
    let below_home = [".pi/agent/bin", ".local/bin", ".npm-global/bin", ".volta/bin", ".bun/bin"];
    let homes = whole("HOME").into_iter().flat_map(|home| below_home.map(|folder| home.join(folder)));
    let all = pi.into_iter().chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from)).chain(homes);
    all.filter(|folder| !folder.as_os_str().as_bytes().contains(&b':')).collect()
}

/// What the user's login shell has in its environment. `None`: it doesn't say, or takes too long.
pub fn ask(shell: &Path, with: &Variables, within: Duration) -> Option<Variables> {
    let [a, b] = MARK;
    let says = format!("printf '%s%s' {a} {b}; /usr/bin/env -0; printf '%s%s' {a} {b}");
    // As in a terminal first. A start file that becomes another shell (`exec zsh` in `~/.bashrc`) forgets what was asked, and then
    // only the login's own files are read. One that ended badly isn't asked again: its files would begin everything a second time.
    for how in [&["-i", "-l", "-c"][..], &["-l", "-c"]] {
        let arguments: Vec<_> = how.iter().copied().chain([says.as_str()]).map(OsStr::new).collect();
        let said = run(shell, &arguments, with, false, within).ok()?;
        let answer = read(&said.out);
        if answer.is_some() || said.exit.signal.is_some() {
            return answer.filter(|all| all.contains_key("PATH")); // (without one it is of no use, and would be the same again)
        }
    }
    None
}

/// What stands between the marks. `None`: not all of it is there.
fn read(out: &[u8]) -> Option<Variables> {
    let mark = MARK.concat();
    let find = |from: &[u8]| from.windows(mark.len()).position(|at| at == mark.as_bytes());
    let after = &out[find(out)? + mark.len()..];
    let all = after[..find(after)?].split(|byte| *byte == 0).filter_map(|one| {
        let at = one.iter().position(|byte| *byte == b'=')?;
        let name = str::from_utf8(&one[..at]).ok().filter(|name| !name.is_empty())?;
        Some((name.to_owned(), OsStr::from_bytes(&one[at + 1..]).to_owned()))
    });
    Some(all.filter(|(name, _)| !SHELLS.contains(&name.as_str()) && env_users(name)).collect())
}

/// Makes this process's environment that one.
///
/// # Safety
/// No other thread runs yet: the environment has no lock.
pub unsafe fn apply(wanted: &Variables) {
    for name in of_this_process().keys().filter(|name| !wanted.contains_key(*name)) {
        // SAFETY: as the caller says.
        unsafe { std::env::remove_var(name) };
    }
    for (name, value) in wanted {
        // SAFETY: as the caller says.
        unsafe { std::env::set_var(name, value) };
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::process::Command;

    use super::*;
    use crate::program;

    fn vars(all: &[(&str, &str)]) -> Variables {
        all.iter().map(|(name, value)| (name.to_string(), value.into())).collect()
    }
    /// What a start makes of it, and what the shell was started with, if it was asked.
    fn begun(hooks: bool, now: &[(&str, &str)], parent: i32, says: Option<&[(&str, &str)]>) -> (LoginEnv, Option<Variables>) {
        let asked = RefCell::new(None);
        let login = startup(&Env::fixed(hooks, now), &vars(now), parent, &|shell, with| {
            assert_eq!(shell, Path::new("/the/shell"));
            assert!(asked.replace(Some(with.clone())).is_none(), "asked twice");
            says.map(vars)
        });
        (login, asked.into_inner())
    }

    #[test]
    fn only_a_window_that_was_opened_from_the_dock_asks_the_shell() {
        let (terminal, dock) = (("PATH", "/opt/x:/usr/bin"), ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"));
        let shell = ("SHELL", "/the/shell");
        for (hooks, now, parent, gui) in [
            (false, vec![terminal], 500, false),
            (false, vec![terminal], 1, true),
            (false, vec![dock], 500, true),
            (false, vec![], 500, true),
            (false, vec![terminal, ("CLAUDE_PID", "9")], 500, true),
            (false, vec![terminal, ("CLAUDECODE", "1")], 500, false), // (every program of such a session has it, a terminal too)
            (false, vec![terminal, ("DECKHAND_GUI_LAUNCH", "1")], 500, true),
            (false, vec![dock, ("DECKHAND_GUI_LAUNCH", "0")], 1, false),
            (true, vec![dock, ("DECKHAND_SCRIPT", "s")], 1, false), // (a scene)
            (true, vec![dock, ("DECKHAND_SCRIPT", "s"), ("DECKHAND_GUI_LAUNCH", "1")], 1, true),
        ] {
            let (login, asked) = begun(hooks, &[&now[..], &[shell]].concat(), parent, Some(&[("PATH", "/shells")]));
            assert_eq!((login.gui, asked.is_some()), (gui, gui), "{now:?} {parent}");
        }
        let (login, _) = begun(false, &[terminal, ("CLAUDECODE", "1"), ("CLAUDE_EFFORT", "high")], 500, None);
        assert_eq!(login.env, vars(&[terminal, ("CLAUDE_EFFORT", "high")]), "a terminal's stays, but for the session it was in");
    }

    #[test]
    fn what_the_shell_says_counts_as_in_a_terminal() {
        let folder = tempfile::tempdir().unwrap();
        let usual = folder.path().join("bin");
        std::fs::create_dir(&usual).unwrap();
        let usual = usual.to_str().unwrap();
        let (dirs, gone) = (format!("{usual}:/usr/bin"), folder.path().join("gone"));
        let now = [
            ("SHELL", "/the/shell"),
            ("PATH", "/usr/bin:/bin"),
            ("SSH_AUTH_SOCK", "launchd's"),
            ("KEPT", "k"),
            ("CLAUDE_PID", "9"),
            ("CLAUDE_EFFORT", "high"),
            ("DECKHAND_PATH_DIRS", &format!("{dirs}:{}", gone.display())),
        ];
        let of = |says| {
            let (login, asked) = begun(true, &now, 500, says);
            let has = |name: &str| login.env.get(name).map(|value| value.to_str().unwrap().to_owned());
            (["PATH", "SSH_AUTH_SOCK", "KEPT", "NEW", "CLAUDE_PID", "CLAUDE_EFFORT"].map(has), asked.unwrap())
        };
        let some = |value: &str| Some(value.to_string());
        let (all, asked) = of(Some(&[("PATH", "/shells:/usr/bin"), ("SSH_AUTH_SOCK", "the shell's"), ("NEW", "n")]));
        assert_eq!(all, [some("/shells:/usr/bin:/bin"), some("the shell's"), some("k"), some("n"), None, None]);
        assert!(!asked.contains_key("CLAUDE_PID") && !asked.contains_key("CLAUDE_EFFORT"), "the session's, and not the user's");
        // the shell has no `PATH` of the user's: the usual folders that are there come behind it
        let (all, _) = of(Some(&[("PATH", "/bin"), ("NEW", "n")]));
        assert_eq!(all, [Some(format!("/bin:/usr/bin:{usual}")), some("launchd's"), some("k"), some("n"), None, None]);
        let (all, _) = of(None);
        assert_eq!(all, [Some(format!("/usr/bin:/bin:{usual}")), some("launchd's"), some("k"), None, None, some("high")]);

        let of_a_user = usual_folders(&Env::fixed(false, &[("HOME", "/home/ada"), ("PI_CODING_AGENT_DIR", "/pi"), ("DECKHAND_PATH_DIRS", "/hook")]));
        let all = "/pi/bin /opt/homebrew/bin /usr/local/bin /home/ada/.pi/agent/bin /home/ada/.local/bin /home/ada/.npm-global/bin /home/ada/.volta/bin /home/ada/.bun/bin";
        assert_eq!(of_a_user, all.split(' ').map(PathBuf::from).collect::<Vec<_>>());
    }

    #[test]
    fn nothing_that_says_who_a_program_is_comes_from_the_shell() {
        let mark = MARK.concat();
        let said = |all: &[&str]| read(format!("noise{mark}{}\0{mark}more", all.join("\0")).as_bytes());
        let not_the_users = ["PWD=/x", "OLDPWD=/", "SHLVL=2", "_=/usr/bin/env", "CLAUDECODE=1", "CLAUDE_CODE_SESSION_ID=2", concat!("DECKHAND_TOKEN", "=t"), "PI_DESK_X=1", "=x", "no value"];
        let hooks: Vec<_> = crate::env::HOOK_ENV.iter().chain(crate::env::DEV_KNOBS).map(|name| format!("{name}=1")).collect();
        let users = ["PATH=/a:/b", "TWO=1=2", "EMPTY=", "LINES=a\nb", "CLAUDE_CONFIG_DIR=/c", "DECKHAND_SIGN_IDENTITY=me"];
        let all: Vec<_> = not_the_users.into_iter().chain(hooks.iter().map(String::as_str)).chain(users).collect();
        let wanted = [("PATH", "/a:/b"), ("TWO", "1=2"), ("EMPTY", ""), ("LINES", "a\nb"), ("CLAUDE_CONFIG_DIR", "/c"), ("DECKHAND_SIGN_IDENTITY", "me")];
        assert_eq!(said(&all), Some(vars(&wanted)));
        assert_eq!(read(format!("{mark}PATH=/a\0").as_bytes()), None, "it was cut off");
    }

    /// Never the user's own: a script in a folder of the test's, which writes down each time that it is asked.
    fn stand_in(folder: &Path, body: &str) -> PathBuf {
        let shell = folder.join("shell");
        let asked = folder.join("asked");
        let _ = std::fs::remove_file(&asked);
        program::write(&shell, &format!("#!/bin/sh\necho \"$1\" >> '{}'\nfor last; do :; done\n{body}\n", asked.display()));
        shell
    }

    #[test]
    fn a_shell_is_asked_as_in_a_terminal_and_then_without_its_own_files() {
        let folder = tempfile::tempdir().unwrap();
        let with: Variables = vars(&[("PATH", "/usr/bin:/bin"), ("KEY", "k")]).into_iter().chain([("ODD".to_string(), OsString::from(OsStr::from_bytes(b"\xff")))]).collect();
        let long = Duration::from_secs(60);
        for (body, within, answers, times) in [
            // (one that repeats what it was told says no mark by that)
            ("echo \"$last\"; eval \"$last\"", long, true, "-i\n"),
            ("[ $1 = -i ] && exec /bin/sh -c 'echo another'; eval \"$last\"", long, true, "-i\n-l\n"),
            ("exit 1", long, false, "-i\n-l\n"),
            ("unset PATH; eval \"$last\"", long, false, "-i\n"),
            ("kill -KILL $$", long, false, "-i\n"),
            ("eval \"$last\"; kill -KILL $$", long, true, "-i\n"),
            ("sleep 20", Duration::from_millis(500), false, "-i\n"),
        ] {
            let said = ask(&stand_in(folder.path(), body), &with, within);
            assert_eq!(said, answers.then(|| with.clone()), "{body}");
            // (on a busy machine even the first can be too late to write that down)
            let asked = std::fs::read_to_string(folder.path().join("asked")).unwrap_or_default();
            assert!(asked == times || within < long && asked.is_empty(), "{body}: {asked}");
        }
        assert_eq!(ask(&folder.path().join("gone"), &with, long), None);
    }

    /// In a process of its own, since it changes its environment. After it there is no other thread than before, and neither after a
    /// shell that took too long.
    #[test]
    fn a_start_from_the_dock_has_the_environment_of_the_shell() {
        const CHILD: &str = "A_TEST_STARTED_THIS";
        let threads = || deckhand_os::process::threads().unwrap();
        if let Some(folder) = std::env::var_os(CHILD) {
            let before = threads();
            assert_eq!(ask(&Path::new(&folder).join("slow"), &of_this_process(), Duration::from_millis(500)), None);
            assert_eq!(threads(), before);
            // SAFETY: the other thread of this process only waits for this one.
            assert!(unsafe { crate::login_env_startup(false) }.gui);
            assert_eq!(threads(), before);
            assert_eq!(std::env::var("PATH").as_deref(), Ok("/shells:/usr/bin:/bin"));
            assert_eq!((std::env::var("NEW").as_deref(), std::env::var_os("CLAUDECODE")), (Ok("n"), None));
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let shell = stand_in(folder.path(), "export PATH=/shells NEW=n; eval \"$last\"");
        program::write(&folder.path().join("slow"), "#!/bin/sh\nsleep 20 &\nsleep 20\n");
        let name = "login_env::tests::a_start_from_the_dock_has_the_environment_of_the_shell";
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args([name, "--exact", "--test-threads=1"]).env_clear().env(CHILD, folder.path()).env("HOME", folder.path()).env("SHELL", shell).env("PATH", "/usr/bin:/bin");
        let done = child.env("CLAUDECODE", "1").env("BAD", OsStr::from_bytes(b"\xff")).output().unwrap();
        assert!(done.status.success() && String::from_utf8_lossy(&done.stdout).contains("1 passed"), "{done:?}");
    }
}
