#!/usr/bin/env python3
"""Is everything v1 could do in v2, or changed on purpose? (docs/plans/rust-core-rewrite.md §5)

docs/plans/v1-inventory.json and v1-logic.json say what v1 does; docs/plans/rust-core-parity.toml says
what became of each part. This compares them, and needs neither v1's source nor anything built.

  check-parity.py                     every item has exactly one answer; none is wrong. Open ones are counted
  check-parity.py --source DIR        also: v1's source still is what the inventory says
  check-parity.py --lane W3-A         also: nothing open in that lane, its v2 tests passed, and it changed only
                  --ran FILE…         what a lane may, against REF (default: where this branch left
                  [--base REF]        feat/rust-core), whose plan and inventory count. Prints what the parity
                                      reviewer has to look at. FILE: JUnit XML, as the test runners write it
  check-parity.py --gate              counts for each lane, and every unplanned loss by name
  check-parity.py --evidence MANIFEST validate the complete per-platform JUnit matrix for HEAD (paths relative to the manifest)
  check-parity.py --final --evidence MANIFEST   --gate, nothing open, every test passed, GUIDE signed and inventory frozen
  check-parity.py sync                add an open row for each new item. Never changes a row there is
  check-parity.py accept ID…          an item's text changed and its row still says the right thing. With a
                                      group's id: every new or reworded item its pattern covers was looked at
  check-parity.py --self-test         plant each fault in a copy and see its rule, and no other, say so
  check-parity.py --mutants           switch off each rule in a copy of this script: the self-test must fail

It stops mistakes, and shows the parity reviewer every shortcut. It can't stop somebody who rewrites it.

Exit: 0 all right, 1 something is wrong, 3 --base has no parity file to compare with.

A row: { id, fp, status, lane, v2, … }. A group is a row for many items that share one answer: `covers`
is the pattern of their ids, `seen` the fingerprint of each one when somebody looked. So a new test in a
group's file belongs to nobody until it is looked at. A lane may give items of its own group rows of their
own; the group stays, with at least one. The fields:

  fp        of the item's id and text: a changed limit, argument or sentence no longer fits its row
  status    kept               it can be done in v2 (names, formats, wording and transport don't count)
            merged             the same, as part of `into`: names from `known`, the list at the file's head
            changed by plan    `plan` names the section or resolved decision, e.g. "§3.10 C, D8". Only for what
                               the plan changes in what a person or an agent can do
            legacy             `reason`: a format, name, workaround or inside of v1. Never something a
                               person or an agent could do. Needs no test
            retired            audited scraper artifact: reason and replaced_by, never a proof
            lost               nobody planned it: needs the user's yes in `approval`: { id, who, date, what }
  proposed  "loss: why" or "change: why": a question to the user, which the gate waits for
  progress  "suite" for audited items waiting for `suite` evidence; "done", or left out while open. Done needs `test`, one or a list of
            "parity:<scenario>#<step>": the step of the scenario (tests/parity) that shows it: what it does, or
                               a fact it expects. The scenario has a recorded pass on v2 as it is written now
            "v2:<suite>::<name>": as the runner writes them in its JUnit XML, without the `it` of `tests/it`, the
                               program that a package's tests are in: "v2:<package>::<file>::<name>". A test of the web
                               client is "v2:web/<file>::<name>" (web/tests/results.ts), one of a panel
                               "v2:window/defaults/tests/<file>::<outer> > <name>" (tests/window.py)
  no_v1_pass   for a kept or merged row without a parity scenario: why v1 can't be asked from outside,
  v1_cases     and the ids of the inventory's items whose cases the v2 test took
  note      for people. A file of tests/scripts that scenes of several lanes start says "shared: …"
  held_by   for `logic`, a procedure of v1 that decides something: the behaviour rows that hold what it
            decides. They have the tests, and are done before it is; if they are another lane's, so is it

A merged row is held to the same proof as a kept one. Folding ten commands into one is where half of a
job goes missing, and the scenario compares outcomes, so the new name is no excuse. What the plan changed
is tested against the plan; it needs a test, but no pass on v1. A pass on v1 shows that a scenario
describes something real, and nothing about v2: tests/parity/v2-passes.json says what passed there, in the
same form as v1-passes.json.
"""
import argparse
import collections
import concurrent.futures
import contextlib
import datetime
import fnmatch
import hashlib
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import xml.etree.ElementTree

REPO = pathlib.Path(__file__).resolve().parent.parent
ROWS = "docs/plans/rust-core-parity.toml"
INVENTORY = "docs/plans/v1-inventory.json"
LOGIC = "docs/plans/v1-logic.json"
PLAN = "docs/plans/rust-core-rewrite.md"
RUNNER = "tests/parity"
TRUNK = "feat/rust-core"
# What a lane may not touch, because it would be judging itself; and what is told when it does.
JUDGES = [INVENTORY, LOGIC, "scripts/check-parity.py", "scripts/parity_inventory.py", "scripts/check-window-rows.py", "scripts/check-docs-coverage.py"]
TOLD = [PLAN, RUNNER, "crates/deckhand-protocol/tests/v1", "crates/deckhand-protocol/tests/it/v1", "crates/deckhand-sim/scenarios", "tests/fixtures.lock"]

STATUSES = ("kept", "merged", "changed by plan", "legacy", "lost", "retired")
FIELDS = {"id", "status", "lane", "v2", "into", "plan", "reason", "proposed", "progress", "test",
          "no_v1_pass", "v1_cases", "held_by", "note", "suite", "replaced_by"}
OF_A_ROW, OF_A_GROUP = {"fp", "what", "where"}, {"covers", "seen"}
WHICH = {"id", "covers", "seen", "fp"}  # which items a row answers for; the rest is the answer
A_LANE_FILLS_IN = {"progress", "test", "no_v1_pass", "v1_cases", "held_by", "note"}
A_LANE_MAY_SAY = {"status", "plan", "reason", "into"}  # listed in its report, for the parity reviewer
PRINT_DIGITS = 16  # of a fingerprint. At 6, 23 pairs of items shared one


def fingerprint(item):
    return hashlib.sha256(f"{item['id']}\0{item['text']}".encode()).hexdigest()[:PRINT_DIGITS]


def pattern(group):
    return re.compile("|".join(fnmatch.translate(c) for c in group.get("covers", "").split()) or r"(?!)").match


def listed(row, field):
    value = row.get(field) or []
    return [value] if isinstance(value, str) else value


def said(row, field):
    """Whether the field holds words, not only a character that makes it look filled in."""
    return len(re.findall(r"[^\W_]{2,}", str(row.get(field, "")))) >= 2


# Every rule by name. The self-test plants a fault for each; --mutants switches each off to see that it does.
RULES = """
retired.disallowed suite.disallowed retired.edge evidence.sha evidence.missing-suite evidence.empty evidence.manifest-nonempty evidence.failed
 guide.coverage guide.unsigned guide.stale action.registry action.dispatch
files.unreadable item.twice item.collision item.reworded item.two-answers item.no-row row.no-id row.twice row.for-nothing
group.gone group.covers group.mixed behaviour.words behaviour.reworded approval.words row.field row.status row.lane row.command
row.progress row.proposed scene.files merged.target legacy.reason legacy.authority plan.place lost.unapproved logic.held-by done.no-test test.missing test.gone
test.no-pass test.no-v2-pass test.not-tied test.not-passed test.v1-reason test.v1-cases lane.unknown lane.open lane.judge lane.known lane.approves
lane.group lane.removed lane.other lane.moved lane.reworded gate.question final.open final.not-frozen
source.unreadable source.too-few source.new source.gone source.changed
told.table told.proof told.review told.file told.new told.split told.status told.asks told.note told.excuse
""".split()
OFF = ""


class Report:
    """What is wrong, and what the reader is told."""

    def __init__(self):
        self.faults, self.told = [], []

    def fault(self, rule, text):
        assert rule in RULES, rule
        if rule != OFF:
            (self.told if rule.startswith("told.") else self.faults).append((rule, text))


class Parity:
    """The rows, the inventory and the plan: of one tree, or as `read` finds them at a commit."""

    def __init__(self, root, rows=None, read=None):
        self.root = pathlib.Path(root)
        read = read or (lambda path: (self.root / path).read_text())
        data = tomllib.loads(rows if rows is not None else read(ROWS))
        self.known, self.rows, self.groups, self.approvals = data.get("known", []), data.get("row", []), data.get("group", []), data.get("approval", [])
        inventory, logic = json.loads(read(INVENTORY)), json.loads(read(LOGIC))
        self.signoffs = data.get("guide_signoff", [])
        self.empty = [name for name, doc in ((INVENTORY, inventory), (LOGIC, logic)) if not doc["items"]]
        self.frozen, self.items = inventory["frozen"] and logic["frozen"], inventory["items"] + logic["items"]
        self.by_print = {fingerprint(i): i["id"] for i in self.items}
        self.plan = read(PLAN)

    def is_logic(self, row):
        """By the items it answers for, never by its pattern: only procedures can be held by a behaviour."""
        return all(i.startswith("logic:") for i in self.ids_of(row))

    def all(self):
        return self.rows + self.groups

    def ids_of(self, row):
        """The items it answers for."""
        return [self.by_print[s] for s in row["seen"].split() if s in self.by_print] if "seen" in row else [row.get("id", "")]

    def owners(self):
        """{item id: the first row or group that answers for it}, behaviours included."""
        by_print = {s: g for g in reversed(self.groups) for s in g.get("seen", "").split()}
        out = {i["id"]: g for i in self.items if (g := by_print.get(fingerprint(i)))}
        return out | {r["id"]: r for r in reversed(self.rows) if "id" in r}


def is_open(row):
    return row.get("progress") not in ("done", "suite") and row.get("status") not in ("legacy", "lost", "retired")


def size(row):
    return len(row["seen"].split()) if "seen" in row else 1


# ---- the checks ----------------------------------------------------------------------------------

def check_items(p, report):
    """Every item has exactly one row or group, and that answer was given for this text."""
    ids = {i["id"] for i in p.items}
    if len(ids) < len(p.items):
        report.fault("item.twice", "two items of the inventory have the same id")
    for item in p.items:
        if (other := p.by_print[fingerprint(item)]) != item["id"]:
            report.fault("item.collision", f"two items share a fingerprint, so make it longer: {item['id']} and {other}")
    names = collections.Counter(r.get("id") for r in p.all())
    for name, n in names.items():
        if not name:
            report.fault("row.no-id", f"{n} rows or groups have no id")
        elif n > 1:
            report.fault("row.twice", f"{n} rows or groups are called {name}")
    owned, matchers = collections.defaultdict(list), [(g, pattern(g)) for g in p.groups]
    for g, match in matchers:
        held = p.ids_of(g)
        if len(held) < size(g) or not held:
            report.fault("group.gone", f"{g.get('id')}: {size(g) - len(held)} of its {size(g)} items are gone from the inventory or reworded")
        if len({i.startswith("logic:") for i in held}) > 1:
            report.fault("group.mixed", f"{g.get('id')}: procedures (logic) and other items need different proof, so different groups")
        for i in held:
            owned[i].append(g.get("id"))
            if not match(i):
                report.fault("group.covers", f"{g.get('id')}: `covers` doesn't cover {i}")
    rows = {r["id"]: r for r in p.rows if "id" in r}
    for item in p.items:
        row, groups = rows.get(item["id"]), owned.get(item["id"], [])
        if row and row.get("fp") != fingerprint(item):
            report.fault("item.reworded", f"changed in v1 since its row was written: {item['id']}\n      now: {item['text'][:300]}")
        if len(groups) + bool(row) > 1:
            report.fault("item.two-answers", f"{item['id']} has a row and groups that answer for it: {' '.join(groups)}")
        elif not row and not groups:
            near = next((g for g, match in matchers if match(item["id"])), None)
            report.fault("item.no-row", f"no row: {item['id']}" + (f"\n      new or reworded beside {near['id']}" if near else "") + f"\n      {item['text'][:200]}")
    for row in p.rows:
        if row.get("id", "").startswith("behaviour:"):
            if not said(row, "what") or not row.get("where", "").strip():
                report.fault("behaviour.words", f"{row['id']}: a behaviour says `what` it is and `where` v1 does it")
            elif row.get("fp") != fingerprint({"id": row["id"], "text": f"{row['what']} | {row['where']}"}):
                report.fault("behaviour.reworded", f"reworded behaviour: {row['id']}")
        elif "id" in row and row["id"] not in ids:
            report.fault("row.for-nothing", f"a row for nothing in the inventory: {row['id']}")


def check_scenes(p, report):
    """A lane has the files of its own scenes. Those of a scene: with its name, or in the areas it lists."""
    owners = p.owners()
    lanes = {i["id"][6:]: (owners[i["id"]]["lane"], re.findall(r"tests/scripts/[^\s|]+", i["text"])) for i in p.items if i["kind"] == "scene" and i["id"] in owners}
    for i in p.items:
        if not i["id"].startswith("test_shell:tests/scripts/") or i["id"] not in owners:
            continue
        file, row = i["id"][11:], owners[i["id"]]
        name = pathlib.PurePath(file).stem
        users = {name} & lanes.keys() or {s for s, (_, globs) in lanes.items() if any(fnmatch.fnmatchcase(file, g) for g in globs)}
        if users and row["lane"] not in {lanes[s][0] for s in users} and not row.get("note", "").startswith("shared: "):
            report.fault("scene.files", f"{file} is {row['lane']}'s, but its scenes are not: {', '.join(f'{s} ({lanes[s][0]})' for s in sorted(users))}")


WINDOW_ROWS = "scripts/check-window-rows.py"  # the lists of v1's window: one case for each kind


def written(root):
    """has(test): whether its suite's own code still has a test of that name. Nothing is run, so this costs every check of the list
    a second, and a test that somebody deletes or renames is missed at once, not when its lane is closed or at the release."""
    root, words = pathlib.Path(root), {}

    def code(files):
        lines = (line for file in files if file.is_file() for line in file.read_text(errors="replace").splitlines())
        # a comment that still speaks of it is no test
        return {word for line in lines if not line.lstrip().startswith("//") for word in re.findall(r"\w+", line)}

    def has(test):
        suite, _, name = test[3:].partition("::")
        if suite.startswith("web/"):
            file = root / "web/tests" / suite[4:]
            return file.is_file() and name in file.read_text()
        if suite == "formal-smt":
            file = root / "tests/formal/smt/run.mjs"
            return file.is_file() and f"'{name.partition('::')[0]}'" in file.read_text()
        if suite == WINDOW_ROWS:
            kinds = re.search(r"^KINDS = \[(.*?)\]", (root / suite).read_text(), re.M | re.S) if (root / suite).is_file() else None
            return bool(kinds) and f'"{name}"' in kinds[1]
        if re.fullmatch(r"(?:window/defaults/tests/\w+|integrations/pi/test/(?:core/)?[\w-]+)\.test\.ts", suite):
            # its groups, in order, and then itself: each the whole text of a call that no comment holds
            text = re.sub(r"(?ms)^\s*/\*.*?\*/", "", (root / suite).read_text()) if (root / suite).is_file() else ""
            for m in re.finditer(r"""^[^/\n]*?\b(?:test|it|describe)(?:\.\w+)*\(\s*(["'`])((?:(?!\1)[^\\]|\\.)*)\1""", text, re.M):
                said = re.sub(r"\\(.)", r"\1", m[2])
                if said == name:
                    return True
                name = name.removeprefix(said + " > ")
            return False
        if suite not in words:
            tops = ["window/src"] if suite == "deckhand" else [f"crates/{suite}", f"window/crates/{suite}"]
            words[suite] = code(f for top in tops for f in sorted((root / top).rglob("*.rs")))
        return name.rpartition("::")[2] in words[suite]
    return has


