"""run.py --self-test: the runner says no when it must. First what needs no v1 (the format's rules,
unsafe builds and environments), then, given a v1 build, planted differences on the real one.
"""
import collections
import contextlib
import copy
import glob
import hashlib
import io
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import tomllib

import isolation
import run
import runs
import scenario
import v1
from isolation import HERE, MAC, Refused

GOOD = """
title = "A file is deleted once the user says yes"
domain = "self-test"

[[step]]
write = { "$project/a.txt" = "a\\n" }

[[step]]
do = "open a project"
with = { folder = "$project" }
see = { "project folders" = { has = "$project" }, "the look" = "graphite" }

[[step]]
do = "delete a file"
as = "atlas"
with = { file = "$project/a.txt" }
reply = "asks"
same = ["$project/a.txt"]

[[step]]
do = "say yes to the question"
as = "atlas"
refused = "only the user may"
same = ["$project/a.txt"]

[[step]]
do = "say yes to the question"
files."$project/a.txt" = { exists = false }
events = ["a file was deleted"]

[[step]]
do = "list what I may do"
exit = 1
refused = "it isn't in Deckhand"
same = ["project folders"]

[v1.do."list what I may do"]
cli = ["api", "list"]

[v1.see."the look"]
view = "settings"
path = "theme"

[v1.refusals]
"it isn't in Deckhand" = "no Deckhand socket"

[v1.events."a file was deleted"]
match = { event = "command", "command.type" = "delete_path" }
"""


def good():
    return tomllib.loads(GOOD)


def example():
    with open(f"{HERE}/README.md") as f:
        return tomllib.loads(re.search(r"```toml\n(.*?)```", f.read(), re.S)[1])


# as tests/import-v1 does: beside a run's own core, a script starts v1 on a folder it has prepared
PREPARED = {"title": "t", "domain": "t", "step": [
    {"core": "stop"},
    {"write": {"$world/ready/data/workspace.json": '{"v":1,"settings":{"theme":"warm","keep_sessions":true,"setup_seen":true,"home_dir":"$world/v/home/notes"}}',
               "$world/ready/home/notes/memory/USER.md": "hello\n",
               "$world/go.py": """import os, sys
world = os.path.dirname(os.path.realpath(__file__))
base = os.path.dirname(os.path.dirname(world))
sys.path.insert(0, base + "/runner")
import v1
with v1.Driver(world + "/v", base + "/v1", base + "/window_relay", prepared=world + "/ready") as d:
    d.start()
    print(d.look("user", {"state": "settings.theme"}, None), d.look("user", {"state": "settings.folders.memory.path"}, None) == world + "/v/home/notes/memory")
    print(os.path.exists(world + "/v/home/notes/memory/USER.md"))
print("stopped cleanly" in d.core_log())
"""}},
    {"run": [sys.executable, "-I", "$world/go.py"], "exit": 0, "see": {"what it printed": "warm True\nTrue\nTrue\n"}}]}


def planted():
    """(what, a change to the good case, how the failure must read). Each is one kind of result."""
    def edit(f):
        raw = good()
        f(raw["step"], raw)
        return raw
    return [
        ("nothing (the good case passes)", good(), None),
        ("the README's example", example(), None),
        ("a v1 started on a prepared data and home folder, by a script of someone else's", PREPARED, None),
        ("a reply: refused where a success is expected", edit(lambda s, r: (s[3].pop("refused"), s[3].pop("same"))),
         r"step 4 .*expected 'done', got 'refused'"),
        ("a reply: a question where a refusal is expected", edit(lambda s, r: s[2].update(refused="only the user may") or s[2].pop("reply")),
         r"step 3 .*expected a refusal .*got: asks"),
        ("a refusal for another reason", edit(lambda s, r: (s[3].update(refused="the disk is full"), r["v1"]["refusals"].update({"the disk is full": "no space left"}))),
         r"step 4 .*refused for another reason: 'only the user"),
        ("a refusal that changed something", edit(lambda s, r: (s.__setitem__(4, {**s[4], "same": ["$project/a.txt"]}), s[4].pop("files"))),
         r"step 5 .*should be as before"),
        ("a view", edit(lambda s, r: s[1]["see"].update({"the look": "warm"}) or s[1].update(within=1)), r"step 2 .*see 'the look': expected warm, saw graphite"),
        ("state", edit(lambda s, r: s[1]["see"].update({"project folders": {"has": "$world/other"}}) or s[1].update(within=1)),
         r"step 2 .*see 'project folders': expected .*other.*saw \["),
        ("an event that never came", edit(lambda s, r: s[4].update(events=["a file was deleted", "a file was deleted"], within=1)), r"step 5 .*no event 'a file was deleted'"),
        ("a file's text", edit(lambda s, r: s[2].update(files={"$project/a.txt": {"text": "b\n"}}, within=1)), r"step 3 .*file .*expected .*b\\n.*found .*a\\n"),
        ("a file's mode", edit(lambda s, r: s[2].update(files={"$project/a.txt": {"mode": "600"}}, within=1)), r"step 3 .*file .*expected .*600.*found .*644"),
        ("an exit code", edit(lambda s, r: s[5].update(exit=2)), r"step 6 .*expected exit code 2, got 1"),
        ("an effect that comes after the reply", edit(lambda s, r: s.insert(1, {"run": ["sh", "-c", "(sleep 0.15; echo late > a.txt) >/dev/null 2>&1 &"], "same": ["$project/a.txt"]})),
         r"step 2 .*should be as before, and stay so"),
        ("an effect that comes during the step's own waits", edit(lambda s, r: s.insert(1, {
            "run": ["sh", "-c", "(sleep 1; echo late > a.txt; touch done) >/dev/null 2>&1 &"], "files": {"$project/done": {"exists": True}}, "same": ["$project/a.txt"]})),
         r"step 2 .*should be as before, and stay so"),
        ("a process left behind that won't end", edit(lambda s, r: s.append({"run": ["sh", "-c", "(trap '' TERM HUP; while :; do sleep 1; done) >/dev/null 2>&1 &"], "exit": 0})),
         r"had to be killed: .*trap"),
        ("an agent with no stand-in", edit(lambda s, r: (s.append({"run": ["sh", "-c", "codex exec hi"], "exit": 1}))), r"no stand-in: codex"),
    ]


