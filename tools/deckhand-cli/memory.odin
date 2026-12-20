package deckhand_cli

// `deckhand memory` CLI subcommands (Atlas A1 read-only SQLite FTS5 search):
//   deckhand memory search <query> [--limit N] [--kind transcript|memory|skill|timeline]
//                          [--project-id ID] [--account NAME] [--all-accounts]
//                          [--since YYYY-MM-DD] [--until YYYY-MM-DD]
//   deckhand memory open <id> [--before N] [--after N]
//   deckhand memory rebuild [--full]
//
// Prints one JSON object per call matching the rest of `deckhand`.
// Exit status: 0 ok, 1 command/transport error, 2 usage.

import "core:fmt"
import "core:strconv"
import "core:strings"

MEMORY_USAGE :: `Usage:
  deckhand memory note [--project-id ID] [--source SRC] <text...>
  deckhand memory timeline [--project-id ID] [--scope SCOPE] [--block LO-HI] [--max-lines N] [--pending-only]
  deckhand memory nap --lo N --width N --rev N [--project-id ID] [--scope SCOPE] [--source SRC] <text...>
  deckhand memory forget-block --lo N --width N [--project-id ID] [--scope SCOPE]
  deckhand memory pending-naps
  deckhand memory search <query> [--limit N] [--kind transcript|memory|skill|timeline] [--harness claude|pi|codex|copilot] [--role user|assistant|tool] [--project-id ID] [--account NAME] [--all-accounts] [--since YYYY-MM-DD] [--until YYYY-MM-DD]
  deckhand memory sessions [--harness claude|pi|codex|copilot] [--project-id ID] [--account NAME] [--all-accounts] [--model NAME] [--since YYYY-MM-DD] [--until YYYY-MM-DD] [--min-errors N] [--limit N] [--offset N]
  deckhand memory open <id> [--before N] [--after N]
  deckhand memory read-session <session_id> [--from N] [--to M] [--include-tools] [--expect-hash HASH]
  deckhand memory query <sql> [--session SESSION_ID] [--limit N] [--project-id ID] [--account NAME] [--all-accounts]
  deckhand memory describe [--project-id ID] [--account NAME] [--all-accounts]
  deckhand memory rebuild [--full]
  deckhand memory write --op add|update|supersede|archive [--tier loaded|recall] [--target user|recall] [--id ID] [--version N] [--kind fact|preference|lesson|project] [--source SRC] [--project PROJ] [--refs REFS] [--why WHY] [--locked] [--unlock] [text...]
  deckhand memory remember [--target user|recall] [--refs REFS] [--why WHY] <text...>
  deckhand memory loaded [--project-id ID]`

