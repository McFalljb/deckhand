# Mods as callers (mod_caller.odin): a mod lists and describes only what its capabilities admit; it
# calls its own mod.<id>.* namespace only, and a mod command's args are never kept in the log;
# mod.action from the window only emits an event, never runs the core command its action names.
# Which caller may run which command is the authority matrix's (tests/authority/matrix.golden).
never SUPER_SECRET_12345

# -- a reader (read_state) lists only read_state commands; describe refuses the others
as mod:reader:read_state
reply commands[*].type
> {"type":"list_commands"}
reply ok
> {"type":"describe","command":"get_state"}
reply
> {"type":"describe","command":"focus_tab"}
> {"type":"describe","command":"set_web_access"}
> {"type":"memory_search","query":"hello","all_accounts":true}
as mod:reader:all
> {"type":"memory_search","query":"hello","all_accounts":true}

# -- every cap: still no user, user_here or internal command listed or described (the hard
# ceiling; the matrix checks the gate, this the listing)
as mod:x:all
reply commands[*].type
> {"type":"list_commands"}
reply
> {"type":"describe","command":"set_web_access"}
> {"type":"describe","command":"web_pair"}
> {"type":"describe","command":"quit"}

# -- its own namespace only (the args reach the mod, never the log)
as mod:mod-a:display
> {"type":"mod.mod-a.ping","args":{"token":"SUPER_SECRET_12345","n":7}}
> {"type":"mod.mod-b.ping","args":{"x":1}}

# -- mod.<id>.* names: anything else is not one; core commands are never shadowed; args at most 64 KiB
> {"type":"mod."}
> {"type":"mod.onlyone"}
> {"type":"mod.a.b.c"}
> {"type":"mod.BadCase.act"}
> {"type":"mod.a.-bad"}
> {"type":"mod.a/b.act"}
> {"type":"mod.a.act","args":"not_an_object"}
> {"type":"mod.mod-a.big","args":{"blob":[$rep(6000,"0123456789")]}}

# -- mod.action from the window: an action named like a core command runs nothing but its event
fixture home
fixture workspace
as ui
> {"type":"mod.action","mod_id":"untrusted-mod","action_id":"set_web_access","payload_len":12}
> {"type":"mod.action","mod_id":"../evil","action_id":"click"}
> {"type":"mod.action","mod_id":"untrusted-mod","action_id":"../x"}
> {"type":"mod.action","mod_id":"untrusted-mod","action_id":"click","payload_len":-1}
> {"type":"mod.action","mod_id":"untrusted-mod","action_id":"click","payload_len":65536}
# 65537 is clamped to 65536 at parse (the codec's max) and accepted, while -1 is refused there:
# mod_action_apply's own `> MOD_ARGS_MAX` refusal cannot be reached from the wire (as found; not
# changed here)
> {"type":"mod.action","mod_id":"untrusted-mod","action_id":"click","payload_len":65537}
each script control panel:7 mod:attacker:all > {"type":"mod.action","mod_id":"other","action_id":"click"}
