package syntax

// A borrowed UTF-8 snapshot. The native editor supplies a segmented reader to
// avoid flattening its piece table on every keystroke. No call retains it.
import "core:strings"

Source :: struct {
	text:       string,
	length:     int,
	buffer:     rawptr,
	chunk:      proc(rawptr, int) -> []u8,
	slice:      proc(rawptr, int, int, ^[dynamic]u8) -> string,
	lines:      int,
	line_start: proc(rawptr, int) -> int,
}

snapshot :: proc(text: string) -> Source {
	return {text = text, length = len(text)}
}

source_chunk :: proc(b: ^Source, off: int) -> []u8 {
	if off >= b.length do return nil
	if b.buffer != nil do return b.chunk(b.buffer, off)
	return transmute([]u8)b.text[off:]
}

source_slice :: proc(b: ^Source, off, n: int, scratch: ^[dynamic]u8) -> string {
	if b.buffer != nil do return b.slice(b.buffer, off, n, scratch)
	return b.text[off:off+n]
}

source_line_count :: proc(b: ^Source) -> int {
	if b.buffer != nil do return b.lines
	return 1 + strings.count(b.text, "\n")
}

// Only used for the first MD_FRONTMATTER_MAX_LINES of a Markdown snapshot.
source_line_start :: proc(b: ^Source, line: int) -> int {
	if b.buffer != nil do return b.line_start(b.buffer, line)
	at := 0
	for _ in 0 ..< line {
		nl := strings.index_byte(b.text[at:], '\n')
		if nl < 0 do return b.length
		at += nl + 1
	}
	return at
}

source_line :: proc(b: ^Source, line: int, scratch: ^[dynamic]u8) -> string {
	start := source_line_start(b, line)
	end := source_line_start(b, line + 1)
	// Match tb_line_end: a lone trailing CR is part of the final line.
	text := source_slice(b, start, end-start, scratch)
	if strings.has_suffix(text, "\n") do return strings.trim_suffix(text[:len(text)-1], "\r")
	return text
}
