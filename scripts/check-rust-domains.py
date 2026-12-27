#!/usr/bin/env python3
"""Which domain of the core uses which (docs/plans/rust-core-rewrite.md §3.1: a domain has one front door).
Some stand in packages of their own (`deckhand-policy` for `policy`), and the others in deckhand-core: for these rules that makes no
difference. scripts/check-rust-boundary.sh runs it at the root of a tree. It compiles nothing: it reads the sources as text,
without comments, strings and what only tests have. Fails if:
  domains   a domain names one that isn't on its line of `domains!` in tables.rs
  unused    a domain's line names one that it doesn't use. One that still has a `stubs!` is half built, and may
  door      a part of a domain is public for more than the domain. What its mod.rs offers is all that others use
  passed-on something of a domain is offered by somebody else, so that its users wouldn't seem to use that domain
  handlers  a command's handler isn't in the folder of the domain that has the command in `commands!`
  place     a `state!` isn't the one that `domains!` has for this domain: whoever asks the model for it would stop the core
  keys      somebody but `launch` names what says of a type that it starts programs, or but `terminal` that it speaks for the
            terminals. The engine can't name them, so to the compiler anybody may (engine/above.rs)
  limits    a limit is named by no test: each package's tests name those that they show full
  files     the core uses something of our other crates that reaches files or programs (Clippy knows those of the standard
            library: clippy.toml beside the core's manifest)
The compiler holds the rest: there are no circles in `domains!`, a domain's tables and parts are private, and a view's
function is in the domain that `views!` names. That the engine names no domain, Cargo holds: its package has none below it.
"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.dont_write_bytecode = True
from rust_source import PUB, blank, end_of, packages, read

CRATES = Path("crates")
CORE = CRATES / "deckhand-core/src"
ENGINE = CRATES / "deckhand-engine/src"
# The engine, and each domain that has a package of its own. In all of them a part stands where it would in deckhand-core.
SPLIT = [CRATES / name / "src" for name in packages()]
PACKAGES = {it.parent.name.replace("-", "_"): it.parent.name.removeprefix("deckhand-") for it in SPLIT}
# What the core may use of our other crates: it is data, or works only on what it is given. All else may read, write, lock,
# connect or start something, and so may whatever is new.
PURE = ["deckhand_protocol", "deckhand_holder_wire", "deckhand_syntax"]
PURE += ["deckhand_files::parsers", "deckhand_files::transcript", "deckhand_files::save::Saved", "deckhand_files::save::Why"]
PURE += ["deckhand_files::save::is_left_of", "deckhand_files::save::before_left_of"]  # they look at a name
PURE += ["deckhand_files::secrets", "deckhand_files::sqlite::rows::FAR"]  # (the second is the beginning of a name)
PURE += ["deckhand_files::acts"]  # they work on the disk that somebody gives them, and none is in there
# What goes into the memory's index and comes out of it. (Not the module: that opens files.)
PURE += [f"deckhand_files::sqlite::memory::{name}" for name in """
    Block Chat Error File Filter Hit Keeps Lacks Listed Listing Most NoteFacts Own OwnChat Owner Root Sees SignIn SoFar Stamp Step Those Timeline Unpacked Unpacks What""".split()]
# (what a query may take, and what came of it: whoever runs one has the copy that it runs over)
PURE += [f"deckhand_files::sqlite::query::{name}" for name in ("Answer", "QueryError", "QueryLimits", "Value")]
# Only its name may be used, and no function of it such as `open`: whoever has one got it from their `Outside`.
GIVEN = ["deckhand_files::sqlite::memory::Index"]
PURE += [f"deckhand_files::secrets::{it}" for it in ("hidden", "last_lines", "Begins", "MOST")]  # they look at a text
PURE += [f"deckhand_files::{it}" for it in ("read::is_text", "credentials::is_secret_name", "tree::is_unfinished")]  # they look at a text or a name
PURE += ["deckhand_files::credentials::SIGN_INS"]  # five names of files
PURE += ["deckhand_files::git"]  # the same with the git that somebody gives them: only `system` makes one
PURE += [f"deckhand_files::program::{it}" for it in ("AFTER", "Answer", "Captured", "End", "Ran", "Run", "RunError")]
# What a release is signed with. (Not `CoreArchive`: that unpacks.)
PURE += [f"deckhand_release::{it}" for it in ("Asset", "CdHash", "Digest", "Manifest", "PublicKey", "Refused", "SIG_FILE_MAX", "Version", "app_name")]

failed = False


def fail(rule, where, what, instead):
    global failed
    failed = True
    print(f"check-rust-boundary: {rule}: {where}: {what}\n    {instead}")


# ---- the sources, as text

class Source:
    def __init__(self, root, file):
        self.file = file
        path = file.relative_to(root).with_suffix("").parts
        self.module = path[:-1] if path[-1] in ("mod", "lib") else path
        self.home = path[0]  # a domain, or another folder or file beside them
        self.code, test_modules = read(file)
        self.test_modules = {(*self.module, name) for name in test_modules}
        self.names = {}  # what this file calls something, and its path
        self.passed_on = []  # what others can name through it: where, and its path
        self.paths = []  # everything that it names: where, and its path
        self.read()

    def read(self):
        def imported(use):
            for at, path, name in tree(use[2]):
                self.names[name] = path
                self.paths.append((use.start(2) + at, path))
                if use[1]:
                    self.passed_on.append((use.start(2) + at, path))
            return blank(use[0])

        rest = re.sub(rf"({PUB})?\buse\s+([^;]+);", imported, self.code)
        aliases = [it.span(1) for it in re.finditer(rf"{PUB}type\s+\w+[^=;]*=([^;]+);", rest)]
        for it in re.finditer(r"(?<![\w.])[A-Za-z_]\w*(?:\s*::\s*[A-Za-z_]\w*)*", rest):
            path = re.split(r"\s*::\s*", it[0])
            self.paths.append((it.start(), path))
            if any(start <= it.start() < end for start, end in aliases):
                self.passed_on.append((it.start(), path))

    def whole(self, path):
        """The same path from the root of its crate, whatever this file calls its beginning."""
        seen = set()
        while path[0] in self.names and path[0] not in seen:
            seen.add(path[0])
            path = self.names[path[0]] + path[1:]
        here = self.module
        while path[0] in ("self", "super") and len(path) > 1:
            here = here[:-1] if path[0] == "super" else here
            path = path[1:]
            if path[0] not in ("self", "super"):
                path = ["crate", *here, *path]
        if path[0] in PACKAGES:
            path = ["crate", *([] if path[0] == "deckhand_engine" else [PACKAGES[path[0]]]), *path[1:]]
        return path

    def at(self, at):
        return f"{self.file}:{self.code.count(chr(10), 0, at) + 1}"


def tree(use):
    """What `a::{b, c::{self as d}}` imports: where, the path, and what it is called here."""
    outer, path, name = [[]], [], None
    for word in re.finditer(r"\bas\s+(\w+)|\w+|[{},*]|$", use):
        if word[1]:
            name = word[1]
        elif word[0] == "{":
            outer.append(path)
        elif word[0] in ("}", ",", ""):
            if path != outer[-1]:
                path = path[:-1] if path[-1] == "self" and len(path) > 1 else path
                yield at, path, name or path[-1]
            if word[0] == "}":
                outer.pop()
            path, name = outer[-1], None
        else:
            path, at = [*path, word[0]], word.start()


def read_all(root):
    all = [Source(root, file) for file in sorted(root.rglob("*.rs"))]
    test_modules = set().union(*(it.test_modules for it in all))
    return [it for it in all if not any(it.module[:n] in test_modules for n in range(1, len(it.module) + 1))]


sources = [source for root in (*SPLIT, CORE) for source in read_all(root)]


# ---- the lists in tables.rs

TABLES = next(source for source in sources if source.module == ("tables",))


def table(name):
    return re.search(rf"^{name}!\s*\{{(.*?)^\}}", TABLES.code, re.S | re.M)[1]


lines = re.findall(r"(\w+)\s*:\s*(\w+)\s*\[([^\]]*)\]", table("domains"))
domain_of_state = {state: domain for domain, state, _ in lines}
line_of = {domain: [domain_of_state[state] for state in uses.split()] for domain, _, uses in lines}
order = list(line_of)
commands = re.findall(r"(\w+)\s*:([^;]*);", table("commands"))
owner = {command: domain for domain, its in commands for command in its.split()}
assert line_of and owner, "the lists in tables.rs aren't written as this reads them"


def domain_in(path):
    """The domain whose thing this whole path names: `crate::docs::save`. Its state and its news are found by their types, so whoever
    takes one names it too: `model[Docs]`, `news.of::<docs::News>()`."""
    return path[1] if path[0] == "crate" and len(path) > 1 and path[1] in line_of else None


# ---- a domain and its line

def named_by(source):
    """Which domains a file names, and where."""
    for at, path in source.paths:
        path = source.whole(path)
        if path in (["crate", "*"], ["crate", "tables", "*"]):
            fail("domains", source.at(at), f"`{'::'.join(path)}` takes whatever there is", "Name what you use, so that it can be seen here.")
        if path[-1] in ("ALL", "OF_ALL", "WITH_SCRIPTS") and path[:-1] in (["crate"], ["crate", "tables"]):
            fail("domains", source.at(at), f"`{'::'.join(path)}` leads to every domain", "Whoever puts a core together has it, and no domain.")
        yield at, domain_in(path)


def check_line(domain, its):
    uses = {}
    for source in its:
        for at, other in named_by(source):
            if other in line_of and other != domain:
                uses.setdefault(other, source.at(at))
    for other, where in uses.items():
        if order.index(other) > order.index(domain):
            fail("domains", where, f"`{domain}` uses `{other}`, which comes after it in `domains!` (tables.rs)",
                 f"It can't be added to the line, either: that would be a circle. Let `{other}` call `{domain}`, tell it beforehand, or hear "
                 "its news. Plan §3.1 has four rules for this.")
        elif other not in line_of[domain]:
            fail("domains", where, f"`{domain}` uses `{other}`, which isn't on its line in `domains!` (tables.rs)",
                 "Add it to that line, which is seen in review, or do without.")

    unused = [f"`{other}`" for other in line_of[domain] if other not in uses]
    if unused and not any(re.search(r"\bstubs!\s*\{", source.code) for source in its):
        where = re.search(rf"^\s*{domain}\s*:\s*\w+\s*\[", TABLES.code, re.M).end()
        fail("unused", TABLES.at(where), f"`{domain}` doesn't use {', '.join(unused)}",
             "Take that off its line. If the use is still to be built, the domain keeps a `stubs!` until then: an empty one will do.")


# ---- what a domain offers


def check_door(domain, its):
    front = next(source for source in its if source.module == (domain,))
    for it in re.finditer(rf"{PUB}mod\s+(\w+)", front.code):
        fail("door", front.at(it.start()), f"everybody can reach into the part `{it[1]}` of `{domain}`",
             f"Write `mod {it[1]};`, and say with `pub use` in mod.rs what others need of it.")
    # The compiler keeps others out of a part, but not from the methods that it gives a type of mod.rs.
    types = set(re.findall(r"\b(?:struct|enum)\s+(\w+)", front.code))
    method = re.compile(r"\bpub\b\s*(?!\(\s*(?:super|self|in)\b)(?:\([^)]*\)\s*)?(?:(?:const|async|unsafe)\s+)*(?:fn|const)\s+(\w+)")
    for part in its:
        for block in re.finditer(r"\bimpl\b(?:\s*<[^{;]*?>)?\s+(?:\w+::)*(\w+)\s*(?:<[^{;]*>\s*)?\{", part.code):
            if part is not front and block[1] in types:
                for it in method.finditer(part.code, block.end(), end_of(part.code, block.start())):
                    fail("door", part.at(it.start()), f"a part of `{domain}` offers everybody `{block[1]}::{it[1]}`",
                         "mod.rs says what others may use: write it there, or make this one `pub(super)`.")


def check_passed_on(source):
    for at, path in source.passed_on:
        path = source.whole(path)
        other = domain_in(path)
        if other and other != source.home and not (source.file == CORE / "lib.rs" and path == ["crate", other]):  # (`pub use deckhand_policy as policy;`)
            fail("passed-on", source.at(at), f"`{'::'.join(path)}` is offered here, and is `{other}`'s",
                 f"Whoever needs it takes it from `{other}` itself, and has that on their line.")


# ---- where a handler stands, and what reaches the system


def check_handlers(source):
    handlers = [(it.start(1), re.split(r"\s*::\s*", it[1])) for it in re.finditer(r"\bHandle\s*(?:<[^{;>]*>)?\s+for\s+([\w:]+)", source.code)]
    for stubs in re.finditer(r"\bstubs!\s*\{([^}]*)\}", source.code):
        handlers += [(stubs.start(1) + it.start(), [it[0]]) for it in re.finditer(r"\b\w+\b(?!\s*:)", stubs[1])]
        # (the domain's state stands first in it, and is no command)
    for at, path in handlers:
        command = source.whole(path)[-1]
        if owner.get(command, source.home) != source.home:
            fail("handlers", source.at(at), f"`{command}` is handled here, and is `{owner[command]}`'s in `commands!` (tables.rs)",
                 f"Move the handler into the folder of `{owner[command]}`, or the command to the line of the highest domain that it touches.")


KEYS = {"StartsPrograms": "launch", "SpeaksForTerminals": "terminal"}


def check_keys(source):
    if source.file.is_relative_to(ENGINE):
        return
    for key, domain in KEYS.items():
        # (an import is enough: under another name a part could go on with it, and nobody would see that)
        if source.home != domain and (it := re.search(rf"\b{key}\b", source.code)):
            fail("keys", source.at(it.start()), f"only `{domain}` may name `{key}`", f"Ask `{domain}` for what you need.")


def check_place(source):
    for it in re.finditer(r"\bstate!\s*\{[^{]*?\bstruct\s+(\w+)", source.code):
        if domain_of_state.get(it[1]) != source.home and not (it[1] == "Own" and source.file.is_relative_to(ENGINE)):
            fail("place", source.at(it.start()), f"`{source.home}` has a state `{it[1]}`, and no line of `domains!` (tables.rs) says so",
                 "Nobody would start or check it, and `model[...]` would panic. A domain has one state: put its tables there, or give a new domain a line.")


def check_limits():
    for root in (*SPLIT, CORE):
        if not (file := root / "limits.rs").exists():
            continue
        listed = re.search(r"^(?:\w+::)?limits! \{(.*?)^\}", file.read_text(encoding="utf-8"), re.S | re.M)
        names = re.findall(r"^\s*([A-Z][A-Z0-9_]*):", listed[1], re.M) if listed else []
        assert names, f"the list in {file} isn't written as this reads it"
        shown = {name for it in root.rglob("*.rs") for name in re.findall(r"\bW::([A-Z][A-Z0-9_]*)", it.read_text(encoding="utf-8"))}
        for name in names:
            if name not in shown:
                fail("limits", file, f"no test is named for `{name}`", "Write one that shows it full, and name it as `W::...` in the proofs of its package.")


def is_pure(path):
    path = f"{path}::"
    return path[:-2] in GIVEN or any(path.startswith(f"{pure}::") or f"{pure}::".startswith(path) for pure in PURE)


def check_files(source):
    first = {}
    for at, path in source.paths:
        first.setdefault("::".join(source.whole(path)), at)
    for path, at in first.items():
        if re.match(r"deckhand_\w+::", path) and not is_pure(path):
            fail("files", source.at(at), f"`{path}` may reach files or programs, and the core has none of its own",
                 "Let a `Work` ask its `Outside` for it (engine/io.rs). "
                 "If it is data, or works only on what it is given, add it to PURE in scripts/check-rust-domains.py.")


for domain in line_of:
    its = [source for source in sources if source.home == domain]
    check_line(domain, its)
    check_door(domain, its)
for source in sources:
    check_passed_on(source)
    check_handlers(source)
    check_files(source)
    check_keys(source)
    check_place(source)
check_limits()
sys.exit(failed)
