"""Rust's sources as text: without comments, strings and what only tests have. For scripts/check-rust-*.py, which compile nothing."""
import re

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


def read(file):
    """Its code, and the names of the modules in files of their own that only tests have."""
    # (`sim` and `testing` are the tests' own world for another crate's tests. No program that is released has it: deckhand-engine's
    # src/lib.rs)
    text = file.read_text(encoding="utf-8")
    text = re.sub(r'any\(test, feature = "(sim|testing)"\)', "test", text)
    code = NOT_CODE.sub(lambda it: blank(it[0]), text)
    return without_tests(code), re.findall(rf"#\[cfg\(test\)\]\s*(?:{PUB})?mod\s+(\w+)\s*;", code)
