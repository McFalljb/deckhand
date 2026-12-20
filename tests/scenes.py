#!/usr/bin/env python3
"""Runs test-mode scenes (tests/scripts/*.sh) in parallel: docs/TESTING.md.

Which scenes (tests/scenes.txt lists them, with their areas, tags and typical times):
  NAME...           those scenes
  --all             every required and full scene (not the manual tools, never a paid one)
  --required        the required ones (what CI runs on main)
  --pr-smoke        the quick non-CEF subset of required scenes (what CI runs on native PRs)
  --changed [BASE]  the scenes whose areas hold a file changed since BASE (default: main's merge
                    base), committed or not, plus the smoke scenes. An @core file (main.odin,
                    commands.odin...) adds the required scenes and the scenes whose area names
                    its changed lines mention (browser_..., claude_...); a large @core change
                    (over CORE_MAX_LINES lines) or an @all file (the build, the script engine,
                    this runner) runs everything
  --area PATH       the scenes whose areas cover PATH (a file, or a folder prefix such as src/native)
  --shard I/N       of those, shard I of N (balanced by the typical times)
  --ci              leave out the scenes tagged noci
  --separate-core   run them with the core as another process (DECKHAND_SEPARATE_CORE=1, the
                    background core: docs/plans/background-core.md M4; the app's default too),
                    leaving out the scenes tagged inproc
  --in-process      run them with the core in the window's process (DECKHAND_SEPARATE_CORE=0:
                    the old path, still a setting). Unless --in-process, the cores and holders a
                    scene leaves running are killed after it (core_sweep)

It builds once (./build.sh and ./build.sh fake-app; skipped when both are newer than every file
they are built from; --build to build anyway, --no-build to skip: each scene still refuses a stale
build/deckhand), runs -j scenes at a time (scenes that share a lock tag one at a time,
--cef-jobs Chromium scenes at a time), retries a failed scene once and reports it as FLAKY if
the retry passes, then prints a table: result, time, log. Each scene stops at its first failed
check or wait (DECKHAND_SCRIPT_FAIL_FAST=1; --no-fail-fast to run every line) and is killed after
its timeout (3x its typical time, at least 120 s; --timeout to set one for all); a failed or
killed scene says which script line it was on (build/scenes/<scene>.step). Logs: build/scenes/<scene>.log (the
first, failed attempt of a retried scene: <scene>.1.log). Exit status 1 if a scene failed both
times; flaky scenes do not fail the run (--strict: they do).

Never starts a real pi or claude: every scene uses fakes, and paid scenes are refused.
Other commands: --list (the scenes and why they would run), --check-map (every source file is in
some scene's areas, in @all or in @unit; every area glob matches a file).
"""
import argparse
import fnmatch
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA = os.path.join(ROOT, "tests", "scenes.txt")
LOGS = os.path.join(ROOT, "build", "scenes")
TIMES = os.path.join(ROOT, "build", "scene-times.json")
LOCKS = ("test-data", "test-trash")
TAGS = {"smoke", "pr-smoke", "cef", "alone", "noci", "idle", "inproc"} | set(LOCKS)
TIERS = ("required", "full", "manual", "paid")
GHA = os.environ.get("GITHUB_ACTIONS") == "true"
IDLE_JOBS = 2  # idle scenes at a time, beside the -j others
# The memory budget (total RSS of the runner's process group, as a memory guard counts it): what a
# scene grows to (a busy Chromium scene 0.6-1.1 GB, an idle one ~0.6, any other ~0.17), and for
# how long after its start it may still be growing (counted at that size meanwhile)
MEM_NEED = {"cef": 1.0 * 2**30, "idle": 0.6 * 2**30, "other": 0.2 * 2**30}
MEM_YOUNG = 20.0
# a scene is killed after max(TIMEOUT_MIN, TIMEOUT_X * its typical time) (--timeout: one for all)
# (SCENE_TIMEOUT_X: CI's slower runners use more)
TIMEOUT_X, TIMEOUT_MIN = float(os.environ.get("SCENE_TIMEOUT_X", "3")), 120
# an @core change of more lines than this runs everything (a refactor, not an edit)
CORE_MAX_LINES = 300


class Scene:
    def __init__(self, name, tier, tags, secs, areas, command):
        self.name, self.tier, self.tags, self.secs, self.areas = name, tier, tags, secs, areas
        self.command = command or f"tests/scripts/{name}.sh"
        self.why = ""

    def covers(self, path):
        return any(fnmatch.fnmatchcase(path, a) for a in self.areas)


def load():
    scenes, special = [], {}
    with open(DATA, encoding="utf-8") as fh:
        for n, line in enumerate(fh, 1):
            line = line.split("#", 1)[0] if line.lstrip().startswith("#") else line
            if not line.strip():
                continue
            cols = [c.strip() for c in line.rstrip("\n").split("|")]
            cols += [""] * (6 - len(cols))
            name, tier, tags, secs, areas, command = cols[:6]
            if name.startswith("@"):
                special.setdefault(name, []).extend(areas.split())
                continue
            if tier not in TIERS:
                sys.exit(f"scenes.txt:{n}: {name}: tier {tier!r} is not one of {', '.join(TIERS)}")
            tagset = {t for t in tags.replace(",", " ").split()}
            if tagset - TAGS:
                sys.exit(f"scenes.txt:{n}: {name}: unknown tags {', '.join(sorted(tagset - TAGS))}")
            scenes.append(Scene(name, tier, tagset, float(secs or 30), areas.split(), command))
    names = [s.name for s in scenes]
    dup = {x for x in names if names.count(x) > 1}
    if dup:
        sys.exit(f"scenes.txt: listed twice: {', '.join(sorted(dup))}")
    return scenes, special


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True, check=True).stdout


