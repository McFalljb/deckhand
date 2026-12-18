"""Run from the repository root. No running core, browser profile or agent is used."""

import argparse
import json
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

from fixtures import CODE, DESKTOP, HARNESSES, IDE, KEY, MARKDOWN, PHONE, THEMES, TRANSCRIPT, scenario

HERE = Path(__file__).resolve().parent
REPORT = Path.home() / "Documents/Deckhand-UX-Review/polish-report"
BASE = "22b8e9a7"


def matrix(platform):
    for theme in THEMES:
        for mode in ("dark", "light"):
            names = PHONE if platform == "phone" else DESKTOP
            if platform == "web":
                names = [n for n in names if n not in ("edit-ui", "tool-editor", "setup", "first-run")]
                names += ["disconnected", "pairing", "gate"]
            for name in names:
                if theme != THEMES[0] and name not in KEY and not (name == "ide-editor" and platform != "native"):
                    continue
                sizes = {"native": ["1440x900"], "web": ["1440x900", "1024x700"], "phone": ["390x844", "844x390"]}[
                    platform
                ]
                if platform == "native" and (name in ("settings-tools", "settings-instructions", "project-tools", "project-settings", "settings-harnesses", "settings-crew-detail",
                                                          "settings-overlays", "settings-templates", "settings-agent_access", "settings-skills", "settings-skill-more", "settings-skill-bulk")
                                             or name.removeprefix("settings-") in HARNESSES):
                    sizes.append("1024x700")
                if name in IDE:
                    # Native Settings stops at Large; proof tests drive exact font scales.
                    if name in ("ide-130", "ide-150", "ide-offline") and platform == "native":
                        continue
                    if platform != "phone":
                        sizes = ["1440x900"]
                        if name in ("ide-multi", "ide-filter", "ide-new-folder", "ide-drop", "ide-130"):
                            sizes = ["1024x700"]
                        if name in ("ide-trash", "ide-no-results", "ide-batch", "ide-150"):
                            sizes = ["900x600"]
                        if name in ("ide-folder", "ide-editor", "ide-changes") and theme == "study06":
                            sizes += ["1024x700", "900x600"]
                if name in ("mods", "mods-detail", "services", "services-log") and platform == "native":
                    sizes.append("1024x700")
                if name == "desk-busy" and theme == "study06":
                    sizes.append("900x600")
                for size in sizes:
                    yield {
                        "screen": name,
                        "platform": platform,
                        "theme": theme,
                        "mode": mode,
                        "size": size,
                        "description": description(name),
                        "file": f"{platform}/{name}__{theme}-{mode}__{size}.png",
                    }


def description(name):
    return {
        "kit-gallery": "Edit UI › Kit gallery: every kit helper in its states",
        "mods": "The Mods page: seven mods, one in every status, a page on this Mac and exec in amber",
        "mods-detail": "The Mods page with a pending exec mod's details beside the cards",
        "services": "The Services page: seven services, one waiting for a new session holder, a wildcard listener in amber and a changed file",
        "services-log": "The Services page with the docs site's log following beside the cards",
        "desk-busy": "Pinned checkout work, 37 sessions, two remote machines and a Crew question",
        "desk-quiet": "Single session with no attention items",
        "welcome": "Returning user with projects, no sessions",
        "empty": "No projects or sessions",
        "first-run": "Setup over an empty desk",
        "settings": "Settings deep link to eight Claude accounts; Studio is the default",
        "picker": "New session from the project library",
        "inspector-agent": "Widen the active pi Inspector to 480 px",
        "inspector-shell": "Shell tab selected with session context",
        "inspector-job": "Running checkout job and schedule controls",
        "offline": "Field laptop offline with a saved session",
        "bridge-search": "Search for checkout",
        "bridge-filter": "Show only working sessions",
        "bridge-empty": "No results for unmatched",
        "answer": "Authorized example: choose the default checkout path without submitting",
        "large-text": "Large chrome on Mac; 19px terminal text in this browser",
        "keyboard": "Composer draft with a reduced visual viewport",
        "failed-edit": "Editor refuses a stale revision",
        "pairing": "Pair a browser",
        "gate": "View here on a displaced browser",
        "handoff": "Another device holds the view",
        "loading": "Pending checkout diff",
        "disconnected": "Reconnecting with the last good tree",
    }.get(name, name.replace("-", " ").capitalize())