COMMANDS = "schema/v2/commands.schema.json"


def check_rows(p, report, ran, closing):
    """Each answer's own words: status, lane, plan, approvals and tests. ran: what the runners wrote.
    closing(row): whether this run is the one that lets it count as done, so its tests have to be in there."""
    plan, parity, approved, has = Plan(p.plan), Scenarios(p), set(), written(p.root)
    rows, owners = {r.get("id"): r for r in p.rows}, p.owners()
    ids = {i["id"] for i in p.items} | rows.keys()
    commands = json.loads((pathlib.Path(p.root) / COMMANDS).read_text()).keys()
    for name in p.empty + ([] if commands else [COMMANDS]):
        report.fault("evidence.manifest-nonempty", f"{name}: empty catalog")
    for a in p.approvals:
        if not all(str(a.get(f, "")).strip() for f in ("id", "who", "date", "what")):
            report.fault("approval.words", f"an approval needs id, who, date and what: {a}")
        approved.add(a.get("id"))
    for row in p.all():
        who, status = row.get("id"), row.get("status")
        for field in row.keys() - FIELDS - (OF_A_GROUP if "seen" in row and who not in rows else OF_A_ROW):
            report.fault("row.field", f"{who}: has no field {field}")
        if status not in STATUSES:
            report.fault("row.status", f"{who}: unknown status {status!r}")
        for name in re.split(r",\s*", row.get("v2", "")) if str(who).startswith("command:") else ():
            if re.fullmatch(r"[a-z_]+(\.[a-z_]+)+", name) and name not in commands:
                report.fault("row.command", f"{who}: v2 has no command {name} (yet). Say what does it now; who builds that one changes the row")
        if row.get("lane") not in plan.lanes:
            report.fault("row.lane", f"{who}: unknown lane {row.get('lane')!r}")
        if row.get("progress", "done") not in ("done", "suite"):
            report.fault("row.progress", f"{who}: progress is \"done\" or left out (suite only for audited inventories)")
        if status == "merged":
            into = [x.strip() for x in row.get("into", "").split(",")]
            for target in into:
                if target not in p.known:
                    report.fault("merged.target", f"{who}: merged into {target!r}, which is not in `known`")
        if status == "legacy" and not said(row, "reason"):
            report.fault("legacy.reason", f"{who}: legacy needs a reason")
        if status == "legacy" and (live := [i for i in p.ids_of(row) if i.startswith("authority:") and owners.get(i.replace("authority:", "command:"), row)["status"] != "legacy"]):
            report.fault("legacy.authority", f"{who}: the command stays, so who may send it does too: {' '.join(live)}")
        if status == "changed by plan":
            for place in [x.strip() for x in row.get("plan", "").split(",")]:
                if why := plan.missing(place):
                    report.fault("plan.place", f"{who}: changed by plan, but {place or '(nothing)'} {why}")
        if status == "lost" and who not in approved:
            report.fault("lost.unapproved", f"unplanned loss the user has not approved: {who}")
        if "proposed" in row and not (re.match(r"(loss|change): ", row["proposed"]) and said(row, "proposed")):
            report.fault("row.proposed", f'{who}: proposed is "loss: why" or "change: why"')
        if row.get("progress") != "done" or status in ("legacy", "lost"):
            continue
        if p.is_logic(row):
            held = [rows.get(b, {}) for b in listed(row, "held_by") if b.startswith("behaviour:")]
            if not held or len(held) < len(listed(row, "held_by")) or any(b.get("status", "lost") in ("legacy", "lost") for b in held):
                report.fault("logic.held-by", f"{who}: done, but `held_by` doesn't name the behaviour rows that hold it")
            elif closing(row) and any(is_open(b) for b in held):
                report.fault("logic.held-by", f"{who}: held by a behaviour that is open itself: {' '.join(b['id'] for b in held if is_open(b))}")
            continue
        tests, v1 = listed(row, "test"), status != "changed by plan"
        if not tests:
            report.fault("done.no-test", f"done without a test: {who}")
        for test in tests:
            if test.startswith("parity:"):
                name, _, step = test[7:].partition("#")
                if name not in parity.names:
                    report.fault("test.missing", f"{who}: {test} is no scenario of tests/parity")
                    continue
                if step not in parity.steps(name):
                    report.fault("test.not-tied", f"{who}: {test} doesn't name a step of the scenario (parity:{name}#<what it does or expects>)")
                if v1 and (why := parity.no_pass(name, "v1")):
                    report.fault("test.no-pass", f"{who}: {test} {why}")
                if why := parity.no_pass(name, "v2"):
                    report.fault("test.no-v2-pass", f"{who}: {test} {why}")
            elif not re.fullmatch(r"v2:\S.*::\S.*", test):
                report.fault("test.missing", f'{who}: {test} is not "parity:<scenario>#<step>" or "v2:<suite>::<name>"')
                continue
            elif not has(test):
                report.fault("test.gone", f"{who}: {test} isn't in the code any more. Name the test that shows this now; if there is none, write it, or the row is open again")
            if test.startswith("v2:") and closing(row) and not ran.get(test):
                report.fault("test.not-passed", f"{who}: {test} " + ("failed" if test in ran else "isn't among the results: --evidence MANIFEST (or --ran FILE for direct lane tests)"))
        if tests and v1 and not any(t.startswith("parity:") for t in tests):
            if not said(row, "no_v1_pass"):
                report.fault("test.v1-reason", f"{who}: neither a pass on v1 nor the reason there is none (no_v1_pass)")
            if not listed(row, "v1_cases") or any(c not in ids for c in listed(row, "v1_cases")):
                report.fault("test.v1-cases", f"{who}: `v1_cases` doesn't name items of the inventory")


# Exact ids from the cutover review. Never match a basename, prefix or a file extension.
INTERNAL = {"store:" + name for name in """
18.png 24.png 36.png 48.png 64.png 96.png 128.png apple-touch-icon.png icon-192.png index.html sw.js browser_act.js
browser_overlay.js browser_read.js deckhand.js deckhand.d.ts deckhand-ui.d.ts gpui-kit.d.ts store.d.ts
tsconfig.json Resources/window/defaults deckhand.json ghostty.json standard.json warm.json ../window/target
../Helpers ../Helpers/Deckhand Info.plist Deckhand.app Core.app deckhand-cli deckhand-mod-host worker-main.js
agy-mcp-stdio.mjs extensions.json extensions/desk extensions lib index.ts readonly.ts package.json node_modules npm
npm/node_modules git plugins bin bin/pi .pi/agent/bin/pi alias alias/default aliases/default installation/bin
tools/image/packages cli.md quickstart.md Library log tmp agy install.sh
antigravity-cli-auto-updater-974169037036.us-central1.run.app /packages/standalone/releases/ cli_mac_arm64.tar.gz
cli_mac_x64.tar.gz agy.tar.gz .tar.gz DECKHAND_PI_DIR agents.md changelog.md claude.md contributing.md gemini.md
license.md readme.md skill.md c- c-%d-%d.png comment- comment-%d-%d.png subagent- subagent-%d-%s.md deckhand-
deckhand-%s.toml .mod-mem- deckhand-modexec- pi-shell-
""".split()}
OPEN_ACTIONS = {"attach_window", "detach_window", "use_previous_core"}

# Frozen membership by replacement, including group names and every inventory fingerprint.
# Changing a disposition (even after erasing `plan` or `into`) requires another audit, not a lane edit.
AUDITED = {
    ("retired", "behaviour"): "2016039520b8a80191608e9c52c3c843fe5d99f288b96e77cdfbaf69d938d640",  # 203
    ("retired", "core"): "7da18bcfd2d45b36feff582f59fd49c0c4095b4dfee24bb988461ceae1b17ac5",  # 1109
    ("retired", "guide-signoff"): "7eef633c0e79643b110dc3d2230c6ee5a5d0f85f66e9a89693437c57ef8e69ea",  # 1457
    ("retired", "internal"): "a66e6c97dc44221e9f3031c8e324ecccbe949fc7df5f0bf2820a324be4383f44",  # 88
    ("retired", "panels"): "df12c2f193dacca8098ca652ad01ee09525778be9e8b89297f590b595c04ab8d",  # 83
    ("retired", "pi"): "82017f3ac2b25df057c352fa7dfb10b9200cf4a07a592458699d9906e02aec10",  # 192
    ("retired", "web"): "e36ba18d1da98d2ceff31584f197b03284270de58dd33fd6871fa2a405659df1",  # 192
    ("retired", "window"): "9f7b1c6b817967f925c531a248accd791265881caceab44280f80c684f99513e",  # 528
    ("suite", "panels"): "aff2b9094928875a8429622959233399d54b700bae200ea3597bf023e46977ba",  # 4
    ("suite", "pi"): "cebc009e27e1eca6cc3add7638914df956256efdecc1ada49a4fca7446b021f9",  # 41
    ("suite", "window-macos"): "8c0dafe65465f17b9c175e512ae4096e4ab06f9cc4b860aeb153768cf34939f1",  # 1
    ("suite", "window-rows"): "74083cece7d6a0c240c420277510727f071560ee3a78a85e9e2b94fc546d9d82",  # 475
}

# Behavioural cases separated from v1 test names before retirement.
EDGES = {
    "behaviour:mod-view-isolation": "bfa4af0cc3b70422",
    "behaviour:pi-compaction-recovery": "a4567e488fcd3a2f",
    "behaviour:pi-compact-refusals": "7206810e50db2869",
    "behaviour:pi-bridge-approvals": "20fa4ce975b24de7",
    "behaviour:pi-deferred-tools": "99d70c1473738244",
    "behaviour:dead-tab-reap": "71f301a1f113c6c6",
    "behaviour:peer-input-and-cap": "821991e0e1f2b5fc",
    "behaviour:claude-agent-prompt": "cec5effd95f6a2d7",
    "behaviour:protected-renames": "8be4f3fd39411bdb",
    "behaviour:delegation-freshness": "cac9dc3e3a7c4ae5",
    "behaviour:compact-sheet-transition": "4de11ded37435f8c",
    "behaviour:web-v2-commands": "d65694463aca0851",
}

SUITES = {
    "core-linux": "linux", "core-macos": "macos", "window-macos": "macos", "window-linux": "linux",
    "window-win": "windows", "panels": "linux", "web": "linux", "pi": "linux", "formal": "linux", "window-rows": "linux",
}
DISPATCH = "v2:deckhand::commands::tests::every_actions_command_is_one_the_core_has"
GUIDE = "docs/GUIDE.md"
DOCS = "scripts/check-docs-coverage.py"
ACTIONS = "window/crates/deckhand-kit/src/actions.rs"


def check_replacements(p, report):
    """Only the reviewed, frozen sets may move off individual proof, never a newly matched glob."""
    audit = collections.defaultdict(list)
    for r in p.all():
        who = r.get("id", "")
        if r.get("status") == "retired":
            how, rail = "retired", r.get("replaced_by")
            allowed = said(r, "reason") and "progress" not in r and "suite" not in r and (
                who in INTERNAL or who.startswith(("guide:", "test_odin:", "test_js:", "test_rust:")) or "seen" in r)
        elif r.get("progress") == "suite":
            how, rail = "suite", r.get("suite")
            allowed = r.get("status") == "kept" and "replaced_by" not in r and (who.startswith(("window_action:", "window_own_action:")) or "seen" in r)
        else:
            if "suite" in r or "replaced_by" in r:
                report.fault("row.progress", f"{who}: suite or replaced_by without its disposition")
            continue
        if not allowed or r.keys() & {"test", "held_by", "plan", "into", "proposed"} or not isinstance(rail, str) or (how, rail) not in AUDITED:
            report.fault(f"{how}.disallowed", f"{who}: not eligible for {how} ({rail})")
            continue
        audit[how, rail].append(f"{who} {r.get('seen', r.get('fp'))}")
    for (how, rail), members in audit.items():
        if hashlib.sha256("\n".join(sorted(members)).encode()).hexdigest() != AUDITED[how, rail]:
            report.fault(f"{how}.disallowed", f"{rail}: not the audited {how} ids and fingerprints ({len(members)} entries)")
    rows = {r.get("id"): r for r in p.rows}
    for who, fp in EDGES.items():
        row = rows.get(who, {})
        if row.get("fp") != fp or row.get("status") != "kept" or row.get("progress") not in (None, "done"):
            report.fault("retired.edge", f"{who}: the extracted behaviour must stay open or tested")


def command_names(p):
    """What v2 calls v1's commands; these three have no single name on their own row."""
    names = {"claude_status_dismiss": "agent.dismiss_banner", "memory_forget_block": "memory.forget_block", "memory_timeline": "memory.timeline"}
    for row in p.rows:
        if row.get("id", "").startswith("command:"):
            for name in re.split(r",\s*", f"{row.get('v2', '')}, {row.get('into', '')}"):
                if "." in name and " " not in name:
                    names.setdefault(row["id"][8:], name)
                    break
    return names


