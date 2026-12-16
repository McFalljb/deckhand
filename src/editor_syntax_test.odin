package main

// Tree-sitter: every grammar's highlight query compiles, and a few spans
// come out as the expected tokens; incremental edits keep them right.

import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import "syntax"

@(test)
syntax_queries_compile :: proc(t: ^testing.T) {
	for &l in syntax.LANGUAGES {
		testing.expectf(t, language_load(&l), "%s: %s", l.name, l.error)
	}
}

// The token at the first byte of `needle` (the n-th occurrence) in src.
@(private = "file")
token_at :: proc(sx: ^Syntax, b: ^Text_Buffer, src, needle: string, nth := 0) -> Syntax_Token {
	at := -1
	from := 0
	for _ in 0 ..= nth {
		i := strings.index(src[from:], needle)
		if i < 0 do return .Plain
		at = from + i
		from = at + 1
	}
	scratch: [dynamic]u8
	defer delete(scratch)
	toks := syntax_tokens(sx, b, 0, tb_len(b), &scratch)
	if toks == nil do return .Plain
	return toks[at]
}

@(private = "file")
Case :: struct {
	needle: string,
	nth:    int,
	want:   Syntax_Token,
}

// 4e37e6e1 window syntax_tokens, recorded on the same split piece tables:
// one hex digit per byte, in LF / CRLF / lone CR order. Compare both readers
// with that independent baseline, not just with one another.
@(private = "file")
check_lang :: proc(t: ^testing.T, lang, original: string, baseline: [3]string, cases: []Case, loc := #caller_location) {
	for eol, variant in ([]string{"\n", "\r\n", "\r"}) {
		src, _ := strings.replace_all(original, "\n", eol, context.temp_allocator)
		b: Text_Buffer
		tb_init(&b, transmute([]u8)strings.clone(src[:len(src)/2]))
		tb_insert(&b, tb_len(&b), src[len(src)/2:])
		defer tb_destroy(&b)
		sx: Syntax
		syntax_open(&sx, language_by_name(lang), &b)
		defer syntax_close(&sx)
		testing.expectf(t, sx.tree != nil, "%s: no tree", lang, loc = loc)
		// The browser passes a flat snapshot, the editor a segmented piece table.
		flat := syntax.snapshot(src)
		other: Syntax
		syntax.syntax_open(&other, language_by_name(lang), &flat)
		defer syntax_close(&other)
		scratch: [dynamic]u8
		defer delete(scratch)
		want := syntax_tokens(&sx, &b, 0, len(src), &scratch)
		got := syntax.syntax_tokens(&other, &flat, 0, len(src), &scratch)
		testing.expect_value(t, string(transmute([]u8)got), string(transmute([]u8)want), loc = loc)
		digits := "0123456789abcdef"
		bytes := make([]u8, len(want), context.temp_allocator)
		for tok, i in want do bytes[i] = digits[tok]
		testing.expect_value(t, string(bytes), baseline[variant], loc = loc)
		if variant != 0 do continue
		for c in cases {
			got := token_at(&sx, &b, src, c.needle, c.nth)
			testing.expectf(t, got == c.want, "%s: %q -> %v, want %v", lang, c.needle, got, c.want, loc = loc)
		}
	}
}

