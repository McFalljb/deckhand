"""The scenario format: loading and its rules, what an expectation may be, and running the steps.

A case is cases/NAME.toml (README.md has a worked example). The steps and what they expect name
no core. How a step is sent and where a fact is read is each core's own "how-to": the shared
howto-v1.toml / howto-v2.toml plus the case's own [v1] / [v2]. A how-to never says what to expect.
"""
import hashlib
import importlib
import json
import os
import re
import stat
import subprocess
import time
import tomllib

HERE = os.path.dirname(os.path.realpath(__file__))
NAME = re.compile(r"[a-z0-9_]{3,60}")
KEPT, PLANNED = "kept", "changed by plan"
PLACE = re.compile(r"^(§\d+(\.\d+)*|D\d+|W\d-[A-Z])\b")

TOP = {"title", "domain", "status", "plan", "step", "v1", "v2"}
STEP = {"do", "with", "as", "agent", "core", "run", "write", "remove", "viewer", "within",
        "reply", "refused", "exit", "see", "files", "events", "same", "remember"}
ACTIONS = ("do", "core", "run", "write", "remove")
EXPECTS = ("reply", "refused", "exit", "see", "files", "events", "same")
FILE = {"text", "mode", "exists", "entries"}
OPS = {"matches", "has", "lacks", "not", "at_least", "at_most", "count", "present", "gone"}
HOWTO = {"do", "see", "events", "refusals", "places"}
# What each part of a step goes with; anything else would be there and never be looked at. "look" is a step without an action.
EVERY = {*ACTIONS, "look"}
GOES_WITH = {
    "with": EVERY, "viewer": EVERY, "within": EVERY, "see": EVERY, "files": EVERY, "events": EVERY, "remember": EVERY,
    "same": set(ACTIONS), "as": {"do"}, "reply": {"do"}, "refused": {"do"}, "exit": {"do", "run"}, "agent": {"do", "core"},
}
CORE_DOWN = {"see", "remember", "viewer", "with", "agent"}  # can't go with core stop and crash: no core to ask
# What a how-to entry may hold (a closed list, so an expected result has no place to hide).
DO = {"command", "cli", "answer", "find", "keep"}
SEE = {"state", "window", "view", "document", "readers", "ask", "reply", "output", "path"}
SEE_WAYS = SEE - {"path"}
EVENT = {"match", "read"}
SETTLE = 0.3  # seconds that `same` must go on holding: v1's workers (git, copies, the Trash) end after the reply and tell no one who asks
WITHIN = 15  # seconds a fact may take to come true, when a step doesn't say `within`


class Bad(Exception):
    """The scenario itself is wrong (it was not run)."""


class Miss(Exception):
    """A step went differently on this core."""


# ---- values: variables, paths, expectations ----

VAR = re.compile(r"\$(\$|\{(\w+)\}|(\w+))")


def fill(value, names):
    """value with its $names replaced ($$ is a dollar sign). A string that is only "$name" becomes
    the value itself, so an id stays a number. Keys stay as they are: the loader allows no $ there."""
    if isinstance(value, dict):
        return {k: fill(v, names) for k, v in value.items()}
    if isinstance(value, list):
        return [fill(v, names) for v in value]
    if not isinstance(value, str):
        return value

    def one(m):
        if m[1] == "$":
            return "$"
        name = m[2] or m[3]
        if name not in names:
            raise Bad(f"no ${name} here (known: {', '.join(sorted(names))})")
        return names[name]
    whole = VAR.fullmatch(value)
    return one(whole) if whole else VAR.sub(lambda m: str(one(m)), value)


SEGMENT = re.compile(r"([^.\[\]]+)|\[([^\]]*)\]")


