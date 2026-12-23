"""Every store the plan's §4.2 and §4.3 name, where the fixture has it, and how v1 proved it reads it.
And the names v1 uses that no line of those tables has.
"""

SHOWN = "shown"  # v1 said it back: `make.py --check` compares its answer with what the fixture was made from
KEPT = "kept"  # v1 changed something else in it, and everything that was there is still in what it wrote
LEFT = "left"  # v1 can't be asked about it from outside: the file is the same after v1 has run on it
SOURCE = "source"  # not seen at work: from v1's source

# §4.3: what the plan calls it -> (where it is, how v1 proved it, and what exactly)
IMPORTED = {
    "workspace.json": (["data/workspace.json"], SHOWN, "projects, names, pins, sessions with tabs and panes, history, accounts, settings"),
    "workspace-ids.json": (["data/workspace-ids.json"], KEPT, "a new dock gets the next number, the old ones stay"),
    "project-harnesses.json": (["data/project-harnesses.json"], SHOWN, "the choices of two projects; then kept"),
    "harness-overlays.json": (["data/harness-overlays.json"], SHOWN, "the overlay; then kept"),
    "tool-catalog.json": (["data/tool-catalog.json"], SHOWN, "on in one project, off in the other; then kept"),
    "setup-templates.json": (["data/setup-templates.json"], SHOWN, "the template and its link; then kept"),
    "instruction-plans/evidence.json": (["data/instruction-plans/evidence.json"], SHOWN, "applied, applied, changed on disk, failed"),
    "dry_docks.json": (["data/dry_docks.json"], SHOWN, "the dock and the recipe; then kept"),
    "machines.json": (["data/machines.json"], SHOWN, "numbers and names; then kept"),
    "antigravity/accounts.json": (["data/antigravity/accounts.json"], SHOWN, "the three accounts; then kept"),
    "accounts.json": (["data/antigravity/accounts.json"], SHOWN, ""),
    "memory-timelines.db": (["data/memory-timelines.db"], SHOWN, "entries, waiting blocks and the next one's revision per scope; every row is the same afterwards"),
    "memory-index.db": (["data/memory-index.db"], SHOWN, "a stale cache: v1 builds it again and finds the note searched for"),
    "jobs/<id>/state.json": (["data/jobs/*/state.json"], SHOWN, "due, paused and why, failures, needs you; the rest of the fields: kept when v1 saves the job"),
    "recovery/*.djr": (["data/recovery/*.djr"], SHOWN, "the three files' text, and whether the file on disk moved on"),
    "services.json": (["data/services.json"], SHOWN, "stopped or not, restarts; then kept, the one v1 can't run too"),
    "mod-state.json": (["data/mod-state.json"], SHOWN, "held, approved, or waiting for approval; then kept"),
    "<data dir>/mods/": (["data/mods/*/mod.toml", "data/mods/*/worker/main.js"], SHOWN, "the three mods"),
    "<data dir>/mods/<id>/": (["data/mods/*/mod.toml"], SHOWN, ""),
    "skill-asset-manifests.json": (["data/skill-asset-manifests.json"], SHOWN, "the skill's extra files are trusted; then kept"),
    "ledger.json": (["data/ledger.json"], SHOWN, "the entries, and ledger_check finds every file as recorded; then kept"),
    "ledger-backups/": (["data/ledger-backups/*.bak"], SHOWN, "through ledger_check"),
    "adoption-backups/": (["data/adoption-backups/*/manifest.json", "data/adoption-backups/*/payload/**"], SHOWN, "both adoptions"),
    "metrics/skill-usage.jsonl": (["data/metrics/skill-usage.jsonl"], KEPT, "v1 adds a line to it"),
    "metrics/skill-stats.json": (["data/metrics/skill-stats.json"], SHOWN, "each skill's uses; then kept"),
    "metrics/*-proposals.json": (["data/metrics/pending-proposals.json", "data/metrics/rejected-proposals.json"], SHOWN, "the ones v1 still acts on; then kept, the retired kinds too"),
    "metrics/codex-skill-seen.txt": (["data/metrics/codex-skill-seen.txt"], SHOWN, "the session in it isn't counted again; without the file it is (variant skills-seen-gone)"),
    "metrics/{curator-job-seeded,curator-job-retired,nap-drainer-job-seeded}": (
        ["data/metrics/curator-job-seeded", "data/metrics/curator-job-retired", "data/metrics/nap-drainer-job-seeded"], SOURCE,
        "v1 doesn't look at them in test mode (jobs_first_check, src/core/jobs.odin: autotest_active)"),
    # not imported
    "tokens.json": (["data/tokens.json"], LEFT, "MAC'd with a session holder's key, which no fixture can have: v1 drops it whole"),
    "handover*": (["data/handover.json", "data/handover/*.snap"], SHOWN, "the same: v1 says `bad MAC`"),
    "handover.json": (["data/handover.json"], SHOWN, ""),
    "window-floor": (["data/window-floor"], SHOWN, "v1 turns away a window older than it says (variant later-window)"),
    "update.json": (["data/update.json"], SHOWN, "checks off, the version skipped"),
    "grants.json": (["data/grants.json"], SHOWN, "the grant; then kept"),
    "web-devices.json": (["data/web-devices.json"], SHOWN, "the paired browser"),
    "web_push_*": (["data/web_push_subscriptions.json", "data/web_push_vapid.json"], LEFT, "read only while web access is on, and it needs the network"),
    "usage-salt": (["data/usage-salt"], LEFT, "used only when Codex's real sign-in is read"),
    "*.tsv": (["data/session-titles.tsv", "data/codex-sessions.tsv"], KEPT, "their rows are in what v1 writes"),
    "claude-hints.json": (["data/claude-hints.json"], LEFT, "read for a Claude tab's bar, in the window"),
    "memory-metrics.jsonl": (["data/memory-metrics.jsonl"], KEPT, "v1 adds lines to it"),
    "Antigravity's seen and model caches": (["data/antigravity/agy-seen.json", "data/antigravity/agy-models.json", "data/antigravity/agy-model-lists.json"], SHOWN, "agy-models.json: the account's count of models. The two others: left"),
    "background-core-noticed": (["data/background-core-noticed"], LEFT, "the window's, not the core's"),
}

