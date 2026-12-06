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
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:time"
import "core"

Symbol_Kind :: enum u8 {
	Fn,
	Method,
	Struct,
	Type,
	Class,
	Interface,
	Enum,
	Const,
	Module,
	Heading,
	Key,
}

SYMBOL_KIND_LABELS := [Symbol_Kind]string {
	.Fn        = "fn",
	.Method    = "method",
	.Struct    = "struct",
	.Type      = "type",
	.Class     = "class",
	.Interface = "iface",
	.Enum      = "enum",
	.Const     = "const",
	.Module    = "mod",
	.Heading   = "heading",
	.Key       = "key",
}

Document_Symbol :: struct {
	name:     string, // symbol name
	kind:     Symbol_Kind,
	line:     int, // 1-based start line number
	end_line: int, // 1-based inclusive end line number
	depth:    int, // nesting depth (0 = top-level)
	detail:   string, // optional context (e.g. enclosing class, H1..H6)
}

@(private = "file")
SYMBOLS_MAX :: 2000
@(private = "file")
SYMBOL_WALK_MAX_DEPTH :: 32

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

// Extracts document symbols from buffer b (using sx.tree when available, or
// parsing on demand for lang within syntax_budget when sx has no tree yet).
// Returns a newly allocated slice whose name and detail strings are allocated
// with `allocator`.
editor_symbols_extract :: proc(lang: ^Language, sx: ^Syntax, b: ^Text_Buffer, allocator := context.temp_allocator) -> []Document_Symbol {
	if b == nil || tb_len(b) == 0 do return nil
	if sx != nil && sx.timed_out do return nil
	out := make([dynamic]Document_Symbol, allocator)

	// Markdown: scan ATX (#..######) and Setext headings directly, skipping fenced code blocks.
	if lang != nil && lang.name == "markdown" {
		extract_markdown_headings(b, &out, allocator)
		return out[:]
	}

	if lang == nil do return out[:]

	// Reuse existing tree if present and current; else parse on demand with a budgeted temporary parser.
	tree: TS_Tree
	temp_parser: TS_Parser
	temp_tree: TS_Tree
	defer {
		if temp_tree != nil do ts_tree_delete(temp_tree)
		if temp_parser != nil do ts_parser_delete(temp_parser)
	}

	if sx != nil && sx.parser != nil {
		if sx.stale do syntax_reparse(sx, b)
		if sx.timed_out do return out[:]
		tree = sx.tree
	}
	if tree == nil && tb_len(b) <= SYNTAX_MAX_BYTES {
		temp_parser = ts_parser_new()
		if temp_parser != nil && ts_parser_set_language(temp_parser, lang.ts()) {
			input := TS_Input{payload = b, read = sym_ts_read}
			deadline := time.tick_add(time.tick_now(), syntax_budget)
			opts := TS_Parse_Options{payload = &deadline, progress_callback = proc "c" (st: ^TS_Parse_State) -> bool {
				return time.tick_diff((^time.Tick)(st.payload)^, time.tick_now()) > 0
			}}
			temp_tree = ts_parser_parse_with_options(temp_parser, nil, input, opts)
			if temp_tree == nil {
				if sx != nil do sx.timed_out = true
				return out[:]
			}
			tree = temp_tree
		}
	}
	if tree == nil do return out[:]

	root := ts_tree_root_node(tree)
	if ts_node_is_null(root) do return out[:]

	scratch: [dynamic]u8
	defer delete(scratch)
	ctx := Sym_Walk_Ctx {
		lang      = lang.name,
		buf       = b,
		scratch   = &scratch,
		out       = &out,
		allocator = allocator,
	}
	walk_node(&ctx, root, 0, "", 0)
	return out[:]
}

@(private = "file")
sym_ts_read :: proc "c" (payload: rawptr, byte_index: u32, position: TS_Point, bytes_read: ^u32) -> [^]u8 {
	context = runtime.default_context()
	b := (^Text_Buffer)(payload)
	ch := tb_chunk(b, int(byte_index))
	bytes_read^ = u32(len(ch))
	return raw_data(ch)
}