def dig(value, path):
    """Reads a path in JSON: `a.b`, `list[0]`, `list[id=7]` (the first such item), `list[*]` and
    `list[*kind=shell]` (all of them; what follows is read from each), `list.#` (how many)."""
    for i, m in enumerate(parts := list(SEGMENT.finditer(path))):
        if value is None:
            return None
        name, pick = m[1], m[2]
        if name == "#":
            value = len(value) if isinstance(value, (list, dict, str)) else None
        elif name is not None:
            value = value.get(name) if isinstance(value, dict) else None
        elif not isinstance(value, list):
            return None
        elif re.fullmatch(r"-?\d+", pick):
            value = value[int(pick)] if -len(value) <= int(pick) < len(value) else None
        else:
            every = pick.startswith("*")
            key, eq, want = pick.lstrip("*").partition("=")
            got = [v for v in value if not eq or _word(dig(v, key)) == want]
            if every:
                rest = path[m.end():]
                if rest.lstrip(".") == "#" or not parts[i + 1:]:
                    value = got
                    continue
                return [dig(v, rest) for v in got]
            value = got[0] if got else None
    return value


def _word(v):
    return v if isinstance(v, str) else json.dumps(v)


class Unreadable(str):
    """A fact the core refused to show, and why. It fits nothing, `gone` least of all."""


def fits(want, got):
    """Whether what was seen is what a step expects. `want`: a plain value (equal), or one or more
    of matches, has, lacks, not, at_least, at_most, count, present, gone."""
    if isinstance(got, Unreadable):
        return False
    if not isinstance(want, dict) or not set(want) & OPS:
        return type(want) is type(got) and want == got if isinstance(want, bool) or isinstance(got, bool) else want == got
    for op, w in want.items():
        ok = False
        if op == "gone":
            ok = got is None or got == [] or got == ""
        elif got is None:
            return False
        elif op == "present":
            ok = got not in ("", [], {})
        elif op == "matches":
            ok = isinstance(got, (str, int, float)) and re.search(w, str(got)) is not None
        elif op == "has":
            ok = isinstance(got, (str, list)) and all(x in got for x in (w if isinstance(w, list) else [w]))
        elif op == "lacks":
            ok = isinstance(got, (str, list)) and not any(x in got for x in (w if isinstance(w, list) else [w]))
        elif op == "not":
            ok = got != w
        elif op == "count":
            ok = isinstance(got, (list, dict)) and len(got) == w
        elif isinstance(got, (int, float)):
            ok = got >= w if op == "at_least" else got <= w
        if not ok:
            return False
    return True


def check_want(want, where):
    """Bad when an expectation could never fail, or isn't one."""
    def no(why):
        raise Bad(f"{where}: {why}")
    if not isinstance(want, dict):
        return
    if not want:
        no("an empty expectation can never fail")
    if not set(want) & OPS:
        return  # a plain table, compared whole
    if set(want) - OPS:
        no(f"unknown: {', '.join(sorted(set(want) - OPS))}")
    if "gone" in want and len(want) > 1:
        no("`gone` goes alone")
    for op, w in want.items():
        items = w if isinstance(w, list) else [w]
        if op in ("present", "gone") and w is not True:
            no(f"`{op}` is only ever true")
        if op == "matches":
            try:
                if re.search(w, "") or all(re.search(w, p) for p in ("zq probe", "0", "-")):
                    no(f"the pattern {w!r} matches anything, so it can never fail")
            except re.error as e:
                no(f"bad pattern {w!r}: {e}")
        if op in ("has", "lacks") and (not items or "" in items):
            no(f"`{op}` nothing says nothing")
        if op == "at_least" and w <= 0:
            no("`at_least` 0 can never fail")


# ---- loading ----

def names():
    return sorted(f[:-5] for f in os.listdir(f"{HERE}/cases") if f.endswith(".toml"))


def read_toml(path):
    with open(path, "rb") as f:
        try:
            return tomllib.load(f)
        except tomllib.TOMLDecodeError as e:
            raise Bad(f"{os.path.basename(path)}: {e}")


def shared_howto(core):
    path = f"{HERE}/howto-{core}.toml"
    return read_toml(path) if os.path.exists(path) else {}