@(test)
syntax_spans :: proc(t: ^testing.T) {
	check_lang(t, "c", "#include <stdio.h>\n// hi\nint main(void) { return 42; }\n",
		{"222222220333333333011111088807777088880000222222055d000", "22222222033333333300111111088807777088880000222222055d0000", "2222222203333333331111111111111111111111111111111111111"},
		{{"#include", 0, .Keyword}, {"// hi", 0, .Comment}, {"int", 0, .Type}, {"main", 0, .Function}, {"return", 0, .Keyword}, {"42", 0, .Number}})
	check_lang(t, "odin", "package main\n\nimport \"core:fmt\"\n\nmain :: proc() {\n\tfmt.println(\"hi\") // say\n\tx := 3\n}\n",
		{"22222220666600222222033333333330066660dd02222dd0d00666d2222222d3333d01111110060cc050d0", "222222206666000022222203333333333000066660dd02222dd0d000666d2222222d3333d011111100060cc0500d00", "22222220666600222222033333333330066660dd02222dd0d00666d2222222d3333d01111110060cc050d0"},
		{{"package", 0, .Keyword}, {"\"core:fmt\"", 0, .String}, {"proc", 0, .Keyword}, {"// say", 0, .Comment}, {"3", 0, .Number}})
	check_lang(t, "python", "def f(x):\n    return 'a' # c\n",
		{"22207000000000222222033301110", "2220700000000002222220333011110", "22207000000000222222033301111"},
		{{"def", 0, .Keyword}, {"f(x", 0, .Function}, {"'a'", 0, .String}, {"# c", 0, .Comment}})
	check_lang(t, "typescript", "const n: number = 1;\nfunction g(): string { return `x` }\n",
		{"2222200008888880c05d02222222207dd008888880d022222203330d0", "2222200008888880c05d002222222207dd008888880d022222203330d00", "2222200008888880c05d02222222207dd008888880d022222203330d0"},
		{{"const", 0, .Keyword}, {"number", 0, .Type}, {"g", 0, .Function}, {"`x`", 0, .String}})
	check_lang(t, "tsx", "const a = <div className=\"x\">hi</div>;\n",
		{"22222000c0dbbb0aaaaaaaaac333d00ddbbbdd0", "22222000c0dbbb0aaaaaaaaac333d00ddbbbdd00", "22222000c0dbbb0aaaaaaaaac333d00ddbbbdd0"},
		{{"div", 0, .Tag}, {"\"x\"", 0, .String}})
	check_lang(t, "json", "{\"a\": [1, true, \"s\"]}\n",
		{"0333000500666600333000", "03330005006666003330000", "0333000500666600333000"},
		{{"1", 0, .Number}, {"true", 0, .Constant}, {"\"s\"", 0, .String}})
	check_lang(t, "go", "package main\n\nfunc main() {\n\tprintln(\"x\")\n}\n",
		{"22222220000000222207777000000777777703330000", "2222222000000000222207777000000077777770333000000", "22222220000000222207777000000777777703330000"},
		{{"package", 0, .Keyword}, {"func", 0, .Keyword}, {"main", 1, .Function}, {"\"x\"", 0, .String}})
	check_lang(t, "rust", "fn main() { let s = \"x\"; }\n",
		{"2207777dd0d022200000333d0d0", "2207777dd0d022200000333d0d00", "2207777dd0d022200000333d0d0"},
		{{"fn", 0, .Keyword}, {"main", 0, .Function}, {"\"x\"", 0, .String}})
	check_lang(t, "shell", "# c\necho \"hi\" $HOME\n",
		{"11107777033330c99990", "111107777033330c999900", "11111111111111111111"},
		{{"# c", 0, .Comment}, {"\"hi\"", 0, .String}})
	check_lang(t, "yaml", "key: value # c\nn: 3\n",
		{"999d033333011109d050", "999d0333330111009d0500", "999d033333011109d050"},
		{{"key", 0, .Property}, {"# c", 0, .Comment}, {"3", 0, .Number}})
	check_lang(t, "toml", "[table]\nkey = \"v\" # c\n",
		{"d88888d09999c933391110", "d88888d009999c9333911190", "d88888d08880c008001110"},
		{{"key", 0, .Property}, {"\"v\"", 0, .String}, {"# c", 0, .Comment}})
	check_lang(t, "markdown", "# Title\n\ntext\n",
		{"d0eeeee0000000", "d0eeeee0000000000", "d0eeeee0000000"},
		{{"Title", 0, .Heading}})
	check_lang(t, "cpp", "#include <vector>\n// c\nnamespace a { class B { public: int f() { return 1; } }; }\nauto s = \"x\";\n",
		{"2222222203333333301111022222222200000222220800022222200888070000022222205d0000d0008888000c0333d0", "222222220333333330011111022222222200000222220800022222200888070000022222205d0000d00008888000c0333d00", "222222220333333331111111111111111111111111111111111111111111111111111111111111111111111111111111"},
		{{"#include", 0, .Keyword}, {"// c", 0, .Comment}, {"namespace", 0, .Keyword}, {"class", 0, .Keyword}, {"\"x\"", 0, .String}, {"1;", 0, .Number}})
	check_lang(t, "objc", "#import <Foundation/Foundation.h>\n// c\n@interface A : NSObject\n@end\nNSString *s = @\"x\";\n",
		{"22222220333333333333333333333333301111022222222220900099999999022220888888880c90c0d333d0", "222222203333333333333333333333333001111102222222222090009999999900222200888888880c90c0d333d00", "2222222033333333333333333333333331111111111111111111111111111111111111111111111111111111"},
		{{"#import", 0, .Keyword}, {"// c", 0, .Comment}, {"@interface", 0, .Keyword}, {"\"x\"", 0, .String}})
	check_lang(t, "html", "<!-- c -->\n<a href=\"x\">hi</a>\n",
		{"11111111110db0aaaa0030d00ddbd0", "111111111100db0aaaa0030d00ddbd00", "11111111110db0aaaa0030d00ddbd0"},
		{{"<!-- c", 0, .Comment}, {"a href", 0, .Tag}, {"href", 0, .Attribute}, {"x\"", 0, .String}})
	check_lang(t, "css", "/* c */\n@media screen { a { color: red; width: 2px; } }\n",
		{"1111111022222200000000d0b0d099999d0000d099999d0588d0d0d0", "11111110022222200000000d0b0d099999d0000d099999d0588d0d0d00", "1111111022222200000000d0b0d099999d0000d099999d0588d0d0d0"},
		{{"/* c", 0, .Comment}, {"@media", 0, .Keyword}, {"color", 0, .Property}, {"2px", 0, .Number}})
	check_lang(t, "lua", "-- c\nlocal function f() return \"x\" end\n",
		{"111102222202222222207dd0222222033302220", "1111002222202222222207dd02222220333022200", "111102222202222222207dd0222222033302220"},
		{{"-- c", 0, .Comment}, {"local", 0, .Keyword}, {"function", 0, .Keyword}, {"\"x\"", 0, .String}})
	check_lang(t, "zig", "// c\nconst std = @import(\"std\");\npub fn main() void {}\n",
		{"111102222208880c02222222d33333dd022202207777dd088880dd0", "1111102222208880c02222222d33333dd0022202207777dd088880dd00", "1111111111111111111111111111111111111111111111111111111"},
		{{"// c", 0, .Comment}, {"const", 0, .Keyword}, {"\"std\"", 0, .String}, {"fn", 0, .Keyword}, {"main", 0, .Function}})
	check_lang(t, "make", "# c\nifeq ($(A),1)\nall: b\n\techo \"x\"\nendif\n",
		{"111022220ddd6dd0d0666d0000000000000222220", "1111022220ddd6dd0d00666d0000000000000002222200", "11111111111111111111111111111111111111111"},
		{{"# c", 0, .Comment}, {"ifeq", 0, .Keyword}})
	check_lang(t, "dockerfile", "# c\nFROM alpine:3\nRUN echo \"x\"\n",
		{"111022220000000c002220000000000", "1111022220000000c00022200000000000", "1111111111111111111111111111111"},
		{{"# c", 0, .Comment}, {"FROM", 0, .Keyword}, {"RUN", 0, .Keyword}})
	check_lang(t, "ini", "; c\n[sec]\nkey = v\n",
		{"1111d888d09990c000", "11111d888d009990c0000", "0000d000d00000c000"},
		{{"; c", 0, .Comment}, {"sec", 0, .Type}, {"key", 0, .Property}})
}

