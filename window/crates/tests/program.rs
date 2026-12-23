//! A program a test writes and then runs. A test takes this file in with `#[path]`.

use std::{
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
};

/// Writes the script `text` to `path`, to be run. A shell of its own does it: were the file open in this
/// process, a child that another test starts just then would have it open too for a moment, and Linux
/// runs no file that anyone may write to ("Text file busy").
pub fn write(path: &Path, text: &str) {
    let mut shell = Command::new("/bin/sh").args(["-c", "cat > \"$0\" && chmod 755 \"$0\""]).arg(path).stdin(Stdio::piped()).spawn().unwrap();
    shell.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    assert!(shell.wait().unwrap().success(), "{}", path.display());
}
