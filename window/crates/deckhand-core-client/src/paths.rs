//! Where this user's Deckhand is, and the core that this app brings along.

use std::fs;
use std::path::{Path, PathBuf};

use deckhand_os::places::{self, Folders};

use crate::env::{Env, Hook};

pub const HOLDER_BIN: &str = "deckhand-core";
pub const CORE_SERVE_BIN: &str = "deckhand-core-serve";
pub const CORE_APP: &str = "Deckhand Core.app";
/// Whether this is a test's program (`test-support`, which only `[dev-dependencies]` turn on).
const TESTS: bool = cfg!(any(test, feature = "test-support"));

/// Stops a test that was about to get this user's own home or data folder, where their Deckhand may be
/// running: it is to say a folder of its own, with HOME or DECKHAND_DATA_DIR in an `Env::fixed(true, ..)`.
fn not_this_users(path: &Path) {
    if !TESTS {
        return;
    }
    let Some(places::Account { home, .. }) = places::account() else { return };
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (home, path) = (real(&home), real(path));
    assert!(path != home && places::data_folders(&home).iter().all(|own| !path.starts_with(real(own))), "a test asked for this user's own folder ({}): give it a temporary one", path.display());
}

/// The home directory of the real uid's account, or None. A test never gets it.
pub fn account_home() -> Option<String> {
    let home = places::account()?.home.into_os_string().into_string().ok()?;
    not_this_users(Path::new(&home));
    Some(home)
}

/// The home the data dir lives under (data_home). A release build: the account's (the user
/// database), never $HOME, so an environment can't move the data dir, the runtime socket or the
/// holder. Test builds: $HOME (scenes run with a fake one).
pub fn data_home(env: &Env) -> Option<String> {
    data_home_of(env, account_home).inspect(|home| not_this_users(Path::new(home)))
}

fn data_home_of(env: &Env, account: impl FnOnce() -> Option<String>) -> Option<String> {
    let home = if env.test_hooks { env.get("HOME") } else { account() };
    home.filter(|h| h.starts_with('/'))
}

/// Where this user's Deckhand is, found out without making anything. An error: it can't be told, and nothing may begin. **To be
/// asked once:** the answer can change when an old Deckhand ends. Test builds: DECKHAND_DATA_DIR and DECKHAND_RUNTIME_DIR (hooks)
/// count first, and with the data dir given nobody asks for a home.
pub fn folders(env: &Env) -> Result<Folders, String> {
    let hook = |h| env.hook_lookup(h).filter(|d| !d.is_empty()).map(PathBuf::from);
    let mut at = match hook(Hook::DataDir) {
        Some(data) => Folders { run: data.join("run"), data },
        None => places::folders(Path::new(&data_home(env).ok_or("This account has no home folder where Deckhand could keep its data.")?))?,
    };
    at.run = hook(Hook::RuntimeDir).unwrap_or(at.run);
    for folder in [&at.data, &at.run] {
        if !folder.is_absolute() {
            return Err(format!("{} isn't a whole path", folder.display()));
        }
        not_this_users(folder);
    }
    Ok(at)
}

