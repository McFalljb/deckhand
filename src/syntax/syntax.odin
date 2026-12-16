package syntax

// Syntax highlighting with tree-sitter (vendor/tree-sitter, built into
// build/ts.a by scripts/build-tree-sitter.sh). One parser and tree per editor; edits go into the
// tree with ts_tree_edit and it is reparsed incrementally before the next
// draw. Highlights come from each grammar's own queries/highlights.scm; the
// capture names map onto the look's syntax colours (theme.odin,
// Syntax_Token). Only the visible bytes are queried, and the result is
// cached until the tree or the visible range changes.
//
// Capture precedence: for the same bytes, the later capture wins (patterns
// are painted in the order tree-sitter reports them), except the catch-all
// `@variable`, which never paints (identifiers stay plain text). That reads
// both query styles the grammars use (catch-all first: C, JS, Python; last:
// Go). Predicates: #eq?, #not-eq?, #match?, #not-match?, #any-of?,
// #not-any-of? (others, like #lua-match? and #set!, are ignored).
//
// Not yet: injections (markdown code blocks, inline markdown, JS in HTML),
// locals (scope-aware variable colours).

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:text/regex"
import "core:time"
import "core:sync"

// Wire ordinals in doc.syntax (4 bits): do not reorder.
Syntax_Token :: enum u8 {
	Plain,
	Comment,
	Keyword,
	String,
	Escape,
	Number,
	Constant,
	Function,
	Type,
	Property,
	Attribute,
	Tag,
	Operator,
	Punctuation,
	Heading,
	Link,
}

#assert(int(Syntax_Token.Link) < 16)

foreign import tslib "../../build/ts.a"

TS_Parser :: distinct rawptr
TS_Tree :: distinct rawptr
TS_Query :: distinct rawptr
TS_Query_Cursor :: distinct rawptr
TS_Language :: distinct rawptr

TS_Parse_State :: struct {
	payload:             rawptr,
	current_byte_offset: u32,
	has_error:           bool,
}
TS_Parse_Options :: struct {
	payload:           rawptr,
	progress_callback: proc "c" (state: ^TS_Parse_State) -> bool, // true: stop
}
TS_Point :: struct {
	row, column: u32,
}
TS_Node :: struct {
	ctx:  [4]u32,
	id:   rawptr,
	tree: rawptr,
}
TS_Input_Edit :: struct {
	start_byte, old_end_byte, new_end_byte:     u32,
	start_point, old_end_point, new_end_point: TS_Point,
}
TS_Input :: struct {
	payload:  rawptr,
	read:     proc "c" (payload: rawptr, byte_index: u32, position: TS_Point, bytes_read: ^u32) -> [^]u8,
	encoding: c.int, // 0 = UTF-8
	decode:   rawptr,
}
TS_Query_Capture :: struct {
	node:  TS_Node,
	index: u32,
}
TS_Query_Match :: struct {
	id:            u32,
	pattern_index: u16,
	capture_count: u16,
	captures:      [^]TS_Query_Capture,
}
TS_Predicate_Step :: struct {
	type:     c.int, // 0 done, 1 capture, 2 string
	value_id: u32,
}

@(default_calling_convention = "c")
foreign tslib {
	ts_parser_new :: proc() -> TS_Parser ---
	ts_parser_delete :: proc(p: TS_Parser) ---
	ts_parser_set_language :: proc(p: TS_Parser, l: TS_Language) -> bool ---
	ts_parser_parse :: proc(p: TS_Parser, old: TS_Tree, input: TS_Input) -> TS_Tree ---
	ts_parser_parse_with_options :: proc(p: TS_Parser, old: TS_Tree, input: TS_Input, options: TS_Parse_Options) -> TS_Tree ---
	ts_tree_delete :: proc(t: TS_Tree) ---
	ts_tree_edit :: proc(t: TS_Tree, edit: ^TS_Input_Edit) ---
	ts_tree_root_node :: proc(t: TS_Tree) -> TS_Node ---
	ts_node_type :: proc(n: TS_Node) -> cstring ---
	ts_node_is_null :: proc(n: TS_Node) -> bool ---
	ts_node_start_byte :: proc(n: TS_Node) -> u32 ---
	ts_node_end_byte :: proc(n: TS_Node) -> u32 ---
	ts_node_start_point :: proc(n: TS_Node) -> TS_Point ---
	ts_node_end_point :: proc(n: TS_Node) -> TS_Point ---
	ts_node_has_error :: proc(n: TS_Node) -> bool ---
	ts_node_child_count :: proc(n: TS_Node) -> u32 ---
	ts_node_child :: proc(n: TS_Node, index: u32) -> TS_Node ---
	ts_node_named_child_count :: proc(n: TS_Node) -> u32 ---
	ts_node_named_child :: proc(n: TS_Node, index: u32) -> TS_Node ---
	ts_node_child_by_field_name :: proc(n: TS_Node, name: [^]u8, name_length: u32) -> TS_Node ---
	ts_query_new :: proc(l: TS_Language, source: [^]u8, len: u32, error_offset: ^u32, error_type: ^c.int) -> TS_Query ---
	ts_query_delete :: proc(q: TS_Query) ---
	ts_query_pattern_count :: proc(q: TS_Query) -> u32 ---
	ts_query_capture_count :: proc(q: TS_Query) -> u32 ---
	ts_query_capture_name_for_id :: proc(q: TS_Query, id: u32, len: ^u32) -> [^]u8 ---
	ts_query_string_value_for_id :: proc(q: TS_Query, id: u32, len: ^u32) -> [^]u8 ---
	ts_query_predicates_for_pattern :: proc(q: TS_Query, pattern: u32, step_count: ^u32) -> [^]TS_Predicate_Step ---
	ts_query_cursor_new :: proc() -> TS_Query_Cursor ---
	ts_query_cursor_delete :: proc(qc: TS_Query_Cursor) ---
	ts_query_cursor_exec :: proc(qc: TS_Query_Cursor, q: TS_Query, node: TS_Node) ---
	ts_query_cursor_set_byte_range :: proc(qc: TS_Query_Cursor, start, end: u32) -> bool ---
	ts_query_cursor_next_capture :: proc(qc: TS_Query_Cursor, m: ^TS_Query_Match, capture_index: ^u32) -> bool ---

	tree_sitter_c :: proc() -> TS_Language ---
	tree_sitter_odin :: proc() -> TS_Language ---
	tree_sitter_javascript :: proc() -> TS_Language ---
	tree_sitter_typescript :: proc() -> TS_Language ---
	tree_sitter_tsx :: proc() -> TS_Language ---
	tree_sitter_json :: proc() -> TS_Language ---
	tree_sitter_markdown :: proc() -> TS_Language ---
	tree_sitter_python :: proc() -> TS_Language ---
	tree_sitter_go :: proc() -> TS_Language ---
	tree_sitter_rust :: proc() -> TS_Language ---
	tree_sitter_bash :: proc() -> TS_Language ---
	tree_sitter_yaml :: proc() -> TS_Language ---
	tree_sitter_toml :: proc() -> TS_Language ---
	tree_sitter_cpp :: proc() -> TS_Language ---
	tree_sitter_objc :: proc() -> TS_Language ---
	tree_sitter_html :: proc() -> TS_Language ---
	tree_sitter_css :: proc() -> TS_Language ---
	tree_sitter_lua :: proc() -> TS_Language ---
	tree_sitter_zig :: proc() -> TS_Language ---
	tree_sitter_make :: proc() -> TS_Language ---
	tree_sitter_dockerfile :: proc() -> TS_Language ---
	tree_sitter_ini :: proc() -> TS_Language ---
}

