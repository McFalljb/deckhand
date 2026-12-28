//! One writer per service start. A pipe ends only when the last producer closes it.

mod migrate;

use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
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

pub(super) fn start(log: &str, key: ChildKey, run_dir: &str, data_dir: &str) -> io::Result<Pipe> {
    let (input, output) = fd::pipe()?;
    let (ready, reply) = fd::pipe()?;
    fd::may_wait(&output)?;
    fd::may_wait(&ready)?;
    let program = CString::new(super::check::own_program().into_os_string().into_encoded_bytes())?;
    let args = [program, CString::new(key.get().to_string())?, CString::new(run_dir)?, CString::new(data_dir)?, CString::new(log)?];
    // A writer can outlive many holders. Replace this copy before it pins any of their terminal histories.
    process::fork((input, reply, args), |(input, reply, args)| {
        process::reset_signals();
        process::ignore_broken_pipes();
        let prepare = || -> Result<()> {
            rustix::process::setsid()?;
            rustix::stdio::dup2_stdin(&input)?;
            rustix::stdio::dup2_stdout(&reply)?;
            rustix::stdio::dup2_stderr(fs::open(c"/dev/null", OFlags::WRONLY, Mode::empty())?)?;
            Ok(())
        };
        if prepare().is_ok() {
            let [program, key, run, data, log] = args.each_ref().map(|s| s.as_ptr());
            let argv = [program, c"write-log".as_ptr(), c"--key".as_ptr(), key, c"--run".as_ptr(), run, c"--data".as_ptr(), data, c"--log".as_ptr(), log, std::ptr::null()];
            // SAFETY: only stdio survives; no closed owner is used or dropped after this. The argument
            // strings outlive the call and both arrays end with null pointers.
            unsafe {
                fd::close_all_but(&[]);
                libc::execve(program, argv.as_ptr(), [std::ptr::null()].as_ptr());
            }
        }
        // SAFETY: leave this copy without running any of the holder's cleanup. EOF refuses the start.
        unsafe { libc::_exit(127) }
    })?;
    Ok(Pipe { output, ready })
}

/// Internal `write-log`: the two private pipes are its standard input and output.
pub(crate) fn write_log(key: ChildKey, run_dir: &str, data_dir: &str, log: &str) -> ExitCode {
    let input = rustix::stdio::stdin();
    let reply = rustix::stdio::stdout();
    if ![input, reply].into_iter().all(|fd| fs::fstat(fd).is_ok_and(|s| FileType::from_raw_mode(s.st_mode) == FileType::Fifo)) {
        return ExitCode::FAILURE;
    }
    let mut writer = Writer { input, path: log.into(), data: data_dir.into(), key, reports: super::log::Log::for_writer(&super::folder(run_dir)) };
    let result = writer.run(reply);
    writer.finish(result)
}

struct Writer {
    input: BorrowedFd<'static>,
    path: PathBuf,
    data: PathBuf,
    key: ChildKey,
    reports: super::log::Log,
}

impl Writer {
    fn report(&mut self, progress: Result<()>) {
        match progress {
            Ok(()) => {
                self.reports.flush();
            }
            Err(error) => self.reports.say(format_args!("service log writer for child {} waiting for space; service output may stall: {error}", self.key.get())),
        }
    }

    fn finish(mut self, result: Result<()>) -> ExitCode {
        if let Err(error) = result {
            self.reports.say(format_args!("service log writer for child {} failed; buffered output may be lost and the pipe will close: {error}", self.key.get()));
        } else if self.reports.flush() {
            return ExitCode::SUCCESS;
        }
        // The holder can retain a diagnostic even if this process still can't write one.
        ExitCode::FAILURE
    }

    fn run(&mut self, reply: BorrowedFd<'_>) -> Result<()> {
        let want = [poll::Want { name: (), fd: self.input, read: true, write: false }];
        let mut go = [0];
        if poll::wait(&want, Some(START)).map_err(|_| Errno::IO)?.is_empty() || rustix::io::read(self.input, &mut go)? == 0 {
            return Ok(()); // no service fork, a cancelled receipt, or a timed out start
        }
        let prepared = self.prepare(go == [1]);
        let errno = prepared.as_ref().err().map_or(0, |e| e.raw_os_error());
        if write(reply, &errno.to_ne_bytes()) != Ok(4) {
            return Ok(()); // the service was ended before it could start
        }
        let Ok(log) = prepared else { return Ok(()) }; // the child reports Step::Log and the errno
        let mut buffer = [0; 16 << 10];
        loop {
            let n = match rustix::io::read(self.input, &mut buffer) {
                Ok(0) => return Ok(()),
                Err(Errno::INTR) => continue,
                other => other?,
            };
            send(&buffer[..n], STALL, |part| log.append(part), |progress| self.report(progress), Instant::now, std::thread::sleep)?;
        }
    }