@(private = "file")
Sym_Walk_Ctx :: struct {
	lang:      string,
	buf:       ^Text_Buffer,
	scratch:   ^[dynamic]u8,
	out:       ^[dynamic]Document_Symbol,
	allocator: runtime.Allocator,
}

@(private = "file")
node_type_str :: proc(n: TS_Node) -> string {
	if ts_node_is_null(n) do return ""
	p := ts_node_type(n)
	if p == nil do return ""
	return string(p)
}

@(private = "file")
node_field :: proc(n: TS_Node, field: string) -> TS_Node {
	return ts_node_child_by_field_name(n, raw_data(field), u32(len(field)))
}

@(private = "file")
node_text :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node) -> string {
	if ts_node_is_null(n) do return ""
	s := int(ts_node_start_byte(n))
	e := int(ts_node_end_byte(n))
	if e <= s || e > tb_len(ctx.buf) do return ""
	// Cap symbol name text so malformed/huge expressions never bloat the UI.
	nbytes := min(e - s, 160)
	raw := tb_slice(ctx.buf, s, nbytes, ctx.scratch)
	// Keep single line, trimmed.
	if nl := strings.index_any(raw, "\r\n"); nl >= 0 do raw = raw[:nl]
	return strings.trim_space(raw)
}

@(private = "file")
node_line :: proc(n: TS_Node) -> int {
	return int(ts_node_start_point(n).row) + 1
}

@(private = "file")
node_end_line :: proc(n: TS_Node) -> int {
	sp := ts_node_start_point(n)
	ep := ts_node_end_point(n)
	start_line := int(sp.row) + 1
	end_line := int(ep.row) + 1
	// If a node ends at column 0 of a later line (trailing newline), the inclusive last line is the line before.
	if ep.column == 0 && ep.row > sp.row do end_line = int(ep.row)
	return max(end_line, start_line)
}

@(private = "file")
emit_symbol :: proc(ctx: ^Sym_Walk_Ctx, name: string, kind: Symbol_Kind, n: TS_Node, sym_depth: int, detail := "") {
	if len(ctx.out^) >= SYMBOLS_MAX do return
	clean := strings.trim_space(name)
	if clean == "" do return
	line := max(node_line(n), 1)
	end_line := max(node_end_line(n), line)
	append(ctx.out, Document_Symbol{
		name     = strings.clone(clean, ctx.allocator),
		kind     = kind,
		line     = line,
		end_line = end_line,
		depth    = max(sym_depth, 0),
		detail   = detail != "" ? strings.clone(detail, ctx.allocator) : "",
	})
}

@(private = "file")
first_child_of_type :: proc(n: TS_Node, want: ..string) -> TS_Node {
	count := ts_node_named_child_count(n)
	for i in 0 ..< count {
		ch := ts_node_named_child(n, i)
		t := node_type_str(ch)
		for w in want do if t == w do return ch
	}
	return {}
}

// Unwraps C/C++/ObjC declarators (pointer_declarator, function_declarator, etc.) to the declared name.
@(private = "file")
unwrap_c_declarator :: proc(n: TS_Node, depth := 0) -> TS_Node {
	if ts_node_is_null(n) || depth > 12 do return {}
	t := node_type_str(n)
	switch t {
	case "identifier", "field_identifier", "type_identifier", "qualified_identifier", "destructor_name", "operator_name":
		return n
	}
	if d := node_field(n, "declarator"); !ts_node_is_null(d) do return unwrap_c_declarator(d, depth + 1)
	if nm := node_field(n, "name"); !ts_node_is_null(nm) do return unwrap_c_declarator(nm, depth + 1)
	return first_child_of_type(n, "identifier", "field_identifier", "type_identifier", "qualified_identifier")
}