// File names and Markdown fence names reach the new languages.
@(test)
syntax_language_names :: proc(t: ^testing.T) {
	Want :: struct {
		path, lang: string,
	}
	for w in ([]Want{
		{"a/x.cpp", "cpp"}, {"x.cc", "cpp"}, {"x.hpp", "cpp"}, {"x.h", "c"}, {"x.m", "objc"}, {"x.mm", "objc"},
		{"x.html", "html"}, {"x.htm", "html"}, {"x.css", "css"}, {"x.lua", "lua"}, {"x.zig", "zig"},
		{"Makefile", "make"}, {"GNUmakefile", "make"}, {"makefile", "make"}, {"x.mk", "make"}, {"Makefile.local", "make"},
		{"Dockerfile", "dockerfile"}, {"x.dockerfile", "dockerfile"}, {"Containerfile", "dockerfile"}, {"Dockerfile.dev", "dockerfile"},
		{"x.ini", "ini"}, {"Dockerfile.md", "markdown"},
	}) {
		l := language_for_path(w.path)
		testing.expectf(t, l != nil && l.name == w.lang, "%s -> %v, want %s", w.path, l.name if l != nil else "nil", w.lang)
	}
	for w in ([]Want{
		{"cpp", "cpp"}, {"c++", "cpp"}, {"objc", "objc"}, {"objective-c", "objc"}, {"html", "html"}, {"css", "css"},
		{"lua", "lua"}, {"zig", "zig"}, {"make", "make"}, {"makefile", "make"}, {"dockerfile", "dockerfile"}, {"ini", "ini"},
	}) {
		l := md_code_language(w.path)
		testing.expectf(t, l != nil && l.name == w.lang, "fence %s -> %v, want %s", w.path, l.name if l != nil else "nil", w.lang)
	}
}

