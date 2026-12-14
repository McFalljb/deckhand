package main

// Unit tests for Tree-sitter document symbols (editor_symbols.odin),
// ⌘P `@` fuzzy filtering (editor_finder.odin), and ⇧⌘O "Go to symbol…"
// action enablement & jump-to-line behavior (zero memory leaks).

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// The app's window hooks until t ends, no editors, tk_window_reset with the left column open.
@(private = "file")
sym_reset :: proc(t: ^testing.T) {
	testing.cleanup(t, proc(p: rawptr) {
		core.window = (^core.Window_Hooks)(p)^
		free(p, runtime.heap_allocator())
	}, new_clone(core.window, runtime.heap_allocator()))
	core.window = window_hooks_app()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	context.allocator = tk_window_reset()
	state.layout.left_open = true
}

// sym_reset, and tk_shell_session on a new folder: returns the folder (its real path).
@(private = "file")
sym_desk :: proc(t: ^testing.T, tag: string) -> string {
	sym_reset(t)
	dir := core.tk_dir(t, tag)
	core.tk_shell_session(dir)
	return dir
}

@(private = "file")
has_symbol :: proc(syms: []Document_Symbol, name: string, kind: Symbol_Kind, line: int) -> bool {
	for s in syms {
		if s.name == name && s.kind == kind && s.line == line do return true
	}
	return false
}

@(private = "file")
extract_and_check_leaks :: proc(t: ^testing.T, lang_name, src: string, loc := #caller_location) -> []Document_Symbol {
	// Verify zero leaks on a tracked extraction pass.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	ta := mem.tracking_allocator(&track)

	b: Text_Buffer
	tb_init(&b, transmute([]u8)strings.clone(src))
	defer tb_destroy(&b)

	lang := lang_name != "" ? language_by_name(lang_name) : nil
	syms := editor_symbols_extract(lang, nil, &b, ta)
	for s in syms {
		delete(s.name, ta)
		delete(s.detail, ta)
	}
	delete(syms, ta)
	testing.expectf(t, len(track.allocation_map) == 0, "%s: symbol extraction leaked %d allocations", lang_name, len(track.allocation_map), loc = loc)

	// Return temp-allocated symbols for assertions.
	return editor_symbols_extract(lang, nil, &b, context.temp_allocator)
}