@(private = "file")
unquote_key :: proc(s: string) -> string {
	t := strings.trim_space(s)
	if len(t) >= 2 {
		if (t[0] == '"' && t[len(t) - 1] == '"') || (t[0] == '\'' && t[len(t) - 1] == '\'') {
			return t[1:len(t) - 1]
		}
	}
	return t
}

@(private = "file")
walk_children :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, depth: int, parent: string, sym_depth: int) {
	if depth >= SYMBOL_WALK_MAX_DEPTH || len(ctx.out^) >= SYMBOLS_MAX do return
	count := ts_node_named_child_count(n)
	for i in 0 ..< count {
		if len(ctx.out^) >= SYMBOLS_MAX do break
		walk_node(ctx, ts_node_named_child(n, i), depth + 1, parent, sym_depth)
	}
}

@(private = "file")
walk_node :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, depth: int, parent: string, sym_depth: int) {
	if ts_node_is_null(n) || depth > SYMBOL_WALK_MAX_DEPTH || len(ctx.out^) >= SYMBOLS_MAX do return
	t := node_type_str(n)
	switch ctx.lang {
	case "odin":
		walk_odin(ctx, n, t, depth, parent, sym_depth)
	case "go":
		walk_go(ctx, n, t, depth, parent, sym_depth)
	case "rust":
		walk_rust(ctx, n, t, depth, parent, sym_depth)
	case "python":
		walk_python(ctx, n, t, depth, parent, sym_depth)
	case "javascript", "typescript", "tsx":
		walk_js_ts(ctx, n, t, depth, parent, sym_depth)
	case "c", "cpp", "objc":
		walk_c_family(ctx, n, t, depth, parent, sym_depth)
	case "zig":
		walk_zig(ctx, n, t, depth, parent, sym_depth)
	case "shell":
		walk_shell(ctx, n, t, depth, parent, sym_depth)
	case "lua":
		walk_lua(ctx, n, t, depth, parent, sym_depth)
	case "json":
		walk_json(ctx, n, t, depth)
	case "yaml":
		walk_yaml(ctx, n, t, depth)
	case "toml":
		walk_toml(ctx, n, t, depth)
	case "ini":
		walk_ini(ctx, n, t, depth)
	case "make":
		walk_make(ctx, n, t, depth)
	case:
		walk_generic(ctx, n, t, depth, parent, sym_depth)
	}
}

