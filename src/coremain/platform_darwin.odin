#+build darwin
package main

// deckhand-core-serve's macOS calls: the Obj-C shim (core_macos.m: App Nap, the Trash, Deckhand
// Core's own banners) and the launchd launcher's ready handshake (src/holder detach.odin).
// platform_linux.odin is the Linux side.

import "core:c"

import "../core"
import "../holder"

foreign import shim {
	"../../build/dh_coremain.a",
	"system:UserNotifications.framework",
}
foreign import foundation "system:Foundation.framework"
@(default_calling_convention = "c")
foreign shim {
	dh_core_activity :: proc(on: c.int) ---
	dh_core_trash :: proc(path: cstring, where_: [^]u8, where_len: c.int) -> c.int ---
	dh_core_notify :: proc(title, body: cstring) -> c.int ---
	dh_core_notify_init :: proc() ---
	dh_core_notify_rich :: proc(title, body: cstring, session_id, tab_id: u64, kind, job_id: cstring) -> c.int ---
}
_ :: foundation

// launched through launchd: the launcher's environment (it carries the window's settings), and a
// handover's successor secret (core.successor_given)
serve_ready_handshake :: proc(ready: string) -> bool {
	_, ok := holder.ready_handshake(ready, &core.successor_given)
	return ok
}

// Linux makes its run dir and reads linger here (platform_linux.odin); launchd's launcher made it.
serve_platform_prepare :: proc(run: string) -> bool {return true}