@(test)
symbols_extract_multi_language :: proc(t: ^testing.T) {
	// Odin: procs, structs, enums, unions, constants.
	odin_src := `package demo

MAX_ITEMS :: 64

Config :: struct {
	name: string,
}

Mode :: enum {
	Fast,
	Safe,
}

Value :: union {
	int,
	string,
}

run_task :: proc(c: Config) -> int {
	return MAX_ITEMS
}
`
	odin_syms := extract_and_check_leaks(t, "odin", odin_src)
	testing.expect(t, has_symbol(odin_syms, "MAX_ITEMS", .Const, 3), "odin const")
	testing.expect(t, has_symbol(odin_syms, "Config", .Struct, 5), "odin struct")
	testing.expect(t, has_symbol(odin_syms, "Mode", .Enum, 9), "odin enum")
	testing.expect(t, has_symbol(odin_syms, "Value", .Type, 14), "odin union")
	testing.expect(t, has_symbol(odin_syms, "run_task", .Fn, 19), "odin proc")

	// Python: classes, methods, top-level functions.
	py_src := `class Worker:
    def start(self):
        pass

    def stop(self):
        pass

def helper_fn(x):
    return x + 1
`
	py_syms := extract_and_check_leaks(t, "python", py_src)
	testing.expect(t, has_symbol(py_syms, "Worker", .Class, 1), "python class")
	testing.expect(t, has_symbol(py_syms, "start", .Method, 2), "python method start")
	testing.expect(t, has_symbol(py_syms, "stop", .Method, 5), "python method stop")
	testing.expect(t, has_symbol(py_syms, "helper_fn", .Fn, 8), "python top-level def")

	// TypeScript: interface, type alias, class, method, function, arrow function.
	ts_src := `export interface User {
  id: string;
}

export type UserId = string;

export class UserService {
  fetchUser(id: UserId): User | null {
    return null;
  }
}

export function createService(): UserService {
  return new UserService();
}

const formatName = (u: User) => u.id;
`
	ts_syms := extract_and_check_leaks(t, "typescript", ts_src)
	testing.expect(t, has_symbol(ts_syms, "User", .Interface, 1), "ts interface")
	testing.expect(t, has_symbol(ts_syms, "UserId", .Type, 5), "ts type alias")
	testing.expect(t, has_symbol(ts_syms, "UserService", .Class, 7), "ts class")
	testing.expect(t, has_symbol(ts_syms, "fetchUser", .Method, 8), "ts method")
	testing.expect(t, has_symbol(ts_syms, "createService", .Fn, 13), "ts function")
	testing.expect(t, has_symbol(ts_syms, "formatName", .Fn, 17), "ts arrow fn")

	// Go: struct, interface, function, method, const.
	go_src := `package srv

const Version = "1.0"

type Server struct {
	Port int
}

type Runner interface {
	Run() error
}

func NewServer() *Server {
	return &Server{}
}

func (s *Server) Start() error {
	return nil
}
`
	go_syms := extract_and_check_leaks(t, "go", go_src)
	testing.expect(t, has_symbol(go_syms, "Version", .Const, 3), "go const")
	testing.expect(t, has_symbol(go_syms, "Server", .Struct, 5), "go struct")
	testing.expect(t, has_symbol(go_syms, "Runner", .Interface, 9), "go interface")
	testing.expect(t, has_symbol(go_syms, "NewServer", .Fn, 13), "go func")
	testing.expect(t, has_symbol(go_syms, "Start", .Method, 17), "go method")

	// Rust: struct, enum, trait, impl method, top-level fn.
	rs_src := `pub struct Cache {
    cap: usize,
}

pub enum Status {
    Ok,
    Err,
}

pub trait Store {
    fn get(&self, k: &str) -> Option<String>;
}

impl Cache {
    pub fn clear(&mut self) {}
}

pub fn init_cache() {}
`
	rs_syms := extract_and_check_leaks(t, "rust", rs_src)
	testing.expect(t, has_symbol(rs_syms, "Cache", .Struct, 1), "rust struct")
	testing.expect(t, has_symbol(rs_syms, "Status", .Enum, 5), "rust enum")
	testing.expect(t, has_symbol(rs_syms, "Store", .Interface, 10), "rust trait")
	testing.expect(t, has_symbol(rs_syms, "clear", .Method, 15), "rust impl method")
	testing.expect(t, has_symbol(rs_syms, "init_cache", .Fn, 18), "rust fn")

	// Markdown: ATX headings #..######, skipping fenced code comments & YAML frontmatter.
	md_src := `---
title: Notes
---
# Overview

Some text.

` + "```bash\n# not a heading\n```" + `

## Architecture

### Deep Dive ###

###### Footnote
`
	md_syms := extract_and_check_leaks(t, "markdown", md_src)
	testing.expect_value(t, len(md_syms), 4)
	testing.expect(t, has_symbol(md_syms, "Overview", .Heading, 4), "md h1")
	testing.expect(t, has_symbol(md_syms, "Architecture", .Heading, 12), "md h2")
	testing.expect(t, has_symbol(md_syms, "Deep Dive", .Heading, 14), "md h3 with closing hashes")
	testing.expect(t, has_symbol(md_syms, "Footnote", .Heading, 16), "md h6")

	// Shell function, C/C++ declarations, JSON top-level keys & unsupported plain text.
	sh_syms := extract_and_check_leaks(t, "shell", "deploy_app() {\n  echo hi\n}\n")
	testing.expect(t, has_symbol(sh_syms, "deploy_app", .Fn, 1), "shell function")

	cpp_src := `namespace engine {
struct Point {
    int x;
};
class Renderer {
public:
    void draw() {}
};
}
int main(void) { return 0; }
`
	cpp_syms := extract_and_check_leaks(t, "cpp", cpp_src)
	testing.expect(t, has_symbol(cpp_syms, "engine", .Module, 1), "cpp namespace")
	testing.expect(t, has_symbol(cpp_syms, "Point", .Struct, 2), "cpp struct")
	testing.expect(t, has_symbol(cpp_syms, "Renderer", .Class, 5), "cpp class")
	testing.expect(t, has_symbol(cpp_syms, "draw", .Method, 7), "cpp method")
	testing.expect(t, has_symbol(cpp_syms, "main", .Fn, 10), "cpp fn")

	json_syms := extract_and_check_leaks(t, "json", "{\n  \"name\": \"deckhand\",\n  \"scripts\": {\n    \"test\": \"ok\"\n  }\n}\n")
	testing.expect(t, has_symbol(json_syms, "name", .Key, 2), "json top-level key name")
	testing.expect(t, has_symbol(json_syms, "scripts", .Key, 3), "json top-level key scripts")
	testing.expect_value(t, len(json_syms), 2)

	plain_syms := extract_and_check_leaks(t, "", "just some plain text\nno grammar here\n")
	testing.expect_value(t, len(plain_syms), 0)
}

