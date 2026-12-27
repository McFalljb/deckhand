"""The window keeps every action the old Lua UI had (docs/programmable-ide/POLISH-V2.md, "Scope").

tests/ui-parity-baseline.json is every action a screen of the Lua UI referenced at v0.26.1 (10f55fc3):
a core command, a window action, or a shim that only the Lua host ran. The screens are others now, so an
action is kept when the new window can still do it, wherever that is:

- a core command: a live panel names it, or the window's own Rust sends it;
- a window action: the Rust host has something to do for it (without that, a panel's `run` only says
  that it cannot be done), and a live panel, a shortcut or the menu bar leads to it.

A panel is live when the window loads it: panels/<name>/main.js with a panel.json beside it, and what
that imports. Another file counts for nothing, and is itself a failure. In a panel a command counts where it is
sent and an action where it is run (COMMAND_AT, ACTION_AT). Comments, what a string says, Rust tests, and
names that are only an icon, an id, a key of the state or a comparison never count.

    python3 scripts/check-ui-parity.py            # check window/defaults/panels against the baseline
    python3 scripts/check-ui-parity.py --ui DIR   # check another copy of the panels (tests plant faults here)

Exit 1 when an action is dropped. One the user approved goes in ALLOWED, with what does it now or why
nothing does. It reads nothing of the old UI, which goes.
"""

import argparse
import json
import re
import sys
from pathlib import Path

BASELINE = Path("tests/ui-parity-baseline.json")
PANELS = Path("window/defaults/panels")
WINDOW = Path("window/src")

