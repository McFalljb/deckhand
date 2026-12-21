package main

// Terminal snapshots (snapshot.odin, design §5.5 and §7.2).

import "base:runtime"
import "core:fmt"
import "core:math/rand"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import "core"
import gh "ghostty"

// ---- the corpus (a subset of S1's; the full run is tools/vt-snapshot-spike on spike/vt-snapshot);
// term_view_stream_test.odin streams it too ----

Snap_Resize :: struct {
	cols, rows: u16,
}
Snap_Event :: union {
	string,
	Snap_Resize,
}
Snap_Case :: struct {
	name:       string,
	cols, rows: u16,
	events:     []Snap_Event,
}

ESC :: "\x1b"

// Built once, outside the tests' allocators (the tests reset the temp one).
snap_corpus_cache: []Snap_Case

snap_corpus :: proc() -> []Snap_Case {
	if snap_corpus_cache == nil do snap_corpus_cache = snap_corpus_build()
	return snap_corpus_cache
}

snap_corpus_build :: proc() -> []Snap_Case {
	a := runtime.heap_allocator()
	out := make([dynamic]Snap_Case, a)
	ls, _ := os.read_entire_file("tests/vt-corpus/ls.bin", a)
	append(&out, Snap_Case{"ls-real", 120, 40, slice.clone([]Snap_Event{string(ls), "$ "}, a)})

	vim := strings.builder_make(a)
	strings.write_string(&vim, ESC + "]0;vim main.odin\x07" + ESC + "[?1049h" + ESC + "[?1h" + ESC + "=" + ESC + "[?2004h" + ESC + "[?1002h" + ESC + "[?1006h" + ESC + "[?25l")
	strings.write_string(&vim, ESC + "[H" + ESC + "[2J" + ESC + "[1;18r")
	for y in 1 ..= 18 do fmt.sbprintf(&vim, ESC + "[%d;1H" + ESC + "[38;5;244m%3d " + ESC + "[0m" + ESC + "[38;2;200;120;%dmproc" + ESC + "[0m " + ESC + "[1;3mname_%d" + ESC + "[0m", y, y, y * 8, y)
	strings.write_string(&vim, ESC + "[19;1H" + ESC + "[7m main.odin [+]" + ESC + "[K" + ESC + "[0m" + ESC + "[20;1H-- INSERT --")
	strings.write_string(&vim, ESC + "[18;1H\n\n" + ESC + "[38;5;196mscrolled" + ESC + "[0m" + ESC + "[1;1H" + ESC + "M" + "top" + ESC + "[2S" + ESC + "[1T")
	strings.write_string(&vim, ESC + "[?6h" + ESC + "[5;10Horigin" + ESC + "[?6l" + ESC + "[4 q" + ESC + "[?25h" + ESC + "[10;20H" + ESC + "7")
	append(&out, Snap_Case{"vim-alt", 80, 20, slice.clone([]Snap_Event{"$ history\r\n$ vim main.odin\r\n", strings.to_string(vim), ESC + "[12;5Htyping" + ESC + "[4hINS" + ESC + "[4l"}, a)})

	htop := strings.builder_make(a)
	state := rand.create(7)
	gen := rand.default_random_generator(&state)
	strings.write_string(&htop, ESC + "[?1049h" + ESC + "[?1000h")
	sgr := [?]string{"[1;4m", "[2;9m", "[4:3m" + ESC + "[58;2;255;0;0m", "[53;5m", "[7;8m", "[0m", "[22;24;27;28m"}
	for _ in 0 ..< 3 {
		for y in 1 ..= 24 {
			fmt.sbprintf(&htop, ESC + "[%d;1H", y)
			for x := 0; x < 70; {
				switch rand.int_max(4, gen) {
				case 0: fmt.sbprintf(&htop, ESC + "[38;5;%dm", rand.int_max(256, gen))
				case 1: fmt.sbprintf(&htop, ESC + "[48;2;%d;%d;%dm", rand.int_max(256, gen), rand.int_max(256, gen), rand.int_max(256, gen))
				case: strings.write_string(&htop, ESC); strings.write_string(&htop, sgr[rand.int_max(len(sgr), gen)])
				}
				n := 1 + rand.int_max(10, gen)
				for _ in 0 ..< n do strings.write_byte(&htop, u8('a' + rand.int_max(26, gen)))
				x += n
			}
			strings.write_string(&htop, ESC + "[K")
		}
	}
	append(&out, Snap_Case{"htop-sgr", 80, 24, slice.clone([]Snap_Event{strings.to_string(htop)}, a)})

	uni := strings.builder_make(a)
	for i in 0 ..< 20 do fmt.sbprintf(&uni, "日本語 中文 한국어 👨‍👩‍👧 🇯🇵 👍🏽 ❤️ e\u0301 " + ESC + "[3%dm%d" + ESC + "[0m\r\n", i % 8, i)
	strings.write_string(&uni, ESC + "[5;40H漢字" + ESC + "[8;39H😀😀")
	append(&out, Snap_Case{"unicode", 40, 12, slice.clone([]Snap_Event{strings.to_string(uni)}, a)})

	links := strings.builder_make(a)
	for i in 0 ..< 20 do fmt.sbprintf(&links, "see " + ESC + "]8;id=l%d;https://example.com/%d" + ESC + "\\link" + ESC + "]8;;" + ESC + "\\ " + ESC + "]8;;file:///tmp/f%d\x07" + ESC + "[4mfile" + ESC + "[24m" + ESC + "]8;;\x07\r\n", i, i, i)
	strings.write_string(&links, ESC + "]8;;https://open.example/" + ESC + "\\open")
	append(&out, Snap_Case{"osc8", 60, 12, slice.clone([]Snap_Event{strings.to_string(links)}, a)})

	append(&out, Snap_Case{"partial-esc", 60, 10, slice.clone([]Snap_Event{"hello " + ESC + "[1mbold" + ESC + "[0m\r\n", ESC + "[38;2;10", ";20;30mtrue" + ESC + "[0m ", "\xe6\x97", "\xa5 " + ESC + "]2;partial ti", "tle" + ESC + "\\" + ESC + "P", "+q544e" + ESC + "\\dcs\r\n" + ESC, "[31mred" + ESC + "[0m"}, a)})

	long := strings.builder_make(a)
	for i in 0 ..< 80 do fmt.sbprintf(&long, ESC + "[3%dmline %d " + ESC + "[0m%s\r\n", i % 8, i, strings.repeat("wrapping text ", 1 + i % 6, a))
	append(&out, Snap_Case{"resize", 60, 16, slice.clone([]Snap_Event{strings.to_string(long), Snap_Resize{90, 20}, strings.concatenate({"grown ", strings.repeat("x", 120, a), "\r\n"}, a), Snap_Resize{40, 12}, "shrunk " + ESC + "[1;1Htop", ESC + "[?1049h alt " + ESC + "[5;5Hin alt", Snap_Resize{50, 14}, "more"}, a)})

	misc := strings.builder_make(a)
	strings.write_string(&misc, "shell\r\n" + ESC + "]7;file://host/tmp/proj" + ESC + "\\" + ESC + "]4;1;rgb:12/34/56" + ESC + "\\" + ESC + "]10;rgb:ee/dd/cc" + ESC + "\\" + ESC + "]11;rgb:11/22/33" + ESC + "\\" + ESC + "]12;rgb:ff/00/ff" + ESC + "\\")
	strings.write_string(&misc, ESC + "[3g" + ESC + "[1;5H" + ESC + "H" + ESC + "[1;13H" + ESC + "H" + ESC + "[H\tA\tB\r\n" + ESC + "(0lqqk" + ESC + "(B\r\n" + ESC + ")0\x0elqk\x0f SO/SI\r\n")
	strings.write_string(&misc, ESC + "[1\"qprotected" + ESC + "[0\"q not\r\n" + ESC + "[?69h" + ESC + "[5;60s" + ESC + "[5;20r" + ESC + "[?7l" + ESC + "[6;55Hno autowrap past the margin" + ESC + "[?7h")
	strings.write_string(&misc, ESC + "[?45h" + ESC + "[?1004h" + ESC + "[?2031h" + ESC + "[>1u" + ESC + "[>4;2m" + ESC + "[20h" + ESC + "[?5h" + ESC + "[?12h")
	strings.write_string(&misc, ESC + "]133;A" + ESC + "\\$ " + ESC + "]133;B" + ESC + "\\ls" + ESC + "]133;C" + ESC + "\\")
	strings.write_string(&misc, ESC + "[1;3;38;5;208m" + ESC + "[10;8H" + ESC + "7" + ESC + "[15;30H" + ESC + "[0;48;5;22m" + ESC + "[24;80HX")
	append(&out, Snap_Case{"misc-state", 80, 24, slice.clone([]Snap_Event{strings.to_string(misc)}, a)})
	return out[:]
}

// The grid never exceeds what a snapshot may carry (round 2: a small font on
// an ultrawide display).
@(test)
term_rect_clamped :: proc(t: ^testing.T) {
	core.app_context = context
	font.cell_w, font.cell_h = 1, 1
	term := new(core.Term)
	defer free(term)
	testing.expect(t, core.term_init(term, 80, 24))
	cols, rows := term_grid_fit(10_000, 5_000) // what term_fit_rect asks the core for
	core.term_resize(term, cols, rows, font.cell_w, font.cell_h)
	testing.expect_value(t, int(term.cols), core.MAX_TERM_COLS)
	testing.expect_value(t, int(term.rows), core.MAX_TERM_ROWS)
	gt_cols: u16
	gh.terminal_get(term.gt, .Cols, &gt_cols)
	testing.expect_value(t, int(gt_cols), core.MAX_TERM_COLS)
	core.term_free(term)
}
