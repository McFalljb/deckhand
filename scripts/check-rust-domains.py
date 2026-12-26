#!/usr/bin/env python3
"""Which domain of deckhand-core uses which (docs/plans/rust-core-rewrite.md §3.1: a domain has one front door).
scripts/check-rust-boundary.sh runs it at the root of a tree. It compiles nothing: it reads the sources as text, without
comments, strings and what only tests have. Fails if:
  domains   a domain names one that isn't on its line of `domains!` in tables.rs
  unused    a domain's line names one that it doesn't use. One that still has a `stubs!` is half built, and may
  door      a part of a domain is public for more than the domain. What its mod.rs offers is all that others use
  passed-on something of a domain is offered by somebody else, so that its users wouldn't seem to use that domain
  handlers  a command's handler isn't in the folder of the domain that has the command in `commands!`
  files     the core uses something of our other crates that reaches files or programs (Clippy knows those of the standard
            library: clippy.toml beside the core's manifest)
The compiler holds the rest: there are no circles in `domains!`, a domain's tables and parts are private, and a view's
function is in the domain that `views!` names.
"""
import re
import sys
from pathlib import Path

CORE = Path("crates/deckhand-core/src")
# What the core may use of our other crates: it is data, or works only on what it is given. All else may read, write, lock,
# connect or start something, and so may whatever is new.
PURE = ["deckhand_protocol", "deckhand_holder_wire", "deckhand_syntax"]
PURE += ["deckhand_files::parsers", "deckhand_files::transcript", "deckhand_files::save::Saved", "deckhand_files::save::Why"]
PURE += ["deckhand_files::save::is_left_of", "deckhand_files::save::before_left_of"]  # they look at a name
PURE += ["deckhand_files::secrets"]
PURE += ["deckhand_files::acts"]  # they work on the disk that somebody gives them, and none is in there
# What goes into the memory's index and comes out of it. (Not the module: that opens files.)
PURE += [f"deckhand_files::sqlite::memory::{name}" for name in """
    Chat ChatRef Error File Filter Hit Keeps Listed Listing Own Owner Root Sees SignIn SoFar Stamp Step Those Unpacked Unpacks What""".split()]
# Only its name may be used, and no function of it such as `open`: whoever has one got it from their `Outside`.
GIVEN = ["deckhand_files::sqlite::memory::Index"]
PURE += [f"deckhand_files::secrets::{it}" for it in ("hidden", "last_lines", "Begins", "MOST")]  # they look at a text
PURE += [f"deckhand_files::{it}" for it in ("read::is_text", "credentials::is_secret_name", "tree::is_unfinished")]  # they look at a text or a name
PURE += ["deckhand_files::credentials::SIGN_INS"]  # five names of files
PURE += ["deckhand_files::git"]  # the same with the git that somebody gives them: only `system` makes one
PURE += [f"deckhand_files::program::{it}" for it in ("AFTER", "Answer", "End", "Ran", "Run", "RunError")]

failed = False


def fail(rule, where, what, instead):
    global failed
    failed = True
    print(f"check-rust-boundary: {rule}: {where}: {what}\n    {instead}")


# ---- the sources, as text

NOT_CODE = re.compile(r"""//[^\n]*|/\*.*?\*/|\bb?r(#*)".*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.[^']*|[^'\\])'""", re.S)
PUB = r"\bpub\b\s*(?:\([^)]*\)\s*)?"


def blank(text):  # (every line keeps its number)
    return re.sub(r"[^\n]", " ", text)


def end_of(code, at):
    """Where the item ends that begins here: at its `;`, or at the end of its braces."""
    depth = 0
    for at in range(at, len(code)):
        depth += (code[at] in "([{") - (code[at] in ")]}")
        if depth < 0 or depth == 0 and code[at] in ";}":
            return at + (depth == 0)
    return len(code)


def without_tests(code):
    while test := re.search(r"#\[cfg\((all\()?test\b", code):
        end = end_of(code, test.start())
        code = code[: test.start()] + blank(code[test.start() : end]) + code[end:]
    return code


