"""Plants faults and sees that make.py's checks find each of them, by the words that name it."""
import os
import tempfile

import broken
import make
import stores
import whole


def main(v1):
    plan, parity = make.sources()
    missed = 0

    def finds(what, wrong, says):
        nonlocal missed
        found = any(says in w for w in wrong)
        missed += not found
        print(f"{'found' if found else 'MISSED'}: {what}" + ("" if found else f"\n    {wrong}"))

    def nothing(what, wrong):
        nonlocal missed
        missed += bool(wrong)
        print(f"{'WRONG' if wrong else 'right'}: {what}" + "".join(f"\n    {w}" for w in wrong))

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
        nothing("the fixture as it is", stores.compare(plan, parity, v1, good)[0] + make.check_made_up(good))
        bad = built("gone", lambda at: os.remove(f"{at}/data/editor.json"))
        finds("a store of v1's source missing from the fixture", stores.compare(plan, parity, v1, bad)[0], "v1's source names editor.json")
        bad = built("lost", lambda at: os.remove(f"{at}/data/machines.json"))
        finds("a store of the plan missing from the fixture", stores.compare(plan, parity, v1, bad)[0], "§4.3 of the plan names machines.json")
        finds("an empty store", stores.compare(plan, parity, v1, built("empty", writes("data/services.json", "")))[0], "names services.json")
        for where, old, new, says in (("§4.3", "| `machines.json` |", "| `machines.json`, `tide-tables.json` |", "§4.3 of the plan names tide-tables.json"),
                                      ("§4.2", "`<data dir>/docks/<id>`", "`<data dir>/{docks,buoys}/<id>`", "§4.2 of the plan names <data dir>/{docks,buoys}/<id>")):
            assert old in plan
            finds(f"a new name in the plan's {where}", stores.compare(plan.replace(old, new, 1), parity, v1, good)[0], says)
        finds("a store the plan no longer names", stores.compare(plan.replace("| `machines.json` |", "| |", 1), parity, v1, good)[1], "data/machines.json")
        os.makedirs(f"{out}/source/src/core")
        with open(f"{out}/source/src/core/tides.odin", "w", encoding="utf-8") as f:
            f.write('TIDES_FILE :: "tide-tables.json"\nTIDES_DIR :: "tide-pools"\n')
        for name in ("tide-tables.json", "tide-pools"):
            finds(f"a new name in v1's source: {name}", stores.compare(plan, parity, f"{out}/source", good)[0], f"v1's source names {name} (src/core/tides.odin:")
        for what, text, says in (("a real-looking host", "https://build7.harbor-prod.net/x", "a host that isn't"), ("a real-looking address", "jane.doe@harbor-prod.net", "an address that isn't"),
                                 ("somebody's home folder", "/Users/jane/notes", "a home folder's path"), ("a network address", "10.0.0.7", "a network address")):
            finds(what, make.check_made_up(built(what.replace(" ", "-").replace("'", ""), writes("home/work/harbor/README.md", text + "\n"))), says)

    # and with v1 itself
    r = make.v1_runs(v1, {"whole": {"variants": []}, "cut": {"variants": ["dry_docks-cut"]}, "linked": {"variants": ["machines-linked"]}}, 3, make.quiet)
    nothing("v1 on the whole fixture", make.check_whole(r["whole"]))
    nothing("a broken store", make.check_variant("dry_docks-cut", r["cut"]))
    nothing("an odd store that v1 reads", make.check_variant("machines-linked", r["linked"]))
    if any(x["trouble"] for x in r.values()):
        return 1
    whole_run = r["whole"]
    finds("sessions v1 doesn't show", make.check_whole({**whole_run, "seen": {**whole_run["seen"], "sessions": {}}}), "v1 shows sessions otherwise")
    finds("a complaint of v1's", make.check_whole({**whole_run, "log": r["cut"]["log"]}), "v1 says: Dry Docks: dry_docks.json is unreadable")
    finds("a value v1 dropped", make.check_whole({**whole_run, "lost": {"machines.json": ["machines[3].target"]}}), "machines.json: v1 didn't keep machines[3].target")
    finds("a timeline's row that is gone", make.check_whole({**whole_run, "rows_lost": [["atlas", 3]]}), "v1 lost or changed ['atlas', 3]")
    v = broken.VARIANTS
    v["dry_docks-cut"].v1_reads = True
    finds("a broken store called fine", make.check_variant("dry_docks-cut", r["cut"]), "dry_docks-cut: v1 shows docks otherwise")
    v["machines-linked"].v1_reads = False
    finds("a fine store called broken", make.check_variant("machines-linked", r["linked"]), "v1 reads it like any other, so v2 must too")
    return bool(missed)