// ---- languages ----

@(private = "file")
Q_JS :: #load("../../vendor/tree-sitter/grammars/javascript/queries/highlights.scm", string)
@(private = "file")
Q_JSX :: #load("../../vendor/tree-sitter/grammars/javascript/queries/highlights-jsx.scm", string)
@(private = "file")
Q_C :: #load("../../vendor/tree-sitter/grammars/c/queries/highlights.scm", string)
@(private = "file")
Q_TS :: #load("../../vendor/tree-sitter/grammars/typescript/queries/highlights.scm", string)

Predicate_Op :: enum u8 {
	Eq,
	Match,
	Any_Of,
}
Predicate :: struct {
	op:      Predicate_Op,
	negate:  bool,
	capture: u32,
	other:   i32, // #eq? against another capture (-1 = against text)
	text:    string, // #eq? / #match? argument (owned by the query)
	any:     []string,
	re:      regex.Regular_Expression,
	re_ok:   bool,
}

Language :: struct {
	mu:      sync.Mutex, // lazy query compilation, shared by window and document workers
	name:    string, // as in editor_state
	exts:    []string, // ".c" (lower case); file names ("Makefile") too
	ts:      proc "c" () -> TS_Language,
	queries: []string, // concatenated in order (later patterns win)
	comment: string, // line comment ("" = none)
	block:   [2]string, // block comment when there is no line comment
	// loaded on first use
	loaded:  bool,
	query:   TS_Query,
	preds:   [][]Predicate, // per pattern
	tokens:  []Syntax_Token, // per capture id
	error:   string,
}

