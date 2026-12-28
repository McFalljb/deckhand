//! One writer per service start. A pipe ends only when the last producer closes it.

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_holder_wire::ChildKey;
use deckhand_os::{fd, poll, process};
use rustix::fs::{self, AtFlags, FileType, FlockOperation, Mode, OFlags, RenameFlags};
use rustix::io::{Errno, Result, write};

const LIMIT: usize = 10 << 20;
const STALL: Duration = Duration::from_secs(30);
const START: Duration = Duration::from_secs(10);

/// The service's ends. The first byte is a go-ahead, sent only after winning the receipt race.
pub(super) struct Pipe {
    pub output: OwnedFd,
    pub ready: OwnedFd,
}

pub(super) fn start(log: &str, key: ChildKey, run_dir: &str) -> io::Result<Pipe> {
    let (input, output) = fd::pipe()?;
    let (ready, reply) = fd::pipe()?;
    fd::may_wait(&output)?;
    fd::may_wait(&ready)?;
    let writer = Writer { input, path: log.into(), key, reports: super::folder(run_dir) };
    process::fork((writer, reply), |(writer, reply)| {
        process::reset_signals();
        process::ignore_broken_pipes();
        // SAFETY: the owners of everything else are in the holder's frames. This process never returns to them.
        unsafe { fd::close_all_but(&[writer.input.as_raw_fd(), reply.as_raw_fd()]) };
        let code = match writer.run(reply) {
            Ok(()) => 0,
            Err(error) => {
                writer.report("failed; buffered output may be lost and the pipe will close", error);
                1
            }
        };
        // SAFETY: leave this copy without running any of the holder's cleanup.
        unsafe { libc::_exit(code) }
    })?;
    Ok(Pipe { output, ready })
}

struct Writer {
    input: OwnedFd,
    path: PathBuf,
    key: ChildKey,
    reports: PathBuf,
}

impl Writer {
    fn report(&self, what: &str, error: Errno) {
        // Reopen: the holder's own log may have turned over since the service began.
        super::log::Log::new(&self.reports).say(format_args!("service log writer for child {} {what}: {error}", self.key.get()));
    }

    fn run(&self, reply: OwnedFd) -> Result<()> {
        rustix::process::setsid()?;
        let want = [poll::Want { name: (), fd: self.input.as_fd(), read: true, write: false }];
        if poll::wait(&want, Some(START)).map_err(|_| Errno::IO)?.is_empty() || rustix::io::read(&self.input, &mut [0])? == 0 {
            return Ok(()); // no service fork, a cancelled receipt, or a timed out start
        }
        let prepared = self.prepare();
        let errno = prepared.as_ref().err().map_or(0, |e| e.raw_os_error());
        if write(reply, &errno.to_ne_bytes()) != Ok(4) {
            return Ok(()); // the service was ended before it could start
        }
        let Ok(log) = prepared else { return Ok(()) }; // the child reports Step::Log and the errno
        let mut buffer = [0; 16 << 10];
        loop {
            let n = match rustix::io::read(&self.input, &mut buffer) {
                Ok(0) => return Ok(()),
                Err(Errno::INTR) => continue,
                other => other?,
            };
            send(&buffer[..n], STALL, |part| log.append(part), |why| self.report("waiting for space; service output may stall", why))?;
        }
    }

