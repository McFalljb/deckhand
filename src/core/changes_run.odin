package core

// Runs a program for the Changes tab (changes.odin) in its own process
// group, so a timeout stops it and everything it started (git, a hook, the
// hook's children): SIGTERM to the group, changes_kill_grace, then SIGKILL
// to the group. Output comes through a pipe and is read while it runs; past
// `cap` bytes the reading stops and the group is stopped (Too_Big). Any
// thread; output in the temp allocator.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

when ODIN_OS == .Darwin {
	foreign import spawnlib "system:System.framework"
} else {
	foreign import spawnlib "system:c"
}

@(default_calling_convention = "c")
foreign spawnlib {
	posix_spawnattr_init :: proc(attr: rawptr) -> posix.Errno ---
	posix_spawnattr_destroy :: proc(attr: rawptr) -> posix.Errno ---
	posix_spawnattr_setflags :: proc(attr: rawptr, flags: i16) -> posix.Errno ---
	posix_spawnattr_setpgroup :: proc(attr: rawptr, pgroup: posix.pid_t) -> posix.Errno ---
	posix_spawn_file_actions_init :: proc(fa: rawptr) -> posix.Errno ---
	posix_spawn_file_actions_destroy :: proc(fa: rawptr) -> posix.Errno ---
	posix_spawn_file_actions_adddup2 :: proc(fa: rawptr, fd, newfd: i32) -> posix.Errno ---
}

POSIX_SPAWN_SETPGROUP :: 0x02 // macOS and glibc

// More of posix_spawn (app tabs, app_tab.odin; the updater's relaunch, update.odin).
when ODIN_OS == .Darwin {
	foreign import applib "system:System"
	@(default_calling_convention = "c")
	foreign applib {
		posix_spawn_file_actions_addchdir_np :: proc(fa: rawptr, path: cstring) -> posix.Errno ---
		posix_spawn_file_actions_addopen :: proc(fa: rawptr, fd: i32, path: cstring, oflag: i32, mode: u16) -> posix.Errno ---
		posix_spawn_file_actions_addinherit_np :: proc(fa: rawptr, fd: i32) -> posix.Errno --- // keeps fd under CLOEXEC_DEFAULT
	}
	POSIX_SPAWN_SETSID :: 0x0400
} else {
	foreign import applib "system:c"
	@(default_calling_convention = "c")
	foreign applib {
		posix_spawn_file_actions_addchdir_np :: proc(fa: rawptr, path: cstring) -> posix.Errno ---
		posix_spawn_file_actions_addopen :: proc(fa: rawptr, fd: i32, path: cstring, oflag: i32, mode: u16) -> posix.Errno ---
	}
	POSIX_SPAWN_SETSID :: 0x0080 // glibc
}

// macOS: the child gets only the descriptors the file actions give it (0, 1, 2)
when ODIN_OS == .Darwin {
	POSIX_SPAWN_CLOEXEC_DEFAULT :: 0x4000
} else {
	POSIX_SPAWN_CLOEXEC_DEFAULT :: 0
}

@(private = "file")
cloexec :: proc(fd: posix.FD) {if fd >= 0 do posix.fcntl(fd, .SETFD, i32(posix.FD_CLOEXEC))}

Run_Status :: enum u8 {
	Ok, // exit 0
	Failed, // another exit status (or a signal)
	Timed_Out,
	Too_Big, // output past cap
	Start_Failed,
}

// Grace between SIGTERM and SIGKILL to a timed-out group (tests shorten it).
changes_kill_grace := 2 * time.Second

