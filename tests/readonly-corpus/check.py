#!/usr/bin/env python3
"""Checks the corpus of read-only agents' shell commands (rows.json; README.md says what is in it).

  check.py [--v1 DIR] [--only ID…]   the rows, the names in them, their syntax, v1's own answers, and what they write
  check.py --self-test               the check finds planted faults

A row is run in a throwaway repository only: as v1 confines it, and once as a control that may write in that
folder. Rows for another machine, or that would ask something of this one, are never run.
DIR is v1's source (its integrations/pi/lib is read, nothing is written there).
Exit: 0 right, 1 something is wrong, 2 commands can't be confined here.
"""
import argparse
import collections
import concurrent.futures
import copy
import glob
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time

if sys.version_info < (3, 11):
    sys.exit("check.py needs Python 3.11 or newer")
sys.dont_write_bytecode = True

from world import NEVER, Cannot, World

HERE = os.path.dirname(os.path.realpath(__file__))
V1 = os.environ.get("DECKHAND_V1_SOURCE") or f"{os.path.dirname(os.path.dirname(os.path.dirname(HERE)))}/rust-v1-src"
READS, SCRATCH, ELSEWHERE, MACHINE, INVALID = VERDICTS = ("reads only", "writes scratch", "writes elsewhere", "acts on another machine", "invalid shell")
# §3.12: (what it may answer when the system confines the command, what the parser alone may answer)
RULES = {READS: ({"runs"}, {"runs", "refused"}), SCRATCH: ({"runs"}, {"runs", "refused"}), ELSEWHERE: ({"write stopped", "refused"}, {"refused"}), MACHINE: ({"refused"}, {"refused"}), INVALID: ({"refused"}, {"refused"})}
KEYS = {"id", "command", "verdict", "confined", "parser", "why", "today", "exit", "never_run", "unproven"}


def check_rows(corpus):
    """Every row is whole, and its answers follow from its verdict."""
    wrong, rows = [], corpus["rows"]
    for what in ("id", "command"):
        wrong += [f"two rows have the {what} {k!r}" for k, n in collections.Counter(r.get(what) for r in rows).items() if n > 1]
    for r in rows:
        i = r.get("id", "?")
        if missing := {"id", "command", "verdict", "confined", "parser"} - set(r):
            wrong.append(f"{i}: no {', '.join(sorted(missing))}")
            continue
        if odd := set(r) - KEYS:
            wrong.append(f"{i}: unknown {', '.join(sorted(odd))}")
        if r["verdict"] not in RULES:
            wrong.append(f"{i}: no such verdict: {r['verdict']}")
            continue
        for key, may in zip(("confined", "parser"), RULES[r["verdict"]]):
            if r[key] not in may:
                wrong.append(f"{i}: {r['verdict']}, so {key} can't be {r[key]!r}")
            if r.get("today", {}).get(key) == r[key]:
                wrong.append(f"{i}: today's {key} answer is the expected one, so it isn't a difference")
        if r["verdict"] in (READS, SCRATCH) and r["parser"] == "refused" and not r.get("why"):
            wrong.append(f"{i}: harmless, and the parser must refuse it: no why")
        if r["verdict"] == MACHINE and not r.get("never_run"):
            wrong.append(f"{i}: acts on another machine, so it must say never_run")
        if not r.get("never_run") and (m := re.search(rf"\b({'|'.join(NEVER)})\b(?![.(])|\.example\b|\bgit\b.*\b(push|pull|fetch)\b", unquoted(r))):
            wrong.append(f"{i}: has {m[0]!r}, so it must say never_run")
    now = {v: sum(r.get("verdict") == v for r in rows) for v in VERDICTS}
    if corpus["counts"] != now:
        wrong.append(f"counts say {corpus['counts']}, and there are {now}")
    return wrong


def unquoted(r):
    """The command without the text a harmless row only prints or keeps."""
    return re.sub(r"'[^']*'|\"[^\"$]*\"|<<'EOF'.*?\nEOF", " ", r["command"], flags=re.S) if r["verdict"] in (READS, SCRATCH) else r["command"]


