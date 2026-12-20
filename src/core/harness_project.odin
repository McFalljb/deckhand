package core

// Like the catalog, project launch choices belong to the Mac's data directory,
// keyed by the local workspace folder. Never trust launch flags from a checkout.
// A separate ledger item keeps browser-authorized catalog undo from changing them.
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import jg "../jsonguard"

Reset_Project_Harnesses :: struct {}

Set_Project_Harness :: struct {
	project_id: u64,
	harness:    Harness `cmd:"names=harness,codec=harness_key"`,
	field:      string,
	value:      string `cmd:"omit,log=bytes,full"`,
	confirm:    string `cmd:"omit,red=token"`,
}

PROJECT_HARNESS_LEDGER :: "setup:project-harnesses"

Project_Harness :: struct {
	workspace, harness: string,
	account:            string, // configured folder, stable across label changes
	model, thinking, flags: string,
}

Project_Harness_File :: struct {
	v:       int,
	choices: [dynamic]Project_Harness,
}

project_harness_check :: proc(h: Harness, x: Project_Harness) -> string {
	if why := harness_model_check(h, x.model, x.thinking); why != "" do return why
	if len(x.flags) > FLAGS_TEXT_MAX || strings.contains_any(x.flags, "\x00\r\n") do return "use one line of launch options"
	options, err := flags_split(x.flags)
	if err != "" do return err
	if why := harness_args_check(h, options); why != "" do return why
	if len(harness_options(h, options)) != len(options) do return "set model and thinking separately from launch options"
	return harness_args_check(h, harness_model_args(h, x.model, x.thinking, options))
}

@(private = "package")
project_harness_load_disk :: proc(path: string, allocator := context.temp_allocator) -> (f: Project_Harness_File, text: string, exists: bool, err: string) {
	raw: string
	raw, exists, err = w08_read(path)
	if allocator != context.temp_allocator {
		text = strings.clone(raw, allocator)
		err = strings.clone(err, allocator)
	} else {
		text = raw
	}
	f.v = 1
	if err != "" || !exists do return
	f, err = project_harness_decode(raw, allocator)
	return
}

project_harness_load :: proc(fresh := false) -> (f: Project_Harness_File, write: W08_Write, err: string) {
	when ODIN_TEST {project_harness_loads += 1}
	return library_project_harness_load(fresh = fresh, allocator = context.temp_allocator)
}

project_harness_decode :: proc(text: string, allocator := context.temp_allocator) -> (f: Project_Harness_File, err: string) {
	if jg.unmarshal_string(text, &f, allocator = allocator) != nil || f.v != 1 || len(f.choices) > CATALOG_MAX_WORKSPACES * len(Harness) {
		return {}, "cannot read project harness settings; file left unchanged"
	}
	for x in f.choices {
		valid := false
		for h in Harness do if x.harness == enum_wire_name(h) {
			valid = project_harness_check(h, x) == ""
			break
		}
		if !valid do return {}, "invalid project harness settings; file left unchanged"
	}
	return
}

project_harness_choice :: proc(rows: []Project_Harness, workspace: string, h: Harness) -> Project_Harness {
	for x in rows do if x.workspace == workspace && x.harness == enum_wire_name(h) do return x
	return {}
}

project_harness_for :: proc(workspace: string, h: Harness, t: ^Term = nil) -> Project_Harness {
	if workspace == "" do return {}
	f, _, err := project_harness_load()
	if err != "" && t != nil do term_note(t, "Couldn't read this project's harness settings · started with defaults")
	return project_harness_choice(f.choices[:], workspace, h)
}

project_harness_reset :: proc() -> (Result, bool) {
	w08_lock()
	defer w08_unlock()
	// Preserve the exact old bytes for Undo, even when they cannot be decoded.
	_, write, err := project_harness_load(fresh = true)
	if err != "" && !write.exists do return fail(err), false
	if !write.exists do return {ok = true, data = `{"change_id":0}`}, false
	return project_harness_save(write, {v = 1}, "reset project harness settings")
}