def changed_files(base):
    if not base:
        for ref in ("origin/main", "main"):
            try:
                base = git("merge-base", "HEAD", ref).strip()
                break
            except subprocess.CalledProcessError:
                continue
        else:
            sys.exit("scenes: no main or origin/main to compare with: give --changed BASE")
    files = set(git("diff", "--name-only", base).split())  # committed since base, and uncommitted
    files |= set(git("ls-files", "--others", "--exclude-standard").split())
    return base, sorted(files)


CASE_RE = re.compile(r"^\s*case\s+([^:]+):")
PROC_RE = re.compile(r"^\s*(\w+)\s*::\s*(?:proc|struct|enum|union)\b")
# Overly generic single-word stems that appear across unrelated core edits (e.g. `file_path`,
# `frame`, `title`, `pane` in main.odin/ui.odin); scenes using these files are still selected
# directly whenever those files change, just not via incidental mentions in @core diffs.
GENERIC_STEMS = frozenset({
    "file", "home", "frame", "frames", "change", "pane", "title", "action",
    "actions", "term", "socket", "state", "toast", "tab", "row", "text",
    "view", "line", "path", "dir", "name", "list", "menu", "mode", "open",
    "close", "copy", "drop", "edit", "save", "load", "send", "read", "run",
    "wait", "time", "size", "type", "kind", "info", "data", "core",
    "main", "app", "ui", "log", "err", "cmd", "key", "pos", "box",
    "bar", "win",
})


def strip_comment(line):
    """Strip a `//` line comment outside double-quoted or backtick strings."""
    out, i, n, q = [], 0, len(line), None
    while i < n:
        c = line[i]
        if q:
            out.append(c)
            if c == "\\" and q != "`" and i + 1 < n:
                out.append(line[i + 1])
                i += 2
                continue
            if c == q:
                q = None
            i += 1
        elif c in ('"', "`"):
            q = c
            out.append(c)
            i += 1
        elif c == "/" and i + 1 < n and line[i + 1] == "/":
            break
        else:
            out.append(c)
            i += 1
    return "".join(out)


def _narrow_pair(old, new, seps=";?"):
    """For a 1-line edit, keep only the clause(s) around the changed span so adding one item to
    a one-line dispatch/ternary does not mention unrelated siblings on the same line."""
    i, n = 0, min(len(old), len(new))
    while i < n and old[i] == new[i]:
        i += 1
    j = 0
    while j < n - i and old[len(old) - 1 - j] == new[len(new) - 1 - j]:
        j += 1

    def slice_clause(s, lo, hi):
        while lo > 0 and s[lo - 1] not in seps:
            lo -= 1
        while hi < len(s) and s[hi] not in seps:
            hi += 1
        return s[lo:hi]

    a, b = slice_clause(old, i, len(old) - j), slice_clause(new, i, len(new) - j)
    if not re.search(r"[A-Za-z_][A-Za-z0-9_]*", a + " " + b):
        return old, new
    return a, b


def enclosing_names(lines, lineno, skip_self_case=False):
    """The case labels and the proc (or type) around line lineno (1-based) of a file's lines,
    lower-case: an edit in a command's body names its command (case Worktree_Remove:).
    Stops at top-level `}` and skips `case` labels inside already-closed nested blocks."""
    names, case_seen, closed_indent = [], False, None
    for i, ln in enumerate(reversed(lines[:max(0, lineno)])):
        s = ln.lstrip()
        if not s or s.startswith("//"):
            continue
        indent = len(ln) - len(s)
        if i > 0 and s.startswith("}"):
            if indent == 0:
                break
            closed_indent = indent if closed_indent is None else min(closed_indent, indent)
            continue
        m = CASE_RE.match(ln)
        if m and not case_seen and (closed_indent is None or indent < closed_indent):
            if not (i == 0 and skip_self_case):
                names += [w.strip().lower() for w in m.group(1).split(",") if w.strip()]
            case_seen = True
            continue
        m = PROC_RE.match(ln)
        if m:
            names.append(m.group(1).lower())
            break
    return names


def core_changes(base, files):
    """The changed lines (added or removed, lower-case, comments stripped) of these files since
    base, with the names of the cases and procs they are in, and the number of changed lines."""
    out, n = [], 0
    for f in files:
        try:
            diff = git("diff", "-U0", base, "--", f)
        except subprocess.CalledProcessError:
            diff = ""
        path = os.path.join(ROOT, f)
        try:
            lines = open(path, errors="replace").read().split("\n")
        except OSError:
            lines = []
        if not diff.strip() and lines:  # untracked: all of it
            diff = "\n".join("+" + ln for ln in lines)
        dels, adds, hline = [], [], None

        def flush_hunk():
            if not dels and not adds and hline is None:
                return
            case_label_edit = False
            if len(dels) == 1 and len(adds) == 1:
                md, ma = CASE_RE.match(dels[0]), CASE_RE.match(adds[0])
                if md and ma and dels[0][md.end():] == adds[0][ma.end():]:
                    case_label_edit = True
                    a, b = _narrow_pair(dels[0], adds[0], seps=",;:{}")
                else:
                    a, b = _narrow_pair(dels[0], adds[0])
                out.append(a.lower())
                out.append(b.lower())
            else:
                for x in dels + adds:
                    out.append(x.lower())
            if hline is not None:
                out.extend(enclosing_names(lines, hline, skip_self_case=case_label_edit))
            dels.clear()
            adds.clear()

        for ln in diff.splitlines():
            m = re.match(r"@@ -\d+(?:,\d+)? \+(\d+)", ln)
            if m:
                flush_hunk()
                hline = int(m.group(1))
            elif ln.startswith("-") and not ln.startswith("---"):
                dels.append(strip_comment(ln[1:]))
                n += 1
            elif ln.startswith("+") and not ln.startswith("+++"):
                adds.append(strip_comment(ln[1:]))
                n += 1
        flush_hunk()
    return "\n".join(out), n