// Edits go into the tree incrementally; a new token after an edit is seen.
@(test)
syntax_incremental :: proc(t: ^testing.T) {
	src := "int x = 1;\n"
	b: Text_Buffer
	tb_init(&b, transmute([]u8)strings.clone(src))
	defer tb_destroy(&b)
	sx: Syntax
	syntax_open(&sx, language_by_name("c"), &b)
	defer syntax_close(&sx)
	// insert a comment line at the start
	ins := "// note\n"
	tb_insert(&b, 0, ins)
	syntax_edit(&sx, 0, 0, len(ins), {0, 0}, {0, 0}, {1, 0})
	scratch: [dynamic]u8
	defer delete(scratch)
	toks := syntax_tokens(&sx, &b, 0, tb_len(&b), &scratch)
	testing.expect_value(t, toks[0], Syntax_Token.Comment)
	testing.expect_value(t, toks[len(ins)], Syntax_Token.Type) // "int"
	testing.expect(t, !sx.stale) // reparsed (a small file never defers)
}

// A 50k-line C file: first parse and an incremental reparse.
@(test)
syntax_large_parse :: proc(t: ^testing.T) {
	sb := strings.builder_make()
	for i in 0 ..< 50_000 / 5 do fmt.sbprintf(&sb, "static int f%d(int a) {{\n\t// comment %d\n\tint b = a * %d;\n\treturn b + 1;\n}}\n", i, i, i)
	b: Text_Buffer
	tb_init(&b, sb.buf[:])
	defer tb_destroy(&b)
	// CPU time (this thread's: the parse runs on it): a busy machine slows it less than wall time
	t0 := core.thread_cpu_now()
	sx: Syntax
	syntax_open(&sx, language_by_name("c"), &b)
	defer syntax_close(&sx)
	first := core.thread_cpu_since(t0)
	at := tb_line_start(&b, 25_000)
	tb_insert(&b, at, "x")
	syntax_edit(&sx, at, at, at + 1, {25_000, 0}, {25_000, 0}, {25_000, 1})
	t1 := core.thread_cpu_now()
	syntax_reparse(&sx, &b)
	again := core.thread_cpu_since(t1)
	fmt.printf("syntax: 50k-line C file parsed in %v, reparsed after one edit in %v\n", first, again)
	core.perf_expect(t, "syntax_large_parse: incremental reparse of a 50k-line C file", again, 50 * time.Millisecond)
}