@(private = "file")
walk_odin :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "procedure_declaration", "overloaded_procedure_declaration":
		if id := first_child_of_type(n, "identifier"); !ts_node_is_null(id) {
			emit_symbol(ctx, node_text(ctx, id), .Fn, n, sym_depth, parent)
		}
		return // don't spam local nested procs unless desired; keeps outline crisp
	case "struct_declaration":
		if id := first_child_of_type(n, "identifier"); !ts_node_is_null(id) {
			emit_symbol(ctx, node_text(ctx, id), .Struct, n, sym_depth, parent)
		}
		return
	case "enum_declaration":
		if id := first_child_of_type(n, "identifier"); !ts_node_is_null(id) {
			emit_symbol(ctx, node_text(ctx, id), .Enum, n, sym_depth, parent)
		}
		return
	case "union_declaration", "bit_field_declaration", "const_type_declaration":
		if id := first_child_of_type(n, "identifier"); !ts_node_is_null(id) {
			emit_symbol(ctx, node_text(ctx, id), .Type, n, sym_depth, parent)
		}
		return
	case "const_declaration":
		if depth <= 2 {
			if id := first_child_of_type(n, "identifier"); !ts_node_is_null(id) {
				kind := Symbol_Kind.Const
				count := ts_node_named_child_count(n)
				for i in 0 ..< count {
					ct := node_type_str(ts_node_named_child(n, i))
					switch ct {
					case "procedure":           kind = .Fn
					case "struct_type":         kind = .Struct
					case "enum_type":           kind = .Enum
					case "union_type", "distinct_type", "bit_set_type", "bit_field_type": kind = .Type
					}
				}
				emit_symbol(ctx, node_text(ctx, id), kind, n, sym_depth, parent)
			}
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_go :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "function_declaration":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth)
		}
		return
	case "method_declaration":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			recv := ""
			if r := node_field(n, "receiver"); !ts_node_is_null(r) do recv = strings.clone(node_text(ctx, r), context.temp_allocator)
			emit_symbol(ctx, node_text(ctx, nm), .Method, n, sym_depth, recv)
		}
		return
	case "type_spec", "type_alias":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			kind := Symbol_Kind.Type
			if ty := node_field(n, "type"); !ts_node_is_null(ty) {
				switch node_type_str(ty) {
				case "struct_type":    kind = .Struct
				case "interface_type": kind = .Interface
				}
			}
			emit_symbol(ctx, node_text(ctx, nm), kind, n, sym_depth)
		}
		return
	case "const_spec":
		if depth <= 3 {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Const, n, sym_depth)
			}
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_rust :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "function_item", "function_signature_item":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), parent != "" ? .Method : .Fn, n, sym_depth, parent)
		}
		return
	case "struct_item":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Struct, n, sym_depth, parent)
		}
		return
	case "enum_item":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Enum, n, sym_depth, parent)
		}
		return
	case "trait_item":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, .Interface, n, sym_depth, parent)
			if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
		}
		return
	case "impl_item":
		label := ""
		if ty := node_field(n, "type"); !ts_node_is_null(ty) {
			ty_s := strings.clone(node_text(ctx, ty), context.temp_allocator)
			if tr := node_field(n, "trait"); !ts_node_is_null(tr) {
				tr_s := strings.clone(node_text(ctx, tr), context.temp_allocator)
				label = fmt.tprintf("%s for %s", tr_s, ty_s)
			} else {
				label = ty_s
			}
			emit_symbol(ctx, fmt.tprintf("impl %s", label), .Type, n, sym_depth, parent)
		}
		if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, label, sym_depth + 1)
		return
	case "type_item":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Type, n, sym_depth, parent)
		}
		return
	case "const_item", "static_item":
		if depth <= 2 {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Const, n, sym_depth, parent)
			}
		}
		return
	case "mod_item":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, .Module, n, sym_depth, parent)
			if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
		}
		return
	case "macro_definition":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth, parent)
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_python :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "class_definition":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, .Class, n, sym_depth, parent)
			if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
		}
		return
	case "function_definition":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), parent != "" ? .Method : .Fn, n, sym_depth, parent)
		}
		return
	case "type_alias_statement":
		if ch := first_child_of_type(n, "type", "identifier"); !ts_node_is_null(ch) {
			emit_symbol(ctx, node_text(ctx, ch), .Type, n, sym_depth, parent)
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_js_ts :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "function_declaration", "generator_function_declaration", "function_signature":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth, parent)
		}
		return
	case "class_declaration", "abstract_class_declaration":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, .Class, n, sym_depth, parent)
			if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
		}
		return
	case "method_definition", "method_signature", "abstract_method_signature":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Method, n, sym_depth, parent)
		}
		return
	case "interface_declaration":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Interface, n, sym_depth, parent)
		}
		return
	case "type_alias_declaration":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Type, n, sym_depth, parent)
		}
		return
	case "enum_declaration":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Enum, n, sym_depth, parent)
		}
		return
	case "internal_module", "module":
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, .Module, n, sym_depth, parent)
			if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
		}
		return
	case "variable_declarator":
		// Top-level const/let/var functions, classes, and constants (depth <= 4 covers export -> lexical_declaration -> variable_declarator).
		if depth <= 4 {
			nm := node_field(n, "name")
			val := node_field(n, "value")
			if !ts_node_is_null(nm) && node_type_str(nm) == "identifier" {
				vt := node_type_str(val)
				switch vt {
				case "arrow_function", "function_expression", "generator_function":
					emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth, parent)
				case "class":
					name := strings.clone(node_text(ctx, nm), context.temp_allocator)
					emit_symbol(ctx, name, .Class, n, sym_depth, parent)
					if body := node_field(val, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
				case:
					emit_symbol(ctx, node_text(ctx, nm), .Const, n, sym_depth, parent)
				}
			}
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_c_family :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "function_definition":
		if decl := node_field(n, "declarator"); !ts_node_is_null(decl) {
			if nm := unwrap_c_declarator(decl); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), parent != "" ? .Method : .Fn, n, sym_depth, parent)
			}
		}
		return
	case "struct_specifier":
		if body := node_field(n, "body"); !ts_node_is_null(body) {
			nm := node_field(n, "name")
			if !ts_node_is_null(nm) {
				name := strings.clone(node_text(ctx, nm), context.temp_allocator)
				emit_symbol(ctx, name, .Struct, n, sym_depth, parent)
				if ctx.lang == "cpp" do walk_children(ctx, body, depth + 1, name, sym_depth + 1)
			}
		}
		return
	case "class_specifier":
		if body := node_field(n, "body"); !ts_node_is_null(body) {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				name := strings.clone(node_text(ctx, nm), context.temp_allocator)
				emit_symbol(ctx, name, .Class, n, sym_depth, parent)
				walk_children(ctx, body, depth + 1, name, sym_depth + 1)
			}
		}
		return
	case "union_specifier":
		if body := node_field(n, "body"); !ts_node_is_null(body) {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Type, n, sym_depth, parent)
			}
		}
		return
	case "enum_specifier":
		if body := node_field(n, "body"); !ts_node_is_null(body) {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Enum, n, sym_depth, parent)
			}
		}
		return
	case "type_definition":
		if decl := node_field(n, "declarator"); !ts_node_is_null(decl) {
			if nm := unwrap_c_declarator(decl); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Type, n, sym_depth, parent)
			}
		}
		return
	case "namespace_definition":
		nm := node_field(n, "name")
		name := !ts_node_is_null(nm) ? strings.clone(node_text(ctx, nm), context.temp_allocator) : ""
		if name != "" do emit_symbol(ctx, name, .Module, n, sym_depth, parent)
		if body := node_field(n, "body"); !ts_node_is_null(body) do walk_children(ctx, body, depth + 1, name != "" ? name : parent, name != "" ? sym_depth + 1 : sym_depth)
		return
	case "preproc_def":
		if depth <= 2 {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Const, n, sym_depth, parent)
			}
		}
		return
	case "preproc_function_def":
		if depth <= 2 {
			if nm := node_field(n, "name"); !ts_node_is_null(nm) {
				emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth, parent)
			}
		}
		return
	case "class_interface", "class_implementation", "protocol_declaration":
		if nm := first_child_of_type(n, "identifier"); !ts_node_is_null(nm) {
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, t == "protocol_declaration" ? .Interface : .Class, n, sym_depth, parent)
			walk_children(ctx, n, depth + 1, name, sym_depth + 1)
		}
		return
	case "method_definition", "method_declaration":
		if nm := first_child_of_type(n, "identifier", "method_identifier"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Method, n, sym_depth, parent)
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_zig :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	switch t {
	case "function_declaration":
		nm := node_field(n, "name")
		if ts_node_is_null(nm) do nm = first_child_of_type(n, "identifier")
		if !ts_node_is_null(nm) do emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth, parent)
		return
	case "variable_declaration":
		if depth <= 2 {
			nm := first_child_of_type(n, "identifier")
			if !ts_node_is_null(nm) {
				kind := Symbol_Kind.Const
				count := ts_node_named_child_count(n)
				for i in 0 ..< count {
					ct := node_type_str(ts_node_named_child(n, i))
					switch ct {
					case "struct_declaration": kind = .Struct
					case "enum_declaration":   kind = .Enum
					case "union_declaration":  kind = .Type
					}
				}
				emit_symbol(ctx, node_text(ctx, nm), kind, n, sym_depth, parent)
			}
		}
		return
	case "test_declaration":
		if nm := first_child_of_type(n, "string", "identifier"); !ts_node_is_null(nm) {
			emit_symbol(ctx, unquote_key(node_text(ctx, nm)), .Fn, n, sym_depth, "test")
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_shell :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	if t == "function_definition" {
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth)
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_lua :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	if t == "function_declaration" {
		if nm := node_field(n, "name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth)
		}
		return
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

@(private = "file")
walk_json :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int) {
	// Top-level object keys: document -> object -> pair (depth == 2).
	if t == "pair" && depth <= 2 {
		if k := node_field(n, "key"); !ts_node_is_null(k) {
			emit_symbol(ctx, unquote_key(node_text(ctx, k)), .Key, n, 0)
		}
		return
	}
	if depth < 2 do walk_children(ctx, n, depth, "", 0)
}

@(private = "file")
walk_yaml :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int) {
	// Top-level mapping pairs: stream -> document -> block_node -> block_mapping -> block_mapping_pair.
	if t == "block_mapping_pair" {
		if k := node_field(n, "key"); !ts_node_is_null(k) {
			emit_symbol(ctx, unquote_key(node_text(ctx, k)), .Key, n, 0)
		}
		return // don't descend into nested keys
	}
	if depth < 6 do walk_children(ctx, n, depth, "", 0)
}