// argv[0] is looked up on PATH. stderr goes to the output with
// merge_stderr, else nowhere. env_vars == nil inherits posix.environ.
run_group :: proc(argv: []string, timeout: time.Duration, input := "", cap := 64 << 20, merge_stderr := false, stop: ^bool = nil, env_vars: []string = nil, loc := #caller_location) -> (out: string, status: Run_Status) {
	if len(argv) == 0 do return "", .Start_Failed
	when ODIN_TEST do test_guard_argv("run_group", argv, loc, allow_tools = true)
	// everything the child needs, before it starts
	cargv := make([]cstring, len(argv) + 1, context.temp_allocator)
	for a, i in argv do cargv[i] = strings.clone_to_cstring(a, context.temp_allocator)
	envp := posix.environ
	if env_vars != nil {
		cenv := make([]cstring, len(env_vars) + 1, context.temp_allocator)
		for e, i in env_vars do cenv[i] = strings.clone_to_cstring(e, context.temp_allocator)
		envp = raw_data(cenv)
	}
	null_fd := posix.open(fio_c("/dev/null"), {.RDWR, .CLOEXEC})
	if null_fd < 0 do return "", .Start_Failed
	defer posix.close(null_fd)
	// Open pipes + set FD_CLOEXEC under exclusive fork_lock so no concurrent spawn can inherit pipe ends.
	pipe_out: [2]posix.FD = {-1, -1}
	pipe_in: [2]posix.FD = {-1, -1}
	pipes_ok := false
	sync.rw_mutex_lock(&fork_lock)
	if posix.pipe(&pipe_out) == .OK {
		pipes_ok = posix.fcntl(pipe_out[0], .SETFD, i32(posix.FD_CLOEXEC)) >= 0 &&
		           posix.fcntl(pipe_out[1], .SETFD, i32(posix.FD_CLOEXEC)) >= 0
		if pipes_ok && input != "" {
			if posix.pipe(&pipe_in) == .OK {
				pipes_ok = posix.fcntl(pipe_in[0], .SETFD, i32(posix.FD_CLOEXEC)) >= 0 &&
				           posix.fcntl(pipe_in[1], .SETFD, i32(posix.FD_CLOEXEC)) >= 0
			} else {
				pipes_ok = false
			}
		}
		if !pipes_ok {
			for fd in ([4]posix.FD{pipe_out[0], pipe_out[1], pipe_in[0], pipe_in[1]}) {
				if fd >= 0 do posix.close(fd)
			}
		}
	}
	sync.rw_mutex_unlock(&fork_lock)
	if !pipes_ok do return "", .Start_Failed
	defer posix.close(pipe_out[0])
	attr, fa: [512]u8 // opaque (a pointer on macOS, a struct elsewhere)
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawnattr_setpgroup(&attr, 0) // its own group, led by itself
	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(input != "" ? pipe_in[0] : null_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(pipe_out[1]), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(merge_stderr ? pipe_out[1] : null_fd), 2)
	pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock) // fork_lock, pty.odin
	err := posix.posix_spawnp(&pid, fio_c(cargv[0]), &fa, &attr, raw_data(cargv), envp)
	sync.rw_mutex_shared_unlock(&fork_lock)
	posix.close(pipe_out[1])
	if input != "" do posix.close(pipe_in[0])
	if err != .NONE {
		if input != "" do posix.close(pipe_in[1])
		return "", .Start_Failed
	}
	if input != "" {
		// a commit message: far below a pipe's buffer
		_ = posix.write(pipe_in[1], raw_data(input), uint(len(input)))
		posix.close(pipe_in[1])
	}
	b := strings.builder_make(context.temp_allocator)
	deadline := time.tick_now()._nsec + i64(timeout)
	buf: [16 << 10]u8
	open := true
	read_err := false
	exited := false
	status = .Ok
	for {
		if open {
			pfd := [1]posix.pollfd{{fd = pipe_out[0], events = {.IN}}}
			if posix.poll(&pfd[0], 1, 50) > 0 {
				n := posix.read(pipe_out[0], &buf[0], len(buf))
				if n == 0 {
					open = false
				} else if n < 0 {
					eno := posix.errno()
					if eno != .EINTR && eno != .EAGAIN {
						read_err = true
						open = false
					}
				} else {
					room := cap - strings.builder_len(b)
					strings.write_bytes(&b, buf[:min(int(n), max(room, 0))])
					if int(n) > room {
						status = .Too_Big
						break
					}
				}
			}
		} else {
			time.sleep(20 * time.Millisecond)
		}
		if !exited {
			si: posix.siginfo_t
			wr := posix.waitid(.P_PID, posix.id_t(pid), &si, {.EXITED, .NOHANG, .NOWAIT})
			if wr == 0 && si.si_pid == pid do exited = true
		}
		if exited && !open do break
		if (stop != nil && sync.atomic_load(stop)) || time.tick_now()._nsec > deadline {
			status = .Timed_Out
			break
		}
	}
	wstatus: i32
	if status == .Too_Big || status == .Timed_Out {
		// the group: git and whatever it started; pid stays unreaped until after SIGKILL so PGID cannot be reused.
		posix.killpg(pid, .SIGTERM)
		grace_end := time.tick_now()._nsec + i64(changes_kill_grace)
		for !exited && time.tick_now()._nsec < grace_end {
			si: posix.siginfo_t
			wr := posix.waitid(.P_PID, posix.id_t(pid), &si, {.EXITED, .NOHANG, .NOWAIT})
			if wr == 0 && si.si_pid == pid do exited = true
			else do time.sleep(20 * time.Millisecond)
		}
		posix.killpg(pid, .SIGKILL) // the rest of the group (hooks that ignore TERM)
		for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
		return strings.to_string(b), status
	}
	for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
	if read_err || !(posix.WIFEXITED(wstatus) && posix.WEXITSTATUS(wstatus) == 0) do status = .Failed
	return strings.to_string(b), status
}