parse_memory_cli :: proc(args: []string) -> (name, cmd, err: string) {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		return "memory", "", MEMORY_USAGE
	}
	sub := args[0]
	rest := args[1:]
	w := jw_begin()
	switch sub {
	case "pending-naps":
		if len(rest) > 0 do return "memory pending-naps", "", "pending-naps takes no arguments"
		return "memory pending-naps", `{"type":"memory_timeline","pending_only":true}`, ""
	case "note", "timeline", "nap", "forget-block":
		name = fmt.aprintf("memory %s", sub)
		values, bools: []string
		switch sub {
		case "note": values = {"project-id", "source"}
		case "timeline": values, bools = {"project-id", "scope", "block", "max-lines"}, {"pending-only"}
		case "nap": values = {"project-id", "scope", "source", "lo", "width", "rev"}
		case "forget-block": values = {"project-id", "scope", "lo", "width"}
		}
		f, ferr := parse_flags(rest, values, bools)
		if ferr != "" do return name, "", ferr
		jw_str(&w, "type", sub == "forget-block" ? "memory_forget_block" : fmt.aprintf("memory_%s", sub))
		for key in values {
			raw, has := f.vals[key]
			if !has && key != "lo" && key != "width" && key != "rev" do continue
			v := strings.trim_space(raw)
			if v == "" do return name, "", fmt.aprintf("--%s requires a value", key)
			switch key {
			case "scope", "source", "block": jw_str(&w, key, v)
			case:
				n, ok := strconv.parse_i64_of_base(v, 10)
				if !ok || n < 0 || (key == "project-id" && n == 0) || (key == "width" && n < 2) do return name, "", fmt.aprintf("invalid --%s", key)
				jw_int(&w, key == "project-id" ? "project_id" : key == "max-lines" ? "max_lines" : key, n)
			}
		}
		if f.bools["pending-only"] do jw_bool(&w, "pending_only", true)
		if sub == "note" || sub == "nap" {
			text := strings.trim_space(strings.join(f.pos[:], " "))
			if text == "" do return name, "", "TEXT is required"
			jw_str(&w, "text", text)
		} else if len(f.pos) != 0 {
			return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		}
		return name, jw_end(&w), ""
	case "search":
		name = "memory search"
		f, ferr := parse_flags(rest, {"limit", "kind", "harness", "role", "project-id", "account", "since", "until"}, {"all-accounts"})
		if ferr != "" do return name, "", ferr
		query := strings.trim_space(strings.join(f.pos[:], " "))
		if query == "" do return name, "", "QUERY is required: `deckhand memory search <query>`"
		jw_str(&w, "type", "memory_search")
		jw_str(&w, "query", query)
		if s, ok := f.vals["limit"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 || n > 50 do return name, "", "--limit must be a whole number between 1 and 50"
			jw_int(&w, "limit", n)
		}
		if s, ok := f.vals["kind"]; ok {
			if s != "transcript" && s != "memory" && s != "skill" && s != "timeline" {
				return name, "", "--kind must be transcript, memory, skill, or timeline"
			}
			jw_str(&w, "kind", s)
		}
		if s, ok := f.vals["harness"]; ok {
			if s != "claude" && s != "pi" && s != "codex" && s != "agy" && s != "copilot" {
				return name, "", "--harness must be claude, pi, codex, agy, or copilot"
			}
			jw_str(&w, "harness", s)
		}
		if s, ok := f.vals["role"]; ok {
			if s != "user" && s != "assistant" && s != "tool" {
				return name, "", "--role must be user, assistant, or tool"
			}
			jw_str(&w, "role", s)
		}
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive project id"
			jw_int(&w, "project_id", n)
		}
		if s, ok := f.vals["account"]; ok {
			if strings.trim_space(s) == "" do return name, "", "--account cannot be empty"
			jw_str(&w, "account", strings.trim_space(s))
		}
		if f.bools["all-accounts"] {
			jw_bool(&w, "all_accounts", true)
		}
		if s, ok := f.vals["since"]; ok {
			jw_str(&w, "since", strings.trim_space(s))
		}
		if s, ok := f.vals["until"]; ok {
			jw_str(&w, "until", strings.trim_space(s))
		}
		return name, jw_end(&w), ""

	case "sessions":
		name = "memory sessions"
		f, ferr := parse_flags(rest, {"harness", "project-id", "account", "model", "since", "until", "min-errors", "limit", "offset"}, {"all-accounts"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "memory_sessions")
		if s, ok := f.vals["harness"]; ok {
			if s != "claude" && s != "pi" && s != "codex" && s != "agy" && s != "copilot" {
				return name, "", "--harness must be claude, pi, codex, agy, or copilot"
			}
			jw_str(&w, "harness", s)
		}
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive project id"
			jw_int(&w, "project_id", n)
		}
		if s, ok := f.vals["account"]; ok {
			if strings.trim_space(s) == "" do return name, "", "--account cannot be empty"
			jw_str(&w, "account", strings.trim_space(s))
		}
		if f.bools["all-accounts"] {
			jw_bool(&w, "all_accounts", true)
		}
		if s, ok := f.vals["model"]; ok {
			if strings.trim_space(s) != "" do jw_str(&w, "model", strings.trim_space(s))
		}
		if s, ok := f.vals["since"]; ok {
			jw_str(&w, "since", strings.trim_space(s))
		}
		if s, ok := f.vals["until"]; ok {
			jw_str(&w, "until", strings.trim_space(s))
		}
		if s, ok := f.vals["min-errors"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 0 || n > 100 do return name, "", "--min-errors must be a whole number between 0 and 100"
			jw_int(&w, "min_errors", n)
		}
		if s, ok := f.vals["limit"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 || n > 100 do return name, "", "--limit must be a whole number between 1 and 100"
			jw_int(&w, "limit", n)
		}
		if s, ok := f.vals["offset"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 0 do return name, "", "--offset must be a non-negative integer"
			jw_int(&w, "offset", n)
		}
		return name, jw_end(&w), ""

	case "open":
		name = "memory open"
		f, ferr := parse_flags(rest, {"before", "after"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return name, "", "ID is required: `deckhand memory open <id> [--before N] [--after N]`"
		}
		if len(f.pos) > 1 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[1])
		jw_str(&w, "type", "memory_open")
		jw_str(&w, "id", strings.trim_space(f.pos[0]))
		if s, ok := f.vals["before"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 0 || n > 50 do return name, "", "--before must be a whole number between 0 and 50"
			jw_int(&w, "before", n)
		}
		if s, ok := f.vals["after"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 0 || n > 50 do return name, "", "--after must be a whole number between 0 and 50"
			jw_int(&w, "after", n)
		}
		return name, jw_end(&w), ""

	case "read-session":
		name = "memory read-session"
		f, ferr := parse_flags(rest, {"from", "to", "expect-hash"}, {"include-tools"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return name, "", "SESSION_ID is required: `deckhand memory read-session <sess_id> [--from N] [--to M] [--include-tools]`"
		}
		if len(f.pos) > 1 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[1])
		jw_str(&w, "type", "memory_read_session")
		jw_str(&w, "session_id", strings.trim_space(f.pos[0]))
		if s, ok := f.vals["from"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 do return name, "", "--from must be a positive integer"
			jw_int(&w, "from_turn", n)
		}
		if s, ok := f.vals["to"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 do return name, "", "--to must be a positive integer"
			jw_int(&w, "to_turn", n)
		}
		if f.bools["include-tools"] {
			jw_bool(&w, "include_tools", true)
		}
		if s, ok := f.vals["expect-hash"]; ok {
			if strings.trim_space(s) != "" do jw_str(&w, "expect_hash", strings.trim_space(s))
		}
		return name, jw_end(&w), ""

	case "query":
		name = "memory query"
		f, ferr := parse_flags(rest, {"session", "limit", "project-id", "account"}, {"all-accounts"})
		if ferr != "" do return name, "", ferr
		sql := strings.trim_space(strings.join(f.pos[:], " "))
		if sql == "" do return name, "", "SQL is required: `deckhand memory query <sql> [--session ID] [--limit N] [--account NAME] [--all-accounts]`"
		jw_str(&w, "type", "memory_query")
		jw_str(&w, "sql", sql)
		if s, ok := f.vals["session"]; ok {
			sid := strings.trim_space(s)
			if sid == "" do return name, "", "--session cannot be empty"
			jw_str(&w, "session_id", sid)
		}
		if s, ok := f.vals["limit"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n < 1 || n > 100 do return name, "", "--limit must be a whole number between 1 and 100"
			jw_int(&w, "limit", n)
		}
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive project id"
			jw_int(&w, "project_id", n)
		}
		if s, ok := f.vals["account"]; ok {
			if strings.trim_space(s) == "" do return name, "", "--account cannot be empty"
			jw_str(&w, "account", strings.trim_space(s))
		}
		if f.bools["all-accounts"] {
			jw_bool(&w, "all_accounts", true)
		}
		return name, jw_end(&w), ""

	case "describe":
		name = "memory describe"
		f, ferr := parse_flags(rest, {"project-id", "account"}, {"all-accounts"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "memory_describe")
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive project id"
			jw_int(&w, "project_id", n)
		}
		if s, ok := f.vals["account"]; ok {
			if strings.trim_space(s) == "" do return name, "", "--account cannot be empty"
			jw_str(&w, "account", strings.trim_space(s))
		}
		if f.bools["all-accounts"] {
			jw_bool(&w, "all_accounts", true)
		}
		return name, jw_end(&w), ""

	case "rebuild":
		name = "memory rebuild"
		f, ferr := parse_flags(rest, nil, {"full"})
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "memory_rebuild")
		if f.bools["full"] do jw_bool(&w, "full", true)
		return name, jw_end(&w), ""

	case "write":
		name = "memory write"
		f, ferr := parse_flags(rest, {"op", "tier", "target", "id", "version", "kind", "source", "project", "refs", "why"}, {"locked", "unlock"})
		if ferr != "" do return name, "", ferr
		op := strings.trim_space(f.vals["op"])
		if op == "" do op = "add"
		if op != "add" && op != "update" && op != "supersede" && op != "archive" {
			return name, "", "--op must be add, update, supersede, or archive"
		}
		text := strings.trim_space(strings.join(f.pos[:], " "))
		if (op == "add" || op == "update" || op == "supersede") && text == "" {
			return name, "", fmt.aprintf("TEXT is required for --op %s", op)
		}
		jw_str(&w, "type", "memory_write")
		jw_str(&w, "op", op)
		if text != "" do jw_str(&w, "text", text)
		if s, ok := f.vals["tier"]; ok {
			t := strings.trim_space(s)
			if t != "loaded" && t != "recall" do return name, "", "--tier must be loaded or recall"
			jw_str(&w, "tier", t)
		}
		if s, ok := f.vals["target"]; ok {
			t := strings.trim_space(s)
			if t != "user" && t != "memory" && t != "recall" do return name, "", "--target must be user, memory, or recall"
			jw_str(&w, "target", t)
		}
		if s, ok := f.vals["id"]; ok {
			id := strings.trim_space(s)
			if id == "" do return name, "", "--id cannot be empty"
			jw_str(&w, "id", id)
		}
		if s, ok := f.vals["version"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--version must be a positive integer"
			jw_int(&w, "version", n)
		}
		if op == "update" || op == "supersede" || op == "archive" {
			if strings.trim_space(f.vals["id"]) == "" do return name, "", fmt.aprintf("--id is required for --op %s", op)
			if _, has_v := f.vals["version"]; !has_v do return name, "", fmt.aprintf("--version is required for --op %s", op)
		}
		if s, ok := f.vals["kind"]; ok {
			k := strings.trim_space(s)
			if k != "fact" && k != "preference" && k != "lesson" && k != "project" {
				return name, "", "--kind must be fact, preference, lesson, or project"
			}
			jw_str(&w, "kind", k)
		}
		if s, ok := f.vals["source"]; ok {
			src := strings.trim_space(s)
			if src == "" do return name, "", "--source cannot be empty"
			jw_str(&w, "source", src)
		}
		if s, ok := f.vals["project"]; ok {
			if strings.trim_space(s) != "" do jw_str(&w, "project", strings.trim_space(s))
		}
		if s, ok := f.vals["refs"]; ok {
			r := strings.trim_space(s)
			if r == "" do return name, "", "--refs cannot be empty"
			jw_str(&w, "refs", r)
		}
		if s, ok := f.vals["why"]; ok {
			if strings.trim_space(s) != "" do jw_str(&w, "why", strings.trim_space(s))
		}
		if f.bools["locked"] do jw_bool(&w, "locked", true)
		if f.bools["unlock"] do jw_bool(&w, "unlock", true)
		return name, jw_end(&w), ""

	case "remember":
		name = "memory remember"
		f, ferr := parse_flags(rest, {"target", "refs", "why"}, nil)
		if ferr != "" do return name, "", ferr
		text := strings.trim_space(strings.join(f.pos[:], " "))
		if text == "" do return name, "", "TEXT is required: `deckhand memory remember [--target user|recall] [--refs REFS] [--why WHY] <text>`"
		jw_str(&w, "type", "remember")
		jw_str(&w, "text", text)
		if s, ok := f.vals["target"]; ok {
			t := strings.trim_space(s)
			if t != "user" && t != "memory" && t != "recall" do return name, "", "--target must be user, memory, or recall"
			jw_str(&w, "target", t)
		}
		if s, ok := f.vals["refs"]; ok {
			r := strings.trim_space(s)
			if r == "" do return name, "", "--refs cannot be empty"
			jw_str(&w, "refs", r)
		}
		if s, ok := f.vals["why"]; ok {
			if strings.trim_space(s) != "" do jw_str(&w, "why", strings.trim_space(s))
		}
		return name, jw_end(&w), ""

	case "loaded":
		name = "memory loaded"
		f, ferr := parse_flags(rest, {"project-id"}, nil)
		if ferr != "" do return name, "", ferr
		if len(f.pos) > 0 do return name, "", fmt.aprintf("unexpected argument %q", f.pos[0])
		jw_str(&w, "type", "memory_loaded")
		if s, ok := f.vals["project-id"]; ok {
			n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !pok || n <= 0 do return name, "", "--project-id must be a positive project id"
			jw_int(&w, "project_id", n)
		}
		return name, jw_end(&w), ""

	case:
		return "memory", "", fmt.aprintf("unknown memory subcommand %q\n%s", sub, MEMORY_USAGE)
	}
}

run_memory :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, MEMORY_USAGE)
		return 0
	}
	name, cmd, uerr := parse_memory_cli(args)
	timeout_ms := DEFAULT_TIMEOUT_MS
	if name == "memory rebuild" do timeout_ms = 300_000
	else if name == "memory read-session" || name == "memory query" do timeout_ms = 60_000
	return run_core_subcommand(c, name, cmd, uerr, MEMORY_USAGE, timeout_ms)
}
