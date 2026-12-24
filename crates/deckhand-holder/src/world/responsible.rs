//! Whom macOS asks when a program in a terminal wants something private: the process that is *responsible* for it. That has
//! to be the holder, "Deckhand Core": a permission is its own then, and stays through every update of the app. launchd
//! makes it so. A holder that was started in another way is some app's, and starts itself again, declining that.
//! `tests/responsible.sh` asks macOS about all of this.

use std::ffi::{CString, c_int, c_void};

fn symbol(name: &std::ffi::CStr) -> Option<std::ptr::NonNull<c_void>> {
    // SAFETY: it looks a name up in what is loaded.
    std::ptr::NonNull::new(unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) })
}

/// Its number, or -1.
pub(super) fn for_this_process() -> i32 {
    let Some(ask) = symbol(c"responsibility_get_pid_responsible_for_pid") else { return -1 };
    // SAFETY: that is the function's type: a pid in, a pid out.
    let ask: extern "C" fn(c_int) -> c_int = unsafe { std::mem::transmute(ask.as_ptr()) };
    ask(std::process::id() as c_int)
}

/// If another process is responsible for this one, it becomes the same program again, with the same number and arguments
/// and `last`, for which nobody else is. Comes back if there is nothing to do, or if that can't be done: then macOS asks
/// about whoever started it, and everything else works.
pub(crate) fn begin_again(last: &str) {
    let own = std::process::id() as i32;
    if [own, -1].contains(&for_this_process()) {
        return;
    }
    let Some(disclaim) = symbol(c"responsibility_spawnattrs_setdisclaim") else { return };
    // SAFETY: that is the function's type: attributes, and whether to.
    let disclaim: extern "C" fn(*mut libc::posix_spawnattr_t, c_int) -> c_int = unsafe { std::mem::transmute(disclaim.as_ptr()) };
    let Some(program) = std::env::current_exe().ok().and_then(|p| CString::new(p.into_os_string().into_encoded_bytes()).ok()) else { return };
    let Ok(arguments) = std::env::args_os().chain([last.into()]).map(|a| CString::new(a.into_encoded_bytes())).collect::<Result<Vec<_>, _>>() else { return };
    let pointers: Vec<_> = arguments.iter().map(|a| a.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect();
    unsafe extern "C" {
        fn _NSGetEnviron() -> *mut *mut *mut libc::c_char;
    }
    // SAFETY: the list ends with a null, and all that it points to lives until the call is over. The environment is this
    // process's, which has one thread. The attributes are set up before they are used. It only returns if it failed.
    unsafe {
        let mut attributes = std::mem::zeroed();
        if libc::posix_spawnattr_init(&mut attributes) == 0 {
            libc::posix_spawnattr_setflags(&mut attributes, libc::POSIX_SPAWN_SETEXEC as _);
            disclaim(&mut attributes, 1);
            libc::posix_spawn(std::ptr::null_mut(), program.as_ptr(), std::ptr::null(), &attributes, pointers.as_ptr(), *_NSGetEnviron());
            libc::posix_spawnattr_destroy(&mut attributes);
        }
    }
}