@(test)
symbols_skip_reparse_after_syntax_timeout :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	src := "package demo\n\nfoo :: proc() {}\nbar :: struct { x: int }\n"
	e := new(Editor)
	defer editor_free(e)
	e.tab_id = 9001
	e.path = strings.clone("/tmp/demo.odin")
	tb_init(&e.buf, transmute([]u8)strings.clone(src))

	// Normal parse produces symbols.
	syntax_open(&e.sx, language_by_name("odin"), &e.buf)
	testing.expect(t, !e.sx.timed_out, "normal parse does not time out")
	syms := editor_symbols(e)
	testing.expect_value(t, len(syms), 2)

	// Simulate syntax_reparse hitting syntax_budget: syntax_close zeroes parser/tree and sets timed_out.
	syntax_close(&e.sx)
	e.sx.timed_out = true
	e.gen += 1
	testing.expect_value(t, len(editor_symbols(e)), 0)
	direct := editor_symbols_extract(language_by_name("odin"), &e.sx, &e.buf, context.temp_allocator)
	testing.expect_value(t, len(direct), 0)

	// Re-opening syntax clears timed_out and restores symbol extraction.
	syntax_open(&e.sx, language_by_name("odin"), &e.buf)
	testing.expect(t, !e.sx.timed_out, "syntax_open clears timed_out")
	e.gen += 1
	testing.expect_value(t, len(editor_symbols(e)), 2)
}

