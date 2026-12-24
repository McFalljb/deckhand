//! Old versions go, and never one that somebody still uses: an agent that runs starts Deckhand's command line from the version
//! that it was started with, and loads its integration from there.
//!
//! **Whatever isn't known counts as in use.** Whoever asks for this knows who runs: the core, once it has attached to the
//! holder and every child of the holder's has been named to it.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use deckhand_files::programs;
use deckhand_os::places::Cores;
use rustix::process::Pid;

use super::{alone, installed, that_runs};

/// Who may use an installed version.
#[derive(Clone, Copy, Debug)]
pub struct Users<'a> {
    /// The holder and the cores that run. The kernel says which program each one runs.
    pub processes: &'a [Pid],
    /// For each child of the holder's that hasn't ended: the version that it was started with, as the core noted it down with
    /// the child. `None`: nobody did.
    pub children: &'a [Option<&'a str>],
}

/// Those of the installed versions that nobody uses. `users`: the version that each one names, or `None` if that isn't known.
fn unused(mut installed: BTreeSet<String>, users: &[Option<String>]) -> BTreeSet<String> {
    installed.retain(|version| users.iter().all(|used| used.as_ref().is_some_and(|used| used != version)));
    installed
}

/// Removes the versions that nobody uses any more, and says which. Nothing happens while an install is at work. It takes as long
/// as the disk does.
pub fn remove_unused(data: &Path, users: &Users) -> Result<Vec<String>, String> {
    let cores = Cores::of(data);
    if !cores.is_there()? {
        return Ok(vec![]);
    }
    let Some(_alone) = alone(&cores, Instant::now())? else { return Ok(vec![]) };
    // (whatever happened here, without a choice this isn't the time to remove something. An error ends it, too)
    let Some(choice) = cores.choice()? else { return Ok(vec![]) };
    let chosen = choice.links().into_iter().filter_map(|(_, version)| version).map(|version| Some(version.to_owned()));
    let running = users.processes.iter().map(|process| that_runs(&cores, *process));
    let children = users.children.iter().map(|version| version.map(str::to_owned));
    let users: Vec<_> = chosen.chain(running).chain(children).collect();
    let mut removed = vec![];
    for version in unused(installed(&cores).map_err(|e| format!("{}: {e}", cores.folder().display()))?, &users) {
        programs::remove(&cores.folder().join(&version)).map_err(|e| format!("{version} can't be removed: {e}"))?;
        removed.push(version);
    }
    Ok(removed)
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
        for all in (0..1024).map(|n| [n % 4, n / 4 % 4, n / 16 % 4, n / 64 % 4, n / 256]) {
            let [current, previous, turned_away, holder, child] = all;
            let users: Vec<_> = [current, previous, turned_away].into_iter().filter(|n| *n < 3).chain([holder, child]).map(some).collect();
            let gone = unused(installed.clone(), &users);
            for (n, name) in names.iter().enumerate() {
                let is_free = !all.contains(&n) && holder != 3 && child != 3;
                assert_eq!(gone.contains(*name), is_free, "{name}: {all:?}");
                if is_free { went += 1 } else { stayed += 1 }
            }
        }
        assert!(went > 50 && stayed > 50);
    }
}
