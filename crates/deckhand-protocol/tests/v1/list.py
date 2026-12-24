#!/usr/bin/env python3
"""Writes `list.txt`: every command of v1 with each argument, each field of its answer and each refusal it names; and what
v1's core sends without being asked: every field of its views, its events and its state stream, with the line of v1's
source that writes it.

    python3 list.py V1_SOURCE           (a checkout of the release tag v0.32.3)
    python3 list.py V1_SOURCE --check   (only says whether list.txt is what it writes)

Where it reads them:
  commands   src/core/command_table.odin, COMMAND_SPECS
  arguments  schema/released-v1.json, which v1 made from its own structs; of v1's internal messages, and of what
             it lets only its window send, the words of the table's `args`. Then what the command's row in
             docs/PROTOCOL.md has besides
  answers    the code that writes them: from each command through `run_command` in src/core/commands.odin to the
             procedure that answers it, and to every procedure and builder that its JSON goes through. What comes later, as
             `finished`, is taken from the procedures in LATER. Then what is only documented:
             COMMAND_RESULT_META in src/core/command_schema.odin, and what docs/PROTOCOL.md writes as `data`
  refusals   the codes that v1's source gives in `data.code`, put at the commands whose rows name them. Those
             that no row names are at `*`, as is what every answer has around its data
  hello      what a link's first message is answered: the same, from the procedures in HELLO
  view:      the same, from the procedure of each view in UI_VIEW_SELECTOR_DECLS (src/core/ui_view.odin), and the answers
             that wait, which come beside the views. Three things say that no key is missing: a view begins with exactly
             the keys that v1 declares there; every line of ui_view*.odin, ui_library.odin and ui_palette.odin that has a key
             in its text was come to; and whatever can't be followed ends the program
  event:     the same, from event_json and what else is sent as an event
  state:     by section, each field of the types that the state stream writes as they are (src/core/state_wire.odin), at
             the line that declares it. `web` is what a browser gets beside them
  values:    the fixed words that a field of a view or an event has, and the fields. An enum's and a table's names are found
             from the line that writes the field. For words that v1 has as texts WORDS says where they are, and it was made
             by looking at what fields had in v1 itself, so one that no test of v1 came to could be missing there
Views, events and the state were held against v1 itself: 298 tests of its core ran with every view, event and section of theirs
written down (28,604 of them), and no field was in one that isn't in the list, nor in the 157 of the 176 fields with fixed words
that had any a word that isn't.

What can't be followed was read by eye. It stands in the tables below beside the line of v1 it was read from, or, for
what v1's window answers, beside a digest of the function. A line that isn't there any more, a function that changed,
and a new place that can't be followed all end this program with their names."""

import bisect
import hashlib
import itertools
import json
import pathlib
import re
import sys

BY_HAND = {
    # command: (arguments, fields of the answer)
    "browser_wait": ([], ["waited_ms"]),  # the row: `data {waited_ms}`
    "claude.comments": ([], ["images.no", "images.path"]),  # the row of the table of reports
    "browser_click": ([], ["clipboard_changed"]),  # "Any action: the page changing the clipboard ..."
    "browser_select": (["value"], []),
    "app_call": ([], ["code", "error"]),  # "The finished event carries the app's reply as sent"
    "notifications_list": ([], [f"entries.{f}" for f in "id kind title summary session tab_id job at read".split()]),  # "The bell"
    "panel.action": ([], ["focus_tab_id"]),  # section 5, `panel.action`
    "mod_exec": ([], ["exec_id", "state"]),  # src/core/mod_exec.odin
    "mod_exec_status": ([], [f for f in "exec_id state code signal timed_out cancelled truncated duration_ms stdout stderr".split()]),
    "projects_forget_missing": ([], ["removed"]),
    # Shapes inside an argument, from schema_write_codec in src/core/command_schema.odin
    "panel.set": ([f"rows.{f}" for f in ("text tone head id copy_id title subtitle badge chips.label chips.tone started_ms ended_ms clickable "
        "actions.id actions.label actions.tone actions.confirm actions.prompt progress progress_tone cost_text indent collapsed group_id "
        "worktree_cwd task output cwd exit_code skills tokens_in tokens_out tokens_cache context_tokens context_limit thinking").split()], []),
    "action_items.set": ([f"items.{f}" for f in "id rev title context mode options.label options.description allow_free_text default_plan status answer_selected answer_text".split()], []),
    "claude.todos": ([f"todos.{f}" for f in "content status active_form".split()], []),
    "claude.background": ([f"tasks.{f}" for f in "id kind status description command".split()] + [f"crons.{f}" for f in "id schedule recurring prompt".split()], []),
    "set_notifications": (["finished", "waiting", "errors", "jobs"], []),
    "harness_overlay_set": (["status_rules.match_text", "status_rules.target_status"], []),
}

# Words that a row uses as a code of something else.
NOT_A_REFUSAL = {"read", "queued", "working", "idle"}

ACTED = "action hit.role hit.name hit.tag hit.ref url navigated loading download dialog popup clipboard_changed".split()
RECORDED = "recording.on recording.started_now recording.for_s next".split()
# What v1's window answers to the commands that the core hands to it.
WINDOW = {
    "Browser_Tabs": [f"tabs.{f}" for f in "tab_id session title url loading page on_screen comments recording".split()],
    "Browser_Comments": ["session"] + [f"comments.{f}" for f in "comment_id n source tab_id what text has_crop".split()],
    "Browser_Read": "mode text chars truncated url title frames".split(),
    "Browser_Screenshot": "path w h bytes scale rect.x rect.y rect.w rect.h on_screen".split(),
    "Browser_Page_Wait": ["waited_ms"],
    "Browser_Console": RECORDED + [f"entries.{f}" for f in "seq level text source".split()],
    "Browser_Network": RECORDED + [f"entries.{f}" for f in "seq method url type status mime failed done".split()],
    "Browser_Click": ACTED + ["x", "y"],
    "Browser_Hover": ACTED + ["x", "y"],
    "Browser_Type": ACTED + ["chars", "submitted"],
    "Browser_Press": ACTED + ["keys"],
    "Browser_Select": ACTED + ["chosen.label"],
    "Browser_Upload": ACTED + ["files"],
    "Browser_Scroll": ACTED + ["scroll_x", "scroll_y", "moved"],
    "App_Input": ["sent"],
    "App_Screenshot": "path w h bytes seq tick scale rect.x rect.y rect.w rect.h visible".split(),
    "Markdown_Follow": ["follow", "path", "anchor"],
    "Editor_State": ("tab_id path view dirty language lines bytes eol indent cursor.line cursor.col selection.from.line selection.from.col "
        "selection.to.line selection.to.col selection.bytes selection.text disk wrap visible.from visible.to refused "
        "git.tracked git.added git.modified git.removed").split(),
}
# (file, how the function's first line starts, digest of it): where WINDOW was read.
WINDOW_READ_FROM = [
    ("window/crates/deckhand-browser/src/tabs.rs", "    fn list(&self,", "c3018e3409fb"),
    ("window/crates/deckhand-browser/src/tabs.rs", "    fn comments(&self,", "2f9759478b4c"),
    ("window/crates/deckhand-browser/src/tabs.rs", "    fn write_shot(&mut self,", "5d48aebf696f"),
    ("window/crates/deckhand-browser/src/agent.rs", "    fn entries(&self,", "d9764a642650"),
    ("window/crates/deckhand-browser/src/agent.rs", "fn entry_json(", "d82d28f8f8c1"),
    ("window/crates/deckhand-browser/src/agent.rs", "    fn read_step(&mut self,", "f3a1dd7ea46a"),
    ("window/crates/deckhand-browser/src/act.rs", "    fn act_result(&self,", "6345ffac0142"),
    ("src/native/browser_read.js", "((mode, ", "4fc3e726f0c3"),
    ("src/native/browser_act.js", "  const describe = ", "106d97d6e9c5"),
    ("window/crates/deckhand-app-tab/src/view.rs", "    pub(crate) fn agent_input(&mut self,", "eeb14958cac3"),
    ("window/crates/deckhand-app-tab/src/view.rs", "    fn shot_now(&mut self,", "d515c7764112"),
    ("window/src/surfaces.rs", "    fn file_command(&mut self,", "36bcec7388e8"),
    ("window/src/surfaces.rs", "    fn editor_state(&self,", "d8078878c3e7"),
    ("window/src/surfaces.rs", "fn follow(", "1262ec07c7cb"),
]

