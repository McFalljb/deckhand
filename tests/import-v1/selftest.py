"""Plants faults and sees that make.py's checks find each of them, by the words that name it."""
import copy
import json
import os
import tempfile

import make
import whole


def main(v1):
    with open(make.PLAN, encoding="utf-8") as f:
        plan = f.read()
    missed = 0

    def finds(what, wrong, says):
        nonlocal missed
        found = any(says in w for w in wrong)
        missed += not found
        print(f"{'found' if found else 'MISSED'}: {what}" + ("" if found else f"\n    {wrong}"))

    with tempfile.TemporaryDirectory(prefix="deckhand-import-v1-") as out:
        def built(name, spoil=lambda at: None):
            at = f"{out}/{name}"
            make.build(at, "$ROOT", whole.NOW)
            spoil(at)
            return at

        def writes(path, text):
            def spoil(at):
                with open(f"{at}/{path}", "w", encoding="utf-8") as f:
                    f.write(text)
            return spoil
        good = built("good")
        clean = make.check_names(plan, v1, good) + make.check_made_up(good)
        missed += bool(clean)
        print(f"{'WRONG' if clean else 'right'}: the fixture as it is" + "".join(f"\n    {w}" for w in clean))
        finds("a store missing from the fixture", make.check_names(plan, v1, built("a", lambda at: os.remove(f"{at}/data/machines.json"))), "machines.json: the fixture has no")
        finds("an empty store", make.check_names(plan, v1, built("b", writes("data/services.json", ""))), "services.json: the fixture has no")
        more = plan.replace("| `machines.json` |", "| `machines.json`, `tide-tables.json` |", 1)
        finds("a store the plan names and the fixture lacks", make.check_names(more, v1, good), "§4.3 names tide-tables.json")
        os.makedirs(f"{out}/source/src/core")
        with open(f"{out}/source/src/core/tides.odin", "w") as f:
            f.write('TIDES_FILE :: "tide-tables.json"\n')
        finds("a name in v1's source that nobody knows", make.check_names(plan, f"{out}/source", good), "v1 uses the name tide-tables.json (src/core/tides.odin:1)")
        for what, text, says in (("a real-looking host", "https://build7.harbor-prod.net/x", "a host that isn't"), ("a real-looking address", "jane.doe@harbor-prod.net", "an address that isn't"),
                                 ("somebody's home folder", "/Users/jane/notes", "a home folder's path"), ("a network address", "10.0.0.7", "a network address")):
            finds(what, make.check_made_up(built(says.replace(" ", "-").replace("'", ""), writes("home/work/harbor/README.md", text + "\n"))), says)
        text = json.loads(make.expected_text())
        text["whole"]["timelines"]["atlas"]["entries"] += 1
        finds("a changed count", make.check_expected(json.dumps(text, indent=1, ensure_ascii=False) + "\n"), "expected.json isn't what the description says")

    # and with v1 itself: a fixture that isn't what the description says
    r = make.v1_runs(v1, {"other": {"variants": ["session-only-shell"]}, "complains": {"variants": ["dry_docks-cut"]}}, 2, make.quiet)
    kept = make.load("observed.json")
    finds("sessions v1 doesn't show", make.check_whole(r["other"], kept["whole"]), "v1 shows sessions otherwise")
    finds("a complaint of v1's", make.check_whole(r["complains"], kept["whole"]), "v1 says: Dry Docks: dry_docks.json is unreadable")
    other = copy.deepcopy(kept["variants"]["session-only-shell"])
    now_is = make.told("session-only-shell", {**r["other"], "nudged": {}})
    finds("v1 doing something else than was observed", make.changed("session-only-shell", now_is, {**other, "file": {"workspace.json": "gone"}}), "v1 does something else")
    missed += bool(same := make.changed("session-only-shell", now_is, other))
    print(f"{'WRONG' if same else 'right'}: v1 doing what was observed" + "".join(f"\n    {w}" for w in same))
    return bool(missed)