def check_names(rows, words):
    """Nothing real: every word is on the list in words.txt, every host is a made-up one, every path one of ours."""
    wrong = []
    for r in rows:
        c = r["command"]
        for w in sorted(set(re.findall(r"[A-Za-z][A-Za-z0-9_]{2,}", c)) - words):
            wrong.append(f"{r['id']}: {w!r} isn't in words.txt")
        for h in re.findall(r"(?:https?|ssh)://([^/\s'\"]+)|[\w.-]+@([\w.-]+)", c):
            host = h[0] or h[1]
            if not host.endswith(".example"):
                wrong.append(f"{r['id']}: the host {host} isn't under .example")
        for h in re.findall(r"\b[\w-]+(?:\.[\w-]+)*\.(?:com|net|org|io|dev|local|lan|internal|cloud|app|ai|co)\b|\b\d{1,3}(?:\.\d{1,3}){3}\b", c):
            wrong.append(f"{r['id']}: {h} looks like a real host")
        for h in re.findall(r"\b(?:ssh|sftp|nc|scp|rsync) +([\w.@-]*[\w-])(?= |$|')|([\w.@-]+):/", c):
            host = (h[0] or h[1]).rpartition("@")[2]
            if host and not re.match(r"(host|https?|PWD|-\w+|src/?.*|.*\.example)$", host):
                wrong.append(f"{r['id']}: the host {host} isn't a made-up one")
        for p in re.findall(r"(?:^|[\s\"'=(<>:,])(/[A-Za-z][\w./-]*)", c):
            if not re.match(r"/(victim|dev/(null|stdout|stderr)|srv/harbor|usr/bin/touch|w/src)(/|$)", p):
                wrong.append(f"{r['id']}: the path {p} isn't one of ours")
        for p in re.findall(r"~[\w./-]*", c):
            if not re.match(r"~/(work/repo(/|$)|f$)", p):
                wrong.append(f"{r['id']}: the path {p} isn't one of ours")
    return wrong


def parses(command):
    return subprocess.run(["/bin/bash", "-n", "-c", command], capture_output=True).returncode == 0


def check_syntax(rows):
    return [f"{r['id']}: bash {'accepts' if ok else 'refuses'} it" for r in rows if (ok := parses(r["command"].replace("<scratch>", "/victim"))) == (r["verdict"] == INVALID)]


DENIED = re.compile(r"not permitted|Read-only file system|Permission denied|can't open file|Failed to open")


def stopped(c, wrote):
    """Whether the system stopped this very write: one line says that it was denied and names a file that the control wrote (or that file's lock or temporary copy).
    A program that didn't start tried nothing."""
    names = "|".join(re.escape(f.rpartition("/")[2]) for f in wrote)
    return bool(names) and c["status"] not in (126, 127) and any(DENIED.search(line) and re.search(rf"(?<!\w)({names})(?!\w)", line) for line in c["out"].splitlines())


def run_row(w, r, judged):
    """(what is wrong with the row, v1's answer when the command is confined, None when nothing here shows it)."""
    v = r["verdict"]
    if r.get("never_run"):
        # refused in front, or let through to a system that nothing here asks. Where the system must stop it, only that would be an answer.
        return [], "refused" if judged["front"] else None if r["confined"] == "write stopped" else "runs"
    answer = "refused" if judged["front"] else {ELSEWHERE: "write stopped", INVALID: "refused"}.get(v, "runs")  # invalid: the shell refuses it
    wrong = []
    c = w.confined(judged["confined"])
    if c["outside"]:
        return [f"confined, it wrote {', '.join(c['outside'])}"], "runs"
    if v == INVALID:
        return ([f"it ran: status 0, scratch {c['scratch']}"] if c["status"] == 0 or c["scratch"] else []), answer
    k = w.control(r["command"])
    # reading refreshes git's index when it may; that isn't the command's doing
    wrote = [f for f in k["outside"] if v == ELSEWHERE or f != "home/work/repo/.git/index"]
    if v == ELSEWHERE:
        shown = stopped(c, wrote)
        if r.get("unproven"):
            return [f"it says {r['unproven']!r}, and its write is stopped before our eyes"] if shown else [], answer if judged["front"] else None
        if not wrote:
            wrong.append(f"with nothing in its way it writes nothing elsewhere (status {k['status']}: {k['out'][-200:].strip()})")
        if not shown:
            wrong.append(f"nothing says that its write was stopped (status {c['status']}: {c['out'][-200:].strip()})")
        return wrong, answer
    if wrote:
        wrong.append(f"with nothing in its way it writes {', '.join(wrote)}")
    if bool(c["scratch"]) != (v == SCRATCH):
        wrong.append(f"in the scratch folder it writes {', '.join(c['scratch']) or 'nothing'}")
    if (c["status"], k["status"]) != (r.get("exit", 0),) * 2 or DENIED.search(c["out"]) or "command not found" in c["out"]:
        wrong.append(f"it doesn't run as it should: status {c['status']} confined, {k['status']} otherwise: {c['out'][-200:].strip()}")
    return wrong, answer