# What each of these did, and what does it now. The first group is not carried over whole: say so.
ALLOWED: dict[str, str] = {
    # nothing the window's host or a panel can do yet
    "atlas_tab_inbox": "Inbox in the bar over Atlas; while something waits there, its number is beside Atlas in the sidebar.",
    "agent_prompt": "Not carried over: the window's host has nothing to do for it. ATLAS.md is a file in the main folder's Atlas folder; open it from the Explorer.",
    # the Explorer reads, filters and keeps its tree itself, and does these from its list
    "explorer_page": "The Explorer reads each open folder whole (list_dir) and draws the rows in view: there are no pages.",
    "files_expand": "The Explorer keeps its open folders itself, for each checkout, while the window is open.",
    "set_files_filter": "The Explorer's filter asks find_files, which leaves the core's Files tab as it is.",
    "explorer_copy": "⌘C and ⌘V in the Explorer's list, ⌥ while dragging, or a drop from Finder (fs_copy).",
    "explorer_copy_paths": "Copy path in a row's menu, of every chosen row.",
    "explorer_filter_submit": "Enter in the filter opens the best match (find_files, then open_file).",
    "explorer_import": "Files dropped from Finder on the Explorer are copied in (fs_copy).",
    "explorer_insert": "Rows dropped on a terminal or an agent, and Add to the prompt in their menu (send_text).",
    "explorer_move": "⌘X and ⌘V, or dropping rows on a folder (rename_path).",
    "explorer_open_side": "Open to the side in a row's menu (open_file, then split_pane or move_tab).",
    "explorer_open_terminal": "Open terminal here in a row's menu (new_shell_tab with its folder).",
    "explorer_undo": "⌘Z in the Explorer's list: up to 20 operations, undone by the core's own commands.",
    "create_and_open": "New file sends create_file, then open_file with the path it answers.",
    "drop_open": "A file dropped on a pane opens in it (open_file).",
    # the Lua host's own state, clipboard and folder pickers
    "account_reveal": "Not carried over: Settings > Harnesses lists the accounts, without Show in Finder.",
    "agy_login_copy": "Not carried over as a button: Add an Antigravity account says to run /antigravity login in a pi tab.",
    "changes_count": "The IDE's Changes tab has the count, from changes_list.",
    "changes_open_hunk": "Open diff under a chosen file opens it against HEAD (open_file, diff_file), at its start.",
    "claude_status_copy": "Copy update command in the work notices writes to the clipboard itself.",
    "claude_status_settings": "Show settings in the work notices sends set_focus settings:claude_status.",
    "folder_change": "Settings > Appearance > Folders sends set_folder with a typed path; there is no folder picker.",
    "instructions_finish": "Settings saves instructions in one step, instructions_set with the hash that was read.",
    "open_folder_browse": "The welcome form's and Settings' folder paths are typed (open_workspace); there is no folder picker.",
    "palette_files": "Open file… looks for files in the window itself.",
    "settings_files": "Settings > Harnesses lists the agents' files, each with its edit_* action, which opens what the window's host knows: the project's, so far.",
    "ui_edit_copy": "Lua components are gone: a user's own panel is a file in the UI folder, which Settings opens.",
    "ui_reload": "Automatic: the window reloads a panel, theme, layout or key file when it is saved.",
    "ui_safe_mode_off": "The Lua host's safe mode is gone. ctrl-alt-shift-escape goes back to the shipped UI until a file is saved.",
    "worktree_copy": "Not carried over for any worktree. The Inspector copies the path of the session's own.",
    # the job sheet's draft was the Lua host's
    "job_create": "The job form creates and edits with one command, job_save.",
    "job_form_close": "The job form's draft is the panel's own.",
    "job_form_load": "The job form reads the note with job_list.",
    "job_form_new": "The job form's draft is the panel's own.",
    "job_form_parse": "The job form's draft is the panel's own.",
    "job_form_preview": "The job form's draft is the panel's own.",
    "job_form_save": "The job form sends job_save.",
    "job_form_validate": "The job form checks its fields, and job_save has the last word.",
    # the setup sheet
    "setup_close": "Closing Settings or the welcome form.",
    "setup_copy": "Copy command on each step in Settings > Harnesses writes to the clipboard itself.",
    "setup_done": "Settings > Appearance > Folders sends set_home_dir and set_folder.",
    "setup_pick_chats": "Settings > Appearance > Folders sends set_folder with a typed path; there is no folder picker.",
    "setup_pick_main": "Settings > Appearance > Folders sends set_home_dir with a typed path; there is no folder picker.",
    "setup_refresh": "The core looks for the agents by itself, and Settings > Harnesses follows it.",
    "setup_run": "Settings > Harnesses gives each step's command to copy into a shell; only agy is installed from here (install_agy).",
    # values that spelled an action's name in the old host's switches ("agy" is an agent, "open" an argument): there is nothing to do
    "agy": "Not an action: an agent's name.",
    "claude": "Not an action: an agent's name.",
    "codex": "Not an action: an agent's name.",
    "create": "Not an action: an argument of settings_files.",
    "folder": "Not an action: an argument of settings_files.",
    "open": "Not an action: an argument of settings_files.",
    # another command does it
    "agent_model": "Settings > Harnesses > Atlas > Model (set_agent_model).",
    "search_chats": "The sidebar's filter finds chats by title (set_filter), and Atlas > Memory finds what was said (memory.search).",
    "set_memory_cross_project": "Replaced by set_project_memory_link, one project at a time.",
    "show_hidden": "The sidebar's eye sends set_filter with show_hidden.",
    "start_home": "Opening Atlas starts it (set_home).",
    "agent_model_picker": "The action agent_model sends atlas.pick_model.",
    "holder_recover": "The update bar sends holder.recover.",
    # v2's commands in the IDE drawer
    "changes_commit": "changes.commit.",
    "changes_discard": "changes.discard.",
    "changes_select": "changes.select.",
    "changes_stage": "changes.stage.",
    "changes_unstage": "changes.unstage.",
    "create_dir": "file.create_folder.",
    "create_file": "file.create.",
    "delete_path": "file.trash.",
    "find_files": "file.find.",
    "fs_copy": "file.copy.",
    "goto": "doc.goto, or doc.scroll for a page.",
    "move_tab": "tab.move.",
    "rename_path": "file.move.",
    "restore_path": "file.restore.",
    "send_text": "terminal.send_text.",
    "set_files_hide_ignored": "file_tree.hide_ignored.",
    "split_pane": "pane.split.",
    # v2's command does it, from the same place in Settings and in the Dry Docks
    "action_item_answer": "action_item.answer.",
    "add_antigravity_account": "agent.account.add.",
    "add_claude_account": "agent.account.add.",
    "catalog_set_activations": "library.tool_activate, with the place of each choice.",
    "dry_dock_add_resource": "dock.add_resource.",
    "dry_dock_create": "dock.create.",
    "dry_dock_recipe_save": "dock.recipe_save.",
    "dry_dock_remove_resource": "dock.remove_resource.",
    "grant_create": "grant.create.",
    "grant_narrow": "grant.narrow.",
    "grant_pause": "grant.pause.",
    "grant_resume": "grant.resume.",
    "grant_revoke": "grant.revoke.",
    "web_pair": "web.pair.",
    "web_revoke": "web.revoke.",
    "grant_undo_group": "grant.undo_group.",
    "harness_overlay_approve": "agent.rule.approve.",
    "harness_overlay_remove": "agent.rule.reject, and agent.rule.remove.",
    "harness_overlay_set": "agent.rule.set.",
    "install_agy": "agent.install.",
    "instruction_plan": "library.instruction_plan, and library.instruction_apply to write it.",
    "instructions_adopt": "library.instructions_adopt.",
    "instructions_set": "library.instructions_set.",
    "ledger_check": "ledger.check.",
    "ledger_undo": "ledger.undo.",
    "proposal_approve": "proposal.approve.",
    "proposal_dismiss": "proposal.dismiss.",
    "remove_antigravity_account": "agent.account.remove.",
    "remove_claude_account": "agent.account.remove.",
    "rename_antigravity_account": "agent.account.rename.",
    "rename_claude_account": "agent.account.rename.",
    "reset_project_harnesses": "agent.configure_reset.",
    "set_agent_model": "atlas.set_model.",
    "set_antigravity_account_default": "agent.account.set_default.",
    "set_claude_account_default": "agent.account.set_default.",
    "set_close_confirm": "setting.set close_confirm, for each kind of tab and each harness.",
    "set_confirm_policy": "policy.set: what is asked about, for each kind of agent and for scripts.",
    "set_harness_model": "agent.configure.",
    "memory_curate": "memory.pin, memory.lock, memory.move and memory.forget, for a note each.",
    "memory_list": "memory.search with only notes, and no words.",
    "memory_rebuild": "memory.rebuild.",
    "memory_write": "memory.note, with the note that it replaces.",
    "remember": "memory.note.",
    "set_atlas_learns": "memory.set_enabled.",
    "set_folder": "folder.set.",
    "set_job_limits": "job.set_limits.",
    "set_layout": "layout.set.",
    "set_notifications": "notify.set.",
    "set_pi_extension": "agent.extension.",
    "set_prompt_recall": "Gone by plan: agents search the memory, and get pinned notes at their start.",
    "set_project_harness": "agent.configure, with the project as its place.",
    "update_check": "update.check.",
    "update_download": "update.download.",
    "update_later": "update.later.",
    "update_skip": "update.skip.",
    "setup_template_apply": "library.template_apply.",
    "setup_template_save": "library.template_save.",
    "setup_template_sync": "library.template_sync.",
    "setup_template_unlink": "library.template_unlink.",
    "adoption_purge": "library.adoption_purge.",
    "adoption_restore": "library.adoption_restore.",
    "mod_check": "plugin.check.",
    "mod_reload": "plugin.reload.",
    "prompt_create": "library.prompt_create.",
    "set_mods_paused": "plugin.pause_all. Settings' Pause is Restart without mods… too: both stop every mod, also after a restart.",
    "skill_adopt": "skill.adopt.",
    "skill_graduate": "skill.graduate.",
    "skill_list": "skill.list.",
    "skill_purge": "skill.purge.",
    "skill_remove": "skill.remove.",
    "skill_set_scope": "skill.scope.",
    "skill_trust_assets": "skill.trust.",
    "skill_verify": "skill.verify.",
    "skill_write": "skill.write.",
    "skills_adopt_all": "skill.adopt, with all of them as which.",
    "skills_trust_all": "skill.trust, with all of them as which.",
    "subagent_adopt": "agent.profile.adopt.",
    "subagent_profile_archive": "agent.profile.archive.",
    "subagent_profile_clone": "agent.profile.clone.",
    "subagent_profile_create": "agent.profile.create.",
    "subagent_profile_purge": "agent.profile.purge.",
    "subagent_profile_set": "agent.profile.set.",
    "subagent_profiles_get": "agent.profile.list.",
    "subagents_adopt_all": "agent.profile.adopt, with all of them as which.",
    "app_declared": "app.list.",
    "claude_held": "agent.held.",
    "claude_reload_later": "agent.reload_later.",
    "claude_restart": "agent.restart, or agent.resume once it ended.",
    "claude_restart_changed": "agent.restart, with which.kind = changed or all.",
    "claude_status_dismiss": "agent.dismiss_banner.",
    "comments_ask_cancel": "The close prompt is the panel's own; canceling closes it without a command.",
    "notifications_mark_read": "notice.mark_read.",
    "pi_reload": "agent.reload.",
    "pi_reload_all": "agent.reload, with which.kind = all.",
    "pi_reload_later": "agent.reload_later.",
    "pi_restart": "agent.restart, or agent.resume once it ended.",
    "pi_restart_updated": "agent.restart, with which.kind = changed.",
    "set_home": "atlas.show.",
    "set_split": "pane.resize.",
    "show_file": "file.open.",
    "show_no_session": "session.show_none.",
    "job_delete": "job.trash.",
    "job_open": "job.open.",
    "job_owner_reassign": "job.set_owner.",
    "job_run_now": "job.run.",
    "job_runs": "job.runs.",
    "job_set_enabled": "job.set_enabled.",
    "job_stop": "job.stop.",
    "jobs_pause": "job.pause.",
    "jobs_resume": "job.resume.",
    "mod_approve": "plugin.approve.",
    "mod_disable": "plugin.disable.",
    "mod_revert": "plugin.revert.",
    "setup_sheet": "setup.open.",
    "claude_rename": "conversation.rename.",
    "copy_path": "file.copy_path.",
    "focus_session": "session.focus.",
    "machine_connect": "machine.connect.",
    "machine_install": "machine.install.",
    "machine_linger": "machine.linger.",
    "machine_login": "machine.login.",
    "machine_open_page": "machine.open_page.",
    "machine_remove": "machine.remove.",
    "machine_rename": "machine.rename.",
    "open_session": "session.open.",
    "open_workspace": "workspace.open.",
    "pi_handoff": "agent.handoff.",
    "pi_rename": "conversation.rename.",
    "projects_forget_missing": "project.forget_missing.",
    "select_project": "project.select.",
    "session_info": "conversation.info.",
    "set_filter": "view.filter.",
    "set_focus": "view.focus.",
    "set_hidden": "session.hide.",
    "set_left_tab": "view.left_tab.",
    "set_pinned": "session.pin.",
    "set_sidebar_view": "view.sidebar.",
    "set_sort": "view.sort.",
    "set_unread": "session.mark_unread.",
    "worktree_cleanup": "worktree.remove.",
}