# What the code of an answer doesn't show by itself, by (file in src/core, the line of it). What stands there is one of
#   [...]          the keys at that place; one that starts with a comma is beside the key before, not in it. []: nothing,
#                  or the keys are data (a map by some name)
#   "Type"         a struct that is written as it is, or an enum whose names are the keys
#   "procedure"    what that one returns; "procedure:builder": what it writes to that builder; ",procedure": what it
#                  returns begins beside the key before
#   {command: …}   each its own
READ_BY_EYE = {
    ("commands.odin", 'if private_data != "" do r.data = private_data // launch retry: only in the caller\'s reply'): {
        "New_Claude_Session": [f"retry.{f}" for f in "type project_id harness use_default_for_now command".split()],
        "New_Claude_Tab": [f"retry.{f}" for f in "type project_id session harness use_default_for_now command".split()],
    },  # project_launch_refusal in harness_project.odin
    ("tabhost_route.odin", "r = result_clone(a.result, context.temp_allocator)"): WINDOW,
    ("claude_disk.odin", "r, ch := disk.resume(p, f, caller)"): ["created_id"],
    ("claude_accounts.odin", 'fmt.sbprintf(b, `,"%s_accounts":[`, harness_word(harness))'): ["claude_accounts", "codex_accounts"],
    ("tab_harness.odin", 'if s := HARNESS_SPECS[claude_kind_harness(h)].wire_harness_json; s != "" {'): [",harness"],
    ("session_info.odin", 'fmt.sbprintf(&b, `,"%s":`, kv[0])'): "id file project cwd title created modified model agent used".split(),
    ("session_info.odin", "sr.data = r.data"): "text id file project cwd title created modified model agent used".split(),
    ("json_write.odin", "strings.write_string(b, r.data) // already JSON"): [],  # what each command has of its own
    ("window_hooks.odin", "return r.result, r.changed"): [],  # the window's own test hook
    ("editor_commands_core.odin", 'return fmt.tprintf(`{{"hash":"%s",%s,"same":true}}`, h, data[1:p])'): ["path"],
    ("editor_commands_core.odin", 'return fmt.tprintf(`{{"hash":"%s",%s`, h, data[1:])'): "fs_list_json",
    ("jobs.odin", 'data, err := fsio_read_bytes(fmt.tprintf("%s/meta.json", r.fullpath), {max_bytes = 1 << 20, use_fsnap = false})'): "job_finish:mb",
    ("jobs.odin", 'if b, bok := o["read"].(json.Boolean); bok do read = bool(b)'): [],
    ("services_run.odin", "wire_write(b, &r, type_info_of(Service_Row))"): "Service_Row",
    ("app_wire.odin", 'fmt.sbprintf(&b, `{{"seq":%d,"event":%s}}`, r.seq, r.line)'): [],  # the app's own event
    ("memory_query.odin", "data, err := run(ctx, &cancelled, context.temp_allocator)"): {"Memory_Query": "mq_run_job_raw", "Search_Chats": "chat_search_run"},
    ("memory_query.odin", "result     = {ok = true, data = strings.clone(d.data, context.temp_allocator)},"): {"Memory_Query": "mq_run_job_raw", "Search_Chats": "chat_search_run"},
    ("memory_read_session.odin", "result     = {ok = true, data = strings.clone(d.data, context.temp_allocator)},"): "memory_read_session_run_job",
    ("fs_copy.odin", 'skipped := c.skipped != "" ? fmt.tprintf(`,"skipped":%s`, c.skipped) : ""'): "copy_skipped_json",
    ("memory_tree.odin", "raw, err := json.marshal(children, allocator = context.temp_allocator)"): "Memory_Tree_Line",
    ("memory_tree.odin", "raw, merr := json.marshal(lines, allocator = context.temp_allocator)"): "Memory_Tree_Line",
    ("scope.odin", "json_quote(b, p.cwd)"): [],
    ("customization.odin", "json_quote(&b, h)"): [],
    ("json_write.odin", "for sec in Sort_Section do kv_str(&so, enum_wire_name(sec), enum_wire_name(sb.sort[sec]))"): "Sort_Section",
    ("json_write.odin", "for f in Sidebar_Fold do kv_bool(&fo, enum_wire_name(f), sb.folded[f])"): "Sidebar_Fold",
    ("json_write.odin", "key(&cf, enum_wire_name(k))"): [],  # by the kind of caller
    ("json_write.odin", "for cl in Command_Class do kv_str(&ko, enum_wire_name(cl), enum_wire_name(s.settings.confirm[k][cl]))"): "Command_Class",
    ("json_write.odin", "for k in Tab_Kind_Id do kv_str(&cc, enum_wire_name(k), enum_wire_name(s.settings.confirm_close[k]))"): "Tab_Kind_Id",
    ("json_write.odin", "for e in pi_integration_optional() do kv_bool(&pe, e.name, e.on)"): [],  # by the extension's name
    ("json_write.odin", "for g in Bell_Group do kv_bool(&bo, enum_wire_name(g), g not_in s.settings.bell_off)"): "Bell_Group",
    ("json_write.odin", "for g in Bell_Group do kv_str(&mo, enum_wire_name(g), OS_WHEN_NAMES[bell_os_when(s.settings, g)])"): "Bell_Group",
    ("json_write.odin", "for g in Bell_Group do kv_str(&so, enum_wire_name(g), BELL_SOUND_NAMES[bell_sound_of(s.settings, g)])"): "Bell_Group",
    ("json_write.odin", "key(&fo, enum_wire_name(f))"): "Folder_Kind",
    # the views; whether a command may be sent is by the command's name
    ("ui_palette.odin", "json_quote(out, id)"): [],
    ("ui_view_desk.odin", 'fmt.sbprintf(b, `"%s":%v`, command_type(cmd), caller_may(caller, cmd))'): [],
    ("ui_view_desk.odin", 'fmt.sbprintf(b, `,"%s":%v`, id, web_may_run(id, command_spec(id).who))'): [],
    ("ui_view_desk.odin", 'fmt.sbprintf(b, `,"%s":%v`, command_type(cmd), caller_may(caller, cmd))'): [],
    ("ui_view_desk.odin", 'fmt.sbprintf(b, `,"%s":%v`, id, allowed)'): [],
    ("ui_view_desk.odin", "strings.write_string(b, e.text)"): [],  # what uv_history wrote, which is followed where nothing is kept
    ("ui_view_desk.odin", "strings.write_string(b, cp.applied)"): ",uv_applied_evidence",
    ("ui_view_desk.odin", 'if to := pane_neighbour(&os, p.id, dir); to != 0 do fmt.sbprintf(b, `,"%s":%d`, enum_wire_name(dir), to)'): "Pane_Dir",
    ("ui_view_desk.odin", 'fmt.sbprintf(b, `"%d":{{`, to.id)'): [],  # by a pane
    ("ui_view_desk.odin", 'fmt.sbprintf(b, `"%d":"`, from.id)'): [],
    ("ui_view_control_plane.odin", 'fmt.sbprintf(b, `,"%s":{{"skills":%d,"subagents":%d,"extensions":%d,"mcp":%d,"prompts":%d}}`, name, counts[.Skills], counts[.Subagents], counts[.Extensions], counts[.MCP], counts[.Prompts])'): ["global_tools", "project_tools"],
    ("ui_view_control_plane.odin", 'fmt.sbprintf(b, `,"%s_accounts":[`, id)'): ["claude_accounts", "codex_accounts", "agy_accounts"],
    ("ui_view_automation.odin", 'json_quote(b, fmt.tprintf("%d:%s:%d", tab.id, q.id, q.rev))'): [],  # by a tab and its question
    ("ui_library.odin", "if repos == nil && len(hidden) + len(pins) == 0 do return x.json, x.hash"): "library_sessions:b",
    ("ui_library.odin", 'if cache.view != "" && cache.view_stamp == stamp do return cache.view, cache.view_hash'): [],  # what is below
    ("ui_library.odin", "return cache.view, cache.view_hash"): ["repositories", "history.hidden", "history.pinned", "history.pin_index", "history.pin_count"],
    ("ui_library.odin", 'fmt.sbprintf(b, `"%d":`, id)'): [],  # by a project
    ("ui_library.odin", "json_quote(b, id)"): [],  # by a conversation
    # the events, and what only a browser gets
    ("jobs.odin", "json_quote(&b, p[0])"): "title status headline run run_dir summary_path".split(),
    ("web_view.odin", "rows(&r, &p, choices)"): "rows:b",
    ("web_view.odin", 'fmt.sbprintf(&b, `%s"%d":["%s","%s",%d,`, i > 0 ? "," : "", t.id, ROW_STATUS_NAMES[v.dot], enum_wire_name(status_mark(v)), pct)'): [],  # by a tab: its dot, its mark, its progress, what it waits for
}

# Lines that the keys in READ_BY_EYE were read from, where that isn't the line it has them at.
READ_THERE = [
    ("session_info.odin", 'for kv in ([?][2]string{{"id", f.id}, {"file", f.file}, {"project", f.project}, {"cwd", f.cwd}, {"title", redact_secrets(f.title)}, {"created", f.created}, {"modified", f.modified}, {"model", f.model}, {"agent", f.agent}, {"used", f.used}}) {'),
    ("harness_project.odin", 'private_data^ = fmt.tprintf(`%s,"retry":{{"type":%q,%s,"harness":%q,"use_default_for_now":true,"command":%s}}}}`, data[:len(data)-1], command_type(cmd), target, enum_wire_name(h), command_wire_json(retry))'),
    ("ui_library.odin", 'uv_b(&b, `,"hidden":`, mark.hide)'),
    ("ui_library.odin", 'if mark.pin > 0 do fmt.sbprintf(&b, `,"pinned":true,"pin_index":%d,"pin_count":%d`, mark.pin - 1, len(pins))'),
    ("ui_library.odin", 'strings.write_string(&b, `,"repositories":[`)'),
    ("jobs.odin", 'pairs := [?][2]string{{"title", e.title}, {"status", e.status}, {"headline", e.headline}, {"run", e.run}, {"run_dir", e.run_dir}, {"summary_path", e.summary_path}}'),
    ("harness_project.odin", 'target := session == 0 ? fmt.tprintf(`"project_id":%d`, pid) : fmt.tprintf(`"session":%d`, session)'),
]

# Where a bracket is opened by the first round of a loop and closed after it if there was one: read right all the same.
BRACKETS_ARE_RIGHT = {
    ("browser_facts.odin", 'if len(f.downloads) > 0 do strings.write_byte(b, \']\')'),
    ("editor_commands_core.odin", "if n > 0 do strings.write_byte(&b, ']')"),
    # `ide` is opened by the second round of a loop, and closed after it: AGAIN_INSIDE has what that round writes
    ("ui_view_desk.odin", 'strings.write_string(b, "}}")'),
}
# By view: what a loop's first round writes at one place, and the second inside of another key: (there, here, the line).
AGAIN_INSIDE = {
    "panes": ("sessions.ide", "sessions", ("ui_view_desk.odin", 'uv_u(b, i == 0 ? `,"active":` : `,"ide":{"active":`, active)')),
}

# The procedures that end a request that was answered `pending`, and the commands that wait for it. Empty: what they
# send was already found with the command, or has no data.
LATER = {
    "apply": [],  # rescan, refresh_shell_env and what pi's bridge did: `ok` and `error`
    "changes_op_done": ["Changes_Stage", "Changes_Unstage", "Changes_Stage_Hunk", "Changes_Discard", "Changes_Commit"],
    "claude_wait_tick": ["Claude_Wait_Idle"],
    "claude_wait_cancel": ["Claude_Wait_Idle"],
    "fs_copy_done": ["Fs_Copy"],
    "page_open_tab": ["Machine_Open_Page"],
    "page_forward_close": ["Machine_Open_Page"],
    "fan_answer": ["Mark_All_Read"],
    "forward_finish": [],  # another machine's answer to the same command
    "async_job_pool_tick": ["Memory_Query", "Search_Chats"],
    "async_job_pool_cancel": ["Memory_Query", "Search_Chats"],
    "async_job_pool_cancel_tab": ["Memory_Query", "Search_Chats"],
    "async_job_pool_shutdown": ["Memory_Query", "Search_Chats"],
    "memory_read_session_tick": ["Memory_Read_Session"],
    "memory_read_session_cancel": ["Memory_Read_Session"],
    "memory_read_session_shutdown": ["Memory_Read_Session"],
    "memory_sync_shutdown": ["Memory_Rebuild"],
    "memory_sync_tick": ["Memory_Rebuild"],
    "memory_rebuild_cancel": ["Memory_Rebuild"],
    "mod_prompt_finish": ["Mod_Ui_Prompt"],
    "peer_detach_entry": ["Pi_Tab_Send"],
    "peer_pi_on_tab_exited": ["Pi_Tab_Send"],
    "peer_pi_on_session_closed": ["Pi_Tab_Send"],
    "peer_pi_tick": ["Pi_Tab_Send"],
    "peer_wait_wake_ask": ["Peer_Wait"],
    "peer_mail_on_cancel": ["Peer_Wait"],
    "peer_mail_tick": ["Peer_Wait"],
    "pi_handoff_answer": [],  # the other machine's answer to its last part: `created_id`
    "tab_host_finished_msg": [],  # the window's answer: WINDOW
    "tab_host_tick": [],
    "tab_host_detached": [],
    "wt_cleanup_done": ["Worktree_Cleanup"],
}
# Those that only pass such an end on, and which of their arguments it is.
PASSES_ON = {"claude_wait_finish": 1, "page_finish": 1, "handoff_finish": 0}

# What answers the first message of a link: of the socket, and of a browser.
HELLO = ["welcome_json", "web_hello_data"]


# ---- Arguments, documented answers and refusals

def commands(source):
    """Name, words of `args`, who may send it."""
    table = (source / "src/core/command_table.odin").read_text()
    table = table[table.index("COMMAND_SPECS"):]
    starts = [m.start() for m in re.finditer(r'\{type = "', table)] + [len(table)]
    for start, end in zip(starts, starts[1:]):
        row = table[start:end]
        text = lambda key: (re.search(key + r' = "((?:[^"\\]|\\.)*)"', row) or [None, ""])[1]
        yield text("type"), text("args"), re.search(r"who = \.(\w+)", row)[1]


def words(args):
    """`session, cwd?, a | b` -> each with whether it is needed."""
    args = re.sub(r"\([^)]*\)", " ", args)
    return [(w, not optional and "|" not in args) for w, optional in re.findall(r"([a-z_][a-z_0-9]*)(\?)?", args)]


def fields_of_schema(schema, path=""):
    if schema.get("type") == "array":
        return fields_of_schema(schema.get("items", {}), path)
    inside = schema.get("properties")
    if not inside:
        return [path] if path else []
    return [field for key, of in inside.items() for field in fields_of_schema(of, f"{path}.{key}" if path else key)]


def fields_of_text(text, at, path=""):
    """The names in `{a, b?, c: [{d}]}`, which starts at `at`; and where it ends."""
    found, at, depth, name = [], at + 1, 0, None
    while at < len(text):
        c = text[at]
        if c == "}" and depth == 0:
            return found, at + 1
        if name is None and depth == 0:
            m = re.compile(r'"?([a-z][a-z_0-9]*)"?').match(text, at)
            if m:
                name = f"{path}.{m[1]}" if path else m[1]
                found.append(name)
                at = m.end()
                continue
        if c == "{":
            inside, at = fields_of_text(text, at, name or path)
            if inside and name:
                found = [f for f in found if f != name] + inside
            continue
        if c in "([":
            depth += c == "("
        elif c in ")]":
            depth = max(0, depth - (c == ")"))
        elif c == "," and depth == 0:
            name = None
        at += 1
    return found, at


