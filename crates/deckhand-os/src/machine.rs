//! What a program is told by the machine it runs on: a time that all of them share, which of its starts this is, and bytes
//! that nobody can guess.

use std::io;

/// It stands still while the machine sleeps, nobody can set it, and every process reads the same one.
#[cfg(target_os = "macos")]
const AWAKE: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
#[cfg(not(target_os = "macos"))]
const AWAKE: libc::clockid_t = libc::CLOCK_MONOTONIC;

/// How long the machine has been awake since it was started, in nanoseconds: what the core, the holder and an agent's hooks
/// compare. A wait of a minute isn't over because the lid was closed for an hour. What is due at an hour of the day goes by the
/// time of day, and whoever sleeps until then has to look again after the machine did.
pub fn awake() -> u64 {
    time_of(AWAKE)
}

fn time_of(clock: libc::clockid_t) -> u64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is writable, and every kernel here has these clocks.
    unsafe { libc::clock_gettime(clock, &mut now) };
    now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
}

/// A name for this start of the machine: another one after each, whatever its clock says. In a container it is its machine's.
#[cfg(target_os = "macos")]
pub fn this_start() -> io::Result<String> {
    let mut name = [0_u8; 64];
    let mut length = name.len();
    // SAFETY: the name of the value ends with a zero, `name` is writable for `length`, and nothing is set.
    let answer = unsafe { libc::sysctlbyname(c"kern.bootsessionuuid".as_ptr(), name.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) };
    if answer != 0 {
        return Err(io::Error::last_os_error());
    }
    said(&name[..length])
}
#[cfg(not(target_os = "macos"))]
pub fn this_start() -> io::Result<String> {
    said(&std::fs::read("/proc/sys/kernel/random/boot_id")?)
}

/// (both systems write a UUID, with something behind it)
fn said(name: &[u8]) -> io::Result<String> {
    let name = String::from_utf8_lossy(name).trim_matches(['\0', '\n']).to_owned();
    if name.len() == 36 { Ok(name) } else { Err(io::Error::other("the system doesn't say which start of the machine this is")) }
}

/// What this machine is called, without the network's part of its name.
pub fn name() -> Option<String> {
    let mut name = [0_u8; 256];
    // SAFETY: `name` is writable for all but its last byte, which stays the zero at the end.
    let answer = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let name = std::ffi::CStr::from_bytes_until_nul(&name).ok()?.to_str().ok()?;
    name.split('.').next().filter(|name| answer == 0 && !name.is_empty()).map(str::to_owned)
}

/// Fills it with bytes that nobody can guess.
pub fn random(out: &mut [u8]) {
    for some in out.chunks_mut(256) {
        // SAFETY: `some` is writable for its length, which is the most that is given at once.
        let given = unsafe { libc::getentropy(some.as_mut_ptr().cast(), some.len()) };
        assert_eq!(given, 0, "nothing can be kept secret without it: {}", io::Error::last_os_error());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_has_a_name() {
        let said = std::process::Command::new("hostname").output().map(|said| String::from_utf8(said.stdout).unwrap());
        let name = name().unwrap();
        // (not every machine has the program)
        assert!(!name.contains('.') && said.is_ok_and(|said| said.trim().split('.').next() == Some(&name)) || !std::path::Path::new("/bin/hostname").exists(), "{name}");
    }
    use std::time::{Duration, Instant};

    /// If this machine has never slept, both clocks say the same, and this says nothing.
    #[test]
    fn its_clock_stands_still_while_the_machine_sleeps() {
        let asleep_too = if cfg!(target_os = "macos") {
            libc::CLOCK_MONOTONIC_RAW // the other one there is corrected by the time of day, and can be behind
        } else {
            7 /* CLOCK_BOOTTIME */
        };
        // what the kernel says of its time awake in another way: std's clock is that one on both systems
        let (ours, since) = (awake(), Instant::now());
        std::thread::sleep(Duration::from_millis(20));
        let (went, went_there) = (Duration::from_nanos(awake() - ours), since.elapsed());
        assert!(went.abs_diff(went_there) < Duration::from_millis(15), "{went:?} and {went_there:?}");
        assert!(ours <= time_of(asleep_too));
        assert_ne!(AWAKE, asleep_too);
    }

    /// (That it is another one after a restart no test can see.)
    #[test]
    fn a_start_of_the_machine_has_one_name() {
        let name = this_start().unwrap();
        assert!(name.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-') && name == this_start().unwrap(), "{name}");
        let of_another_program = if cfg!(target_os = "macos") {
            std::process::Command::new("/usr/sbin/sysctl").args(["-n", "kern.bootsessionuuid"]).output()
        } else {
            std::process::Command::new("cat").arg("/proc/sys/kernel/random/boot_id").output()
        };
        assert_eq!(String::from_utf8(of_another_program.unwrap().stdout).unwrap().trim(), name);
        assert!(said(b"").is_err() && said(b"\0").is_err(), "no name is none");
    }

    #[test]
    fn nobody_gets_the_same_bytes_twice() {
        let mut bytes = [[0; 300]; 2];
        bytes.iter_mut().for_each(|bytes| random(bytes));
        assert_ne!(bytes[0], bytes[1]);
        assert!(bytes.iter().all(|bytes| bytes[256..].iter().any(|byte| *byte != 0)), "all of it, however long");
    }
}