/// The bundled serve binary beside the holder's (core_serve_bin_find): in
/// Deckhand.app/Contents/Helpers/Deckhand Core.app, or beside exe (a bare build). None: none.
pub fn core_serve_bin_find(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let cands = [dir.join("../Helpers").join(CORE_APP).join("Contents/MacOS").join(HOLDER_BIN), dir.join(HOLDER_BIN)];
    let holder = cands.into_iter().find(|p| p.is_file())?;
    let serve = holder.parent()?.join(CORE_SERVE_BIN);
    serve.is_file().then(|| fs::canonicalize(&serve).unwrap_or(serve))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn data_dir(env: &Env) -> Option<PathBuf> {
        folders(env).ok().map(|at| at.data)
    }

    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap()
    }

    #[test]
    fn data_and_runtime_dirs() {
        let t = short_tmp();
        let home = t.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let env = Env::fixed(true, &[("HOME", home.to_str().unwrap())]);
        let [new, old] = places::data_folders(&home);
        assert_eq!(data_dir(&env).unwrap(), new);
        fs::create_dir_all(&old).unwrap(); // an old install's data, no new one yet
        assert_eq!(data_dir(&env).unwrap(), old);
        fs::create_dir_all(&new).unwrap();
        assert_eq!(data_dir(&env).unwrap(), new);
        // both, and a session holder still answers under the old one: its sessions keep it
        fs::create_dir_all(old.join("run")).unwrap();
        let holder = std::os::unix::net::UnixListener::bind(old.join("run/holder-0a1b2c3d.sock")).unwrap();
        assert_eq!(data_dir(&env).unwrap(), old);
        drop(holder); // its socket file stays, but nothing answers (once no child of another test, just forked, has it)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while data_dir(&env).unwrap() != new {
            assert!(std::time::Instant::now() < deadline, "the old folder is still taken");
            std::thread::yield_now();
        }
        // old a link to new (the bundle id flip's move): new, even while a core answers there
        fs::remove_dir_all(&old).unwrap();
        symlink(&new, &old).unwrap();
        fs::create_dir_all(new.join("run")).unwrap();
        let _core = std::os::unix::net::UnixListener::bind(new.join("run").join("core.sock")).unwrap();
        assert_eq!(data_dir(&env).unwrap(), new);
        assert_eq!(data_dir(&Env::fixed(true, &[("HOME", "relative")])), None);

        // the hooks: nobody asks for a home then, and here it would be this user's own
        let home = places::account().expect("this test's account has a home").home;
        let hooked = |more: &[(&str, &str)]| folders(&Env::fixed(true, &[&[("HOME", home.to_str().unwrap()), ("DECKHAND_DATA_DIR", "/x")], more].concat()));
        assert_eq!(hooked(&[]), Ok(Folders { data: "/x".into(), run: "/x/run".into() }));
        assert_eq!(hooked(&[("DECKHAND_RUNTIME_DIR", "/r")]), Ok(Folders { data: "/x".into(), run: "/r".into() }));
        assert!(hooked(&[("DECKHAND_RUNTIME_DIR", "r")]).is_err());
        let mut own = folders(&env).unwrap();
        assert_eq!(own, places::folders(Path::new(&env.get("HOME").unwrap())).unwrap());
        own.run = t.path().join("r2");
        assert_eq!(folders(&Env::fixed(true, &[("HOME", &env.get("HOME").unwrap()), ("DECKHAND_RUNTIME_DIR", own.run.to_str().unwrap())])), Ok(own));
    }

    // A release build never takes $HOME: the account database's home, whatever the environment says.
    #[test]
    fn release_builds_take_the_accounts_home_not_home() {
        let account = || Some("/the/accounts".to_owned());
        assert_eq!(data_home_of(&Env::fixed(false, &[("HOME", "/tmp/attacker-home")]), account).as_deref(), Some("/the/accounts"));
        assert_eq!(data_home_of(&Env::fixed(true, &[("HOME", "/tmp/scene-home")]), account).as_deref(), Some("/tmp/scene-home"));
    }

    // One that did wrote its made-up accounts over those of the Deckhand that was running (nothing is
    // written here: the folder is only named).
    #[test]
    fn a_test_never_gets_this_users_own_folder() {
        let home = places::account().expect("this test's account has a home").home;
        let [new, _] = places::data_folders(&home);
        let home = home.to_str().unwrap();
        let made_up = short_tmp();
        let made_up = made_up.path().to_str().unwrap();
        let own = new.to_str().unwrap();
        let stops = |ask: &dyn Fn()| std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask)).is_err();
        assert!(stops(&|| drop(account_home())));
        // (HOME is not looked at without the hooks: the trap that test fell into)
        assert!(stops(&|| drop(data_dir(&Env::fixed(false, &[("HOME", made_up)])))));
        assert!(stops(&|| drop(data_dir(&Env::fixed(true, &[("HOME", home)])))));
        assert!(stops(&|| drop(data_dir(&Env::fixed(true, &[("DECKHAND_DATA_DIR", own)])))));
        assert!(stops(&|| drop(data_dir(&Env::process(false)))));
        // (whatever is below it, too)
        assert!(stops(&|| not_this_users(&new.join("run"))));
        assert!(data_dir(&Env::fixed(true, &[("HOME", made_up)])).is_some());
    }

    #[test]
    fn serve_bin_beside_the_holder() {
        let t = short_tmp();
        let macos = t.path().join("Deckhand.app/Contents/MacOS");
        let helpers = t.path().join("Deckhand.app/Contents/Helpers").join(CORE_APP).join("Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        fs::create_dir_all(&helpers).unwrap();
        let exe = macos.join("deckhand");
        assert_eq!(core_serve_bin_find(&exe), None);
        fs::write(helpers.join(HOLDER_BIN), "").unwrap();
        assert_eq!(core_serve_bin_find(&exe), None, "the holder alone is no serve binary");
        fs::write(helpers.join(CORE_SERVE_BIN), "").unwrap();
        assert_eq!(core_serve_bin_find(&exe).unwrap(), fs::canonicalize(helpers.join(CORE_SERVE_BIN)).unwrap());
    }
}
