#!/usr/bin/env python3
"""A synthetic v1 data folder for the v2 importer. README.md says what is in it.

  make.py OUT [--root ROOT] [--now SECONDS] [--variant NAME]   writes OUT/data, OUT/home and OUT/expected.json
  make.py OUT --each NAME…                                     the same for each of these, in OUT/NAME
  make.py --list                                               the broken variants, and what each is for
  make.py --check [--only NAME…]                               the fixture against the plan, v1's source and v1 itself
  make.py --self-test                                          --check finds planted faults

ROOT is where the importer will find the files (default OUT): the files hold absolute paths.
v1 is run only through tests/parity, from --v1 DIR (its checkout, with test-hook programs in build/).
Exit: 0 right, 1 something is wrong, 2 v1 could not be run.
"""
import argparse
import fnmatch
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
import reads
import stores
import whole

HERE = os.path.dirname(os.path.realpath(__file__))
PLANS = f"{stores.REPO}/docs/plans"
V1 = os.environ.get("DECKHAND_V1_SOURCE") or f"{os.path.dirname(stores.REPO)}/rust-v1-src"
OURS = ("v1side.py", "whole.py", "broken.py")  # what goes into the sandbox


# ---- building ----

def build(out, root, now, variant=""):
    d = whole.describe(root, now)
    whole.build(d, out)
    if variant:
        broken.VARIANTS[variant].do(d, out)


def merged(value, patch):
    """A merge patch (RFC 7396), without its null."""
    if isinstance(patch, broken.Only):
        return patch.value
    if not isinstance(value, dict) or not isinstance(patch, dict):
        return patch
    return {**value, **{k: merged(value.get(k), x) for k, x in patch.items()}}


def expected(root, now, variant=""):
    """What v2 must have after the import, from the description and never from the files."""
    d = whole.describe(root, now)
    if not variant:
        return {"root": root, "now": now, "expected": whole.expected(d)}
    v = broken.VARIANTS[variant]
    v.truth(d)
    return {"root": root, "now": now, "variant": variant, "change": v.says, "report_names": v.names(d), "v2": v.v2, **({"fingerprint": v.fingerprint} if v.fingerprint else {}),
            "expected": merged(whole.expected(d), v.instead(d))}


def removed(path):
    """rm -r, also of a variant's files without a mode."""
    for p, _, files in os.walk(path):
        for f in files:
            if not os.path.islink(f"{p}/{f}"):
                os.chmod(f"{p}/{f}", 0o600)
    shutil.rmtree(path)


# ---- made up, all of it ----