class Scenario:
    def __init__(self, name, raw, howtos=None):
        self.name, self.raw = name, raw
        self.howtos = howtos or {c: shared_howto(c) for c in ("v1", "v2")}
        check(self)

    @property
    def planned(self):
        return self.raw.get("status", KEPT) == PLANNED

    @property
    def steps(self):
        return self.raw["step"]

    def used(self):
        """The names its steps use, by how-to section."""
        u = {k: set() for k in HOWTO}
        for s in self.steps:
            u["do"] |= {s["do"]} if "do" in s else set()
            u["see"] |= set(s.get("see", {})) | set(s.get("remember", {}).values()) | {x for x in s.get("same", []) if not is_place(x)}
            u["events"] |= {e if isinstance(e, str) else e["what"] for e in s.get("events", [])}
            u["refusals"] |= {s["refused"]} if "refused" in s else set()
            u["places"] |= {p for p in [*s.get("files", {}), *s.get("same", [])] if is_place(p) and not p.startswith("$")}
        return u

    def howto(self, core):
        """What `core` needs to run it: its own entries over the shared ones, only those used."""
        own, shared = self.raw.get(core, {}), self.howtos.get(core, {})
        return {k: {n: own.get(k, {}).get(n, shared.get(k, {}).get(n)) for n in sorted(ns)} for k, ns in sorted(self.used().items())}

    def digest(self):
        """What defines the test on v1: the steps, what they expect, v1's how-to and the code that
        runs it there. Never v2's how-to."""
        h = hashlib.sha256()
        body = {k: v for k, v in self.raw.items() if k not in ("v1", "v2")}
        h.update(json.dumps([body, self.howto("v1")], ensure_ascii=False).encode())  # in the order written: it can matter
        for f in ("runs.py", "scenario.py", "isolation.py", "v1.py", "agent.py", "window_relay.c"):
            with open(f"{HERE}/{f}", "rb") as src:
                h.update(b"\0" + f.encode() + b"\0" + src.read())
        return h.hexdigest()


def is_place(name):
    """A file place: "$..." or the name of one in the how-to's [places] ("file: ...")."""
    return name.startswith("$") or name.startswith("file: ")


def load(name):
    if not NAME.fullmatch(name) or not os.path.exists(f"{HERE}/cases/{name}.toml"):
        raise Bad(f"no scenario {name!r} (--list)")
    return Scenario(name, read_toml(f"{HERE}/cases/{name}.toml"))


