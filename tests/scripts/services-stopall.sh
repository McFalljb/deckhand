#!/bin/sh
# Services, P3: Stop All at both stop sites. The background core (deckhand-core-serve; Quit Deckhand
# and Stop All Sessions): tests/scripts/services-scene.py stopall, two services, one ignoring SIGTERM
# (SIGKILL after 10 s). The in-process core (the window's own; tests/scripts/services-stopall.txt):
# a service it saved is stopped when it quits with Keep sessions running off. A temp HOME, data dir
# and runtime dir; stand-in servers only.
# Usage: tests/scripts/services-stopall.sh
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
python3 tests/scripts/services-scene.py stopall
W="$ROOT/build/services-stopall-inproc"
rm -rf "$W"
mkdir -p "$W/home" "$W/data"
RUN=$(mktemp -d "${TMPDIR:-/tmp}/dkss.XXXXXX") # sockets' paths must fit in sun_path
cleanup() {
  pkill -9 -f "svc-server.py --port 0 --tag $W/data" 2>/dev/null || true
  pkill -9 -f "deckhand-core hold --run $RUN" 2>/dev/null || true
  rm -rf "$RUN"
}
trap cleanup EXIT
env HOME="$W/home" SHELL=/bin/sh DECKHAND_SEPARATE_CORE=0 DECKHAND_SCRIPT=tests/scripts/services-stopall.txt DECKHAND_DATA_DIR="$W/data" \
  DECKHAND_RUNTIME_DIR="$RUN" build/deckhand > "$W/run.log" 2>&1 || true
if grep -qE "ASSERT FAILED|TIMEOUT|unknown command" "$W/run.log" || ! grep -q "done:" "$W/run.log"; then
  echo "services-stopall in-process run failed (log: $W/run.log)"; tail -20 "$W/run.log"; exit 1
fi
grep -q "Deckhand: service u/inproc started" "$W/run.log" || { echo "the service never started"; exit 1; }
grep -q "services: stopping every service (Stop All)" "$W/run.log" || { echo "no Stop All at the quit"; exit 1; }
! grep -q "BUG: services_check" "$W/run.log" || { echo "services_check failed"; exit 1; }
for _ in $(seq 30); do pgrep -f "svc-server.py --port 0 --tag $W/data" > /dev/null || break; sleep 0.1; done
! pgrep -f "svc-server.py --port 0 --tag $W/data" > /dev/null || { echo "the service outlived the in-process core's quit"; exit 1; }
echo "services-stopall: ok (background and in-process)"
