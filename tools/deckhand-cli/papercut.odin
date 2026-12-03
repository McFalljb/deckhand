package deckhand_cli

// `deckhand papercut` and `deckhand review` CLI subcommands (Atlas A3, #192 A3):
//   deckhand papercut --target skill|tool|deckhand --name <name> --tried ... --expected ... --actual ... [--fix ...] [--project ...] [--harness ...] [--session-id ...]
//   deckhand papercut list [--target skill|tool|deckhand] [--project ...] [--limit N]
//   deckhand review digest [--session-id ...] [--harness claude|pi|codex] [--project ...] [--transcript PATH]
//   deckhand review run [--session-id ...] [--harness claude|pi|codex] [--project ...] [--transcript PATH] [--dry-run]
//   deckhand review status
//
// Prints one JSON object per call matching the rest of `deckhand`.
// Exit status: 0 ok, 1 command/transport error, 2 usage.

import "core:encoding/json"
import "core:fmt"
import "core:strconv"
import "core:strings"

PAPERCUT_USAGE :: `Usage:
  deckhand papercut --target skill|tool|deckhand --name <name> --tried ... --expected ... --actual ... [--fix ...] [--project ...] [--harness ...] [--session-id ...]
  deckhand papercut list [--target skill|tool|deckhand] [--project ...] [--limit N]`

REVIEW_USAGE :: `Usage:
  deckhand review digest [--session-id ...] [--harness claude|pi|codex] [--project ...] [--transcript PATH]
  deckhand review run [--session-id ...] [--harness claude|pi|codex] [--project ...] [--transcript PATH] [--dry-run]
  deckhand review status`

parse_papercut_cli :: proc(args: []string) -> (name, cmd, err: string) {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		return "papercut", "", PAPERCUT_USAGE
	}
	w := jw_begin()
	if args[0] == "list" {
		name = "papercut list"
		f, ferr := parse_flags(args[1:], {"target", "project", "limit"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "papercut_list")
		if s, ok := f.vals["target"]; ok {
			t := strings.trim_space(s)
			if t != "skill" && t != "tool" && t != "deckhand" {
				return name, "", "--target must be skill, tool, or deckhand"
			}
			jw_str(&w, "target_kind", t)
		}
		if s, ok := f.vals["project"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "project", strings.trim_space(s))
		}
		if s, ok := f.vals["limit"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 || n > 500 do return name, "", "--limit must be a whole number between 1 and 500"
			jw_int(&w, "limit", n)
		}
		return name, jw_end(&w), ""
	}

	name = "papercut"
	f, ferr := parse_flags(args, {"target", "name", "tried", "expected", "actual", "fix", "project", "harness", "session-id"}, nil)
	if ferr != "" do return name, "", ferr
	if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])

	target := strings.trim_space(f.vals["target"])
	if target != "skill" && target != "tool" && target != "deckhand" {
		return name, "", "--target must be skill, tool, or deckhand"
	}
	tname := strings.trim_space(f.vals["name"])
	if tname == "" do return name, "", "--name is required"
	tried := strings.trim_space(f.vals["tried"])
	if tried == "" do return name, "", "--tried is required"
	expected := strings.trim_space(f.vals["expected"])
	if expected == "" do return name, "", "--expected is required"
	actual := strings.trim_space(f.vals["actual"])
	if actual == "" do return name, "", "--actual is required"

	jw_str(&w, "type", "papercut_report")
	jw_str(&w, "target_kind", target)
	jw_str(&w, "target_name", tname)
	jw_str(&w, "what_tried", tried)
	jw_str(&w, "expected", expected)
	jw_str(&w, "actual", actual)
	if s, ok := f.vals["fix"]; ok && strings.trim_space(s) != "" {
		jw_str(&w, "suggested_fix", strings.trim_space(s))
	}
	if s, ok := f.vals["project"]; ok && strings.trim_space(s) != "" {
		jw_str(&w, "project", strings.trim_space(s))
	}
	if s, ok := f.vals["harness"]; ok && strings.trim_space(s) != "" {
		jw_str(&w, "harness", strings.trim_space(s))
	}
	if s, ok := f.vals["session-id"]; ok && strings.trim_space(s) != "" {
		jw_str(&w, "session_id", strings.trim_space(s))
	}
	return name, jw_end(&w), ""
}

parse_review_cli :: proc(args: []string) -> (name, cmd, err: string) {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		return "review", "", REVIEW_USAGE
	}
	sub := args[0]
	rest := args[1:]
	w := jw_begin()
	switch sub {
	case "status":
		name = "review status"
		if len(rest) > 0 do return name, "", fmt.aprintf("unexpected argument %q", rest[0])
		jw_str(&w, "type", "review_digest")
		return name, jw_end(&w), ""

	case "digest":
		name = "review digest"
		f, ferr := parse_flags(rest, {"session-id", "harness", "project", "transcript"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "review_digest")
		if s, ok := f.vals["session-id"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "session_id", strings.trim_space(s))
		}
		if s, ok := f.vals["harness"]; ok {
			h := strings.trim_space(s)
			if h != "claude" && h != "pi" && h != "codex" && h != "agy" && h != "copilot" {
				return name, "", "--harness must be claude, pi, codex, agy, or copilot"
			}
			jw_str(&w, "harness", h)
		}
		if s, ok := f.vals["project"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "project", strings.trim_space(s))
		}
		if s, ok := f.vals["transcript"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "transcript_path", strings.trim_space(s))
		}
		return name, jw_end(&w), ""

	case "run":
		name = "review run"
		f, ferr := parse_flags(rest, {"session-id", "harness", "project", "transcript"}, {"dry-run"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "review_run")
		if s, ok := f.vals["session-id"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "session_id", strings.trim_space(s))
		}
		if s, ok := f.vals["harness"]; ok {
			h := strings.trim_space(s)
			if h != "claude" && h != "pi" && h != "codex" && h != "agy" && h != "copilot" {
				return name, "", "--harness must be claude, pi, codex, agy, or copilot"
			}
			jw_str(&w, "harness", h)
		}
		if s, ok := f.vals["project"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "project", strings.trim_space(s))
		}
		if s, ok := f.vals["transcript"]; ok && strings.trim_space(s) != "" {
			jw_str(&w, "transcript_path", strings.trim_space(s))
		}
		if f.bools["dry-run"] {
			jw_bool(&w, "dry_run", true)
		}
		return name, jw_end(&w), ""

	case:
		return "review", "", fmt.aprintf("unknown review subcommand %q (expected digest, run, or status)", sub)
	}
}

@(private = "file")
run_simple_core_cli :: proc(c: ^Ctx, name, cmd, uerr, usage: string) -> int {
	if uerr != "" {
		w := jw_begin()
		jw_bool(&w, "ok", false)
		jw_str(&w, "command", name)
		jw_str(&w, "error", uerr)
		jw_str(&w, "usage", usage)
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

run_papercut :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, PAPERCUT_USAGE)
		return 0
	}
	name, cmd, uerr := parse_papercut_cli(args)
	return run_simple_core_cli(c, name, cmd, uerr, PAPERCUT_USAGE)
}

run_review :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, REVIEW_USAGE)
		return 0
	}
	name, cmd, uerr := parse_review_cli(args)
	return run_simple_core_cli(c, name, cmd, uerr, REVIEW_USAGE)
}
