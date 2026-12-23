//! Where a core lives (src/core/platform.odin, socket_posix.odin, window_sock.odin,
//! holder_install.odin, core_versions.odin): the data dir, the runtime dir with core.sock and the
//! window token, the bundled serve binary, and the installed cores under <data>/core/.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::env::{Env, Hook};

pub const CORE_SOCK: &str = "core.sock";
pub const WINDOW_TOKEN_FILE: &str = "window.token";
pub const CORE_REFUSED_FILE: &str = "core.refused";
pub const CORE_REFUSED_MAX: usize = 1024;
pub const CORE_LOG: &str = "core.log";
pub const HOLDER_BIN: &str = "deckhand-core";
pub const CORE_SERVE_BIN: &str = "deckhand-core-serve";
pub const CORE_APP: &str = "Deckhand Core.app";
pub const CORE_VERSIONS_DIR: &str = "core";
pub const CORE_CURRENT: &str = "current";
pub const CORE_PREVIOUS: &str = "previous";
pub const CORE_USE_PREVIOUS: &str = "use-previous";

/// sun_path is 104 bytes, its NUL included.
pub const SUN_PATH_MAX: usize = 103;
const RUNTIME_CORE_NEED: usize = "/core.sock".len();

/// The data dir's new and old place under home (data_dir_names).
pub fn data_dir_names(home: &Path) -> (PathBuf, PathBuf) {
    if cfg!(target_os = "macos") {
        (home.join("Library/Application Support/Deckhand"), home.join("Library/Application Support/pi-desk"))
    } else {
        (home.join(".local/share/deckhand"), home.join(".local/share/pi-desk"))
    }
}

/// new when it is a folder or old is not one; else old (an install up to 0.1.6 keeps its data
/// there until the core moves it). old a link to new (data_dir_move's) is new. Both folders (a dev
/// copy, a downgrade): old while a session holder answers under it (its held sessions must never
/// be orphaned), else new (platform.odin's data_dir_pick).
pub fn data_dir_pick(new: &Path, old: &Path) -> PathBuf {
    if data_dir_link_to(old, new) || !old.is_dir() {
        return new.to_path_buf();
    }
    if !new.is_dir() || data_dir_holder_alive(old) {
        return old.to_path_buf();
    }
    new.to_path_buf()
}

/// Whether link is a symbolic link that resolves to the folder dir resolves to.
fn data_dir_link_to(link: &Path, dir: &Path) -> bool {
    if !fs::symlink_metadata(link).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    match (fs::canonicalize(link), fs::canonicalize(dir)) {
        (Ok(a), Ok(b)) => a == b && a.is_dir(),
        _ => false,
    }
}

/// Whether a holder (or a running Deckhand's core) answers on a socket in <dir>/run.
pub fn data_dir_holder_alive(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir.join("run")) else { return false };
    rd.filter_map(|e| e.ok()).any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.ends_with(".sock") && (name.starts_with("holder-") || name == CORE_SOCK) && std::os::unix::net::UnixStream::connect(e.path()).is_ok()
    })
}

/// Whether this is a test's program (`test-support`, which only `[dev-dependencies]` turn on).
const TESTS: bool = cfg!(any(test, feature = "test-support"));

/// Stops a test that was about to get this user's own home or data folder, where their Deckhand may be
/// running: it is to say a folder of its own, with HOME or DECKHAND_DATA_DIR in an `Env::fixed(true, ..)`.
fn not_this_users(path: &Path) {
    if !TESTS {
        return;
    }
    let Some(home) = real_home() else { return };
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (home, path) = (real(Path::new(&home)), real(path));
    let (new, old) = data_dir_names(&home);
    assert!(path != home && !path.starts_with(real(&new)) && !path.starts_with(real(&old)), "a test asked for this user's own folder ({}): give it a temporary one", path.display());
}

/// The home directory of the real uid's account, or None. A test never gets it.
pub fn account_home() -> Option<String> {
    real_home().inspect(|home| not_this_users(Path::new(home)))
}

/// By getpwuid_r.
fn real_home() -> Option<String> {
    let mut size = 4096;
    while size <= 1 << 20 {
        let mut buf = vec![0 as libc::c_char; size];
        // SAFETY: a zeroed passwd is a valid out value.
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut res: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call; buf's length is given.
        let err = unsafe { libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut res) };
        if err == libc::ERANGE {
            size *= 2;
            continue;
        }
        if err != 0 || res.is_null() || pw.pw_dir.is_null() {
            return None;
        }
        // SAFETY: getpwuid_r succeeded: pw_dir is a NUL-terminated string inside buf, still alive.
        return Some(unsafe { std::ffi::CStr::from_ptr(pw.pw_dir) }.to_string_lossy().into_owned());
    }
    None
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

