package main

// Keep Tree-sitter's zero-copy piece-table reads and incremental edit path.
// The core uses the same parser on immutable UTF-8 snapshots (src/syntax).
import "syntax"

Syntax :: syntax.Syntax
Syntax_Token :: syntax.Syntax_Token
Language :: syntax.Language
SYNTAX_MAX_BYTES :: syntax.SYNTAX_MAX_BYTES
SYNTAX_SLOW :: syntax.SYNTAX_SLOW
SYNTAX_IDLE :: syntax.SYNTAX_IDLE
language_by_name :: syntax.language_by_name
language_for_path :: syntax.language_for_path
language_load :: syntax.language_load
md_code_language :: syntax.md_code_language
syntax_close :: syntax.syntax_close
syntax_edit :: syntax.syntax_edit
syntax_reset :: syntax.syntax_reset
syntax_deferring :: syntax.syntax_deferring
syntax_highlight_string :: syntax.syntax_highlight_string

syntax_source :: proc(b: ^Text_Buffer) -> syntax.Source {
	return {
		buffer = b, length = tb_len(b), lines = tb_line_count(b),
		chunk = proc(p: rawptr, off: int) -> []u8 {return tb_chunk((^Text_Buffer)(p), off)},
		slice = proc(p: rawptr, off, n: int, scratch: ^[dynamic]u8) -> string {
			return tb_slice((^Text_Buffer)(p), off, n, scratch)
		},
		line_start = proc(p: rawptr, line: int) -> int {return tb_line_start((^Text_Buffer)(p), line)},
	}
}

syntax_open :: proc(sx: ^Syntax, lang: ^Language, b: ^Text_Buffer) {
	source := syntax_source(b)
	syntax.syntax_open(sx, lang, &source)
}

syntax_reparse :: proc(sx: ^Syntax, b: ^Text_Buffer) {
	source := syntax_source(b)
	syntax.syntax_reparse(sx, &source)
}

syntax_tokens :: proc(sx: ^Syntax, b: ^Text_Buffer, lo, hi: int, scratch: ^[dynamic]u8) -> []Syntax_Token {
	source := syntax_source(b)
	return syntax.syntax_tokens(sx, &source, lo, hi, scratch)
}