@(test)
symbols_breadcrumbs_nested_code_and_markdown :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	crumb_names :: proc(crumbs: []Document_Symbol) -> string {
		sb := strings.builder_make(context.temp_allocator)
		for c, i in crumbs {
			if i > 0 do strings.write_string(&sb, " > ")
			strings.write_string(&sb, c.name)
		}
		return strings.to_string(sb)
	}

	// Python: nested class -> method + top-level function.
	py_src := `class Worker:
    def start(self):
        x = 1
        return x

    def stop(self):
        pass

def helper_fn(v):
    return v + 1
`
	py_syms := extract_and_check_leaks(t, "python", py_src)
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(py_syms, 1)), "Worker")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(py_syms, 3)), "Worker > start")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(py_syms, 7)), "Worker > stop")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(py_syms, 10)), "helper_fn")

	// TypeScript: class -> method.
	ts_src := `export class UserService {
  fetchUser(id: string): string {
    return id;
  }
}
`
	ts_syms := extract_and_check_leaks(t, "typescript", ts_src)
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(ts_syms, 3)), "UserService > fetchUser")

	// C++: namespace -> class -> method.
	cpp_src := `namespace engine {
class Renderer {
public:
    void draw() {
        int a = 1;
    }
};
}
`
	cpp_syms := extract_and_check_leaks(t, "cpp", cpp_src)
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(cpp_syms, 5)), "engine > Renderer > draw")

	// Go & Odin enclosing ranges.
	go_src := `package srv

type Server struct {
	Port int
}

func (s *Server) Start() error {
	return nil
}
`
	go_syms := extract_and_check_leaks(t, "go", go_src)
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(go_syms, 4)), "Server")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(go_syms, 8)), "Start")

	odin_src := `package demo

Config :: struct {
	x: int,
}

handle_event :: proc() {
	y := 1
}
`
	odin_syms := extract_and_check_leaks(t, "odin", odin_src)
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(odin_syms, 4)), "Config")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(odin_syms, 8)), "handle_event")

	// Markdown: nested heading sections (# -> ## -> ###, then sibling ##).
	md_src := `# Guide
intro line
## Editor
editor body
### Search
search body
## Terminal
terminal body
`
	md_syms := extract_and_check_leaks(t, "markdown", md_src)
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(md_syms, 2)), "Guide")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(md_syms, 4)), "Guide > Editor")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(md_syms, 6)), "Guide > Editor > Search")
	testing.expect_value(t, crumb_names(symbols_breadcrumbs(md_syms, 8)), "Guide > Terminal")
	// Check heading depth for outline indentation.
	testing.expect_value(t, md_syms[0].depth, 0)
	testing.expect_value(t, md_syms[1].depth, 1)
	testing.expect_value(t, md_syms[2].depth, 2)
	testing.expect_value(t, md_syms[3].depth, 1)

	// Cached stability, zero heap allocations on cursor movement, and sx.timed_out safety.
	e := new(Editor)
	defer editor_free(e)
	e.tab_id = 9099
	e.view = .File
	e.path = strings.clone("/tmp/crumbs.py")
	tb_init(&e.buf, transmute([]u8)strings.clone(py_src))
	syntax_open(&e.sx, language_by_name("python"), &e.buf)

	// Warm symbol cache once.
	_ = editor_symbols(e)
	sx_gen_before := e.sx.gen

	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	saved_alloc := context.allocator
	context.allocator = mem.tracking_allocator(&track)
	buf: [BREADCRUMBS_MAX]Document_Symbol
	for ln in 1 ..= 10 {
		_ = editor_breadcrumbs_into(e, ln, buf[:])
	}
	context.allocator = saved_alloc
	testing.expect_value(t, e.sx.gen, sx_gen_before) // zero extra Tree-sitter parses!
	testing.expectf(t, len(track.allocation_map) == 0, "cached breadcrumbs_into allocated %d heap blocks", len(track.allocation_map))

	// When sx.timed_out is true, editor_breadcrumbs returns nil safely without reparsing.
	syntax_close(&e.sx)
	e.sx.timed_out = true
	e.gen += 1
	testing.expect_value(t, len(editor_breadcrumbs(e, 3)), 0)
}

