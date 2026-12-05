package core

// Peer Pi tab controls (pi_tab_open, pi_tab_status, pi_tab_send, pi_tab_close) and
// native peer wakeup delivery (pi.peer_event).
//
// Any top-level Pi tab (a project's or Atlas's) can spawn isolated peer Pi sessions behind the
// user's view in any local Deckhand project or a git worktree of one, check their status, send
// prompts or slash commands, receive native wakeups when a peer finishes, waits on the user,
// errors, or exits, and close peers it spawned.
//
// Security & isolation invariants:
// - Ownership is bound to (owner_tab, owner_pi_session_id): a .Panel caller only sees,
//   drives, or closes peer tabs it spawned in its current conversation.
// - Non-.UI/.Internal callers (.Control, .Script, .Mod) can only target tracked peer tabs
//   with pi_tab_send/pi_tab_close (never bypassing Close_Session confirmation on user sessions).
// - .Panel CWD must be inside a registered local Deckhand project or a git worktree of one's
//   repository (never .git, credential/account folders, or folders outside every project).
// - Peer sessions cannot spawn nested peer tabs (depth cap = 1) and are always tainted with
//   agent_text_delivered = true so Atlas Human_Lessons ignores agent-driven peer turns.
// - Focusing or viewing a peer tab never changes ownership. Local .UI typing or prompting marks
//   the peer as user_interacted, which refuses non-UI pi_tab_close while keeping coordinator
//   ownership, pi_tab_status, pi_tab_send, native wakeups, and depth cap = 1 intact.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:time"

PEER_PI_TABS_PER_OWNER_MAX :: 8
PEER_PI_TABS_GLOBAL_MAX :: 16
PEER_PI_SPAWNS_PER_OWNER_MAX :: 32
PEER_PI_OUTBOX_MAX :: 16
PEER_PI_TOMBSTONES_MAX :: 32
PEER_PI_MODEL_MAX :: 160

PEER_BOOT_WAIT :: 30 * time.Second
PEER_START_WAIT :: 15 * time.Second
PEER_OUTBOX_RETRY :: 500 * time.Millisecond

// High-bit internal request ids for peer initial prompts and outbox wakeup deliveries so
// Bridge_Done handles them internally without emitting external Finished_Event frames.
@(private = "file")
PEER_INTERNAL_REQ_BASE :: u64(1) << 62

Pi_Tab_Open :: struct {
	cwd:    string, // directory for the fresh isolated pi session
	title:  string `cmd:"omit"`, // optional display title (max 80 chars, 1 line)
	model:  string `cmd:"omit"`, // optional --model value (validated, single word, no leading '-')
	prompt: string `cmd:"omit,red=bytes"`, // optional initial prompt or slash command once ready
}

Pi_Tab_Status :: struct {
	tab_id: u64,
}

Pi_Tab_Send :: struct {
	tab_id:  u64,
	message: string `cmd:"red=bytes"`, // prompt or slash command (e.g. "/autoresearch go")
}

Pi_Tab_Close :: struct {
	tab_id: u64,
}

@(private = "file")
Peer_Tab_Entry :: struct {
	owner_tab:           u64, // 0 if opened by a non-tab caller (.Control/.Script/.UI)
	owner_pi_session_id: string, // owner's pi_session_id when opened
	peer_pi_session_id:  string, // peer's own pi_session_id when opened (detach if peer switches via /resume or /new)
	session_id:          u64, // peer Open_Session.id
	title:               string, // requested display title (kept across Pi_Session_Update)
	pending_name:        string, // title awaiting pi.name on first idle
	pending_prompt:      string, // initial prompt awaiting first idle
	init_prompt_req:     u64, // internal request_id of in-flight initial prompt
	inflight_send_req:   u64, // external request_id of in-flight pi_tab_send awaiting Bridge_Done
	pending_send_req:    u64, // parked external pi_tab_send request_id
	pending_send_text:   string, // parked pi_tab_send message
	pending_send_dead:   time.Tick, // deadline for parked pi_tab_send
	awaiting_start:      bool, // true after idle dispatch until .Working or PEER_START_WAIT
	awaiting_deadline:   time.Tick,
	followup_queued:     bool, // true when a non-slash follow-up was dispatched while busy
	was_busy:            bool, // true once peer reported .Working in the current run
	ever_connected:      bool, // true once peer bridge reported a non-.Unknown status
	created_at:          time.Tick,
	closing_by_owner:    bool, // suppresses redundant "stopped" wakeup during owner pi_tab_close
	user_interacted:     bool, // true once local UI typed or prompted in this peer (blocks non-UI pi_tab_close)
}

@(private = "file")
Peer_Outbox_Item :: struct {
	body:                string, // JSON body after `"type":` for socket_bridge_send_raw
	owner_pi_session_id: string, // owner's pi_session_id when queued (dropped on /new or /resume)
}

@(private = "file")
Peer_Outbox_Queue :: struct {
	items:       [dynamic]Peer_Outbox_Item,
	inflight_id: u64, // internal request_id of items[0] while awaiting Bridge_Done (0 = none)
	retry_after: time.Tick, // backoff after failed Bridge_Done (cleared on Pi_Session_Update)
}

@(private = "file")
Peer_Tombstone :: struct {
	tab_id:              u64,
	session_id:          u64,
	owner_tab:           u64,
	owner_pi_session_id: string,
	title:               string,
}

@(private = "file")
peer_tabs: map[u64]Peer_Tab_Entry
@(private = "file")
peer_outbox: map[u64]Peer_Outbox_Queue
@(private = "file")
peer_spawn_counts: map[u64]int
@(private = "file")
peer_tombstones: [dynamic]Peer_Tombstone
@(private = "file")
peer_req_seq: u64

// Overridable in unit tests so peer_pi_test can inspect bridge traffic without a real socket.
peer_bridge_send := socket_bridge_send_raw
peer_bridge_notify := socket_bridge_notify
peer_bridge_connected := socket_bridge_connected

@(private = "file")
peer_next_internal_req :: proc() -> u64 {
	peer_req_seq += 1
	return PEER_INTERNAL_REQ_BASE | peer_req_seq
}

@(private = "file")
peer_entry_free :: proc(e: ^Peer_Tab_Entry) {
	delete(e.owner_pi_session_id)
	delete(e.peer_pi_session_id)
	delete(e.title)
	delete(e.pending_name)
	delete(e.pending_prompt)
	delete(e.pending_send_text)
	e^ = {}
}