@(private = "file")
walk_toml :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int) {
	switch t {
	case "table", "table_array_element":
		if hdr := first_child_of_type(n, "bare_key", "dotted_key", "quoted_key"); !ts_node_is_null(hdr) {
			emit_symbol(ctx, unquote_key(node_text(ctx, hdr)), .Key, n, 0)
		}
		return
	case "pair":
		if depth <= 1 {
			if k := first_child_of_type(n, "bare_key", "dotted_key", "quoted_key"); !ts_node_is_null(k) {
				emit_symbol(ctx, unquote_key(node_text(ctx, k)), .Key, n, 0)
			}
		}
		return
	}
	walk_children(ctx, n, depth, "", 0)
}

@(private = "file")
walk_ini :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int) {
	if t == "section" {
		if nm := first_child_of_type(n, "section_name"); !ts_node_is_null(nm) {
			emit_symbol(ctx, node_text(ctx, nm), .Key, n, 0)
		}
		return
	}
	walk_children(ctx, n, depth, "", 0)
}

@(private = "file")
walk_make :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int) {
	if t == "rule" {
		if tg := first_child_of_type(n, "targets"); !ts_node_is_null(tg) {
			emit_symbol(ctx, node_text(ctx, tg), .Fn, n, 0)
		}
		return
	}
	walk_children(ctx, n, depth, "", 0)
}

