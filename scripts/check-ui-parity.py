"""UI-only redesigns keep every action (docs/programmable-ide/POLISH-V2.md, "Scope").

Each bundled Lua file under ui/deckhand must still reference every action it referenced in the
frozen baseline (tests/ui-parity-baseline.json, cut from 0.26.1 at 973f7865). An action is a
string literal that names a core command (schema/released-v1.json), a window action
(src/actions.odin ACTIONS ids) or a bundled native action (a `case` label in
src/ui_host_bridge.odin). An action counts as moved only when it now appears in a file that did
not reference it in the baseline (a split or a new component); one that remains only where it
already was is a drop from that screen.

    python3 scripts/check-ui-parity.py              # check ui/deckhand against the baseline
    python3 scripts/check-ui-parity.py --ui DIR     # check another copy (tests plant faults here)
    python3 scripts/check-ui-parity.py --freeze REV # rewrite the baseline from git REV (user-approved only)

Exit 1 when an action is dropped. A drop the user approved goes in ALLOWED with the reason.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

BASELINE = Path("tests/ui-parity-baseline.json")
ALLOWED: dict[str, str] = {}  # "file: action" -> why the user approved removing it


def actions_known():
    names = {c["type"] for c in json.loads(Path("schema/released-v1.json").read_text())["commands"]}
    names |= set(re.findall(r'\{id = "([a-z0-9_]+)"', Path("src/actions.odin").read_text()))
    for line in re.findall(r"^\s*case (\"[^\n]*):", Path("src/ui_host_bridge.odin").read_text(), flags=re.M):
        names |= set(re.findall(r'"([a-z0-9_]+)"', line))
    return names


def referenced(text, known):
    return sorted(set(re.findall(r'"([a-z][a-z0-9_]+)"', re.sub(r"--[^\n]*", "", text))) & known)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ui", default="ui/deckhand")
    ap.add_argument("--freeze")
    args = ap.parse_args()
    known = actions_known()
    if args.freeze:
        files = subprocess.check_output(["git", "ls-tree", "-r", "--name-only", args.freeze, "ui/deckhand"], text=True).split()
        base = {f.removeprefix("ui/deckhand/"): referenced(subprocess.check_output(["git", "show", f"{args.freeze}:{f}"], text=True), known)
                for f in files if f.endswith(".lua")}
        BASELINE.write_text(json.dumps({"rev": args.freeze, "files": base}, indent=1, sort_keys=True) + "\n")
        print(f"froze {sum(map(len, base.values()))} action references in {len(base)} files at {args.freeze}")
        return
    baseline = json.loads(BASELINE.read_text())
    before = {f: set(a) for f, a in baseline["files"].items()}
    root = Path(args.ui)
    now = {str(f.relative_to(root)): set(referenced(f.read_text(), known)) for f in root.rglob("*.lua")}
    dropped, moved = [], []
    for f, acts in sorted(before.items()):
        for a in sorted(acts - now.get(f, set())):
            gained = sorted(g for g, s in now.items() if a in s and a not in before.get(g, set()))
            if gained:
                moved.append(f"{f}: {a} (now in {', '.join(gained)})")
            elif f"{f}: {a}" not in ALLOWED:
                dropped.append(f"{f}: {a}")
    total = sum(map(len, before.values()))
    print(f"ui parity vs {baseline['rev']}: {total} action references in {len(before)} files; {len(moved)} moved, {len(dropped)} dropped")
    for m in moved:
        print("  moved:", m)
    for d in dropped:
        print("  DROPPED:", d)
    sys.exit(1 if dropped else 0)


if __name__ == "__main__":
    main()
