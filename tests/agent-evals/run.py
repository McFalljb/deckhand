#!/usr/bin/env python3
"""Entry point for Deckhand agent evals.

  run.py --self-test
  run.py --judge RECORDS --baseline BASELINE.json --today YYYY-MM-DD
  run.py --table RECORDS --baseline BASELINE.json --today YYYY-MM-DD [--out FILE]
  run.py --verify-table TABLE.md [--records RECORDS --baseline BASELINE.json --today YYYY-MM-DD]
"""
from __future__ import annotations

import argparse
import json
import os
import sys

if sys.version_info < (3, 11):
    sys.exit("run.py needs Python 3.11 or newer")
sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.realpath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import judge
import record
import selftest
import table


def _load_records_source(path: str) -> list[dict]:
    if os.path.isdir(path):
        return record.load_attempts(path)
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    if not isinstance(data, list):
        raise ValueError(f"{path}: expected a JSON list of attempt records")
    return data


def _load_baseline(path: str) -> dict:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    if not isinstance(data, dict):
        raise ValueError(f"{path}: expected a JSON object")
    return data


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="run the full H1 + H2 self-test")
    parser.add_argument("--judge", metavar="RECORDS", help="evaluate attempt records (directory or JSON list)")
    parser.add_argument("--table", metavar="RECORDS", help="generate Markdown support table from attempt records")
    parser.add_argument("--verify-table", metavar="FILE", help="verify a generated Markdown support table")
    parser.add_argument("--records", metavar="RECORDS", help="attempt records used with --verify-table")
    parser.add_argument("--baseline", metavar="FILE", help="frozen baseline JSON file")
    parser.add_argument("--today", metavar="YYYY-MM-DD", help="evaluation date")
    parser.add_argument("--out", metavar="FILE", help="write generated table to FILE")
    args = parser.parse_args(argv)

    if args.self_test:
        return selftest.run_all()

    if args.judge:
        if not args.baseline or not args.today:
            parser.error("--judge requires --baseline and --today")
        recs = _load_records_source(args.judge)
        base = _load_baseline(args.baseline)
        verdict = judge.evaluate(recs, base, today=args.today)
        if verdict.ok:
            print(f"PASS ({verdict.today}): {len(verdict.harnesses)} harness(es)")
            return 0
        for f in verdict.findings:
            print(f"FAIL [{f.measure}] harness={f.harness}: {f.detail}", file=sys.stderr)
        return 1

    if args.table:
        if not args.baseline or not args.today:
            parser.error("--table requires --baseline and --today")
        recs = _load_records_source(args.table)
        base = _load_baseline(args.baseline)
        md, _ = table.generate_table(recs, base, today=args.today)
        if args.out:
            with open(args.out, "w", encoding="utf-8") as f:
                f.write(md)
        else:
            sys.stdout.write(md)
        return 0

    if args.verify_table:
        with open(args.verify_table, encoding="utf-8") as f:
            md = f.read()
        recs = _load_records_source(args.records) if args.records else None
        base = _load_baseline(args.baseline) if args.baseline else None
        ok, why = table.verify_table(md, recs, base, today=args.today)
        if ok:
            print("OK: support table verified")
            return 0
        print(f"FAIL: {why}", file=sys.stderr)
        return 1

    parser.error("choose one of --self-test, --judge, --table, or --verify-table")
    return 2


if __name__ == "__main__":
    sys.exit(main())
