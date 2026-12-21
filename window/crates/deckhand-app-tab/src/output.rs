//! What an app printed: the last lines, and its log file. Shared by the tab and the thread that
//! reads its pipe, which may outlive both a restart and the tab (a grandchild can hold the pipe).

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const LINES: usize = 2000;
const LINE_MAX: usize = 4096;

#[derive(Default)]
struct State {
    lines: VecDeque<String>,
    partial: Vec<u8>,
    log: Option<File>,
}

#[derive(Clone, Default)]
pub struct Output(Arc<Mutex<State>>);

impl Output {
    /// Appends to the log at `path` (none if it cannot be opened).
    pub fn to_file(path: &Path) -> Self {
        let _ = path.parent().map(std::fs::create_dir_all);
        let mut options = std::fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Self(Arc::new(Mutex::new(State { log: options.open(path).ok(), ..Default::default() })))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, bytes: &[u8]) {
        let mut state = self.lock();
        if let Some(log) = &mut state.log {
            let _ = log.write_all(bytes);
        }
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            let text = piece.strip_suffix(b"\n").unwrap_or(piece);
            let room = LINE_MAX.saturating_sub(state.partial.len()).min(text.len());
            state.partial.extend_from_slice(&text[..room]);
            if text.len() < piece.len() {
                let line = String::from_utf8_lossy(&std::mem::take(&mut state.partial)).into_owned();
                if state.lines.len() == LINES {
                    state.lines.pop_front();
                }
                state.lines.push_back(line);
            }
        }
    }

    /// A line of Deckhand's own.
    pub fn note(&self, text: &str) {
        self.push(format!("[Deckhand] {text}\n").as_bytes());
    }

    /// The last `n` lines, what is not a whole line yet included.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let state = self.lock();
        let partial = (!state.partial.is_empty()).then(|| String::from_utf8_lossy(&state.partial).into_owned());
        let whole = n - usize::from(partial.is_some()).min(n);
        state.lines.range(state.lines.len().saturating_sub(whole)..).cloned().chain(partial).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_lines_and_logs_all() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apps/7.log");
        let out = Output::to_file(&path);
        out.push(b"one\ntw");
        assert_eq!(out.tail(5), ["one", "tw"]);
        out.push(b"o\n\n");
        out.note("exited");
        assert_eq!(out.tail(3), ["two", "", "[Deckhand] exited"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n\n[Deckhand] exited\n");
        for i in 0..LINES * 2 {
            out.push(format!("{i}\n").as_bytes());
        }
        out.push(&[b'x'; LINE_MAX * 3]);
        let all = out.tail(usize::MAX);
        assert_eq!((all.len(), all[0].as_str(), all[LINES].len()), (LINES + 1, "2000", LINE_MAX));
    }
}