def check_actions(p, report, final=False):
    """Read the registry and dispatch arms, not descriptions in tests, comments or menus.
    The Rust case separately constructs the commands with live fixture states on every platform."""
    sys.path.insert(0, str(REPO / "scripts"))
    import parity_inventory

    def rust(path):
        return parity_inventory.mask((p.root / path).read_text().partition("#[cfg(test)]\nmod tests")[0], "rust")[2]

    actions = rust(ACTIONS).partition("ACTIONS: &[ActionSpec] =")[2].partition("];")[0]
    registry = {}
    for id_, label, category, keys, command, section in re.findall(r'a\("(\w+)", "([^"]*)", C::(\w+), "([^"]*)", "([^"]*)", "([^"]*)"\)', actions):
        if id_ in registry:
            report.fault("action.registry", f"duplicate action: {id_}")
        registry[id_] = f"{label} | {category} | keys {keys or 'none'} | command {command or 'none: the window itself'} | guide {section}"
    owners = {r.get("id"): r for r in p.rows}
    old = {i["id"].removeprefix("window_action:"): i["text"] for i in p.items if i["kind"] == "window_action"}
    names = command_names(p)
    if not old or not registry:
        report.fault("action.registry", "empty action registry")
    for id_, words in old.items():
        row = owners.get(f"window_action:{id_}", {})
        head, _, rest = words.partition(" | command ")
        command, _, section = rest.partition(" | guide ")
        command = names.get(command, command)
        if id_ == "markdown_edit":
            command = row.get("v2")
        elif id_ in {"separate_core", "use_previous_core"}:  # inactive switch, launcher action still open
            command = "none: the window itself"
        words = f"{head} | command {command} | guide {section}"
        if registry.get(id_) != words and row.get("status") not in ("changed by plan", "lost"):
            report.fault("action.registry", f"window_action:{id_}: gone or reworded")

    commands = rust("window/src/commands.rs")
    app = rust("window/src/app.rs").partition("fn does(")[2].partition("fn act(")[0]
    arms = commands.partition("fn json_of(")[2].partition("fn step(")[0] + commands.partition("fn numbered(")[2].partition("fn rows")[0] + app
    dispatched = {id_ for arm in re.findall(r'^\s*("\w+"(?:\s*\|\s*"\w+")*)(?: if [^\n]*)? =>', arms, re.M) for id_ in re.findall(r'"(\w+)"', arm)}
    # These keys are intentionally not callable from the app's menu or a panel's run().
    protected = rust("window/src/protected.rs")
    keys = protected.partition("fn on_key_down(")[2].partition("fn on_prompt_key(")[0]
    if "pending_action(key)" in keys:
        bound = set(re.findall(r'=> "(\w+)",', protected.partition("fn pending_action(")[2].partition("}")[0]))
        dispatched.update(bound.intersection(re.findall(r'Some\("(\w+)"\) => self.answer\(', keys)))
    dispatched.update(re.findall(r'\("(\w+)",', commands.partition("const FOCUS:")[2].partition("];")[0]))
    if "CodeCommand::of(id)" in app:
        dispatched.update(re.findall(r'row\(C::\w+, "(\w+)"', rust("window/crates/deckhand-kit/src/code/mod.rs")))
    if "UserFiles::has(id)" in app:
        dispatched.update(re.findall(r'"(\w+)"', rust("window/src/host.rs").partition("pub fn has(")[2].partition("}")[0]))
    for prefix in ("tab_", "session_"):
        if f'place("{prefix}")' in commands:
            dispatched.update(i for i in registry if i.startswith(prefix) and i[len(prefix):].isdigit())
    if 'bell(id.strip_prefix("bell_")?' in commands:
        dispatched.update(i for i in registry if re.fullmatch(r"bell_(os_|sound_)?(finished|waiting|errors|jobs)", i))
    missing = registry.keys() - dispatched
    inactive = (OPEN_ACTIONS | {"separate_core"}) & registry.keys()
    if missing != inactive:
        report.fault("action.dispatch", f"unexpected dispatch partition: {sorted(missing ^ inactive)}")
    for id_ in missing:
        row = owners.get(f"window_action:{id_}", {})
        if id_ == "separate_core" and row.get("status") == "legacy":
            continue
        if final or not is_open(row):
            report.fault("action.dispatch", f"window_action:{id_}: no dispatch")
    verified = registry.keys() & dispatched
    for row in p.rows:
        who = row.get("id", "")
        if who.startswith("window_own_action:") and row.get("progress") == "suite" and who.rpartition(":")[2] not in verified:
            report.fault("action.dispatch", f"{who}: no corresponding dispatched action")


def check_guide(p, report):
    covered = subprocess.run([sys.executable, "-B", str(p.root / DOCS), "--root", str(p.root)], capture_output=True, text=True)
    if covered.returncode:
        report.fault("guide.coverage", f"{DOCS} failed: {covered.stdout}{covered.stderr}")
    # Job notes contain ## examples, even triple-backtick blocks inside four-backtick fences.
    sections, current, fence = {}, None, None
    for line in (p.root / GUIDE).read_text().splitlines(keepends=True):
        if fence:
            if re.fullmatch(r" {0,3}" + fence[0] + "{" + str(len(fence)) + r",}\s*", line):
                fence = None
        elif start := re.match(r" {0,3}(`{3,}(?=[^`]*$)|~{3,})", line):
            fence = start[1]
        elif heading := re.match(r" {0,3}##[ \t]+(.+)", line):
            current = heading[1].strip()
            if not current or current in sections:
                report.fault("guide.unsigned", f"ambiguous GUIDE section: {current}")
            sections[current] = hashlib.sha256()
        if current:
            sections[current].update(line.encode())
    if not sections or fence:
        report.fault("guide.unsigned", "missing GUIDE sections or unclosed fence")
    signed = {}
    for review in p.signoffs:
        name = review.get("section")
        try:
            datetime.date.fromisoformat(str(review.get("date", "")))
        except ValueError:
            report.fault("guide.unsigned", f"{name}: review needs an ISO date")
        if name in signed or name not in sections or not isinstance(review.get("reviewer"), str) or not review["reviewer"].strip():
            report.fault("guide.unsigned", f"{name}: duplicate, unknown or unsigned review")
        signed[name] = review.get("sha256")
    for name, section in sections.items():
        digest = section.hexdigest()
        if signed.get(name) != digest:
            report.fault("guide.stale" if name in signed else "guide.unsigned", f"{name}: needs signoff for {digest}")


def evidence(root, path, report):
    """Only artifacts of this HEAD. Every file must contain actual passes; failures are global."""
    if not path:
        report.fault("evidence.missing-suite", "--final requires --evidence MANIFEST")
        return {}
    path = root / path
    data = json.loads(path.read_text())
    if not isinstance(data, dict) or not isinstance(data.get("suites"), dict) or not data["suites"]:
        report.fault("evidence.manifest-nonempty", "expected a non-empty suites map")
        return {}
    if data.get("sha") != git(root, "rev-parse", "HEAD").strip():
        report.fault("evidence.sha", "manifest sha is not HEAD")
    suites = data["suites"]
    for name in SUITES.keys() - suites.keys():
        report.fault("evidence.missing-suite", f"missing {name}")
    ran, used = {}, set()
    for name, suite in suites.items():
        if name not in SUITES or not isinstance(suite, dict) or suite.get("platform") != SUITES[name]:
            report.fault("evidence.missing-suite", f"unknown suite or wrong platform: {name}")
            continue
        files, minimum = suite.get("junit"), suite.get("min_cases", 1)
        if not isinstance(files, list) or not files or type(minimum) is not int or minimum < 1:
            report.fault("evidence.manifest-nonempty", f"{name}: need JUnit files and a positive min_cases")
            continue
        found = {}
        for file in files:
            if not isinstance(file, str) or not file or (source := (path.parent / file).resolve()) in used:
                report.fault("evidence.empty", f"{name}: invalid or reused JUnit file {file}")
                continue
            used.add(source)
            try:
                tree = xml.etree.ElementTree.parse(source)
            except (OSError, xml.etree.ElementTree.ParseError) as e:
                report.fault("evidence.empty", f"{name}: {file}: {e}")
                continue
            cases = junit_cases(tree)
            if len(cases) < minimum or any(node.get("tests") == "0" and node.find("testcase") is not None for node in tree.iter()) or tree.getroot().get("tests") == "0":
                report.fault("evidence.empty", f"{name}: {file}: fewer than {minimum} executed cases")
            if any(node.tag in ("error", "failure") or any(node.get(k, "0") != "0" for k in ("errors", "failures")) for node in tree.iter()):
                report.fault("evidence.failed", f"{name}: {file}: failure or error")
            found.update((test, not tags & {"failure", "error"}) for test, tags in cases)
        required = []
        if name == "window-rows":
            required = [f"v2:{WINDOW_ROWS}::{kind}" for kind in ("action_dispatch", "window_action", "window_own_action", "control", "pill")]
        elif name.startswith("window-"):
            required = [DISPATCH]
        for test in required:
            if not found.get(test):
                report.fault("action.dispatch", f"{name}: missing passing {test}")
        ran.update(found)
    return ran


def manifest(directory, sha):
    """ci-ok downloads only artifacts of this workflow run. Require every shard, including both Macs."""
    files = {
        "core-linux": [f"linux-{n}/junit.xml" for n in range(1, 11)] + ["refused/junit.xml"],
        "core-macos": ["macos-15/junit.xml"], "window-macos": [f"window-macOS-{n}/junit.xml" for n in (0, 1)],
        "window-linux": ["window-Linux-2/junit.xml"], "window-win": ["window-Windows-3/junit.xml"],
        "pi": [f"pi/pi-{part}-junit.xml" for part in ("integration", "confine")],
    }
    suites = {name: {"platform": platform, "min_cases": 1, "junit": [f"rust-junit-{file}" for file in files.get(name, [f"{name}/{name}-junit.xml"])]} for name, platform in SUITES.items()}
    path = pathlib.Path(directory) / "evidence.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"sha": sha, "suites": suites}, indent=2) + "\n")
    return path


def junit_cases(tree):
    cases = []
    for suite in tree.iter("testsuite"):
        for case in suite.findall("testcase"):
            said_of = {child.tag for child in case}
            if "skipped" not in said_of:
                if suite.get("name", "").strip() and case.get("name", "").strip():
                    cases.append((f"v2:{suite.get('name').removesuffix('::it')}::{case.get('name')}", said_of))
    return cases


def results(files):
    """{"v2:<suite>::<name>": whether it passed}, from the runners' JUnit XML. A skipped test did not run."""
    ran = {}
    for file in files:
        for test, said_of in junit_cases(xml.etree.ElementTree.parse(file)):
            ran[test] = ran.get(test, True) and not said_of & {"failure", "error"}
    return ran


class Plan:
    """The places a `changed by plan` can name, and the lanes there are."""

    def __init__(self, text):
        self.sections = set(re.findall(r"^#{3,4} (\d+\.\d+) ", text, re.M))
        self.headings = {h.strip().lower() for h in re.findall(r"^#{3,4} (?:\d+\.\d+ )?(.+)$", text, re.M)}
        self.parts = {(s, letter) for s, body in re.findall(r"^### (\d+\.\d+) .*?\n(.*?)(?=^#{2,3} |\Z)", text, re.M | re.S) for letter in re.findall(r"^\*\*([A-Z])\. ", body, re.M)}
        resolved = re.search(r"^### Resolved\n(.*?)(?=^#|\Z)", text, re.M | re.S)
        self.resolved = set(re.findall(r"^\| \*\*(D\d+)\*\*", resolved.group(1) if resolved else "", re.M))
        self.open = set(re.findall(r"^\| (D\d+) \|", text, re.M))
        self.lanes = set(re.findall(r"\*\*(W\d-[A-Z])\b", text))

    def missing(self, place):
        """Why the plan has no such place; None when it has."""
        if m := re.fullmatch(r"§(\d+(?:\.\d+)?)(?: ([A-Z]))?", place):
            if m.group(1) not in self.sections:
                return "is a whole chapter: name the section" if "." not in m.group(1) else "is no section of the plan"
            return None if not m.group(2) or m.groups() in self.parts else "is no part of that section"
        if re.fullmatch(r"D\d+", place):
            if place in self.open:
                return "is a decision still open"
            return None if place in self.resolved else "is no decision of the plan"
        return None if place.lower() in self.headings else "is no heading of the plan"


class Scenarios:
    """The parity scenarios there are, and which passed on each core as they are written now."""

    def __init__(self, p):
        self.root = p.root
        named = sorted({t[7:].partition("#")[0] for r in p.all() if r.get("progress") == "done" for t in listed(r, "test") if t.startswith("parity:")})
        self.names = {line.split()[0] for line in self.runner("--list").splitlines() if line.strip()} if named else set()
        files = {core: p.root / RUNNER / f"{core}-passes.json" for core in ("v1", "v2")}
        self.passes = {core: json.loads(f.read_text())["scenarios"] if named and f.exists() else {} for core, f in files.items()}
        ask = [s for s in named if s in self.names and any(s in passes for passes in self.passes.values())]
        with concurrent.futures.ThreadPoolExecutor(16) as pool:
            self.digests = dict(zip(ask, pool.map(lambda s: self.runner("--digest", s).strip(), ask)))

    def runner(self, *args):
        """What the parity runner says ('' when it can't: that proves nothing)."""
        run = subprocess.run([sys.executable, "-B", str(self.root / RUNNER / "run.py"), *args], capture_output=True, text=True)
        return run.stdout if run.returncode == 0 else ""

    def steps(self, name):
        """What the scenario's steps do, and the facts they expect."""
        steps = tomllib.loads((self.root / RUNNER / "cases" / f"{name}.toml").read_text()).get("step", [])
        return {s[k] for s in steps for k in ("do", "core") if k in s} | {fact for s in steps for fact in s.get("see", {})}

    def no_pass(self, name, core):
        """Why this scenario proves nothing about that core; None when it passed there as it is now."""
        if name not in self.passes[core]:
            return f"has no recorded pass on {core}"
        return None if self.digests.get(name) == self.passes[core][name]["digest"] else f"was changed after it passed on {core} (a stale pass)"


# ---- what a lane changed ---------------------------------------------------------------------------

def check_lane(p, before, lane, changed_files, report):
    """The answer for each item before and after, whatever rows and groups hold it."""
    for r in p.all():
        if r.get("lane") == lane and is_open(r):
            report.fault("lane.open", f"open in {lane}: {r['id']}")
    for path in changed_files:
        if path in JUDGES:
            report.fault("lane.judge", f"a lane can't change {path}")
        else:
            report.fault("told.file", f"changed: {path}")
    if p.signoffs != before.signoffs:
        report.fault("lane.judge", "a lane can't sign its own GUIDE review")
    if p.known != before.known:
        report.fault("lane.known", f"a lane can't change `known`: {' '.join(sorted(set(p.known) ^ set(before.known)))}")
    for a in p.approvals + before.approvals:
        if a not in p.approvals or a not in before.approvals:
            report.fault("lane.approves", f"a lane can't add, change or remove an approval: {a.get('id')}: {a.get('what')} ({a.get('who')})")
    patterns = {g.get("id"): g.get("covers") for g in p.groups}
    for g in before.groups:
        if patterns.get(g["id"]) != g["covers"]:
            report.fault("lane.group", f"a group keeps its id and its pattern, whatever is split off: {g['id']}")

    was, now = before.owners(), p.owners()
    found = collections.defaultdict(list)  # the same change of many items is one line
    for item in sorted(was.keys() | now.keys()):
        a, b = was.get(item), now.get(item)
        if a is None:
            if item.startswith("behaviour:"):
                found["told.new" if b.get("lane") == lane else "lane.other", b["id"], b.get("what")].append(item)
            continue
        if b is None:
            if item.startswith("behaviour:"):  # else check_items says it
                found["lane.removed", a["id"], ""].append(item)
            continue
        fields = {f for f in (a.keys() | b.keys()) - WHICH if a.get(f) != b.get(f)}
        change = "; ".join(f"{f}: {a.get(f)!r} -> {b.get(f)!r}" for f in sorted(fields - {"progress", "test"}))
        if a.get("lane") != lane:
            if fields or a["id"] != b["id"]:
                found["lane.other", a["id"], f"is {a.get('lane')}'s: {change or 'closed or split'}"].append(item)
            continue
        if a["id"] != b["id"]:
            found["told.split", a["id"], "has a row or group of its own now"].append(item)
        if "lane" in fields:
            found["lane.moved", a["id"], change].append(item)
        elif reworded := fields - A_LANE_FILLS_IN - A_LANE_MAY_SAY - ({"proposed"} if "proposed" not in a else set()):
            found["lane.reworded", a["id"], f"{', '.join(sorted(reworded))}: {change}"].append(item)
        else:
            if fields & A_LANE_MAY_SAY:
                found["told.status", a["id"], f"{a['status']} -> {b['status']}: {b.get('plan') or b.get('reason') or b.get('into')}"].append(item)
            if "proposed" in fields:
                found["told.asks", a["id"], b["proposed"]].append(item)
            if "note" in fields and "note" in a:
                found["told.note", a["id"], f"{a['note']!r} -> {b.get('note')!r}"].append(item)
    words = {"lane.removed": "row removed", "lane.other": "another lane's row",
             "lane.moved": "only the trunk gives an item to another lane", "lane.reworded": "row reworded", "told.new": "new row", "told.note": "a note of the trunk's"}
    for (rule, owner, change), items in sorted(found.items(), key=str):
        which = items[0] + (f" and {len(items) - 1} more" if len(items) > 1 else "") + (f" of {owner}" if owner.startswith("group:") else "")
        report.fault(rule, f"{words.get(rule, 'changed')}: {which}: {change}")

    # whoever wrote it when: what the lane's word stands for
    shown = collections.defaultdict(list)
    excuses, proofs, answers = collections.Counter(), collections.Counter(), {"test": collections.Counter(), "held_by": collections.Counter()}
    for r in p.all():
        if r.get("lane") == lane:
            proofs[proof(p, r)] += size(r)
            if not is_open(r) and r["status"] in ("legacy", "lost"):
                report.fault("told.review", f"closed by review alone, no test: {r['id']} ({size(r)}): {r.get('reason') or r['status']}")
            for test in listed(r, "test") if not is_open(r) else []:
                shown[test].append(r["id"])
            if proof(p, r) in ("a pass on v1 and v2", "a v2 test alone", "changed by plan", "held by a behaviour"):
                field = "held_by" if p.is_logic(r) else "test"
                answers[field].update({x: size(r) for x in set(listed(r, field))})
                if "no_v1_pass" in r:
                    excuses[r["no_v1_pass"]] += size(r)
    for test, ids in sorted(shown.items()):
        report.fault("told.proof", f"{test} proves: {' '.join(ids)}")
    for why, n in excuses.most_common():
        report.fault("told.excuse", f"not tried on v1, {n} items: {why}")
    statuses = [collections.Counter(r["status"] for r in owners.values() if r["lane"] == lane) for owners in (was, now)]
    table = [f"{'items by status':24}" + ", ".join(f"{s} {statuses[0][s]} -> {statuses[1][s]}" for s in STATUSES),
             f"{'items closed by':24}" + ", ".join(f"{what} {n}" for what, n in proofs.most_common()),
             f"{'notes changed or gone':24}{sum(len(items) for (rule, *_), items in found.items() if rule == 'told.note')} items"]
    for field, what in (("test", "tests"), ("held_by", "behaviours")):
        table += [f"{f'{what}, by items' if not n else '':24}{count:6}  {x}" for n, (x, count) in enumerate(answers[field].most_common(10))]
    for line in table:
        report.fault("told.table", line)