def wire(dir, row):
    name, phone = row["screen"], row["platform"] == "phone"
    v, events = scenario(name, row["theme"], row["mode"], row["platform"])
    width, height = map(int, row["size"].split("x"))
    scale = {"ide-130": 130, "ide-150": 150, "large-text": 115}.get(name, 100)
    config = dir / "config.json"
    sub = {
        "type": "ui.subscribe",
        "root": "deckhand.root",
        "client": "c",
        "profile": "compact" if phone else "desktop",
        "viewport": {"w": width * 100 // scale, "h": height * 100 // scale},
        "have": 0,
        "api": 1,
    }
    lines = [{"type": "view.full", "rev": 1, "views": v}, sub]
    # Replay local intents and resubscribe for a full frame, not a patch.
    tree = None
    for event in [None, *events]:
        if event:
            assert tree is not None
            # Match native's right-click on the selected session. The first
            # "more" now belongs to the navigator, not to this session.
            session_menu = name == "context-menu" and row["platform"] == "web" and event == "more"
            target = "session:5" if session_menu else event
            kind, args = "context" if session_menu or event.startswith("tab:") else "press", {}
            if event in ("query", "file_name"):
                kind, args = "change", {"value": "resumeCart" if event == "query" else "README.md"}
            if event in ("outline", "source", "toggle:README.md"):
                target, kind = event.replace("toggle:", "path:"), "toggle"
            if event == "drop":
                source = next(n for n in tree["nodes"] if n.get("key") == "path:cart.ts")
                target, kind, args = "dir:assets", "drop", {"source": source["id"], "zone": "center", "alt": False}
            # "parent/key" names a node by its parent's key too, like the native scene paths
            parent, _, leaf = target.rpartition("/")
            ids = {n["id"]: n.get("key") for n in tree["nodes"]}
            found = [n for n in tree["nodes"] if n.get("key") == leaf and (not parent or ids.get(n.get("p")) == parent)]
            if not found:
                raise ValueError((name, event, "missing node"))
            node = found[0]
            lines.extend(
                [
                    {
                        "type": "ui.event",
                        "client": "c",
                        "gen": tree["gen"],
                        "node": node["id"],
                        "event": kind,
                        "args": args,
                    },
                    sub,
                ]
            )
        with config.open() as f:
            proc = subprocess.run(
                ["build/deckhand-ui-host", "--config-fd", str(f.fileno()), "--auto-ack"],
                input="".join(json.dumps(line) + "\n" for line in lines),
                text=True,
                stdout=subprocess.PIPE,
                pass_fds=(f.fileno(),),
                env={"HOME": str(dir)},
                check=True,
            )
        raw = next(line[2:] for line in reversed(proc.stdout.splitlines()) if line.startswith("c\t"))
        tree = json.loads(raw)
        if tree.get("diags") or tree["type"] != "ui.full":
            raise ValueError((name, tree.get("diags")))
    if name == "context-menu" and row["platform"] == "web" and not any(n.get("key") == "row_menu" for n in tree["nodes"]):
        raise ValueError((name, "session menu did not open"))
    if name in ("ide-drop", "ide-batch") and not any(n.get("key") == "confirm_move" for n in tree["nodes"]):
        raise ValueError((name, "missing move confirmation"))
    return raw


def browser(dir, rows):
    package = {
        "files": [
            {"path": str(p.relative_to("ui")), "provider": "deckhand", "trust": "bundled", "source": p.read_text()}
            for p in sorted(Path("ui").rglob("*.lua"))
        ]
    }
    last = None
    for row in rows:
        key = row["screen"], row["theme"], row["mode"], row["platform"]
        if key != last:
            (dir / "config.json").write_text(
                json.dumps(
                    {"package": package, "look": "deckhand." + key[1], "light": key[2] == "light", "platform": "web"}
                )
            )
            last = key
        (dir / (Path(row["file"]).stem + ".json")).write_text(wire(dir, row))
    (dir / "rows.json").write_text(json.dumps(rows))
    (dir / "example.json").write_text(json.dumps({"code": CODE, "markdown": MARKDOWN, "transcript": TRANSCRIPT}))
    subprocess.run(["node", HERE / "chrome.mjs", dir], check=True, cwd="web")
    rows[:] = json.loads((dir / "rows.json").read_text())


def native(dir, rows):
    # A release app ignores the isolated HOME and scripted command. Never launch one.
    if b"scene_views: invalid fixture" not in Path("build/deckhand").read_bytes():
        raise RuntimeError("Build the test-enabled bare binary: DECKHAND_NO_CEF=1 ./build.sh")
    home = dir / "home"
    project = home / "Harbor"
    store = home / ".pi/agent/sessions/--Harbor--"
    for path in (store, project, dir / "data", dir / "runtime"):
        path.mkdir(parents=True)
    (store / "2026-10-30T10-00-00-000Z_aa1.jsonl").write_text(
        json.dumps({"type": "session", "version": 3, "id": "aa1", "cwd": str(project)}) + "\n"
    )
    (home / ".profile").write_text("PS1='Harbor $ '\n")
    (home / "transcript").write_text(TRANSCRIPT + "\n")
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin",
        "HOME": str(home),
        "SHELL": "/bin/sh",
        "DECKHAND_DATA_DIR": str(dir / "data"),
        "DECKHAND_RUNTIME_DIR": str(dir / "runtime"),
        "DECKHAND_SEPARATE_CORE": "0",
        "DECKHAND_SCRIPT_FAIL_FAST": "1",
        "DECKHAND_SCRIPT": str(dir / "scene.txt"),
        "DECKHAND_CMD": 'cat "$HOME/transcript"; exec cat',
    }

    def git(*args):
        subprocess.run(["git", *args], cwd=project, env=env, check=True)

    git("init", "-q", "-b", "main")
    (project / "cart.ts").write_text(CODE.replace("return guest;", "return saved;"))
    (project / "README.md").write_text(MARKDOWN)
    git("add", "cart.ts", "README.md")
    git("-c", "user.name=Harbor", "-c", "user.email=harbor@example.invalid", "commit", "-qm", "Cart")
    (project / "cart.ts").write_text(CODE)
    lines = Path("tests/scripts/polish-capture.txt").read_text().splitlines()
    last = size = None
    for i, row in enumerate(rows):
        name, theme, mode = row["screen"], row["theme"], row["mode"]
        if last != (theme, mode):
            lines += [
                f'ui_command {{"type":"set_theme","name":"{theme}"}}',
                "assert_result ok true",
                f'ui_command {{"type":"set_appearance","mode":"{mode}"}}',
                "assert_result ok true",
            ]
            last = theme, mode
        v, events = scenario(name, theme, mode, "native")
        if name == "answer":
            v["window"]["request"]["serial"] = i + 1
        if name in ("tool-editor", "failed-edit"):
            v["window"]["last_result"]["seq"] = i + 20
        if name in ("ide-markdown", "ide-split"):
            # The live editor supplies the outline of the focused document.
            del v["files"]
        fixture = dir / f"{i}.json"
        fixture.write_text(json.dumps(v, ensure_ascii=False))
        if size != row["size"]:
            size = row["size"]
            lines.append("resize " + size.replace("x", " "))
        if name == "large-text":
            lines.append('ui_command {"type":"set_text_size","size":"large"}')
        lines.append(f"scene_views {fixture}")
        if name in ("ide", "changes", "loading", "inspector-shell", "desk-quiet") or name in IDE and v["docs"]["items"]:
            lines += [
                "command " + json.dumps({"type": "focus_tab", "tab_id": v["status"]["active_tab"]}),
                "assert_result ok true",
            ]
        if name == "ide-split":
            # A Lua layout alone cannot create a second native pane. Move the
            # real README tab right, keeping the keyboard in cart.ts.
            lines += ['ui_command {"type":"split_pane","direction":"right","tab_id":11,"focus":false}',
                      "assert_result ok true", "eventually", "assert_drawn Outline (1)", "assert_drawn Outline (2)"]
        if name in ("ide-markdown", "ide-split"):
            lines += ["eventually", "assert_in_window details/symbol:1"]
        if name == "ide-markdown":
            lines += ["assert_md Checkout redirects", "assert_in_window details/symbol:2"]
        if name == "ide-source":
            lines += ['command {"type":"markdown_view","tab_id":11,"source":true}', 'assert_result ok true']
        for event in events:
            if name in IDE:
                if event == "drop":
                    lines += ["dragnode project/path:cart.ts project/dir:assets", "eventually", "assert_node actions/confirm_move Move here"]
                elif event == "file_name":
                    lines += ["clicknode file_form/file_name", "key a cmd", "type README.md", "eventually", "assert_node file_ops_box/file_error Name already exists"]
                elif event in ("file_actions", "trash"):
                    lines += ["eventually", "clicknode selected/" + event]
                elif event == "toggle:README.md":
                    lines.append("clicknode project/path:README.md cmd")
                else:
                    prefix = {"outline": "doc_bar/", "select_all": "project_header/"}
                    lines.append("clicknode " + prefix.get(event, "") + event)
                continue
            if event.startswith("sub:") and event[4:] not in HARNESSES:
                page = event[4:]
                lines += ["clicknode nav/header/search", "type " + page, "clicknode goto:" + page]
                continue
            lines.append(
                {"more": "rclicknode row:5/session:5", "tab:6": "rclicknode tabs/tab:6"}.get(
                    event, "clicknode " + event
                )
            )
        if name == "project-search":
            lines += ["clicknode body/query", "type resumeCart"]
        if name == "inspect-ui":
            lines.append("key u alt cmd")
        if name == "answer":
            lines += ["eventually", "assert_drawn Guest checkout"]
        harness = name.removeprefix("settings-")
        if harness in HARNESSES:
            lines += ["eventually", "assert_in_window setting:" + harness + "_status"]
        if name == "settings-crew-detail":
            lines += ["eventually", "assert_node detail/name Reviewer"]
        if (name in IDE or name.startswith("settings-")) and size != "1440x900":
            # Present at full size first: the Mac may cache a previous small
            # window's contents when it is fully occluded between shots.
            lines += ["toast_clear", "resize 1440 900", "wait 120", "resize " + size.replace("x", " ")]
        if harness in HARNESSES or name == "settings-crew-detail":
            lines += ["wait 250"]
        lines += ["toast_clear", "wait 90", f"shot {dir.name}/{i}", "wait 1"]
        if name == "ide-split":
            lines += ['ui_command {"type":"close_pane","pane":$last}', "assert_result ok true"]
        if name in ("ide", "changes", "loading", "inspector-shell", "desk-quiet") or name in IDE and v["docs"]["items"]:
            lines.append('command {"type":"focus_tab","tab_id":3}')
        if name == "ide-source":
            lines.append('command {"type":"markdown_view","tab_id":11,"source":false}')
        if name in IDE:
            if "drop" in events:
                lines.append("clicknode actions/cancel_drop")
            if name == "ide-trash":
                lines.append("clicknode confirm/cancel_trash")
            if name == "ide-trash" or "file_name" in events:
                lines.append("clicknode file_form/file_cancel")
            elif name in ("ide-batch", "ide-multi", "ide-file", "ide-folder"):
                lines += ["clicknode file_ops/new_file", "clicknode file_form/file_cancel"]
            elif name == "ide-outline":
                lines.append("clicknode doc_bar/outline")
        if name == "inspector-crew":
            lines.append("clicknode drill/back")
        if name == "job-sheet":
            lines += ["clicknode form/*/cancel", "toast_clear"]
        if name in ("context-menu", "tab-menu", "inspect-ui", "answer"):
            lines.append("key escape")
        if name in ("tool-editor", "failed-edit"):
            lines += ["clicknode tool-cancel", "scene_views clear"]
        if name == "large-text":
            lines.append('ui_command {"type":"set_text_size","size":"default"}')
    lines += ["scene_views clear", "waitfor guest 5000", "quit"]
    (dir / "scene.txt").write_text("\n".join(lines) + "\n")
    shots = Path("build/shots") / dir.name
    shots.mkdir(parents=True)
    log = dir / "native.log"
    with log.open("w") as f:
        result = subprocess.run(
            ["build/deckhand"], env=env, stdout=f, stderr=subprocess.STDOUT, timeout=360, check=False
        )
    text = log.read_text()
    if result.returncode or "done:" not in text or "ASSERT FAILED" in text or "unknown command" in text:
        raise RuntimeError(text[-1400:])
    for i, row in enumerate(rows):
        (shots / f"{i}.png").rename(dir / row["file"])
    shots.rmdir()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("phase", choices=["before", "after"])
    parser.add_argument("--preview", action="store_true", help="write to build/polish-preview only")
    parser.add_argument("--platform", choices=["native", "web", "phone"])
    parser.add_argument("--screen", nargs="+")
    args = parser.parse_args()
    if not args.preview and (args.platform or args.screen):
        parser.error("filters require --preview")
    sha = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    if args.phase == "before":
        base = "3d8cbac3" if args.preview and args.screen and all(n in IDE for n in args.screen) else BASE
        subprocess.run(
            [
                "git",
                "diff",
                "--exit-code",
                base,
                "--",
                "ui",
                "web",
                "src",
                *([":!src/*_test.odin"] if base != BASE else []),
                ":!src/autotest.odin",
                ":!src/ui_host_bridge.odin",
            ],
            check=True,
        )
        sha = base
    dest = Path("build/polish-preview") if args.preview else REPORT / args.phase
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="matrix-", dir=Path("build").resolve()) as tmp:
        dir = Path(tmp)
        rows = []
        for platform in ("native", "web", "phone"):
            if args.platform and platform != args.platform:
                continue
            (dir / platform).mkdir()
            batch = [dict(r, sha=sha) for r in matrix(platform) if not args.screen or r["screen"] in args.screen]
            if not batch:
                continue
            print(platform, len(batch), flush=True)
            if platform == "native":
                native(dir, batch)
            else:
                browser(dir, batch)
            for row in batch:
                with (dir / row["file"]).open("rb") as f:
                    hdr = f.read(24)
                w, h = struct.unpack(">II", hdr[16:24])
                x, y = map(int, row["size"].split("x"))
                if row["screen"] == "keyboard":
                    y = 230 if x > y else 535
                if hdr[:8] != b"\x89PNG\r\n\x1a\n" or (w, h) not in [
                    (x * d, y * d) for d in ([3] if platform == "phone" else [1, 2])
                ]:
                    raise ValueError((row["file"], w, h))
                row.update(width=w, height=h)
            rows.extend(batch)
        if not rows:
            parser.error("no scenarios selected")
        for row in rows:
            path = dest / row["file"]
            path.parent.mkdir(exist_ok=True)
            shutil.move(dir / row["file"], path)
        (dest / "manifest.json").write_text(json.dumps(rows, indent=2) + "\n")
    print(dest)


if __name__ == "__main__":
    main()