// Resets all peer-tab runtime state (used by unit tests).
peer_pi_reset :: proc() {
	for _, &e in peer_tabs do peer_entry_free(&e)
	delete(peer_tabs)
	peer_tabs = {}
	for _, &q in peer_outbox {
		for item in q.items {
			delete(item.body)
			delete(item.owner_pi_session_id)
		}
		delete(q.items)
	}
	delete(peer_outbox)
	peer_outbox = {}
	delete(peer_spawn_counts)
	peer_spawn_counts = {}
	for &tb in peer_tombstones {
		delete(tb.owner_pi_session_id)
		delete(tb.title)
	}
	delete(peer_tombstones)
	peer_tombstones = {}
	peer_req_seq = 0
	socket_clear_peer_tabs()
}

// Whether tab_id is currently an actively owned peer tab.
peer_pi_is_owned :: proc(tab_id: u64) -> bool {
	e, ok := peer_tabs[tab_id]
	return ok && e.owner_tab != 0
}

// Whether tab_id is currently a background owned peer whose routine idle bells/unseen marks
// should stay suppressed (restored once the user types or prompts in it).
peer_pi_suppress_notify :: proc(tab_id: u64) -> bool {
	e, ok := peer_tabs[tab_id]
	return ok && e.owner_tab != 0 && !e.user_interacted
}

// Whether tab_id is currently a tracked peer tab (including tab_id=0 Control/Script peers).
peer_pi_is_tracked :: proc(tab_id: u64) -> bool {
	_, ok := peer_tabs[tab_id]
	return ok
}

// Display title for a peer session (returns temp-allocated string, or "" if none).
peer_pi_title :: proc(s: ^Open_Session) -> string {
	if s == nil do return ""
	t := session_pi_tab(s)
	if t == nil do return ""
	if e, ok := peer_tabs[t.id]; ok && e.title != "" {
		return strings.clone(e.title, context.temp_allocator)
	}
	return ""
}

// Whether any blocker string names an active subagent run ("subagent ...").
@(private = "file")
peer_has_subagent_blocker :: proc(blockers: []string) -> bool {
	for b in blockers {
		if strings.has_prefix(b, "subagent ") || b == "subagent" do return true
	}
	return false
}

// Validates a peer tab's optional model string (single non-flag token, no control chars/whitespace).
@(private = "file")
peer_model_check :: proc(model: string) -> (clean, err: string) {
	m := strings.trim_space(model)
	if m == "" do return "", ""
	if len(m) > PEER_PI_MODEL_MAX do return "", fmt.tprintf("model is too long (at most %d characters)", PEER_PI_MODEL_MAX)
	if strings.has_prefix(m, "-") do return "", "model must not start with '-'"
	for r in m {
		if r <= 0x20 || r == 0x7f || (r >= 0x80 && r < 0xa0) {
			return "", "model must not contain whitespace or control characters"
		}
	}
	if perr := pi_args_check({"--model", m}); perr != "" do return "", perr
	return m, ""
}

PEER_CWD_CREDENTIAL :: "cwd is a credential or account folder" // peer_resolve_cwd's refusal

// Resolves and validates cwd for pi_tab_open, and chooses the owning Project to attach under.
// For .Panel callers (any top-level pi tab, Atlas included): any local Deckhand project
// (state.projects, group .Projects, this Mac) or a git worktree of one; never .git, never a
// credential folder, never a folder outside every project (an open session's own folder or
// Atlas's home folder alone is not enough).
@(private = "file")
peer_resolve_cwd :: proc(raw_cwd: string, caller: Caller) -> (proj: ^Project, at: string, session_dir: string, err: string) {
	want := strings.trim_space(raw_cwd)
	if want == "" do return nil, "", "", "cwd is required"

	if caller.kind == .Panel {
		if caller_session(caller) == nil do return nil, "", "", "the calling pi tab has no session"
		// Relative paths start from the calling tab's folder; absolute and ~/ paths as given.
		abs := fs_abs(want, caller)
		if abs == "" do return nil, "", "", "cwd is relative and the calling pi tab has no folder"

		// A git worktree of any local project's repository (its top folder, outside every
		// project folder or in an open session's folder that is no project). The project must be
		// at its repository's top folder below HOME (wt_sibling_err: never a monorepo's top from a
		// package, nor HOME from a folder in a dotfiles HOME); never inside .git or a credential place.
		worktree_of :: proc(cand: string) -> (proj: ^Project, at: string, session_dir: string, err: string, ok: bool) {
			if cand == "" || path_kind(cand) != .Dir do return nil, "", "", "", false
			if fs_in_git(cand) do return nil, "", "", "not inside .git", true
			for &p in state.projects {
				if p.group != .Projects || p.machine != 0 do continue
				if wt_sibling_err(p.cwd, cand, listed = false) != "" do continue
				if fs_credential_place(cand) do return nil, "", "", PEER_CWD_CREDENTIAL, true
				if why := account_holding_why(cand); why != "" do return nil, "", "", why, true
				sd := p.dir != "" ? p.dir : pi_store_dir(p.cwd)
				return &p, cand, cand == fs_real(p.cwd) ? "" : sd, "", true
			}
			return nil, "", "", "", false
		}
		// Checked as a project-wide caller (every known root, never .git); the calling tab's own
		// project is no longer the boundary.
		real, _, fserr := fs_check(abs, Caller{kind = .Control}, allow_root = true)
		if fserr != "" {
			// Only a path outside every project may be a worktree (never one fs_check refused
			// inside a project, as inside .git).
			if fserr != FS_NOT_IN_PROJECT do return nil, "", "", fserr
			if wp, wat, wsd, werr, ok := worktree_of(fs_real(abs)); ok do return wp, wat, wsd, werr
			return nil, "", "", "cwd must be inside a Deckhand project or a git worktree of one"
		}
		if path_kind(real) != .Dir do return nil, "", "", "cwd is not a folder"
		if fs_credential_place(real) do return nil, "", "", PEER_CWD_CREDENTIAL
		if why := account_holding_why(real); why != "" do return nil, "", "", why
		// The most specific local project holding real (a project nested in another wins).
		best: ^Project
		best_root := ""
		for &p in state.projects {
			if p.group != .Projects || p.machine != 0 do continue
			pr := fs_real(p.cwd)
			if pr == "" || !within(real, pr) do continue
			if best == nil || len(pr) > len(best_root) {
				best = &p
				best_root = pr
			}
		}
		if best == nil {
			if wp, wat, wsd, werr, ok := worktree_of(real); ok do return wp, wat, wsd, werr
			return nil, "", "", "cwd must be inside a Deckhand project or a git worktree of one"
		}
		if real == best_root do return best, real, "", ""
		sd := best.dir != "" ? best.dir : pi_store_dir(best.cwd)
		return best, real, sd, ""
	}

	// Non-panel callers (.Control, .Script, .UI, .Internal): must be an existing directory inside
	// a known project or a checkout of a known project's repository.
	checked, _, fserr := fs_check(want, caller, allow_root = true)
	real := ""
	if fserr == "" {
		real = checked
	} else {
		abs := fs_abs(want, caller)
		if abs != "" {
			cand := fs_real(abs)
			if cand != "" && path_kind(cand) == .Dir {
				for &p in state.projects {
					if p.group != .Projects || p.machine != 0 do continue
					if wt_checkout_err(p.cwd, cand, listed = false) == "" {
						if why := account_holding_why(cand); why != "" do return nil, "", "", why
						sd := p.dir != "" ? p.dir : pi_store_dir(p.cwd)
						return &p, cand, cand == fs_real(p.cwd) ? "" : sd, ""
					}
				}
			}
		}
		return nil, "", "", fserr
	}
	if path_kind(real) != .Dir do return nil, "", "", "cwd is not a folder"
	if why := account_holding_why(real); why != "" do return nil, "", "", why
	// Find matching project (exact match, containing project, or worktree parent).
	for &p in state.projects {
		if p.group != .Projects || p.machine != 0 do continue
		pr := fs_real(p.cwd)
		if real == pr do return &p, real, "", ""
	}
	for &p in state.projects {
		if p.group != .Projects || p.machine != 0 do continue
		pr := fs_real(p.cwd)
		if pr != "" && strings.has_prefix(real, strings.concatenate({pr, "/"}, context.temp_allocator)) {
			sd := p.dir != "" ? p.dir : pi_store_dir(p.cwd)
			return &p, real, sd, ""
		}
	}
	if cp := chats_project(); cp != nil {
		return cp, real, "", ""
	}
	return nil, "", "", "no matching project for cwd"
}