def proof(p, row):
    """What closed it."""
    if is_open(row):
        return "nothing: open"
    if row.get("progress") == "suite":
        return f"suite: {row['suite']}"
    if row["status"] in ("legacy", "lost", "changed by plan", "retired"):
        return row["status"]
    if p.is_logic(row):
        return "held by a behaviour"
    return "a pass on v1 and v2" if any(t.startswith("parity:") for t in listed(row, "test")) else "a v2 test alone"


def git(root, *args, check=True):
    run = subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True)
    if check and run.returncode:
        sys.exit(f"check-parity: git {' '.join(args)}: {run.stderr.strip()}")
    return run.stdout if run.returncode == 0 else None


class NoBase(Exception):
    pass


def at_base(root, ref):
    """The parity files where this branch began, and the files that matter that changed since."""
    ref = ref or git(root, "merge-base", "HEAD", TRUNK).strip()

    def read(path):
        text = git(root, "show", f"{ref}:{path}", check=False)
        if text is None:
            raise NoBase(f"{ref[:12]} has no {path}, so there is nothing to compare a lane with. Merge {TRUNK} once W0-B is on it, or say --base")
        return text
    paths = ["--", *JUDGES, *TOLD]
    changed = git(root, "diff", "--name-only", ref, *paths) + git(root, "ls-files", "--others", "--exclude-standard", *paths)
    return Parity(root, read=read), read, sorted(set(changed.split("\n")) - {""})


# ---- v1's source -----------------------------------------------------------------------------------------

def check_source(p, source, report):
    """Every difference between v1's source and the inventory, by name."""
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(REPO / "scripts"))
    import parity_inventory
    try:
        items = parity_inventory.build(source)
    except SystemExit as e:
        return report.fault("source.unreadable", f"v1's source can't be read: {e}")
    if few := parity_inventory.too_few(items):
        return report.fault("source.too-few", f"the extractor finds too few: {'; '.join(few)}")
    old, new = {i["id"]: i for i in p.items}, {i["id"]: i for i in items}
    for i in sorted(new.keys() - old.keys()):
        report.fault("source.new", f"new in v1's source: {i}\n      {new[i]['where']}: {new[i]['text'][:200]}")
    for i in sorted(old.keys() - new.keys()):
        report.fault("source.gone", f"gone from v1's source: {i}")
    for i in sorted(old.keys() & new.keys()):
        if old[i]["text"] != new[i]["text"]:
            report.fault("source.changed", f"changed in v1's source: {i}\n      was: {old[i]['text'][:200]}\n      now: {new[i]['text'][:200]}")


# ---- writing the file --------------------------------------------------------------------------------------

HEADER = """\
# What became of everything v1 does (docs/plans/rust-core-rewrite.md §5). One row for each item of
# v1-inventory.json and v1-logic.json, one line for each row, grouped by kind. scripts/check-parity.py
# checks it and says what each field means; `check-parity.py sync` adds rows for new items and writes this
# file's layout. `v2` names what does it in v2, where that is known. A kept, merged or planned row without `progress` is open.
# v1 is the tag v0.32.3. The line numbers in a behaviour's `where` are v0.32.0's.
"""
KNOWN = """\
# What a row can be merged into: v2's commands, native tools and view fields, as this plan has them so far.
# Only the trunk changes this list. Once the catalogue is generated (W1-A), it is the catalogue's.
"""
ORDER = ("id", "covers", "status", "lane", "v2", "into", "plan", "reason", "replaced_by", "proposed", "what", "where", "progress", "suite", "test", "held_by", "no_v1_pass", "v1_cases", "note", "fp", "seen")


def render(p):
    def line(row):
        # a field this script doesn't know is written too: check_rows names it, nothing drops it
        fields = [f for f in ORDER if f in row] + sorted(f for f in row if f not in ORDER)
        return "  { " + ", ".join(f"{f} = {json.dumps(row[f], ensure_ascii=False)}" for f in fields) + " },"

    def sections(rows, kind_of):
        kinds = collections.defaultdict(list)
        for r in rows:
            kinds[kind_of(r)].append(r)
        for kind in sorted(kinds, key=lambda k: (k != "behaviour", k)):
            yield f"  # ---- {kind}: {len(kinds[kind])} ----"
            yield from (line(r) for r in sorted(kinds[kind], key=lambda r: (r.get("covers", ""), r.get("id", ""))))
    out = [HEADER, KNOWN + "known = [", *(f"  {json.dumps(k)}," for k in p.known), "]", ""]
    if p.approvals:
        out += ["# Losses nobody planned that the user has said yes to. Only the user's word goes here.", "approval = [", *(line(a) for a in p.approvals), "]", ""]
    out += ["# H2 reviews of docs/GUIDE.md: { section, sha256, reviewer, date } (check-parity.py --final).", "guide_signoff = [",
            *(line({**a, "date": str(a.get("date", ""))}) for a in p.signoffs), "]", ""]
    out += ["row = [", *sections(p.rows, lambda r: r.get("id", "?").split(":")[0]), "]", "",
            "# Groups: one answer for all of a file's tests or decisions, or for what its code says and nothing else does.",
            "group = [", *sections(p.groups, lambda g: g["covers"].split(":")[0].replace("*", "facts of a source file")), "]", ""]
    return "\n".join(out)


def lane_of(item, p, owned):
    """The lane that has the item of its kind whose id is most like it: a first guess, for a person to read."""
    known = [i for i in p.items if i["id"] in owned]
    nearest = max(known, key=lambda i: (i["kind"] == item["kind"], len(os.path.commonprefix([i["id"], item["id"]]))))
    return owned[nearest["id"]]["lane"]


def sync(p):
    """Open rows for what has none, and those rows. Everything already there stays word for word."""
    owned = p.owners()
    added = [{"id": i["id"], "status": "kept", "lane": lane_of(i, p, owned), "fp": fingerprint(i)} for i in p.items if i["id"] not in owned]
    p.rows = p.rows + added
    (p.root / ROWS).write_text(render(p))
    return added


def accept(p, ids):
    """The user of this command has read the new text: the answer still fits. Says what each one took."""
    items, owned, took = {i["id"]: i for i in p.items}, p.owners(), []
    for row in p.all():
        if row["id"] not in ids:
            continue
        if "seen" in row:
            new = [i for i in p.items if i["id"] not in owned and pattern(row)(i["id"])]
            owned |= {i["id"]: row for i in new}  # so that a second group can't take them too
            row["seen"] = " ".join([s for s in row["seen"].split() if s in p.by_print] + [fingerprint(i) for i in new])
            took += [f"{row['id']} takes {i['id']}" for i in new]
        else:
            row["fp"] = fingerprint(items.get(row["id"]) or {"id": row["id"], "text": f"{row.get('what')} | {row.get('where')}"})
            took.append(row["id"])
    if gone := set(ids) - {r["id"] for r in p.all()} or not ids:
        sys.exit(f"check-parity: accept takes ids of rows and groups, {'not ' + ' '.join(gone) if ids else 'and there is none'}: nothing written")
    (p.root / ROWS).write_text(render(p))
    return took


# ---- running it ------------------------------------------------------------------------------------------------

COLUMNS = "tested held_by suite_covered suite_pending changed_by_plan merged retired legacy lost open".split()


def counts(p, row, verified):
    # Status counts overlap proof counts: a planned change, too, can be tested or open.
    out = collections.Counter({row["status"].replace(" ", "_"): 1})
    if is_open(row):
        out["open"] += 1
    elif row.get("progress") == "suite":
        out["suite_covered" if verified else "suite_pending"] += 1
    elif row.get("progress") == "done" and row["status"] not in ("legacy", "lost", "retired"):
        out["held_by" if p.is_logic(row) else "tested"] += 1
    return out


def gate(p, report, verified):
    """What the user reads at a wave's gate, and what stops it."""
    lanes = collections.defaultdict(collections.Counter)
    for row in p.all():
        for k in counts(p, row, verified):
            lanes[row["lane"]][k] += size(row)
    columns = COLUMNS
    print(f"{'lane':8}" + "".join(f"{c:>17}" for c in columns) + "   (items of v1)")
    for lane in sorted(lanes):
        print(f"{lane:8}" + "".join(f"{lanes[lane][c]:17}" for c in columns))
    print(f"{'all':8}" + "".join(f"{sum(l[c] for l in lanes.values()):17}" for c in columns))
    lost = [r for r in p.all() if r["status"] == "lost"]
    print(f"\nlosses nobody planned, approved by the user: {len(lost)}")
    for r in lost:
        print(f"  {r['id']}")
    reviewed = [r for r in p.all() if r["status"] in ("legacy", "lost")]
    print(f"\nclosed by review alone, without a test: {len(reviewed)} rows for {sum(map(size, reviewed))} items")
    for r in reviewed:
        print(f"  {r['id']} ({size(r)}, {r['lane']}): {r.get('reason') or r['status']}")
    for r in p.all():
        if "proposed" in r:
            report.fault("gate.question", f"waits for the user: {r['id']}: {r['proposed']}")


def run(root, source=None, lane=None, base=None, want_gate=False, final=False, ran=(), manifest_path=None):
    """A report of everything that is wrong, and of what the reader has to know."""
    report = Report()
    try:
        p = Parity(root)
        if lane:
            before, read, changed = at_base(root, base)
            # judged by the plan and the inventory it started from, whatever it did to its own copies
            p = Parity(root, rows=(p.root / ROWS).read_text(), read=read)
        ran = evidence(p.root, manifest_path, report) if final or manifest_path else results(p.root / file for file in ran)
        check_replacements(p, report)
        check_actions(p, report, final)
        if final:
            check_guide(p, report)
        verified = bool(manifest_path) and not report.faults
        if lane and not verified and any(r.get("progress") == "suite" and r.get("lane") == lane for r in p.all()):
            report.fault("evidence.missing-suite", f"{lane} needs --evidence MANIFEST for its suite items")
    except (OSError, tomllib.TOMLDecodeError, json.JSONDecodeError, KeyError, xml.etree.ElementTree.ParseError) as e:
        report.fault("files.unreadable", f"can't read the parity files: {e}")
        return report
    check_items(p, report)
    check_scenes(p, report)
    check_rows(p, report, ran, closing=lambda row: final or lane and row.get("lane") == lane)
    if source:
        check_source(p, source, report)
    if lane and lane not in Plan(p.plan).lanes:
        report.fault("lane.unknown", f"no lane {lane} in the plan")
    elif lane:
        check_lane(p, before, lane, changed, report)
    if want_gate or final:
        gate(p, report, verified)
    open_rows = [r for r in p.all() if is_open(r)]
    if final:
        for r in open_rows:
            report.fault("final.open", f"open: {r['id']}")
        if not p.frozen:
            report.fault("final.not-frozen", "the inventory is not frozen: it has to be of the last v1 release")
    totals = collections.Counter()
    for r in p.all():
        totals.update(counts(p, r, verified))
    print(f"{len(p.items)} items of v1 in {len(p.rows)} rows and {len(p.groups)} groups; by entry (statuses overlap proofs):")
    print("  " + "  ".join(f"{k}={totals[k]}" for k in COLUMNS))
    edges = [r for r in p.rows if r.get("id") in EDGES]
    print(f"  extracted behaviours: {sum(map(is_open, edges))} open, {sum(r.get('progress') == 'done' for r in edges)} done")
    if not (lane or final) and (n := len({t for r in p.all() if r.get("progress") == "done" for t in listed(r, "test") if t.startswith("v2:")})):
        print(f"{n} v2 tests are named by closed rows. Whether they pass, only --lane (--ran or --evidence) and --final (--evidence) look at")
    return report


def main():
    a = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    a.add_argument("do", nargs="?", choices=["sync", "accept"])
    a.add_argument("ids", nargs="*")
    a.add_argument("--source")
    a.add_argument("--lane")
    a.add_argument("--base")
    a.add_argument("--gate", action="store_true")
    a.add_argument("--final", action="store_true")
    a.add_argument("--self-test", action="store_true")
    a.add_argument("--mutants", action="store_true")
    a.add_argument("--evidence", metavar="MANIFEST")
    a.add_argument("--ci-artifacts", nargs=2, metavar=("DIR", "SHA"), help="assemble and check the manifest of this run's downloaded JUnit artifacts")
    a.add_argument("--ran", nargs="+", default=[], metavar="FILE", help="JUnit XML of direct v2 tests, for --lane only")
    a = a.parse_args()
    if a.ci_artifacts:
        a.evidence = manifest(*a.ci_artifacts).resolve()
    if a.mutants:
        return mutants()
    if a.self_test:
        return self_test(a.source)
    if a.do == "sync":
        added = sync(Parity(REPO))
        print(f"{len(added)} rows added" + "".join(f"\n  {r['lane']} {r['id']}" for r in added[:200]))
        return 0
    if a.do == "accept":
        print("\n".join(accept(Parity(REPO), a.ids)))
        return 0
    try:
        report = run(REPO, a.source, a.lane, a.base, a.gate, a.final, [os.path.abspath(f) for f in a.ran], os.path.abspath(a.evidence) if a.evidence else None)
    except NoBase as e:
        print(f"check-parity: {e}", file=sys.stderr)
        return 3
    if a.lane:
        print(f"for {a.lane}'s parity reviewer: {len(report.told)} things")
    for _, line in sorted(report.told, key=lambda told: told[0] != "told.table"):
        print("  " + line)
    for rule, line in report.faults[:300]:
        print(f"  [{rule}] {line}")
    if report.faults:
        print(f"check-parity: {len(report.faults)} problems" + (" (the first 300 shown)" if len(report.faults) > 300 else ""))
    return 1 if report.faults else 0


