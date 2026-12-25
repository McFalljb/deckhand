//! What the workers log, on standard error. If nobody reads that, no worker waits for it: so many lines wait here, and the
//! others are left out and counted.

use std::{
    io::{Write, stderr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, SyncSender, channel, sync_channel},
    },
    thread,
    time::Duration,
};

const LINES_MAX: usize = 1024;
/// For the last lines, once every worker has ended.
const LAST: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct Log {
    lines: SyncSender<String>,
    left_out: Arc<AtomicUsize>,
}
/// Every `Log` is gone, and what was in it is written.
pub struct Written(Receiver<()>);

impl Log {
    pub fn open() -> (Self, Written) {
        let (lines, waiting) = sync_channel::<String>(LINES_MAX);
        let (says, written) = channel();
        let log = Self { lines, left_out: Arc::default() };
        let left_out = log.left_out.clone();
        thread::spawn(move || {
            // (whoever has closed it wants none)
            let write = |line: &str| _ = writeln!(stderr(), "{line}");
            for line in waiting {
                write(&line);
                match left_out.swap(0, Ordering::Relaxed) {
                    0 => {}
                    lines => write(&format!("deckhand-plugin-host: {lines} lines were left out here, since nobody read them")),
                }
            }
            let _ = says.send(());
        });
        (log, Written(written))
    }
    pub fn say(&self, line: String) {
        if self.lines.try_send(line).is_err() {
            self.left_out.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl Written {
    pub fn wait(self) {
        let _ = self.0.recv_timeout(LAST);
    }
}
