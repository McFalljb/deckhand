package main

import "core:sys/posix"
import "core:testing"
import "../core"

// serve_loop must include the ui-host fds in its poll set before any machine fds.
@(test)
serve_poll_includes_ui_host_fds :: proc(t: ^testing.T) {
	saved_sup := core.ui_sup
	defer core.ui_sup = saved_sup
	core.ui_sup = {pid = 1234, stdout_fd = 31, stdin_fd = 32, keepalive_fd = -1}
	pfd: [4 + 32]posix.pollfd
	n := serve_poll_build(pfd[:], 9)
	found_stdout := false
	for i in 0 ..< n {
		if pfd[i].fd == 31 && .IN in pfd[i].events {
			found_stdout = true
			break
		}
	}
	testing.expect(t, found_stdout, "serve_poll_build includes ui-host stdout fd")
}
