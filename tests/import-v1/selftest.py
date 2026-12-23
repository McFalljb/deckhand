"""Plants faults and sees that make.py's checks find each of them, by the words that name it."""
import json
import os
import tempfile

import broken
import make
import reads
import stores
import whole


def want(variant=""):
    return json.loads(json.dumps(make.expected("$ROOT", whole.NOW, variant)["expected"]))


def wrong_importers(built, finds, nothing):
    """Importers that are wrong in one way each: what they deliver must not be what expected.json asks for."""
    def importer(what, right, delivers):
        finds(what, [] if delivers == right else ["not what is expected"], "not what is expected")
    w, later = want(), want("note-changed")
    importer("an importer that shows a pinned note with a scope to everyone", w["notes"], {i: {**n, "owner": "everyone"} if n["pinned"] and "[scope:" in n["text"] else n for i, n in w["notes"].items()})
    with open(f"{built('archive')}/home/deckhand/memory/ARCHIVE.md", encoding="utf-8") as f:
        lines = [reads.NOTE.fullmatch(x) for x in f.read().splitlines()]
    importer("an importer that takes a note's last word for whether it was forgotten", w["notes_archived"], {m["id"]: m["text"] for m in lines if "(forgotten " not in m["end"]})
    importer("a second import that writes over a changed note", later["after_the_whole_fixture"], {"kept_beside_it": {}})
    two = [p for p, c in w["transcripts"].items() if c["id"] == whole.uid(16)]
    a, b = (w["transcripts"][p] for p in two)
    for key in ("account", "said"):
        importer(f"an importer that exchanges the {key} of two conversations with one id", w["transcripts"], {**w["transcripts"], two[0]: {**a, key: b[key]}, two[1]: {**b, key: a[key]}})
    m = w["plugins"]["word-count"]
    importer("an importer that keeps v1's name for a plugin's definition", m, {**m, "files": {f.replace("plugin.toml", "mod.toml"): x for f, x in m["files"].items()}})
    importer("an importer that keeps v1's approvals", [m, w["services"]["u/lamp"], w["skill_files"]], [{**x, "approval": "given"} for x in (m, w["services"]["u/lamp"])] + [{"release-notes": {"approval": "given"}}])

    asides, facts = [n for n in broken.VARIANTS if n.startswith("workspace-set-aside")], {}
    for n in asides:
        data = f"{built(n, variant=n)}/data"
        with open(f"{data}/workspace.json", encoding="utf-8") as f:
            full = len(json.load(f)["projects"]) > 1
        name, = (x for x in os.listdir(data) if ".bad-" in x)
        facts[n] = full, int(name.rpartition("-")[2]) > os.path.getmtime(f"{data}/workspace.json")
    right = [want(n)["import"] for n in asides]
    decide = lambda rule: ["stops and asks" if rule(*facts[n]) else "goes on" for n in asides]  # noqa: E731
    importer("an importer that asks only whether the workspace is almost empty", right, decide(lambda full, newer: not full))
    importer("an importer that asks only whether the one set aside is newer", right, decide(lambda full, newer: newer))
    nothing("one that asks both", [] if decide(lambda full, newer: newer or not full) == right else [f"{facts}: {right}"])


def wrong_files(built, finds):
    """Files that say something else than expected.json."""
    d = whole.describe("$ROOT", whole.NOW)
    d["timelines"][d["uni"]]["entries"] = 5  # as if all five had always been there: other dates, other authors
    finds("a timeline whose old entries get new dates", reads.differences(built("log", variant="timelines-log"), "$ROOT", json.loads(json.dumps(whole.expected(d)))), "the files say of timelines")

    def spoiled(name, file, old, new):
        def spoil(at):
            with open(f"{at}/{file}", encoding="utf-8") as f:
                text = f.read()
            assert old in text
            with open(f"{at}/{file}", "w", encoding="utf-8") as f:
                f.write(text.replace(old, new))
        return reads.differences(built(name, spoil), "$ROOT", want())
    memory = "home/deckhand/memory"
    finds("a note without its project", spoiled("no-project", f"{memory}/USER.md", " project:Harbor", ""), "the files say of notes mem_00000003")
    finds("a note without its references", spoiled("no-refs", f"{memory}/recall/lesson.md", " refs:", " seen:"), "the files say of notes")
    finds("a forgotten text without its fingerprint", spoiled("no-print", f"{memory}/FORGOTTEN.md", "the ferry", "a ferry"), "the files say of notes_archived")
    finds("a conversation that says something else", spoiled("other-talk", f"home/.claude/projects/-ROOT-home-work-harbor/{whole.uid(16)}.jsonl", "Paint the hull", "Oil the hinges"), "the files say of transcripts")

    def late(d, fixture):
        broken.VARIANTS["workspace-set-aside-newer"].do(d, fixture)
        os.utime(f"{fixture}/data/workspace.json")
    v = broken.VARIANTS["workspace-set-aside-newer"]
    finds("a workspace saved at another time than is said", v.here(whole.describe("$ROOT", whole.NOW), built("late", lambda at: late(whole.describe("$ROOT", whole.NOW), at))), "times aren't as said")