def rules():
    """(what, a change to the good case, how the refusal must read)."""
    def step(**k):
        return lambda r: r["step"].append(k)

    def planned(r, **k):
        r.update({"status": "changed by plan", "plan": "D8"} | k)
        r.pop("v1")
    return [
        ("no expectation", lambda r: r.update(step=[{"do": "open a project", "with": {"folder": "$project"}}], v1={}), "expects nothing"),
        ("only `done`", lambda r: r.update(step=[{"do": "open a project", "with": {"folder": "$project"}, "reply": "done"}], v1={}), "expects nothing"),
        ("an empty expectation", lambda r: r["step"][1]["see"].update({"the look": {}}), "can never fail"),
        ("a pattern that matches anything", lambda r: r["step"][1]["see"].update({"the look": {"matches": ".*"}}), "can never fail"),
        ("at least 0", lambda r: r["step"][1]["see"].update({"the look": {"at_least": 0}}), "can never fail"),
        ("gone, though never seen", step(see={"open questions": {"gone": True}}), "a wrong path would pass"),
        ("a file gone that never was", step(files={"$project/typo.txt": {"exists": False}}), "a wrong path would pass"),
        ("a refusal without `same`", lambda r: r["step"][3].pop("same"), "nothing changed"),
        ("a refusal pattern that matches anything", lambda r: r["v1"]["refusals"].update({"only the user may": ""}), "is one string"),
        ("a fact seen through a command that does something", lambda r: r["v1"]["see"].update({"the look": {"ask": {"type": "delete_path", "path": "$project/a.txt"}}}), "only what changes nothing"),
        ("a `find` through a command that does something", lambda r: r["v1"]["do"]["list what I may do"].update(find={"x": {"ask": {"type": "delete_path"}}}), "only what changes nothing"),
        ("a `find` with an expected result in it", lambda r: r["v1"]["do"]["list what I may do"].update(find={"x": {"state": "a", "want": "b"}}), "never what to expect"),
        ("an event that says nothing", lambda r: r["v1"]["events"]["a file was deleted"].update(match={}), "names the kind of event"),
        ("an event without its kind", lambda r: r["v1"]["events"]["a file was deleted"].update(match={"seq": 1}), "names the kind of event"),
        ("an event that any command would match", lambda r: r["v1"]["events"]["a file was deleted"].update(match={"event": "command"}), "would match"),
        ("an event that any command would match, with a field that every event has", lambda r: r["v1"]["events"]["a file was deleted"].update(match={"event": "command", "type": "event"}), "would match"),
        ("a how-to's key that is filled in later", lambda r: (r["step"][1].update({"with": {"folder": "$project", "key": "type", "kind": "job_create"}}),
                                                             r["v1"]["see"].update({"the look": {"ask": {"type": "get_state", "$key": "$kind"}}})), r"'\$key' holds a \$"),
        ("a step's key that is filled in later", lambda r: r["step"][1]["with"].update({"$home": "x"}), r"'\$home' holds a \$"),
        ("a search for a text in Deckhand's storage", lambda r: r["step"][4].update(files={"$data": {"holds": "a", "mode": "600"}}), "takes entries, exists, mode, text"),
        ("an event's field that is read nowhere", lambda r: r["step"][4].update(events=[{"what": "a file was deleted", "by": "ui"}]), "doesn't say where to read by"),
        ("a failing exit code without a reason", lambda r: (r["step"][5].pop("refused"), r["step"][5].pop("same")), "could be any failure"),
        ("an exit code where no program runs", lambda r: r["step"][1].update(exit=0), "runs no program"),
        ("a fact read from a reply that isn't there", lambda r: (r["step"][0].update(see={"the answer": "x"}), r["v1"]["see"].update({"the answer": {"output": ""}})), "none to read it from"),
        ("a viewer that looks at nothing", lambda r: r["step"][0].update(viewer="atlas"), "`viewer` does nothing"),
        ("a `same` that asks a core that is down", step(core="stop", same=["project folders"]), "can't be asked before and after"),
        ("an expected value in the how-to", lambda r: r["v1"]["see"].update({"the look": {"view": "settings", "path": "x[theme=graphite]"}}), "holds the expected value"),
        ("a result in the how-to", lambda r: r["v1"]["see"]["the look"].update(expect="graphite"), "never what to expect"),
        ("a how-to no step uses", lambda r: r["v1"]["do"].update(extra={"cli": ["x"]}), "no step uses"),
        ("a step v1 has no how-to for", step(do="juggle", see={"the look": "graphite"}), "is missing"),
        ("a misspelled key", lambda r: r["step"][1].update(seee={}), "unknown: seee"),
        ("changed by plan, with no place in the plan", lambda r: planned(r, plan="because"), "needs `plan`"),
        ("changed by plan, with a v1 how-to", lambda r: r.update(status="changed by plan", plan="D8"), "never runs on v1"),
        ("a plan's place on a kept case", lambda r: r.update(plan="D8"), "`plan` is for"),
    ]


