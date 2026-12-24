//! The rules, one table each, and what they are fed on a real system.

use deckhand_trust::kernel::*;
use deckhand_trust::*;

const ME: u32 = 501;
const LEAF: &str = "0123456789abcdef0123456789abcdef01234567";
const TEAM: &str = "ABCDE12345";

fn peer(pid: i32, pidversion: i32, euid: u32) -> Peer {
    Peer { ok: true, pid, pidversion, euid }
}

#[test]
fn peer_allowed_table() {
    for (peer, want) in [
        (peer(10, 1, ME), Decision::Allow),
        (peer(10, 1, 0), Decision::OtherUser), // root is another user too
        (peer(10, 1, 502), Decision::OtherUser),
        (Peer::default(), Decision::NoPeer), // it has already exited
    ] {
        assert_eq!(peer_allowed(ME, peer), want, "{peer:?}");
    }
}

#[test]
fn peer_still_table() {
    let before = peer(10, 7, ME);
    for (now, want) in [
        (before, Decision::Allow),
        (peer(10, 8, ME), Decision::Changed), // another program since
        (peer(11, 7, ME), Decision::Changed), // the socket went to a child
        (peer(10, 7, 0), Decision::Changed),
        (Peer::default(), Decision::NoPeer),
    ] {
        assert_eq!(peer_still(before, now), want, "{now:?}");
    }
}

#[test]
fn peer_is_table() {
    let it = peer(42, 3, ME);
    for (uid, expected, peer, want) in [
        (ME, 42, it, Decision::Allow),
        (ME, 43, it, Decision::Changed), // relayed, or posing
        (ME, 0, it, Decision::Changed),  // an unknown pid is nobody's
        (ME, 0, peer(0, 3, ME), Decision::Changed),
        (ME, -42, it, Decision::Changed),
        (ME, 42 + (1 << 32), it, Decision::Changed), // nothing is cut off
        (502, 42, it, Decision::OtherUser),
        (ME, 42, Peer::default(), Decision::NoPeer),
    ] {
        assert_eq!(peer_is(uid, expected, peer), want, "{expected}");
    }
}

#[test]
fn successor_table() {
    let old_program = if cfg!(target_os = "linux") { Decision::Allow } else { Decision::NotExec };
    for (holder, peer, want) in [
        (100, peer(100, 8, ME), Decision::Allow),
        (100, peer(100, 7, ME), old_program),
        (100, peer(101, 8, ME), Decision::Changed),
        (100, peer(100, 8, 0), Decision::OtherUser),
        (100, Peer::default(), Decision::NoPeer),
        (0, peer(0, 8, ME), Decision::Changed),
    ] {
        assert_eq!(successor_allowed(ME, holder, 7, peer), want, "{peer:?}");
    }
}

#[test]
fn image_allowed_table() {
    let code = |valid, identifier: &str| Some(CodeIdentity { valid, identifier: identifier.into() });
    let own = code(true, "dev.deckhand.core");
    for (own, got, want) in [
        (&own, own.clone(), Decision::Allow),
        (&own, code(true, "dev.deckhand.evil"), Decision::WrongIdentity),
        (&own, code(true, "dev.deckhand.core.x"), Decision::WrongIdentity),
        (&own, code(true, ""), Decision::WrongIdentity),
        (&own, code(false, "dev.deckhand.core"), Decision::BadSignature),
        (&own, None, Decision::NoCode),
        // our own is unknown: nothing passes
        (&None, own.clone(), Decision::NoCode),
        (&code(true, ""), code(true, ""), Decision::NoCode),
    ] {
        assert_eq!(image_allowed(own.as_ref(), got.as_ref()), want, "{got:?}");
    }
}

