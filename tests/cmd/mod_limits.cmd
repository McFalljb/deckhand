# Mods' limits (mod_host.odin, curator.odin): 20 active agent-made mods at most (an update, a user's
# mod and a freed slot aside); the curator archives a stale agent mod, never a user's or a used one,
# never on its first run, keeping its files; re-enabling it refreshes its clock; a revert's backup
# does not dilute the undo rate.
fixture home
fixture notes
fixture mods
mask hash [0-9a-f]{64}
files -data/*

as control
> {"type": "mod_propose", "id": "agent_mod_00", "manifest_toml": "id = \"agent_mod_00\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_01", "manifest_toml": "id = \"agent_mod_01\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_02", "manifest_toml": "id = \"agent_mod_02\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_03", "manifest_toml": "id = \"agent_mod_03\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_04", "manifest_toml": "id = \"agent_mod_04\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_05", "manifest_toml": "id = \"agent_mod_05\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_06", "manifest_toml": "id = \"agent_mod_06\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_07", "manifest_toml": "id = \"agent_mod_07\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_08", "manifest_toml": "id = \"agent_mod_08\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_09", "manifest_toml": "id = \"agent_mod_09\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_10", "manifest_toml": "id = \"agent_mod_10\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_11", "manifest_toml": "id = \"agent_mod_11\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_12", "manifest_toml": "id = \"agent_mod_12\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_13", "manifest_toml": "id = \"agent_mod_13\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_14", "manifest_toml": "id = \"agent_mod_14\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_15", "manifest_toml": "id = \"agent_mod_15\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_16", "manifest_toml": "id = \"agent_mod_16\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_17", "manifest_toml": "id = \"agent_mod_17\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_18", "manifest_toml": "id = \"agent_mod_18\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_19", "manifest_toml": "id = \"agent_mod_19\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "agent_mod_21", "manifest_toml": "id = \"agent_mod_21\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
# an update of an active one: allowed
> {"type": "mod_propose", "id": "agent_mod_00", "manifest_toml": "id = \"agent_mod_00\"\nversion = \"1.0.1\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 2"}
# a user's mod: not counted, not blocked
as ui
> {"type": "mod_propose", "id": "user_mod_extra", "manifest_toml": "id = \"user_mod_extra\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
# an elevated agent mod waits for approval; approving it is refused at 20, allowed once one is off
as control
> {"type": "mod_propose", "id": "agent_elev", "manifest_toml": "id = \"agent_elev\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"send_text\"]\n", "init_lua": "return 1"}
as ui
> {"type":"mod_approve","id":"agent_elev"}
> {"type":"mod_disable","id":"agent_mod_01"}
> {"type":"mod_approve","id":"agent_elev"}