# By hand, not from the loader's own table: the parts that each action does nothing with.
IDLE = {
    "core": "with as agent viewer within remember reply refused exit see",  # core = "stop"
    "run": "with as agent viewer within reply refused",
    "write": "with as agent viewer within reply refused exit",
    "remove": "with as agent viewer within reply refused exit",
    "look": "with as agent viewer reply refused exit same",
}


def misplaced():
    """What the loader gets wrong of IDLE: a part it lets through, or one it refuses for no reason."""
    some = {"with": {"x": "y"}, "as": "atlas", "agent": "bob", "viewer": "atlas", "within": 1, "remember": {"x": "the look"}, "reply": "done", "refused": "only the user may",
            "exit": 0, "see": {"the look": "graphite"}, "files": {"$project/a.txt": {"exists": True}}, "events": ["a file was deleted"], "same": ["$project/a.txt"]}
    actions = {"core": "stop", "run": ["true"], "write": {"$project/b": "b"}, "remove": ["$project/a.txt"], "look": None}
    assert set(some) == scenario.STEP - set(scenario.ACTIONS) and set(actions) | {"do"} == {*scenario.ACTIONS, "look"}
    wrong = []
    for action, how in actions.items():
        for part, value in some.items():
            step = {part: value} | ({action: how} if how else {"files": {"$project/a.txt": {"exists": True}}} if part != "files" else {})
            raw = good()
            raw["step"].append(step)
            try:
                scenario.Scenario("x", raw)
                said = ""
            except scenario.Bad as e:
                said = str(e)
            if bool(said) != (part in IDLE[action].split()):
                wrong.append(f"{part} with {action}: {said or 'was let through'}")
    return wrong