def core_pick(s, text):
    """The first of s's area names that text mentions, or None."""
    return next((m for m in area_stems(s) if mentions(text, m)), None)


def area_stems(s):
    """What a scene's src/ areas are called in code: src/browser*.odin -> browser, src/app_tab.odin
    -> app_tab; generic/short single-word stems left out."""
    stems = []
    for g in s.areas:
        if not g.startswith("src/") or g.startswith("src/native/"):
            continue
        b = os.path.basename(g).split(".")[0].rstrip("*_")
        if b.startswith("ui_"):
            b = b[3:]
        if len(b) < 4 or "*" in b:
            continue
        if b in GENERIC_STEMS:
            continue
        if b not in stems:
            stems.append(b)
    return stems


def mentions(text, stem):
    """stem matches a whole identifier or an underscore-delimited identifier token (`stem`,
    `stem_...`, `..._stem`, e.g. claude in new_claude_session, worktree in worktree_remove),
    singular or plural (unless the singular is a generic stem), never a bare substring (pane
    does not match panel_action)."""
    forms = {stem}
    if stem.endswith("s") and len(stem) > 4 and stem[:-1] not in GENERIC_STEMS:
        forms.add(stem[:-1])
    return any(re.search(r"(?<![a-z0-9])" + re.escape(f) + r"(?![a-z0-9])", text) for f in forms)


def select(a, scenes, special):
    by_name = {s.name: s for s in scenes}
    for s in scenes:
        s.why = ""
    if a.names:
        out = []
        for n in a.names:
            s = by_name.get(n)
            if not s:
                sys.exit(f"scenes: no scene {n!r} in tests/scenes.txt (--list shows them)")
            s.why = "named"
            out.append(s)
    elif a.changed is not None or a.area:
        if a.area:
            files, label = list(a.area), "area " + " ".join(a.area)
        else:
            base, files = changed_files(a.changed or None)
            label = f"changed since {base[:12]}"
        everything = [f for f in files if any(fnmatch.fnmatchcase(f, g) for g in special.get("@all", []))]
        core = [f for f in files if f not in everything and any(fnmatch.fnmatchcase(f, g) for g in special.get("@core", []))]
        core_why = {}  # scene name -> why an @core change selects it
        if core and not everything:
            if a.area:
                everything = [core[0]]
            else:
                text, n = core_changes(base, core)
                if n > CORE_MAX_LINES:
                    everything = [f"{core[0]} ({n} lines changed in core files)"]
                else:
                    for s in scenes:
                        if s.tier == "required":
                            core_why[s.name] = f"{core[0]} (required)"
                        else:
                            stem = core_pick(s, text)
                            if stem:
                                core_why[s.name] = f"{core[0]} mentions {stem}"
        out = []
        for s in scenes:
            if s.tier not in ("required", "full"):
                continue
            hits = [f for f in files if s.covers(f) or any(g.startswith(f.rstrip("/") + "/") for g in s.areas)]
            if everything:
                s.why = f"{everything[0]} (every scene)"
            elif hits:
                s.why = hits[0] + (f" +{len(hits) - 1}" if len(hits) > 1 else "")
            elif s.name in core_why:
                s.why = core_why[s.name]
            elif "smoke" in s.tags and not a.area:
                s.why = "smoke"
            if s.why:
                out.append(s)
        unmapped = [f for f in files if f.startswith(("src/", "tests/scripts/", "integrations/", "tools/"))
                    and not any(s.covers(f) or any(g.startswith(f.rstrip("/") + "/") for g in s.areas) for s in scenes)
                    and not any(fnmatch.fnmatchcase(f, g) for g in special.get("@all", []) + special.get("@core", []) + special.get("@unit", []))]
        print(f"scenes: {label}: {len(files)} files", file=sys.stderr)
        if unmapped:
            print("scenes: no scene covers: " + " ".join(unmapped) + " (add it to tests/scenes.txt)", file=sys.stderr)
    else:
        tiers = ("required",) if a.required or a.pr_smoke else ("required", "full")
        out = [s for s in scenes if s.tier in tiers and (not a.pr_smoke or "pr-smoke" in s.tags)]
        for s in out:
            s.why = "pr-smoke" if a.pr_smoke else s.tier
    if a.ci:
        out = [s for s in out if "noci" not in s.tags]
    if a.separate_core:  # what they test is the core in the window's process
        left = [s.name for s in out if "inproc" in s.tags]
        if left:
            print(f"scenes: --separate-core leaves out {' '.join(left)} (tagged inproc)", file=sys.stderr)
        out = [s for s in out if "inproc" not in s.tags]
    paid = [s.name for s in out if s.tier == "paid"]
    if paid:
        sys.exit(f"scenes: {', '.join(paid)} start a real pi on paid models: never from this runner "
                 "(docs/DEVELOPING.md, \"Test mode and scenes\")")
    if a.shard:
        i, n = (int(x) for x in a.shard.split("/"))
        if not 1 <= i <= n:
            sys.exit("scenes: --shard I/N with 1 <= I <= N")
        bins = [[0.0, []] for _ in range(n)]
        for s in sorted(out, key=lambda s: (-s.secs, s.name)):
            b = min(bins, key=lambda b: b[0])
            b[0] += s.secs
            b[1].append(s)
        out = bins[i - 1][1]
    return out


