"""Fictional selector snapshots; start with the same examples as the Lua contract tests."""

import json
import re
from pathlib import Path

THEMES = ("study06", "ghostty", "graphite", "warm")
# One focused matrix, also available as --screen ide-* selections. Compact
# lists open documents, not the desktop Explorer or split panes.
IDE = {
    "ide-empty": [], "ide-folder": ["dir:pi-claude-bridge"], "ide-nested": [],
    "ide-file": ["path:cart.ts"], "ide-multi": ["select_all"],
    "ide-rename": ["path:cart.ts", "file_actions", "file_name"],
    "ide-new-file": ["new_file", "file_name"], "ide-new-folder": ["new_folder", "file_name"],
    "ide-trash": ["path:cart.ts", "trash"], "ide-drop": ["drop"],
    "ide-batch": ["path:cart.ts", "toggle:README.md", "drop"],
    "ide-filter": [], "ide-no-results": [], "ide-pending": [],
    "ide-editor": [], "ide-tabs": [], "ide-markdown": [], "ide-source": [],
    "ide-outline": ["outline"], "ide-split": [], "ide-changes": [], "ide-offline": [],
    "ide-130": ["dir:pi-claude-bridge"], "ide-150": ["dir:pi-claude-bridge"],
}
MARKDOWN = "# Checkout redirects\n\nKeep guest carts across redirects.\n\n## Recovery\n\nRestore the saved session first.\n"
HARNESSES = ("pi", "claude", "codex", "agy", "copilot")
PAGES = {
    "appearance": "keyboard updates edit_ui",
    "inspector": "",
    "notifications": "",
    "browser": "",
    "harnesses": "templates crew skills overlays " + " ".join(HARNESSES),
    "instructions": "",
    "tools": "",
    "atlas": "learning",
    "jobs": "",
    "machines": "web",
    "safety": "confirmations agent_access mods",
}
TABS = {
    "dry-docks": "docks",
    "tools": "inventory",
    "jobs": "all_jobs",
    "job-sheet": "jobs",
    "inspector-job": "jobs",
    "project-jobs": "jobs",
    "project-settings": "project_settings",
    "project-tools": "tools",
    "ide": "files",
    "changes": "files",
    "loading": "files",
    "mods": "mods",
    "mods-detail": "mods",
    "services": "services",
    "services-log": "services",
}
FOCUS = {
    "new": "picker:new",
    "launch-flags": "picker:new_session_flags",
    "picker": "picker:new_session",
    "projects": "picker:projects",
    "chats": "picker:chats",
    "palette": "palette",
    "project-search": "project_search",
    "dry-dock-create": "dry_dock",
    "atlas": "atlas:chat",
    "atlas-inbox": "atlas:inbox",
    "atlas-memory": "atlas:memory",
    "ships-log": "atlas:log",
    "job-sheet": "jobs:new",
    "usage": "usage",
    "fleet": "fleet",
    "settings": "settings:claude_accounts",
    "account-rename": "settings:claude_accounts",
    "account-remove": "settings:claude_accounts",
    "notifications": "notifications",
    "setup": "setup",
    "edit-ui": "edit_ui",
    "tool-editor": "settings",
    "failed-edit": "settings",
}
DESKTOP = [
    *IDE,
    "desk-busy",
    "desk-quiet",
    "welcome",
    "first-run",
    "empty",
    "bridge-search",
    "bridge-filter",
    "bridge-empty",
    "offline",
    "handoff",
    "inspector-agent",
    "inspector-shell",
    "inspector-crew",
    "answer",
    "inspect-ui",
    "context-menu",
    "tab-menu",
    "update-bar",
    "large-text",
    *dict.fromkeys([*TABS, *FOCUS]),
]
for parent, children in PAGES.items():
    DESKTOP += ["settings-" + page for page in [parent, *children.split()]]
DESKTOP.append("settings-crew-detail")
DESKTOP.append("settings-skill-more")  # a skill's More rows in the Tool library
DESKTOP.append("settings-skill-bulk")  # the library's ⋯ box: bulk skill and Crew actions
DESKTOP.append("kit-gallery")  # Edit UI › Kit gallery: every kit helper (POLISH-V2.md)
PHONE = [
    "settings-crew-detail",
    "welcome",
    "pairing",
    "gate",
    "ide-empty", "ide-editor", "ide-tabs", "ide-markdown", "ide-source", "ide-changes", "ide-offline",
    "session",
    "peek",
    "expanded",
    "crew",
    "worker",
    "questions",
    "navigator",
    "dry-docks",
    "jobs",
    "tools",
    "session-tools",
    "handoff",
    "disconnected",
    "shell-detail",
    "keyboard",
    "settings",
    "account-rename",
    "account-remove",
    "usage",
    "project-settings",
    "settings-appearance",
    "settings-notifications",
    "settings-machines",
    "settings-harnesses",
    *("settings-" + h for h in HARNESSES),
    "settings-instructions",
    "settings-tools",
    "project-tools",
    "settings-overlays",
    "settings-skills",
    "settings-crew",
    "settings-templates",
    "settings-agent_access",
    "settings-skill-more",
    "settings-skill-bulk",
    "mods",
    "mods-detail",
    "services",
    "services-log",
]
KEY = {"ide-folder", "ide-tabs", "desk-busy", "settings", "picker", "inspector-agent", "session", "welcome", "first-run", "pairing", "gate", "navigator"}
TITLE = "Keep guest carts across checkout redirects"
CODE = """import type { Cart, Session } from './types';

// Preserve an existing cart when checkout redirects.
export function resumeCart(session: Session, guest: Cart) {
  const saved = session.cart;
  if (!saved || saved.items.length === 0) {
    return guest;
  }
  return saved;
}
"""
TRANSCRIPT = """pi · Harbor / checkout                        Working

› Keep guest carts across checkout redirects

  I found a reset when the customer returns to the cart.
  Signed-in orders already restore the saved session.

  Updated cart.ts · 4 additions, 1 deletion

  $ npm test -- checkout
  ✓ guest cart survives a redirect
  ✓ signed-in customer keeps the saved cart

  2 tests passed in 93 ms

  Checking the mobile flow next…"""


