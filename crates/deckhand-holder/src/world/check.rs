//! Whether a program is one of ours. macOS's framework for that leaves threads behind for seconds, and a process with a
//! second thread mustn't fork, as the holder does all the time. So a short-lived program is asked: this same one, as
//! `deckhand-core check ...`. It answers by how it ends.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use deckhand_trust::kernel::{AuditToken, code_of_self, image_allowed};
use deckhand_trust::secframework::{NotForked, check_peer, code_of_file};
use deckhand_trust::{Decision, WINDOW_IDS};

pub(super) enum Question<'a> {
    /// Does the file hold a program of the core's kind, signed as this one is?
    Core(&'a Path),
    /// Is the process that a socket named Deckhand's window?
    #[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "only macOS has a window that asks"))]
    Window(&'a AuditToken),
}

/// Waits for the answer, but not longer than until then. `Err`: no, or nobody knows, and why, for the log.
pub(super) fn ask(question: &Question<'_>, until: Instant) -> Result<(), String> {
    let (what, about) = match question {
        Question::Core(file) => ("core", file.as_os_str().to_owned()),
        Question::Window(token) => ("window", token.val.map(|v| format!("{v:x}")).join(".").into()),
    };
    // its reasons go where ours go: to the log
    let asked = Command::new(own_program()).args(["check".as_ref(), what.as_ref(), about.as_os_str()]).env_clear().stdin(Stdio::null()).stdout(Stdio::null()).spawn();
    let mut asked = asked.map_err(|e| format!("the check couldn't be started: {e}"))?;
    match wait(&mut asked, until) {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(format!("it isn't one of ours ({status})")),
        None => Err("the check took too long".into()),
    }
}

/// `check core FILE` and `check window TOKEN`. `None`: that isn't how it is asked.
pub(crate) fn answer(args: &[String]) -> Option<ExitCode> {
    let [what, about] = args else { return None };
    let decision = match (what.as_str(), NotForked::proof()) {
        (_, None) => Decision::NoCode,
        ("core", Some(proof)) => image_allowed(code_of_self().as_ref(), code_of_file(&proof, Path::new(about)).as_ref()),
        ("window", Some(proof)) => {
            let words = about.split('.').map(|v| u32::from_str_radix(v, 16).ok()).collect::<Option<Vec<_>>>()?;
            check_peer(&proof, &AuditToken { val: words.try_into().ok()? }, WINDOW_IDS).0
        }
        _ => return None,
    };
    if decision != Decision::Allow {
        eprintln!("deckhand-core: check {what}: {}", decision.odin_name());
    }
    Some(if decision == Decision::Allow { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// This very program. On Linux that finds it even if its file was replaced or removed since.
pub(super) fn own_program() -> PathBuf {
    if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe().unwrap_or_default() }
}

/// How it ended. `None`: it didn't in time, and was killed.
pub(super) fn wait(child: &mut std::process::Child, until: Instant) -> Option<ExitStatus> {
    const STEP: Duration = Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < until => std::thread::sleep(STEP),
            _ => break,
        }
    }
    let _ = child.kill();
    // One that is stuck in the system can't be waited for. It stays on this process's list until it ends
    for _ in 0..50 {
        if !matches!(child.try_wait(), Ok(None)) {
            break;
        }
        std::thread::sleep(STEP);
    }
    None
}
