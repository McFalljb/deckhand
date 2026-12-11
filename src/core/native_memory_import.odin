package core

// Atlas Phase 2.3: Safe read-only native Claude Code & Codex memory importer.
//
// Scans:
//   - Claude Code auto-memory: <claude_root>/projects/*/memory/*.md (e.g. ~/.claude/projects/*/memory/*.md)
//   - Codex memories:          <codex_root>/memories/*.md           (e.g. ~/.codex/memories/*.md)
//
// Security & privacy invariants:
//   - Strictly read-only on native memory directories AND on Deckhand's memory store:
//     NEVER writes to USER.md, MEMORY.md, or recall/*.md.
//   - Refuses symlinks at every directory and file hop via memory_is_symlink_path + open/openat(O_NOFOLLOW) + fstat.
//   - Strictly bounded: max 64 files, max 64 KiB/file, max 200 evidence items, 16..300 bytes per item.
//   - Every extracted bullet/paragraph passes memory_scan_write_text_opts (refusing secrets, tokens,
//     PEM keys, control/bidi Unicode, HTML comments, and prompt-injection markers).
//   - Deduplicates against existing Deckhand Loaded (USER.md, MEMORY.md) & Recall (recall/*.md)
//     lines using symmetric token Jaccard >= 0.70.
//   - Persists privacy-safe summary + bounded deduped evidence items to
//     <data_dir>/metrics/native-memory-evidence.json (0600, O_NOFOLLOW, atomic rename).

import "base:runtime"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

NATIVE_MEMORY_EVIDENCE_FILENAME :: "native-memory-evidence.json"
NATIVE_MEMORY_MAX_FILES :: 64
NATIVE_MEMORY_MAX_CLAUDE_FILES :: 48
NATIVE_MEMORY_MAX_CODEX_FILES :: 16
#assert(NATIVE_MEMORY_MAX_CLAUDE_FILES + NATIVE_MEMORY_MAX_CODEX_FILES == NATIVE_MEMORY_MAX_FILES)
NATIVE_MEMORY_MAX_FILE_BYTES :: 64 * 1024
NATIVE_MEMORY_MAX_ITEMS :: 200
NATIVE_MEMORY_ITEM_MIN_BYTES :: 16
NATIVE_MEMORY_ITEM_MAX_BYTES :: 300
NATIVE_MEMORY_DEDUP_JACCARD :: 0.70
NATIVE_MEMORY_EVIDENCE_MAX_BYTES :: 256 * 1024
NATIVE_MEMORY_MAX_DIR_ENTRIES :: 1024
NATIVE_MEMORY_BARE_TOKEN_MIN_BYTES :: 40

Native_Memory_Item :: struct {
	source:      string, // "claude" | "codex"
	file_label:  string, // privacy-safe relative label (no raw user paths)
	text:        string, // cleaned single-line item (16..300 bytes, secret/injection scanned)
	fingerprint: string, // 16-hex SHA-256 of normalized text
}

Native_Memory_Summary :: struct {
	scanned_ts:      i64,
	claude_files:    int,
	codex_files:     int,
	total_items:     int,
	new_items:       int,
	already_covered: int,
	skipped_unsafe:  int,
}

Native_Memory_Scan_Result :: struct {
	summary: Native_Memory_Summary,
	items:   [dynamic]Native_Memory_Item,
}

@(private = "file")
native_mem_mu: sync.Mutex

@(private = "file")
native_mem_gen_val: u64

@(private = "file")
native_mem_disk_reads: int

@(private = "package")
native_memory_gen :: proc() -> u64 {
	sync.lock(&native_mem_mu)
	defer sync.unlock(&native_mem_mu)
	return native_mem_gen_val
}

@(private = "package")
native_memory_reset :: proc() {
	sync.lock(&native_mem_mu)
	defer sync.unlock(&native_mem_mu)
	native_mem_gen_val += 1
	native_mem_disk_reads = 0
}

