"""Runs scenarios on v1 and decides what passed (all of it is in a scenario's digest).

  outer    outside the sandbox: takes a private copy of the build, starts the keeper, checks what is left
  keeper   in the sandbox: starts the inner half, ends it if it hangs, and ends every process of the run
  inner    in the sandbox: proves the isolation, then runs the scenarios
"""
import concurrent.futures
import json
import os
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback

import isolation
import scenario
import v1
from isolation import HERE, MAC, RUN, Refused, Tracker

KEPT_LOGS = f"{HERE}/.out"
CODE = ("runs.py", "scenario.py", "isolation.py", "v1.py", "v2.py", "agent.py", "howto-v1.toml", "howto-v2.toml", "window_relay.c")
LIMIT = 180  # seconds a scenario may take in all, a hung core included
PATIENCE = 90  # seconds past that without a sign of life: the inner half itself hangs


# ---- the outer half ----

def outer(build, jobs, at_once, proof=True, raw=False, say=lambda *a: print(*a, flush=True), limit=LIMIT, patience=PATIENCE):
    """Runs jobs [{name, raw}] on the v1 build in a sandbox of its own. Returns (results, what ran:
    each program's hash, and "commit"). Without `proof` only the sandbox is proved, not v1 in it."""
    base = isolation.make_base()
    out = tempfile.mkdtemp(prefix=f"dhp-out-{os.getpid()}-", dir=os.path.dirname(base))  # canaries: outside the base
    near = f"{HERE}/.canary-{os.getpid()}"  # ...and one in the real home
    secret = secrets.token_hex(16)
    sweep = Tracker(base, secret=secret)
    listener = keep = None
    held, stopped, left, why = [], [], {}, ""

    def stop(sig, _):
        stopped.append(sig)
        if keep and keep.poll() is None:
            keep.send_signal(signal.SIGTERM)
        elif not keep:
            raise KeyboardInterrupt
    old = {s: signal.signal(s, stop) for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
    try:
        os.mkdir(f"{base}/runner")  # first of all: from here on an edit of these files changes nothing
        for f in CODE:
            shutil.copy(f"{HERE}/{f}", f"{base}/runner/{f}")
        ran = isolation.take_build(build, f"{base}/v1")
        held = isolation.slots(at_once)
        commit = "(unknown commit)"
        if os.path.exists(f"{base}/v1/v1-commit"):
            with open(f"{base}/v1/v1-commit") as f:
                commit = f.read().strip()
        say(f"v1 {commit} from {build}")
        for name, h in ran.items():
            say(f"  {name} sha256 {h}")
        relay = f"{base}/window_relay"
        if MAC:
            subprocess.run(["/usr/bin/clang", "-O1", "-Wall", "-o", relay, f"{base}/runner/window_relay.c"], check=True, env={"PATH": "/usr/bin:/bin"})
            subprocess.run(["/usr/bin/codesign", "-f", "-s", "-", "-i", "dev.deckhand.app", relay], check=True, capture_output=True)
        with open(near, "w") as f:
            f.write("canary\n")
        with open(f"{out}/claude", "w") as f:
            f.write("#!/bin/sh\nexit 0\n")
        os.chmod(f"{out}/claude", 0o755)
        listener = socket.socket(socket.AF_UNIX)
        listener.bind(f"{out}/s")
        listener.listen(8)
        subprocess.run([f"{out}/claude"], check=True)  # it runs out here, so its refusal inside means something
        with open(f"{base}/order.json", "w") as f:
            json.dump({"jobs": jobs, "at_once": len(held), "proof": proof, "raw": raw, "limit": limit, "patience": patience,
                       "outside": {"file": near, "exe": f"{out}/claude", "socket": f"{out}/s", "pid": os.getpid()}}, f)
        argv = _python(base, "keeper")
        if MAC:
            with open(f"{base}/profile.sb", "w") as f:
                f.write(isolation.profile(base))
            argv = ["/usr/bin/sandbox-exec", "-f", f"{base}/profile.sb", *argv]
        _alive(base)
        keep = subprocess.Popen(argv, cwd=base, env={"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": base, "LANG": "en_US.UTF-8", RUN: secret},
                                stdin=subprocess.DEVNULL, start_new_session=True)
        sweep.add(keep.pid)
        hung = _watch(keep, base, limit + 2 * patience, sweep)  # the keeper ends a hung run first; this is for a hung keeper
        if stopped:
            raise KeyboardInterrupt
        if hung:
            keep.kill()
            keep.wait()
            why = f"the sandboxed half hung: no sign of life for {limit + 2 * patience} s. "
            raise Refused(why)
        try:
            with open(f"{base}/results.json") as f:
                results = json.load(f)
        except FileNotFoundError:
            raise Refused(f"the sandboxed half ended with exit code {keep.returncode} and no results")
        if "refused" in results:
            raise Refused(results["refused"])
        for r in results["runs"]:
            if not r["ok"]:
                logs = f"{KEPT_LOGS}/{r['name']}"
                shutil.rmtree(logs, ignore_errors=True)
                shutil.copytree(f"{r['world']}/log", logs)
                r["logs"] = logs
        return results["runs"], {**ran, "commit": commit}
    finally:
        if keep and keep.poll() is None:
            keep.terminate()
            try:
                keep.wait(30)
            except subprocess.TimeoutExpired:
                keep.kill()
                keep.wait()
        if keep:
            left = sweep.left()
            if left:
                sweep.end()
        if listener:
            listener.close()
        strangers = sweep.strangers
        shutil.rmtree(base, ignore_errors=True)
        shutil.rmtree(out, ignore_errors=True)
        if os.path.exists(near):
            os.remove(near)
        for s, h in old.items():
            signal.signal(s, h)
        for lock in held:
            lock.close()
        if left:
            raise Refused(f"{why}processes were left running (ended now): {left}")
        if strangers:
            raise Refused(f"processes that aren't this run's have files of it open, so nothing here is sure (left alone): {strangers}")
        if keep:
            say("nothing left running (checked from outside the sandbox)")


def _python(base, half):
    return [sys.executable, "-I", "-c", f"import sys; sys.path.insert(0, {base + '/runner'!r}); sys.dont_write_bytecode = True; import runs; runs.{half}({base!r})"]


def _alive(base):
    with open(f"{base}/alive", "w"):
        pass


def _watch(p, base, patience, track, parent=None):
    """Waits for p to end, keeping sight of what it starts. True: no sign of life for that long, or
    our own `parent` is gone."""
    while p.poll() is None:
        track.look()
        if parent and os.getppid() != parent:
            return True
        if time.time() - os.stat(f"{base}/alive").st_mtime > patience:
            return True
        try:
            p.wait(0.5)
        except subprocess.TimeoutExpired:
            pass
    return False


# ---- in the sandbox ----

def _finish(base, result):
    with open(f"{base}/results.new", "w") as f:
        json.dump(result, f)
    os.replace(f"{base}/results.new", f"{base}/results.json")


def keeper(base):
    parent = os.getppid()
    with open(f"{base}/order.json") as f:
        order = json.load(f)
    p = subprocess.Popen(_python(base, "inner"), cwd=base, stdin=subprocess.DEVNULL, start_new_session=True)
    stopped = []

    def stop(sig, _):
        stopped.append(sig)
        p.send_signal(signal.SIGTERM)
    signal.signal(signal.SIGTERM, stop)
    track = Tracker(base)
    track.add(p.pid)
    patience = order["limit"] + order["patience"]
    hung = _watch(p, base, patience, track, parent)
    if hung:
        _alive(base)  # the keeper itself is well: the outer half gives it time to clean up
        p.kill()
        p.wait()
    left = track.look(files=True) if hung else track.left()
    if left:
        track.end(5)
    if os.getppid() != parent:  # the outer half was killed: no one else is left to clean up
        shutil.rmtree(base, ignore_errors=True)
        sys.exit(1)
    if hung:
        _finish(base, {"refused": f"the runner hung: no sign of life for {patience} s. It and what it had started were ended: {left}"})
    elif left and not stopped:
        _finish(base, {"refused": f"processes were left running (ended now): {left}"})
    sys.exit(130 if stopped else p.returncode if p.returncode >= 0 else 1)


def inner(base):
    sys.stdout.reconfigure(line_buffering=True)
    os.umask(0o022)  # the usual one, whatever the caller's: modes are among what scenarios compare
    with open(f"{base}/order.json") as f:
        order = json.load(f)
    if order["raw"]:
        scenario.SHORT = 1 << 30
    drivers, lock, stopping = {}, threading.Lock(), threading.Event()

    def stop(*_):
        stopping.set()
        for d in list(drivers.values()):
            d.track.end(5)
        os._exit(130)
    signal.signal(signal.SIGTERM, stop)

    os.makedirs(f"{base}/w")
    try:
        print("isolation:")
        for line in isolation.canaries(base, order["outside"]) if MAC else ["no sandbox on this system: the environment rule alone"]:
            print("  " + line)
        for line in v1.preflight(f"{base}/w/0", f"{base}/v1", f"{base}/window_relay") if order["proof"] else ():
            print("  " + line)
    except Exception as e:
        log = f"{base}/w/0/run/core.log"
        tail = open(log, errors="replace").read()[-1500:] if os.path.exists(log) and not isinstance(e, Refused) else ""
        return _finish(base, {"refused": f"{e if isinstance(e, Refused) else traceback.format_exc()}{tail}\nNo scenario was run."})

    def one(n, job):
        world = f"{base}/w/{n}"
        _alive(base)
        lines, start, error, kind, late, digest = [], time.monotonic(), "", "", [], ""
        d = v1.Driver(world, f"{base}/v1", f"{base}/window_relay", lines.append)
        drivers[n] = d

        def overdue():
            late.append(True)
            d.abandon()
        clock = threading.Timer(order["limit"], overdue)
        clock.daemon = True
        clock.start()
        try:
            sc = scenario.Scenario(job["name"], job["raw"])
            digest = sc.digest()  # of this copy: the code that runs it
            d.start()
            scenario.run(sc, "v1", d, world, lines.append, job.get("plant"))
        except (scenario.Miss, scenario.Bad, v1.Trouble) as e:
            error, kind = str(e), type(e).__name__
        except Exception:
            error, kind = traceback.format_exc(), "Trouble"
        if stopping.is_set():
            return
        clock.cancel()
        try:
            forced = d.close()
            for wrong in (f"these didn't end when told to, and had to be killed: {forced}" if forced else "",
                          f"processes that aren't this run's have files of it open (left alone): {d.track.strangers}" if d.track.strangers else "", *d.verdict()):
                if wrong and not error:
                    error, kind = wrong, "Trouble"
        except Exception:
            error, kind = error or traceback.format_exc(), kind or "Trouble"
        if late:
            error, kind = f"not done after {order['limit']} s, so it was ended (does the core hang?): {error}", "Trouble"
        r = {"name": job["name"], "ok": not error, "error": error, "kind": kind, "log": lines, "world": world, "digest": digest, "seconds": round(time.monotonic() - start, 1)}
        if error:
            os.makedirs(f"{world}/log", exist_ok=True)
            for f in ("run/core.log", "run/holder.log", "data/commands.log"):
                if os.path.exists(f"{world}/{f}"):
                    shutil.copy(f"{world}/{f}", f"{world}/log/")
            with open(f"{world}/log/steps.txt", "w") as f:
                f.write("\n".join([*lines, error, ""]))
        else:
            shutil.rmtree(world, ignore_errors=True)
        _alive(base)
        with lock:
            drivers.pop(n, None)
            if not job.get("quiet"):
                print(f"{'ok  ' if r['ok'] else 'FAIL'} {r['name']} ({r['seconds']} s)" + ("" if r["ok"] else f"\n     {error}"))
                if job.get("verbose"):
                    print("\n".join(lines))
        return r
    with concurrent.futures.ThreadPoolExecutor(order["at_once"]) as pool:
        done = list(pool.map(one, range(1, len(order["jobs"]) + 1), order["jobs"]))
    _finish(base, {"runs": done})


def passed(name, runs):
    """Whether a scenario passed: it ran, and every time."""
    mine = [r for r in runs if r["name"] == name]
    return bool(mine) and all(r["ok"] for r in mine)