// Verifies caller ownership/access for an active peer tab entry.
// For .Panel callers: requires matching owner_tab AND owner_pi_session_id.
// For .Control/.Script/.Mod: requires a tracked peer tab (detached peers are removed from
// peer_tabs on owner /new or owner close, so non-UI callers can never close or drive user sessions via pi_tab_*).
// For .UI/.Internal: allowed on any tracked peer tab.
@(private = "file")
peer_target_check :: proc(tab_id: u64, caller: Caller) -> (s: ^Open_Session, tab: ^Tab, entry: ^Peer_Tab_Entry, err: string) {
	if tab_id == 0 do return nil, nil, nil, "tab_id is required"
	if owns_tab(caller, tab_id) do return nil, nil, nil, "a caller cannot act on its own tab"
	e, tracked := &peer_tabs[tab_id]
	if !tracked {
		return nil, nil, nil, "not a peer pi tab"
	}
	if caller.kind == .Panel {
		if caller.claude do return nil, nil, nil, "Claude tabs cannot drive peer pi tabs"
		if e.owner_tab == 0 || e.owner_tab != caller.tab_id {
			return nil, nil, nil, "this peer pi tab is not owned by your tab"
		}
		own := caller_session(caller)
		if own == nil || (e.owner_pi_session_id != "" && own.pi_session_id != e.owner_pi_session_id) {
			return nil, nil, nil, "this peer pi tab belonged to an earlier conversation in your tab"
		}
	}
	s, tab = pi_tab(tab_id)
	if s == nil || tab == nil do return nil, nil, nil, "peer pi tab is no longer open"
	return s, tab, e, ""
}

// ---- Outbox-backed peer_event delivery (survives owner reconnect / hot reload) ----

@(private = "file")
peer_event_enqueue :: proc(owner_tab: u64, owner_pi_session_id: string, body: string) {
	if owner_tab == 0 || body == "" do return
	// Verify owner tab still exists and still runs the same conversation.
	os_, ot := pi_tab(owner_tab)
	if os_ == nil || ot == nil do return
	if owner_pi_session_id != "" && os_.pi_session_id != "" && os_.pi_session_id != owner_pi_session_id do return

	q := &peer_outbox[owner_tab]
	if q == nil {
		peer_outbox[owner_tab] = {}
		q = &peer_outbox[owner_tab]
	}
	// Bounded queue: drop oldest non-inflight entry if full.
	for len(q.items) >= PEER_PI_OUTBOX_MAX {
		drop_idx := q.inflight_id != 0 && len(q.items) > 1 ? 1 : 0
		if drop_idx == 0 do q.inflight_id = 0
		delete(q.items[drop_idx].body)
		delete(q.items[drop_idx].owner_pi_session_id)
		ordered_remove(&q.items, drop_idx)
	}
	append(&q.items, Peer_Outbox_Item{
		body                = strings.clone(body),
		owner_pi_session_id = owner_pi_session_id != "" ? strings.clone(owner_pi_session_id) : "",
	})
	peer_outbox_flush(owner_tab)
}

@(private = "file")
peer_outbox_flush :: proc(owner_tab: u64, now := time.Tick{}, force := false) {
	if owner_tab == 0 do return
	q, ok := &peer_outbox[owner_tab]
	if !ok || len(q.items) == 0 do return
	os_, ot := pi_tab(owner_tab)
	if os_ == nil || ot == nil do return
	// Drop any stale items from an earlier conversation (/new or /resume).
	for len(q.items) > 0 {
		it := q.items[0]
		if it.owner_pi_session_id != "" && os_.pi_session_id != "" && it.owner_pi_session_id != os_.pi_session_id {
			q.inflight_id = 0
			delete(it.body)
			delete(it.owner_pi_session_id)
			ordered_remove(&q.items, 0)
			continue
		}
		break
	}
	if len(q.items) == 0 || q.inflight_id != 0 do return
	if force {
		q.retry_after = {}
	} else if q.retry_after != {} {
		n := now
		if n == {} do n = time.tick_now()
		if time.tick_diff(q.retry_after, n) < 0 do return
		q.retry_after = {}
	}
	req_id := peer_next_internal_req()
	if peer_bridge_send(owner_tab, req_id, q.items[0].body) {
		q.inflight_id = req_id
	}
}

