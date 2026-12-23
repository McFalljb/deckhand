//! The window watches a few files for itself, by whatever program they change. (What the core has it watch goes
//! to the core.)

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use deckhand_wire::{commands::WindowCommand, watcher::FsWatcher};
use gpui_kit::{Context, Task};

/// The folders that files of some names are in.
pub struct FileWatch {
    folders: Vec<PathBuf>,
    /// To the thread that watches: macOS takes a good part of a second for each folder.
    watches: mpsc::Sender<Vec<PathBuf>>,
    _heard: Task<()>,
}

impl FileWatch {
    /// `changed` is called once such a file, for which `wants` holds, was not touched for `settles`, and each time
    /// other folders are watched from now on: it may have changed right before.
    pub fn new<T: 'static>(settles: Duration, wants: impl Fn(&Path) -> bool + Send + 'static, changed: impl Fn(&mut T, &mut Context<T>) + 'static, cx: &mut Context<T>) -> Self {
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
            while let Ok(folders) = asked.recv() {
                let last = asked.try_iter().last().unwrap_or(folders);
                for (folder, why) in watcher.sync(&last) {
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
        Self { folders: Vec::new(), watches, _heard }
    }

    /// Watches these folders, and no others.
    pub fn sync(&mut self, folders: Vec<PathBuf>) {
        if self.folders != folders {
            self.folders.clone_from(&folders);
            let _ = self.watches.send(folders);
        }
    }

    #[cfg(test)]
    pub fn folders(&self) -> usize {
        self.folders.len()
    }
}
