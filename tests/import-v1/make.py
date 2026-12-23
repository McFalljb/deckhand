#!/usr/bin/env python3
"""A synthetic v1 data folder for the v2 importer. README.md says what is in it.

  make.py OUT [--root ROOT] [--now SECONDS] [--variant NAME]   writes OUT/data, OUT/home and OUT/expected.json
  make.py --list                                               the broken variants, and what each is for
  make.py --check [--only NAME…]                               the fixture against the plan, v1's source and v1 itself
  make.py --self-test                                          --check finds planted faults
  make.py --write                                              writes expected.json again, from the description
  make.py --observe [--only NAME…]                             writes observed.json again, from what v1 does now: read the diff

ROOT is where the importer will find the files (default OUT): the files hold absolute paths.
v1 is run only through tests/parity, from --v1 DIR (its checkout, with test-hook programs in build/).
Exit: 0 right, 1 something is wrong, 2 v1 could not be run.
"""
import argparse
import datetime
import glob
import json
import os
import re
import shutil
import sys
import tempfile

if sys.version_info < (3, 11):
    sys.exit("make.py needs Python 3.11 or newer")
sys.dont_write_bytecode = True

import broken
import stores
import whole

HERE = os.path.dirname(os.path.realpath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
PLAN = f"{REPO}/docs/plans/rust-core-rewrite.md"
V1 = os.environ.get("DECKHAND_V1_SOURCE") or f"{os.path.dirname(REPO)}/rust-v1-src"
OURS = ("v1side.py", "whole.py", "broken.py")  # what goes into the sandbox


# ---- building ----

def build(out, root, now, variant=""):
    d = whole.describe(root, now)
    whole.build(d, out)
    if variant:
        broken.VARIANTS[variant].do(d, out)
    return d


def expected_text():
    """expected.json: the description's counts and names, and for each variant what v2 must have instead: a merge
    patch (RFC 7396, null: not there), where "unreadable" stands for a value that can't be known and is reported."""
    d = whole.describe("$ROOT", whole.NOW)
    return json.dumps({"now": whole.NOW, "whole": whole.expected(d),
                       "variants": {n: {"change": v.says, "v2": v.v2, "files": [f.replace("LAST", "<its last run>") for f in v.files], "instead": v.instead(d) if callable(v.instead) else v.instead}
                                    for n, v in broken.VARIANTS.items()}}, indent=1, ensure_ascii=False) + "\n"


def opened(path):
    """Everything under it can be read and removed again."""
    for p, dirs, files in os.walk(path):
        for f in files:
            if not os.path.islink(f"{p}/{f}"):
                os.chmod(f"{p}/{f}", 0o600)


# ---- the plan and v1's source ----

def section(plan, start, end):
    return plan[plan.index(start):plan.index(end)]


def plan_names(plan):
    """What §4.3's table names, in its first column."""
    names = []
    for line in section(plan, "### 4.3 ", "### 4.4 ").splitlines():
        if line.startswith("| ") and not line.startswith("| v1 store"):
            cell = line.split(" | ")[0]
            names += re.findall(r"`([^`]+)`", cell)
            if "Antigravity's seen and model caches" in cell:
                names.append("Antigravity's seen and model caches")
    return names


def place_rows(plan):
    return [line.split(" | ")[0][2:].strip() for line in section(plan, "### 4.2 ", "### 4.3 ").splitlines() if line.startswith("| ") and not line.startswith("| Content")]


NAME = re.compile(r"(?:^|/)([\w.%-]+\.(?:json|jsonl|db|tsv|txt|lock|log|djr|key|token|toml|salt|sock|refused|grant|snap|last|out|err|bak|plist))$")


def source_names(v1):
    """{file name: where} for every literal in v1's core and holder that ends like a file of its own."""
    out = {}
    for f in sorted(glob.glob(f"{v1}/src/core/*.odin") + glob.glob(f"{v1}/src/holder/*.odin")):
        if f.endswith("_test.odin"):
            continue
        with open(f, encoding="utf-8") as h:
            for n, line in enumerate(h, 1):
                for text in re.findall(r'"((?:[^"\\]|\\.)*)"', re.sub(r"(^|\s)//.*", "", line)):
                    if m := NAME.search(text):
                        if "%" not in m[1]:
                            out.setdefault(m[1], f"{os.path.relpath(f, v1)}:{n}")
    return out


def check_names(plan, v1, out):
    """Every store the plan names is in the fixture with something in it, and every name v1 uses is known here."""
    wrong = []
    for name in plan_names(plan):
        if name not in stores.IMPORTED:
            wrong.append(f"§4.3 names {name}, and stores.py doesn't say where the fixture has it")
    for row in place_rows(plan):
        if row not in stores.IN_PLACE:
            wrong.append(f"§4.2 has the row {row!r}, and stores.py doesn't say where the fixture has it")
    for name, places in [(k, v[0]) for k, v in stores.IMPORTED.items()] + list(stores.IN_PLACE.items()):
        for pattern in places:
            found = [p for p in glob.glob(f"{glob.escape(out)}/{pattern}", recursive=True, include_hidden=True) if os.path.isfile(p)]
            if not any(os.path.getsize(p) for p in found):
                wrong.append(f"{name}: the fixture has no {pattern}, or an empty one")
    known = {os.path.basename(k) for k in [*stores.IMPORTED, *stores.UNNAMED]} | stores.OTHERS | set(stores.INSIDE) | {
        os.path.basename(p) for v in stores.IMPORTED.values() for p in v[0]}
    for name, where in source_names(v1).items():
        if name not in known:
            wrong.append(f"v1 uses the name {name} ({where}), and stores.py doesn't know it")
    return wrong


# ---- made up, all of it ----

NOT_OURS = [(re.compile(r"/(?:Users|home)/[a-z][\w.-]*/", re.I), "a home folder's path"), (re.compile(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)*"), "an address"), (re.compile(r"\b(?:https?|ssh|wss?)://([\w.-]+)"), "a host"),
            (re.compile(r"\b\d{1,3}(?:\.\d{1,3}){3}\b"), "a network address")]
FINE = re.compile(r"^127\.0\.0\.1$|(^|[@/.])(example|example\.(com|org)|[\w-]+\.example)$|^/home/(deckhand|work|elsewhere|moved|Applications|bin|Notes|Chats|MyChats|\.[\w-]+)/$", re.I)


def check_made_up(out):
    """Nothing in the files looks like somebody's: addresses and hosts only under the reserved example names."""
    wrong = []
    for p, _, files in os.walk(out):
        for f in files:
            path = f"{p}/{f}"
            if os.path.islink(path):
                continue
            with open(path, "rb") as h:
                text = h.read().decode("utf-8", "replace").replace(out, "")
            for pattern, what in NOT_OURS:
                for m in pattern.finditer(text):
                    if not FINE.search(m[1] if m.groups() else m[0]):
                        wrong.append(f"{os.path.relpath(path, out)}: {what} that isn't on the list of made-up ones: {m[0]}")
    return wrong


# ---- v1 itself ----

# what v1 says about the whole fixture, as it should
LOG = ["handover.json not used: bad MAC", 'services.json: entry u/later not used here (kept as it is): unknown key "watch" in service.toml',
       "session holder: workspace.json's held ids are another holder's: not adopted"]


def plain(value, now):
    """Times as hours from now, so that two runs say the same."""
    def hours(t):
        return f"now{round((t - now) / 3600):+d}h"
    text = json.dumps(value, ensure_ascii=False, sort_keys=True)
    text = re.sub(r"\b\d{8}T\d{6}Z\b", lambda m: hours(datetime.datetime.strptime(m[0] + "+0000", "%Y%m%dT%H%M%SZ%z").timestamp()), text)
    text = re.sub(r'(?<=: )1[789]\d{8}\b', lambda m: f'"{hours(int(m[0]))}"', text)
    text = re.sub(r"-[0-9a-f]{15,16}-(\d)\.djr", r"-TIME-\1.djr", text)
    return json.loads(re.sub(r"\b1[789]\d{8}\b", lambda m: hours(int(m[0])), text))


def runs_for(names):
    """{the v1 run: its job}. Variants of one kind of damage to small stores share a run."""
    jobs = {}
    for n in names:
        v = broken.VARIANTS[n]
        if not v.real_root:
            continue
        run = n if v.alone else f"every-store-{n.rpartition('-')[2]}"
        jobs.setdefault(run, {"variants": [], "nudge": v.nudge, "floor": n == "later-window"})["variants"].append(n)
    return jobs


def v1_runs(v1, jobs, at_once, say):
    import box
    files = {}
    for f in OURS:
        with open(f"{HERE}/{f}", encoding="utf-8") as h:
            files[f] = h.read()
    for f in glob.glob(f"{HERE}/older/*.json"):
        with open(f, encoding="utf-8") as h:
            files[f"older/{os.path.basename(f)}"] = h.read()
    try:
        return box.boxed(f"{v1}/build", jobs, files, at_once, say=say)
    except box.Refused as e:
        print(f"v1 could not be run: {e}")
        sys.exit(2)


def told(name, r):
    """What one variant's run showed: only what differs from the whole fixture."""
    v = broken.VARIANTS[name]
    if name == "later-window":
        return {"refused": r["trouble"]}
    if r["trouble"]:
        return {"trouble": r["trouble"][-600:]}
    out = {"shows": {k: r["seen"].get(k) for k in v.shows if r["seen"].get(k) != r["expected"].get(k)}}
    # the others in a shared run have their own say; alone, nothing else may change unseen
    if v.alone and (more := sorted(k for k in r["seen"] if k not in v.shows and r["seen"][k] != r["expected"].get(k))):
        out["also_differs"] = more
    last = next((j["runs"][0] for i, j in r["expected"]["jobs"].items() if i == "harbor-report"), "")
    if v.files:
        files = [f.replace("LAST", last) for f in v.files]
        out["file"] = {f0: r["files"].get(f, "left as it is") for f0, f in zip(v.files, files)}
        base = {f: re.escape(f) for f in files}
        aside = [a for a in r["aside"] if any(re.match(b + r"\.", a) for b in base.values())]
        if aside:
            out["aside"] = aside
        said = {f: r["nudged"][f] for f in files if f in r.get("nudged", {})}
        if said:
            out["after_a_change"] = said
        words = {os.path.basename(f) for f in files} if name.split("-")[0] != "jobs" else {f"/{f.split('/')[1]}/" for f in files}
        logs = [line for line in r["log"] if any(w in line for w in words)]
    else:
        logs = r["log"]
    out["log"] = [line for line in logs if line not in LOG]
    if broken.DB in v.files and not r["rows"] and not v.nudge:
        out["rows"] = "changed"
    return plain(out, r["now"])


def check_whole(r, kept):
    """The whole fixture: v1 complains about nothing it shouldn't, shows everything back, and changes no other file."""
    if r["trouble"]:
        return [f"v1 on the whole fixture: {r['trouble']}"]
    wrong = [f"v1 shows {k} otherwise:\n    v1:      {json.dumps(r['seen'].get(k), ensure_ascii=False)[:600]}\n    fixture: {json.dumps(r['expected'].get(k), ensure_ascii=False)[:600]}"
             for k in sorted({*r["seen"], *r["expected"]}) if r["seen"].get(k) != r["expected"].get(k)]
    wrong += [f"v1 says: {line}" for line in r["log"] if line not in LOG] + [f"v1 no longer says: {line}" for line in LOG if line not in r["log"]]
    wrong += [] if r["rows"] else ["memory-timelines.db: its rows changed though nothing was asked of it"]
    return wrong + same(kept, {"files": r["files"], "lost": r["lost"]}, r["now"], "whole")


def check_nudged(r, kept):
    if r["trouble"]:
        return [f"v1 while each store is changed: {r['trouble']}"]
    wrong = [f"a change to {k}: {v}" for k, v in r["nudged"].items() if v != "done"]
    wrong += [f"{k}: v1 was asked to change it, and didn't write it" for k in r["nudged"] if r["files"].get(k) != "rewritten"]
    return wrong + same(kept, {"files": r["files"], "lost": r["lost"]}, r["now"], "one change to each store")


def same(kept, now_is, now, what):
    return changed(what, plain(now_is, now), kept)


def observe(v1, only, at_once, say):
    names = [n for n in broken.VARIANTS if not only or n in only]
    jobs = {**({} if only else {"whole": {"variants": []}, "nudged": {"variants": [], "nudge": True}}), **runs_for(names)}
    r = v1_runs(v1, jobs, at_once, say)
    out = {"whole": r.get("whole"), "nudged": r.get("nudged"), "variants": {}}
    for run, job in jobs.items():
        for n in job["variants"]:
            out["variants"][n] = told(n, r[run])
    return out


def load(name):
    with open(f"{HERE}/{name}", encoding="utf-8") as f:
        return json.load(f)


def shape(o):
    """observed.json from observe()."""
    return {"about": "What v1 did with the fixture and with each variant (make.py --observe). Times are hours from the fixture's now. Only what differs from the whole fixture is here.",
            **{k: plain({"files": o[k]["files"], "lost": o[k]["lost"]}, o[k]["now"]) for k in ("whole", "nudged")}, "variants": {n: o["variants"][n] for n in broken.VARIANTS if n in o["variants"]}}


# ---- the checks ----

def check_expected(text):
    return [] if text == expected_text() else ["expected.json isn't what the description says: make.py --write, and read the diff"]


def changed(name, now_is, kept):
    return [] if kept == now_is else [f"{name}: v1 does something else than observed.json says:\n    now:  {json.dumps(now_is, ensure_ascii=False)[:1200]}\n    then: {json.dumps(kept, ensure_ascii=False)[:1200]}"]


def check_here(v1, plan, out):
    """What needs no v1: the names, the content, expected.json, the same bytes twice, and every variant can be made."""
    build(f"{out}/a", "$ROOT", whole.NOW)
    build(f"{out}/b", "$ROOT", whole.NOW)
    wrong = check_names(plan, v1, f"{out}/a") + check_made_up(f"{out}/a") + check_made_up(f"{HERE}/older")
    a, b = whole_tree(f"{out}/a"), whole_tree(f"{out}/b")
    wrong += [f"two builds differ in {k}" for k in sorted({*a, *b}) if a.get(k) != b.get(k)]
    with open(f"{HERE}/expected.json", encoding="utf-8") as f:
        wrong += check_expected(f.read())
    seen = load("observed.json")["variants"]
    for n, v in broken.VARIANTS.items():
        at = f"{out}/v"
        build(at, "$ROOT", whole.NOW, n)
        if n != "later-window" and whole_tree(at) == a:
            wrong.append(f"{n} changes nothing")
        opened(at)
        shutil.rmtree(at)
        if v.real_root and (n not in seen or "trouble" in seen[n]):
            wrong.append(f"{n}: observed.json doesn't say what v1 does")
    return wrong


def whole_tree(top):
    out = {}
    for p, dirs, files in os.walk(top):
        for f in files + dirs:
            path = f"{p}/{f}"
            st = os.lstat(path)
            if os.path.islink(path):
                out[os.path.relpath(path, top)] = os.readlink(path)
            elif os.path.isdir(path):
                out[os.path.relpath(path, top)] = st.st_mode
            elif not st.st_mode & 0o400:
                out[os.path.relpath(path, top)] = ("locked", st.st_size)
            else:
                with open(path, "rb") as h:
                    out[os.path.relpath(path, top)] = (st.st_mode, h.read())
    return out


def check(a):
    with open(PLAN, encoding="utf-8") as f:
        plan = f.read()
    with tempfile.TemporaryDirectory(prefix="deckhand-import-v1-") as out:
        wrong = check_here(a.v1, plan, out) if not a.only else []
    kept = load("observed.json")
    o = observe(a.v1, a.only, a.jobs, print if a.verbose else quiet)
    if not a.only:
        wrong += check_whole(o["whole"], kept["whole"]) + check_nudged(o["nudged"], kept["nudged"])
    for n, now_is in o["variants"].items():
        wrong += changed(n, now_is, kept["variants"].get(n))
    for w in wrong:
        print(f"WRONG {w}")
    how = {}
    for name, (_, proof, _) in stores.IMPORTED.items():
        how.setdefault(proof, []).append(name)
    print(f"{len(stores.IMPORTED)} names of §4.3: " + ", ".join(f"{len(v)} {k}" for k, v in how.items()) + f"; {len(o['variants'])} variants run on v1; {len(wrong)} wrong")
    return bool(wrong)


def quiet(*_):
    pass


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("out", nargs="?")
    p.add_argument("--root")
    p.add_argument("--now", type=int, default=whole.NOW)
    p.add_argument("--variant", default="", choices=["", *broken.VARIANTS], metavar="NAME")
    for flag in ("--list", "--check", "--self-test", "--write", "--observe"):
        p.add_argument(flag, action="store_true")
    p.add_argument("--only", nargs="+", default=[], choices=[*broken.VARIANTS], metavar="NAME")
    p.add_argument("--v1", default=V1, metavar="DIR")
    p.add_argument("--jobs", type=int, default=3, help="this many v1 at once")
    p.add_argument("-v", "--verbose", action="store_true")
    a = p.parse_args()
    if a.list:
        for n, v in broken.VARIANTS.items():
            print(f"{n}: {v.says}\n    v2: {v.v2}")
    elif a.write:
        with open(f"{HERE}/expected.json", "w", encoding="utf-8") as f:
            f.write(expected_text())
    elif a.observe:
        o = observe(a.v1, a.only, a.jobs, print if a.verbose else quiet)
        if a.only:
            o = {**load("observed.json"), "variants": {**load("observed.json")["variants"], **o["variants"]}}
        else:
            o = shape(o)
        with open(f"{HERE}/observed.json", "w", encoding="utf-8") as f:
            f.write(json.dumps(o, indent=1, ensure_ascii=False) + "\n")
    elif a.check:
        return check(a)
    elif a.self_test:
        import selftest
        return selftest.main(a.v1)
    elif a.out:
        out = os.path.abspath(a.out)
        if os.path.exists(f"{out}/data") or os.path.exists(f"{out}/home"):
            p.error(f"{out} already has a fixture")
        os.makedirs(out, exist_ok=True)
        d = build(out, a.root or out, a.now, a.variant)
        text = json.loads(expected_text())
        v = text["variants"].get(a.variant)
        with open(f"{out}/expected.json", "w", encoding="utf-8") as f:
            json.dump({"root": d["root"], "now": a.now, "whole": whole.expected(d), "variant": {**v, "instead": json.loads(json.dumps(v["instead"]).replace("$ROOT", d["root"]))} if v else None}, f, indent=1, ensure_ascii=False)
    else:
        p.print_usage()
        return 1


if __name__ == "__main__":
    sys.exit(main())
