# Native subagents (subagent_profiles.odin): the agent files the five harnesses read (~/.pi, ~/.agents,
# ~/.claude, ~/.gemini/config, ~/.copilot, ~/.codex and a project's own), found but never their
# docs or links; shadowing; adopting one into Deckhand (archived, converted from Codex's TOML),
# restoring it; adopting all, by scope; the drift lint.
fixture home
fixture notes
fixture dir proj
fixture dir proj-b
fixture project id=42 label=demo cwd=$HOME/proj
mask bak \d+-[0-9a-f]{12}\.bak
mask adopt adopt_[0-9a-f]{8}
files -data/*

# -- found: each harness's own folders; not ~/.gemini/agents, skills/, *.chain.md, docs or a link
fixture file user/.pi/agent/agents/reviewer.md "---\ndescription: Native pi reviewer\n---\nReview strictly.\n"
fixture file user/.pi/agent/agents/perf-audit.md "Audit performance.\nLine 2\n"
fixture file outside.md "Outside secret instructions\n"
fixture link user/.pi/agent/agents/link.md $HOME/outside.md
fixture file user/.pi/agent/agents/nested/changelog.md "# Changelog\n"
fixture file user/.agents/nested/helper.md "Nested helper.\n"
fixture file user/.agents/skills/skip-me/SKILL.md "Skill ignored.\n"
fixture file user/.agents/nested/pipe.chain.md "Chain ignored.\n"
fixture file user/.agents/deep/LICENSE.md "MIT\n"
fixture file user/.claude/agents/sec-scan.md "---\nname: sec-scan\ndescription: Claude security scanner\neffort: high\ndisallowedTools: Edit, Write\n---\nScan for SQLi.\n"
fixture file user/.claude/agents/sub/README.md "# Docs\n"
fixture file user/.gemini/config/agents/agy-scout.md "Scout via agy.\n"
fixture file user/.gemini/agents/ignored.md "Must be ignored.\n"
fixture file user/.copilot/agents/ops-bot.agent.md "Ops helper.\n"
fixture file user/.copilot/agents/docs/Contributing.md "# Contributing\n"
fixture file proj/.github/agents/repo-bot.agent.md "Repo copilot helper.\n"
fixture file user/.codex/agents/sec-scan.toml "name = \"sec-scan\"\ndescription = \"Codex security auditor\"\nmodel = \"gpt-5.4\"\nmodel_reasoning_effort = \"xhigh\"\nsandbox_mode = \"read-only\"\ndeveloper_instructions = \"\"\"\nAudit every input boundary.\nReport findings.\n\"\"\"\n"
fixture file proj/.claude/agents/db-migrator.md "Project A migrator.\n"
fixture file proj-b/.claude/agents/proj-b-agent.md "Project B agent.\n"
reply custom_files* -*.path profiles[1].shadowed_by*
> {"type":"subagent_profiles_get"}

# -- adopt Codex's TOML, archiving it: a Deckhand profile in YAML; restored: the TOML back, the copy gone
reply
> {"type":"subagent_adopt","source_path":"$HOME/user/.codex/agents/sec-scan.toml","slug":"codex-sec","archive_native":true}
show file notes/instructions/agents/codex-sec.md
> {"type":"adoption_restore","id":$last(adoption_id),"remove_deckhand_copy":true}

# -- adopt Claude's, keeping it: effort is thinking, disallowedTools excludeTools
> {"type":"subagent_adopt","source_path":"$HOME/user/.claude/agents/sec-scan.md","archive_native":false}
# Copilot's is copy-only; a path no harness reads is refused
> {"type":"subagent_adopt","source_path":"$HOME/user/.copilot/agents/ops-bot.agent.md","archive_native":true}
> {"type":"subagent_adopt","source_path":"/etc/hosts"}

# -- adopt all of one scope: the global ones (Copilot's copied), then project A's; never another
# project's (project B registered: its agent stays where it is), never over a role or one already
# there
fixture project id=2 label=proj-b cwd=$HOME/proj-b
reply adopted[*].slug adopted[*].archived skipped* *_count
> {"type":"subagents_adopt_all","scope":"global","archive_native":true}
> {"type":"subagents_adopt_all","scope":"project","project_cwd":"$HOME/proj","archive_native":true}

reply
# -- restoring when the project's agents folder became a link: the original back, nothing deleted
# through the link
fixture file proj-b/.claude/agents/sym-agent.md "Project agent.\n"
> {"type":"subagent_adopt","source_path":"$HOME/proj-b/.claude/agents/sym-agent.md","scope":"project","project_cwd":"$HOME/proj-b","archive_native":true}
fixture rm proj-b/.deckhand/agents
fixture file victim/sym-agent.md "DO NOT DELETE\n"
fixture link proj-b/.deckhand/agents $HOME/victim
> {"type":"adoption_restore","id":$last(adoption_id),"remove_deckhand_copy":true}

# -- Codex TOML: escapes decoded; quotes before the closing """; one never closed is not adopted
fixture file user/.codex/agents/uni.toml "name = \"uni-agent\"\ndescription = \"Caf\\u00E9 \\u2014 rocket \\U0001F680\"\ndeveloper_instructions = \"Check \\u00A71 and \\U0001F600.\"\n"
fixture file user/.codex/agents/q4.toml "name = \"q4\"\ndeveloper_instructions = \"\"\"\nHe said \"hello\"\"\"\"\n"
fixture file user/.codex/agents/q5.toml "name = \"q5\"\ndeveloper_instructions = \"\"\"\nTwo quotes: \"\"\"\"\"\n"
fixture file user/.codex/agents/broken-codex.toml "name = \"broken\"\ndeveloper_instructions = \"\"\"\nNever closed\n"
fixture file user/.codex/agents/broken2.toml "name = \"broken2\"\ndeveloper_instructions = '''\nNever closed either\n"
> {"type":"subagent_adopt","source_path":"$HOME/user/.codex/agents/uni.toml","archive_native":false}
> {"type":"subagent_adopt","source_path":"$HOME/user/.codex/agents/q4.toml","archive_native":false}
> {"type":"subagent_adopt","source_path":"$HOME/user/.codex/agents/q5.toml","archive_native":false}
> {"type":"subagent_adopt","source_path":"$HOME/user/.codex/agents/broken-codex.toml","archive_native":true}
> {"type":"subagent_adopt","source_path":"$HOME/user/.codex/agents/broken2.toml","archive_native":true}
