//! The window watches a few files for itself, by whatever program they change. (What the core has it watch goes
//! to the core.)

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use deckhand_wire::{commands::WindowCommand, watcher::FsWatcher};
use gpui_kit::{Context, Task};

/// The folders that files of some names are in.
pub struct FileWatch {
    paths: Vec<PathBuf>,
    /// To the thread that watches, and works out what: macOS takes a good part of a second for each folder.
    watches: mpsc::Sender<Vec<PathBuf>>,
    _heard: Task<()>,
}

impl FileWatch {
    /// `folders` says which are to be watched for the paths of [`Self::sync`]: it may look at the disk, for it is
    /// not asked on the window's thread. `changed` is called once such a file, for which `wants` holds, was not touched for `settles`, and each time
    /// other folders are watched from now on: it may have changed right before.
    pub fn new<T: 'static>(
        settles: Duration,
        folders: impl Fn(&[PathBuf]) -> BTreeSet<PathBuf> + Send + 'static,
        wants: impl Fn(&Path) -> bool + Send + 'static,
        changed: impl Fn(&mut T, &mut Context<T>) + 'static,
        cx: &mut Context<T>,
    ) -> Self {
        let (tell, heard) = async_channel::unbounded();
        let (watches, asked) = mpsc::channel::<Vec<PathBuf>>();
        let of = tell.clone();
        let sink = Box::new(move |seen| {
            if let WindowCommand::FsChanged { paths, .. } = seen
                && paths.iter().any(|path| wants(Path::new(path)))
            {
                let _ = of.try_send(());
            }
        });
        let watching = move || {
            let mut watcher = match FsWatcher::new(settles, sink) {
                Ok(watcher) => watcher.flat(),
                Err(why) => return eprintln!("Deckhand: no files are watched: {why}"),
            };
            let mut watched = BTreeSet::new();
            while let Ok(paths) = asked.recv() {
                let wanted = folders(&asked.try_iter().last().unwrap_or(paths));
                if wanted == watched {
                    continue;
                }
                watched = wanted;
                for (folder, why) in watcher.sync(&watched.iter().cloned().collect::<Vec<_>>()) {
                    eprintln!("Deckhand: {} is not watched: {why}", folder.display());
                }
                let _ = tell.try_send(());
            }
        };
        if let Err(why) = std::thread::Builder::new().name("deckhand-file-watch".into()).spawn(watching) {
            eprintln!("Deckhand: no files are watched: {why}");
        }
        let _heard = cx.spawn(async move |this, cx| {
            while heard.recv().await.is_ok() {
                if this.update(cx, &changed).is_err() {
                    return;
                }
            }
        });
        Self { paths: Vec::new(), watches, _heard }
    }

    /// Watches what these paths need, and nothing else.
    pub fn sync(&mut self, paths: Vec<PathBuf>) {
        if self.paths != paths {
            self.paths.clone_from(&paths);
            let _ = self.watches.send(paths);
        }
    }

    #[cfg(test)]
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use gpui_kit::{AppContext as _, HeadlessAppContext, NoopTextSystem};

    use super::*;

    /// The window gives the paths and goes on: what is to be watched for them is worked out on another thread,
    /// and only when other folders are watched is anything read again.
    #[test]
    fn the_folders_are_worked_out_on_another_thread() {
        struct Heard(usize);
        let dir = tempfile::tempdir().unwrap();
        let (tell, asked) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let folder = dir.path().to_owned();
        let folders = move |paths: &[PathBuf]| {
            wait.recv().unwrap(); // the disk is slow
            tell.send((paths.len(), std::thread::current().id())).unwrap();
            BTreeSet::from([folder.clone()])
        };
        let heard = cx.update(|cx| cx.new(|_| Heard(0)));
        let mut watch = cx.update(|cx| heard.update(cx, |_, cx| FileWatch::new(Duration::ZERO, folders, |_| false, |heard: &mut Heard, _| heard.0 += 1, cx)));
        let files = |n: usize| (0..n).map(|n| dir.path().join(n.to_string())).collect::<Vec<_>>();
        for n in [1, 2] {
            watch.sync(files(n)); // (it would wait here for ever)
            watch.sync(files(n));
            go.send(()).unwrap();
            let (paths, thread) = asked.recv_timeout(Duration::from_secs(20)).unwrap();
            assert!(paths == n && thread != std::thread::current().id());
            let late = Instant::now() + Duration::from_secs(20);
            while cx.read_entity(&heard, |heard, _| heard.0) == 0 {
                assert!(Instant::now() < late);
                std::thread::sleep(Duration::from_millis(5));
                cx.run_until_parked();
            }
        }
        drop(go);
        std::thread::sleep(Duration::from_millis(100));
        cx.run_until_parked();
        assert!(asked.try_recv().is_err(), "the same paths are nothing new");
        assert_eq!(cx.read_entity(&heard, |heard, _| heard.0), 1, "nor are the same folders");
    }
}