LANGUAGES := [?]Language {
	{name = "c", exts = {".c", ".h"}, ts = tree_sitter_c, queries = {Q_C}, comment = "//"},
	{name = "odin", exts = {".odin"}, ts = tree_sitter_odin, queries = {#load("../../vendor/tree-sitter/grammars/odin/queries/highlights.scm", string)}, comment = "//"},
	{name = "javascript", exts = {".js", ".mjs", ".cjs", ".jsx"}, ts = tree_sitter_javascript, queries = {Q_JS, Q_JSX}, comment = "//"},
	{name = "typescript", exts = {".ts", ".mts", ".cts"}, ts = tree_sitter_typescript, queries = {Q_JS, Q_TS}, comment = "//"},
	{name = "tsx", exts = {".tsx"}, ts = tree_sitter_tsx, queries = {Q_JS, Q_JSX, Q_TS}, comment = "//"},
	{name = "json", exts = {".json", ".jsonc", ".json5"}, ts = tree_sitter_json, queries = {#load("../../vendor/tree-sitter/grammars/json/queries/highlights.scm", string)}, comment = "//"},
	{name = "markdown", exts = {".md", ".markdown", ".mdx"}, ts = tree_sitter_markdown, queries = {#load("../../vendor/tree-sitter/grammars/markdown/queries/highlights.scm", string)}, block = {"<!-- ", " -->"}},
	{name = "python", exts = {".py", ".pyi", ".pyw"}, ts = tree_sitter_python, queries = {#load("../../vendor/tree-sitter/grammars/python/queries/highlights.scm", string)}, comment = "#"},
	{name = "go", exts = {".go"}, ts = tree_sitter_go, queries = {#load("../../vendor/tree-sitter/grammars/go/queries/highlights.scm", string)}, comment = "//"},
	{name = "rust", exts = {".rs"}, ts = tree_sitter_rust, queries = {#load("../../vendor/tree-sitter/grammars/rust/queries/highlights.scm", string)}, comment = "//"},
	{name = "shell", exts = {".sh", ".bash", ".zsh", ".bashrc", ".zshrc", ".profile", ".zprofile", ".envrc"}, ts = tree_sitter_bash, queries = {#load("../../vendor/tree-sitter/grammars/bash/queries/highlights.scm", string)}, comment = "#"},
	{name = "yaml", exts = {".yml", ".yaml"}, ts = tree_sitter_yaml, queries = {#load("../../vendor/tree-sitter/grammars/yaml/queries/highlights.scm", string)}, comment = "#"},
	{name = "toml", exts = {".toml"}, ts = tree_sitter_toml, queries = {#load("../../vendor/tree-sitter/grammars/toml/queries/highlights.scm", string)}, comment = "#"},
	// cpp's and objc's queries extend C's (their grammars extend C's)
	{name = "cpp", exts = {".cpp", ".cc", ".cxx", ".c++", ".hpp", ".hh", ".hxx", ".h++", ".ipp", ".inl"}, ts = tree_sitter_cpp, queries = {Q_C, #load("../../vendor/tree-sitter/grammars/cpp/queries/highlights.scm", string)}, comment = "//"},
	{name = "objc", exts = {".m", ".mm"}, ts = tree_sitter_objc, queries = {Q_C, #load("../../vendor/tree-sitter/grammars/objc/queries/highlights.scm", string)}, comment = "//"},
	{name = "html", exts = {".html", ".htm", ".xhtml"}, ts = tree_sitter_html, queries = {#load("../../vendor/tree-sitter/grammars/html/queries/highlights.scm", string)}, block = {"<!-- ", " -->"}},
	{name = "css", exts = {".css"}, ts = tree_sitter_css, queries = {#load("../../vendor/tree-sitter/grammars/css/queries/highlights.scm", string)}, block = {"/* ", " */"}},
	{name = "lua", exts = {".lua"}, ts = tree_sitter_lua, queries = {#load("../../vendor/tree-sitter/grammars/lua/queries/highlights.scm", string)}, comment = "--"},
	{name = "zig", exts = {".zig", ".zon"}, ts = tree_sitter_zig, queries = {#load("../../vendor/tree-sitter/grammars/zig/queries/highlights.scm", string)}, comment = "//"},
	{name = "make", exts = {"makefile", "gnumakefile", ".mk", ".mak"}, ts = tree_sitter_make, queries = {#load("../../vendor/tree-sitter/grammars/make/queries/highlights.scm", string)}, comment = "#"},
	{name = "dockerfile", exts = {"dockerfile", "containerfile", ".dockerfile"}, ts = tree_sitter_dockerfile, queries = {#load("../../vendor/tree-sitter/grammars/dockerfile/queries/highlights.scm", string)}, comment = "#"},
	{name = "ini", exts = {".ini", ".editorconfig", ".gitconfig"}, ts = tree_sitter_ini, queries = {#load("../../vendor/tree-sitter/grammars/ini/queries/highlights.scm", string)}, comment = ";"},
}

// The language for a path (by extension or file name), or nil = plain text.
language_for_path :: proc(path: string) -> ^Language {
	base := filepath.base(path)
	ext := strings.to_lower(filepath.ext(base), context.temp_allocator)
	name := strings.to_lower(base, context.temp_allocator)
	for &l in LANGUAGES do for e in l.exts {
		if e == ext || e == name do return &l
	}
	// Dockerfile.dev, Makefile.local
	if strings.has_prefix(name, "dockerfile.") || strings.has_prefix(name, "containerfile.") do return language_by_name("dockerfile")
	if strings.has_prefix(name, "makefile.") do return language_by_name("make")
	return nil
}

language_by_name :: proc(name: string) -> ^Language {
	for &l in LANGUAGES do if l.name == name do return &l
	return nil
}

// Compiles the language's query once. False (and l.error) if it does not
// compile against the grammar: the editor shows plain text then.
language_load :: proc(l: ^Language) -> bool {
	sync.guard(&l.mu)
	if l.loaded do return l.query != nil
	l.loaded = true
	context.allocator = runtime.heap_allocator() // kept for the app's lifetime
	src := strings.concatenate(l.queries)
	err_off: u32
	err_type: c.int
	l.query = ts_query_new(l.ts(), raw_data(src), u32(len(src)), &err_off, &err_type)
	if l.query == nil {
		l.error = fmt.aprintf("highlight query error %d at byte %d", err_type, err_off)
		delete(src)
		return false
	}
	delete(src) // the query keeps its own copies of names and strings
	ncap := ts_query_capture_count(l.query)
	l.tokens = make([]Syntax_Token, ncap)
	for i in 0 ..< ncap {
		n: u32
		p := ts_query_capture_name_for_id(l.query, i, &n)
		l.tokens[i] = syntax_token_for(string(p[:n]))
	}
	npat := ts_query_pattern_count(l.query)
	l.preds = make([][]Predicate, npat)
	for pi in 0 ..< npat {
		count: u32
		steps := ts_query_predicates_for_pattern(l.query, pi, &count)
		list := make([dynamic]Predicate)
		i := u32(0)
		for i < count {
			j := i
			for j < count && steps[j].type != 0 do j += 1
			if p, ok := parse_predicate(l.query, steps[i:j]); ok do append(&list, p)
			i = j + 1
		}
		l.preds[pi] = list[:]
	}
	return true
}

@(private = "file")
query_string :: proc(q: TS_Query, id: u32) -> string {
	n: u32
	p := ts_query_string_value_for_id(q, id, &n)
	return string(p[:n])
}

@(private = "file")
parse_predicate :: proc(q: TS_Query, steps: []TS_Predicate_Step) -> (p: Predicate, ok: bool) {
	if len(steps) < 3 || steps[0].type != 2 || steps[1].type != 1 do return
	name := query_string(q, steps[0].value_id)
	p.capture = steps[1].value_id
	p.other = -1
	switch name {
	case "eq?", "not-eq?":
		p.op, p.negate = .Eq, name == "not-eq?"
		if steps[2].type == 1 do p.other = i32(steps[2].value_id)
		else do p.text = query_string(q, steps[2].value_id)
	case "match?", "not-match?":
		p.op, p.negate = .Match, name == "not-match?"
		p.text = query_string(q, steps[2].value_id)
		re, err := regex.create(p.text, permanent_allocator = runtime.heap_allocator())
		p.re, p.re_ok = re, err == nil
	case "any-of?", "not-any-of?":
		p.op, p.negate = .Any_Of, name == "not-any-of?"
		any := make([]string, len(steps) - 2)
		for s, i in steps[2:] do any[i] = query_string(q, s.value_id)
		p.any = any
	case:
		return {}, false
	}
	return p, true
}

// Capture names (nvim and tree-sitter CLI styles) onto syntax tokens.
syntax_token_for :: proc(name: string) -> Syntax_Token {
	head := name
	if i := strings.index_byte(name, '.'); i >= 0 do head = name[:i]
	switch name {
	case "variable", "variable.parameter", "variable.member", "embedded", "none", "spell", "nospell", "text":
		return .Plain
	case "variable.builtin", "constant.builtin", "boolean", "label":
		return .Constant
	case "string.escape", "escape", "string.regexp", "string.special", "string.special.symbol", "character.special":
		return .Escape
	case "constructor":
		return .Type
	case "function.macro", "preproc", "keyword.directive":
		return .Keyword
	case "text.title", "markup.heading", "text.strong", "markup.strong":
		return .Heading
	case "text.uri", "text.reference", "markup.link", "markup.link.url", "markup.link.label", "string.special.url":
		return .Link
	case "text.literal", "markup.raw", "markup.raw.block":
		return .String
	}
	switch head {
	case "comment":   return .Comment
	case "keyword", "conditional", "repeat", "include", "exception", "storageclass", "define", "import", "export":
		return .Keyword
	case "string", "character":
		return .String
	case "number", "float":
		return .Number
	case "constant":  return .Constant
	case "function", "method":
		return .Function
	case "type", "namespace", "module":
		return .Type
	case "property", "field":
		return .Property
	case "attribute", "tag.attribute":
		return .Attribute
	case "tag":       return .Tag
	case "operator":  return .Operator
	case "punctuation", "delimiter":
		return .Punctuation
	case "markup":    return .Heading
	}
	return .Plain
}

// The highlighting language for a fence's info string (a name or an
// extension: go, js, ts, py, sh…), nil = plain.
md_code_language :: proc(info: string) -> ^Language {
	word := info
	for i in 0 ..< len(word) do if word[i] == ' ' || word[i] == '\t' || word[i] == '{' || word[i] == ',' {
		word = word[:i]
		break
	}
	if word == "" do return nil
	name := strings.to_lower(word, context.temp_allocator)
	switch name {
	case "golang":                          name = "go"
	case "js", "jsx", "mjs", "cjs", "node": name = "javascript"
	case "ts":                              name = "typescript"
	case "py", "python3":                   name = "python"
	case "sh", "bash", "zsh", "console", "shell-session", "shellscript": name = "shell"
	case "rs":                              name = "rust"
	case "md":                              name = "markdown"
	case "yml":                             name = "yaml"
	case "h":                               name = "c"
	case "c++", "cxx", "hpp":               name = "cpp"
	case "objective-c", "objectivec", "objective-c++", "objc++": name = "objc"
	case "htm", "xhtml":                    name = "html"
	case "makefile", "mk", "mak":           name = "make"
	case "docker", "containerfile":         name = "dockerfile"
	}
	if l := language_by_name(name); l != nil do return l
	return language_for_path(strings.concatenate({"x.", name}, context.temp_allocator))
}

// ---- per editor ----

Syntax :: struct {
	lang:      ^Language,
	cancel:    ^bool, // optional worker cancellation flag
	parser:    TS_Parser,
	tree:      TS_Tree,
	stale:     bool, // edited since the last parse
	timed_out: bool, // last parse exceeded syntax_budget: stay plain text / skip symbol reparse
	gen:       u64, // bumped by every parse and edit
	// A reparse costs about 0.25 µs per top-level item (tree-sitter walks the
	// root's children), so a file with ~100k of them takes ~25 ms. When the
	// last parse was that slow, typing does not wait for it: the edited old
	// tree (positions shifted by ts_tree_edit) colours the screen until the
	// typing pauses for SYNTAX_IDLE, then one reparse.
	parse_cost: time.Duration,
	edited_at:  time.Tick,
	cursor: TS_Query_Cursor,
	// highlight cache: one token per byte of [hl_lo, hl_hi)
	hl:     [dynamic]Syntax_Token,
	hl_lo:  int,
	hl_hi:  int,
	hl_gen: u64,
	hl_ok:  bool,
}

@(private = "package")
ts_read :: proc "c" (payload: rawptr, byte_index: u32, position: TS_Point, bytes_read: ^u32) -> [^]u8 {
	context = runtime.default_context()
	b := (^Source)(payload)
	ch := source_chunk(b, int(byte_index))
	bytes_read^ = u32(len(ch))
	return raw_data(ch)
}

// Starts highlighting for lang (nil: plain text) and parses b once.
syntax_open :: proc(sx: ^Syntax, lang: ^Language, b: ^Source, cancel: ^bool = nil) {
	syntax_close(sx)
	if lang == nil || !language_load(lang) do return
	sx.lang, sx.cancel = lang, cancel
	sx.parser = ts_parser_new()
	if !ts_parser_set_language(sx.parser, lang.ts()) {
		ts_parser_delete(sx.parser)
		sx^ = {}
		return
	}
	sx.cursor = ts_query_cursor_new()
	sx.stale = true
	syntax_reparse(sx, b)
}

syntax_close :: proc(sx: ^Syntax) {
	if sx.tree != nil do ts_tree_delete(sx.tree)
	if sx.parser != nil do ts_parser_delete(sx.parser)
	if sx.cursor != nil do ts_query_cursor_delete(sx.cursor)
	delete(sx.hl)
	sx^ = {}
}

// Tells the tree about an edit (before the reparse). Points are (line,
// byte column).
syntax_edit :: proc(sx: ^Syntax, start, old_end, new_end: int, start_pt, old_pt, new_pt: [2]int) {
	if sx.parser == nil do return
	sx.stale = true
	sx.gen += 1
	sx.edited_at = time.tick_now()
	if sx.tree == nil do return
	e := TS_Input_Edit {
		start_byte    = u32(start),
		old_end_byte  = u32(old_end),
		new_end_byte  = u32(new_end),
		start_point   = {u32(start_pt[0]), u32(start_pt[1])},
		old_end_point = {u32(old_pt[0]), u32(old_pt[1])},
		new_end_point = {u32(new_pt[0]), u32(new_pt[1])},
	}
	ts_tree_edit(sx.tree, &e)
}

// The whole text changed (reload): parse from scratch.
syntax_reset :: proc(sx: ^Syntax) {
	if sx.tree != nil do ts_tree_delete(sx.tree)
	sx.tree = nil
	sx.stale = sx.parser != nil
}

// Reparses if edited (incremental: reuses the edited old tree).
syntax_reparse :: proc(sx: ^Syntax, b: ^Source) {
	if sx.parser == nil || !sx.stale do return
	input := TS_Input{payload = b, read = ts_read}
	t0 := time.tick_now()
	// within syntax_budget, or no highlighting for this file (plain text)
	Limit :: struct {deadline: time.Tick, cancel: ^bool}
	limit := Limit{time.tick_add(time.tick_now(), syntax_budget), sx.cancel}
	opts := TS_Parse_Options{payload = &limit, progress_callback = proc "c" (st: ^TS_Parse_State) -> bool {
		p := (^Limit)(st.payload)
		return (p.cancel != nil && sync.atomic_load(p.cancel)) || time.tick_diff(p.deadline, time.tick_now()) > 0
	}}
	t := ts_parser_parse_with_options(sx.parser, sx.tree, input, opts)
	if t == nil {
		syntax_close(sx) // over budget: plain text from now on
		sx.timed_out = true
		return
	}
	sx.parse_cost = time.tick_since(t0)
	if sx.tree != nil do ts_tree_delete(sx.tree)
	sx.tree = t
	sx.stale = false
	sx.gen += 1
}

SYNTAX_MAX_BYTES :: 2 << 20 // larger files are plain text
syntax_budget := 500 * time.Millisecond // one parse; over it: plain text

SYNTAX_SLOW :: 8 * time.Millisecond // a reparse slower than this waits for a pause
SYNTAX_IDLE :: 150 * time.Millisecond // the pause

// Whether the reparse waits (slow parses while typing). The caller redraws
// once the pause is over (editor_tick).
syntax_deferring :: proc(sx: ^Syntax) -> bool {
	return sx.stale && sx.tree != nil && sx.parse_cost > SYNTAX_SLOW && time.tick_since(sx.edited_at) < SYNTAX_IDLE
}

// Tokens for bytes [lo, hi) of b (cached; valid until the next call).
// nil when there is no highlighting.
syntax_tokens :: proc(sx: ^Syntax, b: ^Source, lo, hi: int, scratch: ^[dynamic]u8) -> []Syntax_Token {
	if sx.parser == nil do return nil
	if !syntax_deferring(sx) do syntax_reparse(sx, b)
	if sx.tree == nil do return nil
	if sx.hl_ok && sx.hl_gen == sx.gen && sx.hl_lo == lo && sx.hl_hi == hi do return sx.hl[:]
	resize(&sx.hl, hi - lo)
	for &t in sx.hl do t = .Plain
	sx.hl_lo, sx.hl_hi, sx.hl_gen, sx.hl_ok = lo, hi, sx.gen, true
	l := sx.lang
	ts_query_cursor_set_byte_range(sx.cursor, u32(lo), u32(hi))
	ts_query_cursor_exec(sx.cursor, l.query, ts_tree_root_node(sx.tree))
	m: TS_Query_Match
	ci: u32
	for ts_query_cursor_next_capture(sx.cursor, &m, &ci) {
		if sx.cancel != nil && sync.atomic_load(sx.cancel) do return nil
		cap := m.captures[ci]
		tok := l.tokens[cap.index]
		if tok == .Plain do continue
		if !predicates_pass(l, &m, b, scratch) do continue
		s := max(int(ts_node_start_byte(cap.node)), lo)
		e := min(int(ts_node_end_byte(cap.node)), hi)
		for i in s ..< e do sx.hl[i - lo] = tok
	}
	if l.name == "markdown" do md_enrich_tokens(sx, b, lo, hi, scratch)
	return sx.hl[:]
}

@(private = "file")
capture_text :: proc(m: ^TS_Query_Match, id: u32, b: ^Source, scratch: ^[dynamic]u8, base := 0) -> (string, bool) {
	for i in 0 ..< int(m.capture_count) {
		cap := m.captures[i]
		if cap.index != id do continue
		s, e := base + int(ts_node_start_byte(cap.node)), base + int(ts_node_end_byte(cap.node))
		if e - s > 4096 do return "", false // predicates are for names, not bodies
		return strings.clone(source_slice(b, s, e - s, scratch), context.temp_allocator), true
	}
	return "", false
}

@(private = "file")
predicates_pass :: proc(l: ^Language, m: ^TS_Query_Match, b: ^Source, scratch: ^[dynamic]u8, base := 0) -> bool {
	for &p in l.preds[m.pattern_index] {
		text, ok := capture_text(m, p.capture, b, scratch, base)
		if !ok do continue
		pass := false
		switch p.op {
		case .Eq:
			if p.other >= 0 {
				o, ook := capture_text(m, u32(p.other), b, scratch, base)
				pass = ook && o == text
			} else do pass = text == p.text
		case .Match:
			if !p.re_ok do return false
			_, pass = regex.match_and_allocate_capture(p.re, text, context.temp_allocator)
		case .Any_Of:
			for a in p.any do if a == text do pass = true
		}
		if pass == p.negate do return false
	}
	return true
}

// ---- raw Markdown enrichment: YAML frontmatter, fenced code blocks, inline spans ----

MD_INJECT_MAX_BYTES :: 256 << 10 // cap per embedded fence/frontmatter parse
MD_FRONTMATTER_MAX_LINES :: 512
MD_INLINE_LINE_MAX :: 4096 // skip inline regex/delimiter scan on very long lines
MD_LINK_SCAN_MAX :: 512 // cap per-[ bracket/url scan on a line

@(private = "file")
Md_Block_Query :: struct {
	loaded:       bool,
	query:        TS_Query,
	cap_fence:    u32,
	cap_indented: u32,
}

@(private = "file")
md_block_query: Md_Block_Query
@(private = "file")
md_block_mu: sync.Mutex

@(private = "file")
md_block_query_get :: proc() -> ^Md_Block_Query {
	sync.guard(&md_block_mu)
	if md_block_query.loaded do return &md_block_query
	md_block_query.loaded = true
	src := "(fenced_code_block) @fence\n(indented_code_block) @indented\n"
	err_off: u32
	err_type: c.int
	q := ts_query_new(tree_sitter_markdown(), raw_data(src), u32(len(src)), &err_off, &err_type)
	if q == nil do return &md_block_query
	md_block_query.query = q
	ncap := ts_query_capture_count(q)
	for i in 0 ..< ncap {
		n: u32
		p := ts_query_capture_name_for_id(q, i, &n)
		switch string(p[:n]) {
		case "fence":    md_block_query.cap_fence = i
		case "indented": md_block_query.cap_indented = i
		}
	}
	return &md_block_query
}

@(private = "file")
Sub_Read :: struct {
	b:    ^Source,
	base: int,
	len:  int,
}

@(private = "file")
ts_read_sub :: proc "c" (payload: rawptr, byte_index: u32, position: TS_Point, bytes_read: ^u32) -> [^]u8 {
	context = runtime.default_context()
	sr := (^Sub_Read)(payload)
	idx := int(byte_index)
	if idx >= sr.len {
		bytes_read^ = 0
		return nil
	}
	ch := source_chunk(sr.b, sr.base + idx)
	n := min(len(ch), sr.len - idx)
	bytes_read^ = u32(n)
	return raw_data(ch)
}

// Parses b[sub_lo:sub_hi] with lang and paints visible bytes overlapping [lo, hi) into hl.
@(private = "file")
highlight_subrange :: proc(
	lang: ^Language,
	b: ^Source,
	sub_lo, sub_hi: int,
	lo, hi: int,
	hl: []Syntax_Token,
	scratch: ^[dynamic]u8,
	parser: ^TS_Parser,
	cursor: ^TS_Query_Cursor,
	deadline: time.Tick,
) {
	if lang == nil || sub_hi <= sub_lo || sub_hi <= lo || sub_lo >= hi do return
	sub_len := sub_hi - sub_lo
	if sub_len > MD_INJECT_MAX_BYTES do return
	if time.tick_diff(deadline, time.tick_now()) > 0 do return
	if !language_load(lang) do return
	if parser^ == nil do parser^ = ts_parser_new()
	if cursor^ == nil do cursor^ = ts_query_cursor_new()
	if !ts_parser_set_language(parser^, lang.ts()) do return
	sr := Sub_Read{b = b, base = sub_lo, len = sub_len}
	input := TS_Input{payload = &sr, read = ts_read_sub}
	dl := deadline
	opts := TS_Parse_Options{payload = &dl, progress_callback = proc "c" (st: ^TS_Parse_State) -> bool {
		return time.tick_diff((^time.Tick)(st.payload)^, time.tick_now()) > 0
	}}
	tree := ts_parser_parse_with_options(parser^, nil, input, opts)
	if tree == nil do return
	defer ts_tree_delete(tree)
	q_lo := u32(max(lo - sub_lo, 0))
	q_hi := u32(min(hi - sub_lo, sub_len))
	ts_query_cursor_set_byte_range(cursor^, q_lo, q_hi)
	ts_query_cursor_exec(cursor^, lang.query, ts_tree_root_node(tree))
	m: TS_Query_Match
	ci: u32
	for ts_query_cursor_next_capture(cursor^, &m, &ci) {
		cap := m.captures[ci]
		tok := lang.tokens[cap.index]
		if tok == .Plain do continue
		if !predicates_pass(lang, &m, b, scratch, sub_lo) do continue
		s := max(sub_lo + int(ts_node_start_byte(cap.node)), lo)
		e := min(sub_lo + int(ts_node_end_byte(cap.node)), hi)
		for i in s ..< e do hl[i - lo] = tok
	}
}

@(private = "file")
paint_range :: proc(hl: []Syntax_Token, lo, hi, s, e: int, tok: Syntax_Token) {
	a := max(s, lo)
	b := min(e, hi)
	for i in a ..< b do hl[i - lo] = tok
}

@(private = "file")
md_is_word_byte :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_'
}

@(private = "file")
md_in_skip :: proc(pos: int, skip: [][2]int) -> (int, bool) {
	for r in skip {
		if pos >= r[0] && pos < r[1] do return r[1], true
	}
	return pos, false
}

@(private = "file")
md_enrich_tokens :: proc(sx: ^Syntax, b: ^Source, lo, hi: int, scratch: ^[dynamic]u8) {
	if hi <= lo do return
	deadline := time.tick_add(time.tick_now(), syntax_budget)
	sub_parser: TS_Parser
	sub_cursor: TS_Query_Cursor
	defer {
		if sub_cursor != nil do ts_query_cursor_delete(sub_cursor)
		if sub_parser != nil do ts_parser_delete(sub_parser)
	}
	skip := make([dynamic][2]int, context.temp_allocator)

	// 1. YAML frontmatter: "---" on line 1 through closing "---" or "..."
	fm_end := 0
	nlines := source_line_count(b)
	if nlines >= 2 && strings.trim_right(source_line(b, 0, scratch), " \t") == "---" {
		limit := min(nlines, MD_FRONTMATTER_MAX_LINES)
		has_kv := false
		for li in 1 ..< limit {
			ln := source_line(b, li, scratch)
			tr := strings.trim_right(ln, " \t")
			if tr == "---" || tr == "..." {
				if has_kv {
					fm_body_lo := source_line_start(b, 1)
					fm_body_hi := source_line_start(b, li)
					fm_end = li + 1 < nlines ? source_line_start(b, li + 1) : b.length
					append(&skip, [2]int{0, fm_end})
					if fm_end > lo && 0 < hi {
						paint_range(sx.hl[:], lo, hi, 0, fm_end, .Plain)
						paint_range(sx.hl[:], lo, hi, 0, len(source_line(b, 0, scratch)), .Punctuation)
						paint_range(sx.hl[:], lo, hi, source_line_start(b, li), source_line_start(b, li) + len(ln), .Punctuation)
						if fm_body_hi > fm_body_lo {
							highlight_subrange(language_by_name("yaml"), b, fm_body_lo, fm_body_hi, lo, hi, sx.hl[:], scratch, &sub_parser, &sub_cursor, deadline)
						}
					}
				}
				break
			}
			lt := strings.trim_left(ln, " \t")
			if lt != "" && lt[0] != '#' && strings.index_byte(lt, ':') > 0 do has_kv = true
		}
	}

	// 2. Fenced code blocks (```lang / ~~~lang) & indented code blocks overlapping [lo, hi)
	Md_Fence_Span :: struct {
		fence_lo, fence_hi: int,
		info_lo, info_hi:   int,
		code_lo, code_hi:   int,
	}
	fences := make([dynamic]Md_Fence_Span, context.temp_allocator)
	if bq := md_block_query_get(); bq.query != nil {
		ts_query_cursor_set_byte_range(sx.cursor, u32(lo), u32(hi))
		ts_query_cursor_exec(sx.cursor, bq.query, ts_tree_root_node(sx.tree))
		m: TS_Query_Match
		ci: u32
		for ts_query_cursor_next_capture(sx.cursor, &m, &ci) {
			cap := m.captures[ci]
			s := int(ts_node_start_byte(cap.node))
			e := int(ts_node_end_byte(cap.node))
			if e <= fm_end do continue
			switch cap.index {
			case bq.cap_fence:
				// Inspect the fenced_code_block node's own named children directly so
				// info_string and code_fence_content stay resolved even when the opening
				// ```lang line has scrolled above lo (outside the query cursor byte range).
				f := Md_Fence_Span{fence_lo = s, fence_hi = e}
				nch := ts_node_named_child_count(cap.node)
				for ci_ch in 0 ..< nch {
					ch := ts_node_named_child(cap.node, ci_ch)
					switch string(ts_node_type(ch)) {
					case "info_string":
						f.info_lo = int(ts_node_start_byte(ch))
						f.info_hi = int(ts_node_end_byte(ch))
					case "code_fence_content":
						f.code_lo = int(ts_node_start_byte(ch))
						f.code_hi = int(ts_node_end_byte(ch))
					}
				}
				append(&fences, f)
				append(&skip, [2]int{s, e})
			case bq.cap_indented:
				append(&skip, [2]int{s, e})
			}
		}
	}
	for f in fences {
		if f.info_hi > f.info_lo {
			paint_range(sx.hl[:], lo, hi, f.info_lo, f.info_hi, .Type)
		}
		if f.info_hi > f.info_lo && f.code_hi > f.code_lo {
			info := strings.trim_space(source_slice(b, f.info_lo, min(f.info_hi - f.info_lo, 256), scratch))
			if lang := md_code_language(info); lang != nil && lang.name != "markdown" {
				paint_range(sx.hl[:], lo, hi, f.code_lo, f.code_hi, .Plain)
				highlight_subrange(lang, b, f.code_lo, f.code_hi, lo, hi, sx.hl[:], scratch, &sub_parser, &sub_cursor, deadline)
			}
		}
	}

	// 3. Inline Markdown on visible bytes (outside frontmatter and code blocks):
	//    <!-- comments -->, `code`, [label](url), <https://...>, **bold**, __bold__
	//    Bounded to O(n) even on pathological lines of unclosed delimiters, skipping
	//    lines over MD_INLINE_LINE_MAX and checking deadline between lines.
	vis := source_slice(b, lo, hi - lo, scratch)
	n := len(vis)
	no_comment_until := -1
	line_start := 0
	line_end := -1
	line_checked := false
	no_star_line := false
	no_under_line := false
	no_tick1_line := false
	last_link_mid := -2 // -2 = not computed for current line, -1 = none
	i := 0
	for i < n {
		if end, skipped := md_in_skip(lo + i, skip[:]); skipped {
			i = min(end - lo, n)
			line_checked = false
			continue
		}
		if !line_checked || i > line_end {
			if time.tick_diff(deadline, time.tick_now()) > 0 do break
			line_start = i
			le := strings.index_byte(vis[i:], '\n')
			line_end = le < 0 ? n : i + le
			line_checked = true
			no_star_line = false
			no_under_line = false
			no_tick1_line = false
			last_link_mid = -2
			if line_end - line_start > MD_INLINE_LINE_MAX {
				i = line_end + 1
				line_checked = false
				continue
			}
		}
		c := vis[i]
		if c == '\n' {
			i += 1
			line_checked = false
			continue
		}
		if c == '\\' && i + 1 < line_end {
			i += 2
			continue
		}
		// HTML comments: <!-- ... -->
		if c == '<' && i >= no_comment_until && i + 4 <= n && vis[i:i + 4] == "<!--" {
			k := i + 4
			found := -1
			for k + 3 <= n {
				if _, sk := md_in_skip(lo + k, skip[:]); sk do break
				if vis[k:k + 3] == "-->" {
					found = k + 3
					break
				}
				k += 1
			}
			if found > i {
				for p in i ..< found do sx.hl[p] = .Comment
				i = found
				if i > line_end do line_checked = false
				continue
			}
			no_comment_until = max(no_comment_until, k)
		}
		// Autolinks: <http://...> or <https://...>
		if c == '<' && (strings.has_prefix(vis[i + 1:line_end], "http://") || strings.has_prefix(vis[i + 1:line_end], "https://")) {
			k := i + 1
			for k < line_end && vis[k] != '>' && vis[k] != ' ' && vis[k] != '\t' do k += 1
			if k < line_end && vis[k] == '>' {
				for p in i ..= k do sx.hl[p] = .Link
				i = k + 1
				continue
			}
		}
		// Inline code: `...` (or multi-backtick ``...``) on the same line
		if c == '`' {
			j := i
			for j < line_end && vis[j] == '`' do j += 1
			ticks := j - i
			if ticks == 1 && no_tick1_line {
				i = j
				continue
			}
			k := j
			limit := ticks == 1 ? line_end : min(line_end, j + MD_LINK_SCAN_MAX)
			found := -1
			for k < limit {
				if vis[k] == '`' {
					m := k
					for m < line_end && vis[m] == '`' do m += 1
					if m - k == ticks {
						found = m
						break
					}
					k = m
					continue
				}
				k += 1
			}
			if found > j {
				for p in i ..< found do sx.hl[p] = .String
				i = found
				continue
			}
			if ticks == 1 do no_tick1_line = true
			i = j
			continue
		}
		// Links [label](url) and images ![alt](url) on the same line
		if c == '[' || (c == '!' && i + 1 < line_end && vis[i + 1] == '[') {
			if last_link_mid == -2 {
				idx := strings.last_index(vis[line_start:line_end], "](")
				last_link_mid = idx < 0 ? -1 : line_start + idx
			}
			if last_link_mid > i {
				open_b := c == '!' ? i + 1 : i
				k := open_b + 1
				b_limit := min(last_link_mid + 1, open_b + MD_LINK_SCAN_MAX)
				depth := 1
				for k < b_limit && depth > 0 {
					if vis[k] == '\\' && k + 1 < b_limit {
						k += 2
						continue
					}
					if vis[k] == '[' do depth += 1
					else if vis[k] == ']' do depth -= 1
					if depth > 0 do k += 1
				}
				if depth == 0 && k + 1 < line_end && vis[k + 1] == '(' {
					p := k + 2
					p_limit := min(line_end, p + MD_LINK_SCAN_MAX)
					pdepth := 1
					for p < p_limit && pdepth > 0 {
						if vis[p] == '\\' && p + 1 < p_limit {
							p += 2
							continue
						}
						if vis[p] == '(' do pdepth += 1
						else if vis[p] == ')' do pdepth -= 1
						if pdepth > 0 do p += 1
					}
					if pdepth == 0 && p < line_end && p > k + 2 {
						for q in i ..= p do sx.hl[q] = .Link
						i = p + 1
						continue
					}
				}
			}
		}
		// Bold: **text**
		if !no_star_line && c == '*' && i + 2 < line_end && vis[i + 1] == '*' && vis[i + 2] != '*' && vis[i + 2] != ' ' && vis[i + 2] != '\t' {
			k := i + 2
			found := -1
			for k + 1 < line_end {
				if vis[k] == '\\' && k + 1 < line_end {
					k += 2
					continue
				}
				if vis[k] == '*' && vis[k + 1] == '*' && vis[k - 1] != ' ' && vis[k - 1] != '\t' && vis[k - 1] != '*' {
					found = k + 2
					break
				}
				k += 1
			}
			if found > i + 2 {
				for q in i ..< found do sx.hl[q] = .Heading
				i = found
				continue
			}
			no_star_line = true
		}
		// Bold: __text__ (word-bounded so snake__case isn't matched)
		if !no_under_line && c == '_' && i + 2 < line_end && vis[i + 1] == '_' && (i == line_start || !md_is_word_byte(vis[i - 1])) && vis[i + 2] != '_' && vis[i + 2] != ' ' && vis[i + 2] != '\t' {
			k := i + 2
			found := -1
			for k + 1 < line_end {
				if vis[k] == '\\' && k + 1 < line_end {
					k += 2
					continue
				}
				if vis[k] == '_' && vis[k + 1] == '_' && vis[k - 1] != ' ' && vis[k - 1] != '\t' && vis[k - 1] != '_' && (k + 2 >= line_end || !md_is_word_byte(vis[k + 2])) {
					found = k + 2
					break
				}
				k += 1
			}
			if found > i + 2 {
				for q in i ..< found do sx.hl[q] = .Heading
				i = found
				continue
			}
			no_under_line = true
		}
		i += 1
	}
}

// ---- one-shot string syntax highlighting (used by diff_view.odin) ----

@(private = "file")
ts_read_str :: proc "c" (payload: rawptr, byte_index: u32, position: TS_Point, bytes_read: ^u32) -> [^]u8 {
	s := (^string)(payload)^
	idx := int(byte_index)
	if idx >= len(s) {
		bytes_read^ = 0
		return nil
	}
	bytes_read^ = u32(len(s) - idx)
	return raw_data(s[idx:])
}

@(private = "file")
capture_text_str :: proc(m: ^TS_Query_Match, id: u32, src: string) -> (string, bool) {
	for i in 0 ..< int(m.capture_count) {
		cap := m.captures[i]
		if cap.index != id do continue
		s, e := int(ts_node_start_byte(cap.node)), int(ts_node_end_byte(cap.node))
		if s < 0 || e > len(src) || e < s || e - s > 4096 do return "", false
		return src[s:e], true
	}
	return "", false
}

@(private = "file")
predicates_pass_str :: proc(l: ^Language, m: ^TS_Query_Match, src: string) -> bool {
	for &p in l.preds[m.pattern_index] {
		text, ok := capture_text_str(m, p.capture, src)
		if !ok do continue
		pass := false
		switch p.op {
		case .Eq:
			if p.other >= 0 {
				o, ook := capture_text_str(m, u32(p.other), src)
				pass = ook && o == text
			} else do pass = text == p.text
		case .Match:
			if !p.re_ok do return false
			_, pass = regex.match_and_allocate_capture(p.re, text, context.temp_allocator)
		case .Any_Of:
			for a in p.any do if a == text do pass = true
		}
		if pass == p.negate do return false
	}
	return true
}

// One-shot bounded Tree-sitter syntax highlighting for a source string (e.g. virtual diff
// streams). Skips cleanly (returns nil, false) when lang is nil, src exceeds SYNTAX_MAX_BYTES,
// budget is non-positive, or the parse exceeds budget.
syntax_highlight_string :: proc(lang: ^Language, src: string, budget := time.Duration(0), allocator := context.allocator) -> (tokens: []Syntax_Token, ok: bool) {
	b := budget
	if b == 0 do b = syntax_budget
	if lang == nil || len(src) == 0 || len(src) > SYNTAX_MAX_BYTES || b < 0 do return nil, false
	if !language_load(lang) do return nil, false
	parser := ts_parser_new()
	if parser == nil do return nil, false
	defer ts_parser_delete(parser)
	if !ts_parser_set_language(parser, lang.ts()) do return nil, false
	s_copy := src
	input := TS_Input{payload = &s_copy, read = ts_read_str}
	deadline := time.tick_add(time.tick_now(), b)
	opts := TS_Parse_Options{payload = &deadline, progress_callback = proc "c" (st: ^TS_Parse_State) -> bool {
		return time.tick_diff((^time.Tick)(st.payload)^, time.tick_now()) > 0
	}}
	tree := ts_parser_parse_with_options(parser, nil, input, opts)
	if tree == nil do return nil, false
	defer ts_tree_delete(tree)
	cursor := ts_query_cursor_new()
	if cursor == nil do return nil, false
	defer ts_query_cursor_delete(cursor)
	tokens = make([]Syntax_Token, len(src), allocator)
	ts_query_cursor_set_byte_range(cursor, 0, u32(len(src)))
	ts_query_cursor_exec(cursor, lang.query, ts_tree_root_node(tree))
	m: TS_Query_Match
	ci: u32
	steps := 0
	for ts_query_cursor_next_capture(cursor, &m, &ci) {
		steps += 1
		if steps & 0xff == 0 && time.tick_diff(deadline, time.tick_now()) > 0 {
			delete(tokens, allocator)
			return nil, false
		}
		cap := m.captures[ci]
		tok := lang.tokens[cap.index]
		if tok == .Plain do continue
		if !predicates_pass_str(lang, &m, src) do continue
		lo := clamp(int(ts_node_start_byte(cap.node)), 0, len(src))
		hi := clamp(int(ts_node_end_byte(cap.node)), lo, len(src))
		for i in lo ..< hi do tokens[i] = tok
	}
	return tokens, true
}