# ---- does this script catch what it says? -------------------------------------------------------------------------

STAND_IN_RUNNER = """import hashlib, pathlib, sys
cases = pathlib.Path(__file__).parent / "cases"
print("\\n".join(f.stem for f in cases.iterdir()) if sys.argv[1] == "--list" else hashlib.sha256((cases / (sys.argv[2] + ".toml")).read_bytes()).hexdigest())
"""
A_TEST = "v2:deckhand-core::it_works"
CORE, WEB, SMT = "crates/deckhand-core/src/lib.rs", "web/tests/link.test.ts", "tests/formal/smt/run.mjs"
PANEL, WINDOW = "window/defaults/tests/ide.test.ts", "window/src/app.rs"
CODE = {CORE: "#[test]\nfn it_works() {}\n#[test]\nfn it_fails() {}\n#[test]\nfn it_holds() {}\nsays! { not_yet 7; }\n", WEB: "test('it says so', () => {});\n", SMT: "const SUITES = [\n  ['scope', scope],\n];\n",
        PANEL: 'test("alone", () => {});\ndescribe("the tree", () => {\n  test("a file opens", () => {});\n});\n', WINDOW: "#[test]\nfn a_menu() {}\n",
        WINDOW_ROWS: (REPO / WINDOW_ROWS).read_text(), "window/defaults/lib/store.test.ts": 'test("alone", () => {});\n'}
A_CASE = '[[step]]\ndo = "stage it"\nsee = { "what is staged" = 1 }\n'
A_STEP = "#stage it"
RAN = """<testsuites><testsuite name="deckhand-core">
<testcase name="it_works"/><testcase name="it_fails"><failure/></testcase><testcase name="not_yet"><skipped/></testcase>
</testsuite><testsuite name="deckhand-core::it"><testcase name="rules::it_holds"/></testsuite></testsuites>"""


class Tree:
    """A small copy of the real files: a few items of each kind, with their real answers, only one of them done."""

    def __init__(self, at):
        self.root = at
        real = Parity(REPO)
        by_kind = collections.defaultdict(list)
        for item in real.items:
            by_kind[item["kind"]].append(item)
        # from the front and the back of each kind, so that both rows and groups are in
        items = [i for all_ in by_kind.values() for i in {id(i): i for i in [*all_[:3], *all_[-3:]]}.values()]
        legacy = next(g for g in real.groups if g["status"] == "legacy" and g["covers"].startswith("test_odin:"))
        named = {s for g in [legacy, procedures(real), group_of(real, "W3-A"), group_of(real, "W4-A")] for s in g["seen"].split()[:12]}
        # a scene with a file of its own that other lanes' scenes list too, and a file they share
        named_too = {"window_action:add_cursor_above", "scene:services-page", "scene:services-basic", "scene:setup", *(f"test_shell:tests/scripts/{f}" for f in ("services-page.sh", "fake-pi-json.py"))}
        items += [i for i in real.items if (fingerprint(i) in named or i["id"] in named_too) and i not in items]
        items = [i for i in items if i["kind"] != "window_action" or i["id"] == "window_action:add_cursor_above"]
        prints = {fingerprint(i) for i in items}
        ids = {i["id"] for i in items}
        real.rows = [r for r in real.rows if r["id"] in ids or r["id"].startswith("behaviour:")]
        for r in real.rows:
            r.pop("proposed", None)
        # nothing is done yet: what a lane really closed names tests and v1 cases that aren't in here
        for r in [*real.rows, *real.groups]:
            if r["status"] == "retired":
                r.update(status="kept")
                del r["reason"], r["replaced_by"]
            for field in ("progress", "suite", "test", "held_by", "no_v1_pass", "v1_cases"):
                r.pop(field, None)
        for g in real.groups:
            g["seen"] = " ".join(s for s in g["seen"].split() if s in prints)
        real.groups = [g for g in real.groups if g["seen"]]
        real.items = items
        real.frozen = False
        first(real, "kept", ids_from="command:").update(progress="done", test="parity:stage_one_hunk" + A_STEP)
        lost = first(real, "kept")
        lost.update(status="lost")
        real.approvals = [{"id": lost["id"], "who": "the user", "date": "2027-01-01", "what": "it may go"}]
        (at / "docs/plans").mkdir(parents=True)
        (at / "scripts").mkdir()
        guide = "## First\nWords.\n````markdown\n## Prompt\n```sh\n```\n````\n"
        real.signoffs = [dict(section="First", reviewer="Test", date="2026-01-01", sha256=hashlib.sha256(guide.encode()).hexdigest())]
        fixtures = {ACTIONS: 'ACTIONS: &[ActionSpec] = &[a("add_cursor_above", "Add cursor above", C::Editor, "", "", "Editor tabs"),];',
                    "window/src/protected.rs": "",
                    "window/src/commands.rs": 'const FOCUS: &[(&str, &str)] = &[("add_cursor_above", "cursor")];',
                    DOCS: "raise SystemExit(0)\n", GUIDE: guide}
        for path, text in {**CODE, **fixtures, COMMANDS: json.dumps(dict.fromkeys(json.loads((REPO / COMMANDS).read_text())))}.items():
            (at / path).parent.mkdir(parents=True, exist_ok=True)
            (at / path).write_text(text)
        (at / "ran.xml").write_text(RAN)
        (at / PLAN).write_text(real.plan)
        for judge in JUDGES[2:]:
            if judge == DOCS:
                continue  # the fixture above runs this guard without needing the whole app
            (at / judge).write_text((REPO / judge).read_text())
        cases = at / RUNNER / "cases"
        cases.mkdir(parents=True)
        (at / RUNNER / "run.py").write_text(STAND_IN_RUNNER)
        for name in ("stage_one_hunk", "not_on_v1", "not_on_v2"):
            (cases / f"{name}.toml").write_text(A_CASE)
        passed = {"digest": hashlib.sha256(A_CASE.encode()).hexdigest()}
        for core in ("v1", "v2"):
            (at / RUNNER / f"{core}-passes.json").write_text(json.dumps({"scenarios": {n: passed for n in ("stage_one_hunk", "not_on_v1", "not_on_v2") if n != f"not_on_{core}"}}))
        for args in (["init", "-q"], ["add", "scripts"], ["commit", "-m", "before there was a list"]):
            git(at, *self.me, *args)
        write(at, real)
        for args in (["add", "-A"], ["commit", "-m", "base"]):
            git(at, *self.me, *args)
        suites = {}
        for name, platform in SUITES.items():
            suites[name] = {"platform": platform, "junit": [name + ".xml"], "min_cases": 1}
            body = RAN.replace("<failure/>", "")
            if name == "window-rows":
                body = f'<testsuite name="{WINDOW_ROWS}"><testcase name="action_dispatch"/><testcase name="window_action"/><testcase name="window_own_action"/><testcase name="control"/><testcase name="pill"/></testsuite>'
            elif name.startswith("window-"):
                body = f'<testsuite name="deckhand"><testcase name="{DISPATCH.split("::", 1)[1]}"/></testsuite>'
            (at / (name + ".xml")).write_text(body)
        (at / "evidence.json").write_text(json.dumps({"sha": git(at, "rev-parse", "HEAD").strip(), "suites": suites}))

    me = ["-c", "user.name=test", "-c", "user.email=test@localhost", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]


def write(root, p):
    (root / ROWS).write_text(render(p))
    for path, logic in ((INVENTORY, False), (LOGIC, True)):
        (root / path).write_text(json.dumps({"frozen": p.frozen, "items": [i for i in p.items if (i["kind"] == "logic") == logic]}))


def first(p, status="kept", lane=None, ids_from="", done=False):
    """The first row of its kind, never a behaviour or a procedure unless asked."""
    return next(r for r in p.rows if r["status"] == status and is_open(r) != done and lane in (None, r["lane"])
                and r["id"].startswith(ids_from) and (ids_from or not r["id"].startswith(("behaviour:", "logic:"))))


def group_of(p, lane):
    """A group of that lane which is no list of procedures: its largest."""
    return max((g for g in p.groups if g["lane"] == lane and g["status"] == "kept" and not g["covers"].startswith("logic:")), key=size)


def procedures(p):
    return next(g for g in p.groups if g["covers"].startswith("logic:") and g["lane"] == "W3-A")