def main(v1, with_v1):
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
        def built(name, spoil=lambda at: None, variant=""):
            at = f"{out}/{name}"
            make.build(at, "$ROOT", whole.NOW, variant)
            spoil(at)
            return at

        def writes(path, text):
            def spoil(at):
                with open(f"{at}/{path}", "w", encoding="utf-8") as f:
                    f.write(text)
            return spoil

        good = built("good")
        secrets = whole.describe("$ROOT", whole.NOW)["secrets"]
        nothing("the fixture as it is", stores.compare(plan, parity, v1, good) + make.check_made_up(good) + make.check_secrets(good, secrets))
        bad = built("gone", lambda at: os.remove(f"{at}/data/editor.json"))
        finds("a store of v1's source missing from the fixture", stores.compare(plan, parity, v1, bad), "v1's source names editor.json")
        bad = built("lost", lambda at: os.remove(f"{at}/data/machines.json"))
        finds("a store of the plan missing from the fixture", stores.compare(plan, parity, v1, bad), "§4.3 of the plan names machines.json")
        finds("an empty store", stores.compare(plan, parity, v1, built("empty", writes("data/services.json", ""))), "names services.json")
        for where, old, new, says in (("§4.3", "| `machines.json` |", "| `machines.json`, `tide-tables.json` |", "§4.3 of the plan names tide-tables.json"),
                                      ("§4.2", "`<data dir>/docks/<id>`", "`<data dir>/{docks,buoys}/<id>`", "§4.2 of the plan names <data dir>/{docks,buoys}/<id>")):
            assert old in plan
            finds(f"a new name in the plan's {where}", stores.compare(plan.replace(old, new, 1), parity, v1, good), says)
        finds("a store the plan no longer names", stores.compare(plan.replace("| `machines.json` |", "| |", 1), parity, v1, good), "§4.3 names data/machines.json, and stores.py")
        finds("a file of the fixture that nothing explains", stores.compare(plan, parity, v1, built("more", writes("data/tides.json", "{}"))), "§4.3 names data/tides.json, and stores.py")
        finds("a name in the plan that could be any file", stores.compare(plan.replace("| `machines.json` |", "| `<data dir>/<name>`, `**/<name>` |", 1), parity, v1, good), "names **/<name>, which could be any file")
        stores.UNNAMED["data/gone.json"] = "no reason"
        finds("an exception for a file that isn't there", stores.compare(plan, parity, v1, good), "stores.py explains data/gone.json")
        del stores.UNNAMED["data/gone.json"]
        stores.UNNAMED["data/{core,gone}.lock"] = "no reason for the second"
        finds("an exception of which one half is gone", stores.compare(plan, parity, v1, good), "stores.py explains data/{core,gone}.lock")
        del stores.UNNAMED["data/{core,gone}.lock"]
        stores.NO_STORE.add("gone.json")
        finds("an exception for a name v1's source doesn't have", stores.compare(plan, parity, v1, good), "stores.py leaves out gone.json")
        stores.NO_STORE.remove("gone.json")
        os.makedirs(f"{out}/source/src/core")
        with open(f"{out}/source/src/core/tides.odin", "w", encoding="utf-8") as f:
            f.write('TIDES_FILE :: "tide-tables.json"\nTIDES_DIR :: "tide-pools"\n')
        finds("a source of which hardly anything was read", stores.compare(plan, parity, f"{out}/source", good), "v1's source gives only 2 names")
        for name in ("tide-tables.json", "tide-pools"):
            finds(f"a new name in v1's source: {name}", stores.compare(plan, parity, f"{out}/source", good), f"v1's source names {name} (src/core/tides.odin:")
        for what, text, says in (("a real-looking host", "https://build7.harbor-prod.net/x", "a host that isn't"), ("a real-looking address", "jane.doe@harbor-prod.net", "an address that isn't"),
                                 ("somebody's home folder", "/Users/jane/notes", "a home folder's path"), ("a network address", "10.0.0.7", "a network address")):
            finds(what, make.check_made_up(built(what.replace(" ", "-").replace("'", ""), writes("home/work/harbor/README.md", text + "\n"))), says)
        finds("a secret without its mark", make.check_secrets(built("unmarked", writes("data/tokens.json", "{}")), secrets), "data/tokens.json is among the secrets, and")
        finds("the mark in another file", make.check_secrets(built("leaked", writes("data/editor.json", whole.SECRET)), secrets), "is in data/editor.json, which isn't")
        wrong_importers(built, finds, nothing)
        wrong_files(built, finds)
        broken.VARIANTS["idle"] = broken.Variant(lambda d, fixture: None, "", "", shows=("machnes",))
        finds("a question to v1 that is misspelled", make.check_unasked("idle"), "idle: v1 is asked nothing under the name machnes")
        finds("an answer that nobody gave", make.check_variant("idle", {"trouble": "", "seen": {}, "expected": {}}), "nothing is asked of v1 or expected of it under the name machnes")
        broken.VARIANTS["idle"] = broken.Variant(lambda d, fixture: None, "", "")
        here = make.check_here(v1, f"{out}/here", ["idle"])
        finds("a variant that is no other than the whole fixture", here, "idle changes nothing")
        finds("a variant that nothing checks", here, "idle: nothing checks it")
        broken.VARIANTS["idle"] = broken.Variant(lambda d, fixture: os.makedirs(f"{fixture}/home/pi-desk"), "", "", here=broken.both_there)
        finds("a second data folder that isn't one", make.check_here(v1, f"{out}/there", ["idle"]), "idle: there aren't two real folders")
        del broken.VARIANTS["idle"]
    if not with_v1:
        print("not planted: the faults that v1 itself must show")
        return bool(missed)

    # and with v1 itself
    r = make.v1_runs(v1, {"whole": {"variants": []}, "cut": {"variants": ["dry_docks-cut"]}, "linked": {"variants": ["machines-linked"]}}, 2, make.quiet)
    nothing("v1 on the whole fixture", make.check_whole(r["whole"]))
    nothing("a broken store", make.check_variant("dry_docks-cut", r["cut"]))
    nothing("an odd store that v1 reads", make.check_variant("machines-linked", r["linked"]))
    if any(x["trouble"] for x in r.values()):
        return 1
    whole_run = r["whole"]
    finds("sessions v1 doesn't show", make.check_whole({**whole_run, "seen": {**whole_run["seen"], "sessions": {}}}), "v1 shows sessions otherwise")
    seen = whole_run["seen"]
    finds("notes of which v1 shows no project and no references", make.check_whole({**whole_run, "seen": {**seen, "notes": {i: {**n, "project": "", "refs": []} for i, n in seen["notes"].items()}}}), "v1 shows notes otherwise")
    finds("one conversation's text in another account", make.check_whole({**whole_run, "seen": {**seen, "transcripts": {**seen["transcripts"], "Paint the hull": seen["transcripts"]["Oil the hinges"]}}}), "v1 shows transcripts otherwise")
    finds("a complaint of v1's", make.check_whole({**whole_run, "log": r["cut"]["log"]}), "v1 says: Dry Docks: dry_docks.json is unreadable")
    finds("a value v1 dropped", make.check_whole({**whole_run, "lost": {"machines.json": ["machines[3].target"]}}), "machines.json: v1 didn't keep machines[3].target")
    finds("a timeline's row that is gone", make.check_whole({**whole_run, "rows_lost": [["atlas", 3]]}), "v1 lost or changed ['atlas', 3]")
    v = broken.VARIANTS
    other = json.loads(json.dumps(r["cut"]))
    other["seen"]["recipes"] = "refused: something else"
    finds("a store that is broken in another way than is said", make.check_variant("dry_docks-cut", other), "dry_docks-cut: v1 shows recipes otherwise than broken.py says")
    v["dry_docks-cut"].sees = None
    finds("a broken store called fine", make.check_variant("dry_docks-cut", r["cut"]), "dry_docks-cut: v1 shows docks otherwise")
    v["machines-linked"].sees = {"machines": lambda g: g}
    finds("a fine store called broken", make.check_variant("machines-linked", r["linked"]), "what broken.py says v1 shows is what it shows of the good file")
    return bool(missed)