NOT_OURS = [(re.compile(r"/(?:Users|home)/[a-z][\w.-]*/", re.I), "a home folder's path"), (re.compile(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)*"), "an address"), (re.compile(r"\b(?:https?|ssh|wss?)://([\w.-]+)"), "a host"),
            (re.compile(r"\b\d{1,3}(?:\.\d{1,3}){3}\b"), "a network address")]
FINE = re.compile(r"^127\.0\.0\.1$|(^|[@/.])(example|example\.(com|org)|[\w-]+\.example)$|^/home/(deckhand|work|elsewhere|Applications|\.[\w-]+)/$", re.I)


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

# What v1 says about the whole fixture, as it should.
LOG = ["handover.json not used: bad MAC", 'services.json: entry u/later not used here (kept as it is): unknown key "watch" in service.toml',
       "session holder: workspace.json's held ids are another holder's: not adopted"]
# What isn't in a file any more, or is otherwise, after v1 was asked for one change to each store: what was
# asked for, what ends with a session holder, and the keys no v1 knows. Everything else it kept, so v1 knows our files' form.
LOST = {
    "workspace.json": ["*_v1_does_not_know*", "holder", "*.held", "claude_sessions[0000000b-*].model", "claude_sessions[0000000b-*].used", "settings.chats_dir", "settings.chats_readonly"],  # it runs in a tab; keys of an older v1
    "tokens.json": ["it wasn't JSON*"], "handover.json": ["it wasn't JSON*"], "workspace-ids.json": ["next", *(f"entries[{i}].{k}" for i in (1, 2) for k in ("dev", "ino"))],
    "machine-install/job-a1b2c3/release.json": ["it wasn't JSON*"],  # v1 empties these folders at its start
    "machines.json": ["*.a_key_v1_does_not_know", "machines[1].name"],
    "services.json": ["services[u/lamp].*"], "mod-state.json": ["mods.changed.approved_hash", "mods.word-count.hold"], "setup-templates.json": ["templates[writer].name", "templates[writer].rev"],
    "skill-asset-manifests.json": ["release-notes.updated_ts"], "grants.json": ["grants[1].ended", "grants[1].state"], "antigravity/accounts.json": ["accounts[work].label"],
    "ledger.json": ["next_change_id", "changes[memory].*", "entries[memory:recall/fact.md].*"], "metrics/pending-proposals.json": ["proposals[prop_00000001].*"],
    "metrics/skill-stats.json": ["release-notes.last_used_ts", "release-notes.usage_count", "release-notes.version_uses"],
    "jobs/harbor-report/state.json": ["next_due"], "jobs/off/state.json": ["approved_*"]}


def runs_for(names):
    """{the v1 run: its job}. Variants of one kind of damage to small stores share a run, each with answers of its own.
    One that says nothing of v1's answers is only for check_here."""
    jobs = {}
    for n in names:
        v = broken.VARIANTS[n]
        if v.shows:
            jobs.setdefault(n if v.alone else f"every-store-{n.rpartition('-')[2]}", {"variants": []})["variants"].append(n)
    for job in jobs.values():
        shows = [k for n in job["variants"] for k in broken.VARIANTS[n].shows]
        assert len(shows) == len(set(shows)), f"one answer of v1's would be about two variants: {job}"
    return jobs


def v1_runs(v1, jobs, at_once, say):
    import box
    files = {}
    for f in OURS:
        with open(f"{HERE}/{f}", encoding="utf-8") as h:
            files[f] = h.read()
    try:
        return box.boxed(f"{v1}/build", jobs, files, at_once, say=say)
    except box.Refused as e:
        print(f"v1 could not be run: {e}")
        sys.exit(2)


def unanswered(r, keys):
    """An answer that isn't there on both sides would compare as nothing with nothing."""
    return [f"nothing is asked of v1 or expected of it under the name {k}" for k in sorted(keys) if k not in r["seen"] or k not in r["expected"]]


def otherwise(r, keys):
    return unanswered(r, keys) or [f"v1 shows {k} otherwise:\n    v1:      {json.dumps(r['seen'].get(k), ensure_ascii=False)[:600]}\n    fixture: {json.dumps(r['expected'].get(k), ensure_ascii=False)[:600]}"
            for k in sorted(keys) if r["seen"].get(k) != r["expected"].get(k)]


def check_whole(r):
    """v1 shows everything back, complains about nothing it shouldn't, and keeps what is in each store it is asked to change."""
    if r["trouble"]:
        return [f"v1 on the whole fixture: {r['trouble']}"]
    wrong = otherwise(r, {*r["seen"], *r["expected"]})
    wrong += [f"v1 says: {line}" for line in r["log"] if line not in LOG] + [f"v1 no longer says: {line}" for line in LOG if line not in r["log"]]
    wrong += [f"a change to {k}: {said}" for k, said in r["nudged"].items() if said != "done"]
    wrong += [f"{k}: v1 was asked to change it, and didn't write it" for k in r["nudged"] if k not in r["written"]]
    wrong += [f"{k}: v1 didn't keep {x}" for k, gone in r["lost"].items() for x in gone if not any(fnmatch.fnmatchcase(x, p.replace("[", "[[]")) for p in LOST.get(k, ()))]
    return wrong + [f"memory-timelines.db: v1 lost or changed {row}" for row in r["rows_lost"]]


def check_variant(name, r):
    """A file that v1 reads like a good one is good for v2 too, and one that is called broken is broken for v1."""
    v = broken.VARIANTS[name]
    if r["trouble"]:
        return [f"{name}: {r['trouble']}"]
    if not v.sees or unanswered(r, v.shows):
        return [f"{name}: {w}" for w in otherwise(r, v.shows)]
    wrong, instead = [], {k: see(r["expected"][k]) for k, see in v.sees.items()}
    for k, want in instead.items():
        if not fits(r["seen"].get(k), want):
            wrong.append(f"{name}: v1 shows {k} otherwise than broken.py says:\n    v1:        {json.dumps(r['seen'].get(k), ensure_ascii=False)[:600]}\n    broken.py: {str(want)[:600]}")
    if all(fits(r["expected"][k], want) for k, want in instead.items()):
        wrong.append(f"{name}: what broken.py says v1 shows is what it shows of the good file: v2 must read it too")
    return wrong


def fits(answer, want):
    """want: the answer itself; ... is any, "text…" begins so, a tuple is one of these."""
    if want is ...:
        return True
    if isinstance(want, tuple):
        return any(fits(answer, w) for w in want)
    if isinstance(want, dict):
        return isinstance(answer, dict) and answer.keys() == want.keys() and all(fits(answer[k], w) for k, w in want.items())
    if isinstance(want, list):
        return isinstance(answer, list) and len(answer) == len(want) and all(map(fits, answer, want))
    if isinstance(want, str) and want.endswith("…"):
        return isinstance(answer, str) and answer.startswith(want[:-1])
    return answer == want


# ---- the checks ----

def sources():
    out = []
    for f in ("rust-core-rewrite.md", "rust-core-parity.toml"):
        with open(f"{PLANS}/{f}", encoding="utf-8") as h:
            out.append(h.read())
    return out


def tree(top):
    out = {}
    for p, dirs, files in os.walk(top):
        for f in files + dirs:
            path = f"{p}/{f}"
            st, link = os.lstat(path), os.path.islink(path)
            body = os.readlink(path) if link else ""
            if not link and os.path.isfile(path):
                if st.st_mode & 0o400:
                    with open(path, "rb") as h:
                        body = h.read()
            out[os.path.relpath(path, top)] = (st.st_mode, body)
    return out


def check_secrets(out, secrets):
    """The mark is in every file whose bytes must stay out of a backup, and in no other: so a test can look for it."""
    found = []
    for p, _, files in os.walk(out):
        for f in files:
            if not os.path.islink(f"{p}/{f}"):
                with open(f"{p}/{f}", "rb") as h:
                    if whole.SECRET.encode() in h.read():
                        found.append(os.path.relpath(f"{p}/{f}", out))
    return [f"{f} is among the secrets, and {whole.SECRET} isn't in it" for f in secrets if f not in found] + [f"{whole.SECRET} is in {f}, which isn't among the secrets" for f in found if f not in secrets]


def check_unasked(name):
    v, known = broken.VARIANTS[name], whole.shown(whole.describe("$ROOT", whole.NOW))
    return [f"{name}: v1 is asked nothing under the name {k}" for k in v.shows if k not in known] + (
        [] if v.shows or v.here else [f"{name}: nothing checks it: say what v1 shows (shows, sees), or give it a check of its own (here)"])


def check_here(v1, out, names):
    """What needs no v1 to run: the names, the content, the same bytes twice, and that each of these variants can be
    made, is otherwise, and is checked by something."""
    for name in "ab":
        build(f"{out}/{name}", "$ROOT", whole.NOW)
    wrong = stores.compare(*sources(), v1, f"{out}/a") + check_made_up(f"{out}/a") + check_secrets(f"{out}/a", whole.describe("$ROOT", whole.NOW)["secrets"])
    wrong += reads.differences(f"{out}/a", "$ROOT", expected("$ROOT", whole.NOW)["expected"])
    a, b = tree(f"{out}/a"), tree(f"{out}/b")
    wrong += [f"two builds differ in {k}" for k in sorted({*a, *b}) if a.get(k) != b.get(k)]
    for n in names:
        build(f"{out}/v", "$ROOT", whole.NOW, n)
        v, now = broken.VARIANTS[n], tree(f"{out}/v")
        if now == a:
            wrong.append(f"{n} changes nothing")
        if v.fingerprint and n.startswith("timelines") and (now["data/memory-timelines.db"] == a["data/memory-timelines.db"]) != (v.fingerprint == "changed"):
            wrong.append(f"{n}: the file itself must be the same when only its rows change, and another when only its bytes do")
        want = json.loads(json.dumps(expected("$ROOT", whole.NOW, n)["expected"]))
        own = v.here(whole.describe("$ROOT", whole.NOW), f"{out}/v") if v.here else []
        wrong += check_unasked(n) + [f"{n}: {w}" for w in own + reads.differences(f"{out}/v", "$ROOT", want)]
        removed(f"{out}/v")
    return wrong


def check(a):
    names = a.only or list(broken.VARIANTS)
    with tempfile.TemporaryDirectory(prefix="deckhand-import-v1-") as out:
        wrong = check_here(a.v1, out, names)
    jobs = {} if a.no_v1 else {**({} if a.only else {"whole": {"variants": []}}), **runs_for(names)}
    r = v1_runs(a.v1, jobs, a.jobs, print if a.verbose else quiet) if jobs else {}
    if "whole" in jobs:
        wrong += check_whole(r["whole"])
    for run, job in jobs.items():
        for n in job["variants"]:
            wrong += check_variant(n, r[run])
    for w in wrong:
        print(f"WRONG {w}")
    on_v1 = sum(len(job["variants"]) for job in jobs.values())
    print(f"{on_v1} variants on v1 in {len(jobs)} runs, {len(names) - on_v1} {'NOT CHECKED WITH IT' if a.no_v1 else 'checked without it'}; {len(wrong)} wrong")
    return bool(wrong)


def quiet(*_):
    pass


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("out", nargs="?")
    p.add_argument("--root")
    p.add_argument("--now", type=int, default=whole.NOW)
    p.add_argument("--variant", default="", choices=["", *broken.VARIANTS], metavar="NAME")
    p.add_argument("--each", nargs="+", default=[], choices=[*broken.VARIANTS], metavar="NAME")
    for flag in ("--list", "--check", "--self-test"):
        p.add_argument(flag, action="store_true")
    p.add_argument("--only", nargs="+", default=[], choices=[*broken.VARIANTS], metavar="NAME")
    p.add_argument("--v1", default=V1, metavar="DIR")
    p.add_argument("--no-v1", action="store_true", help="only what starts no v1 program: v1's source is enough, on any system")
    p.add_argument("--jobs", type=int, default=3, help="this many v1 at once")
    p.add_argument("-v", "--verbose", action="store_true")
    a = p.parse_args()
    if a.list:
        for n, v in broken.VARIANTS.items():
            print(f"{n}: {v.says}\n    v2: {v.v2}")
    elif a.check:
        return check(a)
    elif a.self_test:
        import selftest
        return selftest.main(a.v1, not a.no_v1)
    elif a.out:
        if a.each and (a.root or a.variant):
            p.error("--each goes with neither --root nor --variant")
        for name in a.each or [None]:
            out, variant = (os.path.abspath(a.out), a.variant) if name is None else (os.path.abspath(f"{a.out}/{name}"), name)
            if os.path.exists(f"{out}/data") or os.path.exists(f"{out}/home"):
                p.error(f"{out} already has a fixture")
            os.makedirs(out, exist_ok=True)
            build(out, a.root or out, a.now, variant)
            with open(f"{out}/expected.json", "w", encoding="utf-8") as f:
                json.dump(expected(a.root or out, a.now, variant), f, indent=1, ensure_ascii=False)
    else:
        p.print_usage()
        return 1


if __name__ == "__main__":
    sys.exit(main())
