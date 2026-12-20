# Mods' metrics (mod_host.odin, curator.odin): a manifest's claim, metric and baseline; use counted
# by actions and commands, not by housekeeping; mod-state.json keeps them across a restart; at most
# 20 active agent-made mods; the curator archives a stale agent mod (never a user's, never on its
# first run); the undo circuit breaker pauses mods, and a resume sets its watermark.
fixture home
fixture notes
fixture mods
mask hash [0-9a-f]{64}
files -data/ledger* -data/memory* -data/harness-* -data/mods/*

# -- claim, metric, baseline_metric: sanitized; too long or negative refused (user mods: the
# breaker below counts agent changes only)
as ui
> {"type": "mod_propose", "id": "x", "manifest_toml": "id = \"x\"\nversion = \"1\"\napi = 1\nclaim = \"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz\"\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "x", "manifest_toml": "id = \"x\"\nversion = \"1\"\napi = 1\nmetric = \"mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm\"\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "x", "manifest_toml": "id = \"x\"\nversion = \"1\"\napi = 1\nbaseline_metric = -1\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "x", "manifest_toml": "id = \"x\"\nversion = \"1\"\napi = 1\ncreated_by = \"user\"\nclaim = \"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz\"\nmetric = \"mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm\"\nbaseline_metric = 0\ncapabilities = [\"display\", \"send_text\"]\n", "init_lua": "return 1"}

# -- use: mod.action and a mod's command count; registering an action and reporting ok do not.
# current_metric: the metric's count in commands.log
fixture file data/commands.log "{\"type\":\"open_session\"}\n{\"type\":\"open_session\"}\n{\"type\":\"open_session\"}\n"
as ui
> {"type": "mod_propose", "id": "focus_helper", "manifest_toml": "id = \"focus_helper\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"user\"\nclaim = \"Cuts wait time\\tin half\"\nmetric = \"commands.open_session\"\nbaseline_metric = 12.5\ncapabilities = [\"display\", \"read_state\"]\n", "init_lua": "return 1", "why": "test metrics"}
as ui
> {"type":"mod.action","mod_id":"focus_helper","action_id":"run"}
reply ok
as mod:focus_helper:display,read_state
> {"type":"get_state"}
reply
as mod:focus_helper:display
> {"type":"mod_register_action","action_id":"act1","title":"Act"}
> {"type":"mod_report_error","kind":"ok","error":""}
as ui
reply mods[*].*caps* mods[*].id mods[*].claim mods[*].metric mods[*].use_count mods[*].baseline_metric mods[*].current_metric mods[*].archived
> {"type":"mod_list"}
# a new core: what mod-state.json kept (the time its commands took zeroed first: a clock, not
# what this checks)
set mod:focus_helper.total_ms 0
set mods restart
> {"type":"mod_list"}

# -- metrics are saved debounced: use alone does not write mod-state.json; stopping the hosts does
reply
fixture rm data/mod-state.json
> {"type":"mod.action","mod_id":"focus_helper","action_id":"run"}
set mods stop

# -- the undo circuit breaker (Strict: >= 5 changes & > 30% undone): 5 agent changes, 1 reverted
# (20%) holds; a 2nd (40%) pauses mods with a notice; a resume sets the watermark, so the old
# history does not trip it again
as control
> {"type": "mod_propose", "id": "cb_mod_0", "manifest_toml": "id = \"cb_mod_0\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "cb_mod_1", "manifest_toml": "id = \"cb_mod_1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "cb_mod_2", "manifest_toml": "id = \"cb_mod_2\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "cb_mod_3", "manifest_toml": "id = \"cb_mod_3\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
> {"type": "mod_propose", "id": "cb_mod_4", "manifest_toml": "id = \"cb_mod_4\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n", "init_lua": "return 1"}
as ui
> {"type":"set_permission_level","level":"strict"}
> {"type":"mod_revert","id":"cb_mod_0"}
show mod_breaker
> {"type":"mod_revert","id":"cb_mod_1"}
show mod_breaker
> {"type":"set_mods_paused","paused":false}
show mod_breaker
# tripped while not paused (no watermark): a resume clears it too
set settings.mods_resumed_ts 0
show mod_breaker
> {"type":"set_mods_paused","paused":false}
show mod_breaker
