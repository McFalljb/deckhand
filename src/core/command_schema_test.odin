package core

// Round-trip and invariant tests for command_schema.odin (issue #191 item 1):
// - Every non-Internal command has a valid JSON Schema, result_schema and example.
// - Every read codec in CMD_CODECS is handled by schema_write_codec.
// - No ui-only, `-`, or noparse field ever appears in any generated schema.
// - Every example parses cleanly via parse_command (not parse_command_ui) with zero leaks.
// - Minimal (required-only) and maximal (all properties) payloads synthesized purely from each
//   command's generated JSON Schema parse cleanly via parse_command with zero leaks.
// - `describe` and enriched `list_commands` enforce identical caller visibility.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:strings"
import "core:testing"
import jg "../jsonguard"

// Synthesizes a JSON value satisfying a JSON Schema node (minimal: required properties only;
// full: all properties populated).
@(private = "file")
synth_from_schema :: proc(b: ^strings.Builder, schema: json.Object, full: bool) {
	if en, has := schema["enum"].(json.Array); has && len(en) > 0 {
		if s, ok := en[0].(json.String); ok {
			json_quote(b, s)
			return
		}
	}
	ty, _ := schema["type"].(json.String)
	switch ty {
	case "string":
		json_quote(b, "x")
	case "integer":
		v: i64 = 1
		if mx, ok := schema["maximum"].(json.Integer); ok && v > mx do v = mx
		if mn, ok := schema["minimum"].(json.Integer); ok && v < mn do v = mn
		strings.write_i64(b, v)
	case "number":
		strings.write_string(b, "1.5")
	case "boolean":
		strings.write_string(b, "true")
	case "array":
		strings.write_byte(b, '[')
		if items, ok := schema["items"].(json.Object); ok {
			synth_from_schema(b, items, full)
		}
		strings.write_byte(b, ']')
	case "object":
		strings.write_byte(b, '{')
		props, has_props := schema["properties"].(json.Object)
		if has_props {
			req_set := make(map[string]bool, context.temp_allocator)
			if req, ok := schema["required"].(json.Array); ok {
				for r in req do if s, is := r.(json.String); is do req_set[s] = true
			}
			n := 0
			for k, pv in props {
				if !full && !(k in req_set) do continue
				po, ok := pv.(json.Object)
				if !ok do continue
				if n > 0 do strings.write_byte(b, ',')
				n += 1
				json_quote(b, k)
				strings.write_byte(b, ':')
				synth_from_schema(b, po, full)
			}
		}
		strings.write_byte(b, '}')
	case:
		strings.write_string(b, "null")
	}
}