def arguments_of_row(row):
    """Of its second column, without the values that an argument can have."""
    column = re.sub(r"\([^)]*\)", "", re.split(r"(?<!\\)\|", row)[2])
    return re.findall(r"`([a-z_][a-z_0-9]*)`", re.sub(r":\s*(`\w+`\s*(\\\|\s*)?)+", "", column))


def answers_of_row(row):
    found = []
    for m in re.finditer(r"`?data`?(?:\.([a-z_]+))?`?[^{}`|]{0,24}`?(?=[\[{])", row):
        at = row.index("{", m.end()) if "{" in row[m.end():m.end() + 2] else None
        if at is not None:
            found += fields_of_text(row, at, m[1] or "")[0]
    return found


def rows(source):
    """Each command's rows in docs/PROTOCOL.md."""
    found = {}
    for line in (source / "docs/PROTOCOL.md").read_text().splitlines():
        if line.startswith("| `"):
            for name in re.findall(r"`([a-z_.]+)`", line.split(" | ")[0].removesuffix("|")):
                found.setdefault(name, []).append(line)
    return found


def codes(source):
    """With what the core refuses, and with what the window does, which only has the commands about pages and apps."""
    core = [p for p in (source / "src/core").glob("*.odin") if not p.stem.endswith("_test")]
    window = [p for crate in ("deckhand-browser", "deckhand-app-tab") for p in (source / f"window/crates/{crate}/src").glob("*.rs") if p.stem != "tests"]
    return codes_in(core), codes_in(window)


def codes_in(files):
    found = set()
    for path in files:
        text = path.read_text()
        text = text.split("#[cfg(test)]")[0]
        found |= set(re.findall(r'\b(?:refused|ended|refuse|code_fail|peer_code_fail|not_ready)\(\s*"([a-z_]+)"', text))
        found |= set(re.findall(r'\b(?:refused|end_agents)\([^"]*"[^"]*",\s*"([a-z_]+)"\)', text))
        found |= set(re.findall(r'"code\\?":\\?"([a-z_]+)', text))
        found |= set(re.findall(r'Err\(\("([a-z_]+)", ', text)) | set(re.findall(r'Some\(\("([a-z_]+)", ', text)) | set(re.findall(r'\), "([a-z_]+)"\)\)', text))
        for block in re.findall(r"ROUTE_CODES := \[\?\]string\{([^}]*)\}", text):
            found |= set(re.findall(r'"([a-z_]+)"', block))
    return found - NOT_A_REFUSAL


# ---- Odin as far as it is needed: procedures, their statements, and what is between brackets

OPEN, CLOSE = "([{", ")]}"
NAME = re.compile(r"[A-Za-z_]\w*$")
CALL = re.compile(r"(?<![\w.])((?:[A-Za-z_]\w*\.)*[A-Za-z_]\w*)\(")
HEAD = re.compile(r"(?:#partial\s+|#reverse\s+|#no_bounds_check\s+)*(if|for|switch|when|defer|return|break|continue)\b")


def masked(text):
    """The text with comments blanked, and `~` for what is inside of quotes, everything at the place it had."""
    out, at = list(text), 0
    while at < len(text):
        end, fill = at + 1, None
        if text.startswith("//", at):
            end, fill = text.find("\n", at) % (len(text) + 1), " "
        elif text.startswith("/*", at):
            depth, end, fill = 1, at + 2, " "
            while depth and end < len(text):
                step = {"/*": 1, "*/": -1}.get(text[end:end + 2], 0)
                depth, end = depth + step, end + (2 if step else 1)
        elif text[at] in "`\"'":
            while text[end] != text[at]:
                end += 2 if text[end] == "\\" and text[at] != "`" else 1
            at, fill = at + 1, "~"
        for k in range(at, end) if fill else ():
            if fill == "~" or text[k] != "\n":  # (a string over several lines is one line of code)
                out[k] = fill
        at = end + (fill == "~")
    return "".join(out)


def matching(code, at):
    """Where the bracket at `at` is closed."""
    depth = 0
    for k in range(at, len(code)):
        if code[k] in OPEN:
            depth += 1
        elif code[k] in CLOSE:
            depth -= 1
            if depth == 0:
                return k
    raise ValueError(at)


def trimmed(code, a, b):
    while a < b and code[a].isspace():
        a += 1
    while b > a and code[b - 1].isspace():
        b -= 1
    return a, b


def split(code, a, b, by=","):
    """The places between the separators that aren't in brackets."""
    parts, depth, start = [], 0, a
    for k in range(a, b):
        if code[k] in OPEN:
            depth += 1
        elif code[k] in CLOSE:
            depth -= 1
        elif code[k] == by and depth == 0:
            parts.append((start, k))
            start = k + 1
    return [part for part in (trimmed(code, *part) for part in parts + [(start, b)]) if part[0] < part[1]]


def find(code, a, b, pattern):
    """The first place outside of brackets where the pattern is."""
    pattern, depth = re.compile(pattern), 0
    for k in range(a, b):
        if code[k] in OPEN:
            depth += 1
        elif code[k] in CLOSE:
            depth -= 1
        elif depth == 0 and pattern.match(code, k):
            return k
    return None


def named(code, a, b):
    """Of `{one = …, other = …}`: each name's value."""
    starts = [(re.compile(r"(\w+)\s*=(?!=)\s*").match(code, *part), part[1]) for part in split(code, a, b)]
    return {name[1]: (name.end(), end) for name, end in starts if name}


class Procedure:
    def __init__(self, file, name, at, params, results, body):
        self.file, self.name, self.at, self.params, self.results, self.body = file, name, at, params, results, body
        self.statements = None

    def tree(self):
        if self.statements is None:
            self.statements = statements(self.file, *self.body)
        return self.statements

    def holds(self, other):
        return self is not other and self.file is other.file and self.body[0] < other.at < self.body[1]


class File:
    def __init__(self, path):
        self.name, self.text = path.name, path.read_text()
        self.code = masked(self.text)
        self.lines = [0] + [m.end() for m in re.finditer("\n", self.text)]
        self.procedures = [p for p in map(self.procedure, re.finditer(r"(?m)^[ \t]*(\w+)\s*::\s*proc\b[^(\n]*\(", self.code)) if p]
        self.strings = {m[1]: (m.end(), self.statement_end(m.end(), len(self.code))) for m in re.finditer(r"(?m)^(\w+)\s*::\s*(?=[\"`])", self.code)}

    def procedure(self, start):
        code, close = self.code, matching(self.code, start.end() - 1)
        params = [self.text[a:b].partition(":") for a, b in split(code, start.end(), close)]
        params = [[name.strip().lstrip("$").removeprefix("using ").strip(), kind.split("=")[0].strip()] for name, _, kind in params]
        for one, after in zip(params[-2::-1], params[:0:-1]):
            one[1] = one[1] or after[1]  # `quiet, in_ide: bool`
        at, results = close + 1, []
        arrow = re.compile(r"\s*->\s*").match(code, at)
        if arrow and code[arrow.end()] == "(":
            at = matching(code, arrow.end()) + 1
            results = [self.text[a:b].partition(":") for a, b in split(code, arrow.end() + 1, at - 1)]
            results = [name.strip() if colon else "" for name, colon, _ in results]
        elif arrow:
            at, results = re.compile(r"[^\n]*?(?= \{|\n)").match(code, arrow.end()).end(), [""]
        body = re.compile(r"[^\S\n]*(?:where[^{\n]*)?\{").match(code, at)
        return Procedure(self, start[1], start.start(1), [tuple(p) for p in params], results, (body.end(), matching(code, body.end() - 1))) if body else None

    def line(self, at):
        return bisect.bisect_right(self.lines, at)

    def line_text(self, at):
        return self.text[self.lines[self.line(at) - 1]:].split("\n", 1)[0].strip()

    def statement_end(self, start, end):
        at = start
        while at < end:
            if self.code[at] in OPEN:
                at = matching(self.code, at)
            elif self.code[at] in ";}":
                return at
            elif self.code[at] == "\n":
                so_far = self.code[start:at].rstrip()
                if so_far and not re.search(r"(?:[,+\-*/&|=<>?:.(!]|\bor_else|\bin)$", so_far):
                    return at
            at += 1
        return end


# A statement is (kind, start, end, parts). The parts, by the kind:
#   if, when   the condition, what follows, what follows `else` or None
#   for        its head, its body
#   switch     its head, the cases: each what is before the colon, and the statements
#   block      its statements
def statements(file, at, end):
    found = []
    while True:
        while at < end and (file.code[at].isspace() or file.code[at] == ";"):
            at += 1
        if at >= end:
            return found
        label = re.compile(r"\w+:\s*(?=(?:#partial\s+)?(?:for|switch|if)\b)").match(file.code, at)
        one, at = statement(file, label.end() if label else at, end)
        found.append(one)


def statement(file, start, end):
    code, word = file.code, HEAD.match(file.code, start)
    kind = word[1] if word else "do"
    if code[start] == "{":
        close = matching(code, start)
        return ("block", start, close, statements(file, start + 1, close)), close + 1
    if kind in ("if", "when", "for"):
        opens = body_start(file, word.end(), end)
        then, at = body(file, opens, end)
        head, otherwise = trimmed(code, word.end(), opens), None
        other = re.compile(r"\s*else\b\s*").match(code, at) if kind != "for" else None
        if other and other.end() <= end:
            if re.compile(r"\{|do\b").match(code, other.end()):
                otherwise, at = body(file, other.end(), end)
            else:
                one, at = statement(file, other.end(), end)
                otherwise = [one]
        return (kind, start, at, (head, then, otherwise) if kind != "for" else (head, then)), at
    if kind == "switch":
        opens = body_start(file, word.end(), end)
        close, marks, at = matching(code, opens), [], opens + 1
        while (found := find(code, at, close, r"(?<![\w.])case\b")) is not None:
            marks.append(found)
            at = found + 4
        cases = []
        for mark, following in zip(marks, marks[1:] + [close]):
            colon = find(code, mark + 4, following, ":")
            cases.append((trimmed(code, mark + 4, colon), statements(file, colon + 1, following)))
        return ("switch", start, close + 1, (trimmed(code, word.end(), opens), cases)), close + 1
    if kind == "defer":
        one, at = statement(file, trimmed(code, word.end(), end)[0], end)
        return ("defer", start, at, None), at
    at = file.statement_end(start, end)
    return (kind, *trimmed(code, start, at), None), max(at, start + 1)


def body_start(file, start, end):
    """Of a head that starts at `start`: its `{` or `do`."""
    at = start
    while at < end:
        if file.code[at] == "{":
            before = file.code[start:at].rstrip()
            if not before or file.code[at - 1].isspace() and not re.search(r"[=,(&|+:<>!]$", before):
                return at
            at = matching(file.code, at)
        elif file.code[at] in "([":
            at = matching(file.code, at)
        elif re.compile(r"(?<!\w)do\b").match(file.code, at):
            return at
        at += 1
    raise ValueError(f"{file.name}:{file.line(start)}")


def body(file, opens, end):
    if file.code[opens] == "{":
        close = matching(file.code, opens)
        return statements(file, opens + 1, close), close + 1
    one, at = statement(file, trimmed(file.code, opens + 2, end)[0], end)
    return [one], at



# ---- What a command's code writes into its answer