// git with Deckhand's read flags (GIT_FLAGS: no hooks, no fsmonitor, no
// optional locks) in dir, through run_group.
git_group :: proc(dir: string, timeout: time.Duration, cap: int, args: ..string) -> (out: string, status: Run_Status) {
	cmd := make([dynamic]string, context.temp_allocator)
	flags := GIT_FLAGS
	append(&cmd, ..flags[:])
	append(&cmd, "-C", dir)
	append(&cmd, ..args)
	return run_group(cmd[:], timeout, cap = cap)
}

GIT_TIMEOUT :: 5 * time.Second

// Every git run: no optional locks, no fsmonitor program, no hooks (a
// repository's hooks are programs we would otherwise start, e.g.
// reference-transaction on git branch -d).
GIT_FLAGS :: [?]string{"git", "--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"}

// Runs git in dir (bounded; see the top); stdout on success (temp allocator).
git_run :: proc(dir: string, args: ..string) -> (out: string, ok: bool) {
	cmd := make([dynamic]string, context.temp_allocator)
	flags := GIT_FLAGS
	append(&cmd, ..flags[:])
	append(&cmd, "-C", dir)
	append(&cmd, ..args)
	return run_bounded("", cmd[:], GIT_TIMEOUT)
}

@(private = "file")
run_seq: int // unique output file names (atomic)

// Git with input on stdin (git_run otherwise).
git_run_input :: proc(dir, input: string, args: ..string) -> (out: string, ok: bool) {
	cmd := make([dynamic]string, context.temp_allocator)
	flags := GIT_FLAGS
	append(&cmd, ..flags[:])
	append(&cmd, "-C", dir)
	append(&cmd, ..args)
	return run_bounded("", cmd[:], GIT_TIMEOUT, input)
}

// Runs cmd in dir (""= ours); stdout on exit 0 (temp allocator). Killed at
// the timeout (then not ok). Output (and input, if any) goes through
// temporary files, so a large one never blocks the child on a full pipe.
run_bounded :: proc(dir: string, cmd: []string, timeout: time.Duration, input := "", loc := #caller_location) -> (out: string, ok: bool) {
	o, code, ran := run_bounded_exit(dir, cmd, timeout, input, loc = loc)
	if !ran || code != 0 do return "", false
	return o, true
}