def core_commands():
    """The released ones, and those the core has had since."""
    names = {c["type"] for c in json.loads(Path("schema/released-v1.json").read_text())["commands"]}
    return names | set(re.findall(r'^\s*\{type = "([\w.]+)"', Path("src/core/command_table.odin").read_text(), flags=re.M))


def window_actions():
    return set(re.findall(r'^\s*a\("(\w+)"', Path("window/crates/deckhand-kit/src/actions.rs").read_text(), flags=re.M))


STRING = re.compile(r"""(["'])((?:\\.|(?!\1)[^\\\n])*)\1""", re.S)
COMMENT = re.compile(r"//[^\n]*|/\*.*?\*/", re.S)
REGEX = re.compile(r"/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\[\n])+/\w*")
BEFORE_REGEX = re.compile(r"(?:^|[(,=:\[!&|?{};+\-*%<>~^]|\b(?:return|typeof|case|in|of))\s*$")  # elsewhere a / divides
TEMPLATE_TEXT = re.compile(r"(?:\\.|\$(?!\{)|[^\\`$])*", re.S)


def lex_js(text):
    """(the code, the strings): a string is its number in quotes, "7", and a template only the code in its ${}, so what either says is never code."""
    code, strings, i = "", [], 0
    braces, in_template = [], False  # of each ${} that is open, the braces open in it
    while i < len(text):
        if in_template:
            i = TEMPLATE_TEXT.match(text, i).end()
            in_template = False
            if text.startswith("${", i):
                braces.append(0)
                code += "`("
                i += 2
            else:
                code += "`"
                i += 1
        elif m := COMMENT.match(text, i):
            code += " "
            i = m.end()
        elif m := STRING.match(text, i):
            code += f'"{len(strings)}"'
            strings.append(m.group(2))
            i = m.end()
        elif text[i] == "/" and BEFORE_REGEX.search(code[-20:]) and (m := REGEX.match(text, i)):
            code += "0"
            i = m.end()
        elif text[i] == "}" and braces and braces[-1] == 0:
            braces.pop()
            in_template = True
            code += ")"
            i += 1
        else:
            if text[i] == "`":
                in_template = True
            elif braces and text[i] in "{}":
                braces[-1] += 1 if text[i] == "{" else -1
            code += text[i]
            i += 1
    return code, strings