def main(build, at_once):
    bad = []

    def test(what, ok, why=""):
        print(f"{'ok  ' if ok else 'FAIL'} {what}" + ("" if ok else f"\n     {why}"), flush=True)
        if not ok:
            bad.append(what)

    def refuses(what, attempt, pattern):
        try:
            attempt()
        except (Refused, scenario.Bad) as e:
            test(f"refused: {what}", re.search(pattern, str(e)), f"for another reason: {e}")
        else:
            test(f"refused: {what}", False, "it was let through")

    # the format
    sc = scenario.Scenario("good", good())
    for what, change, pattern in rules():
        raw = good()
        change(raw)
        refuses(what, lambda: scenario.Scenario("bad", raw), pattern)

    wrong = misplaced()
    test("every part of a step is refused with an action that doesn't look at it, and only then", not wrong, "; ".join(wrong))
    was, scenario.GOES_WITH["exit"] = scenario.GOES_WITH["exit"], scenario.GOES_WITH["exit"] | {"write", "remove", "core"}
    wrong, scenario.GOES_WITH["exit"] = misplaced(), was
    test("...and a loader that lets `exit` through with write and remove is found out", {"exit with write: was let through", "exit with remove: was let through"} <= set(wrong), wrong)
    unsent(test)

    # changed by plan: checked and listed, never run on v1, never recorded
    raw = good() | {"status": "changed by plan", "plan": "§3.10"}
    raw.pop("v1")
    plan = scenario.Scenario("plan", raw)
    refuses("a case changed by plan, named for v1", lambda: run.for_v1([plan], named=True, recording=False), "never runs on v1")
    refuses("--record of a case changed by plan", lambda: run.for_v1([sc, plan], named=False, recording=True), "no v1 pass to record")
    with contextlib.redirect_stdout(io.StringIO()):
        test("--all leaves a case changed by plan out of v1", run.for_v1([sc, plan], named=False, recording=False) == [sc])

    # the digest
    def digest(change):
        raw, shared = good(), copy.deepcopy(sc.howtos)
        change(raw, shared)
        return scenario.Scenario("good", raw, shared).digest()
    same = digest(lambda r, s: None)
    test("the digest holds for v2's how-to", same == digest(lambda r, s: r.update(v2={"see": {"the look": {"view": "look"}}})))
    test("the digest holds for a shared how-to it doesn't use", same == digest(lambda r, s: s["v1"]["do"]["save the document"].update(command={"type": "x"})))
    for what, change in (("an expectation", lambda r, s: r["step"][1]["see"].update({"the look": "warm"})), ("a step", lambda r, s: r["step"].pop(0)),
                         ("v1's how-to", lambda r, s: r["v1"]["see"]["the look"].update(path="x")),
                         ("a shared how-to it uses", lambda r, s: s["v1"]["do"]["delete a file"]["command"].update(type="x"))):
        test(f"the digest changes with {what}", same != digest(change))

    def finds(*names):
        return digest(lambda r, s: r["v1"]["do"]["list what I may do"].update(find={n: "x" for n in names}))
    test("the digest changes with the order of what is looked up", finds("a", "b") != finds("b", "a"))
    told = {subprocess.run([sys.executable, f"{HERE}/run.py", "--digest", "save_conflict"], capture_output=True, text=True, env={**os.environ, "PYTHONHASHSEED": str(n)}).stdout for n in range(4)}
    test("the digest is the same in every process", len(told) == 1 and len(told.pop().strip()) == 64, told)
    test("a fact the core refuses to show fits nothing, `gone` least of all",
         not any(scenario.fits(w, scenario.Unreadable("not allowed")) for w in ({"gone": True}, {"not": "x"}, {"present": True}, "not allowed")))

    # recording: only what passed every time
    with tempfile.TemporaryDirectory() as tmp:
        with open(f"{tmp}/passes.json", "w") as f:
            json.dump({"scenarios": {"flaky": {"digest": "an earlier pass"}, "other": {"digest": "not run now"}}}, f)
        was, run.PASSES, listed = run.PASSES, f"{tmp}/passes.json", scenario.names
        scenario.names = lambda: ["good", "flaky", "other"]
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                run.record([sc, scenario.Scenario("flaky", good())], [{"name": n, "ok": ok, "digest": sc.digest()} for n, ok in (("good", True), ("flaky", True), ("flaky", False))],
                           {"deckhand-core-serve": "f00", "commit": "abc"})
            got = run.passes()["scenarios"]
        finally:
            run.PASSES, scenario.names = was, listed
        test("--record takes only what passed every time, and what failed loses its earlier pass", list(got) == ["good", "other"] and got["good"]["digest"] == sc.digest() and got["good"]["v1_commit"] == "abc", got)

    # v2
    r = subprocess.run([sys.executable, f"{HERE}/run.py", "--core", "v2", "--all"], capture_output=True, text=True)
    test("--core v2 says it isn't built and never passes", r.returncode == 3 and "isn't built yet" in r.stdout and "passed on" not in r.stdout, (r.returncode, r.stdout, r.stderr))

    # a build without test hooks: programs that would leave a mark if anything started them
    with tempfile.TemporaryDirectory() as tmp:
        for name in isolation.V1_PROGRAMS:
            with open(f"{tmp}/{name}", "w") as f:
                f.write(f"#!/bin/sh\ntouch '{tmp}/started'\n")
            os.chmod(f"{tmp}/{name}", 0o755)
        r = subprocess.run([sys.executable, f"{HERE}/run.py", "--v1-build", tmp, "--all"], capture_output=True, text=True)
        test("refused, and not started: a build without test hooks", r.returncode == 2 and "has no test hooks" in r.stderr and not os.path.exists(f"{tmp}/started"), (r.returncode, r.stderr))
        os.remove(f"{tmp}/deckhand-core-serve")
        refuses("a folder that is no v1 build", lambda: isolation.check_build(tmp), "holds no deckhand-core-serve")

    taken(test, refuses)
    whose(test)
    waits(test)

    # environments
    world = tempfile.mkdtemp(prefix="dhp-", dir="/tmp")
    try:
        safe = isolation.clean_env(world)
        test("the environment names nothing of ours", not [k for k, v in safe.items() if isolation.REAL_HOME in v])
        for what, change, pattern in (("the real HOME", {"HOME": isolation.REAL_HOME}, "HOME"), ("no test mode", {"DECKHAND_SCRIPT": ""}, "DECKHAND_SCRIPT"),
                                      ("the login shell", {"SHELL": "/bin/zsh"}, "SHELL"), ("no data dir", {"DECKHAND_DATA_DIR": ""}, "DECKHAND_DATA_DIR"),
                                      ("a runtime dir outside", {"DECKHAND_RUNTIME_DIR": "/tmp"}, "DECKHAND_RUNTIME_DIR"),
                                      ("a variable not on the list", {"ANTHROPIC_API_KEY": "x"}, "not on the list"),
                                      ("a PATH into the real home", {"PATH": isolation.REAL_HOME + "/bin"}, "names the real home")):
            refuses(f"an environment with {what}", lambda: isolation.check_env(safe | change, world), pattern)
    finally:
        os.rmdir(world)

    # the proof itself goes red where nothing protects
    with tempfile.NamedTemporaryFile(dir=HERE, prefix=".canary-") as f:
        refuses("a run outside the sandbox (the canaries)", lambda: isolation.canaries("/tmp/dhp-none", {"file": f.name}), "NOT denied: reading a file in the real home")
        refuses("a process with a file of the real home open", lambda: isolation.open_files_outside([os.getpid()]), "under the real home")

    if not build:
        print("SKIPPED: planted differences on v1 (no --v1-build)")
        print("self-test: " + (f"{len(bad)} FAILED" if bad else "incomplete"))
        return 1
    print("on v1:")
    plants = planted()
    for _, raw, _ in plants:
        scenario.Scenario("planted", raw)  # each is a valid case: only v1 can fail it
    results, _ = run.outer(build, [{"name": f"planted_{n}", "raw": raw, "quiet": True} for n, (_, raw, _) in enumerate(plants)], at_once)
    for (what, _, pattern), r in zip(plants, results):
        if pattern is None:
            test(f"passes: {what}", r["ok"], r["error"])
        else:
            test(f"found: {what}", not r["ok"] and re.search(pattern, r["error"], re.S), r["error"] or "it passed")
    leftovers(build, test)
    edited(build, test)
    innocent(build, test)
    mutants(build, at_once, test)
    hangs(test)
    interrupted(build, test, signal.SIGINT, 130)
    interrupted(build, test, signal.SIGKILL, -signal.SIGKILL)
    print("self-test: " + (f"{len(bad)} FAILED: {', '.join(bad)}" if bad else "all passed"))
    return 1 if bad else 0


