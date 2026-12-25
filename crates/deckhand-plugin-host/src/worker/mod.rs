//! Runs the workers that the core has given this process, each on a thread, in an engine and on a link of its own. So one that
//! hangs holds up no other.
//!
//! **The core's end is this process's end, at once, whatever it is doing.** The core holds the other end of standard input, and
//! one thread does nothing but wait for that to close. So no other wait in here has to look out for it.

mod life;

use std::{
    io::{self, Read},
    process::ExitCode,
    thread,
};

use deckhand_protocol::{limits::HOST_SETTINGS_BYTES_MAX, plugin::HostSettings};

use crate::log::Log;

/// So many lines of the workers wait for whoever reads the log.
const LOG_LINES_MAX: usize = 1024;

/// Until the last worker has ended.
pub fn run() -> ExitCode {
    let settings = match settings(&mut io::stdin().lock()) {
        Ok(settings) => settings,
        Err(why) => {
            eprintln!("deckhand-plugin-host: {why}");
            return ExitCode::from(2);
        }
    };
    thread::spawn(ends_with_the_core);
    let (log, written) = Log::open(LOG_LINES_MAX);
    let workers: Vec<_> = settings
        .workers
        .into_iter()
        .map(|worker| {
            let (socket, log) = (settings.socket.clone(), log.clone());
            thread::spawn(move || life::run(&socket, worker, log))
        })
        .collect();
    drop(log);
    // (what one panicked with is in the log, and it takes no other with it)
    let failed = workers.into_iter().map(thread::JoinHandle::join).filter(Result::is_err).count();
    written.wait();
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `HostSettings::write`, from the other side. The core's end, if it comes in the middle, is an error here.
fn settings(from: &mut impl Read) -> Result<HostSettings, String> {
    let mut length = [0; 4];
    from.read_exact(&mut length).map_err(|_| "its settings are to come on standard input, from Deckhand's core")?;
    let length = u32::from_le_bytes(length);
    if length > HOST_SETTINGS_BYTES_MAX {
        return Err(format!("its settings have {length} bytes, and may have {HOST_SETTINGS_BYTES_MAX}"));
    }
    let mut json = vec![0; length as usize];
    from.read_exact(&mut json).map_err(|_| "its settings end in the middle")?;
    HostSettings::read(&json).map_err(|why| why.to_string())
}

fn ends_with_the_core() {
    // (nothing more comes. An error is an end, too)
    let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
    // SAFETY: it ends the process and touches nothing in it. `exit` would first run what others have left for the end, and
    // could wait there for one of the threads.
    unsafe { libc::_exit(0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_are_cut_or_too_large_are_refused_without_a_word_of_them() {
        let json = br#"{"socket":"/x/core.sock","workers":[]}"#;
        let sent = |length: u32, json: &[u8]| [&length.to_le_bytes(), json].concat();
        let read = |bytes: &[u8]| settings(&mut &bytes[..]);
        let whole = sent(json.len() as u32, json);
        assert_eq!(read(&whole).unwrap().write().unwrap(), whole);
        assert_eq!(read(&[&whole[..], b"more"].concat()).unwrap().write().unwrap(), whole, "what follows isn't looked at here");
        for cut in 0..whole.len() {
            assert!(read(&whole[..cut]).is_err(), "{cut}");
        }
        assert!(read(&sent(HOST_SETTINGS_BYTES_MAX + 1, json)).unwrap_err().contains("may have"));
        let secret = br#"{"socket":"/x","workers":[{"token":"hunter2"}]}"#;
        assert!(!read(&sent(secret.len() as u32, secret)).unwrap_err().contains("hunter2"));
    }
}