def check(sc):
    raw = sc.raw

    def no(why):
        raise Bad(f"{sc.name}: {why}")
    if set(raw) - TOP:
        no(f"unknown: {', '.join(sorted(set(raw) - TOP))}")
    for k in ("title", "domain", "step"):
        if not raw.get(k):
            no(f"no `{k}`")
    if raw.get("status", KEPT) not in (KEPT, PLANNED):
        no(f"`status` is {KEPT!r} (the default) or {PLANNED!r}")
    if sc.planned:
        if not PLACE.match(str(raw.get("plan", ""))):
            no(f"{PLANNED!r} needs `plan`: the section or decision that changes it (\"§3.10\", \"D8\")")
        if "v1" in raw:
            no(f"{PLANNED!r} never runs on v1, so it has no [v1]")
    elif "plan" in raw:
        no(f"`plan` is for {PLANNED!r}")
    strong, before, expected = False, set(), set()
    for n, s in enumerate(raw["step"], 1):
        at = f"step {n}"
        if set(s) - STEP:
            no(f"{at}: unknown: {', '.join(sorted(set(s) - STEP))}")
        acts = [a for a in ACTIONS if a in s]
        if len(acts) > 1:
            no(f"{at}: one action a step, not {' and '.join(acts)}")
        act = acts[0] if acts else "look"
        for k, goes in GOES_WITH.items():
            if k in s and act not in goes:
                no(f"{at}: `{k}` does nothing with `{act}`: it goes with {', '.join(sorted(goes))}")
        if s.get("core", "start") not in ("start", "stop", "crash"):
            no(f"{at}: `core` is start, stop or crash")
        facts = [x for x in s.get("same", []) if not is_place(x)]
        if s.get("core") in ("stop", "crash") and CORE_DOWN & set(s):
            no(f"{at}: `{min(CORE_DOWN & set(s))}` does nothing with core {s['core']}: no core is there to ask")
        if "core" in s and facts:
            no(f"{at}: `same` {facts[0]!r}: a core that starts or ends can't be asked before and after")
        if "viewer" in s and not (s.get("see") or s.get("remember") or facts):
            no(f"{at}: `viewer` does nothing: no fact is looked at")
        if "with" in s and not ("do" in s or s.get("see") or s.get("remember") or s.get("events") or facts):
            no(f"{at}: `with` does nothing: nothing uses it")
        if "within" in s and not any(s.get(k) for k in ("do", "agent", "see", "files", "events", "remember")):
            no(f"{at}: `within` does nothing: nothing is waited for")
        if "do" in s and s.get("exit") and "refused" not in s:
            no(f"{at}: exit code {s['exit']} could be any failure: say which, `refused = \"why\"`")
        if not acts and not any(e in s for e in ("see", "files", "events", "remember")):
            no(f"{at}: does nothing and expects nothing")
        if "reply" in s and (s["reply"] not in ("done", "asks") or "refused" in s):
            no(f"{at}: `reply` is \"done\" or \"asks\"; a refusal is `refused = \"why\"`")
        for part in ([*s["files"].values()] if k == "files" else s[k] for k in s if k != "write"):
            _plain_keys(part, at, no)
        for k in ("see", "files", "events", "same", "remember"):
            if k in s and not s[k]:
                no(f"{at}: an empty `{k}` can never fail")
        for fact, want in s.get("see", {}).items():
            check_want(want, f"{sc.name}: {at}, see {fact!r}")
            if isinstance(want, dict) and "gone" in want and fact not in before:
                no(f"{at}: {fact!r} is expected gone but no earlier step saw it, so a wrong path would pass")
        for place, f in s.get("files", {}).items():
            if not is_place(place):
                no(f"{at}: a file is \"$project/…\", or \"file: a name\" from the how-to's places")
            if not isinstance(f, dict) or not f or set(f) - FILE:
                no(f"{at}: {place!r} takes {', '.join(sorted(FILE))}")
            if "exists" in f and not isinstance(f["exists"], bool) or "mode" in f and not re.fullmatch(r"[0-7]{3,4}", str(f["mode"])):
                no(f"{at}: {place!r}: `exists` is true or false, `mode` octal digits")
            for k in ("text", "entries"):
                if k in f:
                    check_want(f[k], f"{sc.name}: {at}, {place!r} {k}")
            if f.get("exists") is False and place not in before:
                no(f"{at}: {place!r} is expected gone but no earlier step saw or wrote it, so a wrong path would pass")
            if f.get("exists") is False and len(f) > 1:
                no(f"{at}: {place!r} can't be gone and hold something")
        for e in s.get("events", []):
            if not isinstance(e, str):
                if not isinstance(e, dict) or not e.get("what"):
                    no(f"{at}: an event is its name, or {{what = its name, …}}")
                for k, w in e.items():
                    check_want(w, f"{sc.name}: {at}, event {e['what']!r} {k}")
        if ("refused" in s or s.get("reply") == "asks") and "same" not in s:
            no(f"{at}: a refusal (or a question) must also show that nothing changed: `same = [facts or files]`")
        if "same" in s and not acts:
            no(f"{at}: `same` compares before and after an action")
        before |= {f for f, w in s.get("see", {}).items() if not (isinstance(w, dict) and "gone" in w)}
        before |= {f for f, w in s.get("files", {}).items() if w.get("exists") is not False} | set(s.get("write", {})) | set(s.get("same", []))
        strong = strong or any(e in s for e in EXPECTS if e != "reply") or s.get("reply") == "asks"
        expected |= _strings([s.get("see"), s.get("files"), s.get("events")])
    if not strong:
        no("expects nothing: `reply = \"done\"` only says that a command answered. Say what a person or an agent would notice")
    for core in ("v1", "v2"):
        check_howto(sc, core, expected, no)


def _plain_keys(value, at, no):
    """A $name in a key would be filled in after the rules were checked, and could make another key of it."""
    for k, v in value.items() if isinstance(value, dict) else enumerate(value) if isinstance(value, list) else ():
        if "$" in str(k):
            no(f"{at}: the key {k!r} holds a $: only values have $names")
        _plain_keys(v, at, no)


def _strings(value, key=""):
    if isinstance(value, dict):
        return set().union(set(), *(_strings(v, k) for k, v in value.items() if k != "what"))
    if isinstance(value, list):
        return set().union(set(), *(_strings(v) for v in value))
    return {value} if isinstance(value, str) and len(value) > 1 and "$" not in value else set()


