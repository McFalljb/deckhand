package core

// Machine-readable JSON Schema (draft 2020-12), result shape and concrete example for every
// wire command (issue #191 item 1). Built directly from command_codec.odin's Cmd_Info reflection
// tables and COMMAND_SPECS so schemas never drift from the parser.
//
// Security invariant: fields tagged `ui`, `-`, or `noparse` are never emitted in the public wire
// schema (matching parse_command vs parse_command_ui).

import "base:runtime"
import "core:fmt"
import "core:slice"
import "core:strconv"
import "core:strings"

JSON_SCHEMA_DRAFT :: "https://json-schema.org/draft/2020-12/schema"

// Whether `caller` may see (and send, subject to per-command checks) `s` in list_commands and describe.
caller_may_list :: proc(caller: Caller, s: Command_Spec) -> bool {
	if s.who == .Internal || !who_allows(caller.kind, s.who) do return false
	if caller.kind == .Mod do return mod_caller_allows_spec(caller, s)
	if s.type == "notify_post" do return false
	if caller.job_run != 0 && job_command_type(s.type) do return false // a job run's connection (jobs_control.odin)
	if s.who == .User_Here && caller_from_hub(caller) do return false
	if loop_owner_only_cmd_type(s.type) && !loop_owner_caller_ok(caller) do return false
	if caller_from_web(caller) && !web_may_run(s.type, s.who) do return false
	if s.who == .Report && pi_report_refused(caller) do return false
	// a pi tab's bridge and a Claude tab (both panel) report different things (caller_may)
	if caller.kind == .Panel && (s.who == .Claude) != caller.claude && (s.who == .Claude || s.who == .Report || s.who == .Bridge) do return false
	if caller.kind == .Panel && caller.claude && strings.has_prefix(s.type, "pi_tab_") do return false
	return true
}

// Whether a hello's methods name `s` for its caller: a framed connection's (hub: another machine's
// core) or a paired browser's (web). A hello is answered on a connection's thread: the caller's own
// flags only, never the attached link's.
hello_method :: proc(caller: Caller, s: Command_Spec) -> bool {
	if s.who == .Internal || !who_allows(caller.kind, s.who) do return false
	if caller.web && !web_may_run(s.type, s.who) do return false
	if loop_owner_only_cmd_type(s.type) && !loop_owner_caller_ok(caller, caller_resolved = true) do return false
	if s.who == .Report && (caller.hub || caller.web) do return false // a pi tab's reports (pi_report_refused)
	return true
}

// ---- JSON Schema from Cmd_Info reflection ----

// The JSON Schema (draft 2020-12) for one wire command's arguments (temp allocator).
command_schema_json :: proc(name: string, allocator := context.temp_allocator) -> (string, bool) {
	i, ok := command_by_name[name]
	if !ok do return "", false
	b := strings.builder_make(allocator)
	write_command_schema(&b, &command_infos[i])
	return strings.to_string(b), true
}

write_command_schema :: proc(b: ^strings.Builder, info: ^Cmd_Info) {
	strings.write_string(b, `{"$schema":"` + JSON_SCHEMA_DRAFT + `","type":"object","properties":{"type":{"const":`)
	json_quote(b, info.name)
	strings.write_byte(b, '}')
	required := make([dynamic]string, context.temp_allocator)
	append(&required, "type")
	n_props := 1
	has_act_target := false
	for &f in info.fields {
		// Security invariant: never expose ui-only, skipped (`-`), or noparse fields in public wire schemas.
		if f.skip || f.no_parse || f.ui do continue
		if f.codec == "act_target" do has_act_target = true
		if f.codec != "" && schema_write_codec(b, &f, &n_props, &required) do continue
		schema_write_field(b, &f, &n_props, &required)
	}
	strings.write_string(b, `},"required":[`)
	for k, i in required {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, k)
	}
	strings.write_string(b, `],"additionalProperties":false`)
	if has_act_target {
		strings.write_string(b, `,"dependentRequired":{"x":["y"],"y":["x"]}`)
	}
	strings.write_byte(b, '}')
}

@(private = "file")
schema_prop_begin :: proc(b: ^strings.Builder, n_props: ^int, key: string) {
	if n_props^ > 0 do strings.write_byte(b, ',')
	n_props^ += 1
	json_quote(b, key)
	strings.write_byte(b, ':')
}

@(private = "file")
schema_write_enum_vals :: proc(b: ^strings.Builder, vals: []string, extra := "") {
	strings.write_string(b, `{"type":"string","enum":[`)
	n := 0
	if extra != "" {
		json_quote(b, extra)
		n += 1
	}
	for v in vals {
		if v == "" do continue
		if n > 0 do strings.write_byte(b, ',')
		json_quote(b, v)
		n += 1
	}
	strings.write_string(b, `]}`)
}

@(private = "file")
schema_write_f64 :: proc(b: ^strings.Builder, x: f64) {
	buf: [32]u8
	strings.write_string(b, strings.trim_prefix(strconv.write_float(buf[:], x, 'g', -1, 64), "+"))
}

// Generic field schema matching json_read.odin's cmd_read_field.
@(private = "file")
schema_write_field :: proc(b: ^strings.Builder, f: ^Cmd_Field, n_props: ^int, required: ^[dynamic]string) {
	ti := f.ti
	is_maybe := false
	if u, is := runtime.type_info_base(ti).variant.(runtime.Type_Info_Union); is && len(u.variants) == 1 && !u.no_nil {
		is_maybe = true
		ti = u.variants[0]
	}
	bt := runtime.type_info_base(ti)
	// Matches json_read.odin: Maybe(T), opt/omit, floats (opt_f32/opt_f64), and []string (get_strings) are optional.
	is_req := !is_maybe && !f.opt
	#partial switch _ in bt.variant {
	case runtime.Type_Info_Float, runtime.Type_Info_Slice:
		is_req = false
	}
	if is_req do append(required, f.key)

	schema_prop_begin(b, n_props, f.key)
	#partial switch t in bt.variant {
	case runtime.Type_Info_Integer:
		// cmd_read_field uses get_u64 for every integer field: wire values are always non-negative integers.
		strings.write_string(b, `{"type":"integer","minimum":0`)
		if m, set := f.max.?; set {
			strings.write_string(b, `,"maximum":`)
			strings.write_u64(b, m)
		}
		if d, set := f.def.?; set && d >= 0 {
			strings.write_string(b, `,"default":`)
			strings.write_i64(b, i64(d))
		}
		strings.write_byte(b, '}')
	case runtime.Type_Info_Float:
		strings.write_string(b, `{"type":"number"`)
		if d, set := f.def.?; set {
			strings.write_string(b, `,"default":`)
			schema_write_f64(b, d)
		}
		strings.write_byte(b, '}')
	case runtime.Type_Info_Boolean:
		strings.write_string(b, `{"type":"boolean"}`)
	case runtime.Type_Info_String:
		strings.write_string(b, `{"type":"string"}`)
	case runtime.Type_Info_Enum:
		strings.write_string(b, `{"type":"string","enum":[`)
		n := 0
		for val, i in t.values {
			name := f.names == nil ? strings.to_lower(t.names[i], context.temp_allocator) : f.names[i64(val) - f.names_min]
			if name == "" do continue
			if n > 0 do strings.write_byte(b, ',')
			json_quote(b, name)
			n += 1
		}
		strings.write_string(b, `]}`)
	case runtime.Type_Info_Slice:
		if t.elem.id == typeid_of(string) {
			strings.write_string(b, `{"type":"array","items":{"type":"string"}}`)
		} else {
			strings.write_string(b, `{"type":"array"}`)
		}
	case:
		strings.write_string(b, `{}`)
	}
}

// Custom read codecs from CMD_CODECS (matching json_read.odin's cmd_read_codec).
// Returns false for write-only codecs so they fall through to schema_write_field.
@(private = "file")
schema_write_codec :: proc(b: ^strings.Builder, f: ^Cmd_Field, n_props: ^int, required: ^[dynamic]string) -> bool {
	switch f.codec {
	case "act_target":
		// Flattened at the command object's top level: optional selector, x, y.
		schema_prop_begin(b, n_props, "selector")
		strings.write_string(b, `{"type":"string"}`)
		schema_prop_begin(b, n_props, "x")
		strings.write_string(b, `{"type":"number"}`)
		schema_prop_begin(b, n_props, "y")
		strings.write_string(b, `{"type":"number"}`)
	case "action_items":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"id":{{"type":"string"}},"rev":{{"type":"integer","minimum":1}},"title":{{"type":"string"}},"context":{{"type":"string"}},"mode":{{"type":"string","enum":["open","single","multi"]}},"options":{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"label":{{"type":"string"}},"description":{{"type":"string"}}}},"required":["label"],"additionalProperties":false}}}},"allow_free_text":{{"type":"boolean"}},"default_plan":{{"type":"string"}},"status":{{"type":"string","enum":["open","answered_pending"]}},"answer_selected":{{"type":"array","items":{{"type":"integer","minimum":0}}}},"answer_text":{{"type":"string"}}}},"required":["id","title"],"additionalProperties":false}}}}`, ACTION_ITEMS_MAX, ACTION_ITEM_OPTIONS_MAX)
	case "int_list":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"integer","minimum":0}}}}`, ACTION_ITEM_OPTIONS_MAX)
	case "bell_macos":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"object","properties":{`)
		for g_name, i in enum_wire_name([Bell_Group]string)^ {
			if int(i) > 0 do strings.write_byte(b, ',')
			json_quote(b, g_name)
			strings.write_byte(b, ':')
			schema_write_enum_vals(b, slice.enumerated_array(&OS_WHEN_NAMES), extra = "default")
		}
		strings.write_string(b, `},"additionalProperties":false}`)
	case "bell_sound":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"object","properties":{`)
		for g_name, i in enum_wire_name([Bell_Group]string)^ {
			if int(i) > 0 do strings.write_byte(b, ',')
			json_quote(b, g_name)
			strings.write_byte(b, ':')
			schema_write_enum_vals(b, slice.enumerated_array(&BELL_SOUND_NAMES), extra = "default")
		}
		strings.write_string(b, `},"additionalProperties":false}`)
	case "bg_crons":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"id":{{"type":"string"}},"schedule":{{"type":"string"}},"recurring":{{"type":"boolean"}},"prompt":{{"type":"string"}}}},"required":["id"],"additionalProperties":false}}}}`, CLAUDE_CRONS_IN_MAX)
	case "bg_tasks":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"id":{{"type":"string"}},"kind":{{"type":"string"}},"status":{{"type":"string"}},"description":{{"type":"string"}},"command":{{"type":"string"}}}},"required":["id"],"additionalProperties":false}}}}`, CLAUDE_BG_IN_MAX)
	case "job_finished":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"object","properties":{"job_id":{"type":"string"},"title":{"type":"string"},"status":{"type":"string"},"summary":{"type":"string"},"run_dir":{"type":"string"}},"additionalProperties":false}`)
	case "mod_panel_columns":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"string"}}}}`, MOD_PANEL_COLS_MAX)
	case "mod_panel_rows":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"array","maxItems":%d,"items":{{"type":"string"}}}}}}`, MOD_PANEL_ROWS_MAX, MOD_PANEL_COLS_MAX)
	case "mod_panel_buttons":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"action_id":{{"type":"string"}},"label":{{"type":"string"}},"tone":{{"type":"string"}}}},"required":["action_id","label"],"additionalProperties":false}}}}`, MOD_PANEL_BUTTONS_MAX)
	case "signed_int":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"integer"}`)
	case "comments":
		schema_prop_begin(b, n_props, f.key)
		schema_write_enum_vals(b, slice.enumerated_array(&COMMENTS_CHOICE_NAMES), extra = "ask")
	case "enum_of":
		if !f.opt do append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		schema_write_enum_vals(b, f.names)
	case "harness_ct":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"string","enum":["claude","codex","agy","copilot"],"default":"claude"}`)
	case "harness_key":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		schema_write_enum_vals(b, slice.enumerated_array(enum_wire_name([Harness]string)))
	case "has":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"string"}`)
	case "images":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"array","items":{"type":"object","properties":{"mime":{"type":"string"},"data":{"type":"string"}},"required":["mime","data"],"additionalProperties":false}}`)
	case "inverse":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"boolean","default":true}`)
	case "model_word":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"string"}`)
	case "mods":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"array","items":`)
		vals := ACT_MOD_NAMES
		schema_write_enum_vals(b, vals[:])
		strings.write_byte(b, '}')
	case "pane_dir":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		schema_write_enum_vals(b, slice.enumerated_array(enum_wire_name([Pane_Dir]string)))
	case "raw":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"object"}`)
	case "raw_list":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"array","items":{"type":"object"}}`)
	case "rect":
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"w":{"type":"number"},"h":{"type":"number"}},"required":["x","y","w","h"],"additionalProperties":false}`)
	case "rows":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		strings.write_string(b, `{"type":"array","items":{"type":"object","properties":{"text":{"type":"string"},"tone":`)
		schema_write_enum_vals(b, slice.enumerated_array(&TONE_NAMES))
		strings.write_string(b, `,"head":{"type":"boolean"},"id":{"type":"string"},"copy_id":{"type":"string"},"title":{"type":"string"},"subtitle":{"type":"string"},"badge":{"type":"string"},"chips":{"type":"array","items":{"type":"object","properties":{"label":{"type":"string"},"tone":`)
		schema_write_enum_vals(b, slice.enumerated_array(&TONE_NAMES))
		strings.write_string(b, `},"required":["label"],"additionalProperties":false}},"started_ms":{"type":"integer","minimum":0},"ended_ms":{"type":"integer","minimum":0},"clickable":{"type":"boolean"},"actions":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"label":{"type":"string"},"tone":`)
		schema_write_enum_vals(b, slice.enumerated_array(&TONE_NAMES))
		strings.write_string(b, `,"confirm":{"type":"boolean"},"prompt":{"type":"string"}},"required":["id","label"],"additionalProperties":false}},"progress":{"type":"number","minimum":0,"maximum":1},"progress_tone":`)
		schema_write_enum_vals(b, slice.enumerated_array(&TONE_NAMES))
		strings.write_string(b, `,"cost_text":{"type":"string"},"indent":{"type":"integer","minimum":0,"maximum":2},"collapsed":{"type":"boolean"},"group_id":{"type":"string"},"worktree_cwd":{"type":"string"}},"required":["text"],"additionalProperties":false}}`)
	case "harness_status_rules":
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"match_text":{{"type":"string"}},"target_status":`, HARNESS_OVERLAY_RULES_MAX)
		schema_write_enum_vals(b, slice.enumerated_array(enum_wire_name([Status_Mark]string)))
		strings.write_string(b, `},"required":["match_text","target_status"],"additionalProperties":false}}`)
	case "todos":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"object","properties":{{"content":{{"type":"string"}},"status":{{"type":"string"}},"active_form":{{"type":"string"}}}},"required":["content"],"additionalProperties":false}}}}`, CLAUDE_TODOS_IN_MAX)
	case "web_ids":
		append(required, f.key)
		schema_prop_begin(b, n_props, f.key)
		fmt.sbprintf(b, `{{"type":"array","maxItems":%d,"items":{{"type":"integer","minimum":0}}}}`, WEB_WATCH_IN_MAX)
	case:
		return false
	}
	return true
}

