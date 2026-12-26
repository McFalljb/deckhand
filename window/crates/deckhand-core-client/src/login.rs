//! A core from another login (#202, src/core/login_session.odin). On macOS a process keeps the
//! audit session (the login) it started in; one that outlives a logout keeps running in the dead
//! login, where every Mach bootstrap lookup fails, so the sessions it starts get no account
//! lookups, DNS or Metal compiler. The window checks the core on core.sock after the peer check
//! and before its hello: one to replace is stopped (SIGTERM: its handover and save; SIGKILL after
//! a wait) and a core is launched from this login, once per dial (client.rs).
//!
//! "Another login" is not "a dead login" (an ssh login is alive): a peer is replaced only when
//! this process runs in the current GUI login (graphic access, not remote, and launchd's
//! gui/<uid> domain's session) and the peer runs in another GUI-kind session. On Linux there is
//! no audit session: nothing is ever replaced.
//!
//! Test builds: DECKHAND_TEST_ASID=N[:ended|:remote] stands in for this process's session, and a
//! peer's is read from <run>/test-asid-<pid> (a peer with no note counts as this process's).

use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_wire::trust::AuditToken;

use crate::env::{Env, Hook};

/// AU_ASSIGN_ASID (-1): never a session a process runs in.
pub const LOGIN_ASID_UNKNOWN: u32 = u32::MAX;
pub const AU_SESSION_FLAG_HAS_GRAPHIC_ACCESS: u64 = 0x0010;
pub const AU_SESSION_FLAG_IS_REMOTE: u64 = 0x1000;
/// its SIGTERM's save and handover, then SIGKILL (client_core.odin's CORE_OTHER_LOGIN_STOP_WAIT)
pub const CORE_OTHER_LOGIN_STOP_WAIT: Duration = Duration::from_secs(20);
pub const CORE_OTHER_LOGIN_TOAST: &str = "Replaced Deckhand's core from an earlier login: your sessions restart here.";

/// A session as the decision needs it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Login {
    pub asid: u32,
    /// its flags were read
    pub known: bool,
    /// graphic access, not remote
    pub gui: bool,
}

/// Whether a peer runs in another login than this process: only when both are known.
pub fn login_other(peer: u32, own: u32) -> bool {
    peer != 0 && own != 0 && peer != LOGIN_ASID_UNKNOWN && own != LOGIN_ASID_UNKNOWN && peer != own
}

pub fn login_flags_gui_kind(flags: u64) -> bool {
    flags & AU_SESSION_FLAG_HAS_GRAPHIC_ACCESS != 0 && flags & AU_SESSION_FLAG_IS_REMOTE == 0
}

/// The decision. current: this process runs in the current GUI login.
pub fn login_replace(current: bool, own: u32, peer: Login) -> bool {
    current && peer.known && peer.gui && login_other(peer.asid, own)
}

/// The asid in `launchctl print gui/<uid>`'s security context.
pub fn launchctl_gui_asid(out: &str) -> Option<u32> {
    let rest = &out[out.find("security context")?..];
    let v = &rest[rest.find("asid = ")? + "asid = ".len()..];
    let digits: String = v.chars().take_while(char::is_ascii_digit).collect();
    let n: u64 = digits.parse().ok()?;
    (n != 0 && n < LOGIN_ASID_UNKNOWN as u64).then_some(n as u32)
}