@(private = "package")
native_memory_disk_reads_for_test :: proc() -> int {
	sync.lock(&native_mem_mu)
	defer sync.unlock(&native_mem_mu)
	return native_mem_disk_reads
}

native_memory_evidence_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/%s", mdir, NATIVE_MEMORY_EVIDENCE_FILENAME, allocator = allocator)
}

@(private = "file")
native_mem_sha256_hex :: proc(s: string, n_bytes: int, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)s)
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	take := clamp(n_bytes, 1, sha2.DIGEST_SIZE_256)
	return string(hex.encode(digest[:take], allocator))
}

@(private = "file")
native_mem_sanitize_filename :: proc(name: string, allocator := context.temp_allocator) -> string {
	red := memory_redact(strings.trim_space(name), context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for r in red {
		if r < 0x20 || (r >= 0x7f && r <= 0x9f) || r == '/' || r == '\\' {
			strings.write_byte(&b, '_')
		} else {
			strings.write_rune(&b, r)
		}
	}
	clean := strings.trim_space(strings.to_string(b))
	if len(clean) > 64 do clean = cut_utf8(clean, 64)
	if clean == "" do clean = "memory.md"
	return allocator == context.temp_allocator ? clean : strings.clone(clean, allocator)
}

@(private = "file")
native_mem_tokens_to_set :: proc(toks: []string, allocator := context.temp_allocator) -> map[string]bool {
	s := make(map[string]bool, len(toks), allocator)
	for tok in toks do s[tok] = true
	return s
}

// Jaccard similarity of two token sets (shared / union); 0 when either is empty.
@(private = "package")
set_jaccard :: proc(a, b: map[string]bool) -> f64 {
	if len(a) == 0 || len(b) == 0 do return 0.0
	small, big := a, b
	if len(b) < len(a) {
		small, big = b, a
	}
	shared := 0
	for tok in small {
		if big[tok] do shared += 1
	}
	union_n := len(a) + len(b) - shared
	if union_n <= 0 do return 0.0
	return f64(shared) / f64(union_n)
}

@(private = "file")
Native_Mem_Deckhand_Line :: struct {
	norm:    string,
	tok_set: map[string]bool,
}

// Strictly read-only load of existing Deckhand Loaded (USER.md, MEMORY.md) and Recall (recall/*.md)
// entries pre-tokenized into sets for zero-allocation inner-loop Jaccard deduplication.
// NEVER creates directories or modifies memory files.
@(private = "file")
native_mem_load_deckhand_lines :: proc(allocator := context.temp_allocator) -> [dynamic]Native_Mem_Deckhand_Line {
	out := make([dynamic]Native_Mem_Deckhand_Line, 0, 32, allocator)
	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) do return out
	md := strings.trim_right(mem_dir, "/")
	recall_dir := fmt.tprintf("%s/recall", md)
	recall_ok := !memory_is_symlink_path(recall_dir) && os.is_dir(recall_dir)

	paths := [6]string{
		fmt.tprintf("%s/USER.md", md),
		fmt.tprintf("%s/MEMORY.md", md),
		recall_ok ? fmt.tprintf("%s/fact.md", recall_dir) : "",
		recall_ok ? fmt.tprintf("%s/lesson.md", recall_dir) : "",
		recall_ok ? fmt.tprintf("%s/preference.md", recall_dir) : "",
		recall_ok ? fmt.tprintf("%s/project.md", recall_dir) : "",
	}
	for abs in paths {
		if abs == "" do continue
		raw, exists, rerr := memory_read_text_nofollow(abs, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue
		for ln in strings.split_lines(raw, context.temp_allocator) {
			t := strings.trim_space(ln)
			if t == "" || strings.has_prefix(t, "#") || strings.has_prefix(t, "<!--") do continue
			if memory_line_is_superseded(t) do continue
			line_text := t
			if e, ok := memory_parse_entry_line(t); ok {
				line_text = e.text
			}
			norm := rule_normalize_line(line_text, allocator)
			if len(norm) < 8 do continue
			toks := rule_tokenize(norm, drop_stop = true, allocator = allocator)
			if len(toks) == 0 do continue
			append(&out, Native_Mem_Deckhand_Line{
				norm    = norm,
				tok_set = native_mem_tokens_to_set(toks, allocator),
			})
		}
	}
	return out
}

@(private = "file")
NATIVE_SECRET_KEY_LABELS := [?]string{
	"password",
	"passwd",
	"token",
	"api key",
	"api-key",
	"api_key",
	"apikey",
	"secret",
	"secret key",
	"private_key",
	"private key",
	"authorization",
	"credential",
	"bearer",
}

// Detects secret-key header lines even when wrapped in Markdown headings, bold/italic,
// blockquotes, inline code, or bullets (e.g. `## Token:`, `**Password:**`, `> API key:`,
// `- **api_key**:`) so the following non-empty value line is also skipped.
@(private = "file")
native_mem_ends_with_secret_header :: proc(s: string) -> bool {
	t := strings.trim_space(s)
	// Strip leading blockquote '>' and heading '#' prefixes (plus spaces).
	for len(t) > 0 && (t[0] == '>' || t[0] == '#') {
		t = strings.trim_space(t[1:])
	}
	t = native_mem_strip_bullet(t)
	t = strings.trim(t, "*_` \t")
	if t == "" || !strings.has_suffix(t, ":") do return false
	// Strip trailing ':' and any emphasis/code markers directly preceding it (e.g. `**Password**:`).
	t = strings.trim(t[:len(t) - 1], "*_` \t")
	if t == "" do return false
	low := strings.to_lower(t, context.temp_allocator)
	for lbl in NATIVE_SECRET_KEY_LABELS {
		if strings.has_suffix(low, lbl) {
			if len(low) == len(lbl) do return true
			prev := low[len(low) - len(lbl) - 1]
			is_alnum := (prev >= 'a' && prev <= 'z') || (prev >= '0' && prev <= '9')
			if !is_alnum do return true
		}
	}
	return false
}

// Detects high-entropy bare base64/hex/JWT-style token lines (>= 40 contiguous [A-Za-z0-9+/=_-]
// bytes with zero whitespace), stripping surrounding backticks/quotes and optional `export VAR=`
// wrappers so unfenced secret values are never imported as evidence.
@(private = "file")
native_mem_is_bare_secret_token :: proc(s: string) -> bool {
	t := strings.trim(strings.trim_space(s), "` \t")
	if len(t) > 7 && strings.equal_fold(t[:7], "export ") {
		rest := strings.trim_space(t[7:])
		if eq := strings.index_byte(rest, '='); eq > 0 {
			var_name := rest[:eq]
			var_ok := true
			for i in 0 ..< len(var_name) {
				c := var_name[i]
				if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_') {
					var_ok = false
					break
				}
			}
			if var_ok {
				t = strings.trim_space(rest[eq + 1:])
			}
		}
	}
	t = strings.trim(t, "`\"' \t")
	if len(t) < NATIVE_MEMORY_BARE_TOKEN_MIN_BYTES do return false
	for i in 0 ..< len(t) {
		c := t[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
			c == '+' || c == '/' || c == '=' || c == '_' || c == '-'
		if !ok do return false
	}
	return true
}

@(private = "file")
native_mem_strip_bullet :: proc(s: string) -> string {
	t := strings.trim_space(s)
	if strings.has_prefix(t, "- ") || strings.has_prefix(t, "* ") || strings.has_prefix(t, "+ ") {
		t = strings.trim_space(t[2:])
		// Also strip markdown task checkbox prefix like "[ ] " or "[x] ".
		if len(t) >= 4 && t[0] == '[' && t[2] == ']' && t[3] == ' ' {
			t = strings.trim_space(t[4:])
		}
		return t
	}
	i := 0
	for i < len(t) && t[i] >= '0' && t[i] <= '9' do i += 1
	if i > 0 && i + 1 < len(t) && (t[i] == '.' || t[i] == ')') && t[i + 1] == ' ' {
		return strings.trim_space(t[i + 2:])
	}
	return t
}

@(private = "file")
native_mem_is_hr :: proc(t: string) -> bool {
	if len(t) < 3 do return false
	ch := t[0]
	if ch != '-' && ch != '*' && ch != '_' do return false
	count := 0
	for i in 0 ..< len(t) {
		if t[i] == ch {
			count += 1
		} else if t[i] != ' ' && t[i] != '\t' {
			return false
		}
	}
	return count >= 3
}

// Reads up to NATIVE_MEMORY_MAX_FILE_BYTES from an already-opened regular file descriptor (O_NOFOLLOW).
@(private = "file")
native_mem_read_regular_fd :: proc(fd: posix.FD, allocator := context.temp_allocator) -> (text: string, ok: bool) {
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) {
		return "", false
	}
	if st.st_size <= 0 do return "", true
	want := int(min(i64(st.st_size), i64(NATIVE_MEMORY_MAX_FILE_BYTES)))
	buf := make([]u8, want, allocator)
	total := 0
	for total < want {
		n := posix.read(fd, raw_data(buf[total:]), uint(want - total))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		total += int(n)
	}
	return string(buf[:total]), true
}