@(test)
symbols_split_pane_per_editor_cache_no_uaf_or_thrash :: proc(t: ^testing.T) {
	// Part 1: Tracking allocator verifies two editors keep independent cached symbols
	// without invalidating/freeing each other and with zero leaks or bad frees.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	ta := mem.tracking_allocator(&track)
	{
		saved_alloc := context.allocator
		context.allocator = ta
		defer context.allocator = saved_alloc

		a := new(Editor)
		defer editor_free(a)
		a.tab_id = 5001
		a.view = .File
		a.path = strings.clone("/tmp/a.odin")
		tb_init(&a.buf, transmute([]u8)strings.clone("package a\n\nalpha_fn :: proc() {}\n"))
		syntax_open(&a.sx, language_by_name("odin"), &a.buf)

		b := new(Editor)
		defer editor_free(b)
		b.tab_id = 5002
		b.view = .File
		b.path = strings.clone("/tmp/b.odin")
		tb_init(&b.buf, transmute([]u8)strings.clone("package b\n\nbeta_struct :: struct { v: int }\n"))
		syntax_open(&b.sx, language_by_name("odin"), &b.buf)

		syms_a := editor_symbols(a)
		testing.expect_value(t, len(syms_a), 1)
		testing.expect_value(t, a.sym_cache.extracts, u64(1))
		ptr_a := raw_data(syms_a[0].name)

		// Extracting symbols for editor B must NOT free or invalidate editor A's cached strings!
		syms_b := editor_symbols(b)
		testing.expect_value(t, len(syms_b), 1)
		testing.expect_value(t, b.sym_cache.extracts, u64(1))
		testing.expect_value(t, syms_a[0].name, "alpha_fn")
		testing.expect_value(t, syms_b[0].name, "beta_struct")
		testing.expect_value(t, raw_data(editor_symbols(a)[0].name), ptr_a)

		// Repeated interleaved queries stay cache-warm (zero re-extractions).
		for _ in 0 ..< 4 {
			testing.expect_value(t, editor_symbols(a)[0].name, "alpha_fn")
			testing.expect_value(t, editor_symbols(b)[0].name, "beta_struct")
		}
		testing.expect_value(t, a.sym_cache.extracts, u64(1))
		testing.expect_value(t, b.sym_cache.extracts, u64(1))
	}
	testing.expectf(t, len(track.allocation_map) == 0, "split-pane symbol cache leaked %d allocations", len(track.allocation_map))
	testing.expectf(t, len(track.bad_free_array) == 0, "split-pane symbol cache had %d bad frees", len(track.bad_free_array))

	// Part 2: Full Clay split-pane layout with two editors + Outline open in the same frame.
	context.allocator = runtime.heap_allocator()
	core.app_context = context // what the layout's callbacks run in (main.odin's init)
	defer ed_outline_close()
	if font.size == 0 {
		app.dpi = 1
		font.size = ATLAS_MIN
		font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
		if !fonts_apply(theme_font_config(theme()), 1) do return
		ui_init()
	}

	sym_reset(t)

	pa, pb := core.new_id(), core.new_id()
	split := core.new_id()
	ta_id, tb_id := core.new_id(), core.new_id()

	ed_a := new(Editor)
	ed_a.tab_id = ta_id
	ed_a.view = .File
	ed_a.path = strings.clone("/tmp/split_a.odin")
	tb_init(&ed_a.buf, transmute([]u8)strings.clone("package a\n\nsplit_alpha :: proc() {\n\tx := 1\n}\n"))
	syntax_open(&ed_a.sx, language_by_name("odin"), &ed_a.buf)
	ed_goto(ed_a, 3, 1)
	editors[ta_id] = ed_a
	defer editor_drop(ta_id)

	ed_b := new(Editor)
	ed_b.tab_id = tb_id
	ed_b.view = .File
	ed_b.path = strings.clone("/tmp/split_b.odin")
	tb_init(&ed_b.buf, transmute([]u8)strings.clone("package b\n\nsplit_beta :: proc() {\n\ty := 2\n}\n"))
	syntax_open(&ed_b.sx, language_by_name("odin"), &ed_b.buf)
	ed_goto(ed_b, 3, 1)
	editors[tb_id] = ed_b
	defer editor_drop(tb_id)

	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("s-split-sym"), cwd = strings.clone("/tmp"), title = strings.clone("Split")}
	append(&s.tabs, core.Tab{id = ta_id, kind = core.Editor_Tab{path = strings.clone(ed_a.path)}, title = strings.clone("split_a.odin"), status = .Running, pane = pa})
	append(&s.tabs, core.Tab{id = tb_id, kind = core.Editor_Tab{path = strings.clone(ed_b.path)}, title = strings.clone("split_b.odin"), status = .Running, pane = pb})
	append(&s.panes, core.Pane{id = pa, active = ta_id, slot = 0}, core.Pane{id = pb, active = tb_id, slot = 1})
	append(&s.nodes, core.Layout_Node{id = split, dir = .Right, ratio = 0.5, a = 1, b = 2, parent = -1})
	append(&s.nodes, core.Layout_Node{id = pa, leaf = true, pane = pa, parent = 0}, core.Layout_Node{id = pb, leaf = true, pane = pb, parent = 0})
	s.root = 0
	s.focused_pane = pb
	append(&s.pane_mru, pa, pb)
	s.active_tab = tb_id
	append(&state.open_sessions, s)
	state.current_session = s.id

	// Lay out both panes twice (as frame() does: the panes' rects from the layout) and open Outline
	// on the focused pane: each editor extracts ONCE.
	_ = ui_layout(1400, 800)
	ui_bridge_live_panes()
	_ = ui_layout(1400, 800)
	ui_bridge_live_panes()
	pane_a := &state.open_sessions[0].panes[0]
	pane_b := &state.open_sessions[0].panes[1]
	testing.expect(t, clay.GetElementData(pidi(pane_a, "ed_crumbs", 0)).found, "pane A breadcrumbs laid out")
	testing.expect(t, clay.GetElementData(pidi(pane_b, "ed_crumbs", 0)).found, "pane B breadcrumbs laid out")
	testing.expect_value(t, ed_a.sym_cache.extracts, u64(1))
	testing.expect_value(t, ed_b.sym_cache.extracts, u64(1))

	// Click Outline button on pane B -> Outline lays out in same frame with zero extra extractions!
	btn := clay.GetElementData(pidi(pane_b, "ed_outline_btn", 0)).boundingBox
	click := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = btn.x + btn.width / 2, mouse_y = btn.y + btn.height / 2}
	event(&click)
	core.inbox_drain()
	testing.expect(t, ed_outline.open && ed_outline.editor == ed_b, "outline opened for pane B")
	_ = ui_layout(1400, 800)
	ui_bridge_live_panes()
	testing.expect(t, clay.GetElementData(clay.ID("ed_outline")).found, "outline popover laid out")
	testing.expect_value(t, ed_a.sym_cache.extracts, u64(1))
	testing.expect_value(t, ed_b.sym_cache.extracts, u64(1))
}