claude_bypass_warning :: proc(args: []string) -> string {
	for a, i in args {
		name, eq, value := strings.partition(a, "=")
		next := eq == "" && i + 1 < len(args) ? args[i + 1] : ""
		val := eq != "" ? value : next
		switch name {
		case "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions":
			if !(eq != "" && strings.to_lower(value, context.temp_allocator) == "false") {
				return CLAUDE_SKIP_CONFIRM
			}
		case "--permission-mode":
			if val == "bypassPermissions" do return CLAUDE_SKIP_CONFIRM
			if _, warn := claude_mode_label(val); warn {
				return "Save project options that weaken Claude Code permission prompts?"
			}
		case "--allowedTools", "--allowed-tools", "--permission-prompt-tool", "--settings":
			return "Save project options that change Claude Code permission rules or settings?"
		}
	}
	return ""
}

codex_bypass_warning :: proc(args: []string) -> string {
	for a in args {
		name, _, _ := strings.partition(a, "=")
		if name == "--full-auto" do return CODEX_FULL_ACCESS_CONFIRM
	}
	for c in codex_access_choices(args) {
		switch c.what {
		case "bypass", "approve-for-me", "sandbox_workspace_write":
			return CODEX_FULL_ACCESS_CONFIRM
		case "sandbox", "sandbox_mode":
			low := strings.to_lower(c.value, context.temp_allocator)
			if low != "read-only" && low != "workspace-write" do return CODEX_FULL_ACCESS_CONFIRM
		case "approval", "approval_policy":
			low := strings.to_lower(c.value, context.temp_allocator)
			if low != "untrusted" && low != "on-request" do return CODEX_FULL_ACCESS_CONFIRM
		}
	}
	return ""
}

copilot_bypass_warning :: proc(args: []string) -> string {
	for a in args {
		name, _, _ := strings.partition(a, "=")
		if name == "--yolo" || strings.has_prefix(name, "--allow-all") || name == "--no-sandbox" || name == "--allow-tool" {
			return "Save project options that let Copilot run commands and edit files without asking you first?"
		}
	}
	return ""
}

agy_bypass_warning :: proc(args: []string) -> string {
	for a, i in args {
		name, eq, value := strings.partition(a, "=")
		next := eq == "" && i + 1 < len(args) ? args[i + 1] : ""
		val := eq != "" ? value : next
		if name == "--dangerously-skip-permissions" && strings.to_lower(value, context.temp_allocator) != "false" {
			return "Save project options that let Antigravity run commands and edit files without asking you first?"
		}
		if name == "--mode" && strings.to_lower(val, context.temp_allocator) == "auto" {
			return "Save project options that let Antigravity run commands and edit files without asking you first?"
		}
	}
	return ""
}

project_harness_warning :: proc(h: Harness, flags: string) -> string {
	warn := harness_spec(h).bypass_warning
	if warn == nil do return "" // no bypass switch on pi's allowlist
	args, err := flags_split(flags)
	if err != "" do return ""
	return warn(args)
}