def check_howto(sc, core, expected, no):
    """The per-core part says how to send and where to look, and nothing about the outcome."""
    own, rules = sc.raw.get(core, {}), importlib.import_module(core)
    if set(own) - HOWTO:
        no(f"[{core}]: unknown: {', '.join(sorted(set(own) - HOWTO))}")
    used, resolved = sc.used(), sc.howto(core)
    for kind in HOWTO:
        extra = set(own.get(kind, {})) - used[kind]
        if extra:
            no(f"[{core}.{kind}]: no step uses {', '.join(map(repr, sorted(extra)))}")
        for name, entry in resolved[kind].items():
            at = f"[{core}.{kind}.{name!r}]"
            if entry is None:
                if core == "v1" and not sc.planned:
                    no(f"{at} is missing: say how v1 does it, there or in howto-v1.toml")
                continue
            _plain_keys(entry, at, no)
            if kind in ("refusals", "places"):
                if not isinstance(entry, str) or not entry:
                    no(f"{at} is one string")
                if kind == "refusals":
                    check_want({"matches": entry}, f"{sc.name}: {at}")
                continue
            {"do": _check_do, "see": _check_look, "events": _check_event}[kind](entry, at, rules, no)
            for text in _literals(entry):
                for want in expected:
                    if text == want or (len(want) >= 8 and want in text):
                        no(f"{at} holds the expected value {want!r}: a how-to never does. Pass it in the step's `with` and write $name here")
    for n, s in enumerate(sc.steps, 1):  # what only shows once a step meets its how-to
        do = resolved["do"].get(s.get("do")) or {}
        if do and "exit" in s and "cli" not in do:
            no(f"step {n}: `exit` does nothing here: [{core}.do.{s['do']!r}] runs no program")
        for fact in [*s.get("see", {}), *s.get("remember", {}).values(), *s.get("same", [])]:
            look = resolved["see"].get(fact) or {}
            if {"reply", "output"} & set(look) and (fact in s.get("same", []) or not ("do" in s or "output" in look and "run" in s)):
                no(f"step {n}: {fact!r} reads a reply, and there is none to read it from")
        for e in s.get("events", []):
            entry = resolved["events"].get(e["what"]) if isinstance(e, dict) else None
            unread = set(e) - {"what", *entry.get("read", {})} if entry else ()
            if unread:
                no(f"step {n}: event {e['what']!r}: [{core}.events] doesn't say where to read {', '.join(sorted(unread))}")


def _keys(entry, keys, at, no):
    if not isinstance(entry, dict) or set(entry) - keys:
        bad = sorted(set(entry) - keys) if isinstance(entry, dict) else [entry]
        no(f"{at}: {', '.join(map(str, bad))}: a how-to holds only {', '.join(sorted(keys))}, never what to expect")


def _check_do(entry, at, rules, no):
    _keys(entry, DO, at, no)
    if len(set(entry) & {"command", "cli", "answer"}) != 1:
        no(f"{at} needs exactly one way")
    for name, where in entry.get("find", {}).items():
        if not isinstance(where, str):
            _check_look(where, f"{at}, find {name}", rules, no)
            if {"reply", "output"} & set(where):
                no(f"{at}, find {name}: there is no reply yet to read")
    if not all(isinstance(v, str) and v for v in entry.get("keep", {}).values()):
        no(f"{at}: `keep` is names and where in the reply they are")


def _check_look(entry, at, rules, no):
    """Looking changes nothing: an `ask` is one of the driver's READS, with plain arguments."""
    _keys(entry, SEE, at, no)
    if len(set(entry) & SEE_WAYS) != 1:
        no(f"{at} needs exactly one way")
    for k, v in entry.items():
        if k != "ask" and not isinstance(v, str):
            no(f"{at}: `{k}` is one string")
    if "ask" in entry:
        ask = entry["ask"]
        if not isinstance(ask, dict) or ask.get("type") not in rules.READS:
            no(f"{at} asks {ask.get('type') if isinstance(ask, dict) else ask!r}: only what changes nothing may be asked to see a fact ({', '.join(sorted(rules.READS)) or 'nothing yet'})")
        if any(isinstance(v, (dict, list)) for v in ask.values()):
            no(f"{at}: an `ask` has plain arguments")


