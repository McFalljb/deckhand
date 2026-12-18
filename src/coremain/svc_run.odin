package main

// `deckhand-core-serve svc-run --log PATH --spec HASH -- PROGRAM ARGS...`: what the session holder
// runs for a service (core/services_run.odin; docs/plans/mods-and-services.md §4.4). The holder
// gives it the PTY's slave as fds 0, 1 and 2 and as its controlling terminal; it
//
//   1. opens the log with O_WRONLY|O_APPEND|O_CREAT, mode 0600 (never through a link);
//   2. takes the service's run lock: flock(LOCK_EX|LOCK_NB) on <service dir>/run.lock (the log's
//      folder's parent: <data>/services/<slug>/logs/current.log gives <data>/services/<slug>/run.lock),
//      kept at fd 100 exactly (core.SERVICE_RUN_LOCK_FD), not close-on-exec, so the program and
//      its children inherit it; the core counts a process as the service's only when it holds the
//      lock at that fd (a reader such as tail -f run.lock has it elsewhere).
//      The core tells its processes by it once the leader is gone (core.svc_group_ours), and a
//      held lock means the instance may still run. Held already: "already running" in the log,
//      exit 1;
//   3. keeps one PTY slave fd open at fd 101 or above (F_DUPFD, not close-on-exec): on macOS a
//      session leader with no slave fd open gets no SIGHUP when the master closes, so with it the
//      service ends with its holder, as a shell tab does;
//   4. puts the log on stdout and stderr;
//   5. reads stdin from /dev/null;
//   6. raises RLIMIT_NOFILE to its hard limit (OPEN_MAX at most, on macOS);
//   7. writes the start line ("— started pid N, spec 3f2a…");
//   8. execv's the program, which keeps this pid, group and session.
//
// The program has no terminal on its stdio, as under launchd or systemd. After execv nothing of the
// core's versioned folder is in its command line. A failure before execv says why in the log and
// exits 127.

import "core:c"
import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "../core"

SVC_RUN_USAGE :: "usage: deckhand-core-serve svc-run --log PATH --spec HASH -- PROGRAM ARGS..."

svc_run_main :: proc(args: []string) -> int {
	log_path, spec := "", ""
	rest := args
	for len(rest) > 0 && rest[0] != "--" {
		if len(rest) < 2 {
			fmt.eprintln(SVC_RUN_USAGE)
			return 2
		}
		switch rest[0] {
		case "--log":  log_path = rest[1]
		case "--spec": spec = rest[1]
		case:
			fmt.eprintln(SVC_RUN_USAGE)
			return 2
		}
		rest = rest[2:]
	}
	if len(rest) < 2 || rest[0] != "--" || !strings.has_prefix(log_path, "/") || !strings.has_prefix(rest[1], "/") {
		fmt.eprintln(SVC_RUN_USAGE)
		return 2
	}
	prog := rest[1:]
	log := posix.open(strings.clone_to_cstring(log_path), {.WRONLY, .APPEND, .CREAT, .NOFOLLOW}, {.IRUSR, .IWUSR})
	if log < 0 {
		fmt.eprintln("deckhand svc-run: cannot open the log:", log_path, posix.errno())
		return 127
	}
	// the run lock, before the start line: one instance per service at a time
	lock_path := fmt.tprintf("%s/%s", svc_dir_of(log_path), core.SERVICE_RUN_LOCK)
	lk := posix.open(strings.clone_to_cstring(lock_path), {.RDWR, .CREAT, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if lk < 0 || core.flock(c.int(lk), core.LOCK_EX | core.LOCK_NB) != 0 {
		why := lk < 0 ? fmt.tprintf("— could not open its run lock %s: %v\n", lock_path, posix.errno()) : "— already running: another instance of this service holds its run lock\n"
		posix.write(log, raw_data(why), len(why))
		return 1
	}
	// at SERVICE_RUN_LOCK_FD, inherited by the program and its children (FD_CLOEXEC cleared); the
	// lock is the open file's, so it lives while any of them keeps a copy
	if posix.dup2(lk, core.SERVICE_RUN_LOCK_FD) != core.SERVICE_RUN_LOCK_FD || posix.fcntl(core.SERVICE_RUN_LOCK_FD, .SETFD, c_int(0)) != 0 {
		why := fmt.tprintf("— could not keep its run lock at fd %d: %v\n", core.SERVICE_RUN_LOCK_FD, posix.errno())
		posix.write(log, raw_data(why), len(why))
		return 127
	}
	if lk != core.SERVICE_RUN_LOCK_FD do posix.close(lk)
	// the kept slave: fd 0 is the PTY's slave (the holder's spawn); a copy above the lock's fd stays
	// open across the execv (F_DUPFD leaves FD_CLOEXEC clear)
	posix.fcntl(posix.FD(0), .DUPFD, c_int(core.SERVICE_RUN_LOCK_FD + 1))
	posix.dup2(log, 1)
	posix.dup2(log, 2)
	if log > 2 do posix.close(log)
	null := posix.open("/dev/null", {})
	if null >= 0 {
		posix.dup2(null, 0)
		if null > 0 do posix.close(null)
	}
	lim: posix.rlimit
	if posix.getrlimit(.NOFILE, &lim) == .OK {
		want := lim.rlim_max
		when ODIN_OS == .Darwin do want = min(want, 10240) // OPEN_MAX: setrlimit refuses more
		if want > lim.rlim_cur {
			lim.rlim_cur = want
			posix.setrlimit(.NOFILE, &lim)
		}
	}
	line := fmt.tprintf("— started pid %d, spec %s…\n", posix.getpid(), spec)
	posix.write(1, raw_data(line), len(line))
	argv := make([dynamic]cstring, 0, len(prog) + 1)
	for a in prog do append(&argv, strings.clone_to_cstring(a))
	append(&argv, nil)
	posix.execv(argv[0], raw_data(argv[:]))
	why := fmt.tprintf("— could not start %s: %v\n", prog[0], posix.errno())
	posix.write(1, raw_data(why), len(why))
	return 127
}

@(private = "file")
c_int :: proc(n: int) -> i32 {return i32(n)}

// The service's folder: the log's folder's parent (<dir>/logs/current.log).
@(private = "file")
svc_dir_of :: proc(log_path: string) -> string {
	d := log_path[:max(strings.last_index_byte(log_path, '/'), 0)]
	return d[:max(strings.last_index_byte(d, '/'), 0)]
}