HOOKED = b" ".join(isolation.V1_HOOKS["deckhand-core-serve"])


def taken(test, refuses):
    """What runs is what was checked, whatever happens to the build meanwhile."""
    def fill(build, text):
        for name in isolation.V1_PROGRAMS:
            with open(f"{build}/{name}", "wb") as f:
                f.write(text)
    with tempfile.TemporaryDirectory() as tmp:
        build, real = f"{tmp}/build", isolation.check_build
        os.mkdir(build)
        fill(build, HOOKED)

        def rebuilt(*a):
            fill(build, b"a release build")
            return real(*a)
        isolation.check_build = rebuilt
        try:
            ran = isolation.take_build(build, f"{tmp}/copy")
        finally:
            isolation.check_build = real
        with open(f"{tmp}/copy/deckhand-core-serve", "rb") as f:
            data = f.read()
        test("a build that changes while it is taken: what runs is what was checked", data == HOOKED and ran["deckhand-core-serve"] == hashlib.sha256(data).hexdigest())
        refuses("a build that changed before it was taken", lambda: isolation.take_build(build, f"{tmp}/copy2"), "no test hooks")
        fill(build, HOOKED)
        os.rename(f"{build}/deckhand-core", f"{tmp}/elsewhere")
        os.symlink(f"{tmp}/elsewhere", f"{build}/deckhand-core")
        refuses("a program that is a symbolic link", lambda: isolation.take_build(build, f"{tmp}/copy3"), "symbolic link")
        os.replace(f"{tmp}/elsewhere", f"{build}/deckhand-core")
        os.mkdir(f"{build}/pi")
        os.symlink("/etc", f"{build}/pi/lib")
        refuses("a symbolic link in a folder of the build", lambda: isolation.take_build(build, f"{tmp}/copy4"), "symbolic link")
        shutil.rmtree(f"{build}/pi")
        for n, (name, to) in enumerate((("pi", "/etc"), ("v1-commit", "/etc/hosts"))):
            os.symlink(to, f"{build}/{name}")
            refuses(f"a build whose {name} is a symbolic link", lambda: isolation.take_build(build, f"{tmp}/copy{n + 5}"), "symbolic link")
            os.remove(f"{build}/{name}")
    # a prepared home with links of its own where the stand-ins go
    for link in ("home/.local/bin/pi", "home/.local/bin", "home/.local"):
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            os.makedirs(f"{tmp}/theirs/bin")
            theirs = {"home/.local": f"{tmp}/theirs/bin/pi", "home/.local/bin": f"{tmp}/theirs/pi", "home/.local/bin/pi": f"{tmp}/theirs/pi"}[link]
            with open(theirs, "w") as f:
                f.write("theirs")
            os.makedirs(os.path.dirname(f"{tmp}/ready/{link}"))
            os.symlink(theirs if link.endswith("pi") else f"{tmp}/theirs", f"{tmp}/ready/{link}")
            v1.Driver(f"{tmp}/w", f"{tmp}/none", f"{tmp}/none", prepared=f"{tmp}/ready")
            with open(theirs) as f, open(f"{tmp}/w/home/.local/bin/pi") as ours:
                test(f"a prepared home's own link at {link} is replaced, not written through", f.read() == "theirs" and "agent.py" in ours.read())


def unsent(test):
    """A look that has become something else since the loader saw it isn't sent."""
    sent = []

    class Core:
        Trouble, READS = v1.Trouble, {"get_state"}

        def look(self, viewer, how, last):
            sent.append(how)
    sc = scenario.Scenario("good", good() | {"step": [{"with": {"kind": "job_create"}, "see": {"the look": "x"}, "within": 0}], "v1": {"see": {"the look": {"ask": {"type": "get_state"}}}}})
    sc.raw["v1"]["see"]["the look"]["ask"]["type"] = "$kind"
    try:
        scenario.run(sc, "v1", Core(), "/tmp/none")
        said = "it was let through"
    except (scenario.Bad, scenario.Miss) as e:
        said = str(e)
    test("what is sent to see a fact is checked right before it is sent", not sent and "job_create" in said, (said, sent))


HOLD = "import sys, time; f = open(sys.argv[1]); open(sys.argv[1] + '.held', 'w').close(); time.sleep(120)"


def whose(test):
    """Only what is provably ours is ended (here outside a sandbox, as the outer half sees it)."""
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        tmp = os.path.realpath(tmp)
        for n in "ab":
            open(f"{tmp}/{n}", "w").close()
        secret = "a-secret-of-this-test"
        theirs = subprocess.Popen([sys.executable, "-c", HOLD, f"{tmp}/a"])
        # ours, but its parent is gone and we never saw it start
        subprocess.run([sys.executable, "-c", "import subprocess, sys; subprocess.Popen([sys.executable, *sys.argv[1:]], start_new_session=True)", "-c", HOLD, f"{tmp}/b"],
                       env={**os.environ, isolation.RUN: secret}, check=True)
        try:
            wait(lambda: os.path.exists(f"{tmp}/a.held") and os.path.exists(f"{tmp}/b.held"))
            track = isolation.Tracker(tmp, secret=secret)
            ours = track.look(files=True)
            track.end(5)
            test("a process that only has a file open there is named and left alone", theirs.poll() is None and list(track.strangers) == [theirs.pid], track.strangers)
            test("one of ours whose parent is gone is found and ended", len(ours) == 1 and not set(ours) & set(isolation.processes()), ours)
        finally:
            theirs.kill()
            theirs.wait()


