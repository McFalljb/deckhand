# The mods' undo circuit breaker (mod_check_circuit_breaker, mod_host.odin): tied to permission_level:
# Balanced >= 10 changes & > 50% undone; Strict >= 5 changes & > 30% undone; Free off.
# Tripping pauses mods: every host stopped, its socket token revoked. A resume sets a watermark:
# only later changes count, and they trip it again.
fixture home
fixture notes
fixture mods
fixture bell_clock
mask hash [0-9a-f]{64}
files -data/*

# -- Balanced (default): 4 changes, 2 undone (50%): fewer than 10, it holds
as control
> {"type": "mod_propose", "id": "edge_0", "manifest_toml": "id = \"edge_0\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_1", "manifest_toml": "id = \"edge_1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_2", "manifest_toml": "id = \"edge_2\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_3", "manifest_toml": "id = \"edge_3\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
as ui
> {"type":"mod_revert","id":"edge_0"}
> {"type":"mod_revert","id":"edge_1"}
show mod_breaker

# -- Balanced: 10 changes, 5 undone (exactly 50%) holds; 6th undone (60%) trips
as control
> {"type": "mod_propose", "id": "edge_4", "manifest_toml": "id = \"edge_4\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_5", "manifest_toml": "id = \"edge_5\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_6", "manifest_toml": "id = \"edge_6\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_7", "manifest_toml": "id = \"edge_7\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_8", "manifest_toml": "id = \"edge_8\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_9", "manifest_toml": "id = \"edge_9\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"read_state\"]\n", "init_lua": "return 1"}
# edge_9's own socket token (its host's) works until the trip
as mod:edge_9:token
reply ok
> {"type":"list_commands"}
as ui
> {"type":"mod_revert","id":"edge_2"}
> {"type":"mod_revert","id":"edge_3"}
> {"type":"mod_revert","id":"edge_4"}
show mod_breaker
> {"type":"mod_revert","id":"edge_5"}
show mod_breaker
# tripped: no host runs, the token is revoked
reply mods[*].id mods[*].host_mode
> {"type":"mod_list"}
as mod:edge_9:token
reply
> {"type":"list_commands"}

# -- Free: breaker is off even with 6 of 10 (60%) undone
as ui
> {"type":"set_permission_level","level":"free"}
show mod_breaker

# -- resumed after those changes (a minute ago): Strict trips at >= 5 changes & > 30% undone (2/5 = 40%)
set ledger_ago 60
as ui
> {"type":"set_permission_level","level":"balanced"}
> {"type":"set_mods_paused","paused":false}
show mod_breaker
as control
> {"type": "mod_propose", "id": "next_0", "manifest_toml": "id = \"next_0\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "next_1", "manifest_toml": "id = \"next_1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "next_2", "manifest_toml": "id = \"next_2\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "next_3", "manifest_toml": "id = \"next_3\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "next_4", "manifest_toml": "id = \"next_4\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
as ui
> {"type":"set_permission_level","level":"strict"}
> {"type":"mod_revert","id":"next_0"}
show mod_breaker
> {"type":"mod_revert","id":"next_1"}
show mod_breaker

# -- the 7-day window (the watermark out of the way): changes 6 days old count, 8 days old do not
set settings.mods_resumed_ts 0
set ledger_ago 518400
show mod_breaker
set ledger_ago 691200
show mod_breaker
