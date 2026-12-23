//! What a process that was forked, and still is its parent's program, can't do.
#![cfg(unix)]

/// Code that has only `kernel` can't reach the Security framework.
#[test]
fn mistakes_that_dont_compile() {
    trybuild::TestCases::new().compile_fail("tests/after_fork/*.rs");
}

/// And if such code asks for the proof, it gets none. This process, which was started, gets one.
#[cfg(target_os = "macos")]
#[test]
fn a_forked_process_gets_no_proof() {
    use deckhand_trust::secframework::NotForked;
    assert!(NotForked::proof().is_some());
    // SAFETY: the child makes one system call, and ends without running anything of ours or the test's.
    let child = unsafe { libc::fork() };
    if child == 0 {
        let refused = NotForked::proof().is_none();
        // SAFETY: it ends the process, and nothing else.
        unsafe { libc::_exit(if refused { 7 } else { 1 }) }
    }
    assert!(child > 0, "fork: {}", std::io::Error::last_os_error());
    let mut status = 0;
    // SAFETY: `child` is ours, and `status` is writable.
    assert_eq!(unsafe { libc::waitpid(child, &mut status, 0) }, child);
    assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 7, "status {status:#x}");
}

/// A forked process has a copy of everything, of a proof in the thread's own storage too. There it proves nothing.
#[test]
fn a_proof_ends_with_the_process_that_asked_for_it() {
    use deckhand_trust::kernel::self_token;
    use deckhand_trust::secframework::{NotForked, check_peer, code_of_file, own_signature};
    use deckhand_trust::{CORE_IDS, Decision};
    thread_local!(static PROOF: NotForked = NotForked::proof().unwrap());
    let own = self_token().unwrap();
    let file = std::path::Path::new("/bin/sh");
    let is_code = |proof: &NotForked| code_of_file(proof, file).is_some();
    PROOF.with(|proof| assert!(is_code(proof)));
    // SAFETY: the child asks, which must end before anything of a framework, and ends.
    let child = unsafe { libc::fork() };
    if child == 0 {
        // SAFETY: it asks for a signal, in case the framework hangs after all.
        unsafe { libc::alarm(10) };
        let refused = PROOF.with(|proof| check_peer(proof, &own, CORE_IDS).0 == Decision::NoCode && !own_signature(proof).ok && !is_code(proof));
        // SAFETY: it ends the process, and nothing else.
        unsafe { libc::_exit(if refused { 7 } else { 1 }) }
    }
    assert!(child > 0, "fork: {}", std::io::Error::last_os_error());
    let mut status = 0;
    // SAFETY: `child` is ours, and `status` is writable.
    assert_eq!(unsafe { libc::waitpid(child, &mut status, 0) }, child);
    assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 7, "status {status:#x}");
}
