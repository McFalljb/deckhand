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
/// there until the core moves it). old a link to new is new.
pub fn data_dir_pick(new: &Path, old: &Path) -> PathBuf {
    let link_to_new = fs::read_link(old).is_ok() && fs::canonicalize(old).ok() == fs::canonicalize(new).ok();
    if link_to_new || !old.is_dir() || new.is_dir() {
        return new.to_path_buf();
    }
    old.to_path_buf()
}

/// The data dir: DECKHAND_DATA_DIR (test hooks), else under the account's home. None: no
/// absolute home (the launch refuses to start).
pub fn data_dir(env: &Env) -> Option<PathBuf> {
    if let Some(d) = env.hook_lookup(Hook::DataDir).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    let home = env.get("HOME").filter(|h| h.starts_with('/'))?;
    let (new, old) = data_dir_names(Path::new(&home));
    Some(data_dir_pick(&new, &old))
}

/// The runtime dir (sock_runtime_dir_why): DECKHAND_RUNTIME_DIR (test hooks), else <data>/run
/// (Linux, for the default data dir: ~/.local/state/deckhand/run). Made and checked: ours, a real
/// directory, 0700, short enough for core.sock's sun_path.
pub fn runtime_dir(env: &Env, data: &Path) -> Result<PathBuf, String> {
    let dir = match env.hook_lookup(Hook::RuntimeDir).filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            if data.as_os_str().is_empty() {
                return Err("no data dir to keep the runtime dir in".into());
            }
            let _ = fs::create_dir_all(data);
            let mut dir = data.join("run");
            if cfg!(target_os = "linux")
                && let Some(home) = env.get("HOME").filter(|h| h.starts_with('/'))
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
        let env = Env::fixed(false, &[("HOME", home.to_str().unwrap())]);
        let (new, old) = data_dir_names(&home);
        assert_eq!(data_dir(&env).unwrap(), new);
        fs::create_dir_all(&old).unwrap(); // an old install's data, no new one yet
        assert_eq!(data_dir(&env).unwrap(), old);
        fs::create_dir_all(&new).unwrap();
        assert_eq!(data_dir(&env).unwrap(), new);
        assert_eq!(data_dir(&Env::fixed(false, &[("HOME", "relative")])), None);
        assert_eq!(data_dir(&Env::fixed(true, &[("DECKHAND_DATA_DIR", "/x")])).unwrap(), PathBuf::from("/x"));

        let data = t.path().join("d");
        let run = runtime_dir(&Env::fixed(false, &[]), &data).unwrap();
        assert_eq!(run, data.join("run"));
        assert_eq!(fs::metadata(&run).unwrap().mode() & 0o777, 0o700);
        fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
        runtime_dir(&Env::fixed(false, &[]), &data).unwrap();
        assert_eq!(fs::metadata(&run).unwrap().mode() & 0o777, 0o700, "made private again");
        let long = t.path().join("x".repeat(120));
        assert!(runtime_dir_prepare(&long, RUNTIME_CORE_NEED).unwrap_err().contains("too long"));
        let link = t.path().join("link");
        symlink(&run, &link).unwrap();
        assert!(runtime_dir_prepare(&link, RUNTIME_CORE_NEED).unwrap_err().contains("symlink"));
        let hooked = t.path().join("r2");
        assert_eq!(runtime_dir(&Env::fixed(true, &[("DECKHAND_RUNTIME_DIR", hooked.to_str().unwrap())]), &data).unwrap(), hooked);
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