def wait(ready, secs=20):
    deadline = time.monotonic() + secs
    while not (got := ready()) and time.monotonic() < deadline:
        time.sleep(0.02)
    return got


def waits(test):
    """The driver's own waits, against stand-ins for a core."""
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        with open(f"{tmp}/window.token", "w") as f:
            f.write("t")
        with open(f"{tmp}/relay", "w") as f:
            f.write("#!/bin/sh\nexec sleep 60\n")
        os.chmod(f"{tmp}/relay", 0o755)
        was, v1.ANSWER, start = v1.ANSWER, 1, time.monotonic()
        try:
            v1.Window(f"{tmp}/relay", f"{tmp}/s", tmp, {"PATH": "/bin:/usr/bin"}, isolation.Tracker(tmp))
            said = "it was let through"
        except v1.Trouble as e:
            said = str(e)
        finally:
            v1.ANSWER = was
        test("a core that never answers the window's hello is given up", "no answer in 1 s" in said and time.monotonic() - start < 10, said)

        # an event that was caused earlier is still on its way when a step begins
        listener = socket.socket(socket.AF_UNIX)
        listener.bind(f"{tmp}/s")
        listener.listen()

        def core():
            c, _ = listener.accept()
            with c, c.makefile("rw") as f:
                for line in f:
                    m = json.loads(line)
                    if m["type"] == "command":
                        f.write(json.dumps({"type": "event", "event": "caused earlier"}) + "\n")
                    f.write(json.dumps({"type": "result", "id": m["id"], "result": {"ok": True}}) + "\n")
                    f.flush()
        threading.Thread(target=core, daemon=True).start()
        d = v1.Driver.__new__(v1.Driver)
        d.past, d.user, d.atlas = [], None, v1.Lines(f"{tmp}/s", "t", events=True)
        mark = d.mark()
        test("an event caused before a step doesn't count for it", len(d.atlas.events) == 1 and d.events(mark) == [], d.events(mark))
        d.atlas.close()
        listener.close()


def leftovers(build, test):
    """What the outer half still finds once the sandboxed half has ended: one on its way out is no
    leftover, one that stays is, and is ended."""
    job = [{"name": "short", "raw": {"title": "t", "domain": "t", "step": [{"write": {"$project/a": "a"}, "files": {"$project/a": {"text": "a"}}}]}, "quiet": True}]
    real = runs._watch
    for secs, pattern in ((1, "it was let through"), (120, r"were left running \(ended now\): .*time.sleep\(120\)")):
        started = []

        def watch(p, base, patience, track, parent=None):
            hung = real(p, base, patience, track, parent)
            started.append(subprocess.Popen([sys.executable, "-c", f"import time; time.sleep({secs})"]))
            track.add(started[0].pid)
            return hung
        runs._watch = watch
        try:
            run.outer(build, job, 1, proof=False)
            said = "it was let through"
        except Refused as e:
            said = str(e)
        finally:
            runs._watch = real
        over = started[0].poll() is not None
        started[0].kill()
        started[0].wait()
        test(f"a process still there at the end that {'is on its way out: no false alarm' if secs == 1 else 'stays: the run is refused, the process ended'}", over and re.search(pattern, said), said)