@(private = "file")
peer_emit_event :: proc(
	owner_tab: u64,
	owner_pi_session_id: string,
	tab_id: u64,
	session_id: u64,
	title: string,
	peer_state: string,
	agent := "",
	waiting := false,
	question := false,
	ran_known := false,
	ran := true,
	err_msg := "",
	blockers: []string = nil,
) {
	if owner_tab == 0 do return
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `"pi.peer_event","tab_id":%d,"session_id":%d,"state":`, tab_id, session_id)
	json_quote(&b, peer_state)
	if title != "" {
		strings.write_string(&b, `,"title":`)
		json_quote(&b, title)
	}
	if agent != "" {
		strings.write_string(&b, `,"agent":`)
		json_quote(&b, agent)
	}
	if waiting do strings.write_string(&b, `,"waiting":true`)
	if question do strings.write_string(&b, `,"question":true`)
	if ran_known && !ran do strings.write_string(&b, `,"ran":false`)
	if err_msg != "" {
		strings.write_string(&b, `,"error":`)
		json_quote(&b, err_msg)
	}
	if len(blockers) > 0 {
		strings.write_string(&b, `,"blockers":[`)
		for bl, i in blockers {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, bl)
		}
		strings.write_byte(&b, ']')
	}
	peer_event_enqueue(owner_tab, owner_pi_session_id, strings.to_string(b))
}

@(private = "file")
peer_prompt_wire_body :: proc(text: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"pi.prompt","expand":true,"text":`)
	json_quote(&b, text)
	return strings.to_string(b)
}

@(private = "file")
peer_record_tombstone :: proc(tab_id: u64, e: Peer_Tab_Entry) {
	if e.owner_tab == 0 do return
	// Count existing tombstones for this owner; drop oldest for this owner if at cap.
	count := 0
	first_idx := -1
	for tb, i in peer_tombstones {
		if tb.owner_tab == e.owner_tab {
			if first_idx < 0 do first_idx = i
			count += 1
		}
	}
	if count >= PEER_PI_TOMBSTONES_MAX && first_idx >= 0 {
		delete(peer_tombstones[first_idx].owner_pi_session_id)
		delete(peer_tombstones[first_idx].title)
		ordered_remove(&peer_tombstones, first_idx)
	}
	append(&peer_tombstones, Peer_Tombstone{
		tab_id              = tab_id,
		session_id          = e.session_id,
		owner_tab           = e.owner_tab,
		owner_pi_session_id = strings.clone(e.owner_pi_session_id),
		title               = strings.clone(e.title),
	})
}

// ---- Command handlers ----

peer_pi_open_apply :: proc(c: Pi_Tab_Open, caller: Caller) -> (Result, bool) {
	if caller.kind == .Panel && caller.claude {
		return fail("Claude tabs cannot open peer pi tabs"), false
	}
	// Depth cap = 1: peer tabs cannot spawn nested peer tabs.
	if caller.tab_id != 0 {
		if _, is_peer := peer_tabs[caller.tab_id]; is_peer {
			return fail("a peer pi tab cannot open another peer pi tab (max nesting depth is 1)"), false
		}
	}
	// Global and per-owner caps.
	if len(peer_tabs) >= PEER_PI_TABS_GLOBAL_MAX {
		return fail(fmt.tprintf("too many live peer pi tabs (max %d)", PEER_PI_TABS_GLOBAL_MAX)), false
	}
	if caller.tab_id != 0 {
		live_owned := 0
		for _, e in peer_tabs do if e.owner_tab == caller.tab_id do live_owned += 1
		if live_owned >= PEER_PI_TABS_PER_OWNER_MAX {
			return fail(fmt.tprintf("this tab already owns %d live peer pi tabs (max %d)", live_owned, PEER_PI_TABS_PER_OWNER_MAX)), false
		}
		if peer_spawn_counts[caller.tab_id] >= PEER_PI_SPAWNS_PER_OWNER_MAX {
			return fail(fmt.tprintf("peer pi tab spawn limit reached for this tab (max %d)", PEER_PI_SPAWNS_PER_OWNER_MAX)), false
		}
	}

	proj, at, session_dir, cwd_err := peer_resolve_cwd(c.cwd, caller)
	if cwd_err != "" do return fail(cwd_err), false

	title := ""
	if strings.trim_space(c.title) != "" {
		clean_title, terr := pi_rename_name(c.title)
		if terr != "" do return fail(terr), false
		title = clean_title
	}

	model, merr := peer_model_check(c.model)
	if merr != "" do return fail(merr), false

	extra := make([dynamic]string, context.temp_allocator)
	if model != "" {
		append(&extra, "--model", model)
	}

	r, changed := open_new_session(proj^, new_uuid(), "", cwd = at, session_dir = session_dir, extra = extra[:], focus = false)
	if !r.ok do return r, changed

	s := find_session(r.created_id)
	if s == nil do return fail("peer session disappeared"), changed
	tab := session_pi_tab(s)
	if tab == nil do return fail("peer session has no pi tab"), changed

	// Mark peer tab in socket server BEFORE its pi bridge connects so welcome_json sets peer_tab=true.
	socket_set_peer_tab(tab.id, true)

	// Always taint peer sessions created by non-local-UI callers so Atlas Human_Lessons never
	// learns agent-written peer prompts as human lessons.
	if !memory_is_local_user(caller) {
		s.agent_text_delivered = true
	}

	if title != "" {
		tab.title = strings.clone(title)
		s.title = strings.clone(title)
	}

	owner_pi_id := ""
	if own := caller_session(caller); own != nil {
		owner_pi_id = strings.clone(own.pi_session_id)
	}
	prompt_trimmed := strings.trim_space(c.prompt)
	peer_tabs[tab.id] = Peer_Tab_Entry{
		owner_tab           = caller.tab_id,
		owner_pi_session_id = owner_pi_id,
		peer_pi_session_id  = s.pi_session_id != "" ? strings.clone(s.pi_session_id) : "",
		session_id          = s.id,
		title               = title != "" ? strings.clone(title) : "",
		pending_name        = title != "" ? strings.clone(title) : "",
		pending_prompt      = prompt_trimmed != "" ? strings.clone(c.prompt) : "",
		created_at          = time.tick_now(),
	}
	if caller.tab_id != 0 {
		peer_spawn_counts[caller.tab_id] = peer_spawn_counts[caller.tab_id] + 1
	}

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"tab_id":%d,"session_id":%d,"pi_session_id":`, tab.id, s.id)
	json_quote(&b, s.pi_session_id)
	strings.write_string(&b, `,"cwd":`)
	json_quote(&b, s.cwd)
	strings.write_string(&b, `,"title":`)
	json_quote(&b, title != "" ? title : open_session_title(s, refresh = false))
	strings.write_byte(&b, '}')

	return {ok = true, created_id = tab.id, data = strings.to_string(b)}, true
}

