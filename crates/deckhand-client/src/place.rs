//! Where the core is, and who asks it.

use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

use deckhand_os::places;
use deckhand_protocol::{
    agent::Integration,
    caller::Caller,
    hello::{Client as Kind, IntegrationHello, PluginHello, ProgramHello},
    id::PluginId,
    text::{Line, Secret, Sha256},
};

use crate::Why;

pub use deckhand_protocol::environment::{SOCKET, TOKEN};

#[derive(Debug, Clone)]
pub struct Place {
    pub socket: PathBuf,
    pub who: Who,
    /// Of this program. A development build has none.
    pub version: Option<Line>,
}

/// What a program says it is. The token proves it, and the core says who that is (`Client::welcome`): if it is somebody of
/// another kind, the link ends before anything is asked.
#[derive(Debug, Clone)]
pub enum Who {
    /// Whoever the token was made for: an agent, a job, or the user's own scripts.
    Program { token: Secret },
    /// Deckhand's part inside an agent.
    Integration { token: Secret, integration: Integration },
    /// The worker of a plugin. `package`: the hash of what was approved.
    Plugin { token: Secret, plugin: PluginId, package: Sha256 },
}

impl Place {
    /// As Deckhand said it to this program, in its environment. Without a socket there it is the one of this user's core.
    pub fn of_this_program(version: Option<Line>) -> Result<Self, Why> {
        let [socket, token] = [env::var_os(SOCKET), env::var_os(TOKEN)];
        let home = || places::account().map(|account| account.home);
        Ok(Self { who: Who::Program { token: token_in(token)? }, socket: socket_in(socket, home)?, version })
    }

    /// Verifies that `socket` is a real Unix socket owned by this user inside a real directory owned
    /// by this user that nobody else can modify (`O_DIRECTORY | O_NOFOLLOW` + `AT_SYMLINK_NOFOLLOW`).
    pub fn check_socket(socket: &Path) -> Result<(), Why> {
        check_socket_for(socket, rustix::process::geteuid().as_raw())
    }

    /// Constructs a `Place` for an explicit socket path after enforcing the same socket ownership
    /// and directory permission checks as [`Self::of_this_program`].
    pub fn trusted(socket: PathBuf, who: Who, version: Option<Line>) -> Result<Self, Why> {
        Self::check_socket(&socket)?;
        Ok(Self { socket, who, version })
    }
}
fn token_in(said: Option<OsString>) -> Result<Secret, Why> {
    said.and_then(|token| token.into_string().ok()).filter(|token| !token.is_empty()).map(Secret::new).ok_or(Why::NoToken)
}
fn socket_in(said: Option<OsString>, home: impl FnOnce() -> Option<PathBuf>) -> Result<PathBuf, Why> {
    match said.filter(|socket| !socket.is_empty()) {
        Some(socket) => Ok(socket.into()),
        None => users_own(&home().ok_or_else(|| Why::NotThere("this user has no home folder".into()))?, rustix::process::geteuid().as_raw()),
    }
}
/// Whoever listens there is sent the token. So it has to be this user's, in a folder that nobody else can put one into.
fn users_own(home: &Path, user: u32) -> Result<PathBuf, Why> {
    let folder = places::run_v2(&places::folders(home).map_err(Why::NotThere)?.run);
    let socket = folder.join(places::CORE_SOCKET);
    check_socket_for(&socket, user)?;
    Ok(socket)
}
fn check_socket_for(socket: &Path, user: u32) -> Result<(), Why> {
    let not_theirs = || Why::NotThere(format!("{} isn't a socket of yours in a folder that only you can change", socket.display()));
    let (Some(folder), Some(name)) = (socket.parent(), socket.file_name()) else {
        return Err(not_theirs());
    };
    let dir = places::SafeDir::open(folder).map_err(|e| match rustix::io::Errno::from_io_error(&e) {
        Some(rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP) => not_theirs(),
        _ => Why::NotThere(format!("{}: {e}", folder.display())),
    })?;
    let entry = dir.stat_entry(name).map_err(|e| Why::NotThere(format!("{}: {e}", socket.display())))?;
    if entry.is_socket && is_only_theirs(user, dir.uid(), dir.mode(), entry.uid) { Ok(()) } else { Err(not_theirs()) }
}
fn is_only_theirs(user: u32, owns_folder: u32, mode: u32, owns_socket: u32) -> bool {
    [owns_folder, owns_socket] == [user; 2] && mode & 0o022 == 0
}