def planted():
    """(what goes wrong, how: a change to a fresh copy, how it is run, [(rule, words)] that must be said and nothing else)."""
    lane, final = {"lane": "W3-A", "base": "HEAD", "ran": ["ran.xml"]}, {"final": True, "manifest_path": "evidence.json"}
    USUAL = [("told.excuse", ""), ("told.table", ""), ("told.proof", f"{A_TEST} proves: "), ("told.review", "closed by review alone, no test: ")]  # what a lane that is finished always says here

    def on(change, *which, **more):
        return lambda t, p: change(first(p, *which, **more))

    def set_(*which, ids_from="", done=False, **fields):
        return on(lambda r: r.update(fields), *which, ids_from=ids_from, done=done)

    def finished(test, *which, **fields):
        return set_(*which, progress="done", test=test, **fields)
    excuse = {"no_v1_pass": "can't be seen outside", "v1_cases": ["behaviour:attach-reopens-views"]}

    def finish(p, lane="W3-A"):
        for r in p.all():
            if lane in (None, r["lane"]) and is_open(r):
                r.update(progress="done", **({"held_by": [holder(p)["id"]]} if (r.get("covers") or r["id"]).startswith("logic:") else {"test": A_TEST, **excuse}))

    def holder(p):
        """The behaviour that holds all procedures here; never the one that `behaviour` finds."""
        return [r for r in p.rows if r["id"].startswith("behaviour:") and r["lane"] == "W3-A" and r["status"] == "kept" and r["id"] not in EDGES][-1]

    def bypass(p, rows, covers):
        """What the lane finished with a test goes without one, with a pattern that says it is a procedure."""
        for r in rows:
            if r["lane"] == "W3-A" and r.get("test") == A_TEST and r is not holder(p):
                del r["test"]
                r.update(held_by=[holder(p)["id"]], covers=covers + r.get("covers", ""))

    def in_lane(change):
        """A lane that finished its rows, and did one thing more."""
        return lambda t, p: (finish(p), change(t, p))[1]

    def item(p, r):
        return next(i for i in p.items if i["id"] == r["id"])

    def behaviour(p, lane="W3-A"):
        return next(r for r in p.rows if r["id"].startswith("behaviour:") and r["lane"] == lane and r["id"] not in EDGES)

    def lose(r):
        r.update(status="lost")

    def approval(r):
        return {"id": r["id"], "who": "the user", "date": "2027-01-01", "what": "it goes"}

    def new_behaviour(lane):
        r = {"id": "behaviour:new", "status": "kept", "lane": lane, "what": "something else it does", "where": "x.odin", "progress": "done", "test": A_TEST, **excuse}
        return r | {"fp": fingerprint({"id": r["id"], "text": f"{r['what']} | {r['where']}"})}

    def split(t, p, of="W3-A", **fields):
        """One item leaves its group for a row of its own."""
        g = group_of(p, of)
        print_, _, g["seen"] = g["seen"].partition(" ")
        i = next(i for i in p.items if fingerprint(i) == print_)
        p.rows.append({**{k: v for k, v in g.items() if k not in WHICH}, "id": i["id"], "fp": print_, **fields})

    def edit(path, change):
        return lambda t, p: (t.root / path).write_text(change((t.root / path).read_text()))

    def both(*changes):
        return lambda t, p: [c(t, p) for c in changes]

    def held_by_legacy(t, p):
        b = holder(p)
        b.update(status="legacy", reason="an old format")
        procedures(p).update(progress="done", held_by=[b["id"]])

    def lane_is(id_, lane):
        def change(t, p):
            old = p.owners()[id_]
            print_ = fingerprint(next(i for i in p.items if i["id"] == id_))
            if "seen" not in old:
                return old.update(lane=lane)
            old["seen"] = " ".join(s for s in old["seen"].split() if s != print_)
            p.groups = [g for g in p.groups if g["seen"]]
            p.rows.append({"id": id_, "status": "kept", "lane": lane, "fp": print_})
        return change

    def stale(text):
        passes = json.loads(text)
        passes["scenarios"]["stage_one_hunk"]["digest"] = "0" * 64
        return json.dumps(passes)

    def gone(t, p):
        (t.root / RUNNER / "cases/stage_one_hunk.toml").unlink()
    legacy_group = lambda p: next(g for g in p.groups if g["status"] == "legacy" and g["covers"].startswith("test_odin:"))
    new_test = lambda t, p: p.items.append({"id": legacy_group(p)["covers"].replace("*", "a_value_is_clamped"), "kind": "test_odin", "where": "x", "text": "new"})
    noted = lambda p: next(r for r in p.all() if r["lane"] == "W3-A" and "note" in r)
    known = lambda t, p: p.known.append("agent.everything")
    approve = lambda t, p, **f: (r := first(p), lose(r), p.approvals.append({**approval(r), **f}))
    matrix = {"manifest_path": "evidence.json"}
    retire = {"status": "retired", "reason": "scraped literal", "replaced_by": "core"}
    suite = {"progress": "suite", "suite": "window-rows"}

    def manifest_change(change):
        def changed(text):
            data = json.loads(text)
            change(data)
            return json.dumps(data)
        return edit("evidence.json", changed)

    def release(t, p):
        finish(p, None)
        p.frozen = True

    return [
        ("complete release evidence", release, final, []),
        ("raw XML cannot close a release", release, {"final": True, "ran": ["ran.xml"]}, [("evidence.missing-suite", "--evidence"), ("test.not-passed", "it_works")]),
        ("stale evidence", manifest_change(lambda d: d.update(sha="0" * 40)), matrix, [("evidence.sha", "not HEAD")]),
        ("empty matrix", manifest_change(lambda d: d.update(suites={})), matrix, [("evidence.manifest-nonempty", "suites")]),
        ("no XML", manifest_change(lambda d: d["suites"]["pi"].update(junit=[])), matrix, [("evidence.manifest-nonempty", "pi")]),
        ("wrong platform", manifest_change(lambda d: d["suites"]["window-win"].update(platform="linux")), matrix, [("evidence.missing-suite", "window-win")]),
        *(("no " + name, manifest_change(lambda d, n=name: d["suites"].pop(n)), matrix, [("evidence.missing-suite", name)]) for name in SUITES),
        ("zero cases", edit("web.xml", lambda s: '<testsuite name="web"/>'), matrix, [("evidence.empty", "web")]),
        ("all skipped", edit("pi.xml", lambda s: '<testsuite name="pi"><testcase name="ignored"><skipped/></testcase></testsuite>'), matrix, [("evidence.empty", "pi")]),
        ("reused XML", manifest_change(lambda d: d["suites"]["pi"].update(junit=["web.xml"])), matrix, [("evidence.empty", "reused")]),
        ("one empty file among passes", both(edit("ran.xml", lambda s: "<testsuites/>"), manifest_change(lambda d: d["suites"]["pi"]["junit"].append("ran.xml"))), matrix, [("evidence.empty", "ran.xml")]),
        ("minimum not met", manifest_change(lambda d: d["suites"]["pi"].update(min_cases=4)), matrix, [("evidence.empty", "fewer than 4")]),
        ("unreferenced failure", edit("formal.xml", lambda s: RAN), matrix, [("evidence.failed", "formal")]),
        ("missing XML", lambda t, p: (t.root / "web.xml").unlink(), matrix, [("evidence.empty", "web")]),
        ("no artifacts downloaded", lambda t, p: manifest(t.root / "target/junit", git(t.root, "rev-parse", "HEAD").strip()),
         {"manifest_path": "target/junit/evidence.json"}, [("evidence.empty", "core-linux"), ("action.dispatch", "window-rows")]),
        ("zero commands", edit(COMMANDS, lambda s: "{}"), {}, [("evidence.manifest-nonempty", COMMANDS), ("row.command", "v2 has no command")]),
        ("missing dispatch proof", edit("window-rows.xml", lambda s: s.replace("action_dispatch", "anything")), matrix, [("action.dispatch", "action_dispatch")]),
        ("dropped action", edit(ACTIONS, lambda s: s.replace("add_cursor_above", "gone")), {}, [("action.registry", "add_cursor_above"), ("action.dispatch", "gone")]),
        ("different action command", edit(ACTIONS, lambda s: s.replace('"", "Editor tabs"', '"tab.close", "Editor tabs"')), {}, [("action.registry", "add_cursor_above")]),
        ("dead action", edit("window/src/commands.rs", lambda s: ""), {}, [("action.dispatch", "add_cursor_above")]),
        ("unsigned section", both(release, edit(GUIDE, lambda s: s + "## New\nMore.\n")), final, [("guide.unsigned", "New")]),
        ("inline code before a heading", both(release, edit(GUIDE, lambda s: "```foo```\n" + s)), final, []),
        ("edited fenced example", both(release, edit(GUIDE, lambda s: s.replace("Prompt", "Script"))), final, [("guide.stale", "First")]),
        ("duplicate heading", both(release, edit(GUIDE, lambda s: s + s)), final, [("guide.unsigned", "ambiguous")]),
        ("a lane signs its own guide", in_lane(lambda t, p: p.signoffs.clear()), lane, [("lane.judge", "GUIDE"), *USUAL]),
        ("docs check fails", both(release, edit(DOCS, lambda s: "raise SystemExit(1)")), final, [("guide.coverage", DOCS)]),
        ("extracted case removed", lambda t, p: p.rows.remove(next(r for r in p.rows if r["id"] in EDGES)), {}, [("retired.edge", "behaviour:")]),
        *((f"{status} {rule}", set_(status, **fields), {}, [(rule, "not eligible")]) for status in ("merged", "changed by plan") for rule, fields in (("retired.disallowed", retire), ("suite.disallowed", suite))),
        *((f"{kind} {rule}", set_(ids_from="behaviour:attach-reopens-views" if kind == "behaviour" else "command:", **fields), {}, [(rule, "not eligible")]) for kind in ("command", "behaviour") for rule, fields in (("retired.disallowed", retire), ("suite.disallowed", suite))),
        ("user data", lambda t, p: next(r for r in p.rows if r["id"].startswith("store:") and r["id"] not in INTERNAL).update(**retire), {}, [("retired.disallowed", "store:")]),
        ("real group masquerading as a suite", lambda t, p: next(g for g in p.groups if g["covers"] == "authority:*" and g["status"] == "kept").update(**suite), {}, [("suite.disallowed", "not the audited")]),
        ("authority group", lambda t, p: next(g for g in p.groups if g["covers"] == "authority:*" and g["status"] == "kept").update(**retire), {}, [("retired.disallowed", "not the audited")]),
        ("a clean lane", in_lane(lambda t, p: None), lane, USUAL),
        ("a file that can't be read", edit(ROWS, lambda s: s + "["), {}, [("files.unreadable", "can't read the parity files")]),
        # one answer for each item
        ("a row removed", lambda t, p: p.rows.remove(first(p)), {}, [("item.no-row", "no row: ")]),
        ("a row for nothing", lambda t, p: p.rows.append({**first(p), "id": "command:never_was"}), {}, [("row.for-nothing", "command:never_was")]),
        ("a row twice", lambda t, p: p.rows.append(dict(first(p))), {}, [("row.twice", "2 rows or groups are called ")]),
        ("a group's name twice", lambda t, p: p.groups[1].update(id=p.groups[0]["id"]), {}, [("row.twice", "2 rows or groups are called group:")]),
        ("a row without an id", lambda t, p: p.rows.append({k: v for k, v in behaviour(p).items() if k != "id"}), {}, [("row.no-id", "1 rows or groups have no id")]),
        ("an item in two groups", lambda t, p: p.groups.append({**p.groups[0], "id": "group:again"}), {}, [("item.two-answers", "group:again")]),
        ("an item in a group and a row", lambda t, p: p.rows.append({"id": (i := next(i for i in p.items if fingerprint(i) in p.groups[0]["seen"].split()))["id"], "fp": fingerprint(i), "status": "kept", "lane": "W3-A"}), {}, [("item.two-answers", "has a row and groups")]),
        ("a group that names an item twice", lambda t, p: p.groups[0].update(seen=p.groups[0]["seen"] + " " + p.groups[0]["seen"].split()[0]), {}, [("item.two-answers", "groups that answer for it: group:")]),
        ("an empty group", lambda t, p: p.groups.append({**p.groups[0], "id": "group:empty", "seen": ""}), {}, [("group.gone", "group:empty: 0 of its 0 items")]),
        ("a group that covers nothing", lambda t, p: p.groups[0].update(covers=""), {}, [("group.covers", "`covers` doesn't cover ")]),
        ("an item of a group is gone", lambda t, p: p.items.remove(next(i for i in p.items if fingerprint(i) == p.groups[0]["seen"].split()[0])), {}, [("group.gone", "1 of its ")]),
        ("a new test in a legacy group's file", new_test, {}, [("item.no-row", "a_value_is_clamped\n      new or reworded beside group:")]),
        ("v1's text changed", lambda t, p: item(p, first(p)).update(text="8 instead of 16"), {}, [("item.reworded", "changed in v1 since its row was written: ")]),
        ("an item twice", lambda t, p: p.items.append(dict(p.items[0])), {}, [("item.twice", "the same id")]),
        ("a reworded behaviour", lambda t, p: behaviour(p).update(what="something easier"), {}, [("behaviour.reworded", "reworded behaviour: behaviour:")]),
        ("a behaviour that says nothing", lambda t, p: behaviour(p).update(what=" "), {}, [("behaviour.words", "a behaviour says `what`")]),
        # its words
        ("an unknown lane", set_(lane="W9-Z"), {}, [("row.lane", "unknown lane 'W9-Z'")]),
        ("an unknown status", set_(status="replaced"), {}, [("row.status", "unknown status 'replaced'")]),
        ("a command that v2 hasn't got", lambda t, p: first(p, "kept", ids_from="command:").update(v2="tab.close, memory.log_nothing"), {}, [("row.command", "v2 has no command memory.log_nothing")]),
        ("a misspelled field", set_(reasn="x"), {}, [("row.field", "has no field reasn")]),
        ("a row with a pattern", set_(covers="logic:"), {}, [("row.field", "has no field covers")]),
        ("half done", set_(progress="almost"), {}, [("row.progress", 'progress is "done" or left out')]),
        ("legacy without a reason", set_(status="legacy"), {}, [("legacy.reason", "legacy needs a reason")]),
        ("legacy: who may send a command that stays", lambda t, p: next(g for g in p.groups if g["covers"] == "authority:*" and g["status"] == "kept").update(status="legacy", reason="an old command"), {}, [("legacy.authority", "so who may send it does too: authority:")]),
        ("legacy for a blank", set_(status="legacy", reason=" "), {}, [("legacy.reason", "legacy needs a reason")]),
        ("merged into nothing", set_(status="merged"), {}, [("merged.target", "merged into ''")]),
        ("merged into something unknown", set_(status="merged", into="job.run, job.fly"), {}, [("merged.target", "merged into 'job.fly'")]),
        ("a plan section that isn't there", set_(status="changed by plan", plan="§3.99"), {}, [("plan.place", "§3.99 is no section of the plan")]),
        ("a whole chapter of the plan", set_(status="changed by plan", plan="§3"), {}, [("plan.place", "§3 is a whole chapter")]),
        ("a whole chapter by its name", set_(status="changed by plan", plan="3. v2 Architecture"), {}, [("plan.place", "is no heading of the plan")]),
        ("a part of a section that isn't there", set_(status="changed by plan", plan="§3.10 Z"), {}, [("plan.place", "§3.10 Z is no part of that section")]),
        ("a plan decision still open", both(set_(status="changed by plan", plan="D98"), edit(PLAN, lambda s: s.replace("### Open\n", "### Open\n| D98 | Nobody knows yet |\n"))), {}, [("plan.place", "D98 is a decision still open")]),
        ("a plan decision that isn't there", set_(status="changed by plan", plan="D99"), {}, [("plan.place", "D99 is no decision of the plan")]),
        ("a planned change with no place", set_(status="changed by plan"), {}, [("plan.place", "(nothing) is no heading of the plan")]),
        ("a plan that ends with its decisions", both(set_(status="changed by plan", plan="D8"), edit(PLAN, lambda s: s[:s.index("### Open\n")])), {}, []),
        ("an unapproved loss", on(lose), {}, [("lost.unapproved", "unplanned loss the user has not approved: ")]),
        ("an approved loss", approve, {}, []),
        ("an approval with no name", lambda t, p: approve(t, p, who=" "), {}, [("approval.words", "an approval needs id, who, date and what")]),
        ("a question to the user", set_(proposed="loss: nobody uses it"), {"want_gate": True}, [("gate.question", "waits for the user: ")]),
        ("a question that asks nothing", set_(proposed="loss: "), {}, [("row.proposed", "proposed is")]),
        ("a scene's file in another lane", lane_is("test_shell:tests/scripts/services-page.sh", "W5-F"), {}, [("scene.files", "tests/scripts/services-page.sh is W5-F's, but its scenes are not: services-page (W5-B)")]),
        ("a scene given away without its files", lane_is("scene:services-page", "W5-C"), {}, [("scene.files", "services-page (W5-C)")]),
        # its test
        ("done without a test", set_(progress="done"), {}, [("done.no-test", "done without a test: ")]),
        ("a test in words", finished("tested by hand", **excuse), {}, [("test.missing", 'tested by hand is not "parity:<scenario>#<step>"')]),
        ("a v2 test", finished(A_TEST, **excuse), {}, []),
        ("a web test and a proof", finished(["v2:web/link.test.ts::it says so", "v2:formal-smt::scope", "v2:formal-smt::scope::never::nobody"], **excuse), {}, []),
        ("a v2 test that was renamed", both(finished(A_TEST, **excuse), edit(CORE, lambda s: s.replace("fn it_works", "/// `it_works` was here\nfn it_does_better"))), {}, [("test.gone", "it_works isn't in the code any more")]),
        ("a v2 test of a crate that is gone", finished("v2:deckhand-other::it_works", **excuse), {}, [("test.gone", "deckhand-other::it_works isn't in the code")]),
        ("a web test that was renamed", both(finished("v2:web/link.test.ts::it says so", **excuse), edit(WEB, lambda s: s.replace("so", "more"))), {}, [("test.gone", "it says so isn't in the code")]),
        ("a proof that was taken out", both(finished("v2:formal-smt::scope", **excuse), edit(SMT, lambda s: s.replace("'scope'", "'scopes'"))), {}, [("test.gone", "formal-smt::scope isn't in the code")]),
        ("the window's own tests, a panel's and its lists", finished(["v2:deckhand::app::a_menu", f"v2:{PANEL}::the tree > a file opens", f"v2:{PANEL}::alone", f"v2:{WINDOW_ROWS}::shortcut"], **excuse), {}, []),
        ("a window test that was renamed", both(finished("v2:deckhand::app::a_menu", **excuse), edit(WINDOW, lambda s: s.replace("a_menu", "menus"))), {}, [("test.gone", "a_menu isn't in the code")]),
        ("a panel test that was renamed", both(finished(f"v2:{PANEL}::the tree > a file opens", **excuse), edit(PANEL, lambda s: s.replace("a file", "one"))), {}, [("test.gone", "a file opens isn't in the code")]),
        ("a panel test in another group", finished(f"v2:{PANEL}::the tree > alone", **excuse), {}, [("test.gone", "the tree > alone isn't in the code")]),
        ("a panel test whose name only got longer", both(finished(f"v2:{PANEL}::alone", **excuse), edit(PANEL, lambda s: s.replace("alone", "alone (v2)"))), {}, [("test.gone", "ide.test.ts::alone isn't in the code")]),
        ("a panel test that is a comment now", both(finished(f"v2:{PANEL}::alone", **excuse), edit(PANEL, lambda s: "// " + s)), {}, [("test.gone", "ide.test.ts::alone isn't in the code")]),
        ("a panel test with quotes in its name", both(finished(f'v2:{PANEL}::says "no" > it\'s > so', **excuse), edit(PANEL, lambda s: s + """describe('says "no"', () => {\n  test("it\\'s > so", () => {});\n});\n""")), {}, []),
        ("a kind that the window's check doesn't have", finished(f"v2:{WINDOW_ROWS}::close", **excuse), {}, [("test.gone", "::close isn't in the code")]),
        ("a test file that is none of the panels'", finished("v2:window/defaults/lib/store.test.ts::alone", **excuse), {}, [("test.gone", "store.test.ts::alone isn't in the code")]),
        ("a kept row whose test never ran on v1", finished(A_TEST, v1_cases=excuse["v1_cases"]), {}, [("test.v1-reason", "neither a pass on v1 nor the reason there is none")]),
        ("a blank for why it never ran on v1", finished(A_TEST, **{**excuse, "no_v1_pass": " "}), {}, [("test.v1-reason", "neither a pass on v1")]),
        ("a merged row whose test never ran on v1", finished(A_TEST, "merged", v1_cases=excuse["v1_cases"]), {}, [("test.v1-reason", "neither a pass on v1")]),
        ("v1 cases that aren't there", finished(A_TEST, **{**excuse, "v1_cases": ["test_odin:x"]}), {}, [("test.v1-cases", "doesn't name items of the inventory")]),
        ("a planned change with a v2 test", finished(A_TEST, "changed by plan"), {}, []),
        ("a planned change with a scenario", finished("parity:not_on_v1" + A_STEP, "changed by plan"), {}, []),
        ("a planned change with a scenario that didn't pass on v2", finished("parity:not_on_v2" + A_STEP, "changed by plan"), {}, [("test.no-v2-pass", "has no recorded pass on v2")]),
        ("a planned change with an empty scenario", finished("parity:", "changed by plan"), {}, [("test.missing", "parity: is no scenario")]),
        ("a planned change with a scenario that isn't there", finished("parity:nonexistent", "changed by plan"), {}, [("test.missing", "parity:nonexistent is no scenario")]),
        ("a scenario with no pass on v1", finished("parity:not_on_v1" + A_STEP), {}, [("test.no-pass", "parity:not_on_v1#stage it has no recorded pass on v1")]),
        ("a stale pass", edit(f"{RUNNER}/v1-passes.json", stale), {}, [("test.no-pass", "was changed after it passed on v1 (a stale pass)")]),
        ("a scenario that passed on v1 only", finished("parity:not_on_v2" + A_STEP), {}, [("test.no-v2-pass", "parity:not_on_v2#stage it has no recorded pass on v2")]),
        ("a pass on v2 that is stale", edit(f"{RUNNER}/v2-passes.json", stale), {}, [("test.no-v2-pass", "was changed after it passed on v2 (a stale pass)")]),
        ("a fact the scenario expects", finished("parity:stage_one_hunk#what is staged"), {}, []),
        ("a scenario without the step that shows it", finished("parity:stage_one_hunk"), {}, [("test.not-tied", "doesn't name a step of the scenario")]),
        ("a step that isn't there", finished("parity:stage_one_hunk#commit it"), {}, [("test.not-tied", "stage_one_hunk#commit it doesn't name a step")]),
        ("a scenario that is gone", gone, {}, [("test.missing", "parity:stage_one_hunk#stage it is no scenario")]),
        ("a procedure with nothing that holds it", lambda t, p: procedures(p).update(progress="done"), {}, [("logic.held-by", "doesn't name the behaviour rows")]),
        ("a procedure held by something else", lambda t, p: procedures(p).update(progress="done", held_by=[first(p)["id"]]), {}, [("logic.held-by", "doesn't name the behaviour rows")]),
        ("a procedure held by what is legacy", held_by_legacy, {}, [("logic.held-by", "doesn't name the behaviour rows")]),
        ("procedures and tests in one group", lambda t, p: (g := procedures(p), o := group_of(p, "W3-A"), g.update(covers="*", seen=g["seen"] + " " + o["seen"]), p.groups.remove(o)), {}, [("group.mixed", "need different proof")]),
        # what a lane may do
        ("a lane that isn't there", lambda t, p: None, {"lane": "W8-Q", "base": "HEAD"}, [("lane.unknown", "no lane W8-Q in the plan")]),
        ("a base from before there was a list", lambda t, p: None, {"lane": "W3-A", "base": "HEAD~1"}, [("no-base", "there is nothing to compare a lane with")]),
        ("a lane without results", in_lane(lambda t, p: None), {**lane, "ran": []}, [("test.not-passed", "it_works isn't among the results"), *USUAL]),
        ("results that can't be read", edit("ran.xml", lambda s: s[:-9]), lane, [("files.unreadable", "can't read the parity files")]),
        ("a test nobody wrote", in_lane(lambda t, p: behaviour(p).update(test=A_TEST + "_too")), lane, [("test.gone", "it_works_too isn't in the code any more"), ("test.not-passed", "it_works_too isn't among the results"), *USUAL]),
        ("a panel test that is there and never ran", in_lane(lambda t, p: behaviour(p).update(test=f"v2:{PANEL}::the tree > a file opens")), lane, [("test.not-passed", "a file opens isn't among the results"), *USUAL]),
        ("an ignored test", in_lane(lambda t, p: behaviour(p).update(test="v2:deckhand-core::not_yet")), lane, [("test.not-passed", "not_yet isn't among the results"), *USUAL]),
        ("a test of `tests/it`", in_lane(lambda t, p: behaviour(p).update(test="v2:deckhand-core::rules::it_holds")), lane, USUAL),
        ("a test that fails", in_lane(lambda t, p: behaviour(p).update(test="v2:deckhand-core::it_fails")), lane, [("test.not-passed", "it_fails failed"), *USUAL]),
        ("the same test, failed on another machine", both(in_lane(lambda t, p: None), edit("ran.xml", lambda s: s.replace("</testsuite>", '<testcase name="it_works"><error/></testcase></testsuite>'))), lane, [("test.not-passed", "it_works failed"), *USUAL]),
        ("rows that say they are procedures", in_lane(lambda t, p: bypass(p, p.rows, "logic:")), lane, [("row.field", "has no field covers"), ("done.no-test", "done without a test: "), *USUAL]),
        ("groups that say they are procedures", in_lane(lambda t, p: bypass(p, p.groups, "logic:x ")), lane, [("lane.group", "keeps its id and its pattern"), ("done.no-test", "done without a test: group:"), *USUAL]),
        ("a procedure held by a behaviour that is open", in_lane(lambda t, p: procedures(p).update(held_by=[behaviour(p, "W3-E")["id"]])), lane, [("logic.held-by", "held by a behaviour that is open itself: behaviour:"), *USUAL]),
        ("a lane with one open row", in_lane(lambda t, p: behaviour(p).pop("progress")), lane, [("lane.open", "open in W3-A: behaviour:"), *USUAL]),
        ("a lane that approves its own loss", in_lane(lambda t, p: (r := behaviour(p), lose(r), p.approvals.append(approval(r)))), lane, [("lane.approves", "a lane can't add, change or remove an approval: "), ("told.status", "kept -> lost"), *USUAL]),
        ("a lane that takes an approval back", in_lane(lambda t, p: p.approvals.clear()), lane, [("lost.unapproved", "unplanned loss"), ("lane.approves", "a lane can't add, change or remove an approval: "), *USUAL]),
        ("a lane that changes what the user approved", in_lane(lambda t, p: p.approvals[0].update(what="that and more")), lane, [("lane.approves", "that and more"), *USUAL]),
        ("a lane that removes a row", in_lane(lambda t, p: p.rows.remove(behaviour(p))), lane, [("lane.removed", "row removed: behaviour:"), *USUAL]),
        ("a lane that rewords a behaviour", in_lane(lambda t, p: (r := behaviour(p)).update(what="easier for us", fp=fingerprint({"id": r["id"], "text": f"easier for us | {r['where']}"}))), lane, [("lane.reworded", "row reworded: behaviour:"), *USUAL]),
        ("a lane that changes another lane's row", in_lane(lambda t, p: first(p, lane="W3-B").update(note="mine now")), lane, [("lane.other", "is W3-B's: note: "), *USUAL]),
        ("a lane that closes another lane's group", in_lane(lambda t, p: group_of(p, "W4-A").update(status="legacy", reason="an old format")), lane, [("lane.other", "is W4-A's: reason: "), *USUAL]),
        ("a lane that gives a group away", in_lane(lambda t, p: group_of(p, "W3-A").update(lane="W6-C")), lane, [("lane.moved", "only the trunk gives an item to another lane"), *USUAL]),
        ("a lane that renames a group", in_lane(lambda t, p: group_of(p, "W3-A").update(id="group:mine")), lane, [("lane.group", "keeps its id and its pattern"), ("told.split", ""), *USUAL]),
        ("a lane that widens a group", in_lane(lambda t, p: group_of(p, "W3-A").update(covers="*")), lane, [("lane.group", "keeps its id and its pattern"), *USUAL]),
        ("a lane that splits another lane's group", in_lane(lambda t, p: split(t, p, of="W4-A")), lane, [("lane.other", "is W4-A's: closed or split"), *USUAL]),
        ("a lane that removes a note", in_lane(lambda t, p: noted(p).pop("note")), lane, [("told.note", "a note of the trunk's: "), *USUAL]),
        ("a lane that splits a group", in_lane(split), lane, [("told.split", "has a row or group of its own now"), *USUAL]),
        ("a lane that splits a group and gives a part away", in_lane(lambda t, p: split(t, p, lane="W6-C")), lane, [("lane.moved", "only the trunk"), ("told.split", ""), *USUAL]),
        ("a lane that adds a row", in_lane(lambda t, p: p.rows.append(new_behaviour("W3-A"))), lane, [("told.new", "new row: behaviour:new: something else it does"), *USUAL]),
        ("a lane that adds a row for another", in_lane(lambda t, p: p.rows.append(new_behaviour("W3-B"))), lane, [("lane.other", "another lane's row: behaviour:new"), *USUAL]),
        ("a lane that says why a row is legacy", in_lane(lambda t, p: (r := behaviour(p)).update(status="legacy", reason="an old format")), lane, [("told.status", "kept -> legacy: an old format"), *USUAL]),
        ("a lane that asks the user", in_lane(lambda t, p: behaviour(p).update(proposed="loss: too hard for us")), lane, [("told.asks", "loss: too hard for us"), *USUAL]),
        ("a lane that adds a target", in_lane(known), lane, [("lane.known", "a lane can't change `known`: agent.everything"), *USUAL]),
        ("a lane that changes the inventory", in_lane(lambda t, p: item(p, first(p, lane="W3-B")).update(text="8")), lane, [("lane.judge", f"a lane can't change {INVENTORY}"), *USUAL]),
        ("a lane that freezes the inventory", in_lane(lambda t, p: setattr(p, "frozen", True)), lane, [("lane.judge", INVENTORY), ("lane.judge", LOGIC), *USUAL]),
        ("a lane that changes this script", in_lane(edit(JUDGES[2], lambda s: s + "\n")), lane, [("lane.judge", "a lane can't change scripts/check-parity.py"), *USUAL]),
        ("a lane that changes the window's check", in_lane(edit(WINDOW_ROWS, lambda s: s + "\n")), lane, [("lane.judge", f"a lane can't change {WINDOW_ROWS}"), *USUAL]),
        ("a lane that adds a section to the plan", in_lane(both(edit(PLAN, lambda s: s + "\n### 3.99 What we did instead\n"), lambda t, p: behaviour(p).update(status="changed by plan", plan="§3.99"))), lane, [("plan.place", "§3.99 is no section"), ("told.file", f"changed: {PLAN}"), ("told.status", ""), *USUAL]),
        ("a lane that records passes itself", in_lane(edit(f"{RUNNER}/v1-passes.json", lambda s: s + "\n")), lane, [("told.file", "v1-passes.json"), *USUAL]),
        # the release
        ("the release with an open row", lambda t, p: (finish(p, None), setattr(p, "frozen", True), first(p, done=True).pop("progress"))[0], final, [("final.open", "open: ")]),
        ("the release, not frozen", lambda t, p: finish(p, None), final, [("final.not-frozen", "the inventory is not frozen")]),
    ]


