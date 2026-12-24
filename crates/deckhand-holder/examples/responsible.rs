//! What `tests/responsible.sh` signs and starts: as little of a holder as shows whom macOS asks about, when a program
//! that the holder started wants something private. That is the *responsible* process, and a grant is that one's.
//!
//! ```text
//! responsible hold OUT [disclaim]     starts a child, becomes another program in place, starts a second child, forks a
//!                                     copy of itself as a keeper is, which starts a third, and is then killed
//! responsible who PID                 the process that is responsible for PID
//! ```
//! `OUT` gets a line for each question: what, pid, responsible pid. Every process ends by itself after a while.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("responsible: only macOS has such a thing");
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, exit};
    use std::time::Duration;

    use deckhand_os::process::{fork, reset_signals};
    use rustix::process::{Pid, Signal, getpid, getppid, kill_process};

    /// Says in the environment which process has done it, since the program begins again.
    const DONE: &str = "_RESPONSIBLE_FOR_ITSELF";

    pub fn main() {
        let args: Vec<_> = std::env::args().collect();
        let words: Vec<_> = args.iter().skip(1).map(String::as_str).collect();
        match words[..] {
            ["who", pid] => println!("{}", responsible(pid.parse().expect("a pid"))),
            ["hold", out] => hold(out),
            ["hold", out, "disclaim"] => {
                if std::env::var(DONE).ok() != Some(own().to_string()) {
                    begin_again_responsible(&args);
                }
                hold(out);
            }
            ["after", out, first] => after(out, first.parse().expect("a pid")),
            _ => {
                eprintln!("usage: responsible hold OUT [disclaim] | who PID");
                exit(2);
            }
        }
    }

    fn own() -> i32 {
        getpid().as_raw_nonzero().get()
    }

    fn symbol(name: &std::ffi::CStr) -> *mut c_void {
        // SAFETY: it looks a name up in what is loaded.
        let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        assert!(!found.is_null(), "this macOS has no {name:?}");
        found
    }

    fn responsible(pid: i32) -> i32 {
        // SAFETY: that is the function's type: a pid in, a pid out.
        let ask: extern "C" fn(c_int) -> c_int = unsafe { std::mem::transmute(symbol(c"responsibility_get_pid_responsible_for_pid")) };
        ask(pid)
    }

    /// The same program in the same process, and from then on nobody else is responsible for it.
    fn begin_again_responsible(args: &[String]) -> ! {
        // SAFETY: that is the function's type: attributes, and whether to.
        let disclaim: extern "C" fn(*mut libc::posix_spawnattr_t, c_int) -> c_int = unsafe { std::mem::transmute(symbol(c"responsibility_spawnattrs_setdisclaim")) };
        let me = CString::new(std::env::current_exe().unwrap().into_os_string().into_encoded_bytes()).unwrap();
        let args: Vec<_> = args.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
        let env: Vec<_> = std::env::vars().chain([(DONE.to_owned(), own().to_string())]).map(|(k, v)| CString::new(format!("{k}={v}")).unwrap()).collect();
        let pointers = |of: &[CString]| of.iter().map(|s| s.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect::<Vec<*mut c_char>>();
        let (argv, envp) = (pointers(&args), pointers(&env));
        // SAFETY: every pointer is to something that lives here until the call is over. It only returns if it failed.
        unsafe {
            let mut attributes = std::mem::zeroed();
            libc::posix_spawnattr_init(&mut attributes);
            libc::posix_spawnattr_setflags(&mut attributes, libc::POSIX_SPAWN_SETEXEC as _);
            disclaim(&mut attributes, 1);
            let failed = libc::posix_spawn(std::ptr::null_mut(), me.as_ptr(), std::ptr::null(), &attributes, argv.as_ptr(), envp.as_ptr());
            panic!("posix_spawn: {}", std::io::Error::from_raw_os_error(failed));
        }
    }

    /// A shell with a program of its own, as in a terminal.
    fn start() -> i32 {
        let child = fork((), |()| {
            let _ = rustix::process::setsid();
            reset_signals();
            panic!("{}", Command::new("/bin/sh").args(["-c", "/bin/sleep 20 & wait"]).exec());
        });
        child.expect("fork").as_raw_nonzero().get()
    }

    /// What the shell started. Waits for it.
    fn grandchild(of: i32) -> i32 {
        for _ in 0..1000 {
            let mut pids = [0_i32; 8];
            // SAFETY: `pids` is writable for the bytes that are said.
            let n = unsafe { libc::proc_listchildpids(of, pids.as_mut_ptr().cast(), size_of_val(&pids) as c_int) };
            if n > 0 {
                return pids[0];
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{of} started nothing");
    }

    fn say(out: &str, what: &str, pid: i32) {
        let mut file = std::fs::File::options().append(true).create(true).open(out).unwrap();
        writeln!(file, "{what} {pid} {}", responsible(pid)).unwrap();
    }

    fn hold(out: &str) {
        let first = start();
        say(out, "holder", own());
        say(out, "child", first);
        say(out, "grandchild", grandchild(first));
        // the upgrade: another program in this process
        let me = std::env::current_exe().unwrap();
        panic!("{}", Command::new(me).args(["after", out, &first.to_string()]).exec());
    }

    fn after(out: &str, first: i32) {
        say(out, "upgraded-holder", own());
        say(out, "upgraded-child", first);
        say(out, "upgraded-grandchild", grandchild(first));
        let second = start();
        say(out, "upgraded-new-child", second);
        say(out, "upgraded-new-grandchild", grandchild(second));
        fork((out.to_owned(), first, own()), |(out, first, holder)| {
            while getppid().map(|p| p.as_raw_nonzero().get()) == Some(holder) {
                std::thread::sleep(Duration::from_millis(5));
            }
            say(&out, "adopted-keeper", own());
            say(&out, "adopted-child", first);
            let third = start();
            say(&out, "adopted-new-child", third);
            say(&out, "end", own());
            for shell in [first, third] {
                let _ = rustix::process::kill_process_group(Pid::from_raw(shell).unwrap(), Signal::KILL);
            }
            exit(0)
        })
        .expect("fork");
        let _ = rustix::process::kill_process_group(Pid::from_raw(second).unwrap(), Signal::KILL);
        let _ = kill_process(getpid(), Signal::KILL);
    }
}
