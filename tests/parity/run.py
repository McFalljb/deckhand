#!/usr/bin/env python3
"""The parity runner: one scenario, two cores. README.md says how to write one.

  run.py --core v1 [--v1-build DIR] (--case NAME… | --all) [--runs N] [--jobs N] [-v [--raw]] [--record]
  run.py --list | --digest NAME | --self-test [--v1-build DIR]

DIR holds v1's programs with test hooks (tests/parity/build-v1.sh); default: $DECKHAND_V1_BUILD.
--record writes v1-passes.json: a scenario whose every run passed here, now; one that failed loses its pass.
Exit: 0 all passed, 1 something failed, 2 refused or a bad scenario, 3 v2 (not built yet).
"""
import argparse
import datetime
import json
import os
import sys

if sys.version_info < (3, 11):
    sys.exit("run.py needs Python 3.11 or newer")
sys.dont_write_bytecode = True

import scenario
import v2
from isolation import HERE, Refused
from runs import outer, passed

PASSES = f"{HERE}/v1-passes.json"


def passes():
    if not os.path.exists(PASSES):
        return {"scenarios": {}}
    with open(PASSES) as f:
        return json.load(f)


def record(scenarios, runs, ran):
    """Writes down what passed, by the digest of the copy that ran. One that failed loses the pass it had."""
    kept = passes()["scenarios"]
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    for sc in scenarios:
        kept.pop(sc.name, None)
        if passed(sc.name, runs):
            kept[sc.name] = {"digest": next(r["digest"] for r in runs if r["name"] == sc.name), "v1_commit": ran["commit"], "core_sha256": ran["deckhand-core-serve"], "at": now}
    with open(PASSES + ".new", "w") as f:
        json.dump({"scenarios": {n: kept[n] for n in sorted(kept) if n in scenario.names()}}, f, indent=1)
        f.write("\n")
    os.replace(PASSES + ".new", PASSES)
    print(f"recorded in {os.path.relpath(PASSES)}")


def for_v1(chosen, named, recording):
    """Those that run on v1. One that is changed by plan never does: Refused when it was named, or
    when passes are to be recorded; else (--all) left out, and said."""
    planned = [sc.name for sc in chosen if sc.planned]
    if planned and (named or recording):
        raise Refused(f"{', '.join(planned)}: changed by plan, so it never runs on v1 and has no v1 pass to record")
    if planned:
        print(f"not for v1 (changed by plan): {', '.join(planned)}")
    return [sc for sc in chosen if not sc.planned]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--core", choices=("v1", "v2"), default="v1")
    p.add_argument("--v1-build", default=os.environ.get("DECKHAND_V1_BUILD", ""))
    p.add_argument("--case", action="append", default=[], metavar="NAME")
    p.add_argument("--all", action="store_true")
    p.add_argument("--list", action="store_true")
    p.add_argument("--digest", metavar="NAME")
    p.add_argument("--record", action="store_true")
    p.add_argument("--self-test", action="store_true")
    p.add_argument("--runs", type=int, default=1, help="each scenario this many times")
    p.add_argument("--jobs", type=int, default=3, help="this many at once (at most 4 on the machine)")
    p.add_argument("-v", "--verbose", action="store_true", help="show every raw observation, cut to 600 characters")
    p.add_argument("--raw", action="store_true", help="with -v: whole")
    a = p.parse_args()
    try:
        if a.digest:
            print(scenario.load(a.digest).digest())
            return 0
        if a.list:
            known = passes()["scenarios"]
            for n in scenario.names():
                sc = scenario.load(n)
                mark = "planned" if sc.planned else "v1 passed" if known.get(n, {}).get("digest") == sc.digest() else "stale" if n in known else "no v1 pass"
                print(f"{n:32} {mark:10} {sc.raw['domain']}: {sc.raw['title']}")
            return 0
        if a.self_test:
            import selftest
            return selftest.main(a.v1_build, max(1, min(a.jobs, 4)))
        if not a.case and not a.all:
            p.error("say which: --case NAME, --all, --list, --digest NAME or --self-test")
        chosen = [scenario.load(n) for n in (scenario.names() if a.all else a.case)]
        if a.core == "v2":
            if a.record:
                raise Refused("--record is for v1 passes")
            print(v2.NOT_YET)
            return 3
        chosen = for_v1(chosen, named=bool(a.case), recording=a.record)
        jobs = [{"name": sc.name, "raw": sc.raw, "verbose": a.verbose} for sc in chosen for _ in range(max(1, a.runs))]
        runs, ran = outer(a.v1_build, jobs, max(1, min(a.jobs, 4)), raw=a.raw)
        bad = [r for r in runs if not r["ok"]]
        for r in bad:
            print(f"logs of {r['name']}: {os.path.relpath(r['logs'])}/")
        print(f"{len(runs) - len(bad)} of {len(runs)} passed on v1")
        if a.record:
            record(chosen, runs, ran)
        return 1 if bad else 0
    except (Refused, scenario.Bad) as e:
        print(f"run.py: {e}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print("run.py: stopped", file=sys.stderr)
        return 130


if __name__ == "__main__":
    sys.exit(main())