// Generic fallback for any other Tree-sitter grammar: never crashes, picks up
// standard *_declaration / *_definition / *_item nodes with a "name" field.
@(private = "file")
walk_generic :: proc(ctx: ^Sym_Walk_Ctx, n: TS_Node, t: string, depth: int, parent: string, sym_depth: int) {
	if nm := node_field(n, "name"); !ts_node_is_null(nm) {
		switch {
		case strings.contains(t, "function") || strings.contains(t, "proc"):
			emit_symbol(ctx, node_text(ctx, nm), .Fn, n, sym_depth, parent)
			return
		case strings.contains(t, "method"):
			emit_symbol(ctx, node_text(ctx, nm), .Method, n, sym_depth, parent)
			return
		case strings.contains(t, "struct"):
			emit_symbol(ctx, node_text(ctx, nm), .Struct, n, sym_depth, parent)
			return
		case strings.contains(t, "class"):
			name := strings.clone(node_text(ctx, nm), context.temp_allocator)
			emit_symbol(ctx, name, .Class, n, sym_depth, parent)
			walk_children(ctx, n, depth + 1, name, sym_depth + 1)
			return
		case strings.contains(t, "interface") || strings.contains(t, "trait") || strings.contains(t, "protocol"):
			emit_symbol(ctx, node_text(ctx, nm), .Interface, n, sym_depth, parent)
			return
		case strings.contains(t, "enum"):
			emit_symbol(ctx, node_text(ctx, nm), .Enum, n, sym_depth, parent)
			return
		case strings.contains(t, "type"):
			emit_symbol(ctx, node_text(ctx, nm), .Type, n, sym_depth, parent)
			return
		}
	}
	walk_children(ctx, n, depth, parent, sym_depth)
}

