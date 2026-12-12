# The mods' curator and undo rate (curator.odin, mod_host.odin): a revert's backup does not dilute
# the undo rate; the curator archives a stale agent mod (never a user's, never a used one, never on
# its first run), keeping its files; re-enabling it refreshes its clock, so it is not archived again.
fixture home
fixture notes
fixture mods
mask hash [0-9a-f]{64}
mask runts "last_run_ts":\d+
files -data/ledger* -data/harness-* -data/mods/*/*

# -- 3 agent mods, each updated: 6 changes with backups; 2 reverted is 2/6 (33%), not 2/8: paused
as control
> {"type": "mod_propose", "id": "dil_mod_0", "manifest_toml": "id = \"dil_mod_0\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "dil_mod_0", "manifest_toml": "id = \"dil_mod_0\"\nversion = \"1.0.1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 2"}
> {"type": "mod_propose", "id": "dil_mod_1", "manifest_toml": "id = \"dil_mod_1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "dil_mod_1", "manifest_toml": "id = \"dil_mod_1\"\nversion = \"1.0.1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 2"}
> {"type": "mod_propose", "id": "dil_mod_2", "manifest_toml": "id = \"dil_mod_2\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "dil_mod_2", "manifest_toml": "id = \"dil_mod_2\"\nversion = \"1.0.1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 2"}
as ui
> {"type":"mod_revert","id":"dil_mod_0"}
> {"type":"mod_revert","id":"dil_mod_1"}
show mod_breaker
> {"type":"set_mods_paused","paused":false}

# -- a stale agent mod (35 days, never used), one of exactly 30 days and one of 29, a used one, an
# old user's mod
as control
> {"type": "mod_propose", "id": "stale_agent", "manifest_toml": "id = \"stale_agent\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\nclaim = \"old helper\"\nmetric = \"errors\"\nbaseline_metric = 5\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "fresh_agent", "manifest_toml": "id = \"fresh_agent\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\nclaim = \"active helper\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_30", "manifest_toml": "id = \"edge_30\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_29", "manifest_toml": "id = \"edge_29\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
as ui
> {"type": "mod_propose", "id": "old_user", "manifest_toml": "id = \"old_user\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
set mod_age stale_agent 35
set mod_age old_user 35
set mod_age edge_30 30
set mod_age edge_29 29
> {"type":"mod.action","mod_id":"fresh_agent","action_id":"run"}
# the first run only reports; the second archives stale_agent alone (held, its files kept)
reply first_run_report_only applied_archival mods_summary.archive* mods_summary.mods[*].id mods_summary.mods[*].archive_candidate mods_summary.mods[*].archived mods_summary.mods[*].idle_days
> {"type":"curator_report","apply_archival":true}
# curator-state.json from here: shown after each run with its clock masked (rewritten each run in
# whole seconds: a diff would depend on a second's boundary)
files -data/ledger* -data/harness-* -data/mods/*/* -data/metrics/curator-state.json
reply first_run_report_only applied_archival mods_summary.archive* mods_summary.mods[*].id mods_summary.mods[*].archive_candidate mods_summary.mods[*].archived mods_summary.mods[*].idle_days report_md
> {"type":"curator_report","apply_archival":true}
show file data/metrics/curator-state.json
reply mods[*].id mods[*].archived mods[*].hold
> {"type":"mod_list"}
# its files stay on disk
show file data/mods/stale_agent/mod.toml
show file data/mods/stale_agent/init.lua
show file data/mods/edge_30/mod.toml
show file data/mods/edge_30/init.lua
# an archived mod is no candidate again
reply first_run_report_only applied_archival mods_summary.archive* mods_summary.mods[*].id mods_summary.mods[*].archive_candidate mods_summary.mods[*].archived mods_summary.mods[*].idle_days
> {"type":"curator_report","apply_archival":true}
show file data/metrics/curator-state.json

# -- re-enabled: no longer archived, its clock refreshed; the next run leaves it
reply
> {"type":"mod_approve","id":"stale_agent"}
reply first_run_report_only applied_archival mods_summary.archive* mods_summary.mods[*].id mods_summary.mods[*].archive_candidate mods_summary.mods[*].archived mods_summary.mods[*].idle_days
> {"type":"curator_report","apply_archival":true}
show file data/metrics/curator-state.json
