package deckhand_cli

// `deckhand skill` CLI subcommands (Atlas A4 shared skills, linter, graduation, usage & recall):
//   deckhand skill list [--status draft|active|stale|archived]
//   deckhand skill write --op add|update|archive --name SLUG [--description DESC] [--body BODY | --body-file PATH] [--expected-version N] [--evidence TEXT] [--locked] [--unlock] [--why WHY]
//   deckhand skill lint [FILE | --content TEXT | -]
//   deckhand skill graduate <name> [--expected-version N] [--pinned] [--why WHY]
//   deckhand skill use <name> --trigger agent|user --harness pi|claude|codex [--version N] [--cost-delta N]
//   deckhand skill recall <prompt...> [--project-id ID] [--limit N]
//
// Prints one JSON object per call matching the rest of `deckhand`.
// Exit status: 0 ok, 1 command/transport error, 2 usage.

import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:os"
import "core:strconv"
import "core:strings"

SKILL_USAGE :: `Usage:
  deckhand skill list [--status draft|active|stale|archived]
  deckhand skill write --op add|update|archive --name SLUG [--description DESC] [--body BODY | --body-file PATH] [--expected-version N] [--evidence TEXT] [--locked] [--unlock] [--why WHY]
  deckhand skill lint [FILE | --content TEXT | -]
  deckhand skill graduate <name> [--expected-version N] [--pinned] [--why WHY]
  deckhand skill use <name> --trigger agent|user --harness pi|claude|codex [--version N] [--cost-delta N]
  deckhand skill recall <prompt...> [--project-id ID] [--limit N]`