// run_bounded with the exit code: ran = it started, ended within timeout and its output was read
// (code: its exit status, or 128 + the signal that ended it, as a shell reports it); out is read
// whatever the code.
// posix_spawn, never a plain fork: a fork child runs the atfork handlers (CEF's, in the window)
// and one that hangs there keeps our flocks (core.lock, instance.lock) after we quit (#78).
run_bounded_exit :: proc(dir: string, cmd: []string, timeout: time.Duration, input := "", env_vars: []string = nil, pgroup := false, stop: ^bool = nil, merge_stderr := false, loc := #caller_location) -> (out: string, code: int, ran: bool) {
	if len(cmd) == 0 do return "", 0, false
	when ODIN_TEST do test_guard_argv("run_bounded_exit", cmd, loc, allow_tools = true)
	tmpdir := os.get_env("TMPDIR", context.temp_allocator)
	if tmpdir == "" do tmpdir = "/tmp"
	path := fmt.tprintf("%s/deckhand-run-%d-%d.out", strings.trim_right(tmpdir, "/"), os.get_pid(), sync.atomic_add(&run_seq, 1))
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	out_fd := posix.open(fio_c(cpath), {.RDWR, .CREAT, .EXCL, .CLOEXEC}, {.IRUSR, .IWUSR})
	if out_fd < 0 do return "", 0, false
	defer {
		posix.close(out_fd)
		posix.unlink(fio_c(cpath))
	}
	// stdin: the input from a file (unlinked at once; the open fd keeps it), else /dev/null
	in_fd: posix.FD
	if input != "" {
		ipath := strings.clone_to_cstring(fmt.tprintf("%s.in", path), context.temp_allocator)
		in_fd = posix.open(fio_c(ipath), {.RDWR, .CREAT, .EXCL, .CLOEXEC}, {.IRUSR, .IWUSR})
		if in_fd < 0 do return "", 0, false
		posix.unlink(fio_c(ipath))
		if posix.write(in_fd, raw_data(input), uint(len(input))) != len(input) || posix.lseek(in_fd, 0, .SET) != 0 {
			posix.close(in_fd)
			return "", 0, false
		}
	} else {
		in_fd = posix.open(fio_c("/dev/null"), {.RDWR, .CLOEXEC})
		if in_fd < 0 do return "", 0, false
	}
	defer posix.close(in_fd)
	cargv := make([]cstring, len(cmd) + 1, context.temp_allocator)
	for a, i in cmd do cargv[i] = strings.clone_to_cstring(a, context.temp_allocator)
	envp := posix.environ
	if env_vars != nil {
		cenv := make([]cstring, len(env_vars) + 1, context.temp_allocator)
		for e, i in env_vars do cenv[i] = strings.clone_to_cstring(e, context.temp_allocator)
		envp = raw_data(cenv)
	}
	attr, fa: [512]u8 // opaque (a pointer on macOS, a struct elsewhere)
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(pgroup ? (POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT) : POSIX_SPAWN_CLOEXEC_DEFAULT))
	if pgroup do posix_spawnattr_setpgroup(&attr, 0)
	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(in_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(out_fd), 1)
	if merge_stderr do posix_spawn_file_actions_adddup2(&fa, i32(out_fd), 2)
	else do posix_spawn_file_actions_addopen(&fa, 2, "/dev/null", i32(posix.O_WRONLY), 0)
	if dir != "" do posix_spawn_file_actions_addchdir_np(&fa, strings.clone_to_cstring(dir, context.temp_allocator))
	pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock) // fork_lock, pty.odin
	err := posix.posix_spawnp(&pid, fio_c(cargv[0]), &fa, &attr, raw_data(cargv), envp)
	sync.rw_mutex_shared_unlock(&fork_lock)
	if err != .NONE do return "", 0, false
	deadline := time.tick_add(time.tick_now(), timeout)
	wstatus: i32
	for {
		if pgroup {
			si: posix.siginfo_t
			wr := posix.waitid(.P_PID, posix.id_t(pid), &si, {.EXITED, .NOHANG, .NOWAIT})
			if wr == 0 && si.si_pid == pid {
				// Kill surviving children before reaping the leader so its PID/PGID cannot be reused.
				posix.kill(-pid, .SIGKILL)
				for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
				break
			}
			if wr < 0 && posix.errno() != .EINTR do return "", 0, false
		} else {
			r := posix.waitpid(pid, &wstatus, {.NOHANG})
			if r == pid do break
			if r < 0 && posix.errno() != .EINTR do return "", 0, false
		}
		if (stop != nil && sync.atomic_load(stop)) || time.tick_diff(time.tick_now(), deadline) <= 0 {
			if pgroup do review_kill_tree(pid, .SIGKILL)
			else do posix.kill(pid, .SIGKILL) // ours and unreaped: never a reused pid
			for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
			return "", 0, false
		}
		time.sleep(5 * time.Millisecond)
	}
	data, rerr := fsio_read_bytes(path, {max_bytes = 32 << 20, use_fsnap = false})
	if rerr != .None do return "", 0, false
	switch {
	case posix.WIFEXITED(wstatus): code = int(posix.WEXITSTATUS(wstatus))
	case posix.WIFSIGNALED(wstatus): code = 128 + int(posix.WTERMSIG(wstatus)) // as a shell says it: never mistaken for an exit code (SIGHUP is 1)
	}
	return string(data), code, true
}

// The repository root holding path ("" = not in a repository).
git_toplevel :: proc(path: string) -> string {
	out, ok := git_run(filepath.dir(path), "rev-parse", "--show-toplevel")
	if !ok do return ""
	return strings.trim_space(out)
}

@(private = "package")
review_kill_tree :: proc(pid: posix.pid_t, sig: posix.Signal) {
	if pid <= 0 do return
	tree := make([dynamic]posix.pid_t, 0, 16, context.temp_allocator)
	proc_tree(pid, &tree)
	posix.kill(-pid, sig)
	for k in tree {
		posix.kill(k, sig)
		posix.kill(-k, sig)
	}
}