@(private = "file")
Native_Mem_Scan_Ctx :: struct {
	existing:       []Native_Mem_Deckhand_Line,
	accepted_sets:  [dynamic]map[string]bool,
	accepted_norms: map[string]bool,
	res:            ^Native_Memory_Scan_Result,
	allocator:      runtime.Allocator,
}

@(private = "file")
native_mem_extract_from_markdown :: proc(ctx: ^Native_Mem_Scan_Ctx, source, file_label, raw: string) {
	if raw == "" || len(ctx.res.items) >= NATIVE_MEMORY_MAX_ITEMS do return
	lines := strings.split_lines(raw, context.temp_allocator)
	in_frontmatter := false
	in_fence := false
	in_pem := false
	in_html_comment := false
	skip_next_secret_value := false

	for ln, idx in lines {
		if len(ctx.res.items) >= NATIVE_MEMORY_MAX_ITEMS do break
		t := strings.trim_space(ln)
		if idx == 0 && t == "---" {
			in_frontmatter = true
			continue
		}
		if in_frontmatter {
			if t == "---" || t == "..." {
				in_frontmatter = false
			}
			continue
		}
		if strings.has_prefix(t, "```") || strings.has_prefix(t, "~~~") {
			in_fence = !in_fence
			continue
		}
		if in_fence do continue

		// Multi-line PEM block guard: skip from -----BEGIN through -----END (inclusive).
		up := strings.to_upper(t, context.temp_allocator)
		if in_pem {
			if strings.contains(up, "-----END") {
				in_pem = false
			}
			continue
		}
		if strings.contains(up, "-----BEGIN") {
			ctx.res.summary.skipped_unsafe += 1
			if !strings.contains(up, "-----END") {
				in_pem = true
			}
			continue
		}

		// Multi-line HTML comment guard: skip from <!-- through --> (inclusive).
		if in_html_comment {
			if strings.contains(t, "-->") {
				in_html_comment = false
			}
			continue
		}
		if strings.contains(t, "<!--") {
			ctx.res.summary.skipped_unsafe += 1
			open_ix := strings.last_index(t, "<!--")
			close_ix := strings.last_index(t, "-->")
			if close_ix < open_ix {
				in_html_comment = true
			}
			continue
		}

		if t == "" do continue

		// Skip the next non-empty line following a secret-key header (e.g. `token:\n<value>`).
		if skip_next_secret_value {
			skip_next_secret_value = false
			ctx.res.summary.skipped_unsafe += 1
			continue
		}

		// Skip 4-space / tab indented Markdown code blocks.
		if strings.has_prefix(ln, "    ") || strings.has_prefix(ln, "\t") {
			continue
		}

		// Secret-key header line (including Markdown headings/bold/quotes like "## Token:",
		// "**Password:**", "> API key:"): check BEFORE skipping headings/quotes so the
		// following non-empty value line is also skipped!
		if native_mem_ends_with_secret_header(t) {
			skip_next_secret_value = true
			ctx.res.summary.skipped_unsafe += 1
			continue
		}

		if strings.has_prefix(t, "#") || strings.has_prefix(t, ">") || strings.has_prefix(t, "|") || native_mem_is_hr(t) {
			continue
		}

		raw_item := native_mem_strip_bullet(t)
		if raw_item == "" do continue

		// High-entropy bare base64/hex token line (>= 40 contiguous token chars, zero whitespace).
		if native_mem_is_bare_secret_token(raw_item) {
			ctx.res.summary.skipped_unsafe += 1
			continue
		}

		// Security scan BEFORE truncation so secrets/injections past 300 chars are still caught & dropped.
		if scan_err := memory_scan_write_text_opts(raw_item, NATIVE_MEMORY_MAX_FILE_BYTES, allow_tabs = false); scan_err != "" {
			ctx.res.summary.skipped_unsafe += 1
			continue
		}

		clean := memory_clean_single_line(raw_item)
		if len(clean) < NATIVE_MEMORY_ITEM_MIN_BYTES do continue
		if len(clean) > NATIVE_MEMORY_ITEM_MAX_BYTES {
			clean = strings.trim_space(cut_utf8(clean, NATIVE_MEMORY_ITEM_MAX_BYTES))
		}
		if len(clean) < NATIVE_MEMORY_ITEM_MIN_BYTES do continue
		if scan_err := memory_scan_write_text_opts(clean, NATIVE_MEMORY_ITEM_MAX_BYTES, allow_tabs = false); scan_err != "" {
			ctx.res.summary.skipped_unsafe += 1
			continue
		}

		// Enforce the 200-item cap BEFORE running dedup on excess lines.
		if len(ctx.res.items) >= NATIVE_MEMORY_MAX_ITEMS do break

		norm := rule_normalize_line(clean, context.temp_allocator)
		if len(norm) < 8 do continue
		toks := rule_tokenize(norm, drop_stop = true, allocator = context.temp_allocator)
		if len(toks) == 0 do continue
		cand_set := native_mem_tokens_to_set(toks, context.temp_allocator)

		// Deduplicate against pre-tokenized Deckhand Loaded (USER.md/MEMORY.md) and Recall (recall/*.md) sets.
		covered := false
		for ex in ctx.existing {
			if norm == ex.norm || set_jaccard(cand_set, ex.tok_set) >= NATIVE_MEMORY_DEDUP_JACCARD {
				covered = true
				break
			}
		}
		if covered {
			ctx.res.summary.total_items += 1
			ctx.res.summary.already_covered += 1
			continue
		}

		// Deduplicate against already-accepted items from this scan.
		dup_self := norm in ctx.accepted_norms
		if !dup_self {
			for prev in ctx.accepted_sets {
				if set_jaccard(cand_set, prev) >= NATIVE_MEMORY_DEDUP_JACCARD {
					dup_self = true
					break
				}
			}
		}
		if dup_self do continue

		ctx.res.summary.total_items += 1
		ctx.res.summary.new_items += 1
		ctx.accepted_norms[norm] = true
		append(&ctx.accepted_sets, cand_set)
		append(&ctx.res.items, Native_Memory_Item{
			source      = strings.clone(source, ctx.allocator),
			file_label  = strings.clone(file_label, ctx.allocator),
			text        = strings.clone(clean, ctx.allocator),
			fingerprint = native_mem_sha256_hex(norm, 8, ctx.allocator),
		})
	}
}

