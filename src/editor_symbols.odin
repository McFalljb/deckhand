package main

// Document symbols (⌘P `@` prefix and ⇧⌘O "Go to symbol…"): extracts functions,
// methods, types, structs, classes, interfaces, enums, constants, modules,
// headings, and top-level config keys from the active editor's Tree-sitter
// syntax tree (reusing e.sx.tree when current, or parsing on demand if stale
// or deferred), plus Markdown headings (#..######).
//
// Results are cached per-editor on `Editor.sym_cache` (keyed by buf gen, syntax
// gen, and path) so split panes never thrash or free each other's symbol strings,
// and typing after `@` in ⌘P fuzzy-filters instantaneously without re-walking the AST.

import "base:runtime"
import "core:slice"
import "core:strings"
import "syntax"

Symbol_Kind :: syntax.Symbol_Kind
Document_Symbol :: syntax.Document_Symbol
SYMBOL_KIND_LABELS := syntax.SYMBOL_KIND_LABELS

Symbol_Cache :: struct {
	valid:     bool,
	buf_gen:   u64,
	sx_gen:    u64,
	extracts:  u64, // incremented whenever symbols are re-extracted
	path:      string, // owned
	items:     [dynamic]Document_Symbol, // name & detail owned
	allocator: runtime.Allocator,
}

// Frees all heap memory held by a per-editor symbol cache.
editor_symbols_free :: proc(c: ^Symbol_Cache) {
	if c == nil do return
	a := c.allocator.procedure != nil ? c.allocator : context.allocator
	for it in c.items {
		delete(it.name, a)
		delete(it.detail, a)
	}
	delete(c.items)
	delete(c.path, a)
	c^ = {}
}

// Symbols of editor e, cached per-editor across frames while e's text and tree do not change.
editor_symbols :: proc(e: ^Editor) -> []Document_Symbol {
	if e == nil || e.refused != "" || e.image_tab || e.sx.timed_out do return nil
	lang := e.sx.lang != nil ? e.sx.lang : language_for_path(e.path)
	// Respect slow-reparse deferral while typing: return the editor's last cached
	// symbols without forcing a synchronous reparse until the deferral pause ends.
	if e.sx.parser != nil && e.sx.stale {
		if syntax_deferring(&e.sx) do return e.sym_cache.items[:]
		syntax_reparse(&e.sx, &e.buf)
		if e.sx.timed_out do return nil
	}
	c := &e.sym_cache
	if c.valid && c.buf_gen == e.gen && c.sx_gen == e.sx.gen && c.path == e.path {
		return c.items[:]
	}
	a := c.allocator.procedure != nil ? c.allocator : context.allocator
	c.allocator = a
	for it in c.items {
		delete(it.name, a)
		delete(it.detail, a)
	}
	clear(&c.items)
	delete(c.path, a)
	c.valid = true
	c.buf_gen = e.gen
	c.sx_gen = e.sx.gen
	c.extracts += 1
	c.path = strings.clone(e.path, a)
	if c.items.allocator.procedure == nil do c.items.allocator = a

	extracted := editor_symbols_extract(lang, &e.sx, &e.buf, a)
	defer delete(extracted, a)
	for it in extracted do append(&c.items, it)
	return c.items[:]
}

editor_symbols_extract :: proc(lang: ^Language, sx: ^Syntax, b: ^Text_Buffer, allocator := context.temp_allocator) -> []Document_Symbol {
	if b == nil do return nil
	source := syntax_source(b)
	return syntax.editor_symbols_extract(lang, sx, &source, allocator)
}

// ---- document breadcrumbs (O(N) over cached symbols; zero extra Tree-sitter parses) ----

BREADCRUMBS_MAX :: 16

// Computes the outermost-to-innermost enclosing symbol chain for 1-based `line` into `buf` (zero allocations).
symbols_breadcrumbs_into :: proc(syms: []Document_Symbol, line: int, buf: []Document_Symbol) -> []Document_Symbol {
	if len(syms) == 0 || line < 1 || len(buf) == 0 do return nil
	n := 0
	for s in syms {
		if s.line > line do continue
		end_l := max(s.end_line, s.line)
		if line > end_l do continue
		// Pop any previous entries that do not enclose `s` (e.g. a sibling at the same depth).
		for n > 0 {
			top := buf[n - 1]
			top_end := max(top.end_line, top.line)
			encloses := top.line <= s.line && end_l <= top_end && (s.depth > top.depth || s.line > top.line || end_l < top_end)
			if encloses do break
			n -= 1
		}
		if n < len(buf) {
			buf[n] = s
			n += 1
		}
	}
	return buf[:n]
}

// Enclosing symbol chain for 1-based `line` from pre-extracted `syms`.
symbols_breadcrumbs :: proc(syms: []Document_Symbol, line: int, allocator := context.temp_allocator) -> []Document_Symbol {
	tmp: [BREADCRUMBS_MAX]Document_Symbol
	got := symbols_breadcrumbs_into(syms, line, tmp[:])
	if len(got) == 0 do return nil
	return slice.clone(got, allocator)
}

// Enclosing symbol chain for 1-based `line` in editor `e`, reusing cached `editor_symbols(e)`
// (O(N) over cached symbols, zero extra Tree-sitter parses on cursor movement).
editor_breadcrumbs_into :: proc(e: ^Editor, line: int, buf: []Document_Symbol) -> []Document_Symbol {
	syms := editor_symbols(e)
	return symbols_breadcrumbs_into(syms, line, buf)
}

editor_breadcrumbs :: proc(e: ^Editor, line: int, allocator := context.temp_allocator) -> []Document_Symbol {
	syms := editor_symbols(e)
	return symbols_breadcrumbs(syms, line, allocator)
}

// Index of the innermost enclosing symbol in `syms` for 1-based `line`, or -1 if none.
symbols_enclosing_index :: proc(syms: []Document_Symbol, line: int) -> int {
	if len(syms) == 0 || line < 1 do return -1
	best := -1
	for s, i in syms {
		if s.line <= line && line <= max(s.end_line, s.line) do best = i
	}
	return best
}

// ---- ⌘P `@` symbol results ----

@(private = "file")
Sym_Ranked :: struct {
	index:   int,
	score:   int,
	matched: u64,
}