def check_map(scenes, special):
    tracked = git("ls-files").split()
    src = [f for f in tracked if f.startswith(("src/", "integrations/", "tools/", "tests/scripts/"))
           and not f.endswith((".md",))]
    globs = special.get("@all", []) + special.get("@core", []) + special.get("@unit", [])
    bad = 0
    for f in src:
        if not (any(s.covers(f) for s in scenes) or any(fnmatch.fnmatchcase(f, g) for g in globs)):
            if f.startswith("tests/scripts/") and not f.endswith((".sh", ".txt", ".py")):
                continue
            print(f"no scene, @all, @core or @unit covers {f}")
            bad += 1
    for s in scenes:
        for g in s.areas:
            if not any(fnmatch.fnmatchcase(f, g) for f in tracked):
                print(f"{s.name}: area {g} matches no file")
                bad += 1
        cmd = s.command.split()
        script = next((c for c in cmd if c.startswith("tests/scripts/")), None)
        if script and not os.path.exists(os.path.join(ROOT, script)):
            print(f"{s.name}: {script} does not exist")
            bad += 1
    for sh in sorted(f for f in tracked if f.startswith("tests/scripts/") and f.endswith(".sh")):
        if not any(sh in s.command.split() for s in scenes) and sh not in (
                "tests/scripts/fresh-build.sh", "tests/scripts/claude-stub.sh", "tests/scripts/fake-bridge.sh",
                "tests/scripts/fake-fish.sh", "tests/scripts/fake-install.sh", "tests/scripts/text-sample.sh",
                "tests/scripts/install-test.sh"):  # (build.sh test runs it, not a scene)
            print(f"{sh} is not in tests/scenes.txt")
            bad += 1
    print(f"check-map: {bad} problem(s)")
    return bad == 0


def scene_core(cmd, root=ROOT):
    """(--run dir, --data dir) when cmd is a background core or session holder of a scene's: this
    checkout's program, with its data under build/ (a scene's build/<name>/..., test mode's
    build/test-data). None otherwise: a Deckhand the developer runs from this checkout's build
    (./build.sh run) keeps its own data dir, and its core and holder are never the runner's to kill."""
    m = re.search(r"deckhand-core(?:-serve)? (?:serve|hold) --run (.+?) --data (.+?)(?: --|$)", cmd)
    if not m or root not in cmd:
        return None
    run, data = m.group(1), m.group(2)
    if not os.path.normpath(os.path.join(root, data)).startswith(os.path.join(root, "build") + os.sep):
        return None
    return run, data


def core_procs():
    """This checkout's scenes' background cores and session holders (deckhand-core-serve serve,
    deckhand-core hold; scene_core): {pid: (their --run dir, --data dir)}. Started with setsid,
    they leave the runner's process group."""
    out = subprocess.run(["ps", "-axww", "-o", "pid=,command="], capture_output=True, text=True).stdout
    found = {}
    for line in out.splitlines():
        pid, _, cmd = line.strip().partition(" ")
        if (dirs := scene_core(cmd)) is not None:
            found[int(pid)] = dirs
    return found


def core_sweep(scene=None, rt_dir=None):
    """Kills the cores and holders a scene left (its data under build/<name>, or build/test-data
    for a scene that holds that lock, one at a time; or a runtime dir the scene removed or this
    attempt's short rt_dir), or, with no scene, all of them; returns how many. A core runs on
    after its window quits (as with the user's)."""
    n = 0
    dirs = [scene.name] + (["test-data"] if "test-data" in scene.tags else []) if scene else []
    mine = [os.path.join(ROOT, "build", d) for d in dirs]
    rt_dirs = {rt_dir, os.path.realpath(rt_dir)} if rt_dir else set()
    for pid, (run, data) in core_procs().items():
        in_rt = any(run == d or run.startswith(d + "/") for d in rt_dirs)
        if scene and os.path.isdir(run) and not in_rt and not any(data == d or data.startswith(d + "/") for d in mine):
            continue
        try:
            os.kill(pid, signal.SIGKILL)
            n += 1
        except ProcessLookupError:
            pass
    return n


def kill_tree(p, fh):
    """Find descendants while the child is unreaped. Always stop and reap the child itself."""
    try:
        out = subprocess.run(["ps", "-axo", "pid=,ppid="], capture_output=True, text=True,
                             check=True, timeout=2).stdout
        children = {}
        for line in out.splitlines():
            pid, parent = map(int, line.split())
            if pid > 1 and pid != p.pid:
                children.setdefault(parent, []).append(pid)
        tree = [p.pid]
        for pid in tree:
            tree.extend(children.get(pid, ()))
        for pid in reversed(tree[1:]):
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            except OSError as e:
                fh.write(f"\n# scenes.py: could not kill descendant {pid}: {e}\n")
    except (OSError, subprocess.SubprocessError, ValueError) as e:
        fh.write(f"\n# scenes.py: descendant cleanup incomplete: {e}\n")
    finally:
        try:
            p.kill()
        finally:
            p.wait(timeout=2)