// Markdown heading extractor (#..###### and Setext === / ---), skipping fenced code blocks and YAML frontmatter.
@(private = "file")
extract_markdown_headings :: proc(b: ^Text_Buffer, out: ^[dynamic]Document_Symbol, allocator: runtime.Allocator) {
	text := tb_text(b, context.temp_allocator)
	levels := make([dynamic]int, 0, 32, context.temp_allocator)
	in_fence := false
	fence_ch: u8
	fence_len := 0
	in_frontmatter := false
	prev_line := ""
	prev_line_no := 0

	line_no := 0
	pos := 0
	for pos <= len(text) && len(out^) < SYMBOLS_MAX {
		if pos == len(text) && line_no > 0 do break
		nl := strings.index_byte(text[pos:], '\n')
		end := nl >= 0 ? pos + nl : len(text)
		line := text[pos:end]
		if len(line) > 0 && line[len(line) - 1] == '\r' do line = line[:len(line) - 1]
		pos = nl >= 0 ? end + 1 : len(text) + 1
		line_no += 1

		// YAML frontmatter on line 1 ("---" ... "---" or "...")
		if line_no == 1 && strings.trim_space(line) == "---" {
			in_frontmatter = true
			prev_line = ""
			continue
		}
		if in_frontmatter {
			tr := strings.trim_space(line)
			if tr == "---" || tr == "..." do in_frontmatter = false
			prev_line = ""
			continue
		}

		// Leading spaces (up to 3 allowed for fences/headings in CommonMark)
		lead := 0
		for lead < len(line) && lead < 4 && line[lead] == ' ' do lead += 1
		rest := line[lead:]

		// Fenced code blocks (``` or ~~~)
		if lead <= 3 && len(rest) >= 3 && (rest[0] == '`' || rest[0] == '~') {
			ch := rest[0]
			cnt := 0
			for cnt < len(rest) && rest[cnt] == ch do cnt += 1
			if !in_fence {
				if ch != '`' || strings.index_byte(rest[cnt:], '`') < 0 {
					in_fence, fence_ch, fence_len = true, ch, cnt
					prev_line = ""
					continue
				}
			} else if ch == fence_ch && cnt >= fence_len && strings.trim_space(rest[cnt:]) == "" {
				in_fence = false
				prev_line = ""
				continue
			}
		}
		if in_fence {
			prev_line = ""
			continue
		}

		// ATX heading: 1..6 '#' followed by space/tab or end of line
		if lead <= 3 && len(rest) > 0 && rest[0] == '#' {
			lvl := 0
			for lvl < len(rest) && lvl < 7 && rest[lvl] == '#' do lvl += 1
			if lvl >= 1 && lvl <= 6 && (lvl == len(rest) || rest[lvl] == ' ' || rest[lvl] == '\t') {
				title := strings.trim_space(rest[lvl:])
				// Optional closing sequence of '#' preceded by space/tab
				if len(title) > 0 && title[len(title) - 1] == '#' {
					k := len(title)
					for k > 0 && title[k - 1] == '#' do k -= 1
					if k == 0 do title = ""
					else if title[k - 1] == ' ' || title[k - 1] == '\t' do title = strings.trim_space(title[:k])
				}
				if title != "" {
					H_LEVELS := [6]string{"H1", "H2", "H3", "H4", "H5", "H6"}
					append(out, Document_Symbol{
						name     = strings.clone(title, allocator),
						kind     = .Heading,
						line     = line_no,
						end_line = line_no,
						depth    = lvl - 1,
						detail   = strings.clone(H_LEVELS[lvl - 1], allocator),
					})
					append(&levels, lvl)
				}
				prev_line = ""
				continue
			}
		}

		// Setext heading underline (=== or ---) under a non-empty paragraph line
		if prev_line != "" && lead <= 3 && len(rest) >= 1 && (rest[0] == '=' || rest[0] == '-') {
			ch := rest[0]
			ok := true
			trimmed := strings.trim_right(rest, " \t")
			for j in 0 ..< len(trimmed) do if trimmed[j] != ch { ok = false; break }
			if ok && len(trimmed) > 0 {
				lvl := ch == '=' ? 1 : 2
				append(out, Document_Symbol{
					name     = strings.clone(prev_line, allocator),
					kind     = .Heading,
					line     = prev_line_no,
					end_line = prev_line_no,
					depth    = lvl - 1,
					detail   = strings.clone(ch == '=' ? "H1" : "H2", allocator),
				})
				append(&levels, lvl)
				prev_line = ""
				continue
			}
		}

		tr := strings.trim_space(line)
		if tr != "" && !strings.has_prefix(tr, ">") && !strings.has_prefix(tr, "- ") && !strings.has_prefix(tr, "* ") {
			prev_line = tr
			prev_line_no = line_no
		} else {
			prev_line = ""
		}
	}

	// Compute section end_line for every Markdown heading in O(N) using a monotonic stack:
	// each heading spans until the line before the next heading of equal or higher level.
	total_lines := max(tb_line_count(b), line_no, 1)
	stack := make([dynamic]int, 0, 8, context.temp_allocator)
	for i in 0 ..< len(out^) {
		lvl := levels[i]
		for len(stack) > 0 && levels[stack[len(stack) - 1]] >= lvl {
			top := pop(&stack)
			out[top].end_line = max(out[top].line, out[i].line - 1)
		}
		append(&stack, i)
	}
	for idx in stack {
		out[idx].end_line = max(out[idx].line, total_lines)
	}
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

// Fuzzy-filtered symbols of the active on-screen editor (query has the leading '@' stripped).
symbol_finder_results :: proc(query: string) -> []Palette_Item {
	e := active_editor()
	if e == nil || e.refused != "" || e.image_tab do return nil
	syms := editor_symbols(e)
	if len(syms) == 0 do return nil

	ranked := make([dynamic]Sym_Ranked, 0, len(syms), context.temp_allocator)
	words := strings.fields(query, context.temp_allocator)
	for s, i in syms {
		total := 0
		matched: u64
		ok := true
		kind_lbl := SYMBOL_KIND_LABELS[s.kind]
		for w in words {
			if sc, m, hit := core.fuzzy_score(w, s.name); hit {
				total += 2 * sc
				matched |= m
				continue
			}
			if sc, _, hit := core.fuzzy_score(w, kind_lbl); hit {
				total += sc
				continue
			}
			if s.detail != "" {
				if sc, _, hit := core.fuzzy_score(w, s.detail); hit {
					total += sc
					continue
				}
			}
			ok = false
			break
		}
		if !ok do continue
		append(&ranked, Sym_Ranked{index = i, score = total, matched = matched})
	}

	if len(words) > 0 {
		slice.sort_by(ranked[:], proc(a, b: Sym_Ranked) -> bool {
			if a.score != b.score do return a.score > b.score
			return a.index < b.index
		})
	}

	n := min(len(ranked), PALETTE_RESULTS_MAX)
	out := make([]Palette_Item, n, context.temp_allocator)
	for &it, i in out {
		r := ranked[i]
		s := syms[r.index]
		det := s.detail != "" ? fmt.tprintf("%s · :%d", s.detail, s.line) : fmt.tprintf(":%d", s.line)
		it = Palette_Item {
			kind    = .Symbol,
			key     = fmt.tprintf("symbol:%d:%s:%d", e.tab_id, s.name, s.line),
			title   = strings.clone(s.name, context.temp_allocator),
			detail  = det,
			hint    = SYMBOL_KIND_LABELS[s.kind],
			id      = e.tab_id,
			path    = strings.clone(e.path, context.temp_allocator),
			line    = s.line,
			matched = r.matched,
			order   = i,
		}
	}
	return out
}
