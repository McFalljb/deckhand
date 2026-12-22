"""The window keeps every action the old Lua UI had (docs/programmable-ide/POLISH-V2.md, "Scope").

tests/ui-parity-baseline.json is every action a screen of the Lua UI referenced at v0.26.1 (10f55fc3):
a core command, a window action, or a shim that only the Lua host ran. The screens are others now, so an
action is kept when the new window can still do it, wherever that is:

- a core command: a live panel names it, or the window's own Rust sends it;
- a window action: the Rust host has something to do for it (without that, a panel's `run` only says
  that it cannot be done), and a live panel, a shortcut or the menu bar leads to it.

A panel is live when the window loads it: panels/<name>/main.js with a panel.json beside it, and what
that imports. Another file counts for nothing, and is itself a failure. Comments, Rust tests, and names
that are only an icon, an id, a label's key or a comparison never count.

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
    "agent_prompt": "Not carried over: the window's host has nothing to do for it. ATLAS.md is a file in the main folder's Atlas folder; open it from the Explorer.",
    "claude_status_dismiss": "Internal to the core (who = .Internal), so no panel may send it. Dismiss in the work notices hides that warning in the panel, until its text changes or the UI reloads.",
    "files_refresh": "The window's host has nothing to do for it. The Explorer's Refresh sends explorer_page and changes_list; the window's file watcher keeps the listings current.",
    "goto_symbol": "Not carried over: the core sends a file's symbols to a browser only (doc_syntax_outline). Go to file takes a line, :120.",
    "inspect_ui": "Not carried over: it picked Lua components on screen, and the window's host has nothing to do for it. The Kit gallery shows the components.",
    # the Explorer: several files at once, the clipboard and dragging were the Lua host's
    "explorer_copy": "Duplicate on a row (fs_copy with unique), one file or folder at a time.",
    "explorer_copy_paths": "Not carried over for a file. The Inspector copies the session's folder path.",
    "explorer_filter_submit": "The filter field sends set_files_filter as it is typed; a click opens a result.",
    "explorer_import": "Not carried over: files are not dragged in from Finder.",
    "explorer_insert": "Not carried over: a file is not dragged into a terminal.",
    "explorer_move": "Rename or move on a row (rename_path), one file or folder at a time.",
    "explorer_open_side": "Open the file, then Move to split right in its tab's menu (split_pane).",
    "explorer_open_terminal": "New shell in a pane's strip opens in the session's folder; no shell in a chosen subfolder.",
    "explorer_undo": "Undo after Move to the Trash (restore_path); a move is renamed back.",
    "create_and_open": "New file sends create_file, then open_file with the path it answers.",
    "drop_open": "Not carried over: a file dropped on the window opens nothing. A click in the Explorer opens it.",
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
    "palette_files": "Go to file sends find_files itself.",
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
    "search_chats": "The sidebar's filter finds chats by title (set_filter), and Atlas > Memory finds what was said (memory_search).",
    "set_memory_cross_project": "Replaced by set_project_memory_link, one project at a time.",
    "start_home": "Opening Atlas starts it (set_home).",
}


def core_commands():
    """The released ones, and those the core has had since."""
    names = {c["type"] for c in json.loads(Path("schema/released-v1.json").read_text())["commands"]}
    return names | set(re.findall(r'^\s*\{type = "([\w.]+)"', Path("src/core/command_table.odin").read_text(), flags=re.M))


def window_actions():
    return set(re.findall(r'^\s*a\("(\w+)"', Path("window/crates/deckhand-kit/src/actions.rs").read_text(), flags=re.M))


TOKEN = re.compile(r"""//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`""", re.S)


def strip_js(text):
    """Without comments; a // in a string is the string's."""
    return TOKEN.sub(lambda m: " " if m.group().startswith(("//", "/*")) else m.group(), text)


# A name in one of these positions is an icon, an id, a tab, a state comparison or a field's value, not
# an action, even when it spells one ("settings", "folder", "open").
NOT_ACTION = re.compile(
    r"""(?:[=!]==?\s*|\bcase\s+|\.(?:icon|has|includes|startsWith|endsWith)\(\s*|\.new\(\s*|\bIconButton\.new\([^,()]*,\s*"""
    r"""|\b(?:row|button|toggle|pick|group|small|tool|field|act)\("""
    r"""|\b(?:icon|key|kind|label|name|section|widget|tab|page|value|slot|op|mode|status)\s*:\s*)$"""
)


def js_names(text):
    text = strip_js(text)
    found = {m.group(2) for m in re.finditer(r"""(["'])([a-z][\w.]*)\1""", text) if not NOT_ACTION.search(text[max(0, m.start() - 80):m.start()])}
    return found


def live_panels(root):
    """(the text of each file the window loads, the files it does not)."""
    files = {f.resolve(): f for f in root.rglob("*.js") if f.relative_to(root).parts[0] != "kit_gallery"}  # samples: it does nothing
    todo = [d.parent.joinpath("main.js").resolve() for d in root.glob("*/panel.json")]
    live = {}
    while todo:
        f = todo.pop()
        if f in live or f not in files:
            continue
        live[f] = strip_js(f.read_text())
        todo += [(f.parent / m).resolve() for m in re.findall(r"""\bfrom\s*["'](\.[^"']+)["']|\bimport\s*["'](\.[^"']+)["']""", live[f]) for m in m if m]
    return {str(files[f].relative_to(root)): text for f, text in live.items()}, sorted(str(files[f].relative_to(root)) for f in files.keys() - live.keys())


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
    panels = set().union(*map(js_names, live.values())) if live else set()
    does = rust_names([WINDOW / "host.rs", WINDOW / "app.rs"])
    leads = panels | set(json.loads(Path("window/defaults/keys.json").read_text())) | rust_names([WINDOW / "menubar.rs"])
    return commands & (panels | rust_names(sorted(WINDOW.rglob("*.rs")))) | actions & does & leads, dead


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