// Whether a read codec name is known to schema_write_codec (verified by command_schema_test.odin).
schema_has_read_codec :: proc(name: string) -> bool {
	switch name {
	case "act_target", "action_items", "bell_macos", "bell_sound", "bg_crons", "bg_tasks",
	     "comments", "enum_of", "harness_ct", "harness_key", "harness_status_rules", "has",
	     "images", "int_list", "inverse", "job_finished", "model_word", "mod_panel_buttons",
	     "mod_panel_columns", "mod_panel_rows", "mods", "pane_dir", "raw", "raw_list", "rect",
	     "rows", "signed_int", "todos", "web_ids":
		return true
	}
	return false
}

// ---- Result schemas ----

Command_Result_Meta :: struct {
	type:        string,
	created_id:  bool,
	data_schema: string, // JSON Schema for Result.data ("" = no structured data)
}

COMMAND_RESULT_META := [?]Command_Result_Meta {
	{type = "get_state", data_schema = `{"type":"object","properties":{"version":{"type":"integer","minimum":0},"next_id":{"type":"integer","minimum":0},"projects":{"type":"array","items":{"type":"object"}},"open_sessions":{"type":"array","items":{"type":"object"}},"current_session":{"type":"integer","minimum":0},"layout":{"type":"object"},"settings":{"type":"object"}}}`},
	{type = "list_commands", data_schema = `{"type":"object","properties":{"commands":{"type":"array","items":{"type":"object","properties":{"type":{"type":"string"},"args":{"type":"string"},"does":{"type":"string"},"confirm_class":{"type":"string"},"long_running":{"type":"boolean"},"schema":{"type":"object"}},"required":["type","does","schema"]}}},"required":["commands"]}`},
	{type = "describe", data_schema = `{"type":"object","properties":{"type":{"type":"string"},"args":{"type":"string"},"does":{"type":"string"},"who":{"type":"string"},"confirm_class":{"type":"string"},"long_running":{"type":"boolean"},"schema":{"type":"object"},"result_schema":{"type":"object"},"example":{"type":"object"}},"required":["type","does","who","long_running","schema","result_schema","example"]}`},
	{type = "add_project", created_id = true},
	{type = "open_session", created_id = true},
	{type = "new_chat", created_id = true},
	{type = "restart_session", created_id = true},
	{type = "next_needing_you", data_schema = `{"type":"object","properties":{"session":{"type":"integer","minimum":0},"tab_id":{"type":"integer","minimum":0}}}`},
	{type = "new_shell_tab", created_id = true},
	{type = "split_pane", created_id = true},
	{type = "start_home", created_id = true},
	{type = "web_pair", data_schema = `{"type":"object","properties":{"code":{"type":"string"},"expires_in":{"type":"integer","minimum":0},"until":{"type":"integer","minimum":0},"address":{"type":"string"}},"required":["code","expires_in","until","address"]}`},
	{type = "web_devices", data_schema = `{"type":"object","properties":{"devices":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"name":{"type":"string"},"paired":{"type":"integer","minimum":0},"last_seen":{"type":"integer","minimum":0},"linked":{"type":"boolean"}},"required":["id","name","paired","last_seen","linked"]}}},"required":["devices"]}`},
	{type = "machine_add", created_id = true},
	{type = "machine_open_page", created_id = true},
	{type = "pi_handoff", created_id = true},
	{type = "pi_handoff_part", created_id = true},
	{type = "claude.usage", data_schema = `{"type":"object","properties":{"command":{"type":"string"}}}`},
	{type = "mark_all_read", data_schema = `{"type":"object","properties":{"count":{"type":"integer","minimum":0}},"required":["count"]}`},
	{type = "session_info", data_schema = `{"type":"object","properties":{"id":{"type":"string"},"file":{"type":"string"},"project":{"type":"string"},"folder":{"type":"string"},"title":{"type":"string"},"created":{"type":"string"},"modified":{"type":"string"},"model":{"type":"string"},"text":{"type":"string"}}}`},
	{type = "pi_reload_all", data_schema = `{"type":"object","properties":{"reloading":{"type":"array","items":{"type":"integer","minimum":0}},"queued":{"type":"array","items":{"type":"integer","minimum":0}},"no_bridge":{"type":"array","items":{"type":"integer","minimum":0}}}}`},
	{type = "pi_restart_updated", data_schema = `{"type":"object","properties":{"restarting":{"type":"array","items":{"type":"integer","minimum":0}},"queued":{"type":"array","items":{"type":"integer","minimum":0}},"no_bridge":{"type":"array","items":{"type":"integer","minimum":0}}}}`},
	{type = "claude_restart_changed", data_schema = `{"type":"object","properties":{"restarting":{"type":"array","items":{"type":"integer","minimum":0}},"queued":{"type":"array","items":{"type":"integer","minimum":0}},"no_session":{"type":"array","items":{"type":"integer","minimum":0}}}}`},
	{type = "open_file", created_id = true, data_schema = `{"type":"object","properties":{"refused":{"type":"string"}}}`},
	{type = "editor_state", data_schema = `{"type":"object","properties":{"path":{"type":"string"},"dirty":{"type":"boolean"},"line":{"type":"integer","minimum":1},"col":{"type":"integer","minimum":1},"language":{"type":"string"},"line_ending":{"type":"string"},"disk":{"type":"string"}}}`},
	{type = "diff_file", created_id = true},
	{type = "list_dir", data_schema = `{"type":"object","properties":{"path":{"type":"string"},"hash":{"type":"string"},"same":{"type":"boolean"},"entries":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"kind":{"type":"string"},"git":{"type":"string"},"ignored":{"type":"boolean"}},"required":["name","kind"]}}}}`},
	{type = "create_file", data_schema = `{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}`},
	{type = "create_dir", data_schema = `{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}`},
	{type = "delete_path", data_schema = `{"type":"object","properties":{"restore_ids":{"type":"array","items":{"type":"integer","minimum":0}}}}`},
	{type = "fs_copy", data_schema = `{"type":"object","properties":{"path":{"type":"string"},"copied":{"type":"integer","minimum":0},"skipped":{"type":"integer","minimum":0}},"required":["path","copied"]}`},
	{type = "find_files", data_schema = `{"type":"object","properties":{"root":{"type":"string"},"paths":{"type":"array","items":{"type":"string"}},"more":{"type":"integer","minimum":0}},"required":["root","paths"]}`},
	{type = "list_worktrees", data_schema = `{"type":"object","properties":{"root":{"type":"string"},"loading":{"type":"boolean"},"worktrees":{"type":"array","items":{"type":"object"}},"branches":{"type":"array","items":{"type":"object"}}}}`},
	{type = "worktree_session", created_id = true},
	{type = "job_list", data_schema = `{"type":"object","properties":{"notes_dir":{"type":"string"},"paused":{"type":"boolean"},"unread":{"type":"integer","minimum":0},"jobs":{"type":"array","items":{"type":"object"}}}}`},
	{type = "job_runs", data_schema = `{"type":"object","properties":{"runs":{"type":"array","items":{"type":"object"}}}}`},
	{type = "job_create", data_schema = `{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}`},
	{type = "notifications_list", data_schema = `{"type":"object","properties":{"unread":{"type":"integer","minimum":0},"entries":{"type":"array","items":{"type":"object"}}}}`},
	{type = "changes_open", created_id = true},
	{type = "changes_list", data_schema = `{"type":"object","properties":{"root":{"type":"string"},"branch":{"type":"string"},"default_branch":{"type":"string"},"ahead":{"type":"integer","minimum":0},"loading":{"type":"boolean"},"files":{"type":"array","items":{"type":"object"}}}}`},
	{type = "markdown_open", created_id = true},
	{type = "show_file", created_id = true, data_schema = `{"type":"object","properties":{"kind":{"type":"string","enum":["markdown","editor"]},"path":{"type":"string"},"session":{"type":"integer","minimum":0},"already_open":{"type":"boolean"}},"required":["kind","path","session","already_open"]}`},
	{type = "new_app_tab", created_id = true, data_schema = `{"type":"object","properties":{"started":{"type":"boolean"}}}`},
	{type = "app_declared", data_schema = `{"type":"object","properties":{"session":{"type":"integer","minimum":0},"apps":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"argv":{"type":"array","items":{"type":"string"}},"cwd":{"type":"string"}},"required":["name","argv"]}}},"required":["session","apps"]}`},
	{type = "app_input", data_schema = `{"type":"object","properties":{"sent":{"type":"integer","minimum":0}},"required":["sent"]}`},
	{type = "app_events", data_schema = `{"type":"object","properties":{"events":{"type":"array","items":{"type":"object","properties":{"seq":{"type":"integer","minimum":0},"event":{"type":"object"}},"required":["seq","event"]}},"next":{"type":"integer","minimum":0}},"required":["events","next"]}`},
	{type = "app_call", data_schema = `{"type":"object"}`},
	{type = "app_screenshot", data_schema = `{"type":"object","properties":{"path":{"type":"string"},"w":{"type":"integer","minimum":0},"h":{"type":"integer","minimum":0},"bytes":{"type":"integer","minimum":0},"seq":{"type":"integer","minimum":0},"tick":{"type":"integer","minimum":0},"scale":{"type":"number"},"rect":{"type":"object"},"visible":{"type":"boolean"}}}`},
	{type = "browser_open", created_id = true},
	{type = "pi_tab_open", created_id = true, data_schema = `{"type":"object","properties":{"tab_id":{"type":"integer","minimum":1},"session_id":{"type":"integer","minimum":1},"pi_session_id":{"type":"string"},"cwd":{"type":"string"},"title":{"type":"string"}},"required":["tab_id","session_id","pi_session_id","cwd","title"]}`},
	{type = "pi_tab_status", data_schema = `{"type":"object","properties":{"tab_id":{"type":"integer","minimum":1},"session_id":{"type":"integer","minimum":0},"pi_session_id":{"type":"string"},"title":{"type":"string"},"cwd":{"type":"string"},"state":{"type":"string","enum":["working","idle","stopped"]},"agent":{"type":"string"},"ready":{"type":"boolean"},"waiting":{"type":"boolean"},"question":{"type":"boolean"},"boot_timed_out":{"type":"boolean"},"closed":{"type":"boolean"},"model":{"type":"string"},"thinking":{"type":"string"},"blockers":{"type":"array","items":{"type":"string"}}},"required":["tab_id","state"]}`},
	{type = "browser_tabs", data_schema = `{"type":"object","properties":{"tabs":{"type":"array","items":{"type":"object","properties":{"tab_id":{"type":"integer","minimum":0},"session":{"type":"integer","minimum":0},"title":{"type":"string"},"url":{"type":"string"},"loading":{"type":"boolean"},"page":{"type":"string"},"on_screen":{"type":"boolean"},"comments":{"type":"integer","minimum":0},"recording":{"type":"boolean"}},"required":["tab_id","session","title","url","loading","page","on_screen","comments"]}}},"required":["tabs"]}`},
	{type = "browser_read", data_schema = `{"type":"object","properties":{"mode":{"type":"string"},"url":{"type":"string"},"title":{"type":"string"},"text":{"type":"string"},"chars":{"type":"integer","minimum":0},"truncated":{"type":"boolean"},"frames":{"type":"integer","minimum":0}}}`},
	{type = "browser_screenshot", data_schema = `{"type":"object","properties":{"path":{"type":"string"},"w":{"type":"integer","minimum":0},"h":{"type":"integer","minimum":0},"bytes":{"type":"integer","minimum":0},"scale":{"type":"number"},"rect":{"type":"object"},"on_screen":{"type":"boolean"}}}`},
	{type = "browser_console", data_schema = `{"type":"object","properties":{"entries":{"type":"array","items":{"type":"object","properties":{"seq":{"type":"integer","minimum":0},"level":{"type":"string"},"text":{"type":"string"},"source":{"type":"string"}}}},"next":{"type":"integer","minimum":0}},"required":["entries","next"]}`},
	{type = "browser_network", data_schema = `{"type":"object","properties":{"entries":{"type":"array","items":{"type":"object","properties":{"seq":{"type":"integer","minimum":0},"method":{"type":"string"},"url":{"type":"string"},"type":{"type":"string"},"status":{"type":"integer"},"mime":{"type":"string"},"failed":{"type":"boolean"},"done":{"type":"boolean"}}}},"next":{"type":"integer","minimum":0}},"required":["entries","next"]}`},
	{type = "browser_comments", data_schema = `{"type":"object","properties":{"comments":{"type":"array","items":{"type":"object","properties":{"comment_id":{"type":"integer","minimum":0},"n":{"type":"integer","minimum":0},"source":{"type":"string"},"tab_id":{"type":"integer","minimum":0},"what":{"type":"string"},"text":{"type":"string"},"has_crop":{"type":"boolean"}}}}},"required":["comments"]}`},
	{type = "browser_click", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"x":{"type":"number"},"y":{"type":"number"},"url":{"type":"string"},"navigated":{"type":"boolean"},"loading":{"type":"boolean"},"download":{"type":"string"},"popup":{"type":"integer","minimum":0},"dialog":{"type":"object"}}}`},
	{type = "browser_type", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"chars":{"type":"integer","minimum":0},"submitted":{"type":"boolean"},"url":{"type":"string"},"navigated":{"type":"boolean"},"loading":{"type":"boolean"}}}`},
	{type = "browser_press", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"keys":{"type":"string"},"url":{"type":"string"},"navigated":{"type":"boolean"},"loading":{"type":"boolean"},"download":{"type":"string"}}}`},
	{type = "browser_scroll", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"scroll_x":{"type":"number"},"scroll_y":{"type":"number"},"moved":{"type":"boolean"},"url":{"type":"string"}}}`},
	{type = "browser_select", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"chosen":{"type":"object","properties":{"label":{"type":"string"}}},"url":{"type":"string"}}}`},
	{type = "browser_hover", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"x":{"type":"number"},"y":{"type":"number"},"url":{"type":"string"}}}`},
	{type = "browser_upload", data_schema = `{"type":"object","properties":{"action":{"type":"string"},"hit":{"type":"object"},"files":{"type":"array","items":{"type":"string"}},"url":{"type":"string"}}}`},
	{type = "new_claude_tab", created_id = true},
	{type = "new_claude_session", created_id = true},
	{type = "claude_resume", created_id = true},
	{type = "claude_prompt", data_schema = `{"type":"object","properties":{"held":{"type":"integer","minimum":0},"waits":{"type":"integer","minimum":0}}}`},
	{type = "claude_wait_idle", data_schema = `{"type":"object","properties":{"background":{"type":"array","items":{"type":"object","properties":{"kind":{"type":"string"},"label":{"type":"string"}}}},"background_count":{"type":"integer","minimum":0}}}`},
	{type = "claude.session", data_schema = `{"type":"object","properties":{"title":{"type":"string"},"memory_available":{"type":"boolean"},"instructions_available":{"type":"boolean"},"skills_catalog_available":{"type":"boolean"}}}`},
	{type = "claude.turn", data_schema = `{"type":"object","properties":{"recall_available":{"type":"boolean"}}}`},
	{type = "claude.comments", data_schema = `{"type":"object","properties":{"count":{"type":"integer","minimum":0},"attachment_id":{"type":"integer","minimum":0},"text":{"type":"string"},"images":{"type":"array","items":{"type":"object"}},"more":{"type":"integer","minimum":0}}}`},
	{type = "browser_popup", created_id = true},
	{type = "memory_search", data_schema = `{"type":"object","properties":{"total":{"type":"integer","minimum":0},"fenced":{"type":"boolean"},"indexing":{"type":"boolean"},"partial":{"type":"boolean"},"note":{"type":"string"},"hits":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"session_id":{"type":"string"},"kind":{"type":"string"},"harness":{"type":"string"},"role":{"type":"string"},"score":{"type":"number"},"date":{"type":"string"},"project":{"type":"string"},"account":{"type":"string"},"title":{"type":"string"},"excerpt":{"type":"string"},"line_or_turn_start":{"type":"integer","minimum":0},"line_or_turn_end":{"type":"integer","minimum":0}},"required":["id","kind","score","date","excerpt","line_or_turn_start","line_or_turn_end"]}}},"required":["total","fenced","note","hits"]}`},
	{type = "memory_open", data_schema = `{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string"},"harness":{"type":"string"},"date":{"type":"string"},"project":{"type":"string"},"account":{"type":"string"},"title":{"type":"string"},"line_or_turn_start":{"type":"integer","minimum":0},"line_or_turn_end":{"type":"integer","minimum":0},"fenced":{"type":"boolean"},"note":{"type":"string"},"content":{"type":"string"}},"required":["id","kind","date","line_or_turn_start","line_or_turn_end","fenced","note","content"]}`},
	{type = "memory_sessions", data_schema = `{"type":"object","properties":{"total":{"type":"integer","minimum":0},"indexing":{"type":"boolean"},"fenced":{"type":"boolean"},"note":{"type":"string"},"sessions":{"type":"array","items":{"type":"object","properties":{"session_id":{"type":"string"},"harness":{"type":"string"},"project":{"type":"string"},"account":{"type":"string"},"model":{"type":"string"},"date":{"type":"string"},"title":{"type":"string"},"turn_count":{"type":"integer"},"chunks_complete":{"type":"boolean"},"skipped_oversized_lines":{"type":"integer","minimum":0},"tool_calls":{"type":"integer","minimum":0},"max_err_streak":{"type":"integer","minimum":0},"interrupts":{"type":"integer","minimum":0},"episode_summary":{"type":"string"}},"required":["session_id","harness","project","date","title","turn_count","chunks_complete","skipped_oversized_lines","tool_calls","max_err_streak","interrupts"]}}},"required":["total","fenced","note","sessions"]}`},
	{type = "memory_read_session", data_schema = `{"type":"object","properties":{"session_id":{"type":"string"},"harness":{"type":"string"},"date":{"type":"string"},"project":{"type":"string"},"account":{"type":"string"},"title":{"type":"string"},"from_turn":{"type":"integer","minimum":1},"to_turn":{"type":"integer","minimum":1},"returned_from":{"type":"integer","minimum":0},"returned_to":{"type":"integer","minimum":0},"turn_count":{"type":"integer"},"include_tools":{"type":"boolean"},"truncated":{"type":"boolean"},"next_turn":{"type":"integer","minimum":1},"scan_capped":{"type":"boolean"},"stale_ref":{"type":"boolean"},"skipped_oversized_lines":{"type":"integer","minimum":0},"fenced":{"type":"boolean"},"note":{"type":"string"},"content":{"type":"string"}},"required":["session_id","harness","date","from_turn","to_turn","returned_from","returned_to","turn_count","include_tools","truncated","skipped_oversized_lines","fenced","note","content"]}`},
	{type = "memory_query", data_schema = `{"type":"object","properties":{"columns":{"type":"array","items":{"type":"string"}},"rows":{"type":"array","items":{"type":"array"}},"row_count":{"type":"integer","minimum":0},"truncated":{"type":"boolean"},"scope_truncated":{"type":"boolean"},"elapsed_ms":{"type":"integer","minimum":0},"fenced":{"type":"boolean"},"note":{"type":"string"}},"required":["columns","rows","row_count","truncated","scope_truncated","elapsed_ms","fenced","note"]}`},
	{type = "memory_describe", data_schema = `{"type":"object","properties":{"tables":{"type":"object","properties":{"sessions":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"type":{"type":"string"}},"required":["name","type"]}},"events":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"type":{"type":"string"}},"required":["name","type"]}},"memories":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"type":{"type":"string"}},"required":["name","type"]}}},"required":["sessions","events","memories"]},"sessions_count":{"type":"integer","minimum":0},"events_count":{"type":"integer","minimum":0},"memories_count":{"type":"integer","minimum":0},"tools_included":{"type":"boolean"},"limits":{"type":"object","properties":{"max_sessions":{"type":"integer","minimum":1},"max_events":{"type":"integer","minimum":1},"max_snapshot_bytes":{"type":"integer","minimum":1},"max_rows":{"type":"integer","minimum":1},"max_output_bytes":{"type":"integer","minimum":1},"max_ops":{"type":"integer","minimum":1},"timeout_ms":{"type":"integer","minimum":1}},"required":["max_sessions","max_events","max_snapshot_bytes","max_rows","max_output_bytes","max_ops","timeout_ms"]},"examples":{"type":"array","items":{"type":"object","properties":{"description":{"type":"string"},"sql":{"type":"string"},"session_id":{"type":"string"}},"required":["description","sql"]}}},"required":["tables","sessions_count","events_count","memories_count","tools_included","limits","examples"]}`},
	{type = "memory_rebuild", data_schema = `{"type":"object","properties":{"docs":{"type":"integer","minimum":0},"chunks":{"type":"integer","minimum":0},"build_ms":{"type":"integer","minimum":0},"db_bytes":{"type":"integer","minimum":0},"started":{"type":"boolean"},"running":{"type":"boolean"}}}`},
	{type = "memory_write", data_schema = `{"type":"object","properties":{"id":{"type":"string"},"superseded_id":{"type":"string"},"version":{"type":"integer","minimum":1},"tier":{"type":"string","enum":["loaded","recall"]},"target":{"type":"string","enum":["user","memory","recall"]},"file":{"type":"string"},"routed_to_recall":{"type":"boolean"},"archived":{"type":"boolean"},"forgotten":{"type":"boolean"},"chars":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0},"note":{"type":"string"}},"required":["id","version","tier","target","file","routed_to_recall","archived","forgotten","chars","change_id"]}`},
	{type = "remember", data_schema = `{"type":"object","properties":{"id":{"type":"string"},"version":{"type":"integer","minimum":1},"tier":{"type":"string","enum":["loaded","recall"]},"target":{"type":"string","enum":["user","memory","recall"]},"file":{"type":"string"},"routed_to_recall":{"type":"boolean"},"archived":{"type":"boolean"},"forgotten":{"type":"boolean"},"chars":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0},"note":{"type":"string"}},"required":["id","version","tier","target","file","routed_to_recall","archived","forgotten","chars","change_id"]}`},
	{type = "memory_loaded", data_schema = `{"type":"object","properties":{"user_md":{"type":"string"},"memory_md":{"type":"string"},"recent_sessions":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"session_id":{"type":"string"},"harness":{"type":"string"},"title":{"type":"string"},"project":{"type":"string"},"date":{"type":"string"}},"required":["id","harness","title","project","date"]}},"total_chars":{"type":"integer","minimum":0},"enabled":{"type":"boolean"},"context":{"type":"string"},"instructions":{"type":"string"},"instructions_context":{"type":"string"},"instructions_truncated":{"type":"boolean"},"instructions_available":{"type":"boolean"},"skills_catalog":{"type":"string"},"skills_catalog_available":{"type":"boolean"}},"required":["user_md","memory_md","recent_sessions","total_chars","enabled","context"]}`},
	{type = "memory_list", data_schema = `{"type":"object","properties":{"items":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"version":{"type":"integer","minimum":1},"tier":{"type":"string","enum":["loaded","recall"]},"kind":{"type":"string","enum":["fact","preference","lesson","project"]},"source":{"type":"string"},"project":{"type":"string"},"refs":{"type":"array","items":{"type":"string"}},"locked":{"type":"boolean"},"archived":{"type":"boolean"},"date":{"type":"string"},"file":{"type":"string"},"line":{"type":"integer","minimum":1},"line_chars":{"type":"integer","minimum":1},"preview":{"type":"string"},"text":{"type":"string"}},"required":["id","version","tier","kind","source","project","locked","archived","date","file","line","line_chars","preview","text"]}},"total":{"type":"integer","minimum":0},"has_more":{"type":"boolean"},"stale_cursor":{"type":"boolean"},"next_cursor":{"type":"string"},"capacities":{"type":"object","properties":{"user_used":{"type":"integer","minimum":0},"user_cap":{"type":"integer","minimum":0},"memory_used":{"type":"integer","minimum":0},"memory_cap":{"type":"integer","minimum":0}},"required":["user_used","user_cap","memory_used","memory_cap"]}},"required":["items","total","has_more","next_cursor","capacities"]}`},
	{type = "memory_curate", data_schema = `{"type":"object","properties":{"op":{"type":"string","enum":["lock","unlock","archive","forget","move"]},"id":{"type":"string"},"version":{"type":"integer","minimum":1},"tier":{"type":"string","enum":["loaded","recall"]},"target":{"type":"string","enum":["user","memory","recall"]},"file":{"type":"string"},"locked":{"type":"boolean"},"archived":{"type":"boolean"},"forgotten":{"type":"boolean"},"chars":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0},"code":{"type":"string"},"cur":{"type":"integer","minimum":0},"next":{"type":"integer","minimum":0},"cap":{"type":"integer","minimum":0},"over_by":{"type":"integer","minimum":0}}}`},
	{type = "skill_list", data_schema = `{"type":"object","properties":{"scope":{"type":"string","enum":["session"]},"project":{"type":"string"},"harness":{"type":"string"},"via":{"type":"string"},"skills":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"version":{"type":"integer","minimum":1},"created_by":{"type":"string","enum":["user","agent"]},"status":{"type":"string","enum":["draft","active","stale","archived"]},"always_listed":{"type":"boolean"},"locked":{"type":"boolean"},"pinned":{"type":"boolean"},"usage_count":{"type":"integer","minimum":0},"last_used_ts":{"type":"integer","minimum":0},"evidence":{"type":"string"},"path":{"type":"string"},"scope_projects":{"type":"array","items":{"type":"string"}},"scope_projects_other":{"type":"integer","minimum":1},"scope_harnesses":{"type":"array","items":{"type":"string"}},"scope_models":{"type":"array","items":{"type":"string"}},"scope_invalid":{"type":"boolean"}},"required":["name","description","version","created_by","status","always_listed","locked","pinned","usage_count","last_used_ts","path"]}},"active_count":{"type":"integer","minimum":0},"draft_count":{"type":"integer","minimum":0},"total":{"type":"integer","minimum":0}},"required":["skills","active_count","draft_count","total"]}`},
	{type = "skill_write", data_schema = `{"type":"object","properties":{"name":{"type":"string"},"version":{"type":"integer","minimum":1},"status":{"type":"string","enum":["draft","active","stale","archived"]},"created_by":{"type":"string","enum":["user","agent"]},"locked":{"type":"boolean"},"pinned":{"type":"boolean"},"path":{"type":"string"},"change_id":{"type":"integer","minimum":0}},"required":["name","version","status","created_by","locked","pinned","path","change_id"]}`},
	{type = "skill_lint", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"issues":{"type":"array","items":{"type":"string"}}},"required":["ok","issues"]}`},
	{type = "skill_graduate", data_schema = `{"type":"object","properties":{"name":{"type":"string"},"version":{"type":"integer","minimum":1},"status":{"type":"string","enum":["active"]},"pinned":{"type":"boolean"},"usage_count":{"type":"integer","minimum":0},"path":{"type":"string"},"change_id":{"type":"integer","minimum":0}},"required":["name","version","status","pinned","usage_count","path","change_id"]}`},
	{type = "skill_verify", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"name":{"type":"string"},"status":{"type":"string","enum":["idle","running","passed","failed"]},"lint_ok":{"type":"boolean"},"commands_found":{"type":"array","items":{"type":"string"}},"commands_missing":{"type":"array","items":{"type":"string"}},"checks":{"type":"array","items":{"type":"array","items":{"type":"string"}}},"checks_digest":{"type":"string"},"verified":{"type":"boolean"},"summary":{"type":"string"},"lint_issues":{"type":"array","items":{"type":"string"}},"last_check":{"type":"object","properties":{"status":{"type":"string","enum":["passed","failed"]},"head":{"type":"string"},"results":{"type":"array","items":{"type":"object","properties":{"command":{"type":"string"},"status":{"type":"string","enum":["passed","failed","timed_out","start_failed"]},"output_truncated":{"type":"boolean"},"output":{"type":"string"}},"required":["command","status","output_truncated"]}},"output_truncated":{"type":"boolean"},"checked_at":{"type":"integer","minimum":0},"summary":{"type":"string"}},"required":["status","head","results","output_truncated","checked_at","summary"]}},"required":["ok","name","status","lint_ok","commands_found","commands_missing","checks","checks_digest","verified","summary","lint_issues"]}`},
	{type = "skill_record_use", data_schema = `{"type":"object","properties":{"skill":{"type":"string"},"version":{"type":"integer","minimum":1},"usage_count":{"type":"integer","minimum":1},"last_used_ts":{"type":"integer","minimum":0},"status":{"type":"string","enum":["draft","active","stale","archived"]},"graduated":{"type":"boolean"}},"required":["skill","version","usage_count","last_used_ts","status","graduated"]}`},
	{type = "memory_recall", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"context":{"type":"string"},"hits":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string"},"title":{"type":"string"},"score":{"type":"number"}},"required":["id","kind","title","score"]}},"chars":{"type":"integer","minimum":0,"maximum":600}},"required":["ok","context","hits","chars"]}`},
	{type = "mod.command", data_schema = `{"type":"object","properties":{"mod_id":{"type":"string"},"action":{"type":"string"},"args_bytes":{"type":"integer","minimum":0}},"required":["mod_id","action","args_bytes"]}`},
	{type = "mod.action", data_schema = `{"type":"object","properties":{"mod_id":{"type":"string"},"action_id":{"type":"string"},"payload_len":{"type":"integer","minimum":0}},"required":["mod_id","action_id","payload_len"]}`},
	{type = "ledger_list", data_schema = `{"type":"object","properties":{"rejected":{"type":"boolean"},"recovered_from":{"type":"string"},"reject_reason":{"type":"string"},"entries":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["mod","skill","memory","prompt"]},"path":{"type":"string"},"hash":{"type":"string"},"status":{"type":"string","enum":["active","pending","reverted","out_of_band"]},"who":{"type":"string"},"why":{"type":"string"},"diff_summary":{"type":"string"},"prev_hash":{"type":"string"},"prev_snapshot_path":{"type":"string"},"ts":{"type":"integer"},"change_id":{"type":"integer","minimum":0}},"required":["id","kind","path","hash","status","who","ts","change_id"]}},"changes":{"type":"array","items":{"type":"object","properties":{"change_id":{"type":"integer","minimum":0},"entry_id":{"type":"string"},"kind":{"type":"string","enum":["mod","skill","memory","prompt"]},"action":{"type":"string","enum":["recorded","approved","reverted","out_of_band","paused"]},"who":{"type":"string"},"why":{"type":"string"},"diff_summary":{"type":"string"},"ts":{"type":"integer"},"undoable":{"type":"boolean"}},"required":["change_id","entry_id","kind","action","who","ts","undoable"]}}},"required":["rejected","entries","changes"]}`},
	{type = "ledger_check", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"checked":{"type":"integer","minimum":0},"clean":{"type":"integer","minimum":0},"out_of_band":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["mod","skill","memory","prompt"]},"expected_hash":{"type":"string"},"actual_hash":{"type":"string"},"missing":{"type":"boolean"}},"required":["id","kind","expected_hash","actual_hash","missing"]}}},"required":["ok","checked","clean","out_of_band"]}`},
	{type = "ledger_record", data_schema = `{"type":"object","properties":{"entry":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["mod","skill","memory","prompt"]},"path":{"type":"string"},"hash":{"type":"string"},"status":{"type":"string","enum":["active","pending","reverted","out_of_band"]},"who":{"type":"string"},"why":{"type":"string"},"diff_summary":{"type":"string"},"prev_hash":{"type":"string"},"prev_snapshot_path":{"type":"string"},"ts":{"type":"integer"},"change_id":{"type":"integer","minimum":0}},"required":["id","kind","path","hash","status","who","ts","change_id"]},"change_id":{"type":"integer","minimum":0}},"required":["entry","change_id"]}`},
	{type = "ledger_undo", data_schema = `{"type":"object","properties":{"undone":{"type":"integer","minimum":0},"ids":{"type":"array","items":{"type":"string"}},"skipped":{"type":"array","items":{"type":"string"}}},"required":["undone","ids","skipped"]}`},
	{type = "papercut_report", data_schema = `{"type":"object","properties":{"id":{"type":"string"},"target_kind":{"type":"string","enum":["skill","tool","deckhand"]},"target_name":{"type":"string"},"file":{"type":"string"},"tier":{"type":"string","const":"recall"},"change_id":{"type":"integer","minimum":0}},"required":["id","target_kind","target_name","file","tier","change_id"]}`},
	{type = "papercut_list", data_schema = `{"type":"object","properties":{"total":{"type":"integer","minimum":0},"groups":{"type":"array","items":{"type":"object","properties":{"target_kind":{"type":"string"},"target_name":{"type":"string"},"count":{"type":"integer","minimum":1},"latest_date":{"type":"string"},"latest_actual":{"type":"string"},"latest_fix":{"type":"string"}},"required":["target_kind","target_name","count","latest_date","latest_actual"]}},"entries":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"date":{"type":"string"},"target_kind":{"type":"string"},"target_name":{"type":"string"},"project":{"type":"string"},"harness":{"type":"string"},"session_id":{"type":"string"},"what_tried":{"type":"string"},"expected":{"type":"string"},"actual":{"type":"string"},"suggested_fix":{"type":"string"}},"required":["id","date","target_kind","target_name","what_tried","expected","actual"]}}},"required":["total","groups","entries"]}`},
	{type = "review_digest", data_schema = `{"type":"object","properties":{"signal_count":{"type":"integer","minimum":0},"should_review":{"type":"boolean"},"user_turns":{"type":"integer","minimum":0},"tool_calls":{"type":"integer","minimum":0},"harness":{"type":"string"},"project":{"type":"string"},"user_messages":{"type":"array","items":{"type":"string"}},"post_interrupts":{"type":"array","items":{"type":"string"}},"fail_to_succeed":{"type":"array","items":{"type":"string"}},"supervisor_decisions":{"type":"array","items":{"type":"string"}},"repeated_prompts":{"type":"array","items":{"type":"string"}},"papercuts":{"type":"array","items":{"type":"string"}},"digest":{"type":"string"},"review_enabled":{"type":"boolean"},"atlas_learns":{"type":"boolean"},"learning_paused":{"type":"boolean"},"budget":{"type":"object","properties":{"used_24h":{"type":"integer","minimum":0},"daily_limit":{"type":"integer","minimum":0},"remaining":{"type":"integer","minimum":0}},"required":["used_24h","daily_limit","remaining"]},"circuit_breaker":{"type":"object","properties":{"tripped":{"type":"boolean"},"total_agent_changes":{"type":"integer","minimum":0},"reverted_changes":{"type":"integer","minimum":0},"undo_rate":{"type":"number","minimum":0},"decided_proposals":{"type":"integer","minimum":0},"dismissed_proposals":{"type":"integer","minimum":0},"dismissal_rate":{"type":"number","minimum":0},"reason":{"type":"string"}},"required":["tripped","total_agent_changes","reverted_changes","undo_rate"]}},"required":["signal_count","should_review","user_turns","tool_calls","harness","project","user_messages","post_interrupts","fail_to_succeed","repeated_prompts","papercuts","digest","review_enabled","atlas_learns","learning_paused","budget","circuit_breaker"]}`},
	{type = "review_run", data_schema = `{"type":"object","properties":{"launched":{"type":"boolean"},"dry_run":{"type":"boolean"},"skipped":{"type":"boolean"},"skip_reason":{"type":"string"},"signal_count":{"type":"integer","minimum":0},"tokens_used":{"type":"integer","minimum":0},"job_spec":{"type":"object","properties":{"model":{"type":"string"},"allowed_tools":{"type":"string"},"no_shell":{"type":"boolean"},"no_network":{"type":"boolean"},"estimated_tokens":{"type":"integer","minimum":0},"prompt_file":{"type":"string"},"digest":{"type":"string"}},"required":["model","allowed_tools","no_shell","no_network","estimated_tokens","prompt_file","digest"]},"budget":{"type":"object","properties":{"used_24h":{"type":"integer","minimum":0},"daily_limit":{"type":"integer","minimum":0},"remaining":{"type":"integer","minimum":0}},"required":["used_24h","daily_limit","remaining"]},"circuit_breaker":{"type":"object","properties":{"tripped":{"type":"boolean"},"total_agent_changes":{"type":"integer","minimum":0},"reverted_changes":{"type":"integer","minimum":0},"undo_rate":{"type":"number","minimum":0},"decided_proposals":{"type":"integer","minimum":0},"dismissed_proposals":{"type":"integer","minimum":0},"dismissal_rate":{"type":"number","minimum":0},"reason":{"type":"string"}},"required":["tripped","total_agent_changes","reverted_changes","undo_rate"]}},"required":["launched","dry_run","skipped","signal_count","tokens_used","budget","circuit_breaker"]}`},
	{type = "atlas_overview", data_schema = `{"type":"object","properties":{"pending_mods":{"type":"integer","minimum":0},"pending_rules":{"type":"integer","minimum":0},"pending_proposals":{"type":"integer","minimum":0},"draft_skills":{"type":"integer","minimum":0},"total_pending":{"type":"integer","minimum":0},"review_budget":{"type":"object","properties":{"used_24h":{"type":"integer","minimum":0},"daily_limit":{"type":"integer","minimum":0},"remaining":{"type":"integer","minimum":0},"sessions_24h":{"type":"integer","minimum":0}},"required":["used_24h","daily_limit","remaining"]},"review_circuit":{"type":"object","properties":{"tripped":{"type":"boolean"},"undo_rate":{"type":"number","minimum":0},"total_agent_changes":{"type":"integer","minimum":0},"reverted_changes":{"type":"integer","minimum":0},"dismiss_tripped":{"type":"boolean"},"dismiss_decided_7d":{"type":"integer","minimum":0},"dismiss_dismissed_7d":{"type":"integer","minimum":0},"dismiss_rate_pct":{"type":"number","minimum":0},"reason":{"type":"string"}},"required":["tripped","undo_rate","total_agent_changes","reverted_changes"]},"review_provider_error":{"type":"string"},"auth_paused_model":{"type":"string"},"harness_health":{"type":"object","properties":{"paused":{"type":"boolean"},"model":{"type":"string"},"auth_paused_model":{"type":"string"},"kind":{"type":"string","enum":["ok","auth","failures","provider"]},"reason":{"type":"string"},"consecutive_failures":{"type":"integer","minimum":0},"since_ts":{"type":"integer","minimum":0}},"required":["paused","model","auth_paused_model","kind","reason","consecutive_failures"]},"mod_circuit":{"type":"object","properties":{"tripped":{"type":"boolean"},"undo_rate":{"type":"number","minimum":0},"total_changes":{"type":"integer","minimum":0},"reverted_changes":{"type":"integer","minimum":0}},"required":["tripped","undo_rate","total_changes","reverted_changes"]},"memory":{"type":"object","properties":{"indexing":{"type":"boolean"},"docs":{"type":"integer","minimum":0},"chunks":{"type":"integer","minimum":0},"db_bytes":{"type":"integer","minimum":0}},"required":["indexing","docs","chunks","db_bytes"]},"north_star":{"type":"object","properties":{"sessions_7d":{"type":"integer","minimum":0},"err_streak_pct_7d":{"type":"number","minimum":0},"retry_streak_pct_7d":{"type":"number","minimum":0},"interrupts_per_session_7d":{"type":"number","minimum":0},"recall_hits_7d":{"type":"integer","minimum":0},"recall_decay_candidates":{"type":"integer","minimum":0}},"required":["sessions_7d","err_streak_pct_7d","retry_streak_pct_7d","interrupts_per_session_7d","recall_hits_7d","recall_decay_candidates"]},"weekly_learned":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"text":{"type":"string"},"why":{"type":"string"},"kind":{"type":"string"},"project":{"type":"string"},"ts":{"type":"integer"},"change_id":{"type":"integer","minimum":0}},"required":["id","text","ts","change_id"]}},"curator_inventory":{"type":"object","properties":{"skills":{"type":"integer","minimum":0},"agent_skills":{"type":"integer","minimum":0},"papercuts":{"type":"integer","minimum":0},"ts":{"type":"integer","minimum":0}},"required":["skills","agent_skills","papercuts","ts"]},"receipts":{"type":"object","properties":{"window_days":{"type":"integer","minimum":0},"verified_count":{"type":"integer","minimum":0},"items":{"type":"array","items":{"type":"object","properties":{"case_id":{"type":"string"},"title":{"type":"string"},"counter_query":{"type":"string"},"baseline_hits":{"type":"integer","minimum":0},"baseline_uses":{"type":"integer","minimum":0},"post_hits":{"type":"integer","minimum":0},"post_uses":{"type":"integer","minimum":0},"verified_ts":{"type":"integer","minimum":0},"summary":{"type":"string"}},"required":["case_id","baseline_hits","baseline_uses","post_hits","post_uses","verified_ts"]}}},"required":["window_days","verified_count","items"]},"verifying":{"type":"array","items":{"type":"object","properties":{"case_id":{"type":"string"},"title":{"type":"string"},"applied_ts":{"type":"integer","minimum":0},"days_left":{"type":"integer","minimum":0},"awaiting_sweep":{"type":"boolean"}},"required":["case_id","title","applied_ts","days_left","awaiting_sweep"]}},"paths":{"type":"object","properties":{"user_md":{"type":"string"},"memory_md":{"type":"string"},"forgotten_md":{"type":"string"},"review_prompt_md":{"type":"string"},"curator_report_md":{"type":"string"},"mods_dir":{"type":"string"}},"required":["user_md","memory_md","forgotten_md","review_prompt_md","curator_report_md","mods_dir"]}},"required":["pending_mods","pending_rules","pending_proposals","draft_skills","total_pending","review_budget","review_circuit","mod_circuit","memory","paths"]}`},
	{type = "atlas_problems", data_schema = `{"type":"object","properties":{"generated_ts":{"type":"integer","minimum":0},"window_days":{"type":"integer","minimum":1,"maximum":30},"normaliser_ver":{"type":"integer","minimum":1},"state_derived":{"type":"boolean"},"resolved_ignored":{"type":"boolean"},"indexing":{"type":"boolean"},"reindexing":{"type":"boolean"},"fenced":{"type":"boolean"},"note":{"type":"string"},"problems":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"detector":{"type":"string","enum":["recurring_failure","polling_loop","slow_step"]},"title":{"type":"string"},"count":{"type":"integer","minimum":0},"sessions":{"type":"integer","minimum":0},"days":{"type":"integer","minimum":0},"total_ms":{"type":"integer","minimum":0},"p50_ms":{"type":"integer","minimum":0},"prev_count":{"type":"integer","minimum":0},"trend":{"type":"string","enum":["new","up","down","flat"]},"score":{"type":"number","minimum":0},"status":{"type":"string","enum":["new","ongoing","resolved"]},"first_seen_ts":{"type":"integer","minimum":0},"last_seen_ts":{"type":"integer","minimum":0},"top_ops":{"type":"array","items":{"type":"object","properties":{"op":{"type":"string"},"count":{"type":"integer","minimum":0},"total_ms":{"type":"integer","minimum":0}},"required":["op","count","total_ms"]}}},"required":["id","detector","title","count","sessions","days","total_ms","p50_ms","prev_count","trend","score","status","first_seen_ts","last_seen_ts","top_ops"]}}},"required":["generated_ts","window_days","normaliser_ver","state_derived","fenced","note","problems"]}`},
	{type = "curator_report", data_schema = `{"type":"object","properties":{"generated_ts":{"type":"integer","minimum":0},"prompt_seeded":{"type":"boolean"},"first_run_report_only":{"type":"boolean"},"applied_archival":{"type":"boolean"},"ledger":{"type":"object"},"skills_summary":{"type":"object","properties":{"total":{"type":"integer","minimum":0},"stale_candidates":{"type":"integer","minimum":0},"archive_candidates":{"type":"integer","minimum":0},"marked_stale":{"type":"integer","minimum":0},"archived":{"type":"integer","minimum":0},"skills":{"type":"array","items":{"type":"object"}}},"required":["total","stale_candidates","archive_candidates","marked_stale","archived","skills"]},"mods_summary":{"type":"object","properties":{"total":{"type":"integer","minimum":0},"archive_candidates":{"type":"integer","minimum":0},"archived":{"type":"integer","minimum":0},"mods":{"type":"array","items":{"type":"object"}}},"required":["total","archive_candidates","archived","mods"]},"papercuts":{"type":"object","properties":{"total":{"type":"integer","minimum":0},"clusters":{"type":"array","items":{"type":"object"}}},"required":["total","clusters"]},"friction":{"type":"object","properties":{"high_undo_areas":{"type":"array","items":{"type":"string"}},"papercut_hotspots":{"type":"array","items":{"type":"string"}},"drift_warning_count":{"type":"integer","minimum":0},"drift_duplicates":{"type":"integer","minimum":0},"drift_contradictions":{"type":"integer","minimum":0},"drift_over_budget":{"type":"integer","minimum":0}},"required":["high_undo_areas","papercut_hotspots","drift_warning_count","drift_duplicates","drift_contradictions","drift_over_budget"]},"prune_candidates":{"type":"array","items":{"type":"object"}},"recall_decay":{"type":"object","properties":{"candidates":{"type":"integer","minimum":0},"archived":{"type":"integer","minimum":0},"items":{"type":"array","items":{"type":"object"}}},"required":["candidates","archived","items"]},"promote_to_l0":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"version":{"type":"integer","minimum":1},"kind":{"type":"string"},"rel_path":{"type":"string"},"suggested_to":{"type":"string"},"hits":{"type":"integer","minimum":0},"open_hits":{"type":"integer","minimum":0},"distinct_days":{"type":"integer","minimum":0},"last_ts":{"type":"integer","minimum":0},"preview":{"type":"string"}},"required":["id","version","kind","rel_path","suggested_to","hits","open_hits","distinct_days","last_ts","preview"]}},"loaded_health":{"type":"object","properties":{"user":{"type":"object","properties":{"file":{"type":"string"},"chars":{"type":"integer","minimum":0},"cap":{"type":"integer","minimum":0},"percent":{"type":"number","minimum":0},"at_warn":{"type":"boolean"},"entry_count":{"type":"integer","minimum":0},"unlocked_count":{"type":"integer","minimum":0},"oldest_unlocked":{"type":"array","items":{"type":"object"}}},"required":["file","chars","cap","percent","at_warn","entry_count","unlocked_count","oldest_unlocked"]},"memory":{"type":"object","properties":{"file":{"type":"string"},"chars":{"type":"integer","minimum":0},"cap":{"type":"integer","minimum":0},"percent":{"type":"number","minimum":0},"at_warn":{"type":"boolean"},"entry_count":{"type":"integer","minimum":0},"unlocked_count":{"type":"integer","minimum":0},"oldest_unlocked":{"type":"array","items":{"type":"object"}}},"required":["file","chars","cap","percent","at_warn","entry_count","unlocked_count","oldest_unlocked"]}},"required":["user","memory"]},"search_health":{"type":"object","properties":{"w7":{"type":"object","properties":{"searches":{"type":"integer","minimum":0},"zero_hits":{"type":"integer","minimum":0},"zero_hit_rate":{"type":"number","minimum":0},"opens":{"type":"integer","minimum":0},"search_to_open_ratio":{"type":"number","minimum":0},"p95_latency_ms":{"type":"integer","minimum":0},"window_truncated":{"type":"boolean"}},"required":["searches","zero_hits","zero_hit_rate","opens","search_to_open_ratio","p95_latency_ms"]},"w30":{"type":"object","properties":{"searches":{"type":"integer","minimum":0},"zero_hits":{"type":"integer","minimum":0},"zero_hit_rate":{"type":"number","minimum":0},"opens":{"type":"integer","minimum":0},"search_to_open_ratio":{"type":"number","minimum":0},"p95_latency_ms":{"type":"integer","minimum":0},"window_truncated":{"type":"boolean"}},"required":["searches","zero_hits","zero_hit_rate","opens","search_to_open_ratio","p95_latency_ms"]}},"required":["w7","w30"]},"north_star":{"type":"object","properties":{"sessions_7d":{"type":"integer","minimum":0},"err_streak_pct_7d":{"type":"number","minimum":0},"retry_streak_pct_7d":{"type":"number","minimum":0},"interrupts_per_session_7d":{"type":"number","minimum":0},"sessions_30d":{"type":"integer","minimum":0},"err_streak_pct_30d":{"type":"number","minimum":0},"retry_streak_pct_30d":{"type":"number","minimum":0},"interrupts_per_session_30d":{"type":"number","minimum":0},"recall_hits_7d":{"type":"integer","minimum":0},"top_recalled":{"type":"array","items":{"type":"object"}}}},"report_md":{"type":"string"}},"required":["generated_ts","prompt_seeded","first_run_report_only","applied_archival","ledger","skills_summary","mods_summary","papercuts","friction","prune_candidates","report_md"]}`},
	{type = "rule_list", data_schema = `{"type":"object","properties":{"proposals":{"type":"array","items":{"type":"object"}},"rules":{"type":"array","items":{"type":"object"}},"pending_count":{"type":"integer","minimum":0},"proposal_count":{"type":"integer","minimum":0},"tracked_count":{"type":"integer","minimum":0}},"required":["proposals","rules","pending_count","proposal_count","tracked_count"]}`},
	{type = "rule_propose", data_schema = `{"type":"object","properties":{"proposal_id":{"type":"string"},"status":{"type":"string","enum":["pending","applied","rejected","pruned"]},"rel_key":{"type":"string"},"safety_loosening":{"type":"boolean"},"line_delta":{"type":"integer"},"applied":{"type":"boolean"},"change_id":{"type":"integer","minimum":0},"rule_id":{"type":"string"}},"required":["proposal_id","status","rel_key","safety_loosening","line_delta","applied","change_id"]}`},
	{type = "rule_approve", data_schema = `{"type":"object","properties":{"proposal_id":{"type":"string"},"status":{"type":"string","enum":["applied","rejected"]},"applied":{"type":"boolean"},"change_id":{"type":"integer","minimum":0},"rule_id":{"type":"string"},"note":{"type":"string"}},"required":["proposal_id","status","applied","change_id"]}`},
	{type = "rule_prune", data_schema = `{"type":"object","properties":{"min_age_days":{"type":"integer","minimum":1},"proposals_created":{"type":"integer","minimum":0},"candidates":{"type":"array","items":{"type":"object","properties":{"rule_id":{"type":"string"},"rel_key":{"type":"string"},"target_friction":{"type":"string"},"reason":{"type":"string"},"days_uncited":{"type":"integer","minimum":0},"days_since_applied":{"type":"integer","minimum":0},"baseline_rate":{"type":"number"},"current_rate":{"type":"number"}},"required":["rule_id","rel_key","target_friction","reason","days_uncited","days_since_applied","baseline_rate","current_rate"]}}},"required":["min_age_days","proposals_created","candidates"]}`},
	{type = "rule_drift_lint", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"files_scanned":{"type":"integer","minimum":0},"warning_count":{"type":"integer","minimum":0},"duplicates":{"type":"array","items":{"type":"object"}},"contradictions":{"type":"array","items":{"type":"object"}},"over_budget":{"type":"array","items":{"type":"object"}},"subagent_issues":{"type":"array","items":{"type":"object","properties":{"file":{"type":"string"},"slug":{"type":"string"},"code":{"type":"string"},"severity":{"type":"string"},"message":{"type":"string"}},"required":["file","slug","code","severity","message"]}}},"required":["ok","files_scanned","warning_count","duplicates","contradictions","over_budget"]}`},
	{type = "instructions_get", data_schema = `{"type":"object","properties":{"global":{"type":"object","properties":{"path":{"type":"string"},"exists":{"type":"boolean"},"text":{"type":"string"},"bytes":{"type":"integer","minimum":0},"lines":{"type":"integer","minimum":0},"hash":{"type":"string"},"estimated_tokens":{"type":"integer","minimum":0}},"required":["path","exists","text","bytes","lines","hash","estimated_tokens"]},"harnesses":{"type":"object"},"agy":{"type":"object","properties":{"read_only":{"type":"boolean"},"note":{"type":"string"},"native_files":{"type":"array","items":{"type":"object"}}},"required":["read_only","note","native_files"]}},"required":["global","harnesses","agy"]}`},
	{type = "instructions_set", data_schema = `{"type":"object","properties":{"target":{"type":"string"},"file":{"type":"string"},"path":{"type":"string"},"mode":{"type":"string"},"hash":{"type":"string"},"bytes":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "instructions_adopt", data_schema = `{"type":"object","properties":{"dry_run":{"type":"boolean"},"adopt_id":{"type":"string"},"source_path":{"type":"string"},"dest_path":{"type":"string"},"target":{"type":"string"},"mode":{"type":"string"},"harness":{"type":"string"},"account":{"type":"string"},"digest":{"type":"string"},"bytes":{"type":"integer","minimum":0},"conflict":{"type":"boolean"},"has_symlink_ancestor":{"type":"boolean"},"can_archive":{"type":"boolean"},"archived":{"type":"boolean"},"change_id":{"type":"integer","minimum":0},"removed_symlinks":{"type":"array","items":{"type":"string"}},"kept_symlinks":{"type":"array","items":{"type":"string"}},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "adoption_list", data_schema = `{"type":"object","properties":{"adoptions":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string"},"harness":{"type":"string"},"account":{"type":"string"},"source_path":{"type":"string"},"dest_path":{"type":"string"},"archived":{"type":"boolean"},"backup_rel":{"type":"string"},"ts":{"type":"integer"},"restored":{"type":"boolean"},"restored_ts":{"type":"integer"},"removed_symlinks":{"type":"array","items":{"type":"object","properties":{"link_path":{"type":"string"},"target":{"type":"string"}},"required":["link_path","target"]}}},"required":["id","kind","source_path","dest_path","archived","ts","restored"]}}},"required":["adoptions"]}`},
	{type = "adoption_restore", data_schema = `{"type":"object","properties":{"id":{"type":"string"},"source_path":{"type":"string"},"dest_path":{"type":"string"},"restored":{"type":"boolean"},"removed_deckhand_copy":{"type":"boolean"},"restored_symlinks":{"type":"integer","minimum":0}},"required":["id","source_path","dest_path","restored","removed_deckhand_copy"]}`},
	{type = "adoption_purge", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"id":{"type":"string"}},"required":["ok","id"]}`},
	{type = "subagent_profiles_get", data_schema = `{"type":"object","properties":{"agents_dir":{"type":"string"},"profiles":{"type":"array","items":{"type":"object","properties":{"role":{"type":"string"},"slug":{"type":"string"},"is_builtin":{"type":"boolean"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"read_only":{"type":"boolean"},"mode":{"type":"string"},"model":{"type":"string"},"thinking":{"type":"string"},"fallback_models":{"type":"array","items":{"type":"string"}},"cross_provider":{"type":"boolean"},"tools":{"type":"array","items":{"type":"string"}},"exclude_tools":{"type":"array","items":{"type":"string"}},"skills":{"type":"array","items":{"type":"string"}},"mcp_servers":{"type":"array","items":{"type":"string"}},"harnesses":{"type":"array","items":{"type":"string"}},"projects":{"type":"array","items":{"type":"string"}},"async":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":0},"path":{"type":"string"},"exists":{"type":"boolean"},"customized":{"type":"boolean"},"text":{"type":"string"},"default_text":{"type":"string"},"hash":{"type":"string"},"bytes":{"type":"integer","minimum":0},"lines":{"type":"integer","minimum":0},"estimated_tokens":{"type":"integer","minimum":0},"shadowed_by":{"type":"array","items":{"type":"object"}}},"required":["role","title","description","read_only","path","exists","customized","text","default_text","hash","bytes","lines","estimated_tokens"]}},"archived":{"type":"array","items":{"type":"object","properties":{"role":{"type":"string"},"slug":{"type":"string"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"path":{"type":"string"},"hash":{"type":"string"},"archived_ts":{"type":"integer","minimum":0}},"required":["role","slug","scope_kind","path","hash","archived_ts"]}},"custom_files":{"type":"array","items":{"type":"object","properties":{"harness":{"type":"string","enum":["pi","claude","agy","copilot","codex"]},"name":{"type":"string"},"path":{"type":"string"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"account":{"type":"string"},"format":{"type":"string"},"can_archive":{"type":"boolean"},"already_in_deckhand":{"type":"boolean"},"shadows":{"type":"array","items":{"type":"object"}},"bytes":{"type":"integer","minimum":0},"lines":{"type":"integer","minimum":0},"estimated_tokens":{"type":"integer","minimum":0}},"required":["harness","name","path","bytes","lines","estimated_tokens"]}},"templates":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"mode":{"type":"string"},"thinking":{"type":"string"},"cross_provider":{"type":"boolean"},"tools":{"type":"array","items":{"type":"string"}},"skills":{"type":"array","items":{"type":"string"}},"mcp_servers":{"type":"array","items":{"type":"string"}}},"required":["id","title","description"]}}},"required":["agents_dir","profiles","archived","custom_files"]}`},
	{type = "subagent_profile_set", data_schema = `{"type":"object","properties":{"role":{"type":"string"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"path":{"type":"string"},"exists":{"type":"boolean"},"customized":{"type":"boolean"},"hash":{"type":"string"},"bytes":{"type":"integer","minimum":0},"lines":{"type":"integer","minimum":0},"estimated_tokens":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0}},"required":["role","path","exists","customized","hash","bytes","lines","estimated_tokens","change_id"]}`},
	{type = "subagent_profile_create", data_schema = `{"type":"object","properties":{"role":{"type":"string"},"slug":{"type":"string"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"path":{"type":"string"},"exists":{"type":"boolean"},"customized":{"type":"boolean"},"hash":{"type":"string"},"bytes":{"type":"integer","minimum":0},"lines":{"type":"integer","minimum":0},"estimated_tokens":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0}},"required":["role","slug","scope_kind","path","exists","customized","hash","bytes","lines","estimated_tokens","change_id"]}`},
	{type = "subagent_profile_clone", data_schema = `{"type":"object","properties":{"role":{"type":"string"},"slug":{"type":"string"},"source_role":{"type":"string"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"path":{"type":"string"},"exists":{"type":"boolean"},"customized":{"type":"boolean"},"hash":{"type":"string"},"bytes":{"type":"integer","minimum":0},"lines":{"type":"integer","minimum":0},"estimated_tokens":{"type":"integer","minimum":0},"change_id":{"type":"integer","minimum":0}},"required":["role","slug","source_role","scope_kind","path","exists","customized","hash","bytes","lines","estimated_tokens","change_id"]}`},
	{type = "subagent_profile_delete", data_schema = `{"type":"object","properties":{"role":{"type":"string"},"scope_kind":{"type":"string"},"project_path":{"type":"string"},"path":{"type":"string"},"deleted":{"type":"boolean"},"reset_builtin":{"type":"boolean"},"change_id":{"type":"integer","minimum":0}},"required":["role","scope_kind","path","deleted","reset_builtin","change_id"]}`},
	{type = "subagent_profile_archive", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"role":{"type":"string"}},"required":["ok","role"]}`},
	{type = "subagent_profile_purge", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"role":{"type":"string"}},"required":["ok","role"]}`},
	{type = "subagent_adopt", data_schema = `{"type":"object","properties":{"slug":{"type":"string"},"harness":{"type":"string"},"scope_kind":{"type":"string"},"source_path":{"type":"string"},"dest_path":{"type":"string"},"archived":{"type":"boolean"},"adoption_id":{"type":"string"},"change_id":{"type":"integer","minimum":0}},"required":["slug","harness","scope_kind","source_path","dest_path","archived","adoption_id","change_id"]}`},
	{type = "subagents_adopt_all", data_schema = `{"type":"object","properties":{"adopted":{"type":"array","items":{"type":"object"}},"skipped":{"type":"array","items":{"type":"object"}},"adopted_count":{"type":"integer","minimum":0},"skipped_count":{"type":"integer","minimum":0},"archived_count":{"type":"integer","minimum":0}},"required":["adopted","skipped","adopted_count","skipped_count","archived_count"]}`},
	{type = "skills_inventory", data_schema = `{"type":"object","properties":{"scope":{"type":"string","enum":["session"]},"project":{"type":"string"},"harness":{"type":"string"},"via":{"type":"string"},"deckhand_skills":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"status":{"type":"string"},"created_by":{"type":"string"},"version":{"type":"integer","minimum":0},"usage_count":{"type":"integer","minimum":0},"locked":{"type":"boolean"},"pinned":{"type":"boolean"},"allow_atlas_patches":{"type":"boolean"},"matches_project":{"type":"boolean"},"scope_harnesses":{"type":"array","items":{"type":"string"}},"scope_projects":{"type":"array","items":{"type":"string"}},"scope_projects_other":{"type":"integer","minimum":1},"scope_models":{"type":"array","items":{"type":"string"}},"scope_invalid":{"type":"boolean"},"path":{"type":"string"},"assets":{"type":"object","properties":{"file_count":{"type":"integer","minimum":0},"total_bytes":{"type":"integer","minimum":0},"has_assets":{"type":"boolean"},"trusted":{"type":"boolean"},"dirty":{"type":"boolean"}},"required":["file_count","total_bytes","has_assets","trusted","dirty"]},"shadowed_by":{"type":"array","items":{"type":"object","properties":{"harness":{"type":"string"},"account":{"type":"string"},"source_path":{"type":"string"},"pi_native_wins":{"type":"boolean"}},"required":["harness","account","source_path","pi_native_wins"]}}},"required":["name","description","status","created_by","version","usage_count","locked","pinned","allow_atlas_patches","scope_harnesses","scope_projects","path","assets","shadowed_by"]}},"native_skills":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"harness":{"type":"string"},"also_codex":{"type":"boolean"},"account":{"type":"string"},"source_path":{"type":"string"},"is_symlink":{"type":"boolean"},"has_symlink_ancestor":{"type":"boolean"},"can_archive":{"type":"boolean"},"can_remove":{"type":"boolean"},"file_count":{"type":"integer","minimum":0},"asset_files":{"type":"array","items":{"type":"string"}},"linked_paths":{"type":"array","items":{"type":"string"}},"already_in_deckhand":{"type":"boolean"}},"required":["name","description","harness","account","source_path","is_symlink","has_symlink_ancestor","can_archive","file_count","asset_files","already_in_deckhand"]}}},"required":["deckhand_skills","native_skills"]}`},
	{type = "skill_set_scope", data_schema = `{"type":"object","properties":{"name":{"type":"string"},"version":{"type":"integer","minimum":1},"allow_atlas_patches":{"type":"boolean"},"scope_harnesses":{"type":"array","items":{"type":"string"}},"scope_projects":{"type":"array","items":{"type":"string"}},"change_id":{"type":"integer","minimum":0},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "skill_trust_assets", data_schema = `{"type":"object","properties":{"name":{"type":"string"},"manifest_sha256":{"type":"string"},"file_count":{"type":"integer","minimum":0},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "skill_adopt", data_schema = `{"type":"object","properties":{"dry_run":{"type":"boolean"},"adopt_id":{"type":"string"},"slug":{"type":"string"},"description":{"type":"string"},"source_path":{"type":"string"},"dest_path":{"type":"string"},"harness":{"type":"string"},"account":{"type":"string"},"digest":{"type":"string"},"file_count":{"type":"integer","minimum":0},"asset_files":{"type":"array","items":{"type":"string"}},"conflict":{"type":"boolean"},"has_symlink_ancestor":{"type":"boolean"},"can_archive":{"type":"boolean"},"assets_trusted":{"type":"boolean"},"archived":{"type":"boolean"},"change_id":{"type":"integer","minimum":0},"removed_symlinks":{"type":"array","items":{"type":"string"}},"kept_symlinks":{"type":"array","items":{"type":"string"}},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "skills_adopt_all", data_schema = `{"type":"object","properties":{"dry_run":{"type":"boolean"},"digest":{"type":"string"},"count":{"type":"integer","minimum":0},"adopted_count":{"type":"integer","minimum":0},"items":{"type":"array","items":{"type":"object"}},"adopted":{"type":"array","items":{"type":"object"}},"skipped":{"type":"array","items":{"type":"object"}},"failed":{"type":"array","items":{"type":"object"}},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "skills_trust_all", data_schema = `{"type":"object","properties":{"trusted_count":{"type":"integer","minimum":0},"trusted":{"type":"array","items":{"type":"object"}},"failed":{"type":"array","items":{"type":"object"}},"queued":{"type":"boolean"},"proposal_id":{"type":"string"},"summary":{"type":"string"}}}`},
	{type = "skill_remove", data_schema = `{"type":"object","properties":{"kind":{"type":"string","enum":["deckhand","native"]},"name":{"type":"string"},"source_path":{"type":"string"},"backup_id":{"type":"string"},"archived":{"type":"boolean"},"was_symlink":{"type":"boolean"},"removed_symlinks":{"type":"array","items":{"type":"string"}},"kept_symlinks":{"type":"array","items":{"type":"string"}}},"required":["kind","name","source_path","backup_id","archived","was_symlink"]}`},
	{type = "skill_purge", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"name":{"type":"string"}},"required":["ok","name"]}`},
	{type = "projects_forget_missing", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"removed":{"type":"integer","minimum":0}},"required":["ok","removed"]}`},
	{type = "agents_md_propose", data_schema = `{"type":"object","properties":{"ok":{"type":"boolean"},"project_root":{"type":"string"},"target_path":{"type":"string"},"added_count":{"type":"integer","minimum":0},"already_covered":{"type":"integer","minimum":0},"diff":{"type":"string"},"preview_digest":{"type":"string"},"applied":{"type":"boolean"},"undoable":{"type":"boolean"},"change_id":{"type":"integer","minimum":0},"ledger_id":{"type":"string"}},"required":["ok","project_root","target_path","added_count","already_covered","diff","preview_digest","applied","undoable"]}`},
	{type = "harness_overlay_list", data_schema = `{"type":"object","properties":{"overlays":{"type":"array","items":{"type":"object"}},"active_count":{"type":"integer","minimum":0},"pending_count":{"type":"integer","minimum":0},"total":{"type":"integer","minimum":0}},"required":["overlays","active_count","pending_count","total"]}`},
	{type = "harness_overlay_set", data_schema = `{"type":"object","properties":{"overlay_id":{"type":"string"},"mod_id":{"type":"string"},"harness":{"type":"string"},"row_id":{"type":"string"},"status":{"type":"string","enum":["active","pending"]},"min_version":{"type":"string"},"install_cmd":{"type":"string"},"update_cmd":{"type":"string"},"expanded_install_cmd":{"type":"string"},"expanded_update_cmd":{"type":"string"},"why":{"type":"string"},"created_ts":{"type":"integer","minimum":0},"status_rules":{"type":"array","items":{"type":"object"}}},"required":["overlay_id","mod_id","harness","row_id","status","status_rules"]}`},
	{type = "harness_overlay_approve", data_schema = `{"type":"object","properties":{"overlay_id":{"type":"string"},"status":{"type":"string","enum":["active","rejected"]}},"required":["overlay_id","status"]}`},
	{type = "harness_overlay_remove", data_schema = `{"type":"object","properties":{"overlay_id":{"type":"string"},"removed":{"type":"boolean"}},"required":["overlay_id","removed"]}`},
	{type = "session_clusters", data_schema = `{"type":"object","properties":{"days":{"type":"integer","minimum":1},"min_support":{"type":"integer","minimum":1},"clusters":{"type":"array","items":{"type":"object","properties":{"signature":{"type":"string"},"cause":{"type":"string"},"harness":{"type":"string"},"project_root":{"type":"string"},"model":{"type":"string"},"support_count":{"type":"integer","minimum":1},"max_value":{"type":"integer","minimum":0},"sample_sessions":{"type":"array","items":{"type":"object","properties":{"title":{"type":"string"},"date_ts":{"type":"integer"},"session_id":{"type":"string"}},"required":["title","date_ts","session_id"]}}},"required":["signature","cause","harness","project_root","model","support_count","max_value","sample_sessions"]}}},"required":["days","min_support","clusters"]}`},
	{type = "rejection_list", data_schema = `{"type":"object","properties":{"count":{"type":"integer","minimum":0},"entries":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"signature":{"type":"string"},"target_surface":{"type":"string"},"scope_key":{"type":"string"},"summary":{"type":"string"},"reason":{"type":"string"},"created_ts":{"type":"integer"}},"required":["id","signature","target_surface","scope_key","summary","reason","created_ts"]}}},"required":["count","entries"]}`},
	{type = "rejection_restore", data_schema = `{"type":"object","properties":{"restored":{"type":"boolean"},"id":{"type":"string"},"signature":{"type":"string"},"target_surface":{"type":"string"}},"required":["restored","id","signature","target_surface"]}`},
	{type = "proposal_list", data_schema = `{"type":"object","properties":{"count":{"type":"integer","minimum":0},"proposals":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string"},"signature":{"type":"string"},"scope_key":{"type":"string"},"scope_projects":{"type":"string"},"scope_harnesses":{"type":"string"},"scope_models":{"type":"string"},"session_id":{"type":"string"},"summary":{"type":"string"},"why":{"type":"string"},"current_body_hash":{"type":"string"},"patch_review":{"type":"string"},"patch_receipt":{"type":"string"},"mem_target":{"type":"string"},"mem_refs":{"type":"string"},"supersedes_id":{"type":"string"},"suggested_scope":{"type":"string"},"seen_sessions":{"type":"integer","minimum":1},"similar_to":{"type":"string"},"conflict_note":{"type":"string"},"delivery":{"type":"string"},"target_file":{"type":"string"},"preview":{"type":"string"},"capacity_note":{"type":"string"},"loaded_target_file":{"type":"string"},"loaded_capacity_note":{"type":"string"},"loaded_preview":{"type":"string"},"target_locked":{"type":"boolean"},"policy_kind":{"type":"string"},"policy_rule":{"type":"string"},"policy_threshold":{"type":"integer","minimum":0},"policy_shadow_mode":{"type":"boolean"},"policy_shadow_days":{"type":"integer","minimum":0},"created_ts":{"type":"integer"}},"required":["id","kind","signature","scope_key","summary","created_ts"]}}},"required":["count","proposals"]}`},
	{type = "proposal_approve", data_schema = `{"type":"object","properties":{"approved":{"type":"boolean"},"id":{"type":"string"},"kind":{"type":"string"},"scope_projects":{"type":"string"},"scope_harnesses":{"type":"string"},"scope_models":{"type":"string"},"detail":{"type":"string"},"warning":{"type":"string"}},"required":["approved","id","kind"]}`},
	{type = "proposal_dismiss", data_schema = `{"type":"object","properties":{"dismissed":{"type":"boolean"},"id":{"type":"string"},"remembered":{"type":"boolean"},"rejection_id":{"type":"string"}},"required":["dismissed","id","remembered"]}`},
	{type = "policy_list", data_schema = `{"type":"object","properties":{"count":{"type":"integer","minimum":0},"policies":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["error_streak_redirect","exact_retry_blocker","command_guard"]},"rule":{"type":"string","enum":["prefer_rg_over_grep","prefer_fd_over_find","require_tests_before_push","no_foreground_sleep"]},"enabled":{"type":"boolean"},"threshold":{"type":"integer","minimum":1},"max_triggers_per_session":{"type":"integer","minimum":1,"maximum":10},"scope_projects":{"type":"string"},"scope_harnesses":{"type":"string"},"scope_models":{"type":"string"},"shadow_mode":{"type":"boolean"},"shadow_until_ts":{"type":"integer","minimum":0},"shadow_active":{"type":"boolean"},"shadow_hits_7d":{"type":"integer","minimum":0},"shadow_summary":{"type":"string"},"why":{"type":"string"},"created_by":{"type":"string"},"created_ts":{"type":"integer"},"updated_ts":{"type":"integer"},"nudge_text":{"type":"string"}},"required":["id","kind","enabled","threshold","max_triggers_per_session","scope_harnesses","nudge_text"]}}},"required":["count","policies"]}`},
	{type = "policy_active", data_schema = `{"type":"object","properties":{"policies":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["error_streak_redirect","exact_retry_blocker","command_guard"]},"rule":{"type":"string","enum":["prefer_rg_over_grep","prefer_fd_over_find","require_tests_before_push","no_foreground_sleep"]},"threshold":{"type":"integer","minimum":1},"max_triggers_per_session":{"type":"integer","minimum":1,"maximum":10},"shadow_mode":{"type":"boolean"},"shadow_until_ts":{"type":"integer","minimum":0},"nudge_text":{"type":"string"}},"required":["id","kind","threshold","max_triggers_per_session","nudge_text"]}}},"required":["policies"]}`},
	{type = "policy_set", data_schema = `{"type":"object","properties":{"policy":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["error_streak_redirect","exact_retry_blocker","command_guard"]},"rule":{"type":"string","enum":["prefer_rg_over_grep","prefer_fd_over_find","require_tests_before_push","no_foreground_sleep"]},"enabled":{"type":"boolean"},"threshold":{"type":"integer","minimum":1},"max_triggers_per_session":{"type":"integer","minimum":1,"maximum":10},"scope_projects":{"type":"string"},"scope_harnesses":{"type":"string"},"scope_models":{"type":"string"},"shadow_mode":{"type":"boolean"},"shadow_until_ts":{"type":"integer","minimum":0},"why":{"type":"string"},"created_by":{"type":"string"},"created_ts":{"type":"integer"},"updated_ts":{"type":"integer"},"nudge_text":{"type":"string"}},"required":["id","kind","enabled","threshold","max_triggers_per_session","scope_harnesses","nudge_text"]}},"required":["policy"]}`},
	{type = "policy_trigger_record", data_schema = `{"type":"object","properties":{"recorded":{"type":"boolean"},"policy_id":{"type":"string"},"kind":{"type":"string"},"triggers_in_session":{"type":"integer","minimum":1},"auto_paused":{"type":"boolean"},"capped":{"type":"boolean"},"shadow":{"type":"boolean"},"notice":{"type":"string"}},"required":["recorded","policy_id","kind","triggers_in_session","auto_paused","notice"]}`},
	{type = "policy_check", data_schema = `{"type":"object","properties":{"total_sessions":{"type":"integer","minimum":0},"would_fire":{"type":"integer","minimum":0},"clean_sessions":{"type":"integer","minimum":0},"enough_data":{"type":"boolean"},"summary_text":{"type":"string"}},"required":["total_sessions","would_fire","clean_sessions","enough_data","summary_text"]}`},
	{type = "policy_suggest", data_schema = `{"type":"object","properties":{"checked_clusters":{"type":"integer","minimum":0},"staged":{"type":"integer","minimum":0},"already_pending":{"type":"integer","minimum":0},"skipped_rejected":{"type":"integer","minimum":0},"skipped_covered":{"type":"integer","minimum":0}},"required":["checked_clusters","staged","already_pending","skipped_rejected","skipped_covered"]}`},
	{type = "synthesis_run", data_schema = `{"type":"object"}`},
	{type = "atlas_investigate", data_schema = `{"type":"object"}`},
	// Self-Improving Harness v3 PR 7 (atlas_fix_session.odin, fix_worktree.odin, atlas_cases.odin, atlas_runner.odin)
	{type = "atlas_fix_session_preview", data_schema = `{"type":"object","properties":{"case_id":{"type":"string"},"prompt":{"type":"string"},"prompt_hash":{"type":"string"},"submits":{"type":"boolean","const":false},"core_stamped":{"type":"boolean"},"target_kind":{"type":"string"},"target_name":{"type":"string"},"project_id":{"type":"integer","minimum":0},"suggested_project_id":{"type":"integer","minimum":0},"projects":{"type":"array","items":{"type":"object","properties":{"project_id":{"type":"integer","minimum":1},"label":{"type":"string"},"remembered":{"type":"boolean"}},"required":["project_id","label","remembered"]}},"isolate":{"type":"object","properties":{"ready":{"type":"boolean"},"repo_common_dir":{"type":"string"},"base_branch":{"type":"string"},"base_sha":{"type":"string"},"branch":{"type":"string"},"destination":{"type":"string"},"reason":{"type":"string"},"prior_state":{"type":"string"},"prior_error":{"type":"string"}},"required":["ready"]}},"required":["case_id","prompt","prompt_hash","submits","target_kind","target_name","suggested_project_id","projects"]}`},
	{type = "atlas_fix_session_open", created_id = true, data_schema = `{"type":"object","properties":{"case_id":{"type":"string"},"project_id":{"type":"integer","minimum":1},"session":{"type":"integer","minimum":1},"tab_id":{"type":"integer","minimum":1},"pi_session_id":{"type":"string"},"prompt_hash":{"type":"string"},"submits":{"type":"boolean","const":false},"isolated":{"type":"boolean"},"worktree_path":{"type":"string"},"branch":{"type":"string"},"base_sha":{"type":"string"}},"required":["case_id","project_id","prompt_hash","submits"]}`},
	{type = "atlas_case_issue_draft", data_schema = `{"type":"object","properties":{"case_id":{"type":"string"},"title":{"type":"string"},"body":{"type":"string"},"posted":{"type":"boolean","const":false}},"required":["case_id","title","body","posted"]}`},
	{type = "atlas_health_retry", data_schema = `{"type":"object","properties":{"retried":{"type":"boolean"},"was_paused":{"type":"boolean"},"model":{"type":"string"},"kind":{"type":"string","enum":["ok","auth","failures","provider"]}},"required":["retried","was_paused","model","kind"]}`},
}

@(private = "file")
command_result_meta :: proc(type: string) -> (Command_Result_Meta, bool) {
	for m in COMMAND_RESULT_META do if m.type == type do return m, true
	return {}, false
}

// The JSON Schema (draft 2020-12) for one command's Result envelope.
command_result_schema_json :: proc(s: Command_Spec, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	write_command_result_schema(&b, s)
	return strings.to_string(b)
}

write_command_result_schema :: proc(b: ^strings.Builder, s: Command_Spec) {
	meta, _ := command_result_meta(s.type)
	strings.write_string(b, `{"$schema":"` + JSON_SCHEMA_DRAFT + `","type":"object","properties":{"ok":{"type":"boolean"},"error":{"type":"string"}`)
	if meta.created_id {
		strings.write_string(b, `,"created_id":{"type":"integer","minimum":0}`)
	}
	if s.long_running {
		strings.write_string(b, `,"pending":{"type":"boolean"}`)
	}
	if s.confirm != nil {
		strings.write_string(b, `,"needs_confirmation":{"type":"object","properties":{"token":{"type":"string"},"summary":{"type":"string"},"by":{"type":"string","enum":["user","caller"]},"id":{"type":"integer","minimum":0}},"required":["summary","by"]}`)
	}
	if meta.data_schema != "" {
		strings.write_string(b, `,"data":`)
		strings.write_string(b, meta.data_schema)
	}
	strings.write_string(b, `},"required":["ok"]}`)
}

// ---- Concrete examples ----

Command_Example_Override :: struct {
	type:    string,
	example: string,
}

// Idiomatic examples for commands whose wire args are optional alternatives or rich objects.
COMMAND_EXAMPLE_OVERRIDES := [?]Command_Example_Override {
	{type = "describe", example = `{"type":"describe","command":"close_tab"}`},
	{type = "focus_pane", example = `{"type":"focus_pane","direction":"right"}`},
	{type = "set_layout", example = `{"type":"set_layout","left_open":true}`},
	{type = "set_pinned", example = `{"type":"set_pinned","project_id":1,"pinned":true}`},
	{type = "set_hidden", example = `{"type":"set_hidden","project_id":1,"hidden":false}`},
	{type = "set_unread", example = `{"type":"set_unread","tab_id":1,"unread":false}`},
	{type = "set_filter", example = `{"type":"set_filter","text":"deckhand"}`},
	{type = "delete_path", example = `{"type":"delete_path","path":"/path/to/project/tmp.txt"}`},
	{type = "new_app_tab", example = `{"type":"new_app_tab","name":"sandbox"}`},
	{type = "app_input", example = `{"type":"app_input","tab_id":1,"events":[{"event":"key","action":"down","key":"w"}]}`},
	{type = "app_call", example = `{"type":"app_call","tab_id":1,"method":"tab.describe","params":{}}`},
	{type = "browser_click", example = `{"type":"browser_click","tab_id":1,"selector":"ref=e1"}`},
	{type = "browser_scroll", example = `{"type":"browser_scroll","tab_id":1,"dy":400}`},
	{type = "browser_select", example = `{"type":"browser_select","tab_id":1,"selector":"select#size","label":"Large"}`},
	{type = "browser_hover", example = `{"type":"browser_hover","tab_id":1,"selector":"nav > a"}`},
	{type = "browser_upload", example = `{"type":"browser_upload","tab_id":1,"selector":"input[type=file]","paths":["/path/to/file.txt"]}`},
	{type = "browser_wait", example = `{"type":"browser_wait","tab_id":1,"for":"load"}`},
	{type = "set_notifications", example = `{"type":"set_notifications","macos":{"waiting":"always"},"sound":{"waiting":"tink"}}`},
	{type = "new_claude_tab", example = `{"type":"new_claude_tab","project_id":1}`},
	{type = "add_antigravity_account", example = `{"type":"add_antigravity_account","name":"work","method":"oauth-personal"}`},
	{type = "job_create", example = `{"type":"job_create","name":"daily-check","schedule":"0 9 * * *","prompt":"Check status"}`},
	{type = "notifications_mark_read", example = `{"type":"notifications_mark_read","all":true}`},
	{type = "set_job_limits", example = `{"type":"set_job_limits","max_cost":2.0,"timeout":600}`},
	{type = "claude.background", example = `{"type":"claude.background","event":"snapshot","tasks":[{"id":"t1","kind":"shell","status":"running"}]}`},
	{type = "set_split", example = `{"type":"set_split","split":1,"ratio":0.5}`},
	{type = "memory_search", example = `{"type":"memory_search","query":"sqlite wal","limit":5}`},
	{type = "memory_open", example = `{"type":"memory_open","id":"mem_0123456789abcdef","before":2,"after":2}`},
	{type = "memory_sessions", example = `{"type":"memory_sessions","harness":"pi","limit":20}`},
	{type = "memory_read_session", example = `{"type":"memory_read_session","session_id":"sess_0123456789abcdef","from_turn":1,"to_turn":20}`},
	{type = "memory_query", example = `{"type":"memory_query","sql":"SELECT harness, count(*) AS sessions FROM sessions GROUP BY harness","limit":20}`},
	{type = "memory_describe", example = `{"type":"memory_describe"}`},
	{type = "memory_write", example = `{"type":"memory_write","op":"add","target":"memory","kind":"fact","source":"agent","text":"Uses git worktrees for isolated changes"}`},
	{type = "remember", example = `{"type":"remember","target":"user","text":"Prefers concise diffs"}`},
	{type = "memory_loaded", example = `{"type":"memory_loaded"}`},
	{type = "memory_list", example = `{"type":"memory_list","tier":"loaded","limit":50}`},
	{type = "memory_curate", example = `{"type":"memory_curate","op":"lock","id":"mem_a1b2c3d4","version":1}`},
	{type = "skill_list", example = `{"type":"skill_list"}`},
	{type = "skill_write", example = `{"type":"skill_write","op":"add","name":"deploy-check","description":"Verify deploy health","body":"1. Run ` + "`curl -sf http://localhost:8080/health`" + ` and verify exit 0.\n2. Run ` + "`git status`" + ` and check clean tree.\n\n## Error Recovery\n| Error | Recovery |\n| --- | --- |\n| HTTP 503 | Inspect service logs with ` + "`journalctl -u app -n 50`" + ` and restart unit |\n"}`},
	{type = "skill_lint", example = `{"type":"skill_lint","content":"---\nname: deploy-check\ndescription: Verify deploy health\n---\n1. Run ` + "`make test`" + ` and verify exit 0.\n2. Run ` + "`git status`" + ` and check clean.\n\n## Error Recovery\n| Error | Recovery |\n| --- | --- |\n| Test fails | Inspect failing test output and fix assertion |\n"}`},
	{type = "skill_graduate", example = `{"type":"skill_graduate","name":"deploy-check","pinned":true}`},
	{type = "skill_verify", example = `{"type":"skill_verify","name":"deploy-check","project_root":"/path/to/project","run_checks":false}`},
	{type = "skill_record_use", example = `{"type":"skill_record_use","name":"deploy-check","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.01}`},
	{type = "memory_recall", example = `{"type":"memory_recall","prompt":"check deploy health before release","limit":3}`},
	{type = "set_prompt_recall", example = `{"type":"set_prompt_recall","on":true}`},
	{type = "set_memory_cross_project", example = `{"type":"set_memory_cross_project","on":true}`},
	{type = "mod.command", example = `{"type":"mod.command","args":{"key":"value"}}`},
	{type = "mod.action", example = `{"type":"mod.action","mod_id":"example","action_id":"refresh"}`},
	{type = "papercut_report", example = `{"type":"papercut_report","target_kind":"tool","target_name":"rg","what_tried":"rg --foo","expected":"matches","actual":"unknown flag"}`},
	{type = "papercut_list", example = `{"type":"papercut_list","limit":20}`},
	{type = "review_digest", example = `{"type":"review_digest","harness":"pi"}`},
	{type = "review_run", example = `{"type":"review_run","dry_run":true}`},
	{type = "set_atlas_model", example = `{"type":"set_atlas_model","model":"anthropic/claude-haiku-4-5"}`},
	{type = "set_review_model", example = `{"type":"set_review_model","model":"anthropic/claude-haiku-4-5"}`},
	{type = "set_investigator_model", example = `{"type":"set_investigator_model","model":"anthropic/claude-opus-4-1"}`},
	{type = "atlas_overview", example = `{"type":"atlas_overview"}`},
	{type = "atlas_problems", example = `{"type":"atlas_problems","days":14,"limit":20}`},
	{type = "atlas_investigate", example = `{"type":"atlas_investigate","case_id":"case_tool_0123456789ab"}`},
	{type = "curator_report", example = `{"type":"curator_report"}`},
	{type = "rule_list", example = `{"type":"rule_list","status":"pending"}`},
	{type = "rule_propose", example = `{"type":"rule_propose","target_kind":"global","target_file":"AGENTS.md","add_lines":["- Run build.sh test before committing."],"evidence":"Caught regression twice","target_friction":"untested-commits","baseline_rate":0.25}`},
	{type = "rule_approve", example = `{"type":"rule_approve","proposal_id":"rulep_01234567"}`},
	{type = "rule_prune", example = `{"type":"rule_prune","min_age_days":90}`},
	{type = "rule_drift_lint", example = `{"type":"rule_drift_lint"}`},
	{type = "instructions_get", example = `{"type":"instructions_get"}`},
	{type = "instructions_set", example = `{"type":"instructions_set","target":"pi","mode":"append","text":"# pi rules\n- Run tests.\n"}`},
	{type = "instructions_adopt", example = `{"type":"instructions_adopt","source_path":"/Users/alice/.claude/CLAUDE.md","target":"claude","mode":"append","archive_source":false,"expected_digest":""}`},
	{type = "adoption_list", example = `{"type":"adoption_list"}`},
	{type = "adoption_restore", example = `{"type":"adoption_restore","id":"adopt_01234567","remove_deckhand_copy":false,"force_overwrite":false}`},
	{type = "adoption_purge", example = `{"type":"adoption_purge","id":"rm_01234567"}`},
	{type = "subagent_profiles_get", example = `{"type":"subagent_profiles_get"}`},
	{type = "subagent_profile_set", example = `{"type":"subagent_profile_set","role":"reviewer","text":"Focus on concurrency races and error paths.\n"}`},
	{type = "subagent_profile_create", example = `{"type":"subagent_profile_create","slug":"security-auditor","template":"security-auditor"}`},
	{type = "subagent_profile_clone", example = `{"type":"subagent_profile_clone","source_role":"reviewer","target_slug":"api-reviewer"}`},
	{type = "subagent_profile_delete", example = `{"type":"subagent_profile_delete","role":"api-reviewer"}`},
	{type = "subagent_profile_archive", example = `{"type":"subagent_profile_archive","role":"api-reviewer","archived":true}`},
	{type = "subagent_profile_purge", example = `{"type":"subagent_profile_purge","role":"api-reviewer"}`},
	{type = "subagent_adopt", example = `{"type":"subagent_adopt","source_path":"/Users/alice/.claude/agents/sec-scan.md","archive_native":false}`},
	{type = "subagents_adopt_all", example = `{"type":"subagents_adopt_all","archive_native":false}`},
	{type = "skills_inventory", example = `{"type":"skills_inventory"}`},
	{type = "skill_set_scope", example = `{"type":"skill_set_scope","name":"deploy-check","harnesses":"pi,claude","projects":"","allow_atlas_patches":false,"expected_version":1}`},
	{type = "skill_trust_assets", example = `{"type":"skill_trust_assets","name":"deploy-check"}`},
	{type = "skill_adopt", example = `{"type":"skill_adopt","source_path":"/Users/alice/.agents/skills/deploy-check","archive_source":false,"expected_digest":""}`},
	{type = "skills_adopt_all", example = `{"type":"skills_adopt_all","archive_source":false,"cleanup_symlinks":false,"expected_digest":""}`},
	{type = "skills_trust_all", example = `{"type":"skills_trust_all"}`},
	{type = "skill_remove", example = `{"type":"skill_remove","kind":"deckhand","name":"deploy-check","expected_version":1}`},
	{type = "skill_purge", example = `{"type":"skill_purge","name":"deploy-check","expected_version":3}`},
	{type = "projects_forget_missing", example = `{"type":"projects_forget_missing"}`},
	{type = "agents_md_propose", example = `{"type":"agents_md_propose","project_root":"/path/to/project","apply":false,"max_items":10}`},
	{type = "loop_findings_list", example = `{"type":"loop_findings_list","include_closed":true}`},
	{type = "loop_finding_get", example = `{"type":"loop_finding_get","id":"f_0123456789ab"}`},
	{type = "loop_finding_decide", example = `{"type":"loop_finding_decide","id":"f_0123456789ab","v":1,"kind":"later"}`},
	{type = "loop_finding_fix", example = `{"type":"loop_finding_fix","id":"f_0123456789ab","v":1,"action":"fix"}`},
	{type = "loop_finding_merge_preview", example = `{"type":"loop_finding_merge_preview","id":"f_0123456789ab","v":2}`},
	{type = "loop_finding_merge_confirm", example = `{"type":"loop_finding_merge_confirm","id":"f_0123456789ab","v":2,"merge_token":"0123456789abcdef"}`},
	{type = "atlas_cases_list", example = `{"type":"atlas_cases_list","status":"observed","limit":50}`},
	{type = "atlas_case_get", example = `{"type":"atlas_case_get","case_id":"case_pc_0123456789ab"}`},
	{type = "atlas_case_mute", example = `{"type":"atlas_case_mute","case_id":"case_pc_0123456789ab","days":30,"reason":"known noise"}`},
	{type = "atlas_case_unmute", example = `{"type":"atlas_case_unmute","case_id":"case_pc_0123456789ab"}`},
	{type = "atlas_case_resolve", example = `{"type":"atlas_case_resolve","case_id":"case_pc_0123456789ab"}`},
	{type = "atlas_fix_session_preview", example = `{"type":"atlas_fix_session_preview","case_id":"case_pc_0123456789ab","project_id":3}`},
	{type = "atlas_fix_session_open", example = `{"type":"atlas_fix_session_open","case_id":"case_pc_0123456789ab","project_id":3,"expected_prompt_hash":"9f2c0e…"}`},
	{type = "atlas_case_issue_draft", example = `{"type":"atlas_case_issue_draft","case_id":"case_pc_0123456789ab"}`},
	{type = "atlas_health_retry", example = `{"type":"atlas_health_retry"}`},
	{type = "session_clusters", example = `{"type":"session_clusters","days":30,"min_support":2}`},
	{type = "rejection_list", example = `{"type":"rejection_list"}`},
	{type = "rejection_restore", example = `{"type":"rejection_restore","id":"rej_01234567"}`},
	{type = "proposal_list", example = `{"type":"proposal_list"}`},
	{type = "proposal_approve", example = `{"type":"proposal_approve","id":"prop_01234567"}`},
	{type = "proposal_dismiss", example = `{"type":"proposal_dismiss","id":"prop_01234567","remember":true,"reason":"too noisy"}`},
	{type = "policy_list", example = `{"type":"policy_list"}`},
	{type = "policy_active", example = `{"type":"policy_active","model":"qwen3.5-35b-a3b"}`},
	{type = "policy_set", example = `{"type":"policy_set","id":"pol_err_streak","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"scope_harnesses":"pi"}`},
	{type = "policy_trigger_record", example = `{"type":"policy_trigger_record","policy_id":"pol_err_streak","triggers_in_session":1,"auto_paused":false}`},
	{type = "policy_check", example = `{"type":"policy_check","kind":"error_streak_redirect","threshold":3,"days":30}`},
	{type = "policy_suggest", example = `{"type":"policy_suggest","days":30,"min_support":2}`},
	{type = "synthesis_run", example = `{"type":"synthesis_run","dry_run":true}`},
}

// Concrete valid JSON command object string for any non-Internal command (temp allocator).
command_example_json :: proc(name: string, allocator := context.temp_allocator) -> (string, bool) {
	for ex in COMMAND_EXAMPLE_OVERRIDES do if ex.type == name do return strings.clone(ex.example, allocator), true
	i, ok := command_by_name[name]
	if !ok do return "", false
	info := &command_infos[i]
	b := strings.builder_make(allocator)
	strings.write_string(&b, `{"type":`)
	json_quote(&b, info.name)
	for &f in info.fields {
		if f.skip || f.no_parse || f.ui do continue
		if f.codec != "" && example_write_codec(&b, &f) do continue
		example_write_field(&b, &f)
	}
	strings.write_byte(&b, '}')
	return strings.to_string(b), true
}

@(private = "file")
example_string_for_key :: proc(key: string) -> string {
	switch key {
	case "cwd", "dir", "root", "folder": return "/path/to/project"
	case "path", "from", "to":           return "/path/to/project/README.md"
	case "url":                          return "https://example.com"
	case "command":                      return "get_state"
	case "name", "label", "title":       return "example"
	case "text", "message", "prompt":    return "hello"
	case "selector":                     return "ref=e1"
	case "keys":                         return "Enter"
	case "model":                        return "claude-sonnet"
	case "provider":                     return "anthropic"
	case "address":                      return "127.0.0.1:7433"
	case "target":                       return "devbox"
	case "query":                        return "main"
	case "panel":                        return "status"
	case "topic":                        return "log"
	case "method":                       return "tab.describe"
	case "widget":                       return ""
	case "against":                      return "head"
	case "what":                         return "note"
	case "op":                           return "open"
	case "state":                        return "idle"
	case "event":                        return "created"
	case "for":                          return "load"
	case "flags":                        return ""
	case "data":                         return "aGVsbG8="
	case "token", "nonce":               return "tok-example"
	case "pi_session_id", "session_id", "claude_session_id": return "session-1"
	case "job", "id", "task_id", "attachment_id", "account", "run": return "1"
	}
	return "example"
}

@(private = "file")
example_write_field :: proc(b: ^strings.Builder, f: ^Cmd_Field) {
	ti := f.ti
	if u, is := runtime.type_info_base(ti).variant.(runtime.Type_Info_Union); is && len(u.variants) == 1 && !u.no_nil {
		return // Maybe(T) is optional
	}
	bt := runtime.type_info_base(ti)
	if f.opt do return
	#partial switch _ in bt.variant {
	case runtime.Type_Info_Float, runtime.Type_Info_Slice:
		return // optional on wire
	}
	strings.write_byte(b, ',')
	json_quote(b, f.key)
	strings.write_byte(b, ':')
	#partial switch t in bt.variant {
	case runtime.Type_Info_Integer:
		v: u64 = 1
		if m, set := f.max.?; set && v > m do v = m
		strings.write_u64(b, v)
	case runtime.Type_Info_Boolean:
		strings.write_string(b, "true")
	case runtime.Type_Info_String:
		json_quote(b, example_string_for_key(f.key))
	case runtime.Type_Info_Enum:
		chosen := ""
		for val, i in t.values {
			name := f.names == nil ? strings.to_lower(t.names[i], context.temp_allocator) : f.names[i64(val) - f.names_min]
			if name != "" {
				chosen = name
				break
			}
		}
		json_quote(b, chosen)
	}
}

@(private = "file")
example_write_codec :: proc(b: ^strings.Builder, f: ^Cmd_Field) -> bool {
	switch f.codec {
	case "enum_of":
		if f.opt do return true
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_byte(b, ':')
		chosen := ""
		for name in f.names do if name != "" {
			chosen = name
			break
		}
		json_quote(b, chosen)
	case "harness_key":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:"pi"`)
	case "pane_dir":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:"right"`)
	case "raw_list":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:[{"event":"key","action":"down","key":"w"}]`)
	case "rows":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:[{"text":"Ready","tone":"success"}]`)
	case "action_items":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:[{"id":"ai-1","title":"Choose strategy","mode":"open","allow_free_text":true,"status":"open"}]`)
	case "todos":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:[{"content":"Write tests","status":"in_progress"}]`)
	case "web_ids":
		strings.write_byte(b, ',')
		json_quote(b, f.key)
		strings.write_string(b, `:[1]`)
	case "act_target", "bell_macos", "bell_sound", "bg_crons", "bg_tasks",
	     "comments", "harness_ct", "harness_status_rules", "has", "images", "int_list", "inverse", "model_word",
	     "mods", "raw", "rect":
		// Optional codecs: omitted unless an override specifies them.
		return true
	case:
		return false
	}
	return true
}

// ---- `describe` response ----

// `describe`'s data: {type, args?, does, who, confirm_class?, long_running, schema, result_schema, example} (temp allocator).
describe_command_json :: proc(s: Command_Spec) -> string {
	b := strings.builder_make(context.temp_allocator)
	w := Jw{b = &b, first = true}
	strings.write_byte(&b, '{')
	write_kv_str :: proc(w: ^Jw, k, v: string) {
		if !w.first do strings.write_byte(w.b, ',')
		w.first = false
		json_quote(w.b, k)
		strings.write_byte(w.b, ':')
		json_quote(w.b, v)
	}
	write_kv_raw :: proc(w: ^Jw, k, raw: string) {
		if !w.first do strings.write_byte(w.b, ',')
		w.first = false
		json_quote(w.b, k)
		strings.write_byte(w.b, ':')
		strings.write_string(w.b, raw)
	}
	write_kv_str(&w, "type", s.type)
	if s.args != "" do write_kv_str(&w, "args", s.args)
	write_kv_str(&w, "does", s.does)
	write_kv_str(&w, "who", enum_wire_name(s.who))
	if c, ok := s.confirm.?; ok do write_kv_str(&w, "confirm_class", enum_wire_name(c))
	write_kv_raw(&w, "long_running", s.long_running ? "true" : "false")
	if schema, ok := command_schema_json(s.type); ok do write_kv_raw(&w, "schema", schema)
	write_kv_raw(&w, "result_schema", command_result_schema_json(s))
	if ex, ok := command_example_json(s.type); ok do write_kv_raw(&w, "example", ex)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}
