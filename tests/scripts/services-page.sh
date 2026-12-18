#!/bin/sh
# The Services page end to end in test mode (docs/GUIDE.md "Services"): a temp HOME, data dir and
# runtime dir; the window and its background core; a stand-in server (tests/scripts/svc-server.py,
# copied into the temp HOME, the service's default folder) as the only program a service runs.
# Keep sessions running on; the Bridge's Services; the empty page; New service… with its text
# pasted and saved; Start; running; the log drawer following its log, and Copy; the Stop All
# confirmation naming the service (cancelled); Stop; Delete (asked first); the empty page again.
# Screenshots: build/shots/services-page/.
# Usage: tests/scripts/services-page.sh
set -eu
unset CLAUDE_CONFIG_DIR
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/services-page"
rm -rf "$W" build/shots/services-page
mkdir -p "$W/home" "$W/data"
cp tests/scripts/svc-server.py "$W/home/services-page-server.py"
RUN=$(mktemp -d "${TMPDIR:-/tmp}/dksp.XXXXXX") # sockets' paths must fit in sun_path
# the script with this run's dir in place of @W@: the service's argv carries it (--tag), so the
# cleanup below finds this run's server and nothing else
sed "s|@W@|$W|g" tests/scripts/services-page.txt > "$W/script.txt"
cleanup() {
  pkill -9 -f "services-page-server.py --port 0 --tag $W" 2>/dev/null || true
  pkill -9 -f "deckhand-core-serve serve --run $RUN" 2>/dev/null || true
  pkill -9 -f "deckhand-core hold --run $RUN" 2>/dev/null || true
  rm -rf "$RUN"
}
trap cleanup EXIT
env HOME="$W/home" SHELL=/bin/sh DECKHAND_SCRIPT="$W/script.txt" DECKHAND_DATA_DIR="$W/data" \
  DECKHAND_RUNTIME_DIR="$RUN" build/deckhand > "$W/run.log" 2>&1 || true
grep -E "ASSERT FAILED|done:|TIMEOUT" "$W/run.log" || true
if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|unknown script step" "$W/run.log" || ! grep -q "done:" "$W/run.log"; then
  echo "services-page scene failed (log: $W/run.log)"; tail -20 "$W/run.log"; exit 1
fi
for f in "$W/run.log" "$RUN/core.log"; do
  if [ -f "$f" ] && grep -q "BUG: services_check" "$f"; then echo "services_check failed ($f)"; exit 1; fi
done
for _ in $(seq 30); do pgrep -f "services-page-server.py --port 0 --tag $W" > /dev/null || break; sleep 0.1; done
! pgrep -f "services-page-server.py --port 0 --tag $W" > /dev/null || { echo "the deleted service's program still runs"; exit 1; }
echo "services-page scene ok"
