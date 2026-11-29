package deckhand_cli

// `deckhand mod <subcommand>`: manage supervised Lua mods (#191 items 5, 7, 8).
//
// Subcommands:
//   deckhand mod list
//   deckhand mod check
//   deckhand mod reload [ID]
//   deckhand mod propose ID --manifest FILE --lua FILE [--why TEXT]
//   deckhand mod approve ID
//   deckhand mod disable ID | --all
//   deckhand mod revert ID
//   deckhand mod pause

import "core:fmt"
import "core:os"
import "core:strings"

MOD_USAGE :: `Usage:
  deckhand mod list
  deckhand mod check
  deckhand mod reload [ID]
  deckhand mod propose ID --manifest FILE --lua FILE [--why TEXT]
  deckhand mod approve ID
  deckhand mod disable ID | --all
  deckhand mod revert ID
  deckhand mod pause`

@(private = "file")
mod_cli_err :: proc(c: ^Ctx, msg: string, code: int) -> int {
	w := jw_begin()
	jw_bool(&w, "ok", false)
	jw_str(&w, "error", msg)
	println_out(c, jw_end(&w))
	return code
}

@(private = "file")
mod_call_cmd :: proc(c: ^Ctx, cmd_json: string) -> int {
	t, terr := transport(c)
	if terr != "" do return mod_cli_err(c, terr, 1)
	res, err := t.call(t, cmd_json, 15_000)
	if err != "" do return mod_cli_err(c, err, 1)
	println_out(c, json_text(res))
	return is_true(res, "ok") ? 0 : 1
}

run_mod :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		println_out(c, MOD_USAGE)
		return len(args) == 0 ? 2 : 0
	}
	sub := args[0]
	rest := args[1:]

	switch sub {
	case "list":
		return mod_call_cmd(c, `{"type":"mod_list"}`)
	case "check":
		return mod_call_cmd(c, `{"type":"mod_check"}`)
	case "reload":
		w := jw_begin()
		jw_str(&w, "type", "mod_reload")
		if len(rest) > 0 && rest[0] != "" do jw_str(&w, "id", rest[0])
		return mod_call_cmd(c, jw_end(&w))
	case "propose":
		if len(rest) < 1 do return mod_cli_err(c, "mod propose requires ID --manifest FILE --lua FILE", 2)
		id := rest[0]
		manifest_path, lua_path, why := "", "", ""
		for i := 1; i < len(rest); i += 1 {
			switch rest[i] {
			case "--manifest":
				if i + 1 >= len(rest) do return mod_cli_err(c, "--manifest requires a file path", 2)
				i += 1; manifest_path = rest[i]
			case "--lua":
				if i + 1 >= len(rest) do return mod_cli_err(c, "--lua requires a file path", 2)
				i += 1; lua_path = rest[i]
			case "--why":
				if i + 1 >= len(rest) do return mod_cli_err(c, "--why requires text", 2)
				i += 1; why = rest[i]
			case:
				return mod_cli_err(c, fmt.tprintf("unknown flag %q", rest[i]), 2)
			}
		}
		if manifest_path == "" || lua_path == "" {
			return mod_cli_err(c, "mod propose requires --manifest FILE and --lua FILE", 2)
		}
		mdata, merr := os.read_entire_file(manifest_path, context.allocator)
		if merr != nil do return mod_cli_err(c, fmt.tprintf("cannot read %s", manifest_path), 2)
		ldata, lerr := os.read_entire_file(lua_path, context.allocator)
		if lerr != nil do return mod_cli_err(c, fmt.tprintf("cannot read %s", lua_path), 2)
		w := jw_begin()
		jw_str(&w, "type", "mod_propose")
		jw_str(&w, "id", id)
		jw_str(&w, "manifest_toml", string(mdata))
		jw_str(&w, "init_lua", string(ldata))
		if why != "" do jw_str(&w, "why", why)
		return mod_call_cmd(c, jw_end(&w))
	case "approve":
		if len(rest) < 1 do return mod_cli_err(c, "mod approve requires ID [--hash HASH]", 2)
		w := jw_begin()
		jw_str(&w, "type", "mod_approve")
		jw_str(&w, "id", rest[0])
		if len(rest) >= 3 && rest[1] == "--hash" {
			jw_str(&w, "hash", rest[2])
		}
		return mod_call_cmd(c, jw_end(&w))
	case "disable":
		if len(rest) < 1 do return mod_cli_err(c, "mod disable requires ID or --all", 2)
		w := jw_begin()
		jw_str(&w, "type", "mod_disable")
		if rest[0] == "--all" do jw_bool(&w, "all", true)
		else do jw_str(&w, "id", rest[0])
		return mod_call_cmd(c, jw_end(&w))
	case "revert":
		if len(rest) < 1 do return mod_cli_err(c, "mod revert requires ID", 2)
		w := jw_begin()
		jw_str(&w, "type", "mod_revert")
		jw_str(&w, "id", rest[0])
		return mod_call_cmd(c, jw_end(&w))
	case "pause":
		return mod_call_cmd(c, `{"type":"restart_without_mods"}`)
	case:
		return mod_cli_err(c, fmt.tprintf("unknown mod subcommand %q", sub), 2)
	}
}