# Where a name is sent or run, by the code before it. Anywhere else it is an icon, an id, a comparison or
# the name of a part of the state ("pi_reload" is one too), and keeps nothing.
COMMAND_AT = re.compile(r"""(?:\btype\s*:(?:[^,{};]*(?:[?:]|\|\|))?\s*\(?|\b(?:send|does)\()\s*$""")  # { type: "x" }, { type: a ? "x" : "y" }, and the helpers that take the type first
ACTION_AT = re.compile(r"\b(?:run\((?:[^,()]*[?:])?|setting\(v,)\s*$")  # a setting's switch does what the action of its name did
ROW_AT, LABEL = re.compile(r"\[\s*$"), re.compile(r'\s*,\s*"(\d+)"')  # ["rescan", "Rescan sessions", ...]: a row of a list
PALETTE, PALETTE_ROW = re.compile(r"\bconst COMMANDS = \{.*?\n\};", re.S), re.compile(r'\b(\w+)\s*:\s*"\d+"')  # rescan: "more words": a row of the palette


def js_names(code, strings):
    """(the commands that are sent, the actions that are run)."""
    commands, actions = set(), {name for table in PALETTE.findall(code) for name in PALETTE_ROW.findall(table)}
    for m in re.finditer(r'"(\d+)"', code):
        name, before = strings[int(m.group(1))], code[max(0, m.start() - 200) : m.start()]
        label = LABEL.match(code, m.end())
        if COMMAND_AT.search(before):
            commands.add(name)
        elif ACTION_AT.search(before) or (ROW_AT.search(before) and label and strings[int(label.group(1))][:1].isupper()):
            actions.add(name)
    return commands, actions