# JSON that isn't written with a key of its own (whole commands and schemas), or that says nothing about the answer.
NOT_FOLLOWED = {"write_command", "command_wire_json", "command_schema_json", "command_result_schema_json", "command_example_json", "job_caller_unattended"}
# Read by READ_BY_EYE at the line that calls them.
BY_ITS_CALLER = {"fsio_read_bytes", "wire_write"}
# Answers with one key a pair: name, value, name, value.
PAIRS = {"doc_json"}
A_VALUE = re.compile(r"(strconv|time|math|utf8|hash|hex|os|filepath|runtime|slice|sha2|base64)\.|(enum_wire_name|len|int|u64|i64|f64|min|max|size_of)$")
AS_IT_IS = {"strings.clone", "string", "strings.trim_space", "strings.trim_suffix", "strings.trim_prefix", "strings.trim_right", "result_clone"}

# Where the JSON is that was written so far: the open brackets, each with the key it is at; the string being written,
# if one is; and the last string, which is a key if a colon follows.
NOTHING = ((), None, "")
IN_AN_OBJECT = ((("{", ("",)),), None, "")


class Unknown(str):
    """A string that isn't known here: where it comes from, or what it can be."""
    place, options, stands = None, None, None


class Frame:
    """A procedure while it answers one command: what its parameters were given, and by whom."""

    def __init__(self, procedure, command, given, caller):
        self.procedure, self.file, self.command, self.given, self.caller = procedure, procedure.file, command, given, caller

    def callers(self):
        frame = self
        while frame:
            yield frame
            frame = frame.caller

    def times(self, procedure):
        return sum(frame.procedure is procedure for frame in self.callers())

    def text(self, place):
        return self.file.text[slice(*place)]


