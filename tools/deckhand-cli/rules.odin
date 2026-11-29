package deckhand_cli

// `deckhand curator` & `deckhand rules` CLI subcommands (Atlas A5):
//   deckhand curator report [--apply-archival]
//   deckhand rules list [--status pending|applied|rejected|pruned]
//   deckhand rules propose --kind global|project|skill_or_mod --file FILE [--project-id ID] --add LINE [--remove LINE] --evidence TEXT --friction TEXT [--baseline-rate N] [--why TEXT]
//   deckhand rules approve <proposal_id>
//   deckhand rules reject <proposal_id>
//   deckhand rules prune [--min-age-days N]
//   deckhand rules lint [--project-id ID]
//
// Prints one JSON object per call matching the rest of `deckhand`.
// Exit status: 0 ok, 1 command/transport error, 2 usage.

import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:strconv"
import "core:strings"

CURATOR_USAGE :: `Usage:
  deckhand curator report [--apply-archival]`

RULES_USAGE :: `Usage:
  deckhand rules list [--status pending|applied|rejected|pruned]
  deckhand rules propose --kind global|project|skill_or_mod --file FILE [--project-id ID] --add LINE [--remove LINE] --evidence TEXT --friction TEXT [--baseline-rate N] [--why TEXT]
  deckhand rules approve <proposal_id>
  deckhand rules reject <proposal_id>
  deckhand rules prune [--min-age-days N]
  deckhand rules lint [--project-id ID]`

@(private = "file")
split_nonempty_lines :: proc(s: string) -> []string {
	out: [dynamic]string
	for ln in strings.split_lines(s) {
		t := strings.trim_space(ln)
		if t != "" do append(&out, t)
	}
	return out[:]
}

parse_curator_cli :: proc(args: []string) -> (name, cmd, err: string) {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		return "curator", "", CURATOR_USAGE
	}
	sub := args[0]
	rest := args[1:]
	w := jw_begin()
	switch sub {
	case "report":
		name = "curator report"
		f, ferr := parse_flags(rest, nil, {"apply-archival"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "curator_report")
		if f.bools["apply-archival"] do jw_bool(&w, "apply_archival", true)
		return name, jw_end(&w), ""
	case:
		return "curator", "", fmt.aprintf("unknown curator subcommand %q\n%s", sub, CURATOR_USAGE)
	}
}

parse_rules_cli :: proc(args: []string) -> (name, cmd, err: string) {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		return "rules", "", RULES_USAGE
	}
	sub := args[0]
	rest := args[1:]
	w := jw_begin()
	switch sub {
	case "list":
		name = "rules list"
		f, ferr := parse_flags(rest, {"status"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "rule_list")
		if s, ok := f.vals["status"]; ok {
			st := strings.trim_space(s)
			if st != "pending" && st != "applied" && st != "rejected" && st != "pruned" {
				return name, "", "--status must be pending, applied, rejected, or pruned"
			}
			jw_str(&w, "status", st)
		}
		return name, jw_end(&w), ""

	case "propose":
		name = "rules propose"
		f, ferr := parse_flags(rest, {"kind", "file", "project-id", "add", "remove", "evidence", "friction", "baseline-rate", "why"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		kind := strings.trim_space(f.vals["kind"])
		if kind == "" do kind = "global"
		if kind != "global" && kind != "project" && kind != "skill_or_mod" {
			return name, "", "--kind must be global, project, or skill_or_mod"
		}
		file := strings.trim_space(f.vals["file"])
		if file == "" do return name, "", "--file is required"
		add_lines := split_nonempty_lines(f.vals["add"])
		remove_lines := split_nonempty_lines(f.vals["remove"])
		if len(add_lines) == 0 && len(remove_lines) == 0 {
			return name, "", "--add or --remove is required"
		}
		evidence := strings.trim_space(f.vals["evidence"])
		if evidence == "" do return name, "", "--evidence is required"
		friction := strings.trim_space(f.vals["friction"])
		if friction == "" do return name, "", "--friction is required"

		jw_str(&w, "type", "rule_propose")
		jw_str(&w, "target_kind", kind)
		jw_str(&w, "target_file", file)
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive integer"
			jw_int(&w, "project_id", n)
		}
		jw_strs(&w, "add_lines", add_lines)
		if len(remove_lines) > 0 do jw_strs(&w, "remove_lines", remove_lines)
		jw_str(&w, "evidence", evidence)
		jw_str(&w, "target_friction", friction)
		if s, ok := f.vals["baseline-rate"]; ok {
			v, pok := strconv.parse_f64(strings.trim_space(s))
			if !pok || math.is_nan(v) || math.is_inf(v, 0) || v < 0 {
				return name, "", "--baseline-rate must be a non-negative number"
			}
			jw_num(&w, "baseline_rate", v)
		}
		if s, ok := f.vals["why"]; ok && strings.trim_space(s) != "" do jw_str(&w, "why", strings.trim_space(s))
		return name, jw_end(&w), ""

	case "approve":
		name = "rules approve"
		if len(rest) != 1 || strings.trim_space(rest[0]) == "" {
			return name, "", "PROPOSAL_ID is required: `deckhand rules approve <proposal_id>`"
		}
		jw_str(&w, "type", "rule_approve")
		jw_str(&w, "proposal_id", strings.trim_space(rest[0]))
		return name, jw_end(&w), ""

	case "reject":
		name = "rules reject"
		if len(rest) != 1 || strings.trim_space(rest[0]) == "" {
			return name, "", "PROPOSAL_ID is required: `deckhand rules reject <proposal_id>`"
		}
		jw_str(&w, "type", "rule_approve")
		jw_str(&w, "proposal_id", strings.trim_space(rest[0]))
		jw_bool(&w, "reject", true)
		return name, jw_end(&w), ""

	case "prune":
		name = "rules prune"
		f, ferr := parse_flags(rest, {"min-age-days"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "rule_prune")
		if s, ok := f.vals["min-age-days"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 || n > 3650 do return name, "", "--min-age-days must be between 1 and 3650"
			jw_int(&w, "min_age_days", n)
		}
		return name, jw_end(&w), ""

	case "lint":
		name = "rules lint"
		f, ferr := parse_flags(rest, {"project-id"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "rule_drift_lint")
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive integer"
			jw_int(&w, "project_id", n)
		}
		return name, jw_end(&w), ""

	case:
		return "rules", "", fmt.aprintf("unknown rules subcommand %q\n%s", sub, RULES_USAGE)
	}
}

@(private = "file")
run_rules_or_curator_cmd :: proc(c: ^Ctx, name, cmd, uerr, usage: string) -> int {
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

run_curator :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, CURATOR_USAGE)
		return 0
	}
	name, cmd, uerr := parse_curator_cli(args)
	return run_rules_or_curator_cmd(c, name, cmd, uerr, CURATOR_USAGE)
}

run_rules :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, RULES_USAGE)
		return 0
	}
	name, cmd, uerr := parse_rules_cli(args)
	return run_rules_or_curator_cmd(c, name, cmd, uerr, RULES_USAGE)
}