@(private = "file")
native_mem_source_at_cap :: proc(ctx: ^Native_Mem_Scan_Ctx, source: string) -> bool {
	if source == "claude" do return ctx.res.summary.claude_files >= NATIVE_MEMORY_MAX_CLAUDE_FILES
	return ctx.res.summary.codex_files >= NATIVE_MEMORY_MAX_CODEX_FILES
}

// Reads sorted .md names from an already-opened directory fd using fdopendir and scans children
// via openat(O_NOFOLLOW) BEFORE closedir(d) so there is zero double-close and zero TOCTOU.
@(private = "file")
native_mem_scan_md_dir :: proc(
	ctx: ^Native_Mem_Scan_Ctx,
	dir_fd: posix.FD,
	source: string,
	label_prefix: string,
) {
	d := posix.fdopendir(dir_fd)
	if d == nil {
		posix.close(dir_fd)
		return
	}
	defer posix.closedir(d)

	names := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		posix.set_errno(nil)
		ent := posix.readdir(d)
		if ent == nil do break
		name := string(cstring(raw_data(ent.d_name[:])))
		if name == "." || name == ".." || strings.has_prefix(name, ".") do continue
		if !strings.has_suffix(strings.to_lower(name, context.temp_allocator), ".md") do continue
		append(&names, strings.clone(name, context.temp_allocator))
		if len(names) >= NATIVE_MEMORY_MAX_DIR_ENTRIES do break
	}
	slice.sort(names[:])

	for name in names {
		if native_mem_source_at_cap(ctx, source) do break
		cname := strings.clone_to_cstring(name, context.temp_allocator)
		ffd := posix.openat(dir_fd, cname, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
		if ffd < 0 do continue // refuses symlinks (.ELOOP) and unreadable entries
		raw, rok := native_mem_read_regular_fd(ffd, context.temp_allocator)
		posix.close(ffd)
		if !rok do continue

		if source == "claude" {
			ctx.res.summary.claude_files += 1
		} else {
			ctx.res.summary.codex_files += 1
		}
		safe_name := native_mem_sanitize_filename(name, context.temp_allocator)
		label := label_prefix != "" ? fmt.tprintf("%s/%s", label_prefix, safe_name) : fmt.tprintf("%s:%s", source, safe_name)
		native_mem_extract_from_markdown(ctx, source, label, raw)
	}
}