def live_panels(root):
    """(each file the window loads, as `lex_js` has it, the files it does not)."""
    files = {f.resolve(): f for f in root.rglob("*.js") if f.relative_to(root).parts[0] != "kit_gallery"}  # samples: it does nothing
    todo = [d.parent.joinpath("main.js").resolve() for d in root.glob("*/panel.json")]
    live = {}
    while todo:
        f = todo.pop()
        if f in live or f not in files:
            continue
        code, strings = live[f] = lex_js(f.read_text())
        todo += [(f.parent / strings[int(n)]).resolve() for n in re.findall(r'\b(?:from|import)\s*"(\d+)"', code) if strings[int(n)].startswith(".")]
    return list(live.values()), sorted(str(files[f].relative_to(root)) for f in files.keys() - live.keys())


def rust_names(paths):
    """The strings of the window's own code, without its tests, its comments, and what it refuses to send for a script."""
    found = set()
    for path in paths:
        text = re.split(r"^#\[cfg\((?:all\()?test\b[^\n]*\n(?:#\[[^\n]*\n)*mod \w+ \{", path.read_text(), maxsplit=1, flags=re.M)[0]
        text = TOKEN_RS.sub(lambda m: m.group() if m.group().startswith('"') else " ", text)
        text = re.sub(r"\bmatches!\(kind, [^)]*\)", " ", text)
        found |= set(re.findall(r'"([a-z][\w.]*)"', text))
    return found


TOKEN_RS = re.compile(r"""//[^\n]*|/\*.*?\*/|'(?:\\.|[^'\\\n])'|"(?:\\.|[^"\\])*\"""", re.S)


def kept(root):
    """The commands and the actions the window can still do, and the files of the panels it never loads."""
    commands, actions = core_commands(), window_actions()
    live, dead = live_panels(root)
    named = [js_names(*file) for file in live]
    sent, run = (set().union(*(names[i] for names in named)) for i in (0, 1))
    does = rust_names([WINDOW / "commands.rs", WINDOW / "app.rs"])
    leads = run | set(json.loads(Path("window/defaults/keys.json").read_text())) | rust_names([WINDOW / "menubar.rs"])
    return commands & (sent | rust_names(sorted(WINDOW.rglob("*.rs")))) | actions & does & leads, dead


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ui", type=Path, default=PANELS)
    args = ap.parse_args()
    baseline = json.loads(BASELINE.read_text())
    screens = {}
    for file, names in baseline["files"].items():
        for name in names:
            screens.setdefault(name, []).append(file)
    still, dead = kept(args.ui)
    gone = sorted(screens.keys() - still)
    dropped = [name for name in gone if name not in ALLOWED]
    stale = sorted(ALLOWED.keys() - set(gone))
    print(f"ui parity vs {baseline['rev']}: {len(screens)} actions; {len(screens) - len(gone)} kept, {len(gone) - len(dropped)} replaced or retired, {len(dropped)} dropped")
    for name in stale:
        print(f"  note: {name} is in ALLOWED and the window does it: take it out")
    for name in dropped:
        print(f"  DROPPED: {name} (was in {', '.join(screens[name])})")
    for file in dead:
        print(f"  DEAD: {file} is loaded by no panel")
    sys.exit(1 if dropped or dead else 0)


if __name__ == "__main__":
    main()
