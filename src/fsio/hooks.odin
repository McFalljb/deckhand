package fsio

// Minimal observation seam so callers (e.g. src/core's frame_io) can account for
// every filesystem syscall performed inside package fsio without fsio importing core.
// Default observer is nil (no-op).

import "core:sync"

Io_Observer :: #type proc(path: string)

@(private = "file")
io_observer_ptr: rawptr

// Installs a process-wide filesystem I/O observer (nil disables) and returns the previous one.
set_io_observer :: proc "contextless" (fn: Io_Observer) -> (prev: Io_Observer) {
	old := sync.atomic_exchange(&io_observer_ptr, rawptr(fn))
	return Io_Observer(old)
}

note_io :: #force_inline proc(path: string) -> string {
	if p := sync.atomic_load(&io_observer_ptr); p != nil {
		(Io_Observer(p))(path)
	}
	return path
}

note_io_c :: #force_inline proc(path: cstring) -> cstring {
	if p := sync.atomic_load(&io_observer_ptr); p != nil {
		(Io_Observer(p))(string(path))
	}
	return path
}