def _check_event(entry, at, rules, no):
    _keys(entry, EVENT, at, no)
    match = entry.get("match")
    kind = match.get(rules.EVENT) if isinstance(match, dict) else None
    if not isinstance(kind, str) or not kind or any(isinstance(v, (dict, list)) or v == "" for v in match.values()):
        no(f"{at}: `match` names the kind of event ({rules.EVENT} = \"…\") and plain values: else any event would do")
    if kind in rules.VAGUE and not rules.VAGUE[kind] & set(match):
        no(f"{at}: any {kind!r} event would match: say which by {' or '.join(sorted(rules.VAGUE[kind]))}")
    if not all(isinstance(v, str) and v for v in entry.get("read", {}).values()):
        no(f"{at}: `read` is names and where in the event they are")


def _literals(value, key=""):
    """The fixed texts of a how-to entry: values, and what a path picks by ([kind=shell])."""
    if isinstance(value, dict):
        for k, v in value.items():
            if k not in ("type", "event"):  # names of commands and events
                yield from _literals(v, k)
    elif isinstance(value, list):
        for v in value:
            yield from _literals(v)
    elif isinstance(value, str):
        if key in ("path", "state", "window", "document", "readers", "reply", "output", "view") or "[" in value:
            yield from (m[1] for m in re.finditer(r"=([^\]]*)\]", value))
        else:
            yield value


# ---- running ----

class Reply:
    """What came back from a step. kind: done, asks, refused; text: a refusal's; data: the reply
    whole; exit and out: a command line's."""

    def __init__(self, kind, text="", data=None, exit=None, out=None):
        self.kind, self.text, self.data, self.exit, self.out = kind, text, data, exit, out


def run(sc, core, driver, world, say=lambda *a: None, plant=None):
    """Runs every step on a started driver. Miss says which one went differently, and how.
    `plant` breaks the core on purpose, for the self-test: {skip = N}: step N isn't sent, and answers
    "done"; {also = {step, …}}: step N does this too; {says = {step, fact, value}}: from step N on that
    fact reads so; {forget = true}: the core loses what it saved each time it goes down; {within = S}."""
    how, plant = sc.howto(core), plant or {}
    know = {"home": f"{world}/home", "project": f"{world}/project", "world": world, "agents": f"{world}/agents", "bin": f"{world}/bin", "data": f"{world}/data"}
    for n, step in enumerate(sc.steps, 1):
        what = step.get("do") or (f"core {step['core']}" if "core" in step else next((a for a in ACTIONS if a in step), "look"))
        try:
            _step({**step, **({"within": plant["within"]} if "within" in plant else {})}, how, driver, know, say, n, plant)
            if plant.get("forget") and step.get("core") in ("stop", "crash"):
                driver.forget()
        except Miss as e:
            raise Miss(f"step {n} ({what}): {e}") from None
        except Bad as e:
            raise Bad(f"{sc.name}: step {n} ({what}): {e}") from None
        except (OSError, subprocess.SubprocessError, driver.Trouble) as e:  # not a Miss: nothing expected was looked at
            raise driver.Trouble(f"step {n} ({what}): {type(e).__name__}: {e}") from e
        say(f"  step {n}: {what}: ok")


def look_at(driver, viewer, how, names, last=None):
    """One fact. The loader allowed this `ask`; what is about to be sent is checked once more."""
    how = fill(how, names)
    if "ask" in how and how["ask"].get("type") not in driver.READS:
        raise Bad(f"to see a fact it would send {how['ask'].get('type')!r}: only what changes nothing may be asked")
    return driver.look(viewer, how, last)


def _find(find, driver, names, until):
    """The $names an action needs first, as it finds them: looked up also when the action itself is skipped."""
    for name, where in find.items():
        place = {"state": where} if isinstance(where, str) else where
        names[name] = _until(until, lambda: look_at(driver, "user", place, names), _there)
        yield name, where, names[name]


