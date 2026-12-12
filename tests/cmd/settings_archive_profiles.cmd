# Archiving custom subagent profiles (subagent_profiles.odin): to <agents>/.archived/, which no scan,
# export, shadow check or lint reads; restored; purged for good; undone through the ledger.
fixture home
fixture notes
fixture dir proj
fixture project id=42 label=demo cwd=$HOME/proj
mask bak \d+-[0-9a-f]{12}\.bak
files -data/ledger.json -data/memory* -data/harness-skills/*

> {"type":"subagent_profile_create","slug":"api-reviewer","template":"security-auditor"}
> {"type":"subagent_profile_create","slug":"proj-bot","template":"test-writer","scope":"project","project_cwd":"$HOME/proj"}
# a native Claude agent of the same name: in Deckhand while the profile is active
fixture file user/.claude/agents/api-reviewer.md "---\nname: api-reviewer\ndescription: Native\n---\n\nNative body.\n"
reply custom_files[*].name custom_files[*].already_in_deckhand
> {"type":"subagent_profiles_get"}
show subagent_export claude
show subagent_export pi $HOME/proj

# -- refused: anyone else, a role (Reset to default instead), a bad slug, none there, a stale hash,
# restoring or purging what is not archived, an unregistered project
reply
each panel:7 mod:m:all ui:web ui:hub control > {"type":"subagent_profile_archive","role":"api-reviewer","archived":true}
each panel:7 mod:m:all ui:web ui:hub control > {"type":"subagent_profile_purge","role":"api-reviewer"}
> {"type":"subagent_profile_archive","role":"reviewer","archived":true}
> {"type":"subagent_profile_purge","role":"worker"}
> {"type":"subagent_profile_archive","role":"../x","archived":true}
> {"type":"subagent_profile_archive","role":"no-such","archived":true}
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":true,"expected_hash":"wronghash"}
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":false}
> {"type":"subagent_profile_purge","role":"api-reviewer"}
> {"type":"subagent_profile_archive","role":"proj-bot","scope":"project","project_cwd":"/nonexistent/unregistered","archived":true}

# -- archive both (the global one with its hash): moved, same bytes; listed as archived only;
# no export, shadow or lint reads them
reply profiles[4].hash
> {"type":"subagent_profiles_get"}
reply
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":true,"expected_hash":$last(profiles[4].hash)}
> {"type":"subagent_profile_archive","role":"proj-bot","scope":"project","project_cwd":"$HOME/proj","archived":true}
reply profiles.# archived[*].role archived[*].scope_kind archived[*].path archived[*].archived_ts archived[*].hash archived[*].mode archived[*].description custom_files[*].already_in_deckhand
> {"type":"subagent_profiles_get"}
show subagent_export claude
show subagent_export claude $HOME/proj
show subagent_export pi
show subagent_export pi $HOME/proj
show subagent_export codex
show subagent_export codex $HOME/proj
reply subagent_issues.#
> {"type":"rule_drift_lint"}

# -- an active one of the same slug: no second archive, no restore over it; get lists both
reply
> {"type":"subagent_profile_create","slug":"api-reviewer"}
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":true}
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":false}
reply profiles[*].role archived[*].role
> {"type":"subagent_profiles_get"}
reply
> {"type":"subagent_profile_delete","role":"api-reviewer"}

# -- restore (compare-and-swap on the archived copy): the same bytes back, exported, tracked
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":false,"expected_hash":"wronghash"}
> {"type":"subagent_profile_archive","role":"api-reviewer","archived":false}
show subagent_export claude
# the same bytes: its hash is the one it had when archived (bf9a7551..)
reply profiles[*].role profiles[*].hash
> {"type":"subagent_profiles_get"}
reply
> {"type":"ledger_check","id":"rule:agents/api-reviewer.md"}

# -- purge: gone for good, with its ledger snapshots; not undoable
> {"type":"subagent_profile_purge","role":"proj-bot","scope":"project","project_cwd":"$HOME/proj"}
> {"type":"ledger_undo","id":"rule:project:42/agents/proj-bot.md"}

# -- an archive undone: the profile back, the archived copy stays; restore refused; purge takes only
# the archived copy
> {"type":"subagent_profile_create","slug":"doc-bot","template":"docs-writer"}
> {"type":"subagent_profile_archive","role":"doc-bot","archived":true}
> {"type":"ledger_undo","id":"rule:agents/doc-bot.md"}
> {"type":"subagent_profile_archive","role":"doc-bot","archived":false}
reply profiles[*].role archived[*].role
> {"type":"subagent_profiles_get"}
reply
> {"type":"subagent_profile_purge","role":"doc-bot"}
> {"type":"ledger_check","id":"rule:agents/doc-bot.md"}

# -- an active copy made by hand after the archive (outside Deckhand): purge leaves its entry
> {"type":"subagent_profile_create","slug":"hand-bot","template":"docs-writer"}
> {"type":"subagent_profile_archive","role":"hand-bot","archived":true}
fixture file notes/instructions/agents/hand-bot.md "---\nname: hand-bot\n---\n\nBy hand.\n"
> {"type":"subagent_profile_purge","role":"hand-bot"}
> {"type":"ledger_check","id":"rule:agents/hand-bot.md"}

# -- archive A, create B, delete B (undoable), purge A: B's undo stays
> {"type":"subagent_profile_create","slug":"dup-bot","template":"docs-writer"}
> {"type":"subagent_profile_archive","role":"dup-bot","archived":true}
> {"type":"subagent_profile_create","slug":"dup-bot","template":"test-writer"}
> {"type":"subagent_profile_delete","role":"dup-bot"}
> {"type":"subagent_profile_purge","role":"dup-bot"}
> {"type":"ledger_undo","id":"rule:agents/dup-bot.md"}

# -- a built-in's name is a custom profile in a project: archived and purged there
> {"type":"subagent_profile_create","slug":"reviewer","scope":"project","project_cwd":"$HOME/proj"}
> {"type":"subagent_profile_archive","role":"reviewer","scope":"project","project_cwd":"$HOME/proj","archived":true}
> {"type":"subagent_profile_purge","role":"reviewer","scope":"project","project_cwd":"$HOME/proj"}

# -- never through a link, never what is not a file: an archived copy that is a link or a folder,
# an .archived folder that is a link; what they point at stays
fixture file outside/keep.md "keep\n"
fixture link notes/instructions/agents/.archived/lnk-bot.md $HOME/outside/keep.md
> {"type":"subagent_profile_purge","role":"lnk-bot"}
> {"type":"subagent_profile_archive","role":"lnk-bot","archived":false}
fixture dir notes/instructions/agents/.archived/dir-bot.md
> {"type":"subagent_profile_purge","role":"dir-bot"}
> {"type":"subagent_profile_create","slug":"two-bot","scope":"project","project_cwd":"$HOME/proj"}
fixture rm proj/.deckhand/agents/.archived
fixture link proj/.deckhand/agents/.archived $HOME/outside
> {"type":"subagent_profile_archive","role":"two-bot","scope":"project","project_cwd":"$HOME/proj","archived":true}
> {"type":"subagent_profile_purge","role":"keep","scope":"project","project_cwd":"$HOME/proj"}