/// The data dir: DECKHAND_DATA_DIR (test hooks), else under data_home. None: no absolute home
/// (the launch refuses to start).
pub fn data_dir(env: &Env) -> Option<PathBuf> {
    if let Some(d) = env.hook_lookup(Hook::DataDir).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d)).inspect(|dir| not_this_users(dir));
    }
    let home = data_home(env)?;
    let (new, old) = data_dir_names(Path::new(&home));
    Some(data_dir_pick(&new, &old))
}

/// The runtime dir (sock_runtime_dir_why): DECKHAND_RUNTIME_DIR (test hooks), else <data>/run
/// (Linux, for the default data dir: ~/.local/state/deckhand/run). Made and checked: ours, a real
/// directory, 0700, short enough for core.sock's sun_path.
pub fn runtime_dir(env: &Env, data: &Path) -> Result<PathBuf, String> {
    not_this_users(data);
    let dir = match env.hook_lookup(Hook::RuntimeDir).filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            if data.as_os_str().is_empty() {
                return Err("no data dir to keep the runtime dir in".into());
            }
            let _ = fs::create_dir_all(data);
            let mut dir = data.join("run");
            if cfg!(target_os = "linux")
                && let Some(home) = data_home(env)
            {
                let (new, old) = data_dir_names(Path::new(&home));
                if data == data_dir_pick(&new, &old) {
                    let parent = Path::new(&home).join(".local/state/deckhand");
                    let _ = fs::create_dir_all(&parent);
                    dir = parent.join("run");
                }
            }
            dir
        }
    };
    runtime_dir_prepare(&dir, RUNTIME_CORE_NEED)?;
    Ok(dir)
}

/// Makes dir (its parent must exist) and checks it; need: the longest "/name" that goes in it.
pub fn runtime_dir_prepare(dir: &Path, need: usize) -> Result<(), String> {
    let d = dir.display();
    if dir.as_os_str().len() + need > SUN_PATH_MAX {
        return Err(format!("the runtime dir {d} is too long: a socket in it would pass {SUN_PATH_MAX} bytes (sun_path); use a shorter data dir"));
    }
    let _ = fs::DirBuilder::new().mode(0o700).create(dir); // EEXIST is fine: checked below
    let st = fs::symlink_metadata(dir).map_err(|_| format!("the runtime dir {d} cannot be made"))?;
    if !st.is_dir() {
        return Err(format!("the runtime dir {d} is not a directory (a symlink is refused)"));
    }
    if st.uid() != own_uid() {
        return Err(format!("the runtime dir {d} belongs to another user"));
    }
    if st.mode() & 0o077 != 0 && fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).is_err() {
        return Err(format!("the runtime dir {d} cannot be made private (0700)"));
    }
    Ok(())
}

pub fn own_uid() -> u32 {
    deckhand_wire::trust::own_uid()
}

