# The mods' undo circuit breaker at its edge (mod_host.odin): more than 30% of agent mod changes
# undone pauses mods; exactly 30% does not.
fixture home
fixture notes
fixture mods
mask hash [0-9a-f]{64}
files -data/*

as control
> {"type": "mod_propose", "id": "edge_0", "manifest_toml": "id = \"edge_0\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_1", "manifest_toml": "id = \"edge_1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_2", "manifest_toml": "id = \"edge_2\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_3", "manifest_toml": "id = \"edge_3\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_4", "manifest_toml": "id = \"edge_4\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_5", "manifest_toml": "id = \"edge_5\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_6", "manifest_toml": "id = \"edge_6\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_7", "manifest_toml": "id = \"edge_7\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_8", "manifest_toml": "id = \"edge_8\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "edge_9", "manifest_toml": "id = \"edge_9\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
as ui
> {"type":"mod_revert","id":"edge_0"}
> {"type":"mod_revert","id":"edge_1"}
> {"type":"mod_revert","id":"edge_2"}
show mod_breaker
> {"type":"mod_revert","id":"edge_3"}
show mod_breaker