@(test)
symbols_respect_syntax_deferring_during_typing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	e := new(Editor)
	defer editor_free(e)
	e.tab_id = 9102
	e.view = .File
	e.eol = "\n"
	e.path = strings.clone("/tmp/slow.odin")
	tb_init(&e.buf, transmute([]u8)strings.clone("package slow\n\nalpha :: proc() {}\n"))
	syntax_open(&e.sx, language_by_name("odin"), &e.buf)

	// Initial extraction warms the per-editor cache with "alpha".
	initial := editor_symbols(e)
	testing.expect_value(t, len(initial), 1)
	testing.expect_value(t, initial[0].name, "alpha")
	testing.expect_value(t, e.sym_cache.extracts, u64(1))

	// Simulate a slow-reparse file while typing: edit sets sx.stale = true,
	// parse_cost > SYNTAX_SLOW and edited_at = now makes syntax_deferring(&e.sx) == true.
	ed_set_cursor(e, tb_len(&e.buf), false)
	ed_insert(e, "\nbeta :: proc() {}\n")
	e.sx.parse_cost = SYNTAX_SLOW + time.Millisecond
	e.sx.edited_at = time.tick_now()
	sx_gen_before := e.sx.gen
	testing.expect(t, e.sx.stale, "edit marked syntax stale")
	testing.expect(t, syntax_deferring(&e.sx), "syntax is currently deferring")

	// Calling editor_symbols while deferring MUST return previous cached symbols
	// WITHOUT clearing sx.stale, WITHOUT calling syntax_reparse, and WITHOUT re-extracting!
	deferred := editor_symbols(e)
	testing.expect_value(t, len(deferred), 1)
	testing.expect_value(t, deferred[0].name, "alpha")
	testing.expect(t, e.sx.stale, "sx.stale remains true while deferring")
	testing.expect_value(t, e.sx.gen, sx_gen_before)
	testing.expect_value(t, e.sym_cache.extracts, u64(1))

	// Once the deferral pause expires, editor_symbols reparses and picks up "beta".
	e.sx.edited_at = time.tick_add(time.tick_now(), -(SYNTAX_IDLE + time.Millisecond))
	testing.expect(t, !syntax_deferring(&e.sx), "deferral pause ended")
	fresh := editor_symbols(e)
	testing.expect(t, !e.sx.stale, "sx.stale cleared after reparse")
	testing.expect(t, e.sx.gen > sx_gen_before, "syntax_reparse ran")
	testing.expect_value(t, e.sym_cache.extracts, u64(2))
	testing.expect_value(t, len(fresh), 2)
	testing.expect(t, has_symbol(fresh, "alpha", .Fn, 3), "alpha kept")
	testing.expect(t, has_symbol(fresh, "beta", .Fn, 5), "beta extracted after deferral")
}
