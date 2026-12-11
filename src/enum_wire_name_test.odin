package main

import "core:strings"
import "core:testing"
import "core"

// The wire names of the enums whose names tables core.enum_wire_name replaced, as those tables
// spelled them: renaming a member changes the wire, persisted settings and the released schema.
@(test)
enum_wire_names_pinned :: proc(t: ^testing.T) {
	enum_wire_pin(t, [Download_State]string, "going done cancelled failed") // DOWNLOAD_STATE_NAMES
	enum_wire_pin(t, [Annot_Where]string, "on above below left right not_found other_page") // ANNOT_WHERE_NAMES
	enum_wire_pin(t, [Act_Kind]string, "click type press scroll select hover upload") // ACT_KIND_NAMES
}

// want: E's names in member order, one space between.
enum_wire_pin :: proc(t: ^testing.T, $T: typeid/[$E]string, want: string, loc := #caller_location) {
	got := strings.builder_make(context.temp_allocator)
	for name, e in core.enum_wire_name(T)^ {
		if e != min(E) do strings.write_byte(&got, ' ')
		strings.write_string(&got, name)
		testing.expectf(t, core.enum_wire_name(e) == name, "%v: %q, want %q", e, core.enum_wire_name(e), name, loc = loc)
	}
	testing.expectf(t, strings.to_string(got) == want, "%v: %q, want %q", typeid_of(E), strings.to_string(got), want, loc = loc)
}
