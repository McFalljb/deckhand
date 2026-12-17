#!/bin/sh
# scripts/check-ui-parity.py: passes on the bundled UI, fails when one screen drops an action that
# other screens still have (jobs.lua's jobs_pause), passes when the action moves to a new file.
set -eu
cd "$(dirname "$0")/.."
python3 -I scripts/check-ui-parity.py >/dev/null
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp -R ui/deckhand "$tmp/ui"
sed 's/"jobs_pause"/"jobs_paused_x"/' ui/deckhand/components/jobs.lua > "$tmp/ui/components/jobs.lua"
if python3 -I scripts/check-ui-parity.py --ui "$tmp/ui" >/dev/null; then
  echo "check-ui-parity: a dropped jobs_pause on the Jobs page was not caught" >&2
  exit 1
fi
printf 'return {"jobs_pause"}\n' > "$tmp/ui/components/jobs_actions.lua"
python3 -I scripts/check-ui-parity.py --ui "$tmp/ui" | grep -q "moved: components/jobs.lua: jobs_pause" || {
  echo "check-ui-parity: an action moved to a new file should pass as moved" >&2
  exit 1
}
echo "check-ui-parity-test: ok"
