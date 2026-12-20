# Custom subagent profiles (subagent_profiles.odin): create from a template, clone, patch and delete,
# global (<notes>/instructions/agents) and per project (<project>/.deckhand/agents); which a project's
# tab sees.
fixture home
fixture notes
fixture dir proj
fixture dir proj-b
fixture project id=42 label=demo cwd=$HOME/proj
fixture project id=2 label=proj-b cwd=$HOME/proj-b
mask bak \d+-[0-9a-f]{12}\.bak
files -data/*

# -- who: only the user or local non-job control at this Mac
each panel:7 control:hub script ui:web mod:m:all > {"type":"subagent_profile_create","slug":"new-agent"}
each panel:7 control:hub script ui:web mod:m:all > {"type":"subagent_profile_clone","source_role":"reviewer","target_slug":"rev-copy"}
each panel:7 control:hub script ui:web mod:m:all > {"type":"subagent_profile_delete","role":"reviewer"}
each panel:7 control:hub script ui:web mod:m:all > {"type":"subagent_adopt","source_path":"/tmp/x.md"}
each panel:7 control:hub script ui:web mod:m:all > {"type":"subagents_adopt_all"}

# -- the starter templates
reply templates.# templates[*].id templates[*].mode
> {"type":"subagent_profiles_get"}

# -- create from a template with overrides; the slug must be new, not a role's, valid; the template known
reply
> {"type":"subagent_profile_create","slug":"sec-audit","template":"security-auditor","model":"antigravity/gemini-4-neon","harnesses":["pi","claude"]}
show file notes/instructions/agents/sec-audit.md
> {"type":"subagent_profile_create","slug":"sec-audit"}
> {"type":"subagent_profile_create","slug":"worker"}
> {"type":"subagent_profile_create","slug":"bad/slug"}
> {"type":"subagent_profile_create","slug":"-leading-dash"}
> {"type":"subagent_profile_create","slug":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}
> {"type":"subagent_profile_create","slug":"ok-slug","template":"nonexistent"}
reply profiles[4].* -*.text -*.default_text
> {"type":"subagent_profiles_get"}

# -- clone a role: the copy names itself
reply
> {"type":"subagent_profile_clone","source_role":"reviewer","target_slug":"api-reviewer"}

# -- a project's own profile: only a registered project; patched; deleted (compare-and-swap) and undone
> {"type":"subagent_profile_create","slug":"proj-bot","scope":"project","project_cwd":"/tmp/unregistered-proj"}
> {"type":"subagent_profile_create","slug":"proj-bot","template":"test-writer","scope":"project","project_cwd":"$HOME/proj"}
reply profiles[6].slug profiles[6].scope_kind profiles[6].project_path profiles[6].mode
> {"type":"subagent_profiles_get"}
reply
> {"type":"subagent_profile_set","role":"proj-bot","scope":"project","project_cwd":"$HOME/proj","mode":"read-only"}
show file proj/.deckhand/agents/proj-bot.md
> {"type":"subagent_profile_delete","role":"proj-bot","scope":"project","project_cwd":"$HOME/proj","expected_hash":"wronghash"}
> {"type":"subagent_profile_delete","role":"proj-bot","scope":"project","project_cwd":"$HOME/proj"}
> {"type":"ledger_undo","change_id":$last(change_id)}
show file proj/.deckhand/agents/proj-bot.md

# -- what a project's tab sees: its project's profiles and agents, never another's (nor its paths);
# an unbound panel or a hub's control: the global ones only; the user here: all
fixture file notes/instructions/agents/global-shared.md "Global shared.\n"
fixture file notes/instructions/agents/proj-b-only-global.md "---\nprojects: [$HOME/proj-b]\n---\nSecret global for B.\n"
fixture file proj/.deckhand/agents/alpha-bot.md "Alpha project bot.\n"
fixture file proj-b/.deckhand/agents/beta-secret.md "BETA_SECRET_PROMPT\n"
fixture file proj/.claude/agents/alpha-native.md "Alpha native.\n"
fixture file proj-b/.claude/agents/beta-native.md "Beta native.\n"
fixture file proj-b/.pi/agents/reviewer.md "Beta reviewer shadow.\n"
fixture session id=101 project=42 tabs=501:pi.idle
reply profiles[*].slug profiles[*].project_path custom_files[*].name custom_files[*].path profiles[*].shadowed_by*
> {"type":"subagent_profiles_get"}
never beta-secret
never BETA_SECRET_PROMPT
never beta-native
never proj-b-only-global
never $HOME/proj-b
each panel:501 panel:999 control:hub > {"type":"subagent_profiles_get"}