fn hex64_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The token a running core wrote (None: none, or not one a core wrote: a regular file of ours,
/// 0600, 64 lower-case hex digits).
pub fn window_token_read(run: &Path) -> Option<String> {
    let path = run.join(WINDOW_TOKEN_FILE);
    let st = fs::symlink_metadata(&path).ok()?;
    if !st.is_file() || st.uid() != own_uid() || st.mode() & 0o066 != 0 || st.len() > 4096 {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    hex64_ok(&text).then_some(text)
}

/// What a core refused by instance_guard wrote (cleaned, bounded), and the file gone; None: none.
/// The file is whole or absent (written atomically).
pub fn core_refused_take(run: &Path) -> Option<String> {
    let path = run.join(CORE_REFUSED_FILE);
    let st = fs::symlink_metadata(&path).ok()?;
    let bytes = if st.is_file() { fs::read(&path).ok() } else { None };
    let _ = fs::remove_file(&path);
    let text: String = String::from_utf8_lossy(&bytes?[..]).chars().filter(|c| !c.is_control() || *c == ' ').take(CORE_REFUSED_MAX).collect();
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// "holder-<8 lowercase hex>.sock": a session holder's socket name.
pub fn holder_sock_name_ok(name: &str) -> bool {
    name.len() == "holder-xxxxxxxx.sock".len() && name.starts_with("holder-") && name.ends_with(".sock") && name.as_bytes()[7..15].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

/// The holder sockets of ours in run.
pub fn holder_socks(run: &Path) -> Vec<PathBuf> {
    use std::os::unix::fs::FileTypeExt;
    let Ok(rd) = fs::read_dir(run) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter(|e| holder_sock_name_ok(&e.file_name().to_string_lossy()))
        .filter(|e| fs::symlink_metadata(e.path()).is_ok_and(|m| m.file_type().is_socket() && m.uid() == own_uid()))
        .map(|e| e.path())
        .collect();
    out.sort();
    out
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

/// <data>/core
pub fn core_versions_dir(data: &Path) -> PathBuf {
    data.join(CORE_VERSIONS_DIR)
}

/// What <vdir>/<name> points at: a key (one path element), else None.
pub fn core_link_read(vdir: &Path, name: &str) -> Option<String> {
    let t = fs::read_link(vdir.join(name)).ok()?;
    let t = t.to_str()?.to_string();
    (!t.is_empty() && !t.contains('/') && t != "." && t != "..").then_some(t)
}

/// The serve binary's path inside an install dir: in its Core.app on macOS, alone on Linux.
pub fn core_serve_rel() -> PathBuf {
    if cfg!(target_os = "linux") { PathBuf::from(CORE_SERVE_BIN) } else { Path::new(CORE_APP).join("Contents/MacOS").join(CORE_SERVE_BIN) }
}

/// The serve binary that <data>/core/<which> (current or previous) points at.
pub fn core_serve_of(data: &Path, which: &str) -> Option<PathBuf> {
    let vdir = core_versions_dir(data);
    let key = core_link_read(&vdir, which)?;
    let p = vdir.join(key).join(core_serve_rel());
    p.is_file().then_some(p)
}

/// The serve binary to run while Use previous core holds (its marker names current), else None.
pub fn core_use_previous_serve(data: &Path) -> Option<PathBuf> {
    let vdir = core_versions_dir(data);
    let cur = core_link_read(&vdir, CORE_CURRENT)?;
    let marker = fs::read_to_string(vdir.join(CORE_USE_PREVIOUS)).ok()?;
    if marker.len() > 64 * 1024 || marker.trim() != cur {
        return None;
    }
    core_serve_of(data, CORE_PREVIOUS)
}

/// Use previous core (the window's offer when no core comes up): sticky while current stays the
/// build the user turned from.
pub fn core_use_previous_set(data: &Path) -> Result<(), String> {
    let vdir = core_versions_dir(data);
    let cur = core_link_read(&vdir, CORE_CURRENT).filter(|_| core_serve_of(data, CORE_PREVIOUS).is_some()).ok_or("no previous core is installed")?;
    fs::write(vdir.join(CORE_USE_PREVIOUS), cur).map_err(|_| format!("cannot write {}/{CORE_USE_PREVIOUS}", vdir.display()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap()
    }

    #[test]
    fn data_and_runtime_dirs() {
        let t = short_tmp();
        let home = t.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let env = Env::fixed(true, &[("HOME", home.to_str().unwrap())]);
        let (new, old) = data_dir_names(&home);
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
        let _core = std::os::unix::net::UnixListener::bind(new.join("run").join(CORE_SOCK)).unwrap();
        assert_eq!(data_dir(&env).unwrap(), new);
        assert_eq!(data_dir(&Env::fixed(true, &[("HOME", "relative")])), None);
        assert_eq!(data_dir(&Env::fixed(true, &[("DECKHAND_DATA_DIR", "/x")])).unwrap(), PathBuf::from("/x"));

        let data = t.path().join("d");
        let run = runtime_dir(&env, &data).unwrap();
        assert_eq!(run, data.join("run"));
        assert_eq!(fs::metadata(&run).unwrap().mode() & 0o777, 0o700);
        fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
        runtime_dir(&env, &data).unwrap();
        assert_eq!(fs::metadata(&run).unwrap().mode() & 0o777, 0o700, "made private again");
        let long = t.path().join("x".repeat(120));
        assert!(runtime_dir_prepare(&long, RUNTIME_CORE_NEED).unwrap_err().contains("too long"));
        let link = t.path().join("link");
        symlink(&run, &link).unwrap();
        assert!(runtime_dir_prepare(&link, RUNTIME_CORE_NEED).unwrap_err().contains("symlink"));
        let hooked = t.path().join("r2");
        assert_eq!(runtime_dir(&Env::fixed(true, &[("DECKHAND_RUNTIME_DIR", hooked.to_str().unwrap())]), &data).unwrap(), hooked);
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
        let home = real_home().expect("this test's account has a home");
        let (new, _) = data_dir_names(Path::new(&home));
        let made_up = short_tmp();
        let made_up = made_up.path().to_str().unwrap();
        let own = new.to_str().unwrap();
        let stops = |ask: &dyn Fn()| std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask)).is_err();
        assert!(stops(&|| drop(account_home())));
        // (HOME is not looked at without the hooks: the trap that test fell into)
        assert!(stops(&|| drop(data_dir(&Env::fixed(false, &[("HOME", made_up)])))));
        assert!(stops(&|| drop(data_dir(&Env::fixed(true, &[("HOME", &home)])))));
        assert!(stops(&|| drop(data_dir(&Env::fixed(true, &[("DECKHAND_DATA_DIR", own)])))));
        assert!(stops(&|| drop(data_dir(&Env::process(false)))));
        // (as `runtime_dir`, which makes the folder, asks: not called here, were it ever to answer)
        assert!(stops(&|| not_this_users(&new.join("run"))));
        assert!(data_dir(&Env::fixed(true, &[("HOME", made_up)])).is_some());
    }

    #[test]
    fn window_tokens() {
        let t = short_tmp();
        let p = t.path().join(WINDOW_TOKEN_FILE);
        let tok = "a".repeat(64);
        assert_eq!(window_token_read(t.path()), None);
        fs::write(&p, &tok).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(window_token_read(t.path()), None, "not 0600: not one a core wrote");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(window_token_read(t.path()), Some(tok));
        fs::write(&p, "A".repeat(64)).unwrap();
        assert_eq!(window_token_read(t.path()), None, "lower-case hex only");
        fs::remove_file(&p).unwrap();
        symlink(t.path().join("elsewhere"), &p).unwrap();
        assert_eq!(window_token_read(t.path()), None);
    }

    #[test]
    fn refused_and_holder_socks() {
        let t = short_tmp();
        assert_eq!(core_refused_take(t.path()), None);
        fs::write(t.path().join(CORE_REFUSED_FILE), "  another Deckhand runs\n").unwrap();
        assert_eq!(core_refused_take(t.path()).as_deref(), Some("another Deckhand runs"));
        assert!(!t.path().join(CORE_REFUSED_FILE).exists(), "taken");
        assert!(holder_sock_name_ok("holder-0a1b2c3d.sock"));
        for bad in ["holder-0A1B2C3D.sock", "holder-0a1b2c3.sock", "holder-0a1b2c3dd.sock", "core.sock"] {
            assert!(!holder_sock_name_ok(bad), "{bad}");
        }
        let _l = std::os::unix::net::UnixListener::bind(t.path().join("holder-0a1b2c3d.sock")).unwrap();
        fs::write(t.path().join("holder-11111111.sock"), "").unwrap(); // not a socket
        assert_eq!(holder_socks(t.path()), vec![t.path().join("holder-0a1b2c3d.sock")]);
    }

    #[test]
    fn installed_cores_and_use_previous() {
        let t = short_tmp();
        let data = t.path();
        let vdir = core_versions_dir(data);
        for key in ["0.3.0-aaaaaaaaaaaa", "0.4.0-bbbbbbbbbbbb"] {
            let bin = vdir.join(key).join(core_serve_rel());
            fs::create_dir_all(bin.parent().unwrap()).unwrap();
            fs::write(&bin, "").unwrap();
        }
        assert_eq!(core_use_previous_set(data).unwrap_err(), "no previous core is installed");
        symlink("0.4.0-bbbbbbbbbbbb", vdir.join(CORE_CURRENT)).unwrap();
        assert_eq!(core_use_previous_set(data).unwrap_err(), "no previous core is installed");
        symlink("0.3.0-aaaaaaaaaaaa", vdir.join(CORE_PREVIOUS)).unwrap();
        assert_eq!(core_use_previous_serve(data), None);
        core_use_previous_set(data).unwrap();
        assert_eq!(core_use_previous_serve(data).unwrap(), vdir.join("0.3.0-aaaaaaaaaaaa").join(core_serve_rel()));
        // another build made current: the marker no longer holds
        fs::remove_file(vdir.join(CORE_CURRENT)).unwrap();
        symlink("0.3.0-aaaaaaaaaaaa", vdir.join(CORE_CURRENT)).unwrap();
        assert_eq!(core_use_previous_serve(data), None);
        // a link that is a path, not a key, is no install
        fs::remove_file(vdir.join(CORE_PREVIOUS)).unwrap();
        symlink("/etc", vdir.join(CORE_PREVIOUS)).unwrap();
        assert_eq!(core_link_read(&vdir, CORE_PREVIOUS), None);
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
