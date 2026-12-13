# The mods' undo rate non-dilution and retired curator_report refusal (mod_host.odin, commands.odin):
# a revert's backup does not dilute the undo rate; retired curator_report refuses cleanly with zero writes.
fixture home
fixture notes
fixture mods
mask hash [0-9a-f]{64}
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

# -- curator_report is retired: refuses cleanly without writing disk
> {"type":"curator_report"}
> {"type":"curator_report","apply_archival":true}
