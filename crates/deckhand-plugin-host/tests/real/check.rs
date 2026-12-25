//! `deckhand-plugin-host check`: whether something can be a worker. Nothing of it runs.

use std::{fs, io::Write, os::unix::fs::symlink, path::Path};

use crate::rig::{Ends, program};

/// Its exit code, and what it said. `given`: on standard input.
fn check(args: &[&Path], given: &str) -> (Option<i32>, String) {
    let mut check = Ends(program().arg("check").args(args).spawn().unwrap());
    let _ = check.0.stdin.take().unwrap().write_all(given.as_bytes()); // (it may have ended already)
    let mut said = String::new();
    std::io::Read::read_to_string(&mut check.0.stderr.take().unwrap(), &mut said).unwrap();
    (check.0.wait().unwrap().code(), said)
}

#[test]
fn whether_it_parses_and_imports_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str, source: &str| {
        let path = folder.path().join(name);
        fs::write(&path, source).unwrap();
        path
    };
    const KIB_256: usize = 256 << 10;
    let runs_for_ever = "for (;;) deck.nothing()";
    let link = folder.path().join("link.js");
    symlink(file("good.js", runs_for_ever), &link).unwrap();
    let pipe = folder.path().join("pipe.js");
    rustix::fs::mknodat(rustix::fs::CWD, &pipe, rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR, 0).unwrap();
    for (path, says) in [
        (file("good.js", runs_for_ever), None),
        (file("full.js", &format!("//{}", "x".repeat(KIB_256 - 2))), None),
        (file("over.js", &format!("//{}", "x".repeat(KIB_256 - 1))), Some("larger than 256 KiB")),
        (file("empty.js", ""), Some("empty")),
        (file("bad.js", "\nlet = 1"), Some("worker/main.js:2")),
        (file("import.js", "import fs from \"fs\""), Some("fs")),
        (link, Some("link")),
        (pipe, Some("isn't a plain file")),
        (folder.path().into(), Some("isn't a plain file")),
        (folder.path().join("none.js"), Some("there is no file")),
    ] {
        let (code, said) = check(&[&path], "");
        assert!(code == Some(says.is_some().into()) && said.contains(says.unwrap_or_default()) && said.is_empty() == says.is_none(), "{}: {code:?} {said}", path.display());
    }
    assert_eq!(check(&["-".as_ref()], runs_for_ever), (Some(0), String::new()));
    assert_eq!(check(&["-".as_ref()], "deck.on(").0, Some(1));
    assert_eq!(check(&[], "").0, Some(2));
    assert_eq!(check(&["a".as_ref(), "b".as_ref()], "").0, Some(2));
}