/// DECKHAND_TEST_ASID's value: N, N:ended or N:remote → (asid, gui, current).
pub fn login_hook_parse(v: &str) -> Option<(u32, bool, bool)> {
    let (num, kind) = v.split_once(':').unwrap_or((v, ""));
    let n: u64 = num.parse().ok()?;
    if n == 0 || n >= LOGIN_ASID_UNKNOWN as u64 {
        return None;
    }
    match kind {
        "" => Some((n as u32, true, true)),
        "ended" => Some((n as u32, true, false)),
        "remote" => Some((n as u32, false, false)),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
mod real {
    use super::Login;

    /// auditinfo_addr_t (bsm/audit.h): 48 bytes, ai_asid at 36.
    #[repr(C)]
    #[derive(Default)]
    struct AuditinfoAddr {
        auid: u32,
        mask: [u32; 2],
        port: i32,
        typ: u32,
        addr: [u32; 4],
        asid: i32,
        flags: u64,
    }
    const _: () = assert!(size_of::<AuditinfoAddr>() == 48 && std::mem::offset_of!(AuditinfoAddr, asid) == 36);
    const A_GETSINFO_ADDR: i32 = 32;

    unsafe extern "C" {
        fn getaudit_addr(info: *mut AuditinfoAddr, length: u32) -> i32;
        fn auditon(cmd: i32, data: *mut std::ffi::c_void, length: i32) -> i32;
    }

    /// getaudit_addr on oneself needs no privilege.
    pub fn self_login() -> Login {
        let mut ai = AuditinfoAddr::default();
        // SAFETY: a valid out struct of the size given.
        if unsafe { getaudit_addr(&mut ai, size_of::<AuditinfoAddr>() as u32) } != 0 {
            return Login::default();
        }
        Login { asid: ai.asid as u32, known: true, gui: super::login_flags_gui_kind(ai.flags) }
    }

    /// A session's flags: auditon(A_GETSINFO_ADDR) needs no privilege; one not there: not known.
    pub fn session(asid: u32) -> Login {
        if asid == 0 || asid == super::LOGIN_ASID_UNKNOWN {
            return Login { asid, ..Default::default() };
        }
        let mut ai = AuditinfoAddr { asid: asid as i32, ..Default::default() };
        // SAFETY: a valid in/out struct of the size given.
        if unsafe { auditon(A_GETSINFO_ADDR, (&mut ai as *mut AuditinfoAddr).cast(), size_of::<AuditinfoAddr>() as i32) } != 0 {
            return Login { asid, ..Default::default() };
        }
        Login { asid, known: true, gui: super::login_flags_gui_kind(ai.flags) }
    }
}

fn test_asid(env: &Env) -> Option<String> {
    env.hook_lookup(Hook::TestAsid).filter(|v| !v.is_empty())
}

pub fn login_asid_own(env: &Env) -> u32 {
    if let Some(v) = test_asid(env) {
        return login_hook_parse(&v).map_or(0, |(a, _, _)| a);
    }
    #[cfg(target_os = "macos")]
    return real::self_login().asid;
    #[cfg(not(target_os = "macos"))]
    0
}

/// Whether this process runs in the current GUI login. Runs launchctl: called only once a peer's
/// session differs.
pub fn login_own_current(env: &Env) -> bool {
    if let Some(v) = test_asid(env) {
        return login_hook_parse(&v).is_some_and(|(_, _, current)| current);
    }
    #[cfg(target_os = "macos")]
    {
        let me = real::self_login();
        if !me.known || !me.gui {
            return false;
        }
        // SAFETY: getuid has no preconditions.
        let domain = format!("gui/{}", unsafe { libc::getuid() });
        // an ended login: launchctl fails (141) and prints no security context
        let arguments = ["print", &domain].map(std::ffi::OsStr::new);
        let said = crate::run::run(Path::new("/bin/launchctl"), &arguments, &crate::login_env::of_this_process(), false, Duration::from_secs(5));
        said.is_ok_and(|said| launchctl_gui_asid(&String::from_utf8_lossy(&said.out)) == Some(me.asid))
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// A socket peer's session, from the audit token read at connect (val[6]: its asid).
pub fn login_peer(env: &Env, run: &Path, tok: &AuditToken, pid: i32) -> Login {
    if test_asid(env).is_some() {
        if let Ok(b) = std::fs::read_to_string(run.join(format!("test-asid-{pid}")))
            && let Some((asid, gui, _)) = login_hook_parse(b.trim())
        {
            return Login { asid, known: true, gui };
        }
        return Login { asid: login_asid_own(env), known: true, gui: true };
    }
    #[cfg(target_os = "macos")]
    return real::session(tok.val[6]);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = tok;
        Login::default()
    }
}

/// Whether the peer on a socket (its token read at connect) is to be replaced. The cheap test
/// first: launchctl runs only when the sessions differ.
pub fn login_should_replace(env: &Env, run: &Path, tok: &AuditToken, pid: i32) -> bool {
    let peer = login_peer(env, run, tok, pid);
    let own = login_asid_own(env);
    login_other(peer.asid, own) && login_replace(login_own_current(env), own, peer)
}

/// A process's start time (lock_proc_ident's: µs since the epoch on macOS, clock ticks since boot
/// on Linux), None: no such process (or a zombie).
pub fn proc_start(pid: i32) -> Option<i64> {
    if pid <= 0 {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: a zeroed proc_bsdinfo is a valid out value of the size given.
        let mut bi: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: as above.
        if unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut bi as *mut libc::proc_bsdinfo).cast(), size) } != size || bi.pbi_status == libc::SZOMB {
            return None;
        }
        Some(bi.pbi_start_tvsec as i64 * 1_000_000 + bi.pbi_start_tvusec as i64)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let f: Vec<&str> = s[s.rfind(')')? + 1..].split_whitespace().collect();
        if f.len() < 20 || f[0] == "Z" {
            return None;
        }
        f[19].parse().ok()
    }
}

