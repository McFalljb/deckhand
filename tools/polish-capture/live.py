"""A live preview: one polish-capture fixture in a test-enabled window that stays open.

Run from the repository root after `DECKHAND_NO_CEF=1 ./build.sh`:

    python3 tools/polish-capture/live.py settings-claude [--theme ghostty] [--mode light] [--size 1440x900]
    python3 tools/polish-capture/live.py --stop

The window reads this checkout's ui/ folder, so saving a Lua file reloads it in place. Odin changes
need a rebuild and a relaunch. Everything is isolated (HOME, data dir, runtime dir under
build/live/); agents are the fixture transcript, never a real pi, claude or codex. A new launch
stops the previous preview. Clicks that only change a component's own state work; commands that
would change the fixture's data do not (the fixture is fixed).
"""

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from capture import IDE  # noqa: E402
from fixtures import CODE, DESKTOP, HARNESSES, MARKDOWN, TRANSCRIPT, scenario  # noqa: E402

ROOT = Path("build/live")
PID = ROOT / "pid"


def stop():
    try:
        os.killpg(int(PID.read_text()), signal.SIGTERM)
    except (FileNotFoundError, ProcessLookupError, ValueError):
        pass
    PID.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("screen", nargs="?", choices=DESKTOP)
    parser.add_argument("--theme", default="study06")
    parser.add_argument("--mode", default="dark", choices=["dark", "light"])
    parser.add_argument("--size", default="1440x900")
    parser.add_argument("--stop", action="store_true")
    parser.add_argument("--show", action="store_true", help="show the window on screen (default: hidden behind the desktop)")
    parser.add_argument("--step", action="append", default=[], help="an extra script line after the screen's events, e.g. \"scrollnode kit_gallery -20\"")
    args = parser.parse_args()
    if b"scene_views: invalid fixture" not in Path("build/deckhand").read_bytes():
        parser.error("build the test-enabled binary first: DECKHAND_NO_CEF=1 ./build.sh")
    stop()
    if args.stop:
        return
    if not args.screen:
        parser.error("name a screen, or --stop")
    shutil.rmtree(ROOT, ignore_errors=True)
    home, data, runtime = ROOT / "home", ROOT / "data", ROOT / "runtime"
    project = home / "Harbor"
    store = home / ".pi/agent/sessions/--Harbor--"
    for path in (store, project, data, runtime):
        path.mkdir(parents=True)
    runtime.chmod(0o700)
    (store / "2026-10-30T10-00-00-000Z_aa1.jsonl").write_text(
        json.dumps({"type": "session", "version": 3, "id": "aa1", "cwd": str(project.resolve())}) + "\n"
    )
    (home / ".profile").write_text("PS1='Harbor $ '\n")
    (home / "transcript").write_text(TRANSCRIPT + "\n")
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin",
        "HOME": str(home.resolve()),
        "SHELL": "/bin/sh",
        "DECKHAND_DATA_DIR": str(data.resolve()),
        "DECKHAND_RUNTIME_DIR": str(runtime.resolve()),
        "DECKHAND_SEPARATE_CORE": "0",
        # quiet (default): behind the desktop picture, never focused; screencapture -l still reads it
        **({"DECKHAND_QUIET": "0"} if args.show else {}),
        "DECKHAND_SCRIPT": str((ROOT / "scene.txt").resolve()),
        "DECKHAND_CMD": 'cat "$HOME/transcript"; exec cat',
    }
    for cmd in ("init -q -b main", "add cart.ts README.md", "-c user.name=Harbor -c user.email=harbor@example.invalid commit -qm Cart"):
        if cmd.startswith("add"):
            (project / "cart.ts").write_text(CODE.replace("return guest;", "return saved;"))
            (project / "README.md").write_text(MARKDOWN)
        subprocess.run(["git", *cmd.split()], cwd=project, env=env, check=True)
    (project / "cart.ts").write_text(CODE)

    name = args.screen
    v, events = scenario(name, args.theme, args.mode, "native")
    (ROOT / "view.json").write_text(json.dumps(v, ensure_ascii=False))
    lines = Path("tests/scripts/polish-capture.txt").read_text().splitlines() + [
        f'ui_command {{"type":"set_theme","name":"{args.theme}"}}',
        f'ui_command {{"type":"set_appearance","mode":"{args.mode}"}}',
        "resize " + args.size.replace("x", " "),
        f"scene_views {(ROOT / 'view.json').resolve()}",
    ]
    lines.append("wait 1500")  # let the fixture draw before scripted clicks
    for event in events:
        if name in IDE:
            continue
        if event.startswith("sub:") and event[4:] not in HARNESSES:
            lines += ["clicknode nav/header/search", "type " + event[4:], "clicknode goto:" + event[4:]]
        else:
            lines.append({"more": "rclicknode row:5/session:5", "tab:6": "rclicknode tabs/tab:6"}.get(event, "clicknode " + event))
    lines += ["wait 400", *args.step]
    lines.append("waitfor __deckhand_live_preview_never__ 86400000")
    (ROOT / "scene.txt").write_text("\n".join(lines) + "\n")
    log = (ROOT / "deckhand.log").open("w")
    proc = subprocess.Popen(["build/deckhand"], env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    PID.write_text(str(proc.pid))
    print(f"live preview: {name} ({args.theme} {args.mode}), pid {proc.pid}, log {ROOT / 'deckhand.log'}")


if __name__ == "__main__":
    main()