impl Who {
    pub(crate) fn hello(&self) -> Kind {
        match self.clone() {
            Self::Program { token } => Kind::Program(ProgramHello { token }),
            Self::Integration { token, integration } => Kind::Integration(IntegrationHello { token, integration }),
            Self::Plugin { token, package, .. } => Kind::Plugin(PluginHello { token, package }),
        }
    }
    /// Whether the core may take it for this one. Never for the user themselves.
    pub(crate) fn can_be(&self, caller: &Caller) -> bool {
        match self {
            Self::Program { .. } => matches!(caller, Caller::Agent { .. } | Caller::Script {} | Caller::Sandboxed { .. }),
            Self::Integration { .. } => matches!(caller, Caller::Agent { .. }),
            Self::Plugin { plugin, .. } => matches!(caller, Caller::Plugin { plugin: of } if of == plugin),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use deckhand_protocol::caller::AgentRole;

    use super::*;

    #[test]
    fn without_a_token_it_says_which_variable_is_missing() {
        for none in [None, Some("".into())] {
            let why = token_in(none).unwrap_err();
            assert_eq!(why, Why::NoToken);
            assert!(why.to_string().contains("DECKHAND_TOKEN is not set"), "{why}");
        }
        assert_eq!(token_in(Some("t".into())).unwrap().reveal(), "t");
    }

    /// Without a socket in the environment, it is the one of the user's core: only if nobody else can have put it there.
    #[test]
    fn the_token_goes_only_to_a_socket_of_the_users_own() {
        assert_eq!(socket_in(Some("/said.sock".into()), || panic!("nobody asks for it")), Ok("/said.sock".into()));
        let root = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let home = root.path().canonicalize().unwrap();
        let us = rustix::process::geteuid().as_raw();
        let found = || socket_in(Some("".into()), || Some(home.clone()));
        assert!(matches!(found(), Err(Why::NotThere(_))), "there is none yet");

        let folder = places::prepare_run(&places::folders(&home).unwrap().run).unwrap();
        let _core = deckhand_os::sock::listen(&folder.join(places::CORE_SOCKET)).unwrap();
        assert_eq!(found(), Ok(folder.join("core.sock")));
        assert_eq!(users_own(&home, us), found());
        assert!(matches!(users_own(&home, us + 1), Err(Why::NotThere(_))), "both are somebody else's");
        let whose = [(1, 0o700, 1), (2, 0o700, 1), (1, 0o700, 2), (1, 0o720, 1), (1, 0o702, 1)];
        assert_eq!(whose.map(|(folder, mode, socket)| is_only_theirs(1, folder, mode, socket)), [true, false, false, false, false]);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(found(), Err(Why::NotThere(_))), "others could put theirs there");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        fs::rename(folder.join("core.sock"), folder.join("other.sock")).unwrap();
        std::os::unix::fs::symlink("other.sock", folder.join("core.sock")).unwrap();
        assert!(matches!(found(), Err(Why::NotThere(_))), "a link leads elsewhere");
    }

    #[test]
    fn nobody_is_taken_for_somebody_of_another_kind() {
        let token = || Secret::new("hunter2");
        let notes: PluginId = "notes".parse().unwrap();
        let program = Who::Program { token: token() };
        let plugin = Who::Plugin { token: token(), plugin: notes.clone(), package: Sha256([5; 32]) };
        let integration = serde_json::from_value(serde_json::json!({ "harness": "claude", "version": "1", "tools": [], "abilities": [] })).unwrap();
        let integration = Who::Integration { token: token(), integration };
        let agent = Caller::Agent { agent: "agt_1".parse().unwrap(), role: AgentRole::TabAgent };
        assert!(integration.can_be(&agent) && program.can_be(&agent) && !plugin.can_be(&agent));
        assert!(!integration.can_be(&Caller::Script {}), "it is a part of an agent, and no script's token makes it one");
        assert!(!format!("{program:?}{plugin:?}").contains("hunter2"));
        let user = [Caller::UserHere {}, Caller::Core {}];
        assert!(user.iter().all(|caller| ![&program, &plugin, &integration].iter().any(|who| who.can_be(caller))));
        assert!(program.can_be(&Caller::Script {}) && !plugin.can_be(&Caller::Script {}));
        let other = Caller::Plugin { plugin: "other".parse().unwrap() };
        assert!(plugin.can_be(&Caller::Plugin { plugin: notes }) && !plugin.can_be(&other) && !program.can_be(&other));
    }
}
