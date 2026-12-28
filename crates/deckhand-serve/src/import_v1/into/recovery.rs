//! One native recovery image per readable journal. Its original path is metadata, never a write target.
use super::workspace::{push_unique, validate_candidate_place};
use crate::import_v1::{
    look::digest,
    read::{Unread, V1},
    switch::hash_bounded_fd,
};
use deckhand_core::{docs, model::Model};
use deckhand_files::write::{Sync, sync};
use deckhand_protocol::{
    command::files::{DiskHas, DiskHasNothing, OnDisk},
    number::Count,
    text::Wall,
};
use rustix::{
    fs::{Dir, Mode, OFlags},
    io::Errno,
};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Write},
    os::unix::fs::MetadataExt,
};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub copies: usize,
    pub names: Vec<String>,
}
pub(crate) struct Copy<'a> {
    name: String,
    header: Vec<u8>,
    text: &'a str,
}

pub(super) fn prepare<'a>(model: &Model, v1: &'a V1, endpoints: &mut Vec<String>) -> io::Result<(Report, Vec<Copy<'a>>)> {
    let mut report = Report::default();
    let mut copies = vec![];
    let mut lost = vec![];
    v1.recovery.unread("recovery", &mut lost);
    for loss in lost {
        push_unique(&mut report.names, loss.what.split(": ").next().unwrap_or("recovery").into());
    }
    for file in v1.recovery.iter().flat_map(|r| &r.it) {
        let Ok(source) = &file.holds else { continue };
        let unsaved = &source.it;
        let label = format!("recovery/{}", file.name);
        let Ok(path) = validate_candidate_place(model, &unsaved.of.path, false) else {
            push_unique(&mut report.names, label);
            continue;
        };
        let base = match unsaved.of.base_sha256.parse() {
            Ok(hash) => OnDisk::File(DiskHas { hash }),
            Err(_) if unsaved.of.base_sha256.is_empty() && unsaved.of.ino == 0 => OnDisk::Nothing(DiskHasNothing {}),
            Err(_) => {
                push_unique(&mut report.names, label);
                continue;
            }
        };
        let Some(rev) = u64::try_from(unsaved.revision).ok().and_then(Count::new) else {
            push_unique(&mut report.names, label);
            continue;
        };
        let name = digest(file.name.as_bytes()) + docs::RECOVERY_END;
        let at = Wall::at(unsaved.of.created.max(0).saturating_mul(1000));
        let header = match docs::recovery_header(path.clone(), base, at, rev, &unsaved.text) {
            Ok(header) => header,
            Err(why) if why.code() == deckhand_protocol::error::ErrorCode::TooLarge => {
                push_unique(&mut report.names, label);
                continue;
            }
            Err(why) => return Err(io::Error::other(why.to_string())),
        };
        endpoints.push(path.told().into_string());
        copies.push(Copy { name, header, text: &unsaved.text });
    }
    report.copies = copies.len();
    Ok((report, copies))
}
const READ: OFlags = OFlags::RDONLY.union(OFlags::CLOEXEC).union(OFlags::NOFOLLOW).union(OFlags::NONBLOCK);
fn directory(parent: &File) -> io::Result<File> {
    let dir = File::from(rustix::fs::openat(parent, "recovery", READ | OFlags::DIRECTORY, Mode::empty())?);
    let m = dir.metadata()?;
    if m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o777 != 0o700 || m.dev() != parent.metadata()?.dev() {
        return Err(io::Error::other("recovery directory is not private"));
    }
    Ok(dir)
}
pub(crate) fn write_copies(parent: &File, copies: &[Copy<'_>]) -> io::Result<BTreeMap<String, String>> {
    let mut hashes = BTreeMap::new();
    if copies.is_empty() {
        return Ok(hashes);
    }
    rustix::fs::mkdirat(parent, "recovery", Mode::RWXU)?;
    let dir = directory(parent)?;
    for copy in copies {
        // Keep only one full image at a time; all size checks happened before installation.
        let mut image = copy.header.clone();
        image.extend_from_slice(copy.text.as_bytes());
        let mut file = File::from(rustix::fs::openat(&dir, copy.name.as_str(), OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR)?);
        file.write_all(&image)?;
        sync(&file, Sync::InOrder)?;
        hashes.insert(copy.name.clone(), digest(&image));
    }
    sync(&dir, Sync::InOrder)?;
    Ok(hashes)
}
pub(crate) fn verify(parent: &File, hashes: &BTreeMap<String, String>) -> io::Result<()> {
    if hashes.is_empty() {
        if matches!(rustix::fs::statat(parent, "recovery", rustix::fs::AtFlags::SYMLINK_NOFOLLOW), Err(Errno::NOENT)) {
            return Ok(());
        }
        return Err(io::Error::other("unexpected recovery directory"));
    }
    let dir = directory(parent)?;
    let changed = || io::Error::other("staged recovery copies changed");
    let mut count = 0;
    for entry in Dir::read_from(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_str().map_err(|_| changed())?;
        if name == "." || name == ".." {
            continue;
        }
        let expected = hashes.get(name).ok_or_else(changed)?;
        let mut file = File::from(rustix::fs::openat(&dir, name, READ, Mode::empty())?);
        let m = file.metadata()?;
        if !m.is_file() || m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o777 != 0o600 || m.nlink() != 1 || hash_bounded_fd(&mut file, 9 << 20)?.1 != *expected {
            return Err(changed());
        }
        count += 1;
    }
    if count != hashes.len() {
        return Err(changed());
    }
    Ok(())
}