/// SIGTERM to pid, SIGKILL after wait, then up to a second for it to go; only while pid is still
/// the process that started at start (a reused pid never is). true: it is gone (or was already).
pub fn login_stop_pid(pid: i32, start: i64, wait: Duration) -> bool {
    let same = || proc_start(pid) == Some(start);
    if pid <= 0 {
        return false;
    }
    if start == 0 || !same() {
        return true;
    }
    // SAFETY: kill has no memory preconditions; pid is checked to be the process meant.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let deadline = Instant::now() + wait;
    while same() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if same() {
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        for _ in 0..50 {
            if !same() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    !same()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_decision() {
        assert!(!login_other(0, 5) && !login_other(5, 5) && !login_other(LOGIN_ASID_UNKNOWN, 5) && login_other(6, 5));
        let ended_gui = Login { asid: 6, known: true, gui: true };
        assert!(login_replace(true, 5, ended_gui));
        assert!(!login_replace(false, 5, ended_gui), "not the current GUI login: never");
        assert!(!login_replace(true, 5, Login { gui: false, ..ended_gui }), "an ssh login is alive");
        assert!(!login_replace(true, 5, Login { known: false, ..ended_gui }), "unsure: left alone");
        assert!(login_flags_gui_kind(0x10) && !login_flags_gui_kind(0x1010) && !login_flags_gui_kind(0));
        assert_eq!(launchctl_gui_asid("gui/501 = {\n\tsecurity context = {\n\t\tuid = 501\n\t\tasid = 100008\n"), Some(100008));
        assert_eq!(launchctl_gui_asid("Bad request.\nCould not find domain for"), None);
        assert_eq!(login_hook_parse("7"), Some((7, true, true)));
        assert_eq!(login_hook_parse("7:ended"), Some((7, true, false)));
        assert_eq!(login_hook_parse("7:remote"), Some((7, false, false)));
        assert_eq!(login_hook_parse("0"), None);
        assert_eq!(login_hook_parse("7:x"), None);
    }

    #[test]
    fn the_test_hook_sessions() {
        let run = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let env = Env::fixed(true, &[("DECKHAND_TEST_ASID", "5")]);
        let tok = AuditToken::default();
        assert!(!login_should_replace(&env, run.path(), &tok, 42), "no note: this process's session");
        std::fs::write(run.path().join("test-asid-42"), "6:ended\n").unwrap();
        assert!(login_should_replace(&env, run.path(), &tok, 42));
        std::fs::write(run.path().join("test-asid-42"), "6:remote\n").unwrap();
        assert!(!login_should_replace(&env, run.path(), &tok, 42));
        // this window not in the current GUI login itself: nothing is replaced
        std::fs::write(run.path().join("test-asid-42"), "6:ended\n").unwrap();
        assert!(!login_should_replace(&Env::fixed(true, &[("DECKHAND_TEST_ASID", "5:ended")]), run.path(), &tok, 42));
    }

    #[test]
    fn stop_by_pid_and_start_time() {
        let mut child = std::process::Command::new("/bin/sleep").arg("120").spawn().unwrap();
        let pid = child.id() as i32;
        let start = proc_start(pid).expect("a live child has a start time");
        assert!(login_stop_pid(pid, start + 1, Duration::from_secs(1)), "another start: not the one meant, nothing signalled");
        assert!(proc_start(pid).is_some(), "still running");
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        assert!(login_stop_pid(pid, start, Duration::from_secs(60)));
        assert!(!reaper.join().unwrap().success());
        assert!(login_stop_pid(pid, 0, Duration::ZERO), "start 0: gone already");
    }
}