# What ./build.sh and ./build.sh fake-app build from (build.sh, bundle-app.sh, the #load-ed files;
# tests/scripts/fresh-build.sh checks most of it too): the build is skipped when every file here is
# older than the output and the list of files is the one the last build saw (a deleted or renamed
# file changes it: build/<output>.inputs)
APP_INPUTS = ["src", "tools/deckhand-cli", "integrations/claude-code", "integrations/pi/extensions",
              "integrations/pi/lib", "integrations/pi/skills", "integrations/pi/prompts", "integrations/pi/rules",
              "integrations/pi/extensions.json",
              "integrations/pi/package.json", "integrations/pi/README.md", "build.sh", "scripts/bundle-app.sh", "scripts/sign.sh",
              "scripts/fetch-cef.sh", "scripts/check-minos.sh", "scripts/cache-archive.sh",
              "scripts/build-sqlite.sh", "scripts/build-zstd.sh", "scripts/build-tree-sitter.sh", "scripts/build-web.sh", "scripts/entitlements",
              "assets", "vendor", "web/src", "web/tools", "web/build.mjs", "web/index.html", "web/package.json",
              "web/package-lock.json", "docs/GUIDE.md", "docs/PROTOCOL.md", "tests/markdown",
              "ui", "tools/deckhand-ui-host"]
FAKE_APP_INPUTS = ["tests/fake-app", "src/native/frames_macos.m", "scripts/check-minos.sh", "build.sh"]
# built into vendor/sokol-odin by build.sh itself: not inputs
GENERATED = ("_metal_release.a",)


def input_files(inputs):
    """Every file under inputs (relative paths, sorted; *_test.odin left out: not in the binary)."""
    out = []
    for top in inputs:
        path = os.path.join(ROOT, top)
        if os.path.isfile(path):
            out.append(top)
            continue
        for d, dirs, fs in os.walk(path):
            dirs[:] = [x for x in dirs if x != ".git"]
            out += [os.path.relpath(os.path.join(d, f), ROOT) for f in fs
                    if not f.endswith("_test.odin") and not f.endswith(GENERATED) and f != ".DS_Store"]
    return sorted(out)


def list_file(out):
    return os.path.join(ROOT, "build", os.path.basename(out) + ".inputs")


def stale_input(out, inputs):
    """Why out needs building: the first input newer than it, a changed file list, or no out; ""
    when out is fresh."""
    try:
        built = os.stat(os.path.join(ROOT, out)).st_mtime
    except OSError:
        return f"no {out}"
    files = input_files(inputs)
    try:
        with open(list_file(out)) as fh:
            last = fh.read().split("\n")
    except OSError:
        last = None
    if last != files:
        return "its list of source files changed" if last is not None else "no record of its sources"
    for f in files:
        try:
            if os.stat(os.path.join(ROOT, f)).st_mtime > built:
                return f
        except OSError:
            return f
    return ""


def record_inputs(out, inputs):
    try:
        with open(list_file(out), "w") as fh:
            fh.write("\n".join(input_files(inputs)))
    except OSError:
        pass


def mem_need(s):
    if "cef" in s.tags:
        return MEM_NEED["idle" if "idle" in s.tags else "cef"]
    return MEM_NEED["other"]


def last_step(name):
    """The script line the scene was on (DECKHAND_SCRIPT_STEP: src/autotest.odin), or ""."""
    try:
        with open(os.path.join(LOGS, name + ".step"), errors="replace") as fh:
            return fh.read().strip()
    except OSError:
        return ""


