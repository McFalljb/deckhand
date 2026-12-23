//! The updater's successor secret (src/core/holder_successor.odin's successor_secret_take, the
//! window's side of src/holder/relaunch.odin). After an update the relaunch helper waits on
//! <run>/successor.sock with the holder's successor secret and gives it to the new app's
//! executable only: the window says its pid, the helper checks that pid runs the new app, sends
//! the 64-hex-digit secret and a newline, and the window acks "ok". The window's core launch then
//! hands it to the core (`serve --secret-stdin`), whose first HELLO to the holder carries it.

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_wire::trust::{self, CORE_IDS, Decision};

use crate::paths::HOLDER_BIN;

pub const SUCCESSOR_SOCK: &str = "successor.sock";
pub const SUCCESSOR_TAKE_WAIT: Duration = Duration::from_secs(15);

/// Whether the process on successor.sock is a relaunch helper: ours, Deckhand's holder binary,
/// signed as we are. Err: why not (tests: their own).
pub type HelperCheck = fn(RawFd) -> Result<(), String>;

pub fn helper_check(fd: RawFd) -> Result<(), String> {
    let (peer, tok) = trust::peer_read_token(fd);
    if !peer.ok || peer.euid != trust::own_uid() {
        return Err("not ours".into());
    }
    let exe = pid_exe(peer.pid).unwrap_or_default();
    if !exe.ends_with(&format!("/{HOLDER_BIN}")) {
        return Err("successor.sock is not a relaunch helper's".into());
    }
    let (d, got) = trust::peer_dr_check(&tok, CORE_IDS);
    if d != Decision::Allow {
        return Err(format!("its code: {} (identifier {:?}, status {})", d.odin_name(), got.identifier, got.status));
    }
    Ok(())
}

fn pid_exe(pid: i32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut buf = vec![0u8; 4096];
        // SAFETY: buf is valid for its length.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
}

/// The successor secret from a relaunch helper waiting in run, or None (none there, not ours, or
/// it would not give it to us). The caller uses it for one launch and wipes it.
pub fn successor_secret_take(run: &Path, check: HelperCheck, wait: Duration) -> Option<String> {
    let path = run.join(SUCCESSOR_SOCK);
    let st = std::fs::symlink_metadata(&path).ok()?;
    if !st.file_type().is_socket() || st.uid() != trust::own_uid() {
        return None;
    }
    let mut s = UnixStream::connect(&path).ok()?; // stale: the helper is gone
    check(s.as_raw_fd()).ok()?;
    s.write_all(format!("{}\n", std::process::id()).as_bytes()).ok()?;
    let mut buf = [0u8; 80];
    let mut n = 0;
    let deadline = Instant::now() + wait;
    let got = loop {
        if n == buf.len() {
            break None;
        }
        if n > 0 && buf[n - 1] == b'\n' {
            break Some(n);
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else { break None };
        if s.set_read_timeout(Some(left)).is_err() {
            break None;
        }
        match s.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break None,
            Ok(r) => n += r,
        }
    };
    let secret = got.filter(|&n| n == 65 && buf[..64].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))).map(|_| String::from_utf8_lossy(&buf[..64]).into_owned());
    buf.fill(0); // the caller's copy is the one kept
    if secret.is_some() {
        let _ = s.write_all(b"ok\n");
    }
    secret
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    use super::*;

    fn any_helper(_: RawFd) -> Result<(), String> {
        Ok(())
    }

    /// A stand-in relaunch helper: takes the pid line, answers `reply`, returns what it acked.
    fn helper(run: &Path, reply: &'static str) -> std::thread::JoinHandle<(String, String)> {
        let l = UnixListener::bind(run.join(SUCCESSOR_SOCK)).unwrap();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut pid = String::new();
            r.read_line(&mut pid).unwrap();
            (&s).write_all(reply.as_bytes()).unwrap();
            let mut ack = String::new();
            let _ = r.read_line(&mut ack);
            (pid, ack)
        })
    }

    #[test]
    fn takes_the_secret_from_a_relaunch_helper() {
        let run = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let secret = "0123456789abcdef".repeat(4);
        let h = helper(run.path(), Box::leak(format!("{secret}\n").into_boxed_str()));
        assert_eq!(successor_secret_take(run.path(), any_helper, Duration::from_secs(60)).as_deref(), Some(secret.as_str()));
        let (pid, ack) = h.join().unwrap();
        assert_eq!(pid.trim(), std::process::id().to_string());
        assert_eq!(ack, "ok\n");
    }

    #[test]
    fn refuses_what_is_not_a_secret_or_not_a_helper() {
        let run = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        assert_eq!(successor_secret_take(run.path(), any_helper, Duration::from_secs(1)), None, "none there");
        let h = helper(run.path(), "NOT-HEX\n");
        assert_eq!(successor_secret_take(run.path(), any_helper, Duration::from_secs(60)), None);
        assert_eq!(h.join().unwrap().1, "", "no ack for a bad secret");
        // a helper the check refuses is never told our pid
        std::fs::remove_file(run.path().join(SUCCESSOR_SOCK)).unwrap();
        let l = UnixListener::bind(run.path().join(SUCCESSOR_SOCK)).unwrap();
        assert_eq!(successor_secret_take(run.path(), |_| Err("not a helper".into()), Duration::from_secs(1)), None);
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 8];
        let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
        assert_eq!(s.read(&mut b).expect("the asker is gone"), 0, "not a byte to a refused peer");
        // the real check: this test binary is not Deckhand's holder
        drop(s);
        let peer = UnixStream::connect(run.path().join(SUCCESSOR_SOCK)).unwrap();
        assert!(helper_check(peer.as_raw_fd()).is_err());
        // a stale socket file (nobody listening)
        drop(l);
        assert_eq!(successor_secret_take(run.path(), any_helper, Duration::from_secs(1)), None);
    }
}