// Enriched raw Markdown highlighting: YAML frontmatter (--- / ...), fenced code blocks
// via their tree-sitter language grammars, and inline code / bold / links / HTML comments.
@(test)
syntax_markdown_enriched :: proc(t: ^testing.T) {
	// The injected grammars' queries first (syntax_queries_compile tests compiling them): a
	// cold compile inside the shared injection budget on a busy machine is plain text, not wrong tokens
	for name in ([]string{"yaml", "odin", "json", "shell", "python"}) {
		l := language_by_name(name)
		testing.expectf(t, l != nil && language_load(l), "%s: %s", name, l.error if l != nil else "no such language")
	}
	// A last lone CR is content, as is the first CR in CRCRLF.
	check_lang(t, "markdown", "---\nk: v\n---\r",
		{"0000000000000", "000000000000000", "0000000000000"},
		nil)
	check_lang(t, "markdown", "---\r\r\nk: v\n---\n",
		{"000000000000000", "000000000000000000", "000000000000000"},
		nil)

	// 1. YAML frontmatter (--- ... ---) + heading + inline spans
	src := `---
name: atlas-helper
description: "Helps with tasks"
enabled: true
count: 42
# yaml note
---

# Heading

Use ` + "`editor_save`" + ` with **strong text** and __under bold__ and snake__case__id.
See [Deckhand](https://example.com/docs) or <https://example.org>.
<!-- html comment -->
`
	check_lang(t, "markdown", src,
		{"ddd09999d0333333333333099999999999d033333333333333333309999999d06666099999d0550111111111110ddd00d0eeeeeee0000003333333333333000000eeeeeeeeeeeeeee00000eeeeeeeeeeeeee00000000000000000000000000ffffffffffffffffffffffffffffffffffff0000fffffffffffffffffffff001111111111111111111110", "ddd009999d03333333333330099999999999d0333333333333333333009999999d066660099999d055001111111111100ddd0000d0eeeeeee000000003333333333333000000eeeeeeeeeeeeeee00000eeeeeeeeeeeeee000000000000000000000000000ffffffffffffffffffffffffffffffffffff0000fffffffffffffffffffff00011111111111111111111100", "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000d0eeeeeee0000003333333333333000000eeeeeeeeeeeeeee00000eeeeeeeeeeeeee00000000000000000000000000ffffffffffffffffffffffffffffffffffff0000fffffffffffffffffffff001111111111111111111110"},
		{
		{"---", 0, .Punctuation},
		{"name", 0, .Property},
		{"\"Helps with tasks\"", 0, .String},
		{"true", 0, .Constant},
		{"42", 0, .Number},
		{"# yaml note", 0, .Comment},
		{"---", 1, .Punctuation},
		{"Heading", 0, .Heading},
		{"`editor_save`", 0, .String},
		{"editor_save", 0, .String},
		{"**strong text**", 0, .Heading},
		{"strong text", 0, .Heading},
		{"__under bold__", 0, .Heading},
		{"snake__case__id", 0, .Plain},
		{"[Deckhand](https://example.com/docs)", 0, .Link},
		{"Deckhand", 0, .Link},
		{"<https://example.org>", 0, .Link},
		{"<!-- html comment -->", 0, .Comment},
	})

	// 2. YAML frontmatter closed with "..."
	src_dots := "---\ntitle: \"Guide\"\n...\n\n# Intro\n"
	check_lang(t, "markdown", src_dots,
		{"ddd099999d033333330ddd00d0eeeee0", "ddd0099999d0333333300ddd0000d0eeeee00", "dddd00000000000000000000d0eeeee0"},
		{
		{"title", 0, .Property},
		{"\"Guide\"", 0, .String},
		{"...", 0, .Punctuation},
		{"Intro", 0, .Heading},
	})

	// 3. Thematic breaks without YAML key: value are NOT treated as frontmatter
	src_hr := "---\n\nPlain paragraph\n\n---\n"
	check_lang(t, "markdown", src_hr,
		{"00000000000000000000000000", "0000000000000000000000000000000", "00000000000000000000000000"},
		{
		{"Plain", 0, .Plain},
	})

	// 4. Fenced code blocks highlighted by their language grammar (odin, json, sh, ~~~python)
	src_fences := "```odin\nmain :: proc() {\n\tx := 99 // odin comment\n}\n```\n\n" +
		"```json\n{\"key\": [123, false, \"val\"]}\n```\n\n" +
		"```sh\n# shell comment\necho \"hello\"\n```\n\n" +
		"~~~python\ndef greet(arg):\n    return 'ok'\n~~~\n"
	check_lang(t, "markdown", src_fences,
		{"ddd8888366660dd02222dd0d0060cc05501111111111111110d0ddd30ddd8888303333300055500666660033333000ddd30ddd88311111111111111107777033333330ddd30ddd888888322207777700000000000222222033330ddd3", "ddd88883366660dd02222dd0d00060cc055011111111111111100d00ddd3300ddd888833033333000555006666600333330000ddd3300ddd88331111111111111111077770333333300ddd3300ddd888888332220777770000000000002222220333300ddd33", "ddd8888366660dd02222dd0d0060cc05501111111111111110d0ddd30ddd8888303333300055500666660033333000ddd30ddd88311111111111111111111111111111ddd30ddd888888322207777700000000000222222033330ddd3"},
		{
		{"odin", 0, .Type},
		{"proc", 0, .Keyword},
		{"99", 0, .Number},
		{"// odin comment", 0, .Comment},
		{"json", 0, .Type},
		{"123", 0, .Number},
		{"false", 0, .Constant},
		{"\"val\"", 0, .String},
		{"sh", 0, .Type},
		{"# shell comment", 0, .Comment},
		{"\"hello\"", 0, .String},
		{"python", 0, .Type},
		{"def", 0, .Keyword},
		{"greet", 0, .Function},
		{"arg", 0, .Plain}, // confirms (fenced_code_block) @text.literal was cleared before injection
		{"'ok'", 0, .String},
	})

	// 5. Inline pass must NOT alter text inside fenced code blocks
	src_fence_inline := "```odin\n// **not bold** `not inline` [not link](x)\n```\n"
	check_lang(t, "markdown", src_fence_inline,
		{"ddd888831111111111111111111111111111111111111111110ddd3", "ddd88883311111111111111111111111111111111111111111100ddd33", "ddd888831111111111111111111111111111111111111111110ddd3"},
		{
		{"**not bold**", 0, .Comment},
		{"`not inline`", 0, .Comment},
		{"[not link](x)", 0, .Comment},
	})
}