class Runner:
    def __init__(self, scenes, jobs, cef_jobs, retries, timeout, mem_budget=0, fail_fast=True, last=None, budget=0.0,
                 core_env="", fresh_checked=False):
        self.pending = list(scenes)
        self.core_env = core_env  # DECKHAND_SEPARATE_CORE per attempt ("": the app's default, separate)
        self.fresh_checked = fresh_checked  # runner already checked/built build/deckhand once
        self.separate = core_env != "0"  # core_sweep after each attempt
        self.budget, self.t0 = budget, time.monotonic()  # seconds for the whole run (0: none)
        self.jobs, self.cef_jobs, self.retries, self.timeout = jobs, cef_jobs, retries, timeout
        self.fail_fast, self.last = fail_fast, last or {}
        self.mem_budget = mem_budget  # bytes; 0: no budget
        self.rss, self.started_at = 0, {}
        self.running = {}  # name -> Scene
        self.unconfirmed = set()  # child exit not confirmed: no more launches, even on a soft tier
        self.results = {}  # name -> dict
        self.cv = threading.Condition()
        self.order = []

    def can_start(self, s):
        # idle scenes (an idle period is what they test: browser-rlz, browser-netpolicy) sleep most
        # of their run: they take no -j slot (a Chromium slot still: its memory), at most IDLE_JOBS
        busy = [r for r in self.running.values() if "idle" not in r.tags]
        if "idle" in s.tags:
            if sum("idle" in r.tags for r in self.running.values()) >= IDLE_JOBS:
                return False
        elif len(busy) >= self.jobs:
            return False
        if self.running and ("alone" in s.tags or any("alone" in r.tags for r in self.running.values())):
            return False
        for lock in LOCKS:
            if lock in s.tags and any(lock in r.tags for r in self.running.values()):
                return False
        if "cef" in s.tags and sum("cef" in r.tags for r in self.running.values()) >= self.cef_jobs:
            return False
        # the memory budget: what runs now, what the scenes started lately may still grow to, and
        # what this one will take (one scene alone always starts)
        if self.mem_budget and self.running:
            now = time.monotonic()
            young = sum(mem_need(r) for r in self.running.values() if now - self.started_at.get(r.name, 0) < MEM_YOUNG)
            if self.rss + young + mem_need(s) > self.mem_budget:
                return False
        return True

    def remaining(self):
        if self.unconfirmed:
            return 0
        return self.budget - (time.monotonic() - self.t0) if self.budget else float("inf")

    def attempt(self, s, name):
        t0 = time.monotonic()
        own = self.timeout or max(TIMEOUT_MIN, TIMEOUT_X * max(s.secs, self.last.get(s.name, 0)))
        step = os.path.join(LOGS, name + ".step")
        log = os.path.join(LOGS, name + ".log")
        rt_dir = None
        try:
            if not os.environ.get("DECKHAND_RUNTIME_DIR"):
                rt_dir = tempfile.mkdtemp(prefix="dks-", dir="/tmp")
            env = dict(os.environ, DECKHAND_SCRIPT_STEP=step, DECKHAND_SCRIPT_FAIL_FAST="1" if self.fail_fast else "0")
            if self.fresh_checked:
                env["DECKHAND_FRESH_CHECKED"] = "1"
            else:
                env.pop("DECKHAND_FRESH_CHECKED", None)
            if rt_dir:
                env["DECKHAND_RUNTIME_DIR"] = rt_dir
            if self.core_env:
                env.update(DECKHAND_SEPARATE_CORE=self.core_env)
            if self.separate:
                core_sweep(s)  # an earlier attempt's
            # Dispatch and setup (especially core_sweep) can exhaust the budget.
            if self.remaining() <= 0:
                return None, 0
            try:
                os.remove(step)
            except FileNotFoundError:
                pass
            with open(log, "w") as fh:
                fh.write(f"# {s.name}: {s.command}   (started {time.strftime('%H:%M:%S')}, load {os.getloadavg()[0]:.1f}, "
                         f"timeout {min(own, self.remaining()):.3g} s)\n")
                fh.flush()
                if self.remaining() <= 0:
                    try:
                        os.remove(log)
                    except FileNotFoundError:
                        pass
                    return None, 0
                # in the runner's process group: whatever stops or limits the runner (a CI timeout,
                # a memory guard) reaches the scenes too
                p = subprocess.Popen(["/bin/sh", "-c", "exec " + s.command], cwd=ROOT, stdout=fh,
                                     stderr=subprocess.STDOUT, env=env)
                try:
                    timeout = max(0, min(own, self.remaining()))  # launching also took time
                    rc = p.wait(timeout)
                except subprocess.TimeoutExpired:
                    rc = None
                finally:
                    try:
                        if p.returncode is None:
                            kill_tree(p, fh)
                    finally:
                        if p.returncode is None:
                            self.unconfirmed.add(s.name)
                        secs = time.monotonic() - t0
                        if self.separate and core_sweep(s, rt_dir):
                            fh.write("\n# scenes.py: killed the background cores and holders it left running\n")
                if rc is None:
                    rc = 124
                    fh.write(f"\n# scenes.py: killed after {secs:.2f} s (wait limit {timeout:.3g} s, "
                             f"{'the run budget (--max-minutes)' if self.budget and timeout < own else '--timeout' if self.timeout else f'{TIMEOUT_X:g}x its typical time, at least {TIMEOUT_MIN} s'})\n"
                             f"# last script step: {last_step(name) or '(none: before the app ran a script line)'}\n")
                if rc != 0 and rc != 124 and last_step(name):
                    fh.write(f"\n# last script step: {last_step(name)}\n")
                fh.write(f"\n# {s.name}: exit {rc} after {secs:.1f} s (load {os.getloadavg()[0]:.1f})\n")
        finally:
            if rt_dir:
                shutil.rmtree(rt_dir, ignore_errors=True)
        return rc, secs

    def not_run(self, s):
        reason = "child exit unconfirmed" if self.unconfirmed else f"the run's {self.budget:.0f} s budget was used up"
        self.results[s.name] = {"result": "NOT RUN", "times": [], "log": "-", "killed": False, "step": reason}
        print(f"NOT RUN {s.name} ({reason})", flush=True)

    def run_one(self, s):
        base = os.path.join(LOGS, s.name)
        log = base + ".log"
        times, step, killed, result = [], "", False, "NOT RUN"
        try:
            for name in (s.name, s.name + ".retry"):
                rc, secs = self.attempt(s, name)
                if rc is None:
                    break
                times.append(secs)
                killed = rc == 124
                # Keep the first failure intact until a retry actually ran.
                if name != s.name:
                    step = last_step(name) or step
                    os.link(log, base + ".1.log")  # keep the first log in place until atomic replacement
                    os.replace(base + ".retry.log", log)
                    if os.path.exists(base + ".retry.step"):
                        os.replace(base + ".retry.step", base + ".step")
                    elif os.path.exists(base + ".step"):
                        os.remove(base + ".step")
                if rc == 0:
                    result = "pass" if len(times) == 1 else "FLAKY"
                    break
                result, step = "FAIL", last_step(s.name)
                if killed or not self.retries or self.remaining() <= 0:
                    break  # never retry a timeout
        except Exception as e:
            # A worker error (e.g. a disappearing log) must also release the slot and wake the scheduler.
            result = "FAIL"
            step = f"{step + '; ' if step else ''}runner: {e}"
            if len(times) == 2 and os.path.isfile(base + ".retry.log"):
                log = base + ".retry.log"
        if s.name in self.unconfirmed:
            result, killed, step = "FAIL", False, f"infrastructure failure: child exit unconfirmed; {step}"
        with self.cv:
            del self.running[s.name]
            self.cv.notify_all()
            if result == "NOT RUN":
                self.not_run(s)
                return
            self.results[s.name] = {"result": result, "times": times, "log": os.path.relpath(log, ROOT),
                                    "killed": killed and result == "FAIL", "step": step}
            done = len(self.results)
            total = done + len(self.pending) + len(self.running)
            extra = (" (2 tries)" if len(times) > 1 else "") + (" KILLED (timeout)" if killed and result == "FAIL" else "")
            if result == "FAIL" and step:
                extra += f"  at {step}"
            print(f"[{done}/{total}] {result:5} {s.name} {sum(times):.0f}s{extra}", flush=True)

    def sample_memory(self):
        """The peak total RSS of the runner's process group (every scene's processes)."""
        pg = os.getpgrp()
        while not self.finished:
            out = subprocess.run(["ps", "-axo", "pgid=,rss="], capture_output=True, text=True).stdout
            kb = sum(int(r) for g, r in (l.split() for l in out.splitlines() if l.strip()) if int(g) == pg)
            self.rss = kb * 1024
            self.peak_rss = max(self.peak_rss, self.rss)
            time.sleep(0.5)

    def run(self):
        self.finished, self.peak_rss = False, 0
        self.t0 = time.monotonic()
        threading.Thread(target=self.sample_memory, daemon=True).start()
        try:
            self._run()
        finally:
            self.finished = True

    def _run(self):
        with self.cv:
            while self.pending or self.running:
                if self.pending and self.remaining() <= 0:
                    for s in self.pending:  # left unstarted: the summary prints before CI's job timeout
                        self.order.append(s.name)
                        self.not_run(s)
                    self.pending = []
                    continue
                started = False
                for s in list(self.pending):
                    if self.unconfirmed:
                        break
                    if self.can_start(s):
                        self.pending.remove(s)
                        self.running[s.name] = s
                        self.started_at[s.name] = time.monotonic()
                        self.order.append(s.name)
                        threading.Thread(target=self.run_one, args=(s,), daemon=True).start()
                        started = True
                if not started:
                    # memory goes down without a notify; the budget runs out without one
                    self.cv.wait(0.5 if self.mem_budget or self.budget else None)


