package fsio

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

when ODIN_TEST {
	@(private = "package")
	test_real :: proc(path: string, allocator := context.temp_allocator) -> string {
		if path == "" do return ""
		buf: [posix.PATH_MAX]u8
		if r := posix.realpath(strings.clone_to_cstring(path, context.temp_allocator), raw_data(buf[:])); r != nil {
			return strings.clone(string(r), allocator)
		}
		return strings.clone(path, allocator)
	}

	@(private = "package")
	test_dir :: proc(t: ^testing.T, tag := "fsio") -> string {
		heap := runtime.heap_allocator()
		base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
		if base == "" do base = "/tmp"
		tmpl := fmt.ctprintf("%s/%s-XXXXXX", base, tag)
		made := posix.mkdtemp(([^]u8)(tmpl))
		if made == nil do testing.fail_now(t, fmt.tprintf("mkdtemp %s: %v", tmpl, posix.errno()))
		real := test_real(string(made))
		dir := strings.clone(real != "" ? real : string(made), heap)
		testing.cleanup(t, proc(p: rawptr) {
			dir := (^string)(p)
			os.remove_all(dir^)
			heap := runtime.heap_allocator()
			delete(dir^, heap)
			free(dir, heap)
		}, new_clone(dir, heap))
		return dir
	}

	@(private = "package")
	test_write :: proc(path, data: string) -> bool {
		if parent := filepath.dir(path); parent != "" && parent != "." {
			_ = os.make_directory_all(parent)
		}
		return os.write_entire_file(path, transmute([]u8)data) == nil
	}
}