# §4.2: content used in place (the plan's name for the row -> where it is)
IN_PLACE = {
    "Pi sessions": ["home/.pi/agent/sessions/*/*.jsonl"],
    "Atlas's (Home) sessions": ["data/home/*.jsonl"],
    "Claude Code": ["home/.claude/projects/*/*.jsonl", "home/.claude-work/projects/*/*.jsonl"],
    "Codex": ["home/.codex-work/sessions/*/*/*/rollout-*.jsonl"],
    "Antigravity": ["home/.gemini/antigravity-cli/conversations/*", "home/.gemini/antigravity-cli/conversation_summaries.db", "data/antigravity/profiles/*/antigravity-cli/conversations/*"],
    "Copilot": ["home/.copilot/session-state/*/events.jsonl"],
    "Memory notes": [f"home/deckhand/memory/{f}" for f in ("USER.md", "recall/*.md", "ARCHIVE.md", "FORGOTTEN.md", "MEMORY.md", "daily/*.md", ".history/*")],
    "Skills, instructions, subagents, Atlas's prompt, chats": ["home/deckhand/skills/*/SKILL.md", "home/deckhand/instructions/*.md", "home/deckhand/instructions/agents/*.md", "home/deckhand/atlas/*.md",
                                                               "home/deckhand/chats/*", "data/atlas/ATLAS.md"],
    "Managed instruction files": ["data/instruction-plans/*/*.md"],
    "Job notes and runs": ["home/elsewhere/jobs/*.md", "data/jobs/*/runs/*/meta.json", "data/jobs/*/sessions/*", "data/jobs/*/steps/*", "data/jobs/*/script.last"],
    "Dry Dock folders": ["data/docks/*/*/*"],
    "Service specs, UI customisations": ["data/services/*/service.toml", "data/services/*/logs/current.log", "data/ui/**"],
}

# Names v1's core uses in the data folder that no line of §4.2 or §4.3 has. Reported, not decided here.
UNNAMED = {
    "core.lock": "in §4.4 and §4.5 only", "instance.lock": "in §4.4 and §4.5 only", ".install.lock": "in core/, while a version is installed",
    "commands.log": "every command, with its caller", "core.log": "", "holder.log": "", "core.refused": "why a core didn't start", "window.token": "in the runtime folder",
    "approval.key": "in jobs/: v1 removes it at its start", "scheduler.log": "in jobs/: the jobs' log", "run.lock": "in jobs/<id>/ and services/<id>/: §4.5 only",
    "machines-reachable.grant": "", "job.plist": "a login item's, while it is made",
    "overrides.json": "in <main folder>/instructions/: whether each harness inherits, appends or replaces. The user's choice, so it matters", "asset-manifest.json": "in an adoption's backup",
}
UNNAMED_FOLDERS = {
    "browser/": "tabs' cookies, sign-ins and site data (the window's)", "comments/": "pictures of comments", "apps/, shots/": "pictures of app tabs", "grant-bases/": "what a grant's undo goes back to",
    "harness-skills/": "made again from the skills and subagents", "machine-install/": "downloads", "updates/": "downloads", "mod-execs/": "a mod's programs", "pi-handoff/": "a conversation on its way to another machine",
    "atlas/GUIDE.md": "Atlas's copy of the guide, written at each start", "antigravity/accounts.json.lock": "named as a rule, not as a store",
}

# Names in v1's source that aren't stores in the data folder: other programs' files, parts of a package, examples.
OTHERS = set("""
.claude.json .credentials.json .mcp.json Info.plist acp_token.json apps.json auth.json cargo.lock cargo.toml cmakelists.txt composer.json composer.lock config.json config.toml credentials.json
deno.json deno.lock extensions.json file.txt flake.lock gemfile.lock google_accounts.json hooks.json index.lock keybindings.json lsp-config.json managed-mcp.json managed-settings.json marketplace.json
master.key mcp-auth.json mcp-config.json mcp.json mix.lock models-store.json models.json modes.json npm-shrinkwrap.json oauth.json oauth_creds.json package-lock.json package.json permissions-config.json
pipfile.lock plugin.json podfile.lock poetry.lock providers.json pyproject.toml release.json requirements.txt secrets.json session-store.db session.jsonl session_index.jsonl settings.json
settings.local.json skills.json tmp.txt uv.lock yarn.lock core.sock successor.sock holder-xxxxxxxx.sock
""".split())
# Files inside a store that has a line.
INSIDE = {"manifest.json": "adoption-backups/", "mod.toml": "<data dir>/mods/", "service.toml": "services/", "current.log": "services/*/logs", "state.json": "jobs/<id>/state.json", "meta.json": "jobs/<id>/runs",
          "events.jsonl": "jobs/<id>/runs", "stderr.log": "jobs/<id>/runs", "handoff.json": "jobs/<id>/runs", "script.out": "jobs/<id>/runs", "script.err": "jobs/<id>/runs", "script.last": "jobs/<id>/script.last",
          "evidence.json": "instruction-plans/evidence.json", "agy-seen.json": "Antigravity's caches", "agy-models.json": "Antigravity's caches"}