def self_test(source):
    failed, seen, tried = 0, set(), 0

    def result(what, said_, wanted):
        """Exactly the wanted rules, each with its words."""
        nonlocal failed, tried
        tried += 1
        seen.update(rule for rule, _ in said_)
        if {rule for rule, _ in said_} == {rule for rule, _ in wanted} and all(any(rule == a and words in b for a, b in said_) for rule, words in wanted):
            return
        failed += 1
        print(f"NOT AS IT SHOULD BE: {what}\n  wanted: {wanted}\n  said: " + ("\n        ".join(f"[{a}] {b[:240]}" for a, b in said_[:8]) or "nothing"))

    def check(root, **how):
        with contextlib.redirect_stdout(io.StringIO()):
            try:
                report = run(root, **how)
            except NoBase as e:
                return [("no-base", str(e))]
        return report.faults + report.told

    with tempfile.TemporaryDirectory(prefix="parity-") as tmp:
        tmp = pathlib.Path(tmp).resolve()
        clean = Tree(tmp / "clean")

        result("a tree with nothing planted in it", check(clean.root), [])
        if failed:
            print("check-parity --self-test: 0 as they should be: no fault can be told from this tree's own")
            return 1

        def copy(name):
            shutil.copytree(clean.root, tmp / name)
            t = Tree.__new__(Tree)
            t.root = tmp / name
            return t, Parity(t.root)

        for n, (what, fault, how, wanted) in enumerate(planted()):
            t, p = copy(f"case{n}")
            before = render(p)
            fault(t, p)
            # a fault that a file of its own holds is there already
            if render(p) != before or p.items != Parity(clean.root).items or p.frozen:
                write(t.root, p)
            result(what, check(t.root, **how), wanted)

        global PRINT_DIGITS
        digits, PRINT_DIGITS = PRINT_DIGITS, 1
        result("fingerprints that are too short", [x for x in check(clean.root) if x[0] == "item.collision"], [("item.collision", "two items share a fingerprint")])
        PRINT_DIGITS = digits

        # one item of every kind that nobody has a row for, and what sync and accept then do
        t, p = copy("kinds")
        kinds = sorted({i["kind"] for i in p.items})
        before = (p.root / ROWS).read_text()
        p.items += [{"id": f"{k}:nobody:listed_{k}", "kind": k, "where": "src/core/jobs.odin:1", "text": "new"} for k in kinds]
        write(t.root, p)
        problems = check(t.root)
        for k in kinds:
            result(f"a missing row: {k}", [x for x in problems if f":listed_{k}\n" in x[1]], [("item.no-row", f"no row: {k}:nobody:listed_{k}")])
        sync(Parity(t.root))
        result("sync adds the missing rows but cannot add a missing action", check(t.root), [("action.registry", "listed_window_action")])
        after = set((t.root / ROWS).read_text().splitlines())
        result("sync leaves every row as it was", [("changed", line) for line in before.splitlines() if line.startswith("  {") and line not in after], [])
        t, p = copy("accepted")
        group = next(g for g in p.groups if g["covers"].endswith(":*") and " " not in g["covers"])
        next(i for i in p.items if fingerprint(i) in group["seen"].split())["text"] += " and more"
        p.items.append({"id": group["covers"].replace("*", "brand_new"), "kind": "x", "where": "x", "text": "new"})
        next(i for i in p.items if i["id"] == first(p)["id"])["text"] += " and more"
        write(t.root, p)
        result("new texts nobody has looked at", check(t.root), [("item.no-row", "brand_new"), ("item.reworded", ""), ("group.gone", "1 of its")])
        # a second group whose pattern fits as well: it takes nothing the first one took
        p = Parity(t.root)
        p.groups.append({**next(g for g in p.groups if g["id"] == group["id"]), "id": "group:beside", "seen": ""})
        accept(p, [group["id"], "group:beside", first(p)["id"]])
        result("accept takes the texts that were looked at, once", check(t.root), [("group.gone", "group:beside: 0 of its 0 items")])
        written = (t.root / ROWS).read_text()
        for ids in ([], ["group:nowhere"]):
            try:
                accept(Parity(t.root), ids)
            except SystemExit:
                continue
            result(f"accept {ids}", [], [("accept", "should have refused")])
        result("accept that refuses writes nothing", [("changed", ROWS)] if (t.root / ROWS).read_text() != written else [], [])

        if source:
            self_test_source(pathlib.Path(source), tmp, result)
    untested = [rule for rule in RULES if rule not in seen and (source or not rule.startswith("source."))]
    if untested:
        failed += 1
        print(f"NO FAULT IS PLANTED FOR: {' '.join(untested)}")
    print(f"check-parity --self-test: {tried - failed} of {tried} as they should be, {len(seen & set(RULES))} of {len(RULES)} rules seen" + ("" if source else " (source.* needs --source DIR)"))
    return 1 if failed else 0