class Source:
    def __init__(self, file):
        self.file = file
        path = file.relative_to(CORE).with_suffix("").parts
        self.module = path[:-1] if path[-1] in ("mod", "lib") else path
        self.home = path[0]  # a domain, or another folder or file beside them
        # (`sim` is the tests' own world for another crate's tests. No program that is released has it: src/lib.rs)
        text = file.read_text(encoding="utf-8").replace('any(test, feature = "sim")', "test")
        code = NOT_CODE.sub(lambda it: blank(it[0]), text)
        self.test_modules = {(*self.module, name) for name in re.findall(rf"#\[cfg\(test\)\]\s*(?:{PUB})?mod\s+(\w+)\s*;", code)}
        self.code = without_tests(code)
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


sources = {source.module: source for source in map(Source, sorted(CORE.rglob("*.rs")))}
test_modules = set().union(*(source.test_modules for source in sources.values()))
sources = {module: it for module, it in sources.items() if not any(module[:n] in test_modules for n in range(1, len(module) + 1))}


# ---- the lists in tables.rs

TABLES = sources[("tables",)]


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
    """The domain whose thing this whole path names: `crate::docs::save`, `crate::model::News::Docs`."""
    if path[0] == "crate" and len(path) > 1 and path[1] in line_of:
        return path[1]
    states = (state for at, news, state in zip(path, path[1:], path[2:]) if at in ("model", "tables") and news == "News")
    return domain_of_state.get(next(states, None))


# ---- a domain and its line

EVERYTHING = [["crate"], *(["crate", at, *news] for at in ("model", "tables") for news in ([], ["News"]))]


def named_by(source):
    """Which domains a file names, and where."""
    for at, path in source.paths:
        path = source.whole(path)
        if path[-1] == "*" and path[:-1] in EVERYTHING:
            fail("domains", source.at(at), f"`{'::'.join(path)}` takes whatever there is", "Name what you use, so that it can be seen here.")
        yield at, domain_in(path)
    # What is taken from the model, also if it is called something else than `model`, or taken apart.
    model = {"model", *re.findall(r"(\w+)\s*:\s*&(?:'\w+\s+)?(?:mut\s+)?(?:\w+::)*Model\b", source.code)}
    model |= set(re.findall(r"\blet\s+(?:mut\s+)?(\w+)\s*=[\s&]*(?:mut\s+)?[\w.*]*\bmodel\s*;", source.code))
    for it in re.finditer(rf"\b(?:{'|'.join(model)})\s*(?:\(\s*\)\s*)?\.\s*(\w+)", source.code):
        yield it.start(1), it[1]
    for apart in re.finditer(r"\bModel\s*\{([^}]*)\}\s*[:=]", source.code):
        for it in re.finditer(r"\w+", apart[1]):
            yield apart.start(1) + it.start(), it[0]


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
    front = sources[(domain,)]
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
        if other and other != source.home:
            fail("passed-on", source.at(at), f"`{'::'.join(path)}` is offered here, and is `{other}`'s",
                 f"Whoever needs it takes it from `{other}` itself, and has that on their line.")


# ---- where a handler stands, and what reaches the system


def check_handlers(source):
    handlers = [(it.start(1), re.split(r"\s*::\s*", it[1])) for it in re.finditer(r"\bHandle\s+for\s+([\w:]+)", source.code)]
    for stubs in re.finditer(r"\bstubs!\s*\{([^}]*)\}", source.code):
        handlers += [(stubs.start(1) + it.start(), [it[0]]) for it in re.finditer(r"\b\w+\b(?!\s*:)", stubs[1])]
    for at, path in handlers:
        command = source.whole(path)[-1]
        if owner.get(command, source.home) != source.home:
            fail("handlers", source.at(at), f"`{command}` is handled here, and is `{owner[command]}`'s in `commands!` (tables.rs)",
                 f"Move the handler into the folder of `{owner[command]}`, or the command to the line of the highest domain that it touches.")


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
    its = [source for source in sources.values() if source.home == domain]
    check_line(domain, its)
    check_door(domain, its)
for source in sources.values():
    check_passed_on(source)
    check_handlers(source)
    check_files(source)
sys.exit(failed)
