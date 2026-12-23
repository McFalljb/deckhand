#!/usr/bin/env python3
"""A synthetic v1 data folder for the v2 importer. README.md says what is in it.

  make.py OUT [--root ROOT] [--now SECONDS] [--variant NAME]   writes OUT/data, OUT/home and OUT/expected.json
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
    if not isinstance(value, dict) or not isinstance(patch, dict):
        return patch
    return {**value, **{k: merged(value.get(k), x) for k, x in patch.items()}}


def expected(root, now, variant=""):
    """What v2 must have after the import: counts and names, from the description and never from the files."""
    d = whole.describe(root, now)
    if not variant:
        return {"root": root, "now": now, "expected": whole.expected(d)}
    v = broken.VARIANTS[variant]
    v.truth(d)
    return {"root": root, "now": now, "variant": variant, "change": v.says, "report_names": v.file(d), "v2": v.v2, "expected": merged(whole.expected(d), v.instead(d))}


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
    "tokens.json": ["it wasn't JSON*"], "handover.json": ["it wasn't JSON*"], "workspace-ids.json": ["next"],
    "machine-install/job-a1b2c3/release.json": ["it wasn't JSON*"],  # v1 empties these folders at its start
    "machines.json": ["*.a_key_v1_does_not_know", "machines[1].name", "machines[1].via"],
    "services.json": ["services[u/lamp].*"], "mod-state.json": ["mods.changed.approved_hash", "mods.word-count.hold"], "setup-templates.json": ["templates[writer].name", "templates[writer].rev"],
    "skill-asset-manifests.json": ["release-notes.updated_ts"], "grants.json": ["grants[1].ended", "grants[1].state"], "antigravity/accounts.json": ["accounts[work].label"],
    "ledger.json": ["next_change_id", "changes[memory].*", "entries[memory:recall/fact.md].*"], "metrics/pending-proposals.json": ["proposals[prop_00000001].*"],
    "metrics/skill-stats.json": ["release-notes.last_used_ts", "release-notes.usage_count", "release-notes.version_uses"],
    "jobs/harbor-report/state.json": ["next_due"], "jobs/off/state.json": ["approved_*"]}


def runs_for(names):
    """{the v1 run: its job}. Variants of one kind of damage to small stores share a run, each with answers of its own."""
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


def otherwise(r, keys):
    return [f"v1 shows {k} otherwise:\n    v1:      {json.dumps(r['seen'].get(k), ensure_ascii=False)[:600]}\n    fixture: {json.dumps(r['expected'].get(k), ensure_ascii=False)[:600]}"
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
    other = otherwise(r, v.shows)
    if v.v1_reads:
        return [f"{name}: {w}" for w in other]
    return [] if other else [f"{name}: v1 reads it like any other, so v2 must too"]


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


def check_here(v1, out):
    """What needs no v1 to run: the names, the content, the same bytes twice, and that every variant can be made and is
    expected to be otherwise, or says why not. (faults, the fixture's files that no table of the plan names)."""
    for name in "ab":
        build(f"{out}/{name}", "$ROOT", whole.NOW)
    wrong, unnamed = stores.compare(*sources(), v1, f"{out}/a")
    wrong += check_made_up(f"{out}/a")
    a, b = tree(f"{out}/a"), tree(f"{out}/b")
    wrong += [f"two builds differ in {k}" for k in sorted({*a, *b}) if a.get(k) != b.get(k)]
    files = stores.fixture_files(f"{out}/a")
    wrong += [f"credentials name {f}, and the fixture has none there" for f in expected("$ROOT", whole.NOW)["expected"]["credentials"] if f not in files]
    for n in broken.VARIANTS:
        build(f"{out}/v", "$ROOT", whole.NOW, n)
        if tree(f"{out}/v") == a:
            wrong.append(f"{n} changes nothing")
        removed(f"{out}/v")
        expected("$ROOT", whole.NOW, n)
    return wrong, unnamed


def check(a):
    wrong, unnamed = [], []
    if not a.only:
        with tempfile.TemporaryDirectory(prefix="deckhand-import-v1-") as out:
            wrong, unnamed = check_here(a.v1, out)
    jobs = {**({} if a.only else {"whole": {"variants": []}}), **runs_for(a.only or broken.VARIANTS)}
    r = v1_runs(a.v1, jobs, a.jobs, print if a.verbose else quiet)
    if not a.only:
        wrong += check_whole(r["whole"])
    for run, job in jobs.items():
        for n in job["variants"]:
            wrong += check_variant(n, r[run])
    for w in wrong:
        print(f"WRONG {w}")
    if unnamed:
        groups = {}
        for f in unnamed:
            groups.setdefault("/".join(f.split("/")[:2]) + ("/…/" if f.count("/") > 2 else "/" if f.count("/") > 1 else ""), []).append(os.path.basename(f))
        print(f"no table of §4.1 to §4.3 names these {len(unnamed)} files of v1's (nothing is wrong with the fixture):")
        print("".join(f"    {g}{'' if len(names) == 1 and not g.endswith('/') else ' '.join(sorted(set(names)))}\n" for g, names in groups.items()), end="")
    print(f"{sum(len(job['variants']) for job in jobs.values())} variants on v1 in {len(jobs)} runs; {len(wrong)} wrong")
    return bool(wrong)


def quiet(*_):
    pass


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("out", nargs="?")
    p.add_argument("--root")
    p.add_argument("--now", type=int, default=whole.NOW)
    p.add_argument("--variant", default="", choices=["", *broken.VARIANTS], metavar="NAME")
    for flag in ("--list", "--check", "--self-test"):
        p.add_argument(flag, action="store_true")
    p.add_argument("--only", nargs="+", default=[], choices=[*broken.VARIANTS], metavar="NAME")
    p.add_argument("--v1", default=V1, metavar="DIR")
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
        return selftest.main(a.v1)
    elif a.out:
        out = os.path.abspath(a.out)
        if os.path.exists(f"{out}/data") or os.path.exists(f"{out}/home"):
            p.error(f"{out} already has a fixture")
        os.makedirs(out, exist_ok=True)
        build(out, a.root or out, a.now, a.variant)
        with open(f"{out}/expected.json", "w", encoding="utf-8") as f:
            json.dump(expected(a.root or out, a.now, a.variant), f, indent=1, ensure_ascii=False)
    else:
        p.print_usage()
        return 1


if __name__ == "__main__":
    sys.exit(main())
