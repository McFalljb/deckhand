//! Old versions go, and never one that somebody still uses: an agent that runs starts Deckhand's command line from the version
//! that it was started with, and loads its integration from there.
//!
//! **Whatever isn't known counts as in use.** Whoever asks for this knows who runs: the core, once it has attached to the
//! holder and every child of the holder's has been named to it.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use deckhand_files::programs;
use deckhand_os::places::{self, Cores, Which};
use deckhand_os::process;
use rustix::process::Pid;

use super::{LOCK, file_number};
use crate::launch::only_one;

/// Who may use an installed version.
#[derive(Clone, Copy, Debug)]
pub struct Users<'a> {
    /// The holder and the cores that run. The kernel says which program each one runs.
    pub processes: &'a [Pid],
    /// For each child of the holder's that hasn't ended: the version that it was started with, as the core noted it down with
    /// the child. `None`: nobody did.
    pub children: &'a [Option<&'a str>],
}

/// Those of the installed versions that nobody uses. `running`: the version of each process and child, or `None` if that isn't
/// known.
fn unused<'a>(installed: &'a BTreeSet<String>, linked: &[Option<String>], running: &[Option<String>]) -> Vec<&'a String> {
    if running.contains(&None) {
        return vec![];
    }
    installed.iter().filter(|version| !linked.iter().chain(running).any(|used| used.as_ref() == Some(version))).collect()
}

/// Removes the versions that nobody uses any more, and says which. Nothing happens while an install is at work. It takes as long
/// as the disk does.
pub fn remove_unused(data: &Path, users: &Users) -> Result<Vec<String>, String> {
    let cores = Cores::of(data);
    let folder = cores.folder();
    if !cores.is_there()? {
        return Ok(vec![]);
    }
    let Ok(_one) = only_one(&folder.join(LOCK), Instant::now()) else { return Ok(vec![]) };
    // (what isn't named as a version isn't one of ours to remove)
    let installed: BTreeSet<String> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok().filter(|name| is_version(name)))
        .collect();
    let of_process = |pid: &Pid| {
        let runs = process::program(*pid)?;
        let has_it = |version: &&String| [places::CORE, places::HOLDER].iter().any(|name| file_number(&cores.program(version, name)) == Some(runs));
        // (one from elsewhere, or whose file was replaced since, isn't known)
        installed.iter().find(has_it).cloned()
    };
    let running: Vec<_> = users.processes.iter().map(of_process).chain(users.children.iter().map(|version| version.map(str::to_owned))).collect();
    let linked = [Which::Current, Which::Previous].map(|which| cores.version(which).and_then(|name| name.into_string().ok()));
    if linked[0].is_none() {
        return Ok(vec![]); // whatever happened here, this isn't the time to remove something
    }
    let mut removed = vec![];
    for version in unused(&installed, &linked, &running) {
        programs::remove(&folder.join(version)).map_err(|e| format!("{version} can't be removed: {e}"))?;
        removed.push(version.clone());
    }
    Ok(removed)
}

/// `<version>-<12 hex digits>`.
fn is_version(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(version, hash)| !version.is_empty() && !version.starts_with('.') && hash.len() == 12 && hash.bytes().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every way in which three versions can be linked and used, against the rule in one sentence.
    #[test]
    fn a_version_goes_only_if_nobody_can_use_it() {
        let names = ["1-a", "2-b", "3-c"];
        let installed: BTreeSet<String> = names.map(String::from).into();
        let some = |n: usize| names.get(n).map(|name| name.to_string());
        let (mut went, mut stayed) = (0, 0);
        // 3: there is no such link, or it isn't known what runs
        for (current, previous, holder, child) in (0..256).map(|n| (n % 4, n / 4 % 4, n / 16 % 4, n / 64)) {
            let gone = unused(&installed, &[some(current), some(previous)], &[some(holder), some(child)]);
            for (n, name) in names.iter().enumerate() {
                let is_free = ![current, previous, holder, child].contains(&n) && holder != 3 && child != 3;
                assert_eq!(gone.iter().any(|version| version == name), is_free, "{name}: {current} {previous} {holder} {child}");
                if is_free { went += 1 } else { stayed += 1 }
            }
        }
        assert!(went > 50 && stayed > 50);
    }

    #[test]
    fn only_what_is_named_as_a_version_is_one() {
        for name in ["0.1.0-0123456789ab", "1.2.3-beta-0123456789ab"] {
            assert!(is_version(name), "{name}");
        }
        for name in ["", "current", "notes", "-0123456789ab", "0.1.0", "0.1.0-0123456789AB", "0.1.0-0123456789abc", ".tmp-0123456789ab", "0.1.0-0123456789a/"] {
            assert!(!is_version(name), "{name}");
        }
    }
}