@(private = "file")
native_mem_scan_claude_root :: proc(ctx: ^Native_Mem_Scan_Ctx, claude_root: string) {
	if claude_root == "" || native_mem_source_at_cap(ctx, "claude") do return
	clean_root := strings.trim_right(strings.trim_space(claude_root), "/")
	if clean_root == "" || memory_is_symlink_path(clean_root) do return

	root_fd := posix.open(strings.clone_to_cstring(clean_root, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if root_fd < 0 do return
	defer posix.close(root_fd)
	rst: posix.stat_t
	if posix.fstat(root_fd, &rst) != .OK || !posix.S_ISDIR(rst.st_mode) do return

	proj_fd := posix.openat(root_fd, "projects", {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if proj_fd < 0 do return

	d := posix.fdopendir(proj_fd)
	if d == nil {
		posix.close(proj_fd)
		return
	}
	defer posix.closedir(d)

	proj_names := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		posix.set_errno(nil)
		ent := posix.readdir(d)
		if ent == nil do break
		name := string(cstring(raw_data(ent.d_name[:])))
		if name == "." || name == ".." || strings.has_prefix(name, ".") do continue
		append(&proj_names, strings.clone(name, context.temp_allocator))
		if len(proj_names) >= NATIVE_MEMORY_MAX_DIR_ENTRIES do break
	}
	slice.sort(proj_names[:])

	for pname in proj_names {
		if native_mem_source_at_cap(ctx, "claude") do break
		cpname := strings.clone_to_cstring(pname, context.temp_allocator)
		pdir_fd := posix.openat(proj_fd, cpname, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		if pdir_fd < 0 do continue // refuses symlinked project dirs
		mem_fd := posix.openat(pdir_fd, "memory", {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		posix.close(pdir_fd)
		if mem_fd < 0 do continue // refuses missing or symlinked memory dirs

		proj_hash := native_mem_sha256_hex(pname, 4, context.temp_allocator)
		prefix := fmt.tprintf("claude:%s", proj_hash)
		native_mem_scan_md_dir(ctx, mem_fd, "claude", prefix)
	}
}

@(private = "file")
native_mem_scan_codex_root :: proc(ctx: ^Native_Mem_Scan_Ctx, codex_root: string) {
	if codex_root == "" || native_mem_source_at_cap(ctx, "codex") do return
	clean_root := strings.trim_right(strings.trim_space(codex_root), "/")
	if clean_root == "" || memory_is_symlink_path(clean_root) do return

	root_fd := posix.open(strings.clone_to_cstring(clean_root, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if root_fd < 0 do return
	defer posix.close(root_fd)
	rst: posix.stat_t
	if posix.fstat(root_fd, &rst) != .OK || !posix.S_ISDIR(rst.st_mode) do return

	mem_fd := posix.openat(root_fd, "memories", {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if mem_fd < 0 do return
	native_mem_scan_md_dir(ctx, mem_fd, "codex", "")
}

@(private = "file")
native_mem_save_evidence :: proc(res: ^Native_Memory_Scan_Result) -> bool {
	mdir_raw := skills_metrics_dir(context.temp_allocator)
	if mdir_raw == "" do return false
	real_mdir, derr := memory_ensure_dir_nofollow(mdir_raw)
	if derr != "" do return false
	abs := fmt.tprintf("%s/%s", real_mdir, NATIVE_MEMORY_EVIDENCE_FILENAME)
	if memory_is_symlink_path(abs) do return false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"version":1,"scanned_ts":%d,"claude_files":%d,"codex_files":%d,"total_items":%d,"new_items":%d,"already_covered":%d,"skipped_unsafe":%d,"items":[`,
		res.summary.scanned_ts,
		res.summary.claude_files,
		res.summary.codex_files,
		res.summary.total_items,
		res.summary.new_items,
		res.summary.already_covered,
		res.summary.skipped_unsafe)
	for item, i in res.items {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"source":`); json_quote(&b, item.source)
		strings.write_string(&b, `,"file":`); json_quote(&b, item.file_label)
		strings.write_string(&b, `,"fingerprint":`); json_quote(&b, item.fingerprint)
		strings.write_string(&b, `,"text":`); json_quote(&b, item.text)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}\n")

	wok, _ := memory_write_atomic(real_mdir, abs, strings.to_string(b))
	if wok {
		sync.lock(&native_mem_mu)
		native_mem_gen_val += 1
		sync.unlock(&native_mem_mu)
	}
	return wok
}

// Read-only scan of native Claude Code (<claude_root>/projects/*/memory/*.md) and Codex
// (<codex_root>/memories/*.md) memories, deduplicated against Deckhand Loaded & Recall memory,
// and persisted to <data_dir>/metrics/native-memory-evidence.json (0600, O_NOFOLLOW, atomic).
// NEVER modifies USER.md, MEMORY.md, or recall/*.md.
native_memory_scan_and_save :: proc(
	claude_roots: []string,
	codex_root: string,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (res: Native_Memory_Scan_Result, saved: bool) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	res.summary.scanned_ts = now
	res.items = make([dynamic]Native_Memory_Item, 0, 16, allocator)

	existing := native_mem_load_deckhand_lines(context.temp_allocator)
	ctx := Native_Mem_Scan_Ctx{
		existing       = existing[:],
		accepted_sets  = make([dynamic]map[string]bool, 0, 32, context.temp_allocator),
		accepted_norms = make(map[string]bool, 32, context.temp_allocator),
		res            = &res,
		allocator      = allocator,
	}

	seen_roots := make(map[string]bool, len(claude_roots) + 1, context.temp_allocator)
	for cr in claude_roots {
		trimmed := strings.trim_right(strings.trim_space(cr), "/")
		if trimmed == "" || seen_roots[trimmed] do continue
		seen_roots[trimmed] = true
		native_mem_scan_claude_root(&ctx, trimmed)
	}
	if codex_root != "" {
		native_mem_scan_codex_root(&ctx, codex_root)
	}

	saved = native_mem_save_evidence(&res)
	return res, saved
}

// Resolves default Claude Code & Codex roots from known env vars (CLAUDE_CONFIG_DIR, CODEX_HOME,
// HOME) and runs native_memory_scan_and_save().
native_memory_scan_default :: proc(
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (res: Native_Memory_Scan_Result, saved: bool) {
	home := strings.trim_right(strings.trim_space(os.get_env("HOME", context.temp_allocator)), "/")
	claude_env := strings.trim_right(strings.trim_space(os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)), "/")
	codex_env := strings.trim_right(strings.trim_space(os.get_env("CODEX_HOME", context.temp_allocator)), "/")

	claude_roots := make([dynamic]string, 0, 4, context.temp_allocator)
	seen := make(map[string]bool, 4, context.temp_allocator)
	add_root :: proc(roots: ^[dynamic]string, seen: ^map[string]bool, d: string) {
		t := strings.trim_right(strings.trim_space(d), "/")
		if t == "" || seen^[t] do return
		seen^[t] = true
		append(roots, t)
	}
	if claude_env != "" {
		add_root(&claude_roots, &seen, claude_env)
	} else {
		for d in claude_account_dirs(.Claude) {
			add_root(&claude_roots, &seen, d)
		}
		if home != "" {
			add_root(&claude_roots, &seen, fmt.tprintf("%s/.claude", home))
		}
	}

	codex_root := codex_env
	if codex_root == "" && home != "" {
		codex_root = fmt.tprintf("%s/.codex", home)
	}

	return native_memory_scan_and_save(claude_roots[:], codex_root, now_ts, allocator)
}

@(private = "file")
native_mem_parse_int :: proc(o: json.Object, key: string) -> int {
	if v, ok := o[key].(json.Integer); ok && v >= 0 do return int(v)
	if v, ok := o[key].(json.Float); ok && v >= 0 do return int(v)
	return 0
}

@(private = "file")
native_mem_parse_i64 :: proc(o: json.Object, key: string) -> i64 {
	if v, ok := o[key].(json.Integer); ok && v >= 0 do return i64(v)
	if v, ok := o[key].(json.Float); ok && v >= 0 do return i64(v)
	return 0
}

// Strictly read-only load of the saved summary from <data_dir>/metrics/native-memory-evidence.json.
// Refuses symlinks and enforces NATIVE_MEMORY_EVIDENCE_MAX_BYTES before JSON parsing.
native_memory_load_summary :: proc() -> Native_Memory_Summary {
	sum: Native_Memory_Summary
	p := native_memory_evidence_path(context.temp_allocator)
	if p == "" || memory_is_symlink_path(p) do return sum

	sync.lock(&native_mem_mu)
	native_mem_disk_reads += 1
	sync.unlock(&native_mem_mu)

	raw, exists, rerr := memory_read_text_nofollow(p, context.temp_allocator)
	if rerr != "" || !exists || strings.trim_space(raw) == "" || len(raw) > NATIVE_MEMORY_EVIDENCE_MAX_BYTES {
		return sum
	}
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return sum
	root, ok := val.(json.Object)
	if !ok do return sum

	sum.scanned_ts = native_mem_parse_i64(root, "scanned_ts")
	sum.claude_files = native_mem_parse_int(root, "claude_files")
	sum.codex_files = native_mem_parse_int(root, "codex_files")
	sum.total_items = native_mem_parse_int(root, "total_items")
	sum.new_items = native_mem_parse_int(root, "new_items")
	sum.already_covered = native_mem_parse_int(root, "already_covered")
	sum.skipped_unsafe = native_mem_parse_int(root, "skipped_unsafe")
	return sum
}