def _also(more, how, driver, know):
    """A plant: what a core that does too much does beside the step's action. {run} or {do or command, find, with}."""
    if "run" in more:
        subprocess.run(fill(more["run"], know), cwd=know["project"], env=driver.env, timeout=60)
        return
    names = {**know, **fill(more.get("with", {}), know)}
    entry = how["do"][more["do"]] if "do" in more else more
    if all(_there(got) for _, _, got in _find(entry.get("find", {}), driver, names, 0)):
        driver.act("user", fill({"command": entry["command"]}, names))


def _step(step, how, driver, know, say, n=0, plant={}):
    skip = plant.get("skip") == n
    viewer = step.get("viewer", "user")
    until = lambda: time.monotonic() + step.get("within", WITHIN)
    known = lambda: {**know, **fill(step.get("with", {}), know)}
    reply = Reply("done")

    def look(fact, last=None):
        lie = plant.get("says", {})
        if lie.get("fact") == fact and n >= lie["step"]:
            return fill(lie["value"], know)
        return look_at(driver, viewer, how["see"][fact], known(), last)

    def path(place):
        return fill(place if place.startswith("$") else how["places"][place], know)

    def unchanged(item):
        return tree(path(item)) if is_place(item) else look(item)
    before = {x: unchanged(x) for x in step.get("same", [])}
    for x, v in before.items():
        if not _there(v):
            raise Miss(f"{x!r} should be there, and stay as it is: there is none{f' ({v})' if v else ''}")

    def still(when):
        for x, was in before.items():
            now = unchanged(x)
            if now != was:
                raise Miss(f"{x!r} should be as before, {when}: was {short(was)}, now {short(now)}")
    if "do" in step:
        names = known()
        for name, where, got in _find(how["do"][step["do"]].get("find", {}), driver, names, until()):
            if not _there(got):
                raise Miss(f"nothing at {where!r} (for ${name})")
            know[name] = got
    if "events" in step:
        mark = driver.mark()  # last before the action: what an earlier step or `find` caused doesn't count
    if "do" in step:
        entry = how["do"][step["do"]]
        reply = driver.act(step.get("as", "user"), fill(entry, known())) if not skip else Reply("done", exit=0 if "cli" in entry else None, out="")
        say(f"    reply: {reply.kind} {reply.text} {short(reply.data if reply.exit is None else (reply.exit, reply.out))}")
        _reply(step, how, reply)
        for name, where in entry.get("keep", {}).items() if reply.kind == "done" else ():
            got = dig(reply.data, fill(where, known())) if not skip else "nothing"
            if got is None:
                raise Miss(f"the reply holds no {where!r} (for ${name}): {short(reply.data)}")
            know[name] = got
    elif "core" in step:
        getattr(driver, step["core"])()
    elif "run" in step:
        r = subprocess.run(fill(step["run"], know), cwd=know["project"], env=driver.env, capture_output=True, text=True, timeout=60)
        reply = Reply("done", exit=r.returncode, out=r.stdout + r.stderr)
        say(f"    exit {r.returncode}: {short(reply.out)}")
        if r.returncode != step.get("exit", 0):
            raise Miss(f"expected exit {step.get('exit', 0)}, got {r.returncode}: {reply.out}")
    elif "write" in step:
        for p, text in step["write"].items():
            p, text = fill(p, know), fill(text, know)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w") as f:
                f.write(text)
    elif "remove" in step:
        for p in fill(step["remove"], know):
            os.remove(p)
    if "agent" in step:
        know[step["agent"]] = driver.meet(step["agent"], until())
    if plant.get("also", {}).get("step") == n:
        _also(plant["also"], how, driver, know)
    still("right after the reply")
    for fact, want in step.get("see", {}).items():
        want = fill(want, known())
        got = _until(until(), lambda: look(fact, reply), lambda v: fits(want, v))
        say(f"    see {fact!r}: {short(got)}")
        if not fits(want, got):
            raise Miss(f"see {fact!r}: expected {short(want)}, saw {short(got)}")
    for place, want in step.get("files", {}).items():
        want = fill(want, known())
        got = _until(until(), lambda: read_file(path(place)), lambda g: _file_fits(want, g))
        say(f"    file {path(place)}: {short(got)}")
        if not _file_fits(want, got):
            raise Miss(f"file {place!r}: expected {short(want)}, found {short(got)}")
    if "events" in step:
        _events(step["events"], how["events"], driver, mark, until(), known(), say)
    for name, fact in step.get("remember", {}).items():
        got = _until(until(), lambda: look(fact, reply), _there)
        if not _there(got):
            raise Miss(f"{fact!r} was to be remembered, but there is none")
        know[name] = got
    if before:  # an effect may come after the reply: once more after every wait, then after a round trip, and for a moment on
        driver.sync()
        settled = time.monotonic() + SETTLE
        while time.monotonic() < settled:
            still("and stay so")
            time.sleep(0.05)
        still("and stay so")


