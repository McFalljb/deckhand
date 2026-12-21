package main

// What the window's tests need of the tidy project list; its own tests are the core's
// (src/core/project_tidy_test.odin).

import "core"

// Test fixtures live in $TMPDIR, which rule 1 would hide: tests use a temp
// folder of their own (the tidy tests set theirs). Only under `odin test`:
// the app build compiles this file too.
@(init)
tidy_tests_init :: proc "contextless" () {
	when ODIN_TEST {
		core.temp_roots_override = NO_TEMP_ROOTS[:]
		core.nesting_off_for_tests = true
	}
}

NO_TEMP_ROOTS := [1]string{"/pd-tests-no-temp-root"}