def main():
    # the fixtures' file modes as on CI (a umask of 077 makes every file 0600, and Deckhand takes a
    # private file in pi's agent folder for a sign-in: settings_credential); fresh-build.sh too
    os.umask(0o022)
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("names", nargs="*")
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--required", action="store_true")
    ap.add_argument("--pr-smoke", action="store_true")
    ap.add_argument("--changed", nargs="?", const="", metavar="BASE")
    ap.add_argument("--area", metavar="PATH", action="append", help="repeatable")
    ap.add_argument("--shard", metavar="I/N")
    ap.add_argument("--ci", action="store_true", help="leave out noci scenes")
    ap.add_argument("--separate-core", action="store_true", help="the core as another process (DECKHAND_SEPARATE_CORE=1)")
    ap.add_argument("--in-process", action="store_true", help="the core in the window's process (DECKHAND_SEPARATE_CORE=0)")
    ap.add_argument("-j", type=int, default=int(os.environ.get("SCENE_JOBS", "0")) or None,
                    help="scenes at a time, idle ones not counted (default: 8 with 10+ CPUs, 4 with 8+, "
                    "else 2; SCENE_JOBS)")
    ap.add_argument("--cef-jobs", type=int, default=int(os.environ.get("SCENE_CEF_JOBS", "0")) or None,
                    help="Chromium scenes at a time, idle ones counted: each holds 0.6-1.1 GB (default: 3 "
                    "with 10+ CPUs, else 1; SCENE_CEF_JOBS)")
    ap.add_argument("--mem-gb", type=float, default=float(os.environ.get("SCENE_MEM_GB", "3.5")),
                    help="start no scene that could take the run's total RSS past this (default 3.5; "
                    "SCENE_MEM_GB; 0: no budget)")
    ap.add_argument("--retries", type=int, default=1, choices=(0, 1))
    ap.add_argument("--timeout", type=int, default=0, help=f"seconds per attempt, for every scene (default: "
                    f"{TIMEOUT_X}x the scene's typical or last time, at least {TIMEOUT_MIN} s)")
    ap.add_argument("--max-minutes", type=float, default=float(os.environ.get("SCENE_MAX_MINUTES", "0")),
                    help="the whole run's budget: past it no scene starts and running ones are killed, so "
                    "the summary prints before a CI job's timeout (SCENE_MAX_MINUTES; default 0: none)")
    ap.add_argument("--no-fail-fast", action="store_true", help="run every script line after a failure "
                    "(DECKHAND_SCRIPT_FAIL_FAST=0): to see all of a script's failures at once")
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--build", action="store_true", help="build even when build/deckhand and build/fake-app look fresh")
    ap.add_argument("--strict", action="store_true", help="a flaky scene fails the run")
    ap.add_argument("--soft-tier", choices=TIERS, help="a failed scene of this tier is a warning, "
                    "not a failure (the nightly run's not-yet-required scenes)")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--check-map", action="store_true")
    a = ap.parse_args()
    if a.separate_core and a.in_process:
        ap.error("--separate-core or --in-process, not both")
    os.chdir(ROOT)
    scenes, special = load()
    if a.check_map:
        sys.exit(0 if check_map(scenes, special) else 1)
    if not (a.names or a.all or a.required or a.pr_smoke or a.changed is not None or a.area):
        ap.error("name scenes, or use --all, --required, --pr-smoke, --changed or --area (--list shows them)")
    chosen = select(a, scenes, special)
    try:
        last = json.load(open(TIMES))
    except (OSError, ValueError):
        last = {}
    chosen.sort(key=lambda s: (-last.get(s.name, s.secs), s.name))  # longest first
    if a.list:
        for s in chosen:
            print(f"{s.name:20} {s.tier:9} {','.join(sorted(s.tags)) or '-':22} {s.secs:5.0f}s  {s.why}")
        print(f"{len(chosen)} scenes, {sum(s.secs for s in chosen) / 60:.1f} min serial")
        return
    if not chosen:
        print("scenes: nothing to run")
        return
    cpus = os.cpu_count() or 2
    jobs = a.j or (8 if cpus >= 10 else 4 if cpus >= 8 else 2)
    a.cef_jobs = a.cef_jobs or (3 if cpus >= 10 else 1)
    if not a.no_build:
        b0 = time.monotonic()
        builds = (("./build.sh", "build/deckhand", APP_INPUTS), ("./build.sh fake-app", "build/fake-app", FAKE_APP_INPUTS))
        stale = [(cmd, out, ins, why) for cmd, out, ins in builds for why in [stale_input(out, ins)] if why or a.build]
        for cmd, out, ins, why in stale:
            files_before = input_files(ins)
            if subprocess.run(cmd.split(), stdout=subprocess.DEVNULL if not GHA else None).returncode != 0:
                sys.exit(f"scenes: {cmd} failed")
            if input_files(ins) == files_before:  # nothing came or went during the build
                record_inputs(out, ins)
        stale = [(cmd, why) for cmd, _, _, why in stale]
        if stale:
            print(f"scenes: built in {time.monotonic() - b0:.0f} s ({'; '.join(c + ': ' + (w or '--build') for c, w in stale)})")
        else:
            print("scenes: build/deckhand and build/fake-app are newer than their sources: not rebuilt (--build to)")
    os.makedirs(LOGS, exist_ok=True)
    for s in chosen:
        for f in (s.name + ".log", s.name + ".1.log"):
            try:
                os.remove(os.path.join(LOGS, f))
            except FileNotFoundError:
                pass
    load0 = os.getloadavg()[0]
    print(f"scenes: {len(chosen)} scenes, {jobs} at a time (Chromium: {a.cef_jobs}; memory budget "
          f"{a.mem_gb:g} GB), load {load0:.1f}", flush=True)
    t0 = time.monotonic()
    r = Runner(chosen, jobs, a.cef_jobs, a.retries, a.timeout, int(a.mem_gb * 2**30), not a.no_fail_fast, last,
               a.max_minutes * 60, "1" if a.separate_core else "0" if a.in_process else "",
               fresh_checked=not a.no_build)
    r.run()
    wall = time.monotonic() - t0
    if not a.in_process and core_sweep():
        print("scenes: killed background cores or holders still running after the run")

    times = dict(last)
    for name, res in r.results.items():
        if res["result"] == "pass" and not a.separate_core and not a.in_process:  # the default's
            times[name] = round(res["times"][0], 1)
    try:
        json.dump(times, open(TIMES, "w"), indent=0, sort_keys=True)
    except OSError:
        pass
    rows = [f"{'scene':20} {'result':6} {'secs':>6}  log"]
    for name in r.order:
        res = r.results[name]
        t = " + ".join(f"{x:.0f}" for x in res["times"])
        rows.append(f"{name:20} {res['result']:6} {t:>6}  {res['log']}")
        if res["result"] == "NOT RUN":
            rows.append(f"{'':20} {res['step']}")
        elif res["result"] == "FAIL":
            rows.append(f"{'':20} {'killed after its timeout' if res['killed'] else 'failed'}; last script step: "
                        f"{res['step'] or '(none recorded)'}")
    tier_of = {s.name: s.tier for s in chosen}
    failed = [n for n in r.order if r.results[n]["result"] in ("FAIL", "NOT RUN")]
    soft = [n for n in failed if tier_of[n] == a.soft_tier and n not in r.unconfirmed]
    hard = [n for n in failed if n not in soft]
    flaky = [n for n in r.order if r.results[n]["result"] == "FLAKY"]
    serial = sum(sum(x["times"]) for x in r.results.values())
    rows.append(f"{len(r.order)} scenes in {wall / 60:.1f} min ({serial / 60:.1f} min of scene time, {jobs} at a time; "
                f"load {load0:.1f} -> {os.getloadavg()[0]:.1f}; peak memory {r.peak_rss / 2**30:.1f} GB)")
    if flaky:
        rows.append("FLAKY (failed, then passed on the retry; first log: <scene>.1.log): " + " ".join(flaky))
    if hard:
        rows.append("FAILED: " + " ".join(hard))
    if soft:
        rows.append(f"FAILED ({a.soft_tier}, not failing the run): " + " ".join(soft))
    text = "\n".join(rows)
    print("\n" + text)
    with open(os.path.join(LOGS, "summary.txt"), "w") as fh:
        fh.write(text + "\n")
    for n in failed:
        if r.results[n]["result"] == "NOT RUN":
            continue
        log = os.path.join(ROOT, r.results[n]["log"])
        try:
            with open(log, errors="replace") as fh:
                tail = fh.read().splitlines()[-30:]
        except OSError as e:
            tail = [f"log unavailable: {e}"]
        if GHA:
            kind = "warning" if n in soft else "error"
            print(f"::{kind}::scene {n} failed ({r.results[n]['log']})")
            print(f"::group::{n} (last 30 lines)")
        else:
            print(f"\n--- {n}: last 30 lines of {r.results[n]['log']}")
        print("\n".join(tail))
        if GHA:
            print("::endgroup::")
    if GHA:
        for n in flaky:
            print(f"::warning::scene {n} is flaky: failed, then passed ({r.results[n]['log'][:-4]}.1.log)")
    if hard or (a.strict and flaky):
        sys.exit(1)


if __name__ == "__main__":
    main()
