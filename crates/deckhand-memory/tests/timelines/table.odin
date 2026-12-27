// See make.sh. Everything about a timeline is asked of v1's own procedures, which stand beside this.
package main

import "core:fmt"
import "core:os"
import "core:strings"
import sq "../sqlite"

main :: proc() {
	db, err := sq.open_readwrite(os.args[1])
	if err != "" do os.exit(1)
	defer sq.close(db)
	err = sq.exec(db, `BEGIN; CREATE TABLE entries(scope TEXT, seq INTEGER, text TEXT, PRIMARY KEY(scope,seq));
		CREATE TABLE blocks(scope TEXT, lo INTEGER, width INTEGER, rev INTEGER DEFAULT 0, summary TEXT, PRIMARY KEY(scope,lo,width));`)
	if err != "" do os.exit(1)
	chance: u32 = 7
	// Of each hundred blocks whose halves are ready, so many have a summary.
	for n in 0 ..= 40 {
		for ready in ([]u32{0, 60, 100}) do if ready == 0 || n > 1 do table(db, n, ready, &chance)
	}
	for n in ([]int{47, 48, 63, 64, 65, 72, 80, 95, 96, 100, 112, 127, 128, 129, 144, 160, 192, 255, 256, 300}) do table(db, n, 85, &chance)
}

table :: proc(db: ^sq.DB, n: int, ready: u32, chance: ^u32) {
	scope := fmt.tprintf("%d %d", n, ready)
	fmt.printf("%d |", n)
	for i in 0 ..< n do if !tree_exec(db, "INSERT INTO entries VALUES(?,?,?)", scope, i, "x") do os.exit(1)
	for w := 2; w <= n; w *= 2 {
		for lo := 0; lo+w <= n; lo += w {
			_, both := memory_tree_children(db, scope, lo, w, false)
			chance^ = chance^*1664525 + 1013904223
			ok := both && (chance^>>16)%100 < ready
			sql := ok ? "INSERT INTO blocks(scope,lo,width,summary) VALUES(?,?,?,'s')" : "INSERT INTO blocks(scope,lo,width) VALUES(?,?,?)"
			if !tree_exec(db, sql, scope, lo, w) do os.exit(1)
			if ok do fmt.printf(" %d+%d", lo, w)
		}
	}
	fmt.print(" |")
	lines, omitted, err := memory_tree_read_cover(db, scope)
	if err != "" || omitted != 0 do os.exit(1)
	for line in lines do fmt.printf(" %d+%d", line.lo, line.width)
	b := strings.builder_make(context.temp_allocator)
	if !memory_tree_next_nap(&b, db, scope) do os.exit(1)
	next := strings.to_string(b)
	if next == "" {
		fmt.println(" | -")
		return
	}
	number :: proc(text, name: string) -> string {
		from := strings.index(text, name)+len(name)
		return text[from:][:strings.index_byte(text[from:], ',')]
	}
	fmt.printf(" | %s+%s\n", number(next, `"lo":`), number(next, `"width":`))
}