def _reply(step, how, reply):
    if "exit" in step and reply.exit != step["exit"]:
        raise Miss(f"expected exit code {step['exit']}, got {reply.exit}: {short(reply.out)}")
    if "refused" in step:
        if reply.kind != "refused":
            raise Miss(f"expected a refusal ({step['refused']}), got: {reply.kind} {short(reply.data)}")
        if not re.search(how["refusals"][step["refused"]], reply.text):
            raise Miss(f"expected a refusal because: {step['refused']}. It was refused for another reason: {reply.text!r}")
        return
    want = step.get("reply", "done")
    if reply.kind != want and not ("exit" in step and "reply" not in step):
        raise Miss(f"expected {want!r}, got {reply.kind!r}: {reply.text or short(reply.data)}")


def _there(v):
    return v is not None and not isinstance(v, Unreadable)


def _until(deadline, get, good):
    while True:
        got = get()
        if good(got) or time.monotonic() > deadline:
            return got
        time.sleep(0.05)


def _events(wants, how, driver, mark, deadline, known, say):
    at = mark
    for want in wants:
        name = want if isinstance(want, str) else want["what"]
        fields = {} if isinstance(want, str) else {k: fill(v, known) for k, v in want.items() if k != "what"}
        entry = fill(how[name], known)
        found = None
        while found is None:
            seen = driver.events(at)
            for i, ev in enumerate(seen):
                if all(dig(ev, k) == v for k, v in entry["match"].items()) and all(fits(w, dig(ev, entry.get("read", {}).get(k, ""))) for k, w in fields.items()):
                    found = i
                    break
            if found is None:
                if time.monotonic() > deadline:
                    raise Miss(f"no event {name!r} {fields or ''} (in this order: {short(wants)}); seen from there on: {short(seen, 2000)}")
                time.sleep(0.05)
        say(f"    event {name!r}: {short(seen[found])}")
        at += found + 1


def read_file(path):
    try:
        st = os.lstat(path)
    except (FileNotFoundError, NotADirectoryError):
        return {"exists": False}
    got = {"exists": True, "mode": f"{stat.S_IMODE(st.st_mode):o}"}
    if stat.S_ISDIR(st.st_mode):
        got["entries"] = sorted(os.listdir(path))
    elif stat.S_ISREG(st.st_mode):
        with open(path, errors="replace") as f:
            got["text"] = f.read()
    return got


def readers(path):
    """Who can read the files at or below a path; None when there is none."""
    modes = [os.lstat(os.path.join(folder, f)).st_mode for folder, _, files in os.walk(path) for f in files] or ([os.lstat(path).st_mode] if os.path.isfile(path) else [])
    return None if not modes else "others too" if any(m & 0o077 for m in modes) else "only the user"


def _file_fits(want, got):
    return all(fits(w, got.get(k)) for k, w in {"exists": True, **want}.items())


def tree(path):
    """A file's or a folder's contents and modes, to compare (.git/index aside: reading status rewrites it)."""
    if not os.path.isdir(path):
        got = read_file(path)
        return got if got["exists"] else None
    found = {}
    for folder, dirs, files in os.walk(path):
        for f in files:
            p = os.path.join(folder, f)
            if not p.endswith("/.git/index"):
                found[os.path.relpath(p, path)] = read_file(p)
        for d in dirs:
            found.setdefault(os.path.relpath(os.path.join(folder, d), path) + "/", True)
    return found


SHORT = 600  # characters of a raw observation in the output (run.py --raw: all)


def short(v, most=None):
    most = most or SHORT
    s = v if isinstance(v, str) else json.dumps(v, ensure_ascii=False, default=str)
    return s if len(s) <= most else s[:most] + f"… ({len(s)} characters)"