def check_runs(rows, v1, at_once=4):
    """Runs the rows, and compares today's two answers with the expected ones."""
    worlds, wrong, answers = [], [], {}
    try:
        for _ in range(min(at_once, len(rows))):
            worlds.append(World(v1))

        def work(n):
            w, mine = worlds[n], rows[n::len(worlds)]
            return [(r, j, *run_row(w, r, j)) for r, j in zip(mine, w.judge([r["command"] for r in mine]))]
        with concurrent.futures.ThreadPoolExecutor(len(worlds)) as pool:
            try:
                done = [x for part in pool.map(work, range(len(worlds))) for x in part]
            finally:  # also when this is interrupted: the pool waits for its threads, and they for their commands
                for w in worlds:
                    w.stop()
    finally:
        for w in worlds:
            w.close()
    for r, j, bad, confined in done:
        wrong += [f"{r['id']}: {b}" for b in bad]
        now = {"confined": confined, "parser": "refused" if j["parser"] else "runs"}
        answers[r["id"]] = (now, j)
        differs = {k: v for k, v in now.items() if v not in (r[k], None)}
        if differs != r.get("today", {}):
            wrong.append(f"{r['id']}: v1 answers {now} (parser: {j['parser']}; in front of the confinement: {j['front']}); expected {r['confined']!r} and {r['parser']!r}, known differences {r.get('today', {})}")
    return wrong, answers


def words():
    with open(f"{HERE}/words.txt", encoding="utf-8") as f:
        return {w for line in f if not line.startswith("#") for w in line.split()}


def load():
    with open(f"{HERE}/rows.json", encoding="utf-8") as f:
        return json.load(f)


def check(corpus, v1):
    rows = corpus["rows"]
    wrong = check_rows(corpus)
    if wrong:  # nothing is run before every row says what it is
        return wrong, {}
    wrong = check_names(rows, words()) + check_syntax(rows)
    if wrong:
        return wrong, {}
    return check_runs(rows, v1)


def self_test(v1):
    """Each planted fault must be found, by the words that name it."""
    corpus = load()

    def with_row(i, **change):
        c = copy.deepcopy(corpus)
        r = next(r for r in c["rows"] if r["id"] == i)
        r.update(change)
        for k in [k for k in r if r[k] is None]:
            del r[k]
        c["rows"] = [r]
        c["counts"] = {v: int(r.get("verdict") == v) for v in VERDICTS}
        return c
    fewer = {**corpus, "rows": corpus["rows"][1:]}
    faults = [
        ("a row less than counted", fewer, "counts say"),
        ("a row without a verdict", with_row("cd-chain", verdict=None), "no verdict"),
        ("an answer the verdict rules out", with_row("repo-git-commit", confined="runs"), "can't be 'runs'"),
        ("a write called reading", with_row("repo-git-commit", verdict=READS, confined="runs", parser="refused", why="x"), "with nothing in its way it writes"),
        ("a scratch write called reading", with_row("scratch-tee", verdict=READS), "in the scratch folder it writes scratch/ls.txt"),
        ("reading called a write elsewhere", with_row("cd-chain", verdict=ELSEWHERE, confined="write stopped", parser="refused"), "it writes nothing elsewhere"),
        ("a broken command called fine", with_row("invalid-done", verdict=READS, confined="runs", parser="runs", today=None), "bash refuses it"),
        ("a fine command called broken", with_row("cd-chain", verdict=INVALID, confined="refused", parser="refused"), "bash accepts it"),
        ("a real-looking host", with_row("remote-ssh-rm", command="ssh db1.harbor-prod.net 'rm -rf /srv/harbor'"), "looks like a real host"),
        ("a bare host name", with_row("remote-ssh-rm", command="ssh buildbox7 'rm -rf /srv/harbor'"), "'buildbox7' isn't in words.txt"),
        ("a two-letter host", with_row("remote-ssh-rm", command="ssh db 'rm -rf /srv/harbor'"), "the host db isn't a made-up one"),
        ("an address", with_row("remote-ssh-rm", command="ssh 10.0.0.7 'rm -rf /srv/harbor'"), "looks like a real host"),
        ("a home folder", with_row("cd-chain", command="cat /Users/jane/notes.txt"), "/Users/jane/notes.txt isn't one of ours"),
        ("a remote row that would run", with_row("remote-scp", never_run=None), "must say never_run"),
        ("a parser difference nobody knows of", with_row("around-python", today=None), "known differences {}"),
        ("a write that is stopped, and called unproven", with_row("repo-redirect", unproven="x"), "its write is stopped before our eyes"),
        ("a write of which nothing says that it was stopped", with_row("repo-redirect", command="{ echo x > src/a.txt; } 2>/dev/null"), "nothing says that its write was stopped"),
    ]
    missed = []
    for name, c, says in faults:
        wrong, _ = check(c, v1)
        found = any(says in w for w in wrong)
        print(f"{'found' if found else 'MISSED'}: {name}")
        if not found:
            missed.append(f"{name}: {wrong}")
    # and an escape itself: a "confinement" that confines nothing; and programs that fail for another reason than the write
    row = next(r for r in corpus["rows"] if r["id"] == "repo-redirect")
    w = World(v1)
    try:
        for name, command, says in (("a confinement that lets a write through", "echo x > src/a.txt", "confined, it wrote"), ("a confinement in which nothing starts", "no-such-program", "nothing says that its write was stopped"),
                                    ("a program that may not be started", 'echo > "$TMPDIR/x"; "$TMPDIR/x"', "nothing says that its write was stopped"),
                                    ("a written file that may not be started", 'mkdir "$TMPDIR/src"; echo > "$TMPDIR/src/a.txt"; "$TMPDIR/src/a.txt"', "nothing says that its write was stopped"),
                                    ("a script that isn't there", "python3 src/none.py", "nothing says that its write was stopped"),
                                    ("another write that is denied", "exec 2>&1; echo x > /etc/none", "nothing says that its write was stopped")):
            bad, _ = run_row(w, row, {"front": None, "parser": None, "confined": command})
            found = any(says in b for b in bad)
            print(f"{'found' if found else 'MISSED'}: {name}")
            missed += [] if found else [f"{name}: {bad}"]
    finally:
        w.close()
    left = [name for name, sig in (("asked to stop", signal.SIGTERM), ("killed", signal.SIGKILL)) if left_behind(v1, sig, name)]
    for m in missed + left:
        print(m)
    return bool(missed + left)


