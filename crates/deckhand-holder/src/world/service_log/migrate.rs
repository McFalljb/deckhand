//! Recover a single oversized direct-append log under the directory lock, before admitting a writer.

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;

use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags, Stat};
use rustix::io::{Errno, Result};

use super::{CURRENT, OLDEST, OPEN, PREVIOUS, checked, inspect};

const SOURCE: &std::ffi::CStr = c".oversized";
const TEMP: &std::ffi::CStr = c".tail";

/// Never edit the original inode. Until the tail has a public name, the original is the
/// only authoritative copy. After publication, compare the copies before retiring it.
pub(super) fn recover(dir: &OwnedFd, limit: usize, locked: bool, write: impl FnMut(&mut File, &[u8]) -> io::Result<()>) -> Result<()> {
    let current = inspect(dir, CURRENT, usize::MAX)?;
    let source = inspect(dir, SOURCE, usize::MAX)?;
    let temp = inspect(dir, TEMP, limit)?;
    if source.is_none() && temp.is_none() && current.is_none_or(|s| s.st_size as usize <= limit) {
        return Ok(());
    }
    if !locked || inspect(dir, OLDEST, limit)?.is_some() {
        return Err(Errno::INVAL);
    }
    let previous = inspect(dir, PREVIOUS, limit)?;
    let original = match (current, source) {
        (Some(s), None) if s.st_size as usize > limit && previous.is_none() && temp.is_none() => {
            fs::renameat_with(dir, CURRENT, dir, SOURCE, RenameFlags::NOREPLACE)?;
            s
        }
        (None, Some(s)) if s.st_size as usize > limit && (previous.is_none() || temp.is_none()) => s,
        _ => return Err(Errno::INVAL),
    };
    let input = File::from(fs::openat(dir, SOURCE, OPEN | OFlags::RDONLY, Mode::empty())?);
    ensure_same(&original, &checked(fs::fstat(&input)?, usize::MAX)?)?;
    if temp.is_some() {
        fs::unlinkat(dir, TEMP, AtFlags::empty())?;
    }
    let copying = previous.is_none();
    let mut output = if let Some(was) = previous {
        let file = fs::openat(dir, PREVIOUS, OPEN | OFlags::RDONLY, Mode::empty())?;
        ensure_same(&was, &checked(fs::fstat(&file)?, limit)?)?;
        File::from(file)
    } else {
        File::from(fs::openat(dir, TEMP, OPEN | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL, Mode::RUSR | Mode::WUSR)?)
    };
    let result = tail(&input, original.st_size as u64, &mut output, limit, copying, write).and_then(|()| {
        let stat = checked(fs::fstat(&output)?, limit)?;
        if stat.st_size as usize != limit {
            return Err(Errno::IO);
        }
        ensure_same(&original, &inspect(dir, SOURCE, usize::MAX)?.ok_or(Errno::NOENT)?)?;
        if copying {
            ensure_same(&stat, &inspect(dir, TEMP, limit)?.ok_or(Errno::NOENT)?)?;
            fs::renameat_with(dir, TEMP, dir, PREVIOUS, RenameFlags::NOREPLACE)?;
        }
        ensure_same(&stat, &inspect(dir, PREVIOUS, limit)?.ok_or(Errno::NOENT)?)?;
        fs::unlinkat(dir, SOURCE, AtFlags::empty())
    });
    // A full disk must not keep the partial copy's blocks. Only remove our own temporary.
    if result.is_err()
        && copying
        && let Ok(Some(tmp)) = inspect(dir, TEMP, limit)
        && fs::fstat(&output).is_ok_and(|s| ensure_same(&s, &tmp).is_ok())
    {
        let _ = fs::unlinkat(dir, TEMP, AtFlags::empty());
    }
    result
}

fn ensure_same(a: &Stat, b: &Stat) -> Result<()> {
    if (a.st_dev, a.st_ino, a.st_size) != (b.st_dev, b.st_ino, b.st_size) {
        return Err(Errno::INVAL);
    }
    Ok(())
}

fn tail(input: &File, size: u64, output: &mut File, limit: usize, copying: bool, mut write: impl FnMut(&mut File, &[u8]) -> io::Result<()>) -> Result<()> {
    let error = |e: io::Error| Errno::from_io_error(&e).unwrap_or(Errno::IO);
    let mut bytes = [0; 16 << 10];
    let mut kept = [0; 16 << 10];
    for at in (0..limit).step_by(bytes.len()) {
        let n = bytes.len().min(limit - at);
        input.read_exact_at(&mut bytes[..n], size - limit as u64 + at as u64).map_err(error)?;
        if copying {
            write(output, &bytes[..n]).map_err(error)?;
        } else {
            output.read_exact_at(&mut kept[..n], at as u64).map_err(error)?;
            if kept[..n] != bytes[..n] {
                return Err(Errno::INVAL);
            }
        }
    }
    Ok(())
}