def views(prefix):
    text = next(Path("src/uilua").glob(prefix + "*test.odin")).read_text()
    block = text.split("[?][2]string {", 1)[1].split("\n}", 1)[0]
    return {
        key: json.loads("".join(re.findall("`([^`]+)`", value)))
        for key, value in re.findall(r'\{"(\w+)", (`[^`]+`(?:\s*\+\s*`[^`]+`)*)\}', block)
    }


def constant(name):
    src = next(Path("src/uilua").glob(name[:3].lower() + "*test.odin")).read_text()
    return json.loads(src.split(name + " :: `")[1].split("`")[0])


def registry():
    source = Path("src/core/settings_registry.odin").read_text().split("SETTINGS := [?]Setting {")[1].split("\n}")[0]
    commands = Path("src/core/command_table.odin").read_text()
    local_only = set(re.findall(r'\{type = "(\w+)"[^\n]*who = \.User_Here', commands))
    rows = []
    for line in source.splitlines():
        if not line.strip().startswith("{id = "):
            continue
        row = {k: string or enum.lower() for k, string, enum in re.findall(r'(\w+) = (?:"([^"]*)"|\.(\w+))', line)}
        row["choices"] = [{"action": a, "name": n} for a, n in re.findall(r'\{"([^"]+)", "([^"]+)"\}', line)]
        row.update(value={"switch": row["id"] not in ("remote_machines", "memory_cross_project", "prompt_recall_enabled"), "stepper": 14}.get(row["kind"], ""), badge="", this_mac_only=row.get("command") in local_only)
        rows.append(row)
    return rows