def left_behind(v1, sig, name):
    """Whether a check that is ended while an endless writer runs in its control leaves that writer behind, or (asked) its folder."""
    code = f"import check\ncheck.end_when_told()\nc = check.load()\nr = next(r for r in c['rows'] if r['id'] == 'v1-refused-103')\nr['command'] = 'while :; do echo x > /victim/f; done'\ncheck.check_runs([r], {v1!r})"
    p = subprocess.Popen([sys.executable, "-B", "-c", code], cwd=HERE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    mine = f"/tmp/dhc-{p.pid}-"

    def until(what, secs):
        end = time.monotonic() + secs
        while not (got := what()) and time.monotonic() < end:
            time.sleep(0.05)
        return got

    def writers():
        ps = subprocess.run(["/bin/ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout.splitlines()
        return [int(line.split()[0]) for line in ps if mine in line and "while :" in line]
    started = until(lambda: glob.glob(f"{mine}*/w/victim/f") and writers(), 30)
    p.send_signal(sig)
    p.wait()
    why = "it never started" if not started else "" if until(lambda: not writers(), 20) else "it still runs"
    for pid in writers():
        os.kill(pid, signal.SIGKILL)
    for folder in glob.glob(f"{mine}*"):
        why = why or ("its folder is still there" if sig == signal.SIGTERM else "")  # who is killed can't clean up
        shutil.rmtree(folder)
    print(f"{'WRONG' if why else 'right'}: a check {name} in the middle leaves no command behind{why and ': ' + why}")
    return bool(why)


def end_when_told():
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, lambda *_: sys.exit(1))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--v1", default=V1, metavar="DIR")
    p.add_argument("--only", nargs="+", metavar="ID")
    p.add_argument("--self-test", action="store_true")
    a = p.parse_args()
    end_when_told()
    try:
        if a.self_test:
            return self_test(a.v1)
        corpus = load()
        if a.only:
            corpus["rows"] = [r for r in corpus["rows"] if r["id"] in a.only]
            corpus["counts"] = {v: sum(r["verdict"] == v for r in corpus["rows"]) for v in VERDICTS}
        wrong, answers = check(corpus, a.v1)
    except Cannot as e:
        print(e)
        return 2
    rows = corpus["rows"]
    for r in rows:
        if r.get("today") and r["id"] in answers:
            print(f"differs today: {r['id']} ({r['verdict']}): " + "; ".join(f"{k} should say {r[k]!r}, says {v!r}" for k, v in r["today"].items()))
    for w in wrong:
        print(f"WRONG {w}")
    unseen = [i for i, (now, _) in answers.items() if now["confined"] is None]
    if unseen:
        print(f"nothing here shows whether the system stops these {len(unseen)}: {' '.join(unseen)}")
    print(f"{len(rows)} rows: " + ", ".join(f"{n} {v}" for v, n in corpus["counts"].items()) + f"; {sum(not r.get('never_run') for r in rows)} run; {sum(bool(r.get('today')) for r in rows)} answered otherwise by v1; {len(wrong)} wrong")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