def edited(build, test):
    """The runner is edited while it records: the pass belongs to the code that ran, not to the edit."""
    os.makedirs(f"{HERE}/.out", exist_ok=True)
    copy_of = tempfile.mkdtemp(prefix="edited-", dir=f"{HERE}/.out")
    try:
        for f in {*runs.CODE, "run.py", "window_relay.c"}:
            shutil.copy(f"{HERE}/{f}", copy_of)
        os.mkdir(f"{copy_of}/cases")
        shutil.copy(f"{HERE}/cases/trash_and_restore.toml", f"{copy_of}/cases")
        with open(f"{copy_of}/runs.py") as f:
            before = f.read()

        def listed():
            return subprocess.run([sys.executable, f"{copy_of}/run.py", "--list"], capture_output=True, text=True).stdout.split()[1]
        p = subprocess.Popen([sys.executable, f"{copy_of}/run.py", "--v1-build", build, "--all", "--record"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        said = []
        for line in p.stdout:
            said.append(line)
            if line.startswith("isolation:"):  # the sandboxed half runs, from its own copy
                with open(f"{copy_of}/runs.py", "w") as f:
                    f.write(before + "# edited\n")
        p.wait()
        after = listed()
        with open(f"{copy_of}/runs.py", "w") as f:
            f.write(before)
        test("a runner edited while it records gets no pass; the one that ran has it", p.returncode == 0 and (after, listed()) == ("stale", "v1"), (after, listed(), "".join(said)[-800:]))
    finally:
        shutil.rmtree(copy_of)


def innocent(build, test):
    """An editor of the user's has a file of a running scenario open: the run fails, the editor lives."""
    name, theirs = f"held-{os.getpid()}", []
    raw = {"title": "t", "domain": "t", "step": [{"write": {f"$project/{name}": "x"}}, {"files": {f"$project/{name}.held": {"exists": True}}}]}

    def editor():
        found = wait(lambda: glob.glob(f"{os.path.realpath('/tmp')}/dhp-*/w/1/project/{name}"), 60)
        if found:
            theirs.append(subprocess.Popen([sys.executable, "-c", HOLD, found[0]]))
    t = threading.Thread(target=editor)
    t.start()
    try:
        run.outer(build, [{"name": "innocent", "raw": raw, "quiet": True}], 1, proof=False)
        said = "it was let through"
    except Refused as e:
        said = str(e)
    t.join()
    alive = bool(theirs) and theirs[0].poll() is None
    for p in theirs:
        p.kill()
        p.wait()
    test("someone else's process in a run's folder: the run is refused, the process left alone", alive and "left alone" in said and str(theirs[0].pid) in said, (alive, said))


# What a core could do beside what it was asked, or get wrong without a case noticing: (case, the
# action, which time, what is wrong, the plant). Each case must fail for it.
WRONG = [
    ("trash_and_restore", "delete, with undo", 1, "all else in the project is deleted too",
     {"also": {"run": ["sh", "-c", "find . -mindepth 1 -maxdepth 1 ! -name docs -exec rm -r {} +"]}}),
    ("delete_declined", "say no to the question", 1, "another file is deleted", {"also": {"run": ["sh", "-c", "find . -name '*.md' ! -name notes.md -delete"]}}),
    ("split_screen_survives", "put the terminal beside the agent", 1, "there is one pane too many", {"says": {"fact": "panes", "value": 3}}),
    ("agent_cannot_change_settings", "set the look", 2, "the refusal changes another setting", {"also": {"command": {"type": "set_reduce_motion", "on": False}}}),
    ("bell_says_who_needs_you", "type to Claude Code", 2, "the notice gives a wrong reason", {"says": {"fact": "why", "value": ["blocked"]}}),
    ("agent_sees_its_own_session", "look for other agents", 2, "agents reach those of another project",
     {"also": {"find": {"a": "projects[0].id", "b": "projects[1].id"}, "command": {"type": "set_project_memory_link", "project_id": "$a", "target_project_id": "$b", "linked": True}}}),
    ("agents_ask_each_other", "ask it", 1, "the raw question is typed into the other's terminal",
     {"also": {"with": {"text": "Which port does the API use?"}, "find": {"tab": "open_sessions[pi_session_id=$carol].tabs[0].id"}, "command": {"type": "send_text", "tab_id": "$tab", "text": "$text\r"}}}),
    ("service_restarts_and_stops", "stop the service", 1, "the other service is stopped too",
     {"also": {"find": {"id": {"ask": {"type": "service_list"}, "path": "services[name=Other].id"}}, "command": {"type": "service_stop", "id": "$id"}}}),
    ("skill_written_and_archived", "accept the skill", 1, "agents are given an empty skill",
     {"also": {"run": ["sh", "-c", "find $data/harness-skills -path '*release-notes/SKILL.md' | while read f; do chmod u+w \"$$f\"; : > \"$$f\"; done"]}}),
    ("skill_written_and_archived", "put the skill away", 1, "the skill is deleted for good", {"also": {"run": ["rm", "-rf", "$home/deckhand/skills/release-notes"]}}),
    ("unsaved_text_survives_crash", "restore the unsaved text", 1, "the saved file is overwritten", {"also": {"run": ["sh", "-c", "echo never saved >> a.txt"]}}),
    ("unsaved_text_survives_crash", "put text in the document", 1, "others can read the unsaved text",
     {"also": {"run": ["sh", "-c", "for i in $$(seq 100); do sleep 0.1; chmod 644 $data/recovery/* 2>/dev/null && exit; done"]}}),
]


def mutants(build, at_once, test):
    """For each case, a core on which one thing doesn't work: an action that answers "done" and does
    nothing, one at a time; saved state that is lost whenever the core goes down; and what WRONG says.
    The case must fail because an expectation isn't met (a Miss: a broken scenario proves nothing),
    and not before that step. Each also runs unbroken with the same short waits, and passes."""
    jobs, about = [], []
    for name in scenario.names():
        sc = scenario.Scenario(name, scenario.read_toml(f"{HERE}/cases/{name}.toml"))
        if sc.planned:
            continue
        plants = [(None, 0, {})]
        plants += [(f"{s['do']!r} does nothing", n, {"skip": n}) for n, s in enumerate(sc.steps, 1) if "do" in s]
        plants += [("nothing saved is there after a restart", 0, {"forget": True})] if any(s.get("core") in ("stop", "crash") for s in sc.steps) else []
        for case, do, nth, what, plant in WRONG:
            if case == name:
                n = [n for n, s in enumerate(sc.steps, 1) if s.get("do") == do][nth - 1]
                plants.append((what, n, {k: {"step": n, **v} for k, v in plant.items()}))
        for what, n, plant in plants:
            jobs.append({"name": name, "raw": sc.raw, "quiet": True, "plant": {"within": 6, **plant}})
            about.append((name, what, n))
    results, _ = run.outer(build, jobs, at_once, proof=False)
    wrong, kinds = [], collections.Counter()
    for (name, what, n), r in zip(about, results):
        at = re.search(r"\bstep (\d+) \(", r["error"])
        if what is None:
            wrong += [] if r["ok"] else [f"{name} fails unbroken: {r['error']}"]
            continue
        kinds[r["kind"] or "passed"] += 1
        if r["ok"]:
            wrong.append(f"{name} passes though {what} (step {n})")
        elif r["kind"] != "Miss" or not at or int(at[1]) < n:
            wrong.append(f"{name}, {what} (step {n}): fails for another reason ({r['kind']}): {r['error']}")
    print(f"     {sum(kinds.values())} plants in {len(scenario.names())} cases: " + ", ".join(f"{kinds[k]} {k}" for k in ("Miss", "Bad", "Trouble", "passed")))
    test("each case misses what it expects when any one of its actions does nothing, nothing is saved, or the core does what it shouldn't", not wrong, "\n     ".join(wrong))


MUTE = """#!%s -I
# A core that takes connections and never answers the window. DECKHAND_SCRIPT_FAIL_FAST DECKHAND_DATA_DIR DECKHAND_RUNTIME_DIR
import json, os, socket, sys, threading
run = sys.argv[sys.argv.index("--run") + 1]
s = socket.socket(socket.AF_UNIX)
s.bind(run + "/core.sock")
s.listen()
open(run + "/window.token", "w").write("t")
print(f"serve: pid {os.getpid()}, data, run\\nexport DECKHAND_SOCKET='{run}/core.sock' DECKHAND_TOKEN='t'", flush=True)
def talk(c):
    f = c.makefile("rw")
    for line in f:
        m = json.loads(line)
        if m.get("framed"):
            threading.Event().wait()
        f.write(json.dumps({"type": "result", "id": m["id"], "result": {"ok": True}}) + "\\n")
        f.flush()
while True:
    threading.Thread(target=talk, args=(s.accept()[0],), daemon=True).start()
""" % sys.executable


def hangs(test):
    """A core, the inner half, the keeper: whichever hangs, the run ends in time and leaves nothing."""
    job = [{"name": "hangs", "raw": good(), "quiet": True}]
    with tempfile.TemporaryDirectory() as build:
        for name in isolation.V1_PROGRAMS:
            with open(f"{build}/{name}", "w") as f:
                f.write(MUTE)
            os.chmod(f"{build}/{name}", 0o755)
        start = time.monotonic()
        (r,), _ = run.outer(build, job, 1, proof=False, limit=5)
        test("a core that never answers: the scenario is ended at its limit", re.search(r"not done after 5 s", r["error"]) and time.monotonic() - start < 40, r["error"])
        def under(base):
            return [c for _, _, c in isolation.processes().values() if base and base + "/" in c]
        for half, said_of_it in (("inner", "the runner hung"), ("keeper", "the sandboxed half hung")):
            seen, bases, during = [], [], []

            def freeze():
                ours = isolation.Tracker("")
                ours.seen[os.getpid()] = isolation.processes()[os.getpid()][1]

                def running():
                    live = ours.look()
                    bases[:] = [m[0] for m in [re.search(r"/\S*/dhp-\w+(?=/)", " ".join(live.values()))] if m]
                    return any("deckhand-core-serve serve" in c for c in live.values()) and [p for p, c in live.items() if f"runs.{half}(" in c]
                seen.extend(wait(running, 60) or [])
                during.extend(c for c in under(bases[0] if bases else "") if "deckhand-core-serve serve" in c)
                for pid in seen:
                    os.kill(pid, signal.SIGSTOP)
            t = threading.Thread(target=freeze)
            t.start()
            try:
                run.outer(build, job, 1, proof=False, limit=3, patience=12)
                said = "it was let through"
            except Refused as e:
                said = str(e)
            t.join()
            left = under(bases[0] if bases else "")
            test(f"a hung {half}: the run is ended, with all it started (its core was seen, and is gone)", seen and said_of_it in said and during and not left and not set(seen) & set(isolation.processes()), (seen, said, during, left))


def interrupted(build, test, sig, code):
    """The outer half is told to stop, or killed outright, in the middle: nothing is left, neither a process nor the folder."""
    p = subprocess.Popen([sys.executable, f"{HERE}/run.py", "--v1-build", build, "--case", "crash_keeps_terminal", "--runs", "2"], stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, start_new_session=True)
    said, base, deadline = [], None, time.monotonic() + 60
    ours = isolation.Tracker("")  # only what this run started: another parity run may be on
    ours.add(p.pid)
    for line in p.stdout:
        said.append(line)
        if "all of them ended when told to" in line or not MAC and "isolation" in line:
            break
    while not base and time.monotonic() < deadline and p.poll() is None:  # until a scenario's own core runs
        mine = [c for c in ours.look().values() if re.search(r"serve --run \S+/dhp-\w+/w/[12]/run", c)]
        base = re.search(r"--run (\S+/dhp-\w+)/w/", mine[0])[1] if mine else None
        time.sleep(0.02)
    p.send_signal(sig)
    said.append(p.communicate(timeout=60)[0])
    wait(lambda: base and not os.path.exists(base), 30)
    left = [c for _, _, c in isolation.processes().values() if base and base in c]
    test(f"{sig.name} in the middle leaves nothing running", p.returncode == code and base and not left and not os.path.exists(base), (p.returncode, base, left, "".join(said)[-800:]))
    for f in glob.glob(f"{HERE}/.canary-{p.pid}"):  # the canaries' targets, outside the sandbox: a killed one can't remove them
        os.remove(f)
    for f in glob.glob(f"{os.path.realpath('/tmp')}/dhp-out-{p.pid}-*"):
        shutil.rmtree(f)