@(private = "file")
synth_command_from_schema :: proc(cmd_type: string, schema: json.Object, full: bool) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"type":`)
	json_quote(&b, cmd_type)
	if props, ok := schema["properties"].(json.Object); ok {
		req_set := make(map[string]bool, context.temp_allocator)
		if req, has := schema["required"].(json.Array); has {
			for r in req do if s, is := r.(json.String); is do req_set[s] = true
		}
		for k, pv in props {
			if k == "type" do continue
			if !full && !(k in req_set) do continue
			po, is_o := pv.(json.Object)
			if !is_o do continue
			strings.write_byte(&b, ',')
			json_quote(&b, k)
			strings.write_byte(&b, ':')
			synth_from_schema(&b, po, full)
		}
	}
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

@(private = "file")
expect_parse_clean :: proc(t: ^testing.T, label, want_type, payload: string) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	a := mem.tracking_allocator(&track)
	cmd, err := parse_command(payload, a)
	testing.expectf(t, err == "", "%s (%s): parse_command failed: %s (payload: %s)", want_type, label, err, payload)
	if err == "" {
		testing.expectf(t, command_type(cmd) == want_type, "%s (%s): parsed as %q", want_type, label, command_type(cmd))
		command_free(cmd, a)
	}
	testing.expectf(t, len(track.allocation_map) == 0 && len(track.bad_free_array) == 0, "%s (%s): leaked %d / bad free %d", want_type, label, len(track.allocation_map), len(track.bad_free_array))
}

@(test)
command_schema_coverage_and_codecs :: proc(t: ^testing.T) {
	// Every read codec in CMD_CODECS must be handled by schema_write_codec.
	for c in CMD_CODECS {
		if c.read do testing.expectf(t, schema_has_read_codec(c.name), "CMD_CODECS read codec %q missing from command_schema.odin", c.name)
	}
	// Every COMMAND_RESULT_META row must match a non-Internal command, have no duplicates, and valid data_schema JSON.
	seen_meta := make(map[string]bool, context.temp_allocator)
	for m in COMMAND_RESULT_META {
		spec := command_spec(m.type)
		testing.expectf(t, spec != nil && spec.who != .Internal, "COMMAND_RESULT_META %q is not a non-Internal command", m.type)
		testing.expectf(t, !(m.type in seen_meta), "duplicate COMMAND_RESULT_META entry %q", m.type)
		seen_meta[m.type] = true
		if m.data_schema != "" {
			testing.expectf(t, jg.shape_ok(m.data_schema, spec = .JSON), "COMMAND_RESULT_META %q has invalid data_schema JSON", m.type)
		}
	}
	// Every COMMAND_EXAMPLE_OVERRIDES row must match a non-Internal command and have no duplicates.
	seen_ex := make(map[string]bool, context.temp_allocator)
	for ex in COMMAND_EXAMPLE_OVERRIDES {
		spec := command_spec(ex.type)
		testing.expectf(t, spec != nil && spec.who != .Internal, "COMMAND_EXAMPLE_OVERRIDES %q is not a non-Internal command", ex.type)
		testing.expectf(t, !(ex.type in seen_ex), "duplicate COMMAND_EXAMPLE_OVERRIDES entry %q", ex.type)
		seen_ex[ex.type] = true
	}
	// Every COMMAND_SPECS row: non-Internal has schema, result_schema, example; Internal has no public schema.
	for s in COMMAND_SPECS {
		schema_str, has_schema := command_schema_json(s.type)
		ex_str, has_ex := command_example_json(s.type)
		if s.who == .Internal {
			testing.expectf(t, !has_schema, "Internal command %q must not have a public schema", s.type)
			testing.expectf(t, !has_ex, "Internal command %q must not have a public example", s.type)
			continue
		}
		testing.expectf(t, has_schema, "command %q missing schema", s.type)
		testing.expectf(t, has_ex, "command %q missing example", s.type)
		testing.expectf(t, jg.shape_ok(schema_str, spec = .JSON), "%q schema is not strict JSON: %s", s.type, schema_str)
		res_str := command_result_schema_json(s)
		testing.expectf(t, jg.shape_ok(res_str, spec = .JSON), "%q result_schema is not strict JSON: %s", s.type, res_str)
		testing.expectf(t, jg.shape_ok(ex_str, spec = .JSON), "%q example is not strict JSON: %s", s.type, ex_str)

		v, err := jg.parse_string(schema_str, .JSON, true, context.temp_allocator)
		testing.expectf(t, err == nil, "%q schema parse: %v", s.type, err)
		so := v.(json.Object)
		testing.expect_value(t, so["$schema"].(json.String), JSON_SCHEMA_DRAFT)
		testing.expect_value(t, so["type"].(json.String), "object")
		props, has_props := so["properties"].(json.Object)
		req, has_req := so["required"].(json.Array)
		addl, has_addl := so["additionalProperties"].(json.Boolean)
		testing.expectf(t, has_props && has_req && has_addl && !bool(addl), "%q schema missing required JSON Schema keys", s.type)
		// Item 2: "type":{"const":"<name>"} in properties and "type" first in required
		tp, has_tp := props["type"].(json.Object)
		testing.expectf(t, has_tp, "%q schema.properties missing \"type\"", s.type)
		if has_tp {
			tc, has_tc := tp["const"].(json.String)
			testing.expectf(t, has_tc && string(tc) == s.type, "%q schema.properties.type.const: got %q", s.type, tc)
		}
		testing.expectf(t, len(req) > 0 && req[0].(json.String) == "type", "%q schema.required must start with \"type\"", s.type)

		// Item 3: Validate every key in example against schema.properties and schema.required
		ev, eerr := jg.parse_string(ex_str, .JSON, true, context.temp_allocator)
		if testing.expectf(t, eerr == nil, "%q example parse: %v", s.type, eerr) {
			eo := ev.(json.Object)
			et, has_et := eo["type"].(json.String)
			testing.expectf(t, has_et && string(et) == s.type, "%q example.type mismatch: %q", s.type, et)
			for ek in eo {
				testing.expectf(t, ek in props, "%q example key %q not declared in schema.properties", s.type, ek)
			}
			for r in req {
				rk := string(r.(json.String))
				testing.expectf(t, rk in eo, "%q example missing required schema key %q", s.type, rk)
			}
		}
	}
	// Item 4: act_target commands declare dependentRequired: {"x":["y"],"y":["x"]}
	for name in ([]string{"browser_click", "browser_scroll", "browser_hover"}) {
		sc_str, ok := command_schema_json(name)
		testing.expectf(t, ok, "missing schema for %s", name)
		sv, err := jg.parse_string(sc_str, .JSON, true, context.temp_allocator)
		if testing.expectf(t, err == nil, "%s parse: %v", name, err) {
			dr, has_dr := sv.(json.Object)["dependentRequired"].(json.Object)
			testing.expectf(t, has_dr, "%s schema missing dependentRequired for act_target x/y", name)
			if has_dr {
				xa, xok := dr["x"].(json.Array)
				ya, yok := dr["y"].(json.Array)
				testing.expectf(t, xok && len(xa) == 1 && xa[0].(json.String) == "y", "%s dependentRequired.x must be [\"y\"]", name)
				testing.expectf(t, yok && len(ya) == 1 && ya[0].(json.String) == "x", "%s dependentRequired.y must be [\"x\"]", name)
			}
		}
	}
	ct_str, _ := command_schema_json("close_tab")
	ct_v, _ := jg.parse_string(ct_str, .JSON, true, context.temp_allocator)
	testing.expect(t, !("dependentRequired" in ct_v.(json.Object)), "close_tab should not have dependentRequired")
	free_all(context.temp_allocator)
}

@(test)
command_schema_excludes_ui_skip_and_noparse :: proc(t: ^testing.T) {
	checked_hidden := 0
	for &info in command_infos {
		if !info.parsed do continue
		schema_str, ok := command_schema_json(info.name)
		testing.expectf(t, ok, "missing schema for %s", info.name)
		v, err := jg.parse_string(schema_str, .JSON, true, context.temp_allocator)
		if !testing.expectf(t, err == nil, "%s schema parse: %v", info.name, err) do continue
		so := v.(json.Object)
		props := so["properties"].(json.Object)
		req := so["required"].(json.Array)
		for &f in info.fields {
			if !(f.ui || f.skip || f.no_parse) do continue
			checked_hidden += 1
			// Skip if another visible field shares the same wire key (none should, but check by field name/key)
			testing.expectf(t, !(f.key in props), "security invariant violated: %s.%s (key %q, ui=%v skip=%v noparse=%v) leaked into schema.properties", info.name, f.name, f.key, f.ui, f.skip, f.no_parse)
			for r in req {
				testing.expectf(t, r.(json.String) != f.key, "security invariant violated: %s.%s leaked into schema.required", info.name, f.name)
			}
		}
	}
	testing.expect(t, checked_hidden >= 3, "verified ui/skip/noparse fields exist and are excluded")
	// Explicit spot checks for known ui-only fields
	fs, _ := command_schema_json("focus_session")
	fsv, _ := jg.parse_string(fs, .JSON, true, context.temp_allocator)
	testing.expect(t, !("reopen" in fsv.(json.Object)["properties"].(json.Object)), "focus_session schema must not expose ui-only reopen")
	cs, _ := command_schema_json("close_session")
	csv, _ := jg.parse_string(cs, .JSON, true, context.temp_allocator)
	testing.expect(t, !("ask" in csv.(json.Object)["properties"].(json.Object)), "close_session schema must not expose ui-only ask")
	free_all(context.temp_allocator)
}

@(test)
command_schema_examples_and_synthesis_roundtrip :: proc(t: ^testing.T) {
	count := 0
	for s in COMMAND_SPECS {
		if s.who == .Internal do continue
		count += 1
		// 1. Concrete example parses cleanly via parse_command (NOT parse_command_ui)
		ex, ok := command_example_json(s.type)
		testing.expectf(t, ok, "%s: missing example", s.type)
		expect_parse_clean(t, "example", s.type, ex)

		// 2. Minimal (required-only) and maximal (all properties) synthesized from generated JSON Schema parse cleanly
		schema_str, sok := command_schema_json(s.type)
		testing.expectf(t, sok, "%s: missing schema", s.type)
		v, err := jg.parse_string(schema_str, .JSON, true, context.temp_allocator)
		if !testing.expectf(t, err == nil, "%s schema parse: %v", s.type, err) do continue
		so := v.(json.Object)
		min_payload := synth_command_from_schema(s.type, so, false)
		full_payload := synth_command_from_schema(s.type, so, true)
		expect_parse_clean(t, "synth-min", s.type, min_payload)
		expect_parse_clean(t, "synth-full", s.type, full_payload)
		free_all(context.temp_allocator)
	}
	testing.expect(t, count > 200, "checked all non-Internal commands")
}

@(test)
describe_and_list_commands_visibility :: proc(t: ^testing.T) {
	// Unknown and Internal commands are refused cleanly.
	for bad in ([]string{"", "no_such_command", "tab_exited", "restore_session", "bridge_done"}) {
		r := run_command(Describe{command = bad}, {kind = .UI})
		testing.expectf(t, !r.ok && r.error != "", "describe %q should fail cleanly", bad)
	}
	// Describe returns all required fields for a valid command.
	r := run_command(Describe{command = "close_tab"}, {kind = .Control})
	testing.expectf(t, r.ok, "describe close_tab: %s", r.error)
	testing.expect_value(t, json_path(r.data, "type"), "close_tab")
	testing.expect_value(t, json_path(r.data, "who"), "anyone")
	testing.expect_value(t, json_path(r.data, "confirm_class"), "tab_close")
	testing.expect_value(t, json_path(r.data, "long_running"), "false")
	testing.expect_value(t, json_path(r.data, "schema.type"), "object")
	testing.expect_value(t, json_path(r.data, "schema.properties.tab_id.type"), "integer")
	testing.expect_value(t, json_path(r.data, "result_schema.type"), "object")
	testing.expect_value(t, json_path(r.data, "example.type"), "close_tab")

	// Caller visibility matches list_commands across caller kinds (including hub and web).
	callers := [?]Caller {
		{kind = .UI},
		{kind = .UI, hub = true},
		{kind = .UI, web = true},
		{kind = .Control},
		{kind = .Script},
		{kind = .Panel, tab_id = 1, claude = false},
		{kind = .Panel, tab_id = 1, claude = true},
	}
	// Explicit hub and web gate checks (Item 5)
	for cmd_name in ([]string{"machine_add", "set_machines_reachable", "web_pair", "set_harness_model", "set_project_harness", "reset_project_harnesses"}) {
		testing.expectf(t, !run_command(Describe{command = cmd_name}, {kind = .UI, hub = true}).ok, "hub caller must not describe User_Here command %s", cmd_name)
		testing.expectf(t, !run_command(Describe{command = cmd_name}, {kind = .UI, web = true}).ok, "web caller must not describe %s", cmd_name)
	}
	testing.expect(t, run_command(Describe{command = "get_state"}, {kind = .UI, hub = true}).ok, "hub caller may describe get_state")
	testing.expect(t, run_command(Describe{command = "get_state"}, {kind = .UI, web = true}).ok, "web caller may describe get_state")
	for caller in callers {
		lr := run_command(List_Commands{}, caller)
		testing.expect(t, lr.ok, "list_commands ok")
		v, err := jg.parse_string(lr.data, .JSON, true, context.temp_allocator)
		if !testing.expectf(t, err == nil, "list_commands JSON: %v", err) do continue
		cmds := v.(json.Object)["commands"].(json.Array)
		listed := make(map[string]bool, context.temp_allocator)
		for item in cmds {
			co := item.(json.Object)
			name := co["type"].(json.String)
			listed[name] = true
			// Enriched list_commands includes schema inline.
			sc, has_sc := co["schema"].(json.Object)
			testing.expectf(t, has_sc && sc["type"].(json.String) == "object", "%s in list_commands missing schema", name)
		}
		for s in COMMAND_SPECS {
			dr := run_command(Describe{command = s.type}, caller)
			want_ok := s.type in listed
			testing.expectf(t, dr.ok == want_ok, "caller %v describe %s: got ok=%v, want %v", caller.kind, s.type, dr.ok, want_ok)
		}
		free_all(context.temp_allocator)
	}
}