def base():
    v, parity = views("w09"), views("w15_parity")
    del v["client"]  # each host supplies its own profile
    v.update(
        atlas=constant("W11_ATLAS"),
        jobs=constant("W11_JOBS"),
        tools=constant("W10_TOOLS"),
        window={"boot": "harbor"},
        files=parity["files"],
        settings=parity["settings"],
    )
    v["atlas"]["tab"] = 3  # reuse the live fixture terminal
    v["agents"]["access"] = constant("W10_AGENTS")["access"]
    v["tools"]["project"]["label"] = "Harbor"
    # job owners come from the shared "workspaces" view since v0.26.1 (ca6a0c1e)
    v["jobs"]["items"][0]["folder"] = "/Workspace/Harbor"
    for card, title in zip(
        v["atlas"]["inbox"]["items"],
        ("Use the Warm look", "Show the Inspector by default", "Reduce motion while reviewing"),
    ):
        card["summary"] = title
    ws = v["workspaces"]
    ws.update(host="Studio", machines_enabled=True, machines=parity["settings"]["machines"]["items"])
    ws["machines"][0].update(name="Workshop", os="linux")
    ws["machines"][1].update(name="Field laptop", os="macos")
    ws["items"] = [
        {
            "id": i,
            "name": name,
            "label": name,
            "machine": no,
            "group": "chats" if i == 8 else "projects",
            "cwd": "/Workspace/" + name,
        }
        for i, name, no in [
            (1, "Harbor", 0),
            (2, "Coastal forecast and tide station archive", 0),
            (3, "Lantern", 0),
            (4, "Harbor", 2),
            (5, "Lantern", 3),
            (8, "Chats", 0),
        ]
    ]
    ws["docks"][0].update(name="Mobile checkout review", project=0)
    ws["docks"].append(dict(ws["docks"][0], id="dock2", name="Spring release validation"))
    topics = [
        "Repair checkout form validation",
        "Review keyboard navigation",
        "Compare export formats",
        "Restore customer preferences",
        "Resolve an intermittent snapshot failure on small screens",
        "Verify the nightly report",
        "Refresh migration guide",
    ]
    sessions = [
        {
            "id": 5,
            "title": TITLE,
            "machine": 0,
            "project": 1,
            "working": True,
            "active_tab": 3,
            "pinned": True,
            "shown_at": 900,
        }
    ]
    for i in range(35):
        pr = ws["items"][i % 5]
        sessions.append(
            {
                "id": 20 + i,
                "title": topics[i // 5],
                "project": pr["id"],
                "machine": pr["machine"],
                "shown_at": 800 - i,
                "waiting": i in (0, 12),
                "error": i == 2,
                "working": i in (3, 6, 11),
                "question": i == 6,
                "unseen": i == 1,
                "pinned": i == 1,
            }
        )
    sessions.append({"id": 60, "title": "Plan an offsite", "project": 8, "machine": 0, "shown_at": 50})
    v["sessions"].update(open=sessions, history=sessions[1:4], chat_history=[sessions[-1]])
    v["status"].update(active_tab=3, host_name="Studio", session_project=1, right_open=True, right_width=320)
    v["attention"].update(confirmations=[], session_keys=[5, 20, 21], unseen=1)
    v["notifications"]["web"]["viewer"] = ""
    v["notifications"]["items"][0].update(place="Harbor", title="Mobile checkout tests passed", session=5)
    tabs = v["tabs"]["items"]
    tabs[0].update(id=3, status="running")
    tabs[1].update(id=6, title="npm test", status="running")
    tabs[2].update(title="Reviewer", status="running")
    tabs[3].update(title="Researcher", status="running")
    tabs[10].update(id=10)
    tabs[6].update(id=7, title="cart.ts")
    v["tabs"].update(
        items=[tabs[i] for i in (0, 1, 2, 3, 6, 10)],
        main_tab=3,
        job_count=3,
        session_title=TITLE,
        branch="fix/checkout-redirect-restore-guest-session-on-return",
    )
    v["docs"]["items"] = [dict(v["docs"]["items"][0], tab=7, title="cart.ts", name="cart.ts")]
    a, reviewer, researcher = v["agents"]["items"]
    a.update(tab=3, model="Sonnet")
    reviewer.update(model="Opus")
    researcher.update(session=5, tab=13, kind="claude", harness="codex", model="GPT", waiting=False, state="working")
    a["action_items"][0].update(
        title="Which checkout path should ship?",
        context="Both paths pass. Choose a default.",
        fallback="Keep both paths available.",
        options=[{"label": name} for name in ["Guest checkout", "Sign in first"]],
    )
    # Crew and shells as pi's panels extension sends them (rows.ts, subagent-cards.ts) after the
    # core's view projection: chips are labels in pi's order (model, thinking, context, tool, nested).
    def act(id, label, asks=False, prompt=""):
        return {"id": id, "label": label, "asks": asks, "prompt": prompt}

    stop = act("stop", "Stop", True)
    crew = a["panels"][0]
    crew["rows"] = [
        dict(crew["rows"][0], id=id, text=text, title=title, subtitle=task, badge=badge, tone=tone, indent=indent, chips=chips, actions=actions,
             head=not id)
        for id, text, title, task, badge, tone, indent, chips, actions in [
            ("", "Subagents · 3 running", "", "", "", "normal", 0, [], []),
            ("w0", "! researcher 6m12s · contact_supervisor — Trace the redirect", "researcher",
             "Trace where the guest cart is lost during the sign-in redirect and report the exact call site",
             "Waiting on supervisor", "warning", 0, ["gpt-5", "medium", "164k/200k"],
             [act("reply", "Reply to supervisor…", prompt="Reply to supervisor…"), stop]),
            ("w1", "● reviewer 2m14s · read — Verify mobile coverage", "reviewer", "Verify mobile coverage for the checkout flow",
             "Running", "accent", 0, ["claude-sonnet-4-5", "high", "84k/200k", "read"],
             [act("steer", "Steer…", prompt="Steer subagent…"), act("open-diff", "Open Diff"), stop]),
            ("g2", "● chain · 3 agents 4m40s", "chain · 3 agents", "", "Running", "accent", 0, ["1 active"],
             [act("toggle-group", "Collapse"), act("stop-run", "Stop run", True)]),
            ("g2:0", "  ✓ scout 1m02s — Map the checkout modules", "scout", "Map the checkout modules", "Done", "success", 1,
             ["claude-haiku-4-5", "low", "22k/200k"], [act("stop-run", "Stop run", True)]),
            ("g2:1", "  ● planner 3m38s · edit — Plan the cart restore", "planner", "Plan the cart restore", "Running", "accent", 1,
             ["claude-opus-4-1", "xhigh", "191k/200k", "edit"], [act("stop-run", "Stop run", True)]),
            ("g2:2", "  … worker — Apply the plan", "worker", "Apply the plan", "Queued", "muted", 1, [], [act("stop-run", "Stop run", True)]),
            ("w3", "✗ builder 48s failed — Missing checkout fixture", "builder", "Build the checkout fixture", "Failed", "error", 0,
             ["claude-sonnet-4-5", "48k/200k"], [act("rerun", "Re-run", True)]),
            ("w4", "✓ writer 1m30s — Draft the release note", "writer", "Draft the release note", "Done", "success", 0,
             ["claude-haiku-4-5", "12k tok"], []),
        ]
    ]
    # the reviewer's details (docs/PROTOCOL.md §5): its whole task, latest output, tokens and cost
    crew["rows"][2].update(
        clickable=True, cost="$0.42", started_at="14:05", skills=["deckhand", "tdd"],
        tokens_in=120_000, tokens_out=9_400, tokens_cache=305_000, context_tokens=84_000, context_limit=200_000, thinking="high",
        task="Verify mobile coverage for the checkout flow.\n\n"
        "Open the cart, shipping and payment steps at 375, 390 and 428 points wide in both themes. For each step, "
        "check that the primary action stays above the keyboard, that error messages wrap instead of truncating, and "
        "that the order summary collapses into its disclosure without losing the total.\n\n"
        "Then run the mobile suite (npm test -- --project mobile) and compare its screenshots with the baseline in "
        "tests/visual/checkout. Report each difference with the step, the width and a short reason; do not change "
        "any code.\n\n"
        "If a test is flaky, run it three times and say how often it failed.",
        output="✓ cart: 375, 390, 428 (dark, light)\n✓ shipping: 375, 390, 428 (dark, light)\n"
        "✗ payment at 375 dark: the Pay button sits under the keyboard\n"
        "  tests/visual/checkout/payment-375-dark.png differs by 2.4%\n"
        "• running npm test -- --project mobile (14/22)")
    crew["rows"][1].update(clickable=True, cost="$0.18", started_at="14:01")
    shells = a["panels"][2]
    shells["rows"] = [dict(shells["rows"][0], id="", text="Shells", head=True, badge="", tone="normal")]
    for id, status, command, tone in [
        ("sh1", "4m12s", "npm run dev -- --port 5173 --host 127.0.0.1", "accent"),
        ("sh2", "38s · watching /error|fail/ · 2 matches", "npm test -- --watch src/checkout/cart.test.ts", "accent"),
        ("sh3", "exited, processes left in its group", "./scripts/seed-db.sh --fixtures cart --reset", "warning"),
    ]:
        shells["rows"] += [dict(shells["rows"][0], id=id, text=f"{id} {status}", head=False, tone=tone, clickable=True, task=command, cwd="/Users/sam/harbor/web"),
                           dict(shells["rows"][0], id=id, text=f"  {command}", head=False, tone="muted", clickable=True)]
    # its details (docs/PROTOCOL.md §5): start, exit code and the log's last lines
    shells["rows"][3].update(started_at="14:09", output="\n".join([
        " RUN  v3.2.4 /Users/sam/harbor/web", "", " ✓ src/checkout/cart.test.ts > restores the guest cart (12 ms)",
        " ✓ src/checkout/cart.test.ts > keeps the coupon after sign-in (8 ms)",
        " × src/checkout/cart.test.ts > merges a signed-in cart  (fail)", "   AssertionError: expected 3 items, got 2",
        "    at src/checkout/cart.test.ts:88:23", "", " Test Files  1 failed (1)", "      Tests  1 failed | 2 passed (3)",
        "", " Waiting for file changes..."]))
    shells["rows"][5].update(exit_code=0, started_at="13:52", output="Seeding cart fixtures… done (42 rows)")
    v["jobs"]["items"][0].update(
        name="Nightly checkout verification", owner="Harbor", model="Sonnet", last_headline="All tests passed"
    )
    v["jobs"]["items"][1].update(name="Weekly accessibility review", paused=True, owner_project=1, owner="Harbor")
    v["jobs"]["items"][2].update(name="Morning triage", schedule="daily 08:30")
    s = v["settings"]
    accounts = [
        "Default",
        "Studio",
        "Client previews",
        "Mobile review",
        "Internal tooling",
        "Support",
        "Research",
        "Documentation",
    ]
    s.update(
        items=registry(),
        subagent_profiles=[
            {
                "id": n.lower(),
                "name": n,
                "scope": "global",
                "model": model,
                "description": task,
                "path": f"/Workspace/crew/{n.lower()}.md",
            }
            for n, model, task in [
                ("Reviewer", "Opus", "Check the changed checkout flow against the release checklist."),
                ("Researcher", "Sonnet", "Trace user reports to a reproducible example."),
            ]
        ],
        harness_overlays=[
            {
                "id": "pi-minimum",
                "harness": "pi",
                "row_id": "pi",
                "scope": "global",
                "status": "pending",
                "content": {"min_version": "0.70.0"},
            }
        ],
        harnesses=[
            {
                "id": k,
                "name": n,
                "installed": bool(version),
                "flag_count": 2 if k == "pi" else 0,
                "instruction_mode": "append" if k == "pi" else "inherit",
                "global_tools": {"skills": 8, "subagents": 3, "prompts": 2},
                "project_tools": {"skills": 6, "subagents": 2, "prompts": 2},
                "update_available": k == "claude",
                "version": version,
                "accounts": accounts if k == "claude" else [],
                "chosen": "Studio" if k == "claude" else "",
            }
            for k, n, version in [
                ("pi", "pi", "0.70.0"),
                ("claude", "Claude Code", "2.1.0"),
                ("codex", "Codex", "0.91.2"),
                ("agy", "Antigravity", ""),
                ("copilot", "Copilot", "1.0.120"),
            ]
        ],
        codex_accounts=[dict(id="work", name="Work", is_default=True, can_remove=True)],
        agy_accounts=[dict(id="lab", name="Lab", is_default=True, can_remove=True)],
        claude_accounts=[
            {"id": str(i), "name": n, "method": "Subscription", "is_default": i == 1, "can_remove": i != 1}
            for i, n in enumerate(accounts)
        ],
        skills=[
            {
                "id": "review",
                "name": "review",
                "description": "Check checkout changes and test coverage.",
                "source": "deckhand",
                "version": 3,
                "path": "/Workspace/skills/review/SKILL.md",
                "enabled": True,
                "trusted": True,
            }
        ],
        web={"enabled": True, "listening": True, "devices": [{"id": "d1", "name": "Studio phone", "linked": True}]},
        safety=v["atlas"]["safety"],
    )
    v["window"]["setup"] = {
        "suggested": "/Workspace/Notes",
        "agents": [dict(h, kind="harness", harness=h["id"], detail=h["version"] or "Not installed", state="ok" if h["installed"] else "missing") for h in s["harnesses"]],
    }
    return v


BASE = base()


def mod(id, name, status, caps=(), pending=(), **kw):
    # hash: the shown version's (a waiting one's while one waits); approved_hash: the approved one's
    m = dict(id=id, name=name, version="1.0", description="", created_by="user", status=status, hold="none",
             hash=("c-" if pending else "h-") + id, approved_hash="h-" + id, has_previous=False,
             caps=list(caps), pending_caps=list(pending), errors=0, last_error="", archived=False,
             icon="file_package", open="details", open_label="Opens its details", claim="", use_count=0,
             last_used="", actions=[])
    m.update(kw)
    return m


# The Mods page's mods (deckhand.mods): one in every status, a page on this Mac, exec in amber.
MODS = {"enabled": True, "paused": False, "dial": "balanced", "error": "", "loading": False, "items": [
    mod("pr-dash", "PR Dashboard", "loaded", ["display", "network"], version="1.4", icon="clock",
        description="Open pull requests across your projects, on a page served on this Mac.",
        open="url:http://127.0.0.1:8787/prs", open_label="Opens 127.0.0.1:8787 in a browser tab", use_count=14, last_used="2h ago",
        actions=[{"id": "refresh", "title": "Refresh PRs"}]),
    mod("notes", "Sticky notes", "loaded", ["display"], version="0.3", icon="file_doc", use_count=3, last_used="1d ago",
        description="A panel of notes beside your sessions."),
    mod("runner", "Test runner", "pending_approval", ["display"], ["display", "exec"], version="2.0", created_by="agent",
        icon="file_shell", description="Runs the project's tests when you save a file.", open="action:run",
        open_label="Runs its action: Run tests", use_count=41, last_used="5m ago", has_previous=True),
    mod("fetch", "Git fetch all", "loaded", ["display", "exec"], icon="branch", open="action:fetch", open_label="Runs its action: Git fetch all projects",
        description="Fetches every project's remotes and lists what changed.", use_count=8, last_used="3d ago"),
    mod("theme", "Night shift", "disabled", ["display"], ["display", "network"], hold="disabled", icon="eye",
        description="Warmer colours after sunset: turned off, with a new version waiting."),
    mod("bad", "Badge counter", "disabled_blame", ["display"], hold="blamed", errors=3, last_error="init.lua:3: attempt to index a nil value",
        description="Counts open questions in the tab strip."),
    mod("drift", "Clipboard ring", "out_of_band", ["display", "read_state"], description="Keeps the last ten copied snippets."),
]}


# The Services page's services (deckhand.services): one in every status, a wildcard listener in amber,
# a changed file, a failed one with its note; the web's view cannot add, edit or delete (core's ui_view).
def svc(id, name, status, health="none", **kw):
    row = dict(id="u/" + id, name=name, description="", owner="user", status=status, health=health, ports=[], open="",
               pid=0, restarts=0, last_exit=dict(known=False, code=0, signal=0), changed=False, stopped_by_user=False,
               start="deckhand", restart="on_failure", wildcard=False, note="")
    row.update(kw)
    return row


def services(platform):
    mac = platform == "native"
    return {"keep_sessions": True, "max": 32, "may_run": True, "may_save": mac, "may_delete": mac, "items": [
        svc("docs", "Docs site", "running", "ok", ports=[8000], open="http://127.0.0.1:8000/", pid=4242, since="Dec 17, 09:12",
            description="The handbook, rebuilt on save."),
        svc("api", "Checkout API", "failed", ports=[8787], restarts=5, last_exit=dict(known=True, code=1, signal=0),
            note="keeps exiting: code 1 (Port 8787 is in use)", description="The guest cart service."),
        svc("preview", "Preview server", "unhealthy", "failing", ports=[5173], open="http://127.0.0.1:5173/", pid=4311,
            since="Dec 17, 10:40", restarts=1, wildcard=True, changed=True),
        svc("worker", "Queue worker", "backoff", restarts=2, last_exit=dict(known=True, code=0, signal=9), note="restarts in 8 s"),
        svc("tunnel", "SSH tunnel", "away", pid=5120, since="Dec 16, 18:03", note="the session holder is away"),
        svc("search", "Search index", "waiting", ports=[7700], restarts=1, note="its session holder stopped"),
        svc("storybook", "Storybook", "stopped", ports=[6006], stopped_by_user=True, start="manual", restart="never"),
    ]}


LOG = "".join(f"{l}\n" for l in ["— started pid 4242, spec 8a928bca3653…", "docs: serving on http://127.0.0.1:8000/",
                                  *(f"GET /guide/page-{i}.html 200 {3 + i % 7} ms" for i in range(40)), "rebuilt 214 pages in 1.8 s"])


def scenario(name, theme, mode, platform):
    if name == "kit-gallery":
        v, events = scenario("settings-edit_ui", theme, mode, platform)
        return v, events + ["kit_gallery"]
    v = json.loads(json.dumps(BASE))
    st, s, files = v["status"], v["settings"], v["files"]
    s["updates"]["offered"] = name == "update-bar"
    s.update(
        theme=theme,
        appearance=mode,
        looks=[
            {
                "id": t,
                "theme": "deckhand." + t,
                "name": "Study 06" if t == "study06" else t.title(),
                "action": "look_" + t,
                "current": t == theme,
            }
            for t in THEMES
        ],
    )
    for row in s["items"]:
        row["value"] = {"appearance": mode, "look": theme, "text_size": "default"}.get(row["id"], row["value"])
    tab = TABS.get(name, "sessions")
    st["left_tab"] = files["left_tab"] = tab
    s["can_manage_tools"] = platform == "native"
    if platform == "native":
        v["window"].update(default_flags={"pi": "--model anthropic/sonnet --thinking high"}, flag_defaults={"pi": dict(model="anthropic/sonnet", thinking="high")})
        v["window"]["setup"]["agents"][3]["offer"] = "Install agy…"
        s["codex_accounts"][0]["sign_in"] = "signed_out"
        s["agy_accounts"][0].update(method="Google account", sign_in="yes")
    for h in s["harnesses"]:
        h["projects"] = []
        for w in v["workspaces"]["items"]:
            if w["machine"] or w["group"] == "chats":
                continue
            local = h["id"] == "claude" and w["id"] == 1
            account = {"claude": "Studio", "codex": "Work", "agy": "Lab"}.get(h["id"], "")
            project = dict(project_id=w["id"], name=w["label"], account="Client previews" if local else account,
                           account_source="project" if local else "global", model_source="global" if h["id"] == "pi" else "harness",
                           thinking_source="project" if local else "global" if h["id"] == "pi" else "harness",
                           flags_source="harness", flag_count=0)
            if platform == "native":
                project.update(model="anthropic/sonnet" if h["id"] == "pi" else "",
                               thinking="high" if local or h["id"] == "pi" else "", flags="")
            h["projects"].append(project)
    t = v["tools"]
    for h in HARNESSES:
        if not any(x["harness"] == h for x in t["instructions"]["plans"]):
            t["instructions"]["plans"].append(dict(harness=h, mode="inherit", layers=[]))
    t["project"].update(workspace="/Workspace/Harbor")
    t["instructions"]["project_files"] = [dict(name=n, path="/Workspace/Harbor/" + n) if platform == "native"
                                           else dict(name=n, handle="@abc/" + n) for n in ("AGENTS.md", "CLAUDE.md")]
    for tool in t["catalog"]["items"]:
        default = tool["global"]["on"]
        projects = []
        for w in v["workspaces"]["items"]:
            if w["machine"] or w["group"] == "chats":
                continue
            on = tool["here"]["on"] if w["id"] == 1 else default and (w["id"] != 2 or tool["id"] != "skill:review")
            projects.append(dict(ws=w["id"], label=w["label"], on=on, set="inherit" if on == default else "on" if on else "off", why=""))
        tool["assign"] = dict(all=default, on=sum(r["on"] for r in projects), of=len(projects), projects=projects)
    # Keep the work strip and Inspector on the fixture's session, not the live scene's.
    v["desk"] = v["navigation"] = st
    if name in ("mods", "mods-detail", "settings-mods"):
        v["atlas"]["mods"] = json.loads(json.dumps(MODS))
    if name in ("services", "services-log"):
        v["services"] = services(platform)
    if name == "services-log":
        st["page_detail"] = {"page": "services", "id": "u/docs"}
        reply = {"seq": 30, "command": "service_logs", "ok": True, "error": "",
                 "data": {"id": "u/docs", "text": LOG, "from": 0, "next": len(LOG.encode()), "size": len(LOG.encode()), "reset": False}}
        if platform == "native":  # logs are Mac-only: a browser or a phone gets no service_log view
            v["service_log"] = reply
    if name == "mods-detail":
        st["page_detail"] = {"page": "mods", "id": "runner"}
    focus, _, target = FOCUS.get(name, "").partition(":")
    st["focus_widget"] = focus
    if target:
        st["focus_target"] = target
    events = []
    if name == "job-sheet" and platform == "native":
        # A focused run can unmount Jobs between themes without clearing the
        # consumed focus request. Open a fresh form with the real button.
        st.pop("focus_target", None)
        events.append("deckhand.job_sheet/new")
    if name.startswith("settings-") or name == "tool-editor" or (name == "failed-edit" and platform == "native"):
        st["focus_widget"] = "settings"
        section = name.removeprefix("settings-") if name.startswith("settings-") else "skills"
        if section in ("skill-more", "skill-bulk"):
            section = "skills"
        if section == "crew-detail":
            section = "crew"
            s["subagent_profiles"][0].update(
                path="/Workspace/Notes/Engineering/Projects/Harbor/Shared-Deckhand-Settings/Tool-Library/Team-profiles/Crew/checkout-rollout/perf-auditor-clone.md",
                projects=["/Workspace/Engineering/Projects/Harbor/checkout/desktop/Internationalization/checkout-service"],
            )
        parent = next((p for p, c in PAGES.items() if section in c.split()), section)
        if section in ("skills", "crew"):
            events.append("section:tools")
            if platform == "phone":
                events.append("kind-menu")
            events.append("kind:skills" if section == "skills" else "kind:subagents")
        else:
            events.append("section:" + parent)
        if name == "settings-crew-detail":
            events.append("tool:subagent:reviewer")
        if name == "settings-skill-more":
            events += ["tool:skill:review", "actions/more"]
        if name == "settings-skill-bulk":
            events.append("head/bulk")
        if section != parent and section not in ("skills", "crew"):
            events.append("sub:" + section)
        if name in ("tool-editor", "failed-edit"):
            events.extend(["tool:skill:review", "actions/edit"])
            skill = dict(
                s["skills"][0],
                text="Check changed screens at narrow widths.\nReport any clipped controls with a screenshot.",
            )
            v["window"]["last_result"] = {
                "command": "skill_list",
                "seq": 10 if name == "tool-editor" else 11,
                "ok": name == "tool-editor",
                "error": "Could not open review: file changed on disk. Reload the skill and try again.",
                "data": {"edit": skill} if name == "tool-editor" else {},
            }
    active = {"inspector-shell": 6, "desk-quiet": 6, "ide": 7, "changes": 10, "loading": 10}.get(name, 3)
    kind = {3: "pi", 6: "shell", 7: "editor", 10: "changes"}[active]
    st["active_tab"] = active
    v["sessions"]["open"][0]["active_tab"] = active
    v["panes"] = {
        "sessions": [
            {
                "session": 5,
                "focused": 1,
                "active": active,
                "active_kind": kind,
                "panes": [{"id": 1, "slot": 0, "active": active, "kind": kind}],
            }
        ]
    }
    for t in v["tabs"]["items"]:
        t["pane"] = 1
    if name in ("empty", "first-run", "welcome"):
        v.update(
            sessions={"open": []},
            tabs={"items": []},
            agents={"items": []},
            panes={},
            usage={},
            attention={},
            notifications={},
        )
        st.update(current_session=0, session_count=0, active_tab=0, session_project=0)
        if name != "welcome":
            v["workspaces"] = {"items": [], "host": "Studio"}
        if name == "first-run" and platform == "native":
            st["focus_widget"] = "setup"
    if name == "desk-quiet":
        v["sessions"]["open"] = [dict(v["sessions"]["open"][0], working=False, pinned=False)]
        v["tabs"]["items"] = [dict(v["tabs"]["items"][1], title="sh")]
        v["tabs"]["main_tab"] = 6
        v.update(agents={"items": []}, usage={}, attention={}, notifications={})
    if name.startswith("bridge-") or name == "offline":
        v["sessions"].update(
            filter={"bridge-search": "checkout", "bridge-empty": "unmatched", "offline": "archive"}.get(name, ""),
            only_running=name == "bridge-filter",
        )
    if name == "bridge-empty":
        for item in v["sessions"]["open"]:
            item.update(waiting=False, error=False, question=False, unseen=False)
        v["attention"] = {}
    if name == "handoff" and platform == "native":
        v["notifications"]["web"]["viewer"] = "Studio phone"
    if name == "offline":
        # mirror_merge keeps last-seen tabs in one pane, not the remote agent's panels or action items.
        project, session, tab = [(3 << 40) | i for i in (5, 24, 3)]
        title = "Verify archive integrity"
        st.update(machine=3, current_session=session, session_project=project, active_tab=tab)
        v["workspaces"].update(selected=project, items=[dict(v["workspaces"]["items"][4], id=project)],
                               allowed={"machine_connect": platform == "native"})
        v["sessions"].update(current=session, open=[dict(id=session, title=title, project=project, machine=3, working=True, active_tab=tab)])
        v["tabs"] = dict(main_tab=tab, session_title=title, items=[dict(id=tab, title="pi", session=session, pane=session,
                            machine=3, kind="pi", harness="pi", status="running", agent="working")])
        v["panes"]["sessions"] = [dict(session=session, focused=session, active=tab, active_kind="pi",
                                       panes=[dict(id=session, slot=0, active=tab, kind="pi")])]
        v["agents"]["items"] = [dict(tab=tab, session=session, kind="pi", harness="pi", status="running", state="working")]
        v.update(attention={}, tools={}, notifications={}, docs={})
    # Below wide the user opens the Inspector as a sheet, not a saved rail.
    if name in ("inspector-agent", "inspector-shell", "inspector-crew", "answer"):
        st["focus_widget"] = "inspector"
    if name == "inspector-crew":
        events.append("view_all")
    if name == "inspector-job":
        st["right_width"] = 420
    if name == "inspector-agent":
        st["right_width"] = 480
    if name in ("account-rename", "account-remove"):
        events.extend(["more:claude:0", name.removeprefix("account-") + ":claude:0"])
    if name == "settings-notifications":
        s["notifications"] = [dict(kind=kind, bell=True, os="always", sound="pop") for kind in ("waiting", "finished", "errors", "jobs")]
        s.setdefault("choices", {}).update(os=["always", "never"], sound=["none", "pop"])
    if name == "settings-keyboard" and platform == "native":
        v["window"]["menus"] = [
            {
                "title": "View",
                "items": [
                    {"title": "Quick switch", "keys": "⌘K"},
                    {"title": "Inspect UI", "keys": "⌥⌘U"},
                    {"title": "Find in project", "keys": "⇧⌘F"},
                ],
            }
        ]
    if name == "project-search":
        if platform == "web":
            events.append("query")
        files["search_results"] = [
            {"path": "cart.ts", "line": 4, "text": "export function resumeCart(session: Session, guest: Cart) {"}
        ]
    if name == "failed-edit" and platform == "web":
        st["focus_widget"] = ""
        st["left_tab"] = files["left_tab"] = "files"
        st["active_tab"] = 7
    if name in ("picker", "launch-flags"):
        events.append("harness:claude")
    if name == "context-menu":
        events.append("more")
    if name == "tab-menu":
        events.append("tab:6")
    if name == "answer":
        if platform == "web":
            events.append("answer")
        st["allowed"]["action_item_answer"] = True  # explicitly authorized example; not the normal web policy
        v["window"]["request"] = {"id": "answer_action_item", "target": 5, "tab": 3, "serial": 1}
    if name == "questions":
        events += ["expand", "expand"]
    if name in ("changes", "loading", "ide-changes"):
        v["docs"]["items"].append({"tab": 10, "session": 5, "title": "Changes", "name": "Changes", "kind": "changes"})
        files["changes"] = {
            "selected": 10,
            "loading": name == "loading",
            "branch": v["tabs"]["branch"],
            "files": [
                {
                    "path": "cart.ts",
                    "selected": True,
                    "status": "M",
                    "unstaged": True,
                    "additions": 1,
                    "deletions": 1,
                    "diff_loading": name == "loading",
                    "diff": "" if name == "loading" else "@@ -6 +6 @@\n-    return saved;\n+    return guest;",
                }
            ],
        }
    root = "@cab1" if platform != "native" else "/Workspace/Harbor"
    files.update(
        root=root,
        entries=[
            {"path": root + "/" + x, "name": x, "rel": x, "dir": "." not in x}
            for x in ["assets", "src", "tests", "cart.ts", "README.md", "types.ts"]
        ],
    )
    if platform != "native":
        v["workspaces"].update(open_folder=False, allowed={"machine_add": False})
    if name in IDE:
        events = list(IDE[name])
        st["left_tab"] = files["left_tab"] = "files"
        files.update(entries=[], visible=[], page=0, show_ignored=True, terminal_here=True)
        rels = ["assets/", "pi-claude-bridge/", "src/", "cart.ts", "README.md", "types.ts"]
        if name == "ide-batch":
            rels = ["assets/", "cart.ts", "README.md"]
        if name == "ide-nested":
            prefix = "src/checkout/restore/"
            rels[3:3] = ["src/checkout/", prefix, prefix + "cross-device-session-reconciliation/",
                          prefix + "resume-guest-cart-after-identity-provider-redirect.test.ts"]
        if name in ("ide-empty", "ide-no-results"):
            rels = []
        if name in ("ide-filter", "ide-pending", "ide-no-results"):
            files.update(filter="missing" if not rels else "cart", filter_pending=name == "ide-pending")
            if name == "ide-filter":
                rels = ["cart.ts", "src/checkout/restore/resume-guest-cart-after-identity-provider-redirect.test.ts"]
        for item in rels:
            rel = item.rstrip("/")
            row = dict(name=rel.split("/")[-1], rel=rel, path=root + "/" + rel)
            if item.endswith("/"):
                row.update(dir=True, expanded=any(other != item and other.startswith(item) for other in rels))
            files["visible"].append(row)
        files["pages"] = int(bool(rels))
        if platform == "native":
            files["entries"] = files["visible"]
        kinds = {7: "editor", 10: "changes", 11: "markdown", 14: "editor"}
        titles = {7: "cart.ts", 10: "Changes", 11: "README.md", 14: "resume-guest-cart-after-identity-provider-redirect.test.ts"}
        ids = {"ide-file": [7], "ide-editor": [7], "ide-outline": [7], "ide-tabs": [7, 14, 11],
               "ide-split": [7, 11], "ide-markdown": [11], "ide-source": [11], "ide-changes": [10, 7],
               "ide-offline": [7]}.get(name, [])
        tabs = v["tabs"]["items"] = [t for t in v["tabs"]["items"] if t["kind"] not in kinds.values()]
        docs = v["docs"]["items"] = []
        ide = dict(active=ids[0] if ids else 0, focused=2, panes=[], layout=dict(pane=2))
        v["panes"]["sessions"][0]["ide"] = ide
        for i, tab_id in enumerate(ids):
            pane = 2 + i if name == "ide-split" else 2
            common = dict(session=5, title=titles[tab_id], kind=kinds[tab_id], preview=tab_id == 7 and len(ids) == 1)
            tabs.append(dict(common, id=tab_id, pane=pane, set="ide", source=name == "ide-source"))
            docs.append(dict(common, tab=tab_id, name=titles[tab_id], doc=tab_id + 1))
            if not i or pane == 3:
                ide["panes"].append(dict(id=pane, slot=i, active=tab_id, kind=kinds[tab_id]))
        if name == "ide-split":
            ide["layout"] = dict(split=4, dir="right", per_100k=50000, a=dict(pane=2), b=dict(pane=3))
        if ids:
            st["active_tab"] = ids[0]
        if name in ("ide-outline", "ide-editor", "ide-tabs", "ide-file"):
            files["outline_symbols"] = [dict(name="resumeCart", line=4, end_line=9, kind="function", depth=0)]
        if name == "ide-source" and platform != "native":
            events.append("source")
        if name in ("ide-empty", "ide-folder", "ide-130", "ide-150"):
            v.update(sessions={"open": []}, panes={}, agents={}, attention={}, notifications={})
            st.update(current_session=0, session_count=0, active_tab=0, session_project=0)
            v["tabs"] = {"items": [], "project_sessions": 0}
    return v, events
