package core

import "core:c"
import "core:sys/posix"

// Odin's test runner (core:testing) waits for its test thread by calling time.sleep(1 µs) in a
// loop on the main thread: on macOS that is a nanosleep syscall every few microseconds, about a
// core of system time for every test process, the whole time it runs (half the CPU of a unit run).
// In test binaries only, this nanosleep stands in for libc's and makes the main thread's
// sub-millisecond sleeps 1 ms; every other call goes to libc's unchanged. The tests run on the
// pool's thread, not the main one, so only the runner's poll changes: each test may end up to
// 1 ms later. The app build compiles this file too (ODIN_TEST is false there).
when ODIN_TEST && ODIN_OS == .Darwin {
	foreign import test_runner_libsystem "system:System"
	foreign test_runner_libsystem {
		pthread_main_np :: proc "c" () -> c.int ---
	}

	@(private = "file")
	libc_nanosleep: proc "c" (req, rem: ^posix.timespec) -> c.int

	@(export, link_name = "nanosleep")
	test_runner_nanosleep :: proc "c" (req, rem: ^posix.timespec) -> c.int {
		if libc_nanosleep == nil {
			RTLD_NEXT :: posix.Symbol_Table(~uintptr(0))
			libc_nanosleep = auto_cast posix.dlsym(RTLD_NEXT, "nanosleep")
		}
		if req != nil && req.tv_sec == 0 && req.tv_nsec < 1_000_000 && pthread_main_np() != 0 {
			poll := posix.timespec{tv_nsec = 1_000_000}
			return libc_nanosleep(&poll, nil)
		}
		return libc_nanosleep(req, rem)
	}
}
