#!/usr/bin/env python3
"""What cargo built of the trunk, for every branch to begin from: without it a new branch compiles everything anew.

    kept.py pack NAME FOLDER...   packs these build folders, cargo's downloads and Rust itself into kept/NAME.tar.zst (kept.yml uploads it as `kept-NAME`)
    kept.py get NAME              unpacks the newest one: this branch's own, else the trunk's. None there: nothing is lost but time
    kept.py old                   makes every source look old, for programs that came built from another machine

GitHub's cache can't do this: a branch sees only its own and main's (docs.github.com, "Restrictions for accessing a cache"),
and all of them together have 10 GB. The artifacts of a public repository's runs can be read by every run.

Cargo goes by a file's time, and a checkout makes every file new. So a pack has a list of what each source was, by its
contents: whatever is still the same looks old, and what is new or changed keeps the time of the checkout, which is later than
anything that was built. A folder looks new if something in it came or went (build scripts name folders).
"""
import json
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

OLD = 1577836800  # 2020-01-01
TRUNKS = ["feat/rust-core", "main"]
TREE = ".kept-tree"


def tree():
    """{path: what it is} of every file that is committed, by git's own digest."""
    listed = subprocess.run(["git", "ls-files", "-s", "-z"], check=True, capture_output=True).stdout.decode()
    return {path: about for about, path in (line.split("\t", 1) for line in listed.split("\0") if line)}


def look_old(was):
    now = tree()
    moved = {path for path in now.keys() ^ was.keys()}
    fresh = {str(parent) for path in moved for parent in Path(path).parents}
    same = [path for path, about in now.items() if was.get(path) == about]
    folders = {str(parent) for path in now for parent in Path(path).parents} - fresh - {"."}
    for path in [*same, *folders]:
        if not os.path.islink(path) and os.path.exists(path):
            os.utime(path, (OLD, OLD))
    print(f"kept: {len(now) - len(same)} of {len(now)} files are new or changed: {' '.join(sorted(now.keys() - set(same))[:20])}")


def bash(script, *args, **how):
    """(bash's own paths and tar also on Windows, whose own `bash` is another thing: hence `which`)"""
    return subprocess.run([shutil.which("bash"), "-c", f"set -euo pipefail; {script}", "kept", *args], **how).returncode == 0


def unpack(archive):
    """The one file in this zip, which isn't compressed again, is a .tar.zst: its bytes go to zstd (Git's bash on Windows has no unzip)."""
    with zipfile.ZipFile(archive) as it:
        entry = it.infolist()[0]
        if len(it.infolist()) != 1 or entry.compress_type != zipfile.ZIP_STORED:
            return False
    with open(archive, "rb") as file:
        file.seek(entry.header_offset + 26)  # (its own header's end: 30 bytes, then a name and more, each as long as is said here)
        lengths = file.read(4)
        start = entry.header_offset + 30 + int.from_bytes(lengths[:2], "little") + int.from_bytes(lengths[2:], "little")
        os.lseek(file.fileno(), start, os.SEEK_SET)
        return bash('head -c "$1" | zstd -dq | tar -xPf -', str(entry.file_size), stdin=file)


def pack(name, folders):
    Path("kept").mkdir(exist_ok=True)
    Path(folders[0], TREE).write_text(json.dumps(tree()))
    # (whole paths: they are the same on each of GitHub's machines of one kind, and cargo's own notes have them too)
    ok = bash('name=$1; shift; what=(); for it in "$@"; do what+=("$PWD/$it"); done; '
              'rust=$(rustup show active-toolchain | cut -d" " -f1); '
              'for it in "$HOME"/.cargo/registry/index "$HOME"/.cargo/registry/cache "$HOME"/.cargo/git/db "$HOME/.rustup/toolchains/$rust" "$HOME/.rustup/update-hashes/$rust"; do [ ! -e "$it" ] || what+=("$it"); done; '
              'tar --format=posix --exclude="*/target/nextest" --exclude="*/incremental" -cPf - "${what[@]}" | zstd -q -T0 -3 -o "kept/$name.tar.zst"; ls -l kept', name, *folders)
    return 0 if ok else 1


def get(name):
    repository = os.environ["GITHUB_REPOSITORY"]
    said = subprocess.run(["gh", "api", f"repos/{repository}/actions/artifacts?name=kept-{name}&per_page=100"], capture_output=True, text=True)
    if said.returncode != 0:
        print(f"::warning::kept: {said.stderr.strip()}")
        return 0
    # (a fork's run can name an artifact as it likes)
    own = [it for it in json.loads(said.stdout)["artifacts"] if not it["expired"] and it["workflow_run"]["head_repository_id"] == it["workflow_run"]["repository_id"]]
    for branch in [os.environ.get("GITHUB_REF_NAME"), *TRUNKS]:
        found = max((it for it in own if it["workflow_run"]["head_branch"] == branch), key=lambda it: it["created_at"], default=None)
        if found:
            break
    else:
        print(f"kept: there is no kept-{name}: everything is built from nothing")
        return 0
    print(f"kept: {found['size_in_bytes'] / 1e6:.0f} MB of {branch}, {found['workflow_run']['head_sha'][:9]}, {found['created_at']}", flush=True)
    archive = Path(os.environ["RUNNER_TEMP"], "kept.zip")
    with open(archive, "wb") as file:
        came = subprocess.run(["gh", "api", f"repos/{repository}/actions/artifacts/{found['id']}/zip"], stdout=file).returncode == 0
    if not (came and unpack(archive)):
        print("::warning::kept: it didn't unpack. What is there of it cargo checks, and builds the rest")
    archive.unlink()
    trees = [it for it in (Path("target", TREE), Path("window/target", TREE)) if it.exists()]
    if trees:
        look_old(json.loads(trees[0].read_text()))
    return 0


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["pack", name, *folders] if folders:
            sys.exit(pack(name, folders))
        case ["get", name]:
            sys.exit(get(name))
        case ["old"]:
            look_old(tree())
        case _:
            sys.exit(__doc__)
