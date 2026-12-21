package main

// Jobs, review round 1 (`./build.sh test`): the prompt never read as a flag
// or a file; Recent runs writes keep the user's edits; Run now's caller
// rules; no approvals (an agent's job note runs on its schedule, old
// approval records are ignored, no Keychain code); read jobs get pi's tool
// allowlist; stops and quit kill the whole process
// tree; sessions pruned, events.jsonl capped, CRLF notes, pi only from
// absolute PATH entries. A fake HOME, notes and data folder in TMPDIR; fake
// `pi` scripts (/bin/sh).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
Fx :: struct {
	dir, notes, data, home: string,
	old_root, old_home:     string,
	saved:                  core.Settings,
}

@(private = "file")
fx_setup :: proc() -> (fx: Fx) {
	fx.dir = fmt.aprintf("%s/pd-jobsr-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	fx.notes = fmt.aprintf("%s/notes", fx.dir)
	fx.data = fmt.aprintf("%s/data", fx.dir)
	fx.home = fmt.aprintf("%s/home", fx.dir)
	for d in ([]string{fmt.tprintf("%s/jobs", fx.notes), fx.data, fx.home}) do os.make_directory_all(d)
	fx.old_root = core.home_root
	fx.old_home = os.get_env("HOME", context.allocator)
	os.set_env("HOME", fx.home)
	core.home_root = fx.data
	core.jobs_reset()
	fx.saved = state.settings
	state.settings.home_dir = fx.notes
	state.settings.jobs_paused = false
	state.settings.job_limits = {}
	state.settings.pi_path = ""
	state.settings.jobs_path = "/usr/bin:/bin"
	return
}

@(private = "file")
fx_done :: proc(fx: Fx) {
	core.jobs_shutdown()
	for _ in 0 ..< 200 {
		core.inbox_drain()
		if !core.jobs_any_running() do break
		time.sleep(20 * time.Millisecond)
	}
	core.jobs_reset()
	core.jobs_rows_free_all()
	state.settings = fx.saved
	core.home_root = fx.old_root
	os.set_env("HOME", fx.old_home)
	os.remove_all(fx.dir)
}

// No approval key: startup makes none and removes the old file (test mode
// and non-macOS kept it there); no Keychain code is left in Deckhand (the
// browser's mock keychain switch, cef_macos.m, is Chromium's and unrelated).
@(test)
jobs_no_approval_key :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup()
	defer fx_done(fx)
	kp := fmt.tprintf("%s/jobs/approval.key", fx.data)
	core.jobs_startup()
	testing.expect(t, !os.exists(kp), "no key made at startup")
	os.make_directory_all(fmt.tprintf("%s/jobs", fx.data))
	_ = os.write_entire_file(kp, transmute([]u8)string("00"))
	core.jobs_startup()
	testing.expect(t, !os.exists(kp), "an old key file is removed")
	sources := [?]struct {
		name, text: string,
	}{
		{"native/platform_macos.m", #load("native/platform_macos.m", string)},
		{"platform_darwin.odin", #load("platform_darwin.odin", string)},
		{"platform_other.odin", #load("platform_other.odin", string)},
		{"jobs.odin", #load("core/jobs.odin", string)},
		{"jobs_note.odin", #load("core/jobs_note.odin", string)},
	}
	for src in sources {
		for bad in ([]string{"SecItem", "kSecClass", "Security.framework", "Security/Security.h", "keychain_key", "crypto/hmac", "job_mac", "job_verified"}) {
			testing.expectf(t, !strings.contains(src.text, bad), "%s still has %q", src.name, bad)
		}
	}
}
