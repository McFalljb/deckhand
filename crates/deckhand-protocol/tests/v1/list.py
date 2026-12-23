#!/usr/bin/env python3
"""Writes `list.txt`: every command of v1 with each argument, each field of its answer and each refusal it names.

    python3 list.py V1_SOURCE           (a checkout of the release tag v0.32.0)
    python3 list.py V1_SOURCE --check   (only says whether list.txt is what it writes)

Where it reads them:
  commands   src/core/command_table.odin, COMMAND_SPECS
  arguments  schema/released-v1.json, which v1 made from its own structs; of v1's internal messages, and of what
             it lets only its window send, the words of the table's `args`. Then what the command's row in
             docs/PROTOCOL.md has besides
  answers    COMMAND_RESULT_META in src/core/command_schema.odin, and what docs/PROTOCOL.md writes as `data` in the
             command's row, since many schemas say no more than "an object"
  refusals   the codes that v1's source gives in `data.code`, put at the commands whose rows name them. Those
             that no row names are at `*`

BY_HAND is what none of these says in a form that can be read; the source of each is beside it."""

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
    found = set()
    files = [p for p in (source / "src/core").glob("*.odin") if not p.stem.endswith("_test")]
    files += [p for crate in ("deckhand-browser", "deckhand-app-tab") for p in (source / f"window/crates/{crate}/src").glob("*.rs") if p.stem != "tests"]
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


def text(source):
    released = {c["type"]: c["args"] for c in json.loads((source / "schema/released-v1.json").read_text())["commands"]}
    schemas = (source / "src/core/command_schema.odin").read_text()
    metas = re.findall(r'\{type = "([^"]+)"(?:, created_id = (true))?(?:, data_schema = `(.*?)`)?\},', schemas)
    metas = {name: (bool(created), json.loads(schema) if schema else {}) for name, created, schema in metas}
    docs, known, named = rows(source), codes(source), set()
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
        # (one that has fields of its own is said by them)
        fields = [f for f in dict.fromkeys(fields) if not any(g.startswith(f + ".") for g in fields)]
        refusals = sorted({c for row in docs.get(name, []) for c in re.findall(r"`([a-z_]+)`", row)} & known)
        named |= set(refusals)
        out.append(name + (" (v1's own)" if who == "Internal" else ""))
        out += [f"  arg {a}{'!' if needed else ''}" for a, needed in dict(taken).items() if a not in inside]
        out += [f"  field {f}" for f in fields]
        out += [f"  refusal {c}" for c in refusals]
    out += ["*"] + [f"  refusal {c}" for c in sorted(known - named)]
    return "\n".join(out) + "\n"


def main():
    if len(sys.argv) not in (2, 3) or sys.argv[2:] not in ([], ["--check"]):
        sys.exit(__doc__)
    made, there = text(pathlib.Path(sys.argv[1])), pathlib.Path(__file__).with_name("list.txt")
    if sys.argv[2:]:
        sys.exit(0 if there.read_text() == made else "list.txt isn't what list.py writes")
    there.write_text(made)


if __name__ == "__main__":
    main()