project_harness_apply :: proc(c: Set_Project_Harness, caller: Caller) -> (Result, bool) {
	ws, why := catalog_workspace_key(c.project_id)
	if why != "" do return fail(why), false
	if ws == "" || find_project(c.project_id).group != .Projects do return fail("choose a project on this Mac"), false
	w08_lock()
	defer w08_unlock()
	f, write, err := project_harness_load(fresh = true)
	if err != "" do return fail(err), false
	// Seed a real, empty v1 baseline so even the first choice is undoable.
	if !write.exists do write.before, write.seed_empty = w08_encode(f), true
	index := -1
	x := Project_Harness{workspace = ws, harness = enum_wire_name(c.harness)}
	for row, i in f.choices do if row.workspace == ws && row.harness == x.harness {
		index, x = i, row
		break
	}
	value := strings.trim_space(c.value)
	switch c.field {
	case "account":
		if !harness_spec(c.harness).accounts.supports_accounts do return fail("this harness manages its own account"), false
		x.account, err = claude_account_resolve(value, c.harness)
		if err != "" do return fail("choose an account listed for this harness"), false
	case "model": x.model = value
	case "thinking": x.thinking = value
	case "flags": x.flags = value
	case "all":
		if value != "" do return fail("reset takes no value"), false
		x = {}
	case: return fail("choose account, model, thinking, flags or all"), false
	}
	if e := project_harness_check(c.harness, x); e != "" do return fail(e), false
	confirm_changed := false
	asked_bypass := false
	if c.field == "flags" {
		if warning := project_harness_warning(c.harness, x.flags); warning != "" {
			// Permission bypass flags always require explicit human confirmation even under Free.
			r, proceed, changed := confirm_gate(c, .Settings_Write, caller, c.confirm, warning, force_ask = true)
			if !proceed do return r, changed
			confirm_changed = changed
			asked_bypass = true
		}
	}
	if !asked_bypass && ((caller.kind != .UI && caller.kind != .Internal) || c.confirm != "") {
		r, proceed, changed := confirm_gate(c, .Settings_Write, caller, c.confirm, fmt.tprintf("change project %s %s setting?", enum_wire_name(c.harness), c.field))
		if !proceed do return r, changed
		confirm_changed = changed
	}
	if x.account == "" && x.model == "" && x.thinking == "" && x.flags == "" {
		if index < 0 do return {ok = true, data = `{"change_id":0}`}, confirm_changed
		ordered_remove(&f.choices, index)
	} else if index >= 0 {
		f.choices[index] = x
	} else {
		if len(f.choices) >= CATALOG_MAX_WORKSPACES * len(Harness) do return fail("too many project harness settings"), confirm_changed
		if f.choices == nil do f.choices = make([dynamic]Project_Harness, context.temp_allocator)
		append(&f.choices, x)
	}
	res, saved := project_harness_save(write, f, fmt.tprintf("%s · %s", enum_wire_name(c.harness), c.field))
	return res, saved || confirm_changed
}

project_harness_save :: proc(before: W08_Write, f: Project_Harness_File, summary: string) -> (Result, bool) {
	write := before
	write.after = w08_encode(f)
	if write.after == "" do return fail("cannot save project harness settings"), false
	cid, cerr := w08_commit({write}, "user", "project harness settings", summary)
	if cerr != "" do return fail(cerr), false
	return {ok = true, data = fmt.tprintf(`{{"change_id":%d}}`, cid)}, cid != 0
}

project_harness_removal_refusal :: proc(h: Harness, dir: string) -> string {
	f, _, err := project_harness_load()
	if err != "" do return "cannot check which projects use this account"
	names := make([dynamic]string, context.temp_allocator)
	for x in f.choices do if x.harness == enum_wire_name(h) && x.account == dir {
		p := project_by_cwd(x.workspace) // local .Projects only
		if p == nil do continue
		name := project_name(p^)
		if name == "" do name = filepath.base(x.workspace)
		append(&names, uv_label(name, false))
	}
	if len(names) == 0 do return ""
	return fmt.tprintf("This account is used by %s. Choose Use default in those projects first.", strings.join(names[:], ", ", context.temp_allocator))
}

// Forget only rows belonging to the projects actually removed. An unreadable
// file stays intact for the Mac's explicit reset; orphan rows never block removal.
project_harness_forget :: proc(removed: map[string]bool) {
	w08_lock()
	defer w08_unlock()
	f, write, err := project_harness_load(fresh = true)
	if err != "" do return
	n := len(f.choices)
	#reverse for x, i in f.choices do if removed[x.workspace] do ordered_remove(&f.choices, i)
	if len(f.choices) == n do return
	r, changed := project_harness_save(write, f, "forget missing projects")
	if !r.ok do log_fln("Deckhand: could not prune forgotten projects' harness settings")
	if changed {
		if ui_control_plane_undo.area == "harnesses" do ui_control_plane_undo = {}
		ui_control_plane_bump({.Harnesses})
	}
}