    fn prepare(&self, locked: bool) -> Result<Log> {
        if self.path.file_name().is_none_or(|name| name != "current.log") {
            return Err(Errno::INVAL);
        }
        let log = Log::open(&self.data, self.path.parent().ok_or(Errno::INVAL)?, LIMIT, locked)?;
        let until = Instant::now() + START;
        loop {
            match log.append(&[]) {
                Err(Errno::AGAIN) if Instant::now() < until => {
                    // Only EOF can come before we have replied. Don't outlive a refused start.
                    if rustix::io::read(self.input, &mut [0]) != Err(Errno::AGAIN) {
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
        fd::may_wait(self.input).map_err(|_| Errno::IO)?;
        Ok(log)
    }
}

/// No more input until this whole chunk is written. Never wait for space with a file or the lock held.
fn send(mut bytes: &[u8], grace: Duration, mut append: impl FnMut(&[u8]) -> Result<usize>, mut report: impl FnMut(Result<()>), now: impl Fn() -> Instant, wait: impl Fn(Duration)) -> Result<()> {
    let mut stalled = None;
    let mut reported = false;
    while !bytes.is_empty() {
        match append(bytes) {
            Ok(0) => return Err(Errno::IO),
            Ok(n) => {
                bytes = &bytes[n..];
                report(Ok(()));
                stalled = None;
                reported = false;
            }
            Err(Errno::INTR) => {}
            Err(why @ (Errno::NOSPC | Errno::DQUOT | Errno::AGAIN)) => {
                let since = stalled.get_or_insert_with(&now);
                if !reported && why != Errno::AGAIN {
                    report(Err(why));
                    reported = true;
                }
                if now().duration_since(*since) >= grace {
                    return Err(why);
                }
                wait(Duration::from_millis(if why == Errno::AGAIN { 2 } else { 100 }));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

const OPEN: OFlags = OFlags::CLOEXEC.union(OFlags::NONBLOCK).union(OFlags::NOFOLLOW).union(OFlags::NOCTTY);
const DIR: OFlags = OPEN.union(OFlags::RDONLY).union(OFlags::DIRECTORY);
const CURRENT: &CStr = c"current.log";
const PREVIOUS: &CStr = c"current.log.1";
const OLDEST: &CStr = c"current.log.2";

struct Log {
    dir: OwnedFd,
    limit: usize,
    locked: bool,
}

impl Log {
    fn open(data: &Path, path: &Path, limit: usize, locked: bool) -> Result<Self> {
        // The configured root itself can have another name (e.g. /tmp on macOS).
        // Only that prefix may resolve links. Every service component is opened relative to a pinned fd.
        let root = data.canonicalize().map_err(|e| Errno::from_io_error(&e).unwrap_or(Errno::IO))?;
        let relative = path.strip_prefix(data).or_else(|_| path.strip_prefix(&root)).map_err(|_| Errno::INVAL)?;
        if relative.as_os_str().is_empty() {
            return Err(Errno::INVAL);
        }
        let mut dir = fs::open(&root, DIR, Mode::empty())?;
        for part in relative.components() {
            let Component::Normal(name) = part else { return Err(Errno::INVAL) };
            dir = fs::openat(dir, name, DIR, Mode::empty())?;
        }
        let about = fs::fstat(&dir)?;
        if about.st_uid != rustix::process::geteuid().as_raw() || about.st_mode & 0o777 != 0o700 {
            return Err(Errno::ACCESS);
        }
        Ok(Self { dir, limit, locked })
    }

    /// One bounded write. Always take a fresh lock and open the current name under it: an older
    /// service's descendant may still be writing through another pipe. An empty slice checks startup.
    fn append(&self, bytes: &[u8]) -> Result<usize> {
        let dir = fs::openat(&self.dir, c".", DIR, Mode::empty())?;
        fs::flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
        if bytes.is_empty() {
            migrate::recover(&dir, self.limit, self.locked, io::Write::write_all)?;
        }
        let mut current = inspect(&dir, CURRENT, self.limit)?;
        let previous = inspect(&dir, PREVIOUS, self.limit)?;
        let oldest = inspect(&dir, OLDEST, self.limit)?;
        let full = |slot: Option<fs::Stat>| slot.is_some_and(|s| s.st_size as usize == self.limit);
        if previous.is_some() && !full(previous) || oldest.is_some() && (!full(oldest) || previous.is_none() && !full(current)) {
            return Err(Errno::INVAL);
        }
        // The empty slot records the next step, even after a crash. With only .2 and a full
        // current, .1 was already moved: never evict that .2 a second time. No copy or truncation.
        if self.locked && full(current) && (!bytes.is_empty() || oldest.is_some() && previous.is_none()) {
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
        // A losing start sends only its one optional diagnostic. Consume it whole without
        // writing a prefix or detaching the live service from the inode it still appends to.
        if !self.locked && bytes.len() > room {
            return Ok(bytes.len());
        }
        write(&file, &bytes[..bytes.len().min(room)])
    }
}

fn inspect(dir: &OwnedFd, name: &CStr, limit: usize) -> Result<Option<fs::Stat>> {
    match fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => Ok(None),
        Ok(stat) => checked(stat, limit).map(Some),
        Err(e) => Err(e),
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

    fn open(path: &Path) -> Log {
        Log::open(path.parent().unwrap(), path, 4, true).unwrap()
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
            let logs = [open(path), open(path)];
            let input = b"abc\ndefg\nhi\n1234567890\nend";
            let mut written = 0;
            for (n, bytes) in input.chunks(split).enumerate() {
                send(bytes, Duration::ZERO, |part| logs[n % 2].append(part), |progress| progress.unwrap(), Instant::now, |_| unreachable!()).unwrap();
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
                assert_eq!(open(path).append(&[]), Ok(0));
                if cut == 2 {
                    assert_eq!(fs::read(&prev).unwrap(), b"2222", "even a prepare without any output must complete the interrupted seal");
                    assert_eq!(fs::read(&old).unwrap(), b"1111");
                }
                assert_eq!(open(path).append(byte), Ok(1));
            }
            assert_eq!(saved(path), b"11112222ab", "cut {cut}");
            assert_eq!([ino(&old), ino(&prev)], kept);
        }
    }

    #[test]
    fn no_links_or_unexpected_shapes_even_after_start() {
        let dir = folder();
        let path = dir.path();
        let log = open(path);
        let outside = path.join("outside");
        fs::write(&outside, "safe").unwrap();
        symlink(path, path.join("link")).unwrap();
        assert!(Log::open(path, &path.join("link"), 4, true).is_err());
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
    fn only_ancestors_up_to_the_data_directory_may_be_links() {
        let dir = folder();
        let alias = dir.path().join("alias");
        symlink(dir.path(), &alias).unwrap();
        let data = alias.join("data");
        let logs = data.join("logs");
        fs::create_dir_all(&logs).unwrap();
        fs::set_permissions(&logs, fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&logs, data.join("alias")).unwrap();
        assert_eq!(Log::open(&data, &logs, 4, true).unwrap().append(b"x"), Ok(1));
        assert!(Log::open(&data, &data.join("alias"), 4, true).is_err());
        assert!(Log::open(&data, &logs.join("../logs"), 4, true).is_err());
        assert!(Log::open(&data, dir.path(), 4, true).is_err());
        assert!(Log::open(&data, &data, 4, true).is_err());
    }

    #[test]
    fn oversized_direct_log_keeps_its_tail_through_every_interruption() {
        for cut in 0..=5 {
            let dir = folder();
            let path = dir.path();
            let [current, source, temp, previous] = ["current.log", ".oversized", ".tail", "current.log.1"].map(|name| path.join(name));
            fs::write(&current, "prefixTAIL").unwrap();
            let mut original = fs::File::open(&current).unwrap();
            if cut >= 1 {
                fs::rename(&current, &source).unwrap();
            }
            if cut >= 2 {
                fs::write(&temp, if cut == 2 { "TA" } else { "TAIL" }).unwrap();
            }
            if cut >= 4 {
                fs::rename(&temp, &previous).unwrap();
            }
            if cut == 4 {
                // A descendant still has the old inode and appends after the seal was published.
                std::os::unix::fs::FileExt::write_all_at(&fs::File::options().write(true).open(&source).unwrap(), b"late", 10).unwrap();
            }
            if cut >= 5 {
                fs::remove_file(&source).unwrap();
            }
            for _ in 0..2 {
                assert_eq!(open(path).append(&[]), Ok(0), "cut {cut}");
                assert_eq!(fs::read(&previous).unwrap(), b"TAIL");
                assert!(!temp.exists() && !source.exists());
            }
            assert_eq!(std::io::read_to_string(&mut original).unwrap(), if cut == 4 { "prefixTAILlate" } else { "prefixTAIL" });
            assert_eq!(open(path).append(b"new"), Ok(3));
            assert_eq!(saved(path), b"TAILnew");
        }
    }

    #[test]
    fn migration_never_removes_an_alias_or_a_source_with_an_incomplete_seal() {
        for name in [".oversized", ".tail"] {
            for hard in [true, false] {
                let dir = folder();
                let path = dir.path();
                let outside = path.join("outside");
                fs::write(&outside, "untouched").unwrap();
                if hard {
                    fs::hard_link(&outside, path.join(name)).unwrap();
                } else {
                    symlink(&outside, path.join(name)).unwrap();
                }
                assert!(open(path).append(&[]).is_err());
                assert_eq!(fs::read(&outside).unwrap(), b"untouched");
                assert!(path.join(name).exists());
            }
        }
        let dir = folder();
        let path = dir.path();
        fs::write(path.join(".oversized"), "prefixTAIL").unwrap();
        fs::write(path.join("current.log.1"), "bad").unwrap();
        assert!(open(path).append(&[]).is_err());
        assert_eq!(fs::read(path.join(".oversized")).unwrap(), b"prefixTAIL");
    }

    #[test]
    fn migration_discards_only_the_partial_copy_when_space_runs_out() {
        let dir = folder();
        let path = dir.path();
        fs::write(path.join("current.log"), "prefixTAIL").unwrap();
        let log = open(path);
        let result = migrate::recover(&log.dir, 4, true, |file, part| {
            io::Write::write_all(file, &part[..2])?;
            Err(Errno::NOSPC.into())
        });
        assert_eq!(result, Err(Errno::NOSPC));
        assert_eq!(fs::read(path.join(".oversized")).unwrap(), b"prefixTAIL");
        assert!(!path.join(".tail").exists());
        assert_eq!(log.append(&[]), Ok(0));
        assert_eq!(saved(path), b"TAIL");
    }

    #[test]
    fn transient_space_warning_survives_recovery_and_clean_exit() {
        for recover_at_eof in [false, true] {
            let dir = folder();
            let reports = dir.path().join("unavailable");
            let mut writer = Writer {
                input: rustix::stdio::stdin(),
                path: dir.path().join("current.log"),
                data: dir.path().into(),
                key: ChildKey::new(42).unwrap(),
                reports: super::super::log::Log::for_writer(&reports),
            };
            let mut attempts = [Err(Errno::NOSPC), Ok(2), Ok(1)].into_iter();
            let result = send(
                b"abc",
                STALL,
                |_| attempts.next().unwrap(),
                |progress| writer.report(progress),
                Instant::now,
                |_| {
                    if !recover_at_eof {
                        fs::create_dir(&reports).unwrap();
                    }
                },
            );
            let path = reports.join("holder.log");
            if recover_at_eof {
                fs::create_dir(&reports).unwrap();
            } else {
                assert!(path.exists(), "the warning must flush on progress before EOF");
            }
            assert_eq!(writer.finish(result), ExitCode::SUCCESS);
            let log = fs::read_to_string(path).unwrap();
            assert_eq!(log.matches("service log writer for child 42 waiting for space").count(), 1, "{log}");
        }
    }

    #[test]
    fn short_write_then_space_wait_resumes_only_the_unwritten_tail() {
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let now = || clock.get();
        let wait = |d| clock.set(now() + d);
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
            |progress| {
                if let Err(error) = progress {
                    warned.push(error);
                }
            },
            now,
            wait,
        )
        .unwrap();
        assert_eq!(saved, b"abcde");
        assert_eq!(now() - start, Duration::from_millis(102));
        assert_eq!(warned, [Errno::NOSPC]);
        assert_eq!(send(b"more", Duration::from_millis(200), |_| Err(Errno::NOSPC), |_| {}, now, wait), Err(Errno::NOSPC));
        assert_eq!(send(b"more", Duration::ZERO, |_| Ok(0), |_| {}, now, wait), Err(Errno::IO));
    }
}
