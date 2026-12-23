#!/usr/bin/env python3
"""Whether a signed part of the app would come out as it is (scripts/bundle-app.sh).

    scripts/made.py same NAME OUTPUT... -- INPUT...     exit 0: made from these inputs, and nobody touched it
    scripts/made.py done NAME OUTPUT... -- INPUT...     says so of what is there now

By the contents, modes and links of every file in the outputs and the inputs, and by who signs
(SIGN_AS), kept in build/.NAME.made. Never the same for a release (DECKHAND_RELEASE=1).
"""
import hashlib
import os
import sys


def files(path):
    if os.path.islink(path) or not os.path.isdir(path):
        return [path]
    return [path, *(file for name in sorted(os.listdir(path)) for file in files(os.path.join(path, name)))]


def digest(paths):
    whole = hashlib.sha256(os.environ.get("SIGN_AS", "").encode())
    for path in (file for given in paths for file in files(given)):
        whole.update(f"\0{path}\0{os.lstat(path).st_mode if os.path.lexists(path) else None}\0".encode())
        if os.path.islink(path):
            whole.update(os.readlink(path).encode())
        elif os.path.isfile(path):
            with open(path, "rb") as f:
                whole.update(hashlib.sha256(f.read()).digest())
    return whole.hexdigest()


def main():
    what, name, *paths = sys.argv[1:]
    paths.remove("--")
    stamp = f"build/.{name}.made"
    if what == "done":
        with open(stamp, "w") as f:
            f.write(digest(paths))
        return 0
    if os.environ.get("DECKHAND_RELEASE") == "1" or not os.path.exists(stamp):
        return 1
    with open(stamp) as f:
        return 0 if f.read() == digest(paths) else 1


if __name__ == "__main__":
    sys.exit(main())
