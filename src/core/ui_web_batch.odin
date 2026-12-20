package core

// The bundled browser runner never runs native operations. It resolves handles,
// plans against the displayed rows, then uses the ordinary browser command path.
import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:strings"

Web_Batch_Result :: struct {result: Result, request: u64}
Web_Copies :: struct {
	serial, session, request: u64,
	root: string,
	items: []Files_Copy_Item,
	done, skipped: int,
}

ui_web_copies_clear :: proc(c: ^Web_Copies) {
	if c.root == "" do return
	context.allocator = runtime.heap_allocator()
	for it in c.items {
		delete(it.from)
		delete(it.to)
	}
	delete(c.items)
	delete(c.root)
	c^ = {}
}

@(private = "file")
web_batch_current :: proc(serial, session: u64, root: string) -> bool {
	return window_link_web() && window_link_serial() == serial && state.current_session == session &&
	       state.layout.left_tab == .Files && root == ui_web_files_root()
}

@(private = "file")
web_batch_item :: proc(root: string, item: Files_Copy_Item) -> bool {
	for path in ([2]string{item.from, item.to}) {
		if !within(path, root) || ui_web_file_path(root, fmt.tprintf("%s%s", ui_web_root_id(root), path[len(root):])) != path do return false
	}
	return true
}

// Plan against one displayed page. Each write rechecks its originating host;
// undo history and pending copies stay with that host. Return the completed
// moves (even on failure) or the copy plan to the native window.
ui_native_batch :: proc(id, root: string, page: int, o: json.Object, w: ^Ui_Native_Window = nil) -> ([]Files_Copy_Item, string) {
	web := w == nil
	serial, session := u64(0), state.current_session
	if web {
		serial = window_link_serial()
		if !web_batch_current(serial, session, root) do return nil, "Checkout changed"
	} else do session = w.desk.current_session
	if id == "explorer_undo" {
		stack := web ? &viewer.undo : w.undo
		u := files_undo_top(stack, root)
		if u == nil || web && u.kind != .Trash || u.serial != u64(o["serial"].(json.Integer) or_else 0) do return nil, "Nothing to undo here"
		if why := files_undo_check(u^, root); why != "" {
			if web do return nil, why
			w.generation^ += 1
			files_undo_pop(stack)
			return nil, fmt.tprintf("Not undone: %s", why)
		}
		defer {
			if web do ui_sup.sent_version = ~state.version
			else do w.generation^ += 1
		}
		for cmd, i in files_undo_commands(u^) {
			if web {
				args := make(json.Object, context.temp_allocator)
				args["id"] = json.String(cmd.(Restore_Path).id)
				if !web_batch_current(serial, session, root) || !ui_web_file_args("restore_path", args) {
					files_undo_keep_rest(stack, i)
					return nil, fmt.tprintf("Restored %d; checkout or item changed", i)
				}
			} else if w.desk.current_session != session || root != uv_files_root(w.desk) || w.desk.layout.left_tab != .Files {
				files_undo_keep_rest(stack, i)
				return nil, fmt.tprintf("Put back %d; checkout changed", i)
			}
			r, why := ui_native_send(w, cmd)
			if web && (why != "" || !r.ok) {
				files_undo_keep_rest(stack, i)
				return nil, fmt.tprintf("Restored %d; stopped", i)
			}
			if !web && (!r.ok || r.pending) {
				if i == 0 do files_undo_pop(stack)
				else do files_undo_keep_rest(stack, i)
				if r.error == "needs_confirmation" do return nil, "" // the core's bar owns this request
				return nil, fmt.tprintf("Undone %d; stopped: %s", i, r.error)
			}
		}
		if web do window_link_toast(files_undo_done_text(u^), false)
		else do w.toast(files_undo_done_text(u^))
		files_undo_pop(stack)
		return nil, ""
	}
	a, _ := o["paths"].(json.Array)
	if len(a) < (id == "explorer_copy_paths" || id == "explorer_insert" ? 1 : 2) || len(a) > UI_VIEW_EXPLORER_PAGE_MAX do return nil, "Invalid selection"
	paths := make([]string, len(a), context.temp_allocator)
	for x, i in a {
		paths[i] = string(x.(json.String) or_else "")
		if web {
			paths[i] = ui_web_file_path(root, paths[i])
			if paths[i] == "" do return nil, "Invalid selection"
		}
	}
	if !files_batch_paths(root, paths, page, web) do return nil, web ? "Select the visible items again" : "Selection changed. Select the items again."
	if id == "explorer_insert" {
		cmd, why := files_insert_paths(root, paths, o)
		if why != "" do return nil, why
		_, err := ui_native_send(w, cmd)
		return nil, err
	}
	if id == "explorer_copy_paths" {
		clipboard := web ? window_clipboard_set : w.clipboard
		if clipboard == nil do return nil, "Clipboard unavailable"
		relative := bool(o["relative"].(json.Boolean) or_else false)
		quote := bool(o["quote"].(json.Boolean) or_else false)
		for &path in paths {
			if relative do path = path[len(root)+1:]
			if quote do path = drop_shell_quote(path)
		}
		clipboard(strings.join(paths, quote ? " " : "\n", context.temp_allocator))
		return nil, ""
	}
	dir := string(o["dir"].(json.String) or_else "")
	if web && dir != "" {
		dir = dir == ui_web_root_id(root) ? root : ui_web_file_path(root, dir)
		if dir == "" do return nil, "Invalid destination"
	}
	items, why := files_batch_plan(root, dir, paths, id == "explorer_move")
	if why != "" do return nil, why
	if web do for it in items do if !web_batch_item(root, it) do return nil, "File unavailable or checkout changed"
	if id == "explorer_move" {
		for it, i in items {
			if web {
				if !web_batch_current(serial, session, root) || !web_batch_item(root, it) do return nil, fmt.tprintf("Moved %d; checkout changed", i)
			} else if w.desk.current_session != session || root != uv_files_root(w.desk) || w.desk.layout.left_tab != .Files {
				return items[:i], fmt.tprintf("Moved %d; checkout changed", i)
			}
			r, err := ui_native_send(w, Rename_Path{from = it.from, to = it.to})
			if web && (err != "" || !r.ok || r.pending) do return nil, fmt.tprintf("Moved %d of %d; stopped", i, len(items))
			if !web && (!r.ok || r.pending) do return items[:i], fmt.tprintf("Moved %d of %d: %s", i, len(items), r.error)
		}
		text := fmt.tprintf("Moved %d items", len(items))
		if web do window_link_toast(text, false)
		else do w.toast(text)
		return items, ""
	}
	if !web do return items, ""
	c := &viewer.copies
	if c.root != "" do return nil, FS_COPY_RUNNING
	context.allocator = runtime.heap_allocator()
	c.root, c.serial, c.session = strings.clone(root), serial, session
	c.items = make([]Files_Copy_Item, len(items))
	for it, i in items do c.items[i] = {strings.clone(it.from), strings.clone(it.to), it.unique}
	ui_web_copy_step()
	return nil, ""
}