class Reader:
    def __init__(self, source):
        core = source / "src/core"
        self.files = [File(path) for path in sorted(core.glob("*.odin")) if not path.stem.endswith("_test")]
        self.procedures, self.strings = {}, {}
        for file in self.files:
            self.strings.update({name: (file, place) for name, place in file.strings.items()})
            for procedure in file.procedures:
                self.procedures.setdefault(procedure.name, []).append(procedure)
        dispatch = next(file for file in self.files if file.name == "commands.odin")
        start = dispatch.code.index("Command :: union {")
        inside = dispatch.code[start:matching(dispatch.code, dispatch.code.index("{", start))]
        names = re.findall(r"(?m)^\t(\w+),", inside)
        codec = next(file for file in self.files if file.name == "command_codec.odin").text
        renamed = dict(re.findall(r'\{(\w+), "([^"]+)"\}', codec[codec.index("COMMAND_NAMES"):codec.index("Cmd_Tx ::")]))
        self.commands = {name: renamed.get(name, name.lower()) for name in names}
        self.dispatch = self.procedures["run_command"][0]
        self.unread, self.used, self.crooked, self.busy, self.running = {}, set(), set(), set(), []
        self.places = {}  # of a key: where it was first written
        self.passed = set()  # every line that a key was read from
        self.view = None  # which one is read

    # Procedures and names

    def called(self, name, frame):
        """The procedure of that name as it is seen from here."""
        inside = frame.procedure
        alias = re.compile(r"\b" + re.escape(name) + r" :: (\w+)[ \t]*\n").search(frame.file.code, *inside.body)
        found = self.procedures.get(alias[1] if alias else name, [])
        top = [p for p in found if not any(q.holds(p) for q in p.file.procedures)]
        for some in (
            [p for p in found if inside.holds(p)],
            [p for p in found if any(q.holds(p) and q.holds(inside) for q in p.file.procedures)],
            [p for p in top if p.file is frame.file],
            top,
        ):
            if some:
                return some[0]
        return None

    def enter(self, procedure, args, frame):
        given, command, at = {}, None, 0
        for a, b in args:
            named = re.compile(r"(\w+)\s*=(?!=)\s*").match(frame.file.code, a, b)
            if named:
                name, a = named[1], named.end()
            else:
                name, at = procedure.params[at][0] if at < len(procedure.params) else None, at + 1
            if name is not None:
                given[name] = (frame, (a, b))
                if dict(procedure.params).get(name) == "Command":
                    command = self.command_of(frame, (a, b))
        return Frame(procedure, command, given, frame)

    def command_of(self, frame, place):
        text = frame.text(trimmed(frame.file.code, *place))
        made = re.match(r"(\w+)\{", text)
        if made and made[1] in self.commands:
            return made[1]
        if frame.command:
            return frame.command
        kind = dict(frame.procedure.params).get(text)
        if kind in self.commands:
            return kind
        return self.command_of(*frame.given[text]) if text in frame.given else None

    def members(self, name, kinds="struct|enum"):
        """The keys of a struct that is written as it is, or an enum's names."""
        for file in self.files:
            start = re.search(rf"(?m)^{name}\s*::\s*({kinds})[^{{\n]*\{{", file.code)
            if not start:
                continue
            parts = [file.text[a:b] for a, b in split(file.code, start.end(), matching(file.code, start.end() - 1))]
            if start[1] == "enum":
                return [re.match(r"\w+", part)[0].lower() for part in parts]
            found, waiting = [], []
            for part in parts:
                field, colon, kind = part.partition(":")
                waiting.append(field.strip())
                if colon:
                    renamed = re.search(r'json:"(\w+)', kind)
                    inside = self.members(re.match(r"[\s\[\]^]*(?:dynamic\])?(\w*)", kind)[1] or "-", "struct") or [""]
                    found += [f"{renamed[1] if renamed else name}.{deeper}".rstrip(".") for name in waiting for deeper in inside]
                    waiting = []
            return found
        return []

    def by_eye(self, frame, at, what):
        """What READ_BY_EYE has for this line; None, and it is written down, if nothing."""
        line = (frame.file.name, frame.file.line_text(at))
        if line not in READ_BY_EYE:
            self.unread.setdefault(line, f"{what}, from " + " < ".join(f.procedure.name for f in frame.callers()))
            return None
        self.used.add(line)
        found = READ_BY_EYE[line]
        if isinstance(found, dict):
            found = found.get([f.command for f in frame.callers()][-1], [])
        if isinstance(found, list):
            return found
        if found[0].isupper():
            return self.members(found)
        beside, name = found.startswith(","), found.lstrip(",")
        name, _, builder = name.partition(":")
        procedure = self.procedures[name][0]
        inside = Frame(procedure, None, {}, frame)
        if beside:
            return ["," + key for key in dict.fromkeys(self.returned(procedure, inside, 0, IN_AN_OBJECT)[1])]
        if builder:
            return list(dict.fromkeys(self.written(procedure.tree(), inside, {builder}, NOTHING, None)[1]))
        return list(dict.fromkeys(self.returned(procedure, inside, 0, NOTHING)[1]))

    def crooked_at(self, frame, at):
        line = (frame.file.name, frame.file.line_text(at))
        if line not in BRACKETS_ARE_RIGHT:
            self.crooked.add(line)

    # JSON

    def json(self, text, state, frame, at):
        """Reads on in the JSON: the state after it, and the paths of the keys in it."""
        (stack, inside, last), found, escaped = state, [], False
        for c in text:
            if inside is not None:
                if escaped or c not in '\\"':
                    inside, escaped = inside if isinstance(inside, Unknown) else inside + c, False
                elif c == "\\":
                    escaped = True
                else:
                    inside, last = None, inside
            elif c == '"':
                inside = ""
            elif c in "{[":
                stack += ((c, ("",)),)
            elif c in "}]":
                if stack and stack[-1][0] == "{["["}]".index(c)]:
                    stack = stack[:-1]
                else:
                    self.crooked_at(frame, at)
            elif stack and stack[-1][0] == "{" and c == ",":
                stack = stack[:-1] + (("{", ("",)),)
            elif stack and stack[-1][0] == "{" and c == ":":
                keys = [last]
                if isinstance(last, Unknown):
                    keys = last.options or self.by_eye(*(last.place or (frame, at)), "a key") or [""]
                stack = stack[:-1] + (("{", tuple(keys)),)
                found += self.placed(self.paths(stack), *(isinstance(last, Unknown) and last.stands or (frame, at))) if any(keys) else []
        return (stack, inside, last), found

    @staticmethod
    def paths(stack):
        """Where this is. One line can write the same under several keys: `"%s_accounts"` for each harness."""
        return [".".join(key for key in way if key) for way in itertools.product(*(keys for _, keys in stack))]

    def placed(self, paths, frame, at):
        place = (frame.file.name, frame.file.line(at))
        self.passed.add(place)
        for path in paths:
            self.places.setdefault(path, place)
        return paths

    def at_this_place(self, state, keys, frame, at):
        found = []
        for key in keys:
            bases = self.paths(state[0][:-1] if key.startswith(",") else state[0])
            found += [f"{base}.{key.lstrip(',')}".strip(".") for base in bases]
        return state, self.placed([path for path in found if path], frame, at)

    @staticmethod
    def a_value(state):
        stack, inside, last = state
        if inside is None:
            return state, []
        unknown = Unknown()
        unknown.place = getattr(inside, "place", None)
        return (stack, unknown, last), []

    def not_known(self, frame, at, state, quoted=False):
        """An expression that can't be read: a string if quotes are around it, else JSON to be read by eye."""
        while (name := re.compile(r"\w+(?![\w.(\[])").match(frame.file.code, at)) and name[0] in frame.given:
            frame, place = frame.given[name[0]]
            at = trimmed(frame.file.code, *place)[0]
        stack, inside, last = state
        unknown = Unknown()
        unknown.place = (frame, at)
        if quoted:
            return (stack, None, unknown), []
        if inside is not None:
            return (stack, unknown, last), []
        return self.at_this_place(state, self.by_eye(frame, at, "a value") or [], frame, at)

    # Expressions

    def strings_of(self, frame, place):
        """The strings that an expression can be; None if that isn't known."""
        code = frame.file.code
        a, b = trimmed(code, *place)
        chosen = self.either(frame, a, b)
        if chosen:
            one, other = (self.strings_of(frame, part) for part in chosen)
            return one + other if one and other else None
        parts = split(code, a, b, "+")
        if len(parts) > 1:
            parts = [self.strings_of(frame, part) for part in parts]
            return ["".join(part[0] for part in parts)] if all(part and len(part) == 1 for part in parts) else None
        text = frame.file.text[a:b]
        if NAME.match(text):
            if text in frame.given:
                return self.strings_of(*frame.given[text])
            if text not in self.strings or self.assigned(frame, text, a):
                return None
            file, (a, b) = self.strings[text]
            text = file.text[slice(*trimmed(file.code, a, b))]
        if len(text) > 1 and text[0] in "\"`'" and text[0] == text[-1] and masked(text)[1:-1].strip("~") == "":
            plain = text[1:-1]
            return [plain if text[0] == "`" else re.sub(r"\\(.)", lambda m: {"n": "\n", "t": "\t"}.get(m[1], m[1]), plain)]
        return None

    def string_of(self, frame, place):
        found = self.strings_of(frame, place)
        return found[0] if found and len(found) == 1 else None

    def where_it_stands(self, frame, a, b):
        """Where the expression is that a name was given for."""
        while (name := frame.file.text[a:b]) in frame.given:
            frame, place = frame.given[name]
            a, b = trimmed(frame.file.code, *place)
        return frame, a

    @staticmethod
    def either(frame, a, b):
        """Both sides of `x ? one : other`."""
        question = find(frame.file.code, a, b, r"(?<!\.)\?")
        if not question:
            return None
        colon = find(frame.file.code, question, b, r":(?!=)")
        return (question + 1, colon), (colon + 1, b)

    @staticmethod
    def call(frame, a, b):
        """Name and arguments, if the expression is one call."""
        found = CALL.match(frame.file.code, a)
        if found and matching(frame.file.code, found.end() - 1) == b - 1:
            return found[1], split(frame.file.code, found.end(), b - 1)
        return None

    @staticmethod
    def bare(frame, place):
        code = frame.file.code
        a, b = trimmed(code, *place)
        while code[a] == "(" and matching(code, a) == b - 1:
            a, b = trimmed(code, a + 1, b - 1)
        return a, b

    def emitted(self, frame, place, state, nth=0):
        """An expression that is written into the JSON. `nth`: of the results of a call."""
        code = frame.file.code
        a, b = self.bare(frame, place)
        call = self.call(frame, a, b)
        if nth:
            procedure = call and self.called(call[0], frame)
            return self.returned(procedure, self.enter(procedure, call[1], frame), nth, state) if procedure else self.not_known(frame, a, state)
        known = self.string_of(frame, (a, b))
        if known is not None:
            return self.json(known, state, *self.where_it_stands(frame, a, b))
        chosen = self.either(frame, a, b)
        if chosen:
            return self.any_of([self.emitted(frame, part, state) for part in chosen])
        otherwise = find(code, a, b, r"\bor_else\b")
        if otherwise:
            return self.emitted(frame, (a, otherwise), state)
        if call:
            return self.emitted_call(frame, a, *call, state)
        text = code[a:b]
        one_of = re.fullmatch(r"(\w+)\[\w+\]", text)
        if one_of and (listed := self.listed(frame, one_of[1], a)):
            return self.any_of([self.emitted(frame, part, state) for part in listed])
        if NAME.match(text):
            this = (id(frame), text, a)
            if text in frame.given and (this in self.busy or not self.scope(frame, text, a)):
                return self.emitted(*frame.given[text], state)
            if this in self.busy:
                return self.a_value(state)
            self.busy.add(this)
            each = [self.emitted(frame, value, state, of) for value, of in self.assigned(frame, text, a) or []]
            self.busy.discard(this)
            if each:
                return each[0][0], [path for _, found in each for path in found]
        return self.a_value(state) if re.match(r"[-\d]", text) else self.not_known(frame, a, state)

    def listed(self, frame, name, at):
        """The strings of a local list that has nothing else in it."""
        code = frame.file.code
        for value, _ in self.assigned(frame, name, at) or []:
            made = re.compile(r"\[[^\]]*\]string\{").match(code, value[0])
            if made and matching(code, made.end() - 1) == value[1] - 1:
                return split(code, made.end(), value[1] - 1)
        return None

    @staticmethod
    def any_of(each):
        """After one of several: what follows is in each of them, if they left the same brackets open. Else in the first."""
        states, found = [state for state, _ in each], [path for _, found in each for path in found]
        if len({"".join(kind for kind, _ in stack) for stack, _, _ in states}) > 1:
            return states[0], found
        levels = zip(*(stack for stack, _, _ in states))
        return (tuple((level[0][0], tuple(dict.fromkeys(key for _, keys in level for key in keys))) for level in levels), *states[0][1:]), found

    def emitted_call(self, frame, at, name, args, state):
        code = frame.file.code
        if name == "strings.to_string":
            builder = frame.text(args[0]).strip("&^ ")
            around = self.scope(frame, builder, at)
            return self.written(around, frame, {builder}, state, at)[:2] if around else self.not_known(frame, at, state)
        if name in AS_IT_IS:
            return self.emitted(frame, args[0], state)
        if name in ("strings.concatenate", "strings.join"):
            list_at = code.find("{", *args[0])
            return self.in_turn(frame, split(code, list_at + 1, matching(code, list_at)), state) if list_at >= 0 else self.not_known(frame, at, state)
        if re.match(r"fmt\.[act]printf$", name):
            return self.formatted(frame, args, state)
        if re.match(r"fmt\.[act]print$", name):
            return self.in_turn(frame, [arg for arg in args if "=" not in code[slice(*arg)]], state)
        if name in NOT_FOLLOWED:
            return state, []
        if name in PAIRS:
            return self.at_this_place(state, [self.string_of(frame, key) for key in args[::2]], frame, at)
        if A_VALUE.match(name):
            return self.a_value(state)
        procedure = None if name in BY_ITS_CALLER else self.called(name, frame)
        if procedure is None:
            return self.not_known(frame, at, state)
        return (state, []) if frame.times(procedure) else self.returned(procedure, self.enter(procedure, args, frame), 0, state)

    def in_turn(self, frame, places, state):
        found = []
        for place in places:
            state, more = self.emitted(frame, place, state)
            found += more
        return state, found

    def formatted(self, frame, args, state):
        text, args, at, found = self.string_of(frame, args[0]), iter(args[1:]), args[0][0], []
        if text is None:
            return self.not_known(frame, at, state)
        for plain, verb in re.findall(r"((?:[^%]|%%)*)(?:%[-+# 0]*(?:\d+|\*)?(?:\.\d+)?([a-zA-Z]))?", text):
            state, more = self.json(plain.replace("{{", "{").replace("}}", "}").replace("%%", "%"), state, frame, at)
            found += more
            if verb:
                state, more = self.verb(frame, verb, next(args), state)
                found += more
        return state, found

    def verb(self, frame, verb, arg, state):
        if verb == "q":
            return self.quoted(frame, arg, state)
        if verb != "s":
            return self.a_value(state)
        if state[1] is None or self.string_of(frame, arg) is not None:
            return self.emitted(frame, arg, state)
        unknown = Unknown()
        unknown.place, unknown.options = (frame, arg[0]), self.strings_of(frame, arg) if state[1] == "" else None
        return (state[0], unknown, state[2]), []

    def quoted(self, frame, place, state):
        known = self.strings_of(frame, place)
        if not known:
            return self.not_known(frame, place[0], state, quoted=True)
        key = Unknown(known[0]) if len(known) == 1 else Unknown()
        key.options, key.stands = known, self.where_it_stands(frame, *trimmed(frame.file.code, *place))
        return (state[0], None, key), []

    # Statements

    def cases(self, frame, switch):
        """The cases of a switch that this command can come to."""
        labels = [[frame.text(label) for label in split(frame.file.code, *case[0])] for case in switch[3][1]]
        if self.view and any(self.view in one for one in labels):
            return [body for (_, body), one in zip(switch[3][1], labels) if self.view in one]
        cases = [body for _, body in switch[3][1]]
        if not frame.command or not any(label in self.commands for one in labels for label in one):
            return cases
        return [body for body, one in zip(cases, labels) if frame.command in one] or [body for body, one in zip(cases, labels) if not one]

    def branches(self, frame, node):
        """The bodies inside of a statement that this command can come to, and whether one of them always runs."""
        kind, _, _, parts = node
        if kind == "block":
            return [parts], True
        if kind == "for":
            return [parts[1]], False
        if kind == "switch":
            cases = self.cases(frame, node)
            return cases, len(cases) < len(parts[1]) or any(a == b for (a, b), _ in parts[1]) or not frame.file.code.startswith("#partial", node[1])
        head = frame.text(parts[0])
        this = re.fullmatch(r"selector == (\.\w+)", head)
        if this and self.view:
            return [parts[1] if this[1] == self.view else parts[2]], True
        other = re.search(r"\.\((\w+)\); (?:is\w*|ok)\b", head)
        never = re.search(r"\bTEST_HOOKS\b|ODIN_TEST", head) if kind == "when" else other and frame.command and other[1] in self.commands and other[1] != frame.command
        return ([] if never else [parts[1]]) + ([parts[2]] if parts[2] else []), bool(parts[2])

    def plain(self, nodes, frame):
        """All statements that have no body, and the heads of the others, as far as this command can come."""
        found = []
        self.plain_into(found, nodes, frame)
        return found

    def plain_into(self, found, nodes, frame):
        """True: nothing comes after them."""
        for node in nodes:
            if node[3] is not None:
                if node[0] != "block":
                    found.append(("for" if node[0] == "for" else "head", *node[3][0], None))
                bodies, always = self.branches(frame, node)
                if all([self.plain_into(found, inside, frame) for inside in bodies]) and bodies and always:
                    return True
            elif node[0] != "defer" and not re.compile(r"\w+\s*::\s*proc\b").match(frame.file.code, node[1]):
                found.append(node)
                if node[0] == "return":
                    return True
        return False

    def scope(self, frame, name, at):
        """The statements of the block that declares the name as it is at that place."""
        code, found, nodes = frame.file.code, None, frame.procedure.tree()
        declares = re.compile(rf"(?:\w+\s*,\s*)*{name}\s*(?:,\s*\w+\s*)*(?::=|:\s*[\w\[^(])")
        while nodes:
            if any(node[0] == "do" and node[2] <= at and declares.match(code, node[1]) for node in nodes):
                found = nodes
            around = next((node for node in nodes if node[1] <= at < node[2]), None)
            if around is None or around[3] is None:
                break
            if around[0] != "block" and declares.match(code, around[3][0][0]):
                found = [around]
            bodies = [around[3]] if around[0] == "block" else [case[1] for case in around[3][1]] if around[0] == "switch" else around[3][1:]
            nodes = next((inside for inside in bodies if inside and inside[0][1] <= at < inside[-1][2]), None)
        return found

    def assignments(self, frame, nodes, name, fields=""):
        """Where the name gets a value: which field of it, the value, and which of the value's results."""
        code = frame.file.code
        sets = re.compile(rf"((?:[\w.^]+\s*,\s*)*){name}\^?({fields})(?:\s*:\s*[\w\[\]^.]+)?\s*(?:,\s*[\w.^]+\s*)*\s*(:=|=(?!=)|:\s*[\w\[\]^.]+\s*=(?!=))\s*")
        for kind, a, b, _ in self.plain(nodes, frame):
            start = sets.match(code, a, b) if kind in ("do", "head") else None
            if start:
                end = (find(code, start.end(), b, ";") if kind == "head" else None) or b
                names = [re.sub(r"\^|:.*", "", one).strip() for one in code[a:start.start(3)].split(",")]
                values, nth = split(code, start.end(), end), names.index(name + (start[2] or ""))
                yield start[2], *((values[nth], 0) if len(values) == len(names) else ((start.end(), end), nth))

    def assigned(self, frame, name, at):
        """What a local name is set to in its whole scope."""
        nodes = self.scope(frame, name, at) or (frame.procedure.tree() if name in frame.procedure.results else None)
        if nodes is None:
            return None
        each = re.compile(rf"(\w+,\s*)?{name}(,\s*\w+)?\s+in\b")
        if any(kind == "for" and each.match(frame.file.code, a, b) for kind, a, b, _ in self.plain(nodes, frame)):
            return None
        return [(value, nth) for _, value, nth in self.assignments(frame, nodes, name)]

    def returns(self, frame, nth):
        """What the procedure returns as its nth result: each value, and which of the value's results. Its name, if it has one."""
        results, code = frame.procedure.results, frame.file.code
        for kind, a, b, _ in self.plain(frame.procedure.tree(), frame):
            values = split(code, a + len("return"), b) if kind == "return" else None
            if values == [] and nth < len(results) and results[nth]:
                yield results[nth], a
            elif values and len(values) == 1 and len(results) > 1:
                yield values[0], nth
            elif values and nth < len(values):
                yield values[nth], 0

    def returned(self, procedure, frame, nth, state):
        """JSON that a procedure returns."""
        after, found = None, []
        for value, of in self.returns(frame, nth):
            each = [(value, of)] if isinstance(value, tuple) else self.assigned(frame, value, of) or []
            for value, of in each:
                then, more = self.emitted(frame, value, state, of)
                if after is None or then[1] is None and after[1] is not None:
                    after = then
                found += more
        return after or state, found

    # Builders

    @staticmethod
    def is_one(frame, place, builders):
        name = re.sub(r"^&|\^$", "", frame.file.code[slice(*trimmed(frame.file.code, *place))]).strip()
        return name in builders or name.removesuffix(".b") in builders

    def written(self, nodes, frame, builders, start, until):
        """What is written to a builder up to a place: the state, the keys, and how the statements end."""
        code, state, found = frame.file.code, start, []

        def line(a, b):
            nonlocal state, found, builders
            made, at = re.compile(r"(\w+)\s*:=").match(code, a, b), a
            while call := CALL.search(code, at, b):
                close = matching(code, call.end() - 1)
                args = split(code, call.end(), close)
                at = call.end()
                if any(self.is_one(frame, arg, builders) for arg in args):
                    at = close
                    if call[1] in ("strings.builder_reset", "strings.builder_init"):
                        state, found = start, []
                        continue
                    state, more = self.write(frame, call[1], args, builders, state, call.start())
                    found += more
                    if made and not call[1].startswith("strings."):
                        builders = builders | {made[1]}
            other = re.compile(r"(\w+)\s*:=\s*(?:Jw\{.*?\bb\s*=\s*)?(&?\w+)").match(code, a, b)
            if other and self.is_one(frame, other.span(2), builders):
                builders = builders | {other[1]}

        for node in nodes:
            kind, a, b, _ = node
            if until is not None and a > until:
                return state, found, "there"
            here = until is not None and until < b
            if kind == "defer" or re.compile(r"\w+\s*::\s*proc\b").match(code, a):
                continue
            if node[3] is None:
                line(a, b)
                if here or kind != "do":
                    return state, found, "there" if here else kind
                continue
            if kind != "block":
                line(*node[3][0])
            bodies, always = self.branches(frame, node)
            if here:
                for inside in bodies:
                    if inside and inside[0][1] <= until < inside[-1][2]:
                        after, more, _ = self.written(inside, frame, builders, state, until)
                        return after, found + more, "there"
                return state, found, "there"
            after = []
            for inside in bodies:
                then, more, how = self.written(inside, frame, builders, state, None)
                found += more if how != "return" or builders & frame.given.keys() else []
                after += [then] if how == "go on" else []
            if kind in ("if", "when") and not always:
                after.append(state)
            if len({tuple(bracket for bracket, _ in one[0]) for one in after}) > 1:
                self.crooked_at(frame, a)
            if after:
                state = after[0]
            elif bodies and always and kind != "block":
                return state, found, "return"
        return state, found, "go on"

    def write(self, frame, name, args, builders, state, at):
        """One call that a builder is given to."""
        rest = [arg for arg in args if not self.is_one(frame, arg, builders)]
        if name in ("strings.write_string", "strings.write_byte", "strings.write_rune"):
            return self.emitted(frame, rest[0], state)
        if name in ("strings.write_quoted_string", "json_quote", "json_exact") or re.search(rf"\b{name} :: json_quote\b", frame.file.code[slice(*frame.procedure.body)]):
            return self.quoted(frame, rest[0], state)
        if name.startswith("strings."):
            return self.a_value(state) if name.startswith("strings.write_") else (state, [])
        if re.match(r"fmt\.sbprintf(ln)?$", name):
            return self.formatted(frame, rest, state)
        if re.match(r"fmt\.sbprint(ln)?$", name):
            return self.in_turn(frame, rest, state)
        if name in NOT_FOLLOWED or name in ("delete", "len", "string", "append"):
            return state, []
        procedure = None if name in BY_ITS_CALLER else self.called(name, frame)
        if procedure is None:
            return self.not_known(frame, at, state)
        if frame.times(procedure):
            return state, []
        inside = self.enter(procedure, args, frame)
        own = {name for name, (_, place) in inside.given.items() if self.is_one(frame, place, builders)}
        state, found, _ = self.written(procedure.tree(), inside, own, state, None)
        for _, a, b, _ in reversed([node for node in procedure.tree() if node[0] == "defer"]):
            last = statements(procedure.file, a + len("defer"), b)
            state, more, _ = self.written(last, inside, own, state, None)
            found += more
        return state, found

    # Results

    def results(self, frame, nth=0):
        """The keys of the `Result` that a procedure returns."""
        if frame.times(frame.procedure) > 1 or frame.procedure.name in NOT_FOLLOWED:
            return []
        found = []
        for value, of in self.returns(frame, nth):
            found += self.result(frame, value, of) if isinstance(value, tuple) else self.result_in(frame, value, frame.procedure.tree())
        return found

    def result(self, frame, place, nth=0):
        code = frame.file.code
        a, b = self.bare(frame, place)
        chosen = self.either(frame, a, b)
        if chosen:
            return [path for part in chosen for path in self.result(frame, part)]
        made = re.compile(r"(?:Result)?\{").match(code, a)
        if made:
            fields = named(code, made.end(), b - 1)
            found = self.emitted(frame, fields["data"], NOTHING)[1] if "data" in fields else []
            if "ok" not in fields:
                found = [path for path in found if path != "code"]  # a refusal's; those are listed by themselves
            return found + (["created_id"] if frame.text(fields.get("created_id", (0, 0))) not in ("", "0") else [])
        call, name = self.call(frame, a, b), frame.text((a, b)).rstrip("^")
        if call and call[0] == "fail":
            return []
        if call and call[0] == "run_command":
            return self.answer(self.command_of(frame, call[1][0]))
        if call and call[0] == "result_clone" and NAME.match(frame.text(call[1][0])):
            return self.result(frame, call[1][0])
        procedure = call and self.called(call[0], frame)
        if procedure and call[0] != "result_clone":
            return self.results(self.enter(procedure, call[1], frame), nth)
        if NAME.match(name):
            if name in frame.given:
                return self.result(*frame.given[name])
            nodes = self.scope(frame, name, a) or (frame.procedure.tree() if name in frame.procedure.results else None)
            if nodes:
                return self.result_in(frame, name, nodes)
        return self.by_eye(frame, a, "a result") or []

    def result_in(self, frame, name, nodes):
        """The keys of a `Result` that a name holds: each that it is set to, and what the procedures do that it is given to."""
        this = (id(frame), name, nodes[0][1])
        if this in self.busy:
            return []
        self.busy.add(this)
        found, code = [], frame.file.code
        for field, value, nth in self.assignments(frame, nodes, name, r"\.data|\.created_id|"):
            if field == ".data":
                found += self.emitted(frame, value, NOTHING, nth)[1]
            elif field == ".created_id":
                found += ["created_id"] if frame.text(value) != "0" else []
            else:
                found += self.result(frame, value, nth)
        for _, a, b, _ in self.plain(nodes, frame):
            for call in CALL.finditer(code, a, b):
                args = split(code, call.end(), matching(code, call.end() - 1))
                given = [k for k, arg in enumerate(args) if code[slice(*arg)] == "&" + name]
                procedure = self.called(call[1], frame) if given else None
                if procedure and given[0] < len(procedure.params) and frame.times(procedure) < 2:
                    inside = self.enter(procedure, args, frame)
                    its_name = procedure.params[given[0]][0]
                    del inside.given[its_name]
                    found += self.result_in(inside, its_name, procedure.tree())
        self.busy.discard(this)
        return found

    def answer(self, command):
        """What `run_command` answers to a command: a refusal of its own, another machine's answer, or what `apply` does."""
        if command is None or command in self.running:
            return []
        self.running.append(command)
        found = self.results(Frame(self.dispatch, command, {}, None))
        self.running.pop()
        return found

    # What comes later

    def ends(self, procedure, command):
        """Where a procedure ends a request that was answered `pending`: the result it sends."""
        frame = Frame(procedure, command, {}, None)
        code = frame.file.code
        for _, a, b, _ in self.plain(procedure.tree(), frame):
            for call in CALL.finditer(code, a, b):
                args = split(code, call.end(), matching(code, call.end() - 1))
                event = re.compile(r"Finished_Event\{").match(code, args[0][0]) if call[1] == "emit_event" else None
                if event:
                    yield frame, named(code, event.end(), args[0][1] - 1)["result"]
                elif call[1] in PASSES_ON:
                    yield frame, args[PASSES_ON[call[1]]]

    def later(self):
        """By command: the keys of what ends it later."""
        found, ending = {}, set()
        for file in self.files:
            for procedure in file.procedures:
                if procedure.name in PASSES_ON or not re.compile(r"Finished_Event\{|" + "|".join(PASSES_ON)).search(file.code, *procedure.body):
                    continue
                if not any(True for _ in self.ends(procedure, None)):
                    continue
                ending.add(procedure.name)
                for command in LATER.get(procedure.name, []):
                    for frame, result in self.ends(procedure, command):
                        found.setdefault(command, []).extend(self.result(frame, result))
        self.unread.update({("LATER", name): "ends a request, and isn't in LATER" for name in ending - set(LATER)})
        self.unread.update({("LATER", name): "is in LATER, and ends no request" for name in set(LATER) - ending})
        return found