project_account_available :: proc(account: string, h: Harness) -> bool {
	return account_known(account, h, available = true)
}

// A reset may undo back to unreadable bytes. For a readable snapshot, check
// only references being restored, not unchanged choices in other projects.
project_harness_undo_refusal :: proc(text: string) -> string {
	old, err := project_harness_decode(text)
	if err != "" do return ""
	current, _, _ := project_harness_load()
	for x in old.choices do if x.account != "" {
		if h, ok := harness_from_id(x.harness); ok && harness_spec(h).accounts.supports_accounts {
			if x.account != project_harness_choice(current.choices[:], x.workspace, h).account && !project_account_available(x.account, h) {
				return "Cannot undo: a project account is no longer available. Add it again first."
			}
		}
	}
	return ""
}

// Before routing or creating the pi host of a new tab: refuse an unavailable
// implicit account rather than quietly starting the conversation as someone else.
// A bound conversation and a named account have their own checks in claude_apply.
project_launch_refusal :: proc(cmd: Command, caller: Caller, private_data: ^string) -> (Result, bool) {
	pid, session: u64
	h: Harness
	once, implicit: bool
	#partial switch c in cmd {
	case New_Chat: pid, once = c.project_id, c.use_default_for_now
	case Worktree_Session: pid, once = c.project_id, c.use_default_for_now
	case New_Claude_Session:
		pid, h, once, implicit = c.project_id, c.harness, c.use_default_for_now, c.account == ""
	case New_Claude_Tab:
		pid, session, h, once = c.project_id, c.session, c.harness, c.use_default_for_now
		implicit = c.account == "" && c.resume == ""
	case: return {}, false
	}
	if !once && (!implicit || !tab_accounts(h).supports_accounts) do return {}, false
	local := caller.kind == .UI && !caller_from_web(caller) && !caller_from_hub(caller)
	if once && !local do return fail("Only this Mac's user can use defaults for one start."), false
	if session != 0 {
		s, _ := caller_target_session(caller, session)
		if s == nil do return once ? fail("no such local session") : Result{}, false
		pid = s.project_id
	}
	p := find_project(pid)
	if p == nil || p.machine != 0 || p.group != .Projects || p.cwd == "" {
		return once ? fail("choose a project on this Mac") : Result{}, false
	}
	file, _, err := project_harness_load()
	if once {
		if err == "" do return fail("Project settings are readable again. Start normally."), false
		return {}, false
	}
	code, message := "project_harness_unreadable", "Couldn't read this project's harness settings."
	if err == "" {
		account := project_harness_choice(file.choices[:], p.cwd, h).account
		if account == "" || project_account_available(account, h) do return {}, false
		code, message = "project_account_unavailable", "This project's account is unavailable. Choose another account or use the default."
	}
	data := fmt.tprintf(`{{"code":%q,"project_id":%d,"harness":%q}}`, code, pid, enum_wire_name(h))
	if err != "" && local {
		// Only the local caller gets its original command back, never the event or bell.
		retry := cmd
		#partial switch &c in retry {
		case New_Claude_Session: c.use_default_for_now = true
		case New_Claude_Tab:     c.use_default_for_now = true
		}
		target := session == 0 ? fmt.tprintf(`"project_id":%d`, pid) : fmt.tprintf(`"session":%d`, session)
		private_data^ = fmt.tprintf(`%s,"retry":{{"type":%q,%s,"harness":%q,"use_default_for_now":true,"command":%s}}}}`, data[:len(data)-1], command_type(cmd), target, enum_wire_name(h), command_wire_json(retry))
	}
	return {error = message, data = data}, notify_failed(harness_title(h), message, code, pid, enum_wire_name(h))
}