    fn prepare(&self) -> Result<Log> {
        if self.path.file_name().is_none_or(|name| name != "current.log") {
            return Err(Errno::INVAL);
        }
        let log = Log::open(self.path.parent().ok_or(Errno::INVAL)?, LIMIT)?;
        let until = Instant::now() + START;
        loop {
            match log.append(&[]) {
                Err(Errno::AGAIN) if Instant::now() < until => {
                    // Only EOF can come before we have replied. Don't outlive a refused start.
                    if rustix::io::read(&self.input, &mut [0]) != Err(Errno::AGAIN) {
                        return Err(Errno::PIPE);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                result => {
                    result?;
                    break;
                }
            }
        }
        fd::may_wait(&self.input).map_err(|_| Errno::IO)?;
        Ok(log)
    }
}

/// No more input until this whole chunk is written. Never wait for space with a file or the lock held.
fn send(mut bytes: &[u8], grace: Duration, mut append: impl FnMut(&[u8]) -> Result<usize>, mut report: impl FnMut(Errno)) -> Result<()> {
    let mut stalled = None;
    let mut reported = false;
    while !bytes.is_empty() {
        match append(bytes) {
            Ok(0) => return Err(Errno::IO),
            Ok(n) => {
                bytes = &bytes[n..];
                stalled = None;
                reported = false;
            }
            Err(Errno::INTR) => {}
            Err(why @ (Errno::NOSPC | Errno::DQUOT | Errno::AGAIN)) => {
                let since = stalled.get_or_insert_with(Instant::now);
                if !reported && why != Errno::AGAIN {
                    report(why);
                    reported = true;
                }
                if since.elapsed() >= grace {
                    return Err(why);
                }
                std::thread::sleep(Duration::from_millis(if why == Errno::AGAIN { 2 } else { 100 }));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

const OPEN: OFlags = OFlags::CLOEXEC.union(OFlags::NONBLOCK).union(OFlags::NOFOLLOW).union(OFlags::NOCTTY);
const DIR: OFlags = OPEN.union(OFlags::RDONLY).union(OFlags::DIRECTORY);
const CURRENT: &std::ffi::CStr = c"current.log";
const PREVIOUS: &std::ffi::CStr = c"current.log.1";
const OLDEST: &std::ffi::CStr = c"current.log.2";

struct Log {
    dir: OwnedFd,
    limit: usize,
}

impl Log {
    fn open(path: &Path, limit: usize) -> Result<Self> {
        let mut parts = path.components();
        if parts.next() != Some(Component::RootDir) {
            return Err(Errno::INVAL);
        }
        let mut dir = fs::open(c"/", DIR, Mode::empty())?;
        for part in parts {
            let Component::Normal(name) = part else { return Err(Errno::INVAL) };
            dir = fs::openat(dir, name, DIR, Mode::empty())?;
        }
        let about = fs::fstat(&dir)?;
        if about.st_uid != rustix::process::geteuid().as_raw() || about.st_mode & 0o777 != 0o700 {
            return Err(Errno::ACCESS);
        }
        Ok(Self { dir, limit })
    }

    /// One bounded write. Always take a fresh lock and open the current name under it: an older
    /// service's descendant may still be writing through another pipe. An empty slice checks startup.
    fn append(&self, bytes: &[u8]) -> Result<usize> {
        let dir = fs::openat(&self.dir, c".", DIR, Mode::empty())?;
        fs::flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
        let check = |name| match fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => Ok(None),
            Ok(stat) => checked(stat, self.limit).map(Some),
            Err(e) => Err(e),
        };
        let mut current = check(CURRENT)?;
        let previous = check(PREVIOUS)?;
        let oldest = check(OLDEST)?;
        let full = |slot: Option<fs::Stat>| slot.is_some_and(|s| s.st_size as usize == self.limit);
        if previous.is_some() && !full(previous) || oldest.is_some() && (!full(oldest) || previous.is_none() && !full(current)) {
            return Err(Errno::INVAL);
        }
        // The empty slot records the next step, even after a crash. With only .2 and a full
        // current, .1 was already moved: never evict that .2 a second time. No copy or truncation.
        if full(current) && !bytes.is_empty() {
            if previous.is_some() {
                if oldest.is_some() {
                    fs::unlinkat(&dir, OLDEST, AtFlags::empty())?;
                }
                fs::renameat_with(&dir, PREVIOUS, &dir, OLDEST, RenameFlags::NOREPLACE)?;
            }
            fs::renameat_with(&dir, CURRENT, &dir, PREVIOUS, RenameFlags::NOREPLACE)?;
            current = None;
        }
        let flags = OPEN | OFlags::WRONLY | OFlags::APPEND;
        let flags = if current.is_none() { flags | OFlags::CREATE | OFlags::EXCL } else { flags };
        let file = fs::openat(&dir, CURRENT, flags, Mode::RUSR | Mode::WUSR)?;
        let stat = checked(fs::fstat(&file)?, self.limit)?;
        if current.is_some_and(|was| (was.st_dev, was.st_ino, was.st_size) != (stat.st_dev, stat.st_ino, stat.st_size)) {
            return Err(Errno::INVAL);
        }
        if bytes.is_empty() {
            return Ok(0);
        }
        let room = self.limit - stat.st_size as usize;
        write(&file, &bytes[..bytes.len().min(room)])
    }
}

fn checked(stat: fs::Stat, limit: usize) -> Result<fs::Stat> {
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::Symlink => Err(Errno::LOOP),
        FileType::RegularFile if stat.st_nlink == 1 && stat.st_uid == rustix::process::geteuid().as_raw() && stat.st_size as usize <= limit => Ok(stat),
        _ => Err(Errno::INVAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::Path;

    fn folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn saved(path: &Path) -> Vec<u8> {
        ["current.log.2", "current.log.1", "current.log"]
            .into_iter()
            .flat_map(|part| {
                let bytes = fs::read(path.join(part)).unwrap_or_default();
                assert!(bytes.len() <= 4);
                bytes
            })
            .collect()
    }

    #[test]
    fn every_split_and_two_writers_keep_exactly_the_retained_suffix() {
        for split in 1..=13 {
            let dir = folder();
            let path = dir.path();
            let logs = [Log::open(path, 4).unwrap(), Log::open(path, 4).unwrap()];
            let input = b"abc\ndefg\nhi\n1234567890\nend";
            let mut written = 0;
            for (n, bytes) in input.chunks(split).enumerate() {
                send(bytes, Duration::ZERO, |part| logs[n % 2].append(part), |_| unreachable!()).unwrap();
                written += bytes.len();
                let first = (written.div_ceil(4).saturating_sub(3)) * 4;
                assert_eq!(saved(path), input[first..written]);
            }
        }
    }

    #[test]
    fn reopening_twice_after_each_seal_step_never_shifts_history_again() {
        for cut in 0..=4 {
            let dir = folder();
            let path = dir.path();
            let [old, prev, current] = ["current.log.2", "current.log.1", "current.log"].map(|name| path.join(name));
            fs::write(&old, "0000").unwrap();
            fs::write(&prev, "1111").unwrap();
            fs::write(&current, "2222").unwrap();
            let ino = |p: &Path| fs::metadata(p).unwrap().ino();
            let kept = [ino(&prev), ino(&current)];
            if cut >= 1 {
                fs::remove_file(&old).unwrap();
            }
            if cut >= 2 {
                fs::rename(&prev, &old).unwrap();
            }
            if cut >= 3 {
                fs::rename(&current, &prev).unwrap();
            }
            if cut >= 4 {
                fs::write(&current, "").unwrap();
            }
            for byte in [b"a", b"b"] {
                assert_eq!(Log::open(path, 4).unwrap().append(&[]), Ok(0));
                assert_eq!(Log::open(path, 4).unwrap().append(byte), Ok(1));
            }
            assert_eq!(saved(path), b"11112222ab", "cut {cut}");
            assert_eq!([ino(&old), ino(&prev)], kept);
        }
    }

    #[test]
    fn no_links_or_unexpected_shapes_even_after_start() {
        let dir = folder();
        let path = dir.path();
        let log = Log::open(path, 4).unwrap();
        let outside = path.join("outside");
        fs::write(&outside, "safe").unwrap();
        symlink(path, path.join("link")).unwrap();
        assert!(Log::open(&path.join("link"), 4).is_err());
        for name in ["current.log", "current.log.1", "current.log.2"] {
            let here = path.join(name);
            for hard in [true, false] {
                let _ = fs::remove_file(&here);
                if hard {
                    fs::hard_link(&outside, &here).unwrap();
                } else {
                    symlink(&outside, &here).unwrap();
                }
                assert!(log.append(b"x").is_err());
                assert_eq!(fs::read(&outside).unwrap(), b"safe");
                fs::remove_file(&here).unwrap();
            }
        }
        fs::write(path.join("current.log.2"), "safe").unwrap();
        assert!(log.append(b"x").is_err());
        assert_eq!(saved(path), b"safe");
    }

    #[test]
    fn short_write_then_space_wait_resumes_only_the_unwritten_tail() {
        let mut saved = vec![];
        let mut warned = vec![];
        let mut outcomes = [Ok(2), Err(Errno::INTR), Err(Errno::AGAIN), Err(Errno::NOSPC), Ok(1), Ok(2)].into_iter();
        send(
            b"abcde",
            Duration::from_secs(1),
            |bytes| {
                let n = outcomes.next().unwrap()?;
                saved.extend_from_slice(&bytes[..n]);
                Ok(n)
            },
            |error| warned.push(error),
        )
        .unwrap();
        assert_eq!(saved, b"abcde");
        assert_eq!(warned, [Errno::NOSPC]);
        assert_eq!(send(b"more", Duration::ZERO, |_| Err(Errno::NOSPC), |_| {}), Err(Errno::NOSPC));
        assert_eq!(send(b"more", Duration::ZERO, |_| Ok(0), |_| {}), Err(Errno::IO));
    }
}