# ---- What v1's core sends without being asked

KEY = re.compile(r'"(\w+)"\s*:')


def views(reader):
    """By view: each key, and where it is written."""
    declared = next(file for file in reader.files if file.name == "ui_view.odin")
    start = declared.text.index("UI_VIEW_SELECTOR_DECLS :=")
    rows = re.findall(r'\.(\w+) = \{"(\w+)", \w+, \{(.*?)\}\}', declared.text[start:declared.text.index("\n}\n", start)], re.S)
    assert len(rows) > 20
    found, wrong = {}, []
    for kind, name, keys in rows:
        procedure = reader.procedures["uv_view_" + {"desk": "status"}.get(name, name)][0]
        frame, reader.places, reader.view = Frame(procedure, None, {}, None), {}, "." + kind
        if name == "library":
            written = reader.returned(procedure, frame, 0, NOTHING)[1]
        else:
            written = reader.written(procedure.tree(), frame, {"b"}, NOTHING, None)[1]
        if name in AGAIN_INSIDE:
            there, here, (file, line) = AGAIN_INSIDE[name]
            again = [(there + path.removeprefix(here), path) for path in written if path.startswith(here + ".")]
            again = [(new, path) for new, path in again if path != there and not path.startswith(there + ".") and path != here + ".session"]
            reader.places.update({new: reader.places[path] for new, path in again})
            written += [new for new, _ in again]
            if line not in map(str.strip, next(f for f in reader.files if f.name == file).text.split("\n")):
                wrong.append(f"{file}: `{line}` isn't there any more")
        found[name] = {path: reader.places[path] for path in most_exact(written)}
        # v1 says itself which keys a view begins with
        first, said = {path.split(".")[0] for path in written}, set(re.findall(r'"(\w+)"', keys))
        wrong += [f"view {name}: {key} is only in {there}" for some, others, there in ((first, said, "what is written"), (said, first, "UI_VIEW_SELECTOR_DECLS")) for key in sorted(some - others)]
    answers = reader.procedures["ui_queued_answers"][0]
    reader.places = {}
    written = reader.written(answers.tree(), Frame(answers, None, {}, None), {"b"}, NOTHING, None)[1]
    found["queued_answers"] = {path: reader.places[path] for path in most_exact(written)}
    # every key that the files of the views write anywhere was come to
    for file in reader.files:
        if not re.match(r"ui_(view(_\w+)?|library|palette)\.odin$", file.name):
            continue
        for k, (line, code) in enumerate(zip(file.text.split("\n"), file.code.split("\n")), 1):
            has = any(KEY.search(line, *place) for place in (m.span() for m in re.finditer(r"`[^`]*`", code)))
            if has and (file.name, k) not in reader.passed and (file.name, line.strip()) not in READ_THERE:
                wrong.append(f"{file.name}:{k}: `{line.strip()}` has a key that no view was found to have")
    reader.view = None
    return found, wrong


def events(reader):
    """By event: each key, and where it is written."""
    found, writes = {}, reader.procedures["event_json"][0]
    union = next(file for file in reader.files if file.name == "events.odin").code
    start = union.index("Event :: union {")
    for kind in re.findall(r"(?m)^\t(\w+),", union[start:matching(union, union.index("{", start))]):
        reader.places, reader.view = {}, kind
        written = most_exact(reader.returned(writes, Frame(writes, None, {}, None), 0, NOTHING)[1])
        switch = next(node for node in writes.tree() if node[0] == "switch")
        case = next(body for label, body in switch[3][1] if writes.file.text[slice(*label)] == kind)
        said = writes.file.text[case[0][1]:case[-1][2]]
        if by := re.search(r"return (\w+)\(", said):
            its = reader.procedures[by[1]][0]
            said = its.file.text[slice(*its.body)]
        found[re.search(r'"event"(?:, |:)"([\w.]+)"', said)[1]] = {path: reader.places[path] for path in written}
    reader.view = None
    missed = reader.procedures["missed_event_json"][0]
    reader.places = {}
    written = reader.returned(missed, Frame(missed, None, {}, None), 0, NOTHING)[1]
    found["missed"] = {path: reader.places[path] for path in written}
    # one that is written as a whole where it is sent
    for file in reader.files:
        for m in re.finditer(r'`(\{"v":1,"type":"event",.*?\})`', file.text):
            event = json.loads(m[1])
            found.setdefault(event["event"], {key: (file.name, file.line(m.start())) for key in event})
    return found