#[test]
fn mode_of_signature_table() {
    use Mode::*;
    for (adhoc, leaf, team, apple, want) in [
        (true, "", "", false, Some(Adhoc)),
        (true, LEAF, TEAM, true, Some(Adhoc)), // no signer to trust, whatever else it says
        (false, LEAF, "", false, Some(SelfSigned)),
        (false, LEAF, TEAM, true, Some(DeveloperId)),
        (false, LEAF, TEAM, false, Some(SelfSigned)), // our own certificate may name a unit too
        (false, LEAF, "", true, None),
        (false, LEAF, "abcde12345", true, None),
        (false, LEAF, "ABCDE\"1234", true, None),
        (false, "", "", false, None),
        (false, "0123", "", false, None),
        (false, "0123456789ABCDEF0123456789ABCDEF01234567", "", false, None),
    ] {
        assert_eq!(mode_of_signature(adhoc, leaf, team, apple), want, "{adhoc} {leaf:?} {team:?} {apple}");
    }
}

fn own(mode: Mode) -> OwnSignature {
    OwnSignature { ok: true, mode, identifier: "dev.deckhand.core".into(), leaf_sha1: LEAF.into(), team_id: TEAM.into() }
}

#[test]
fn peer_requirement_table() {
    use Mode::*;
    let anchor = format!(r#"anchor apple generic and certificate leaf[subject.OU] = "{TEAM}" and "#);
    for (own, ids, want) in [
        (own(Adhoc), &["dev.deckhand.core"][..], Some(r#"identifier "dev.deckhand.core""#.to_owned())),
        (own(SelfSigned), &["dev.deckhand.core"], Some(format!(r#"identifier "dev.deckhand.core" and certificate leaf = H"{LEAF}""#))),
        (own(SelfSigned), &["a", "b"], Some(format!(r#"(identifier "a" or identifier "b") and certificate leaf = H"{LEAF}""#))),
        (own(DeveloperId), &["dev.deckhand.core"], Some(format!(r#"{anchor}identifier "dev.deckhand.core""#))),
        (own(DeveloperId), &["a", "b"], Some(format!(r#"{anchor}(identifier "a" or identifier "b")"#))),
        (OwnSignature::default(), &["dev.deckhand.core"], None),
        (own(SelfSigned), &[], None),
        (own(SelfSigned), &[""], None),
        // nothing that the requirement's language would read as its own
        (own(SelfSigned), &[r#"x" or anchor apple"#], None),
        (own(SelfSigned), &["dev.deckhand.core", "a b"], None),
        (OwnSignature { leaf_sha1: "bad".into(), ..own(SelfSigned) }, &["x"], None),
        (OwnSignature { team_id: r#"X" or ""#.into(), ..own(DeveloperId) }, &["x"], None),
    ] {
        assert_eq!(peer_requirement(&own, ids), want, "{own:?} {ids:?}");
    }
}

#[test]
fn peer_code_allowed_table() {
    use Mode::*;
    let window = |change: fn(&mut CodeCheck)| {
        let mut code = CodeCheck { found: true, valid: true, meets: true, identifier: "dev.deckhand.app".into(), ..Default::default() };
        change(&mut code);
        code
    };
    for (mode, got, want) in [
        (Adhoc, window(|_| ()), Decision::Allow),
        (SelfSigned, window(|_| ()), Decision::Allow),
        (SelfSigned, window(|c| c.identifier = "dev.deckhand.core".into()), Decision::WrongIdentity),
        (SelfSigned, window(|c| c.identifier.clear()), Decision::WrongIdentity),
        (SelfSigned, window(|c| c.meets = false), Decision::WrongSigner),
        (Adhoc, window(|c| c.meets = false), Decision::WrongSigner),
        (SelfSigned, window(|c| (c.valid, c.meets) = (false, false)), Decision::BadSignature),
        (SelfSigned, window(|c| c.found = false), Decision::NoCode),
        (DeveloperId, window(|c| c.flags = CS_RUNTIME), Decision::Allow),
        (DeveloperId, window(|_| ()), Decision::NoRuntime),
        (DeveloperId, window(|c| c.flags = CS_RUNTIME | CS_GET_TASK_ALLOW), Decision::Debuggable),
        (DeveloperId, window(|c| (c.flags, c.meets) = (CS_RUNTIME, false)), Decision::WrongSigner),
        // the other two can't have the hardened runtime: the browser engine wouldn't load
        (SelfSigned, window(|c| c.flags = CS_GET_TASK_ALLOW), Decision::Allow),
    ] {
        assert_eq!(peer_code_allowed(&own(mode), WINDOW_IDS, &got), want, "{mode:?} {got:?}");
    }
    let good = window(|_| ());
    assert_eq!(peer_code_allowed(&OwnSignature::default(), WINDOW_IDS, &good), Decision::NoCode, "our own signature is unknown");
    assert_eq!(peer_code_allowed(&own(Adhoc), &[], &good), Decision::WrongIdentity, "nobody is expected");
}

#[test]
fn identifier_tables() {
    assert_eq!(WINDOW_IDS, ["dev.deckhand.app"]);
    assert_eq!(CORE_IDS, ["dev.deckhand.core"]);
}

#[cfg(unix)]
mod live {
    use std::fs::Permissions;
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command};

    use deckhand_trust::secframework::{NotForked, check_file, code_of_file};

    use super::*;

    /// A shell with the other end of the socket as its input. It is killed at the end, and if this program is killed
    /// itself, its input ends.
    struct Shell(UnixStream, Child);
    impl Shell {
        fn run(script: &str) -> Self {
            let (ours, theirs) = UnixStream::pair().unwrap();
            assert!(name_writers(ours.as_raw_fd()));
            Self(ours, Command::new("/bin/sh").args(["-c", script]).stdin(OwnedFd::from(theirs)).spawn().unwrap())
        }
    }
    impl Drop for Shell {
        fn drop(&mut self) {
            let _ = self.1.kill();
            let _ = self.1.wait();
        }
    }

    #[test]
    fn peer_read_socketpair() {
        let (a, _b) = UnixStream::pair().unwrap();
        let p = peer_read(a.as_raw_fd());
        assert_eq!((p.ok, p.pid, p.euid), (true, std::process::id() as i32, own_uid()));
        assert_eq!(peer_allowed(own_uid(), p), Decision::Allow);
        assert_eq!(peer_still(p, peer_read(a.as_raw_fd())), Decision::Allow);
        assert_eq!(self_peer(), p);
        assert!(!peer_read(std::io::stdin().as_raw_fd()).ok || cfg!(target_os = "linux"), "not a socket");
    }

    /// A handoff asks who wrote, not who made the pair: that was the giver itself.
    #[test]
    fn a_read_names_who_wrote_it() {
        let shell = Shell::run("printf hello >&0; read x");
        let mut got = vec![];
        while got.len() < 5 {
            let mut ready = [rustix::event::PollFd::new(&shell.0, rustix::event::PollFlags::IN)];
            rustix::event::poll(&mut ready, None).unwrap();
            let mut bytes = [0; 5];
            let (n, peer, tok) = read_named(shell.0.as_raw_fd(), &mut bytes).unwrap();
            got.extend_from_slice(&bytes[..n]);
            assert_eq!(peer_is(own_uid(), shell.1.id().into(), peer), Decision::Allow);
            assert_eq!(tok.val[5], shell.1.id());
        }
        assert_eq!(got, b"hello");
        assert_eq!(read_named(shell.0.as_raw_fd(), &mut [0; 5]), None, "nothing is there");
    }

    /// Nobody can slip a descriptor in where only words are expected.
    #[test]
    fn a_descriptor_that_comes_with_a_read_is_not_kept() {
        use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
        let (a, b) = UnixStream::pair().unwrap();
        assert!(name_writers(a.as_raw_fd()));
        let (mut reader, writer) = std::io::pipe().unwrap();
        let fds = [std::os::fd::AsFd::as_fd(&writer)];
        let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        assert!(control.push(SendAncillaryMessage::ScmRights(&fds)));
        sendmsg(&b, &[std::io::IoSlice::new(b"x")], &mut control, SendFlags::empty()).unwrap();
        assert_eq!(read_named(a.as_raw_fd(), &mut [0; 8]), None);
        drop(writer);
        // the pipe ends only when no copy of its writing end is left
        assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn self_identity_reads() {
        let (a, mut b) = UnixStream::pair().unwrap();
        b.write_all(b"x").unwrap();
        let (_, tok) = peer_read_token(a.as_raw_fd());
        let own = code_of_self();
        assert!(own.as_ref().is_some_and(|c| c.valid && !c.identifier.is_empty()), "{own:?}");
        assert_eq!(code_of_peer(&tok), own);
        assert_eq!(image_allowed(own.as_ref(), code_of_peer(&tok).as_ref()), Decision::Allow);
        // the system's shell is somebody else's
        let proof = NotForked::proof().unwrap();
        let shell = code_of_file(&proof, "/bin/sh".as_ref());
        assert_eq!(image_allowed(own.as_ref(), shell.as_ref()), Decision::WrongIdentity, "{shell:?}");
        if cfg!(target_os = "macos") {
            assert_eq!(shell.unwrap().identifier, "com.apple.sh");
        }
        for no_file in ["/nonexistent/deckhand-core", "", "/bin/sh\0", "/bin/sh\0x"] {
            assert_eq!(code_of_file(&proof, no_file.as_ref()), None, "{no_file:?}");
        }
    }

    /// With the real framework: ourselves, another identifier, and a program that was replaced since.
    #[cfg(target_os = "macos")]
    #[test]
    fn peer_dr_check_real() {
        use deckhand_trust::secframework::{check_peer, own_signature};
        let proof = NotForked::proof().unwrap();
        let own = own_signature(&proof);
        assert!(own.ok && own.mode == Mode::Adhoc && !own.identifier.is_empty(), "{own:?}");
        let ids = [own.identifier.as_str()];
        let (a, _b) = UnixStream::pair().unwrap();
        let (_, tok) = peer_read_token(a.as_raw_fd());
        let (d, got) = check_peer(&proof, &tok, &ids);
        assert_eq!((d, &got.identifier), (Decision::Allow, &own.identifier));
        assert_eq!(check_peer(&proof, &tok, &["dev.deckhand.other"]).0, Decision::WrongIdentity);
        assert!(core_peer_check(a.as_raw_fd()).is_err(), "we aren't the core");

        let mut shell = Shell::run("printf x >&0; read y; exec /bin/cat");
        shell.0.read_exact(&mut [0]).unwrap();
        let (before, tok) = peer_read_token(shell.0.as_raw_fd());
        assert_eq!(before.pid, shell.1.id() as i32);
        let (d, got) = check_peer(&proof, &tok, &ids);
        assert!(d == Decision::WrongIdentity && got.identifier.starts_with("com.apple."), "{d:?} {got:?}");
        shell.0.write_all(b"go\n").unwrap();
        while peer_still(before, peer_read(shell.0.as_raw_fd())) == Decision::Allow {
            std::thread::yield_now();
        }
        let (d, got) = check_peer(&proof, &tok, &[&got.identifier]);
        assert_eq!((d, got.found, got.status), (Decision::NoCode, false, -67065));
        assert_eq!(code_of_peer(&tok), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn code_identity_of_file_linux() {
        let own = code_of_self().unwrap();
        assert_eq!(own, CodeIdentity { valid: true, identifier: CORE_IDS[0].into() });
        let folder = tempfile::tempdir().unwrap();
        let proof = NotForked::proof().unwrap();
        let ask = |name: &str| {
            let path = folder.path().join(name);
            let decision = image_allowed(Some(&own), code_of_file(&proof, &path).as_ref());
            assert_eq!(check_file(&proof, &path, CORE_IDS), decision, "{name}: the same question");
            decision
        };
        for (name, bytes, mode, want) in [
            ("ok", &b"\x7fELF\x02\x01\x01\0"[..], 0o755, Decision::Allow),
            ("our group may write it", b"\x7fELF\x02\x01\x01\0", 0o775, Decision::Allow),
            ("anybody may write it", b"\x7fELF\x02\x01\x01\0", 0o757, Decision::BadSignature),
            ("script", b"#!/bin/sh\n", 0o700, Decision::BadSignature),
            ("short", b"\x7fE", 0o700, Decision::BadSignature),
        ] {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            std::fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
            assert_eq!(ask(name), want, "{name}");
        }
        std::os::unix::fs::symlink("ok", folder.path().join("link")).unwrap();
        assert_eq!(ask("link"), Decision::Allow, "a link is what it leads to");
        // it is refused, and it doesn't hold us up
        rustix::fs::mknodat(rustix::fs::CWD, folder.path().join("pipe"), rustix::fs::FileType::Fifo, rustix::fs::Mode::RWXU, 0).unwrap();
        assert_eq!((ask("pipe"), ask(".")), (Decision::NoCode, Decision::NoCode));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_changed_file_is_not_valid() {
        let proof = NotForked::proof().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("copy");
        std::fs::copy(std::env::current_exe().unwrap(), &copy).unwrap();
        let own = code_of_self();
        let ask = || image_allowed(own.as_ref(), code_of_file(&proof, &copy).as_ref());
        assert_eq!(ask(), Decision::Allow);
        std::fs::set_permissions(&copy, Permissions::from_mode(0o755)).unwrap();
        let mut bytes = std::fs::read(&copy).unwrap();
        bytes[0x4000] ^= 1;
        std::fs::remove_file(&copy).unwrap();
        std::fs::write(&copy, bytes).unwrap();
        assert_eq!(ask(), Decision::BadSignature);
    }

    /// Every file of a bundle counts, not only the program that it is named after.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_bundle_is_ours_as_long_as_nothing_in_it_was_changed() {
        let proof = NotForked::proof().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let bundle = folder.path().join("Some Core.app");
        let at = |name: &str| bundle.join("Contents").join(name);
        for name in ["MacOS", "Resources/deep"] {
            std::fs::create_dir_all(at(name)).unwrap();
        }
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>main</string><key>CFBundleIdentifier</key><string>dev.deckhand.core</string></dict></plist>"#;
        std::fs::write(at("Info.plist"), plist).unwrap();
        std::fs::write(at("Resources/deep/notes"), "as it was").unwrap();
        let program = std::env::current_exe().unwrap();
        for name in ["main", "beside"] {
            std::fs::copy(&program, at("MacOS").join(name)).unwrap();
        }
        // signed by nobody, as this test is
        let sign = |arguments: &[&str], path: &std::path::Path| {
            let done = Command::new("/usr/bin/codesign").args(["-f", "-s", "-"]).args(arguments).arg(path).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        sign(&["-i", "dev.deckhand.cli"], &at("MacOS/beside"));
        sign(&[], &bundle);
        let ask = |ids: &[&str]| check_file(&proof, &bundle, ids);
        assert_eq!(ask(CORE_IDS), Decision::Allow);
        assert_eq!(ask(WINDOW_IDS), Decision::WrongIdentity);
        assert_eq!(check_file(&proof, &at("MacOS/beside"), CORE_IDS), Decision::WrongIdentity);
        assert_eq!(check_file(&proof, &folder.path().join("none"), CORE_IDS), Decision::NoCode);

        std::fs::write(at("Resources/deep/notes"), "changed").unwrap();
        assert_eq!(ask(CORE_IDS), Decision::BadSignature);
        std::fs::write(at("Resources/deep/notes"), "as it was").unwrap();
        assert_eq!(ask(CORE_IDS), Decision::Allow);
        std::fs::write(at("Resources/more"), "").unwrap();
        assert_eq!(ask(CORE_IDS), Decision::BadSignature);
        std::fs::remove_file(at("Resources/more")).unwrap();
        // the other program, by one that is valid but isn't the one that was sealed
        std::fs::remove_file(at("MacOS/beside")).unwrap();
        std::fs::copy(&program, at("MacOS/beside")).unwrap();
        assert_eq!(ask(CORE_IDS), Decision::BadSignature);
    }
}
