#!/bin/sh
# scripts/check-ui-parity.py: passes on the bundled UI; fails when a screen drops an action (also when
# the name survives only as a key or icon, or moves to a file the UI never loads); passes when the
# action moves to a loaded file or changes quote style.
set -eu
cd "$(dirname "$0")/.."
python3 -I scripts/check-ui-parity.py >/dev/null
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fresh() { rm -rf "$tmp/ui"; cp -R ui/deckhand "$tmp/ui"; }
check() { python3 -I scripts/check-ui-parity.py --ui "$tmp/ui"; }
fail() { echo "check-ui-parity: $1" >&2; exit 1; }
drop_pause() { sed 's/"jobs_pause"/"jobs_paused_x"/g' ui/deckhand/components/jobs.lua > "$tmp/ui/components/jobs.lua"; }

fresh; drop_pause  # a renamed action on the Jobs page
check >/dev/null && fail "a dropped jobs_pause on the Jobs page was not caught"

fresh; drop_pause  # the name survives only as a key and an icon in a new loaded component
printf 'return ui.component{id = "deckhand.decoy", slot = "workspace.inspector", render = function() return ui.icon{key = "jobs_pause", name = "jobs_pause"} end}\n' > "$tmp/ui/components/decoy.lua"
check >/dev/null && fail "a key or icon spelling jobs_pause excused the drop"

fresh  # the whole screen's actions moved into a table no file loads
python3 -I -c 'import json; print("return {" + "".join(f"\"{a}\", " for a in json.load(open("tests/ui-parity-baseline.json"))["files"]["components/jobs.lua"]) + "}")' > "$tmp/ui/components/orphan.lua"
: > "$tmp/ui/components/jobs.lua"
check >/dev/null && fail "actions moved to a file nothing loads were accepted"

fresh; drop_pause  # moved into a slotted component: passes as moved
printf 'return ui.component{id = "deckhand.jobs_more", slot = "workspace.inspector", render = function() return ui.button{key = "p", on_press = deck.act("jobs_pause", {})} end}\n' > "$tmp/ui/components/jobs_more.lua"
check | grep -q "moved: components/jobs.lua: jobs_pause" || fail "an action moved to a loaded component should pass as moved"

fresh  # single quotes are the same reference
sed "s/\"jobs_pause\"/'jobs_pause'/g" ui/deckhand/components/jobs.lua > "$tmp/ui/components/jobs.lua"
check >/dev/null || fail "changing quote style was reported as a drop"
echo "check-ui-parity-test: ok"