# How the state stream writes a type that has another name there, from wire_type_name, STATE_WIRE_CODEX_BOOLS and
# state_sections in src/core/state_wire.odin.
STREAM_NAMES = {"Agent_Tab": "Claude_Tab", "Agent_Record": "Claude_Record"}
STREAM_CODEX = {("Claude_Tab", "harness"): ["codex"], ("Claude_Record", "harness"): ["codex", "harness"]}
STREAM_VARIANTS = {"Agent_Tab": ["claude_tab", "agy_tab", "copilot_tab"]}
# What state_sections writes beside the types: a key of its own, its section, and the field whose rows it holds.
STREAM_BESIDE = {"copilot_history": ("claude", "claude_history")}


class Types:
    """What the state stream writes of v1's types: each field by its name, as wire_write in src/core/state_wire.odin does."""

    def __init__(self, reader):
        self.reader, self.named, self.places, self.unknown = reader, {}, {}, set()
        for file in reader.files:
            for m in re.finditer(r"(?m)^(\w+)\s*::\s*(?:distinct\s+)?(?=struct\b|union\b|enum\b|bit_set\b|\[|[A-Z]\w*[ \t]*$|[ui]\d+\b|string\b)", file.code):
                self.named.setdefault(m[1], (file, m.end()))
        wire = next(file for file in reader.files if file.name == "state_wire.odin")
        start = wire.text.index("STATE_WIRE_SKIPS :=")
        self.skipped = set(re.findall(r'\{"(\w+)", "(\w+)", \.\w+, ', wire.text[start:wire.text.index("\n}\n", start)]))

    def fields(self, file, at, name, path, around):
        """What is under a path that has the type that is written there."""
        code = file.code
        at = trimmed(code, at, len(code))[0]
        if m := re.compile(r"\[(\w*)\]|\[dynamic\]|\^").match(code, at):
            keys = self.enum(m[1]) if m[1] and m[1] in self.named else [""]
            return [f for key in keys for f in self.fields(file, m.end(), "", f"{path}.{key}".rstrip("."), around)]
        if m := re.compile(r"Maybe\(").match(code, at):
            return self.fields(file, m.end(), "", path, around)
        if m := re.compile(r"(struct|union|enum|bit_set)\b[^{\[;]*[{\[]").match(code, at):
            if m[1] in ("enum", "bit_set"):
                return [path]
            parts = split(code, m.end(), matching(code, m.end() - 1))
            if m[1] == "union":
                kinds = [file.text[a:b].strip() for a, b in parts]
                return [f for kind in kinds for key in STREAM_VARIANTS.get(kind, [kind.lower()]) for f in self.type(kind, f"{path}.{key}", around)] or [path]
            found, waiting = [], []
            for a, b in parts:
                colon = find(code, a, b, ":")
                waiting.append((file.text[a:colon or b].strip().removeprefix("using ").strip(), a))
                if colon is None:
                    continue
                for field, where in waiting:
                    wire = STREAM_NAMES.get(name, name)
                    if (wire, field) in self.skipped:
                        continue
                    renamed = re.search(r'json:"(\w+)', file.text[colon:b])
                    for key in STREAM_CODEX.get((wire, field), [renamed[1] if renamed else field]):
                        inner = f"{path}.{key}".lstrip(".")
                        self.places[inner] = (file.name, file.line(trimmed(code, where, b)[0]))
                        found += self.fields(file, colon + 1, "", inner, around) if key == (renamed[1] if renamed else field) else [inner]
                waiting = []
            return found
        kind = re.compile(r"[\w.]+").match(code, at)
        return self.type(kind[0], path, around) if kind else [path]

    def type(self, name, path, around=()):
        if name in ("Command", "time.Time", "time.Tick", "string", "bool", "int", "f32", "f64") or re.fullmatch(r"[uif]\d+|rune|cstring", name):
            return [path]
        if name not in self.named or name in around:
            self.unknown.add((name, path))
            return [path]
        found = self.fields(*self.named[name], name, path, (*around, name)) or [path]
        for one in found:
            self.places.setdefault(one, self.places.get(path, (self.named[name][0].name, self.named[name][0].line(self.named[name][1]))))
        return found

    def enum(self, name):
        return self.reader.members(name, "enum")


def stream(reader):
    """The state stream: by section, each field of what it carries, and where it is declared."""
    types, found = Types(reader), {}
    wire = next(file for file in reader.files if file.name == "state_wire.odin").text
    start = wire.index("STATE_SECTIONS :=")
    everything = most_exact(types.type("State", ""))
    for name, keys in re.findall(r'\{"(\w+)", \{(.*?)\}\}', wire[start:wire.index("\n}\n", start)]):
        keys = re.findall(r'"(\w+)"', keys)
        found[name] = {path: types.places[path] for path in everything if path.split(".")[0] in keys}
    # an open session's and a tab's own sections have the paths that get_state has them at
    for name, kind, path in (("tabs", "Tab", "open_sessions.tabs"), ("panes", "Pane_Tree", "open_sessions"), ("panels", "Panel", "open_sessions.tabs.panels"), ("action_items", "Action_Item", "open_sessions.tabs.action_items"), ("control_plane", "Ui_Control_Plane", "")):
        found[name] = {one: types.places[one] for one in most_exact(types.type(kind, path))}
    # what it writes by hand
    start = wire.index("\nstate_sections :: proc")
    for key in re.findall(r'"(\w+)":', wire[start:wire.index("\n}\n", start)]):
        section, field = STREAM_BESIDE.get(key, ("", ""))
        if not section:
            types.unknown.add((key, "state_sections"))
        found.get(section, {}).update({key + one.removeprefix(field): types.places[one] for one in everything if one.startswith(field + ".")})
    # what only a browser gets
    build = reader.procedures["web_view_build"][0]
    reader.places = {}
    written = reader.written(build.tree(), Frame(build, None, {}, None), {"b"}, NOTHING, None)[1]
    found["web"] = {path: reader.places[path] for path in most_exact(written)}
    return found, sorted(types.unknown)


def digest(source, path, start):
    """Of a function: from the line that starts so to the one that closes it."""
    lines = (source / path).read_text().split("\n")
    first = next((k for k, line in enumerate(lines) if line.startswith(start)), None)
    if first is None:
        return "gone"
    indent = start[:len(start) - len(start.lstrip())]
    last = next(k for k in range(first + 1, len(lines)) if lines[k].startswith(indent + "}"))
    return hashlib.sha256("\n".join(lines[first:last + 1]).encode()).hexdigest()[:12]


# ---- The words of a choice

# Which enum a line writes, where a field of that name has one of several: by enum, the fields (in the view or event).
WHICH_ENUM = {
    "Machine_Status": "view:workspaces machines.status, view:settings machines.items.status",
    "Sidebar_View": "view:sessions view",
    "Session_Agent": "view:sessions open.agent",
    "Agent_State": "view:agents items.state, view:tabs items.agent",
    "Tab_Status": "view:agents items.status, view:tabs items.status",
    "Action_Item_Mode": "view:agents items.action_items.mode",
    "Action_Item_Status": "view:agents items.action_items.status",
    "Pane_Dir": ", ".join(f"view:panes sessions.{where}panes.{way}" for where in ("", "ide.") for way in ("left", "right", "up", "down")),
    "Split_Dir": "view:panes sessions.layout.dir, view:panes sessions.ide.layout.dir",
    "Job_Owner_Kind": "view:jobs items.owner_kind, view:jobs remote.owner_kind",
    "Setting_Group": "view:settings groups.id, view:settings sections.group",
    "Setting_Section": "view:settings sections.id, view:settings items.section",
    "Setting_Kind": "view:settings items.kind",
    "Update_Phase": "view:settings updates.phase",
    "Bell_Group": "view:settings notifications.kind",
    "Tab_Kind_Id": "view:settings close_confirm.tab_kind",
    "Usage_Source": "view:usage items.source",
    "Usage_Status": "view:usage items.status",
    "Notice_Kind": "view:notifications items.kind",
    "Service_Status": "view:services items.status, event:service.changed status",
}
# The words that v1 has as texts: by a name for them, where they are, and the fields that hold them. Where they are is a
# procedure that returns them, a table of names or an enum; or a file, and then the words that were read from it by eye.
WORDS = {
    "tab kind": ("tab_kind_name", "view:tabs items.kind, view:panes sessions.panes.kind, view:panes sessions.ide.panes.kind, view:docs items.kind, view:agents items.kind, event:tab.exited kind"),
    "project kind": ("ui_view_desk.odin", "project chat dry_dock", "view:workspaces items.kind"),
    "tools' place": ("ui_view_desk.odin", "chats", "view:workspaces items.group"),
    "attention": ("ui_view_desk.odin", "needs_you working done", "view:sessions open.attention_tier"),
    "tab set": ("ui_view_desk.odin", "ide session", "view:tabs items.set"),
    "tab needs": ("ui_view_desk.odin", "update changed", "view:tabs items.reload"),
    "dock method": ("dry_dock.odin", "copy symlink worktree", "view:workspaces docks.resources.method, view:workspaces dock_recipes.resources.method"),
    "symbol": ("SYMBOL_KIND_LABELS", "view:files outline_symbols.kind"),
    "change": ("change_status_wire", "view:files changes.files.status"),
    "worktree cleanup": ("worktrees.odin", "checking removing", "view:files worktrees.cleanup"),
    "run status": ("jobs.odin", "ok needs_you quiet unchanged failed check_failed folder_missing looping stalled over_limit timeout stopped|(paused) stopped|(quit) stopped|(update)", "view:jobs items.last_status, view:jobs remote.last_status, event:job.finished status"),
    "run going on": ("ui_view_automation.odin", "running", "view:jobs runs.status"),
    "grant": ("GRANT_STATE_NAMES", "view:agents access.grants.state"),
    "grant ended": ("delegation.odin", "expired", "view:agents access.grants.state"),
    "grant action": ("GRANT_ACTION_NAMES", "view:agents access.grants.actions"),
    "area": ("SAFETY_AREA_NAMES", "view:agents access.propose_only, view:settings safety.propose_only"),
    "ledger kind": ("LEDGER_KIND_NAMES", "view:atlas log.items.kind"),
    "ledger action": ("LEDGER_ACTION_NAMES", "view:atlas log.items.action"),
    "memory tier": ("memory_snapshot.odin", "loaded recall", "view:atlas memory.recent.tier"),
    "plugin status": ("Mod_Status", "view:atlas mods.items.status"),
    "plugin hold": ("Mod_Hold", "view:atlas mods.items.hold"),
    "plugin may": ("Mod_Cap", "view:atlas mods.items.caps, view:atlas mods.items.pending_caps"),
    "made by": ("mod_host.odin", "user agent", "view:atlas mods.items.created_by"),
    "harness state": ("Harness_Item_State", "view:settings harnesses.state"),
    "instructions": ("INSTRUCTION_OVERRIDE_MODE_NAMES", "view:settings harnesses.instruction_mode, view:tools instructions.plans.mode"),
    "instructions written": ("ui_control_plane.odin", "fresh stale none", "view:tools instructions.plans.evidence"),
    "codex sign-in": ("Codex_Login", "view:settings codex_accounts.sign_in"),
    "chosen by": ("ui_control_plane.odin", "global project harness", "view:settings harnesses.projects.model_source, view:settings harnesses.projects.thinking_source, view:settings harnesses.projects.flags_source, view:settings harnesses.projects.account_source"),
    "account chosen by": ("claude_accounts.odin", "last_used", "view:settings harnesses.projects.account_source"),
    "skill status": ("skills.odin", "draft active stale archived", "view:settings skills.status"),
    "skill scope": ("ui_view_control_plane.odin", "global project native", "view:settings skills.scope"),
    "file scope": ("subagent_profiles.odin", "global project", "view:settings subagent_native.scope, view:settings subagent_profiles.scope"),
    "profile mode": ("subagent_profiles.odin", "writer read-only", "view:settings subagent_profiles.mode"),
    "rule owner": ("harness_overlay.odin", "user mod", "view:settings harness_overlays.scope"),
    "rule status": ("HARNESS_OVERLAY_STATUS_NAMES", "view:settings harness_overlays.status"),
    "paid by": ("ui_view_control_plane.odin", "Bedrock Vertex Foundry a|gateway other", "view:usage items.no_limits_why"),
    "tool kind": ("CAP_KIND_NAMES", "view:tools kinds, view:tools catalog.items.kind"),
    "tool operation": ("CAP_OP_NAMES", "view:tools caps.ops"),
    "instruction order": ("INSTRUCTION_LAYER_KIND_NAMES", "view:tools adapters.order"),
    "tool set": ("ACTIVATION_MODE_NAMES", "view:tools templates.items.selections.mode, view:tools templates.links.overrides.mode, view:tools templates.links.preview.items.mode"),
    "template link": ("setup_templates.odin", "live pinned", "view:tools templates.links.mode"),
    "detail page": ("mod_open.odin", "mods services", "view:navigation page_detail.page"),
    "launch problem": ("harness_project.odin", "project_harness_unreadable project_account_unavailable", "view:notifications items.code"),
    "health": ("service_health_name", "view:services items.health, event:service.changed health"),
    "tab was": ("semantic_tab_status", "event:tab.status_changed from, event:tab.status_changed to"),
    "tab because": ("events.odin", "bridge osc7501 hooks exited", "event:tab.status_changed reason"),
    "tab waits for": ("PROG_KIND_NAMES", "event:tab.status_changed reason"),
    "turn": ("agent_status.odin", "idle waiting error", "event:turn.finished status"),
    "session closed": ("commands.odin", "user closed empty", "event:session.closed reason"),
    "caller": ("Caller_Kind", "event:command caller, event:mod.action caller"),
}


