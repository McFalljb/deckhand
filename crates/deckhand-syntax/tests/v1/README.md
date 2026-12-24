# What v1 gave

Each `NAME.sample` is a text in the language its name begins with (no usual extension, so no other tool takes
it for source). `NAME.v1` is what v1 (`src/syntax` at `v0.32.0`) gives for it: the coloured spans, then the
outline. `tests/v1.rs` compares, and lists every difference that is meant. A `.v1` file is never edited; the
program below wrote them all, run from a folder two levels below the repository's root after
`scripts/build-tree-sitter.sh`: `odin run . -- FILE...`.

```odin
package dump

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "../../src/syntax"

main :: proc() {
	for path in os.args[1:] {
		data, err := os.read_entire_file(path, context.allocator)
		if err != nil do fmt.panicf("%s: %v", path, err)
		text := string(data)
		name := filepath.base(path)
		lang := syntax.language_by_name(name[:strings.index_byte(name, '.')])
		source := syntax.snapshot(text)
		sx: syntax.Syntax
		syntax.syntax_open(&sx, lang, &source)
		scratch: [dynamic]u8
		tokens := syntax.syntax_tokens(&sx, &source, 0, len(text), &scratch)
		b := strings.builder_make()
		for i := 0; i < len(tokens); {
			k := i
			for k < len(tokens) && tokens[k] == tokens[i] do k += 1
			if tokens[i] != .Plain {
				words, _ := strings.replace_all(text[i:k], "\n", "\\n")
				fmt.sbprintf(&b, "%d..%d %v %s\n", i, k, tokens[i], words)
			}
			i = k
		}
		strings.write_string(&b, "outline\n")
		for s in syntax.editor_symbols_extract(lang, &sx, &source) {
			fmt.sbprintf(&b, "%d-%d %d %s %s\n", s.line, s.end_line, s.depth, syntax.SYMBOL_KIND_LABELS[s.kind], s.name)
		}
		syntax.syntax_close(&sx)
		out, _ := strings.replace(path, ".sample", ".v1", 1)
		if werr := os.write_entire_file(out, transmute([]u8)strings.to_string(b)); werr != nil do fmt.panicf("%s: %v", out, werr)
		free_all(context.temp_allocator)
	}
}
```