// A stopped queue cannot resume from a confirmation: that token authorizes
// only the current command, never the rest of the selection.
ui_web_copy_stopped :: proc(c: ^Web_Copies, why: string) {
	why := why
	remaining := len(c.items) - c.done
	if why == "needs_confirmation" {
		why = "confirm this item separately"
		remaining -= 1
	}
	window_link_toast(fmt.tprintf("Copy stopped: %s; %d remaining", why, remaining), true)
	ui_web_copies_clear(c)
}

// Only the exact pending request's Finished advances this queue. No link handoff
// can start another item, and no queued item can answer a confirmation.
ui_web_copy_step :: proc() {
	c := &viewer.copies
	if c.root == "" || c.request != 0 do return
	if !web_batch_current(c.serial, c.session, c.root) {
		ui_web_copy_stopped(c, "checkout changed")
	} else if c.done == len(c.items) {
		window_link_toast(fmt.tprintf("Copied %d items; %d skipped", c.done, c.skipped), false)
		ui_web_copies_clear(c)
	} else if it := c.items[c.done]; web_batch_item(c.root, it) {
		reply: Web_Batch_Result
		why := link_web_effect(command_wire_json(Fs_Copy{from = it.from, to = it.to, unique = it.unique}), false, &reply)
		if c.root == "" || c.serial != window_link_serial() do return // detached during dispatch
		if why == "" && reply.result.pending && reply.request != 0 {
			c.request = reply.request
			return
		}
		if why == "" do why = reply.result.error
		ui_web_copy_stopped(c, why)
	} else do ui_web_copy_stopped(c, "file changed")
}