def names_in(source, reader, where):
    """The words of a procedure that returns them, a table of names or an enum."""
    if words := reader.members(where, "enum"):
        return words
    if where in reader.procedures:
        its = reader.procedures[where][0]
        # (the first of two results; not what a procedure inside it returns)
        inner = [p for p in its.file.procedures if p is not its and its.holds(p)]
        returned = [m for m in re.compile(r"\breturn\b").finditer(its.file.code, *its.body) if not any(p.body[0] <= m.start() < p.body[1] for p in inner)]
        return list(dict.fromkeys(m[1] for r in returned if (m := re.compile(r'\s*"([^"]+)"').match(its.file.text, r.end()))))
    for file in [*reader.files, File(source / "src/syntax/symbols.odin")]:
        if start := re.search(rf"(?m)^{where}\s*:[:=][^{{\n]*\{{", file.code):
            return [w for w in re.findall(r'"([^"]*)"', file.text[start.end():matching(file.code, start.end() - 1)]) if w]
    return []


def values(source, reader, sent):
    """The fixed words that v1's views and events have in a field: by their enum or table, or by their name in WORDS, the words and
    the fields. `enum_wire_name` writes an enum's names in small letters; other names stand in a table."""
    everything = "\n".join(re.sub(r"//.*", "", file.text) for file in reader.files)
    fields = [(name, path, at) for name, keys in sent.items() if not name.startswith("state:") for path, at in keys.items()]
    text = {file.name: file.text.split("\n") for file in reader.files}
    chosen = {place.strip(): enum for enum, places in WHICH_ENUM.items() for place in places.split(",")}
    known, wrong, found = {f"{name} {path}" for name, path, _ in fields}, [], {}

    # by the name of a field, a table or a procedure: the enums that something of that name is
    kinds_of, enums = {}, set(re.findall(r"(?m)^(\w+)\s*::\s*enum\b", everything))
    for declared in (r"\b(\w+(?:[ \t]*,[ \t]*\w+)*)[ \t]*:[ \t]*(?:\[[^\]\n]*\])*(\w+)", r"(?m)^(\w+)\s*::\s*proc\([^\n]*->\s*(\w+)", r"(?m)^(\w+)\s*:?=\s*\[\w+\](\w+)", r"\bfor (?:\w+, )?(\w+) in (\w+) "):
        for these, kind in re.findall(declared, everything):
            for one in re.split(r"[ \t]*,[ \t]*", these) if kind in enums else []:
                kinds_of.setdefault(one, set()).add(kind)

    for name, path, (file, line) in fields:
        said, place = text[file][line - 1], f"{name} {path}"
        key = re.search(rf'"(?:{path.rpartition(".")[2]}|%s)\\?"', said)  # (`%s` is a direction's name)
        written = said[key.end():] if key else said
        if table := re.search(r"\b([A-Z][A-Z_]+_NAMES)\[", written):
            found.setdefault(table[1], (names_in(source, reader, table[1]), []))[1].append(place)
        elif m := re.search(r"\benum_wire_name\((.*)", written):
            one = m[1]
            while (less := re.sub(r"\[[^\[\]]*\]|\([^()]*\)", "", one)) != one:
                one = less
            kinds = sorted(kinds_of.get(re.match(r"[\w.]+", one)[0].split(".")[-1], []))
            kind = chosen.pop(place, kinds[0] if len(kinds) == 1 else None)
            if kind not in kinds:
                wrong.append(f"{file}:{line}: {place} is {kind or 'one of ' + ', '.join(kinds)}: say in WHICH_ENUM which")
            else:
                found.setdefault(kind, (reader.members(kind, "enum"), []))[1].append(place)
    wrong += [f"WHICH_ENUM has {place}, which needs no enum" for place in chosen]
    for name, (where, *words, places) in WORDS.items():
        there = "\n".join(text.get(where, []))
        words = [w.replace("|", " ") for w in words[0].split()] if words else names_in(source, reader, where)
        wrong += [f'{where} has no "{word}"' for word in words if there and f'"{word}"' not in there] + ([] if words else [f"{where} has no words"])
        places = [place.strip() for place in places.split(",")]
        wrong += [f"WORDS has {place}, which is no field" for place in places if place not in known]
        found[name] = (words, places)
    return found, wrong


def answers(source):
    """By command: every key that v1's code writes into its answers. And what it sends by itself, by view, event and section."""
    reader = Reader(source)
    later = reader.later()
    found = {wire: list(dict.fromkeys(reader.answer(name) + later.get(name, []))) for name, wire in reader.commands.items()}
    around = Frame(reader.procedures["write_result"][0], None, {}, None)
    found["*"] = list(dict.fromkeys(reader.written(around.procedure.tree(), around, {around.procedure.params[0][0]}, NOTHING, None)[1]))
    said = [reader.returned(procedure, Frame(procedure, None, {}, None), 0, NOTHING)[1] for name in HELLO for procedure in reader.procedures[name]]
    found["hello"] = list(dict.fromkeys(sum(said, [])))
    (seen, wrong), said, (state, unknown) = views(reader), events(reader), stream(reader)
    sent = {f"{kind}:{name}": keys for kind, by in (("view", seen), ("event", said), ("state", state)) for name, keys in by.items()}
    wrong += [f"{path}: {name} isn't a type that can be read" for name, path in unknown]
    wrong += [f"{file}: `{line}` can't be followed: {why}" for (file, line), why in reader.unread.items()]
    wrong += [f"{file}: `{line}` leaves different brackets open" for file, line in reader.crooked]
    wrong += [f"{file}: `{line}` isn't there any more, or nothing comes to it" for file, line in set(READ_BY_EYE) - reader.used]
    lines = {file.name: {line.strip() for line in file.text.split("\n")} for file in reader.files}
    wrong += [f"{file}: `{line}` isn't there any more" for file, line in READ_THERE if line not in lines[file]]
    words, more = values(source, reader, sent)
    wrong += more
    wrong += [f"{path}: `{start.strip()}` isn't what WINDOW was read from ({now})" for path, start, then in WINDOW_READ_FROM if (now := digest(source, path, start)) != then]
    if wrong:
        sys.exit("Read these by eye, and put them into the tables of list.py:\n  " + "\n  ".join(sorted(wrong)))
    return found, sent, words


# ---- The list


def most_exact(fields):
    """Each once; one that has fields of its own is said by them."""
    return [f for f in dict.fromkeys(fields) if not any(g.startswith(f + ".") for g in fields)]


def text(source):
    released = {c["type"]: c["args"] for c in json.loads((source / "schema/released-v1.json").read_text())["commands"]}
    schemas = (source / "src/core/command_schema.odin").read_text()
    metas = re.findall(r'\{type = "([^"]+)"(?:, created_id = (true))?(?:, data_schema = `(.*?)`)?\},', schemas)
    metas = {name: (bool(created), json.loads(schema) if schema else {}) for name, created, schema in metas}
    docs, (by_core, by_window), told, (written, sent, fixed) = rows(source), codes(source), set(), answers(source)
    out = ["# Made by list.py from v1's source, which says how. Don't edit: `answers.toml` says what became of each line.", ""]
    for name, args, who in commands(source):
        taken = [(a["name"], a["required"]) for a in released[name]] if name in released else words(args)
        more_args, more_fields = BY_HAND.get(name, ([], []))
        taken += [(a, False) for a in more_args if a not in dict(taken)]
        inside = {a.split(".")[0] for a in more_args if "." in a}
        taken += [(a, False) for row in docs.get(name, []) if row.startswith(f"| `{name}` |") for a in arguments_of_row(row) if a not in dict(taken) and a not in inside]
        created, schema = metas.get(name, (False, {}))
        fields = ["created_id"] * created + fields_of_schema(schema) + more_fields
        for row in docs.get(name, []):
            fields += answers_of_row(row)
        fields += written[name]
        fields = most_exact(fields)
        known = by_core | by_window if name.startswith(("browser_", "app_")) else by_core
        refusals = sorted({c for row in docs.get(name, []) for c in re.findall(r"`([a-z_]+)`", row)} & known - set(dict(taken)))
        told |= set(refusals)
        out.append(name + (" (v1's own)" if who == "Internal" else ""))
        out += [f"  arg {a}{'!' if needed else ''}" for a, needed in dict(taken).items() if a not in inside]
        out += [f"  field {f}" for f in fields]
        out += [f"  refusal {c}" for c in refusals]
    around = [f for f in written["*"] if f not in ("needs_confirmation", "created_id", "data")]
    out += ["*"] + [f"  field {f}" for f in around] + [f"  refusal {c}" for c in sorted((by_core | by_window) - told)]
    out += ["hello"] + [f"  field {f}" for f in most_exact(written["hello"])]
    for name, keys in sent.items():
        out += [name] + [f"  field {f} @{file}:{line}" for f, (file, line) in keys.items()]
    for name, (choices, places) in fixed.items():
        out += [f"values:{name}"] + [f"  value {word}" for word in choices] + [f"  at {place}" for place in places]
    return "\n".join(out) + "\n"


def main():
    sys.setrecursionlimit(5000)  # (the state of v1 is written through many procedures)
    if len(sys.argv) not in (2, 3) or sys.argv[2:] not in ([], ["--check"]):
        sys.exit(__doc__)
    made, there = text(pathlib.Path(sys.argv[1])), pathlib.Path(__file__).with_name("list.txt")
    if sys.argv[2:]:
        sys.exit(0 if there.read_text() == made else "list.txt isn't what list.py writes")
    there.write_text(made)


if __name__ == "__main__":
    main()