parse_skill_cli :: proc(c: ^Ctx, args: []string) -> (name, cmd, err: string) {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		return "skill", "", SKILL_USAGE
	}
	sub := args[0]
	rest := args[1:]
	w := jw_begin()
	switch sub {
	case "list":
		name = "skill list"
		f, ferr := parse_flags(rest, {"status"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "skill_list")
		if s, ok := f.vals["status"]; ok {
			st := strings.trim_space(s)
			if st != "draft" && st != "active" && st != "stale" && st != "archived" {
				return name, "", "--status must be draft, active, stale, or archived"
			}
			jw_str(&w, "status", st)
		}
		return name, jw_end(&w), ""

	case "write":
		name = "skill write"
		f, ferr := parse_flags(rest, {"op", "name", "description", "body", "body-file", "expected-version", "evidence", "why"}, {"locked", "unlock"})
		if ferr != "" do return name, "", ferr
		op := strings.trim_space(f.vals["op"])
		if op == "" do op = "add"
		if op != "add" && op != "update" && op != "archive" {
			return name, "", "--op must be add, update, or archive"
		}
		slug := strings.trim_space(f.vals["name"])
		if slug == "" && len(f.pos) > 0 do slug = strings.trim_space(f.pos[0])
		if slug == "" do return name, "", "--name SLUG is required"
		body := f.vals["body"]
		if bf, has_bf := f.vals["body-file"]; has_bf && strings.trim_space(bf) != "" {
			if body != "" do return name, "", "pass either --body or --body-file, not both"
			if strings.trim_space(bf) == "-" {
				body = c != nil && c.read_stdin != nil ? c.read_stdin() : ""
			} else {
				data, rerr := os.read_entire_file(strings.trim_space(bf), context.allocator)
				if rerr != nil do return name, "", fmt.aprintf("cannot read --body-file %q", bf)
				body = string(data)
			}
		}
		jw_str(&w, "type", "skill_write")
		jw_str(&w, "op", op)
		jw_str(&w, "name", slug)
		if s, ok := f.vals["description"]; ok && strings.trim_space(s) != "" do jw_str(&w, "description", strings.trim_space(s))
		if strings.trim_space(body) != "" do jw_str(&w, "body", body)
		if s, ok := f.vals["expected-version"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--expected-version must be a positive integer"
			jw_int(&w, "expected_version", n)
		}
		if (op == "update" || op == "archive") {
			if _, has_v := f.vals["expected-version"]; !has_v {
				return name, "", fmt.aprintf("--expected-version is required for --op %s", op)
			}
		}
		if s, ok := f.vals["evidence"]; ok && strings.trim_space(s) != "" do jw_str(&w, "evidence", strings.trim_space(s))
		if s, ok := f.vals["why"]; ok && strings.trim_space(s) != "" do jw_str(&w, "why", strings.trim_space(s))
		if f.bools["locked"] do jw_bool(&w, "locked", true)
		if f.bools["unlock"] do jw_bool(&w, "unlock", true)
		return name, jw_end(&w), ""

	case "lint":
		name = "skill lint"
		f, ferr := parse_flags(rest, {"content"}, nil)
		if ferr != "" do return name, "", ferr
		content := f.vals["content"]
		if content == "" && len(f.pos) > 0 {
			p := strings.trim_space(f.pos[0])
			if p == "-" {
				content = c != nil && c.read_stdin != nil ? c.read_stdin() : ""
			} else {
				data, rerr := os.read_entire_file(p, context.allocator)
				if rerr != nil do return name, "", fmt.aprintf("cannot read skill file %q", p)
				content = string(data)
			}
		}
		if strings.trim_space(content) == "" {
			return name, "", "provide a SKILL.md path, `-` for stdin, or --content TEXT"
		}
		jw_str(&w, "type", "skill_lint")
		jw_str(&w, "content", content)
		return name, jw_end(&w), ""

	case "graduate":
		name = "skill graduate"
		f, ferr := parse_flags(rest, {"expected-version", "why"}, {"pinned"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return name, "", "NAME is required: `deckhand skill graduate <name> [--expected-version N] [--pinned]`"
		}
		if len(f.pos) > 1 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[1])
		jw_str(&w, "type", "skill_graduate")
		jw_str(&w, "name", strings.trim_space(f.pos[0]))
		if s, ok := f.vals["expected-version"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--expected-version must be a positive integer"
			jw_int(&w, "expected_version", n)
		}
		if f.bools["pinned"] do jw_bool(&w, "pinned", true)
		if s, ok := f.vals["why"]; ok && strings.trim_space(s) != "" do jw_str(&w, "why", strings.trim_space(s))
		return name, jw_end(&w), ""

	case "use":
		name = "skill use"
		f, ferr := parse_flags(rest, {"trigger", "harness", "version", "cost-delta"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return name, "", "NAME is required: `deckhand skill use <name> --trigger agent|user --harness pi|claude|codex`"
		}
		if len(f.pos) > 1 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[1])
		trig := strings.trim_space(f.vals["trigger"])
		if trig != "agent" && trig != "user" {
			return name, "", "--trigger must be agent or user"
		}
		har := strings.trim_space(f.vals["harness"])
		if har != "pi" && har != "claude" && har != "codex" && har != "agy" && har != "copilot" {
			return name, "", "--harness must be pi, claude, codex, agy, or copilot"
		}
		jw_str(&w, "type", "skill_record_use")
		jw_str(&w, "name", strings.trim_space(f.pos[0]))
		jw_str(&w, "trigger", trig)
		jw_str(&w, "harness", har)
		if s, ok := f.vals["version"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--version must be a positive integer"
			jw_int(&w, "version", n)
		}
		if s, ok := f.vals["cost-delta"]; ok {
			x, pok := strconv.parse_f64(strings.trim_space(s))
			if !pok || math.is_nan(x) || math.is_inf(x, 0) || x < 0 {
				return name, "", "--cost-delta must be a non-negative finite number"
			}
			jw_raw(&w, "cost_delta_usd", fmt.aprintf("%.6f", x))
		}
		return name, jw_end(&w), ""

	case "recall":
		name = "skill recall"
		f, ferr := parse_flags(rest, {"project-id", "limit"}, nil)
		if ferr != "" do return name, "", ferr
		prompt := strings.trim_space(strings.join(f.pos[:], " "))
		if prompt == "" do return name, "", "PROMPT is required: `deckhand skill recall <prompt...>`"
		jw_str(&w, "type", "memory_recall")
		jw_str(&w, "prompt", prompt)
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive project id"
			jw_int(&w, "project_id", n)
		}
		if s, ok := f.vals["limit"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 || n > 5 do return name, "", "--limit must be between 1 and 5"
			jw_int(&w, "limit", n)
		}
		return name, jw_end(&w), ""

	case:
		return "skill", "", fmt.aprintf("unknown skill subcommand %q\n%s", sub, SKILL_USAGE)
	}
}

run_skill :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, SKILL_USAGE)
		return 0
	}
	name, cmd, uerr := parse_skill_cli(c, args)
	if uerr != "" {
		w := jw_begin()
		jw_bool(&w, "ok", false)
		jw_str(&w, "command", name)
		jw_str(&w, "error", uerr)
		jw_str(&w, "usage", SKILL_USAGE)
		println_out(c, jw_end(&w))
		return 2
	}
	t, terr := transport(c)
	if terr != "" {
		println_out(c, local_error(name, terr))
		return 1
	}
	result, err := t.call(t, cmd, DEFAULT_TIMEOUT_MS)
	if err != "" {
		println_out(c, local_error(name, err))
		return 1
	}
	if !is_true(result, "ok") {
		req := Req{name = name}
		println_out(c, error_out(&req, result))
		return 1
	}
	data := get_obj(result, "data")
	w := jw_begin()
	jw_bool(&w, "ok", true)
	jw_str(&w, "command", name)
	if data != nil {
		if raw, merr := json.marshal(data); merr == nil {
			jw_raw(&w, "data", string(raw))
		}
	}
	println_out(c, jw_end(&w))
	return 0
}
