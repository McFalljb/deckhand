//! What scripts log, on standard error. If nobody reads that, no script waits for it: so many lines wait here, and the others are
//! left out and counted.

use std::{
    io::{Write, stderr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::Duration,
};

/// For the last lines, once every script has ended.
const LAST: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct Log {
    lines: Sender<String>,
    count: Arc<Count>,
}
struct Count {
    most: usize,
    waiting: AtomicUsize,
    left_out: AtomicUsize,
}
/// Every `Log` is gone, and what was in it is written.
pub struct Written(Receiver<()>);

impl Log {
    /// `most`: how many lines can wait.
    pub fn open(most: usize) -> (Self, Written) {
        let (lines, waiting) = channel::<String>();
        let (says, written) = channel();
        let log = Self { lines, count: Arc::new(Count { most, waiting: AtomicUsize::new(0), left_out: AtomicUsize::new(0) }) };
        let count = log.count.clone();
        thread::spawn(move || {
            // (whoever has closed it wants none)
            let write = |line: &str| _ = writeln!(stderr(), "{line}");
            for line in waiting {
                write(&line);
                count.waiting.fetch_sub(1, Relaxed);
                match count.left_out.swap(0, Relaxed) {
                    0 => {}
                    lines => write(&format!("deckhand-plugin-host: {lines} lines were left out here, since nobody read them")),
                }
            }
            let _ = says.send(());
        });
        (log, Written(written))
    }
    pub fn say(&self, line: String) {
        if self.count.waiting.fetch_add(1, Relaxed) < self.count.most {
            let _ = self.lines.send(line);
        } else {
            self.count.waiting.fetch_sub(1, Relaxed);
            self.count.left_out.fetch_add(1, Relaxed);
        }
    }
}
impl Written {
    pub fn wait(self) {
        let _ = self.0.recv_timeout(LAST);
    }
}