# What is planted in a copy of v1's source: (what, file, this text or the file's end, becomes this, what must be said)
IN_THE_SOURCE = [
    ("a new command", "src/core/command_table.odin", '\t{type = "open_session"', '\t{type = "brand_new", args = "path", who = .Anyone, does = "does something new"},\n\t{type = "open_session"', ("source.new", "command:brand_new\n")),
    ("a new test", "src/core/jobs_test.odin", None, "\n@(test)\njobs_do_something_new :: proc(t: ^testing.T) {\n\ttesting.expect(t, true)\n}\n", ("source.new", "test_odin:src/core/jobs_test.odin:jobs_do_something_new\n")),
    ("a new limit", "src/core/jobs.odin", None, "\nJOBS_NEW_MAX :: 7\n", ("source.new", "limit:src/core/jobs.odin:JOBS_NEW_MAX\n")),
    ("a changed default", "src/core/jobs.odin", "LOOP_CALLS_DEFAULT :: 5", "LOOP_CALLS_DEFAULT :: 6", ("source.changed", "default:src/core/jobs.odin:LOOP_CALLS_DEFAULT\n")),
    ("a new store", "src/core/jobs.odin", None, '\nNEW_STORE_FILE :: "brand-new.json"\n', ("source.new", "store:brand-new.json\n")),
    ("a new scene", "tests/scenes.txt", None, "\nbrand-new | full | | 5 | src/core/jobs.odin | tests/scripts/run.sh | Something new\n", ("source.new", "scene:brand-new\n")),
    ("a new tool", "integrations/pi/extensions/desk/index.ts", None, '\nfunction later(pi: any) {\n  pi.registerTool({ name: "desk_brand_new", label: "New", description: "New" });\n}\n', ("source.new", "agent_tool:pi:desk:desk_brand_new\n")),
    ("a new window action", "window/crates/deckhand-kit/src/actions.rs", '    a("', '    a("brand_new", "Search or run a command", C::View, "cmd-k", "set_focus", "The window"),\n    a("', ("source.new", "window_action:brand_new\n")),
    ("a new bullet in the guide", "docs/GUIDE.md", None, "\n- **Brand new**: something the guide promises.\n", ("source.new", "something-the-guide-promises\n")),
    ("a new setting", "src/core/settings_registry.odin", '\t{id = "', '\t{id = "brand_new", section = .Appearance, label = "Brand new", kind = .Switch, command = "set_theme"},\n\t{id = "', ("source.new", "setting:brand_new\n")),
    # the window: Rust, and panels in JavaScript
    ("a new page of the settings", "window/defaults/panels/settings/model.js", "export const PAGES = [", 'export const PAGES = [\n  ["brand_new", "Brand new", "bell", "words to find it", "Workspace"],', ("source.new", "settings_page:brand_new\n")),
    ("a new button in a panel", "window/defaults/panels/jobs/main.js", None, '\nexport const later = () => Button.new("brand-new").label("Brand new").on_click(() => {});\n', ("source.new", "control:window/defaults/panels/jobs/main.js:brand-new\n")),
    ("a new item in a panel's menu", "window/defaults/panels/sidebar/menus.js", None, '\nexport const later = [["brand-new", "Brand new…", () => {}]];\n', ("source.new", "control:window/defaults/panels/sidebar/menus.js:brand-new\n")),
    ("a button that does something else", "window/defaults/panels/jobs/main.js", '{ type: "jobs_resume" }', '{ type: "jobs_pause" }', ("source.changed", "control:window/defaults/panels/jobs/main.js:jobs-resume\n")),
    ("a helper's button that does something else", "window/defaults/panels/ide/search.js", 'toggle("case", "case-sensitive"', 'toggle("word", "case-sensitive"', ("source.gone", "control:window/defaults/panels/ide/search.js:case")),
    ("a helper's button with another handler", "window/defaults/panels/ide/search.js", "this.fold(!this.folded)", "this.start()", ("source.changed", "control:window/defaults/panels/ide/search.js:fold\n")),
    ("a list that opens something else", "window/defaults/panels/ide/search.js", ".on_open((id, aside) => this.open(id, aside))", ".on_open((id, aside) => this.fold(id))", ("source.changed", "control:window/defaults/panels/ide/search.js:Search:on_open\n")),
    ("a control that changes behind the cut", "window/defaults/panels/atlas/log.js", 'left as they are` : ""}.', 'left as they are` : ""}!', ("source.changed", "control:window/defaults/panels/atlas/log.js:this-confirm-undo-everything-since-then\n")),
    ("a new state in a panel", "window/defaults/panels/jobs/words.js", 'timeout: ["danger", "Timed out"],', 'timeout: ["danger", "Timed out"],\n  brand: ["danger", "Brand new"],', ("source.new", "pill:window/defaults/panels/jobs/words.js:brand-new\n")),
    ("a new key in a panel", "window/defaults/panels/ide/explorer.js", 'else if (key === "f2") this.rename();', 'else if (key === "f2") this.rename();\n    else if (key === "f12") this.brandNew();', ("source.new", "window_key:window/defaults/panels/ide/explorer.js:Explorer:f12\n")),
    ("a new key in the window's Rust", "window/crates/deckhand-kit/src/overlay.rs", None, '\nfn brand_new(cx: &mut App) {\n    cx.bind_keys([KeyBinding::new("f12", DismissOverlay, None)]);\n}\n', ("source.new", "window_key:window/crates/deckhand-kit/src/overlay.rs:brand_new\n")),
    ("a changed colour of a theme", "window/defaults/themes/warm.json", '"label": "Warm"', '"label": "Warmer"', ("source.changed", "look:themes/warm\n")),
    ("a new piece of the kit", "window/defaults/types/deckhand-ui.d.ts", "  export const Kbd: {", '  export interface BrandNewElement {\n    label(text: string): this;\n  }\n  export const BrandNew: { new(id: string): BrandNewElement; new: (id: string) => BrandNewElement };\n  export const Kbd: {', ("source.new", "component:BrandNew\n")),
    ("a new call for a panel", "window/crates/deckhand-shell/src/js/deckhand.d.ts", "  export function toast(", "  export function brandNew(): void;\n\n  export function toast(", ("source.new", "mod_api:panel:-:brandNew\n")),
    ("a new word for the scenes", "window/src/autotest.rs", '        "await_bg" =>', '        "brand_new" => None,\n        "await_bg" =>', ("source.new", "scene_step:brand_new\n")),
    ("a new function in C", "src/native/frames_macos.m", None, "\nint dh_brand_new(int a) {\n\treturn a + 1;\n}\n", ("source.new", "native:src/native/frames_macos.m:dh_brand_new\n")),
    ("a new word that Rust understands", "window/src/os.rs", None, '\nfn brand_new(word: &str) -> u8 {\n    match word {\n        "one" => 1,\n        _ => 0,\n    }\n}\n', ("source.new", "word:window/src/os.rs:brand_new\n")),
    ("a new file beside another", "window/crates/deckhand-shell/src/files.rs", None, '\nfn brand_new(name: &str) -> String {\n    format!("{name}.brandnew")\n}\n', ("source.new", "store:<name>.brandnew\n")),
    ("a new test in C", "tests/brand_new_test.c", "", '// The brand new thing holds.\nint main(void) { return 0; }\n', ("source.new", "test_shell:tests/brand_new_test.c\n")),
    # what no name, number or text tells: only the procedure's own item
    ("a turned condition", "src/core/jobs_cron.odin", "return dom || dow", "return dom && dow", ("source.changed", "logic:src/core/jobs_cron.odin:cron_day\n")),
    ("a deleted guard", "src/holder/supervisor.odin", "if d >= SUP_BACKOFF_MAX do return SUP_BACKOFF_MAX", "", ("source.gone", "logic:src/holder/supervisor.odin:sup_backoff")),
    ("a comment that moved", "src/core/needing_you.odin", "package core", "// a comment, which decides nothing\n\npackage core", None),
    ("a test that expects something else", "src/core/jobs_test.odin", 'at("2026-11-02 07:00")', 'at("2026-11-02 08:00")', ("source.changed", "jobs_cron_next_and_dst\n")),
    ("a script of commands with another result", "tests/cmd/action_items.golden", '"error":"duplicate action item id"', '"error":"twice"', ("source.changed", "cmd_part:action_items:")),
]


def self_test_source(source, tmp, result):
    copy, p = tmp / "v1", Parity(REPO)
    shutil.copytree(source, copy, symlinks=True, ignore=shutil.ignore_patterns(".git", "node_modules", "target", "build", "vendor", "dist"))

    def said_of(root):
        report = Report()
        check_source(p, root, report)
        return report.faults
    result("v1's source as it is", said_of(copy), [])
    for _, file, before, new, _ in IN_THE_SOURCE:
        text = (copy / file).read_text() if (copy / file).exists() else ""
        at = text.index(before) if before else len(text)
        (copy / file).write_text(text[:at] + new + text[at + len(before or ""):])
    problems = said_of(copy)
    for what, *_, wanted in IN_THE_SOURCE:
        result(what, [x for x in problems if wanted and wanted[1] in x[1]][:1], [wanted] if wanted else [])
    touched = {file for _, file, *_ in IN_THE_SOURCE}
    result("nothing moved in a file nobody touched", [x for x in problems if not any(f in x[1] for f in touched | {"brand", "GUIDE", "action_items", "themes/warm"})], [])
    for path in (copy / "src/core").glob("*_test.odin"):
        path.unlink()
    result("an extractor that finds far too few", said_of(copy), [("source.too-few", "the extractor finds too few: ")])
    (copy / "tests/scenes.txt").write_text("not a scene\n")
    result("a source it can't read", said_of(copy), [("source.unreadable", "not a scene")])


# Conditions that a rule's name alone doesn't prove: (what is broken, this text, becomes this)
CONDITIONS = [
    ("a lane can change the inventory", 'if path in JUDGES:', 'if path in JUDGES[2:]:'),
    ("the inventory and the plan are the lane's own", '(p.root / ROWS).read_text(), read=read)', '(p.root / ROWS).read_text())'),
    ("a lane can answer for another", 'if a.get("lane") != lane:', 'if False:'),
    ("a lane can give its items away", 'if "lane" in fields:', 'if False:'),
    ("lane is no part of the answer", 'WHICH = {"id",', 'WHICH = {"lane", "id",'),
    ("a lane can say anything", '- A_LANE_FILLS_IN - A_LANE_MAY_SAY', '- FIELDS'),
    ("a lane can add a row for another", 'if b.get("lane") == lane else', 'if True else'),
    ("a lane can take an approval back", 'a not in p.approvals or', ''),
    ("a lane can split another's group", 'if fields or a["id"] != b["id"]:', 'if fields:'),
    ("a status change isn't told", 'if fields & A_LANE_MAY_SAY:', 'if False:'),
    ("a blank is a reason", 'str(row.get(field, "")))) >= 2', 'str(row.get(field, "")))) >= 0'),
    ("any scenario will do for a planned change", 'if name not in parity.names:', 'if v1 and name not in parity.names:'),
    ("a kept row needs no pass", 'if v1 and (why', 'if False and (why'),
    ("a merged row needs no pass", 'tests, v1 = listed(row, "test"), status != "changed by plan"', 'tests, v1 = listed(row, "test"), status == "kept"'),
    ("a stale pass will do", 'self.digests.get(name) == self.passes[core][name]["digest"]', 'True'),
    ("a pass on v1 counts for v2", 'parity.no_pass(name, "v2")', 'parity.no_pass(name, "v1")'),
    ("a scene's file is whoever's lists it", '{name} & lanes.keys() or', ''),
    ("a test needn't have run", 'and not ran.get(test)', 'and ran.get(test, True) is False'),
    ("an ignored test will do", 'if "skipped" not in said_of:', 'if True:'),
    ("one pass makes up for a failure", 'ran.get(test, True) and not', 'ran.get(test, False) or not'),
    ("a lane's tests needn't have run", 'final or lane and row.get("lane") == lane', 'final'),
    ("any row can be held by a behaviour", 'return all(i.startswith("logic:") for i in self.ids_of(row))', 'return True'),
    ("a pattern says what is a procedure", 'return all(i.startswith("logic:") for i in self.ids_of(row))', 'return "logic:" in row.get("covers", row.get("id", ""))'),
    ("a row can have a pattern", '(OF_A_GROUP if "seen" in row and who not in rows else OF_A_ROW)', 'OF_A_GROUP - OF_A_ROW'),
    ("what is legacy can hold a procedure", 'in ("legacy", "lost") for b in held)', 'in () for b in held)'),
    ("what is open can hold a procedure", 'elif closing(row) and any(is_open(b) for b in held):', 'elif False:'),
    ("two groups can take one item", 'owned |= {', 'dict() | {'),
    ("a chapter by its name will do", '#{3,4} (?:', '#{2,4} (?:'),
    ("an open decision will do", 'if place in self.open:', 'if False:'),
    ("the decisions can't end the plan", '(.*?)(?=^#|\\Z)", text', '(.*?)(?=^#)", text'),
    ("short fingerprints", 'PRINT_DIGITS = 16', 'PRINT_DIGITS = 1'),
    ("a procedure can be held by any row", 'if b.startswith("behaviour:")]', ']'),
    ("open rows can be released", 'if final:\n        for r in open_rows:', 'if final:\n        for r in []:'),
    ("a group's new items are nobody's business", 'elif not row and not groups:', 'elif False:'),
]


TESTS_FROM = "\n# ---- does this script catch what it says?"


def mutants():
    """Each rule switched off, and each condition above broken, in a copy: its self-test has to fail."""
    text, jobs = pathlib.Path(__file__).read_text(), []
    code, tests_ = text.split(TESTS_FROM, 1)
    for what, old, new in CONDITIONS:
        if code.count(old) != 1:
            sys.exit(f"check-parity: the condition for {what!r} is in the code {code.count(old)} times")
        jobs.append((what, code.replace(old, new)))
    jobs += [(f"without {rule}", code.replace('OFF = ""', f'OFF = "{rule}"')) for rule in RULES if not rule.startswith("source.")]

    with tempfile.TemporaryDirectory(prefix="parity-") as tmp:
        tmp = pathlib.Path(tmp).resolve()
        Tree(tmp / "small")

        def survives(n, code):
            root = tmp / f"m{n}"
            shutil.copytree(tmp / "small", root)
            script = root / "scripts/check-parity.py"
            script.write_text(code + TESTS_FROM + tests_)
            run = subprocess.run([sys.executable, "-B", str(script), "--self-test"], capture_output=True, text=True)
            # a crash is not a catch
            return "" if run.returncode == 1 and "as they should be" in run.stdout else f"exit {run.returncode}: {(run.stdout + run.stderr)[-300:]}"
        with concurrent.futures.ThreadPoolExecutor(max(2, (os.cpu_count() or 4) // 2)) as pool:
            alive = [(what, why) for (what, _), why in zip(jobs, pool.map(lambda j: survives(*j), enumerate(code for _, code in jobs))) if why]
    for what, why in alive:
        print(f"SURVIVED: {what}\n  {why}")
    print(f"check-parity --mutants: {len(jobs) - len(alive)} of {len(jobs)} caught ({len(CONDITIONS)} broken conditions, {len(jobs) - len(CONDITIONS)} rules switched off; source.* is tried by --self-test --source)")
    return 1 if alive else 0


if __name__ == "__main__":
    sys.exit(main())
