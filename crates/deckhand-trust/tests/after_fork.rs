//! What a process that was forked, and still is its parent's program, can't do.

/// Code that has only `kernel` can't reach the Security framework.
#[test]
fn it_does_not_compile() {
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
    let mut status = 0;
    // SAFETY: `child` is ours, and `status` is writable.
    assert_eq!(unsafe { libc::waitpid(child, &mut status, 0) }, child);
    assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 7, "status {status:#x}");
}