@(private = "file")
peer_agent_name :: proc(a: Agent_State) -> string {
	switch a {
	case .Unknown: return "unknown"
	case .Idle:    return "idle"
	case .Working: return "working"
	case .Error:   return "error"
	}
	return "unknown"
}

peer_pi_status_apply :: proc(c: Pi_Tab_Status, caller: Caller) -> (Result, bool) {
	if c.tab_id == 0 do return fail("tab_id is required"), false
	if owns_tab(caller, c.tab_id) do return fail("a caller cannot query its own tab with pi_tab_status"), false

	// Check tombstones first if the peer already closed.
	if _, tracked := peer_tabs[c.tab_id]; !tracked {
		own := caller_session(caller)
		for tb in peer_tombstones {
			if tb.tab_id != c.tab_id do continue
			if caller.kind == .Panel {
				if tb.owner_tab != caller.tab_id do continue
				if own == nil || (tb.owner_pi_session_id != "" && own.pi_session_id != tb.owner_pi_session_id) do continue
			}
			b := strings.builder_make(context.temp_allocator)
			fmt.sbprintf(&b, `{{"tab_id":%d,"session_id":%d,"state":"stopped","closed":true`, tb.tab_id, tb.session_id)
			if tb.title != "" {
				strings.write_string(&b, `,"title":`)
				json_quote(&b, tb.title)
			}
			strings.write_byte(&b, '}')
			return {ok = true, data = strings.to_string(b)}, false
		}
		return fail("not a peer pi tab"), false
	}

	s, tab, entry, err := peer_target_check(c.tab_id, caller)
	if err != "" do return fail(err), false

	now := time.tick_now()
	boot_timed_out := !entry.ever_connected && tab.status == .Running && tab.agent == .Unknown && time.tick_diff(entry.created_at, now) >= PEER_BOOT_WAIT
	ready := tab.status == .Running && tab.agent != .Unknown && peer_bridge_connected(tab.id)

	peer_state := "idle"
	if tab.status == .Exited {
		peer_state = "stopped"
	} else if tab.agent == .Working || entry.awaiting_start || entry.followup_queued || entry.pending_prompt != "" || entry.init_prompt_req != 0 || entry.pending_send_req != 0 || peer_has_subagent_blocker(tab.blockers[:]) {
		peer_state = "working"
	} else if tab.agent == .Unknown {
		peer_state = boot_timed_out ? "idle" : "working"
	}

	pt := tab.kind.(Pi_Tab)
	title := entry.title != "" ? entry.title : open_session_title(s, refresh = false)

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"tab_id":%d,"session_id":%d,"pi_session_id":`, tab.id, s.id)
	json_quote(&b, s.pi_session_id)
	strings.write_string(&b, `,"title":`)
	json_quote(&b, title)
	strings.write_string(&b, `,"cwd":`)
	json_quote(&b, s.cwd)
	strings.write_string(&b, `,"state":`)
	json_quote(&b, peer_state)
	strings.write_string(&b, `,"agent":`)
	json_quote(&b, peer_agent_name(tab.agent))
	fmt.sbprintf(&b, `,"ready":%v,"waiting":%v,"question":%v`, ready, tab.waiting, tab.question)
	if boot_timed_out do strings.write_string(&b, `,"boot_timed_out":true`)
	if pt.model != "" {
		strings.write_string(&b, `,"model":`)
		json_quote(&b, pt.model)
	}
	if pt.thinking != "" {
		strings.write_string(&b, `,"thinking":`)
		json_quote(&b, pt.thinking)
	}
	strings.write_string(&b, `,"blockers":[`)
	for bl, i in tab.blockers {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, bl)
	}
	strings.write_string(&b, "]}")

	return {ok = true, data = strings.to_string(b)}, false
}

peer_pi_send_apply :: proc(c: Pi_Tab_Send, caller: Caller, request_id: u64) -> (Result, bool) {
	s, tab, entry, err := peer_target_check(c.tab_id, caller)
	if err != "" do return fail(err), false

	msg := strings.trim_space(c.message)
	if msg == "" do return fail("message is required"), false
	if tab.status != .Running do return fail("the peer tab's process has exited"), false
	if tab.waiting do return fail("the peer tab is waiting on a user dialog"), false
	if entry.pending_send_req != 0 do return fail("a message is already queued for this peer tab"), false

	is_slash := strings.has_prefix(c.message, "/")
	booting := !peer_bridge_connected(tab.id) || tab.agent == .Unknown
	starting_or_queued := entry.pending_prompt != "" || entry.init_prompt_req != 0 || entry.awaiting_start || entry.inflight_send_req != 0
	working := tab.agent == .Working || peer_has_subagent_blocker(tab.blockers[:])

	// Slash commands run immediately in pi and ignore deliverAs: refuse them while peer is busy.
	if is_slash && (working || starting_or_queued) {
		return fail("slash commands can only be sent when the peer tab is idle"), false
	}

	if !memory_is_local_user(caller) {
		s.agent_text_delivered = true
	}
	cleared := tab_clear_nudge_notice(tab)

	// Serialize delivery if peer is still booting or an earlier prompt is awaiting start.
	if booting || starting_or_queued {
		entry.pending_send_req = request_id
		entry.pending_send_text = strings.clone(c.message)
		entry.pending_send_dead = time.tick_add(time.tick_now(), PEER_BOOT_WAIT)
		return {ok = true, pending = true}, cleared
	}

	if !peer_bridge_send(tab.id, request_id, peer_prompt_wire_body(c.message)) {
		// Bridge dropped between check and write: park until reconnect/timeout.
		entry.pending_send_req = request_id
		entry.pending_send_text = strings.clone(c.message)
		entry.pending_send_dead = time.tick_add(time.tick_now(), PEER_BOOT_WAIT)
		return {ok = true, pending = true}, cleared
	}

	entry.inflight_send_req = request_id
	// Only set awaiting_start when peer was idle/error; when already working, mark followup_queued
	// so we don't fire a duplicate idle/ran:false wakeup.
	if tab.agent == .Working {
		entry.followup_queued = true
	} else {
		entry.awaiting_start = true
		entry.awaiting_deadline = time.tick_add(time.tick_now(), PEER_START_WAIT)
	}
	return {ok = true, pending = true}, cleared
}

peer_pi_close_apply :: proc(c: Pi_Tab_Close, caller: Caller) -> (Result, bool) {
	s, tab, entry, err := peer_target_check(c.tab_id, caller)
	if err != "" do return fail(err), false
	if s.home do return fail("Home cannot be closed"), false
	if entry.user_interacted && !memory_is_local_user(caller) {
		return fail("cannot close peer tab after the user typed or prompted in it"), false
	}
	if len(s.comments) > 0 {
		return fail("cannot close peer tab while the user has pending comments in it"), false
	}

	entry.closing_by_owner = true
	peer_record_tombstone(tab.id, entry^)
	close_session(s.id, caller, "peer_closed")
	return {ok = true}, true
}

// ---- Lifecycle hooks called from commands.odin and core_loop.odin ----

// Called from Pi_Status_Update AFTER tab.agent, tab.waiting, tab.question, tab.blockers are updated.
peer_pi_on_status :: proc(ps: ^Open_Session, tab: ^Tab, prev_agent: Agent_State, prev_waiting: bool) {
	if ps == nil || tab == nil do return
	// If this tab is an owner with pending outbox events (e.g. after a reload race where
	// Pi_Session_Update arrived before the old bridge socket closed), flush on status report too.
	if _, has_q := peer_outbox[tab.id]; has_q {
		peer_outbox_flush(tab.id)
	}
	entry, ok := &peer_tabs[tab.id]
	if !ok do return

	if tab.agent != .Unknown {
		entry.ever_connected = true
	}

	// 1. First ready .Idle (or idle/error with queued work): send pending_name first, then at most one prompt.
	if (tab.agent == .Idle || tab.agent == .Error) && !tab.waiting && peer_bridge_connected(tab.id) {
		if tab.agent == .Idle && entry.pending_name != "" {
			nb := strings.builder_make(context.temp_allocator)
			strings.write_string(&nb, `"pi.name","name":`)
			json_quote(&nb, entry.pending_name)
			if peer_bridge_notify(tab.id, strings.to_string(nb)) {
				delete(entry.pending_name)
				entry.pending_name = ""
			}
		}
		if entry.pending_prompt != "" && entry.init_prompt_req == 0 && entry.inflight_send_req == 0 && !entry.awaiting_start {
			req_id := peer_next_internal_req()
			if peer_bridge_send(tab.id, req_id, peer_prompt_wire_body(entry.pending_prompt)) {
				delete(entry.pending_prompt)
				entry.pending_prompt = ""
				entry.init_prompt_req = req_id
				entry.awaiting_start = true
				entry.awaiting_deadline = time.tick_add(time.tick_now(), PEER_START_WAIT)
				return // do NOT run idle wakeup check in the same update!
			}
		}
		if entry.pending_send_req != 0 && entry.pending_prompt == "" && entry.init_prompt_req == 0 && entry.inflight_send_req == 0 && !entry.awaiting_start {
			req_id := entry.pending_send_req
			text := entry.pending_send_text
			if peer_bridge_send(tab.id, req_id, peer_prompt_wire_body(text)) {
				entry.pending_send_req = 0
				delete(entry.pending_send_text)
				entry.pending_send_text = ""
				entry.inflight_send_req = req_id
				entry.awaiting_start = true
				entry.awaiting_deadline = time.tick_add(time.tick_now(), PEER_START_WAIT)
				return // do NOT run idle wakeup check in the same update!
			}
		}
	}

	// 2. Peer started working: clear awaiting_start, mark was_busy, flush non-slash parked send.
	if tab.agent == .Working {
		entry.awaiting_start = false
		entry.was_busy = true
		if entry.pending_send_req != 0 && entry.inflight_send_req == 0 && !strings.has_prefix(entry.pending_send_text, "/") && peer_bridge_connected(tab.id) {
			req_id := entry.pending_send_req
			text := entry.pending_send_text
			if peer_bridge_send(tab.id, req_id, peer_prompt_wire_body(text)) {
				entry.pending_send_req = 0
				delete(entry.pending_send_text)
				entry.pending_send_text = ""
				entry.inflight_send_req = req_id
				entry.followup_queued = true
			}
		}
		if !prev_waiting && tab.waiting {
			peer_emit_event(entry.owner_tab, entry.owner_pi_session_id, tab.id, ps.id, entry.title, "working", agent = "working", waiting = true)
		}
		return
	}

	// 3. Peer opened a user dialog while idle/unknown.
	if !prev_waiting && tab.waiting {
		peer_emit_event(entry.owner_tab, entry.owner_pi_session_id, tab.id, ps.id, entry.title, "working", agent = peer_agent_name(tab.agent), waiting = true)
		return
	}

	// 4. Peer transitioned from busy -> idle (requiring !awaiting_start, no in-flight send, and no active subagent blockers).
	if (entry.was_busy || entry.followup_queued) && !entry.awaiting_start && entry.inflight_send_req == 0 && tab.agent == .Idle && !tab.waiting && !peer_has_subagent_blocker(tab.blockers[:]) {
		entry.was_busy = false
		entry.followup_queued = false
		peer_emit_event(entry.owner_tab, entry.owner_pi_session_id, tab.id, ps.id, entry.title, "idle", agent = "idle", question = tab.question, blockers = tab.blockers[:])
		return
	}

	// 5. Peer transitioned from busy -> error.
	if (entry.was_busy || entry.followup_queued) && !entry.awaiting_start && entry.inflight_send_req == 0 && tab.agent == .Error {
		entry.was_busy = false
		entry.followup_queued = false
		peer_emit_event(entry.owner_tab, entry.owner_pi_session_id, tab.id, ps.id, entry.title, "idle", agent = "error", question = tab.question, blockers = tab.blockers[:])
		return
	}

	_ = prev_agent
}

// Called from Bridge_Done. Returns true if c.request_id was an internal peer request
// (initial prompt or outbox peer_event), so Bridge_Done suppresses Finished_Event.
peer_pi_on_bridge_done :: proc(c: Bridge_Done) -> bool {
	if (c.request_id & PEER_INTERNAL_REQ_BASE) == 0 {
		// External pi_tab_send completion: update peer wakeup state, then let Bridge_Done emit Finished_Event.
		for tab_id, &e in peer_tabs {
			if e.inflight_send_req != c.request_id do continue
			e.inflight_send_req = 0
			if !c.ok {
				// Prompt was refused by the peer bridge (e.g. unknown slash command or open dialog):
				// clear awaiting_start / followup_queued so we never deadlock or send a spurious ran:false wakeup.
				e.awaiting_start = false
				e.followup_queued = false
			} else if e.followup_queued {
				// If the peer's previous run already finished while this follow-up was in flight,
				// pi starts a new run for the follow-up: switch to awaiting_start instead of firing
				// an early idle wakeup from the old run.
				_, tab := pi_tab(tab_id)
				if tab != nil && (tab.agent == .Idle || tab.agent == .Error) {
					e.followup_queued = false
					e.was_busy = false
					e.awaiting_start = true
					e.awaiting_deadline = time.tick_add(time.tick_now(), PEER_START_WAIT)
				}
			}
			// Flush a pi_tab_send that was parked behind this in-flight send.
			if e.pending_send_req != 0 && e.pending_prompt == "" && e.init_prompt_req == 0 && !e.awaiting_start && peer_bridge_connected(tab_id) {
				_, tab := pi_tab(tab_id)
				if tab != nil && tab.status == .Running && !tab.waiting {
					if tab.agent == .Idle || tab.agent == .Error {
						rid := e.pending_send_req
						text := e.pending_send_text
						if peer_bridge_send(tab_id, rid, peer_prompt_wire_body(text)) {
							e.pending_send_req = 0
							delete(e.pending_send_text)
							e.pending_send_text = ""
							e.inflight_send_req = rid
							e.awaiting_start = true
							e.awaiting_deadline = time.tick_add(time.tick_now(), PEER_START_WAIT)
						}
					} else if tab.agent == .Working && !strings.has_prefix(e.pending_send_text, "/") {
						rid := e.pending_send_req
						text := e.pending_send_text
						if peer_bridge_send(tab_id, rid, peer_prompt_wire_body(text)) {
							e.pending_send_req = 0
							delete(e.pending_send_text)
							e.pending_send_text = ""
							e.inflight_send_req = rid
							e.followup_queued = true
						}
					}
				}
			}
			break
		}
		return false
	}

	// 1. Check outbox deliveries for every owner.
	for owner_tab, &q in peer_outbox {
		if q.inflight_id != c.request_id do continue
		q.inflight_id = 0
		if c.ok && len(q.items) > 0 {
			delete(q.items[0].body)
			delete(q.items[0].owner_pi_session_id)
			ordered_remove(&q.items, 0)
			q.retry_after = {}
			peer_outbox_flush(owner_tab)
		} else if !c.ok && len(q.items) > 0 {
			// Delivery failed (e.g. old bridge closed during pi_reload_all): keep items[0] at head
			// and back off briefly so peer_pi_tick / Pi_Status_Update / Pi_Session_Update re-flushes.
			q.retry_after = time.tick_add(time.tick_now(), PEER_OUTBOX_RETRY)
		}
		return true
	}

	// 2. Check initial prompt deliveries.
	for tab_id, &e in peer_tabs {
		if e.init_prompt_req != c.request_id do continue
		e.init_prompt_req = 0
		if !c.ok {
			e.awaiting_start = false
			reason := c.error != "" ? fmt.tprintf("prompt refused: %s", c.error) : "prompt refused"
			peer_emit_event(e.owner_tab, e.owner_pi_session_id, tab_id, e.session_id, e.title, "idle", err_msg = reason)
		}
		return true
	}
	return true
}

// Called from Request_Cancel (client cancelled or disconnected while pi_tab_send was parked).
peer_pi_on_cancel :: proc(request_id: u64) -> bool {
	if request_id == 0 do return false
	for _, &e in peer_tabs {
		if e.pending_send_req != request_id do continue
		e.pending_send_req = 0
		delete(e.pending_send_text)
		e.pending_send_text = ""
		return true
	}
	return false
}

// Detaches a tracked peer tab so it becomes a normal user session (removes from peer_tabs and
// clears socket peer flag consistently across owner /new and owner close).
@(private = "file")
peer_detach_entry :: proc(tab_id: u64, reason: string) {
	e, ok := &peer_tabs[tab_id]
	if !ok do return
	socket_set_peer_tab(tab_id, false)
	if e.pending_send_req != 0 {
		rid := e.pending_send_req
		e.pending_send_req = 0
		delete(e.pending_send_text)
		e.pending_send_text = ""
		emit_event(Finished_Event{request_id = rid, result = fail(reason)})
	}
	peer_entry_free(e)
	delete_key(&peer_tabs, tab_id)
}

// Called from Pi_Session_Update: detaches a peer that switched conversations (/resume or /new),
// drops stale-conversation outbox items, detaches old peers of a switched owner, and flushes outbox.
peer_pi_on_owner_session_update :: proc(s: ^Open_Session, tab: ^Tab) {
	if s == nil || tab == nil do return
	// If this tab itself is a peer and switched to a different conversation (/resume or /new),
	// detach it from the coordinator, clear agent_text_delivered taint, and notify its owner.
	if pe, is_peer := &peer_tabs[tab.id]; is_peer {
		if pe.peer_pi_session_id == "" && s.pi_session_id != "" {
			pe.peer_pi_session_id = strings.clone(s.pi_session_id)
		} else if pe.peer_pi_session_id != "" && s.pi_session_id != "" && pe.peer_pi_session_id != s.pi_session_id {
			prev_owner := pe.owner_tab
			prev_owner_pi := strings.clone(pe.owner_pi_session_id, context.temp_allocator)
			title := strings.clone(pe.title, context.temp_allocator)
			peer_detach_entry(tab.id, "peer tab switched to a different conversation")
			s.agent_text_delivered = false
			if prev_owner != 0 {
				peer_emit_event(prev_owner, prev_owner_pi, tab.id, s.id, title, "adopted")
			}
			return
		}
	}
	// If owner switched to a different pi session (/new or /resume), detach old peers.
	detach_ids := make([dynamic]u64, context.temp_allocator)
	for peer_tid, &e in peer_tabs {
		if e.owner_tab == tab.id && e.owner_pi_session_id != "" && e.owner_pi_session_id != s.pi_session_id {
			append(&detach_ids, peer_tid)
		}
	}
	for peer_tid in detach_ids {
		peer_detach_entry(peer_tid, "owner tab switched to a different conversation")
	}
	// Drop any queued/in-flight outbox wakeups belonging to an earlier conversation in this owner tab.
	if q, ok := &peer_outbox[tab.id]; ok {
		for i := len(q.items) - 1; i >= 0; i -= 1 {
			it := q.items[i]
			if it.owner_pi_session_id != "" && s.pi_session_id != "" && it.owner_pi_session_id != s.pi_session_id {
				if i == 0 do q.inflight_id = 0
				delete(it.body)
				delete(it.owner_pi_session_id)
				ordered_remove(&q.items, i)
			}
		}
	}
	peer_outbox_flush(tab.id, force = true)
}

// Called when local .UI types or sends a prompt into a session: marks a tracked peer tab as
// user_interacted so non-UI callers cannot close it via pi_tab_close, while keeping coordinator
// ownership, status, send, native wakeups, and depth cap = 1 intact.
peer_pi_on_ui_input :: proc(s: ^Open_Session, caller: Caller) {
	if s == nil || !memory_is_local_user(caller) do return
	tab := session_pi_tab(s)
	if tab == nil do return
	e, ok := &peer_tabs[tab.id]
	if !ok do return
	e.user_interacted = true
}

// Called from Tab_Exited when a peer tab exits (owner exits do NOT detach peers so pi_restart keeps them).
peer_pi_on_tab_exited :: proc(ts: ^Open_Session, tab: ^Tab, exit: Exit_Info) {
	if ts == nil || tab == nil do return
	e, ok := &peer_tabs[tab.id]
	if !ok do return

	if e.pending_send_req != 0 {
		rid := e.pending_send_req
		e.pending_send_req = 0
		delete(e.pending_send_text)
		e.pending_send_text = ""
		emit_event(Finished_Event{request_id = rid, result = fail("the peer tab exited before the prompt could be delivered")})
	}
	e.inflight_send_req = 0
	e.awaiting_start = false
	e.was_busy = false
	e.followup_queued = false
	delete(e.pending_prompt)
	e.pending_prompt = ""
	if !e.closing_by_owner && e.owner_tab != 0 {
		err_msg := ""
		if exit.known && exit.signal != 0 {
			err_msg = fmt.tprintf("exited by signal %d", exit.signal)
		} else if exit.known && exit.code != 0 {
			err_msg = fmt.tprintf("exited with code %d", exit.code)
		}
		peer_emit_event(e.owner_tab, e.owner_pi_session_id, tab.id, ts.id, e.title, "stopped", err_msg = err_msg)
	}
}

// Called from close_session() BEFORE tabs are freed. Cleans up peer entries and detaches
// any peers owned by a closing owner session.
peer_pi_on_session_closed :: proc(s: ^Open_Session, caller: Caller) {
	if s == nil do return
	_ = caller
	tab := session_pi_tab(s)
	if tab == nil do return

	// Case 1: The closed session IS a peer tab.
	if e, ok := &peer_tabs[tab.id]; ok {
		socket_set_peer_tab(tab.id, false)
		if e.pending_send_req != 0 {
			rid := e.pending_send_req
			e.pending_send_req = 0
			delete(e.pending_send_text)
			e.pending_send_text = ""
			emit_event(Finished_Event{request_id = rid, result = fail("the peer tab was closed")})
		}
		if !e.closing_by_owner {
			peer_record_tombstone(tab.id, e^)
			if e.owner_tab != 0 {
				peer_emit_event(e.owner_tab, e.owner_pi_session_id, tab.id, s.id, e.title, "stopped", err_msg = "closed")
			}
		}
		peer_entry_free(e)
		delete_key(&peer_tabs, tab.id)
	}

	// Case 2: The closed session is an OWNER tab — detach its peers (they stay alive as normal user sessions)
	// and free its outbox/counters.
	detach_ids := make([dynamic]u64, context.temp_allocator)
	for peer_tid, &pe in peer_tabs {
		if pe.owner_tab == tab.id {
			append(&detach_ids, peer_tid)
		}
	}
	for peer_tid in detach_ids {
		peer_detach_entry(peer_tid, "owner tab was closed")
	}
	if q, ok := &peer_outbox[tab.id]; ok {
		for item in q.items {
			delete(item.body)
			delete(item.owner_pi_session_id)
		}
		delete(q.items)
		delete_key(&peer_outbox, tab.id)
	}
	delete_key(&peer_spawn_counts, tab.id)
	for i := len(peer_tombstones) - 1; i >= 0; i -= 1 {
		if peer_tombstones[i].owner_tab == tab.id {
			delete(peer_tombstones[i].owner_pi_session_id)
			delete(peer_tombstones[i].title)
			ordered_remove(&peer_tombstones, i)
		}
	}
}

// Periodic tick called from core_tick_body(): expires parked sends, awaiting_start no-run timeouts,
// and retries any outbox wakeups backed off after a transient owner reload failure.
peer_pi_tick :: proc(now := time.Tick{}) {
	if len(peer_tabs) == 0 && len(peer_outbox) == 0 do return
	n := now
	if n == {} do n = time.tick_now()

	for owner_tab, &q in peer_outbox {
		if len(q.items) > 0 && q.inflight_id == 0 {
			peer_outbox_flush(owner_tab, n)
		}
	}

	for tab_id, &e in peer_tabs {
		// 1. Parked pi_tab_send deadline expired.
		if e.pending_send_req != 0 && time.tick_diff(e.pending_send_dead, n) >= 0 {
			rid := e.pending_send_req
			e.pending_send_req = 0
			delete(e.pending_send_text)
			e.pending_send_text = ""
			emit_event(Finished_Event{request_id = rid, result = fail("peer tab did not become ready in time")})
		}

		// 2. awaiting_start expired without peer transitioning to .Working (e.g. a slash command
		// that only displayed status and started no LLM run, including when peer was in .Error).
		if e.awaiting_start && e.inflight_send_req == 0 && time.tick_diff(e.awaiting_deadline, n) >= 0 {
			s, tab := pi_tab(tab_id)
			if s != nil && tab != nil && tab.status == .Running && (tab.agent == .Idle || tab.agent == .Error) && !tab.waiting && !peer_has_subagent_blocker(tab.blockers[:]) {
				e.awaiting_start = false
				peer_emit_event(e.owner_tab, e.owner_pi_session_id, tab_id, s.id, e.title, "idle", agent = peer_agent_name(tab.agent), ran_known = true, ran = false, blockers = tab.blockers[:])
				// If a follow-up send was parked waiting on awaiting_start, flush it now.
				if e.pending_send_req != 0 && peer_bridge_connected(tab_id) {
					rid := e.pending_send_req
					text := e.pending_send_text
					if peer_bridge_send(tab_id, rid, peer_prompt_wire_body(text)) {
						e.pending_send_req = 0
						delete(e.pending_send_text)
						e.pending_send_text = ""
						e.inflight_send_req = rid
						e.awaiting_start = true
						e.awaiting_deadline = time.tick_add(n, PEER_START_WAIT)
					}
				}
			}
		}
	}
}