// Scrolling into the middle of a fenced code block (lo past the opening ```python line)
// must still resolve info_string from the fenced_code_block node and highlight Python tokens.
@(test)
syntax_markdown_mid_fence_scroll :: proc(t: ^testing.T) {
	sb := strings.builder_make()
	defer strings.builder_destroy(&sb)
	strings.write_string(&sb, "```python\n")
	for i in 0 ..< 40 {
		fmt.sbprintf(&sb, "x_%d = %d\n", i, i)
	}
	mid_line := "def scrolled_fn(val):\n    return 'mid' # comment\n"
	mid_off := strings.builder_len(sb)
	strings.write_string(&sb, mid_line)
	strings.write_string(&sb, "```\n")
	src := strings.to_string(sb)

	b: Text_Buffer
	tb_init(&b, transmute([]u8)strings.clone(src))
	defer tb_destroy(&b)
	sx: Syntax
	syntax_open(&sx, language_by_name("markdown"), &b)
	defer syntax_close(&sx)
	testing.expect(t, sx.tree != nil, "markdown tree parsed")

	scratch: [dynamic]u8
	defer delete(scratch)
	lo := mid_off
	hi := mid_off + len(mid_line)
	toks := syntax_tokens(&sx, &b, lo, hi, &scratch)
	testing.expect(t, toks != nil && len(toks) == hi - lo, "mid-fence tokens returned")
	if toks == nil do return

	at_in_mid :: proc(mid, needle: string, toks: []Syntax_Token) -> Syntax_Token {
		idx := strings.index(mid, needle)
		if idx < 0 || idx >= len(toks) do return .Plain
		return toks[idx]
	}
	testing.expect_value(t, at_in_mid(mid_line, "def", toks), Syntax_Token.Keyword)
	testing.expect_value(t, at_in_mid(mid_line, "scrolled_fn", toks), Syntax_Token.Function)
	testing.expect_value(t, at_in_mid(mid_line, "'mid'", toks), Syntax_Token.String)
	testing.expect_value(t, at_in_mid(mid_line, "# comment", toks), Syntax_Token.Comment)
	testing.expect_value(t, at_in_mid(mid_line, "val", toks), Syntax_Token.Plain)
}

// Pathological long lines of unclosed inline delimiters ([[[[..., ****..., <!--...)
// must complete rapidly in O(n) without hanging.
@(test)
syntax_markdown_pathological_inline_fast :: proc(t: ^testing.T) {
	sb := strings.builder_make()
	defer strings.builder_destroy(&sb)
	// Several lines just under MD_INLINE_LINE_MAX (4096) AND one line well over it,
	// exercising unclosed [, unclosed **x, unclosed __x, unclosed <!--, and [[...](x).
	for _ in 0 ..< 3000 do strings.write_byte(&sb, '[')
	strings.write_string(&sb, "\n")
	for _ in 0 ..< 3000 do strings.write_byte(&sb, '[')
	strings.write_string(&sb, "](x)\n")
	for _ in 0 ..< 800 do strings.write_string(&sb, "**a ")
	strings.write_string(&sb, "\n")
	for _ in 0 ..< 800 do strings.write_string(&sb, "__a ")
	strings.write_string(&sb, "\n")
	for _ in 0 ..< 10_000 do strings.write_byte(&sb, '[')
	strings.write_string(&sb, "\n\n# After\n\n")
	for _ in 0 ..< 800 do strings.write_string(&sb, "<!--")
	strings.write_string(&sb, "\n")
	src := strings.to_string(sb)

	b: Text_Buffer
	tb_init(&b, transmute([]u8)strings.clone(src))
	defer tb_destroy(&b)
	sx: Syntax
	syntax_open(&sx, language_by_name("markdown"), &b)
	defer syntax_close(&sx)
	testing.expect(t, sx.tree != nil, "markdown tree parsed")

	scratch: [dynamic]u8
	defer delete(scratch)
	t0 := time.tick_now()
	toks := syntax_tokens(&sx, &b, 0, tb_len(&b), &scratch)
	elapsed := time.tick_since(t0)
	testing.expect(t, toks != nil, "tokens returned")
	testing.expectf(t, elapsed < 500 * time.Millisecond, "pathological inline took %v (want < 500ms)", elapsed)
	// Heading after pathological lines is still highlighted cleanly.
	after_idx := strings.index(src, "After")
	testing.expect(t, after_idx >= 0 && toks[after_idx] == .Heading, "heading after pathological lines still highlighted")
}
