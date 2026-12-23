#!/bin/sh
# The browser tab spike in quiet test mode (docs/BROWSER.md §6 step 1): a
# CEF page (tests/web/browser.html, a file URL: no network) renders into a
# tab; a click, typing and the wheel reach it. A fake HOME, a fake pi, a
# temp data dir (its browser/profile is the test's own Chromium profile).
# Needs a CEF build (./build.sh without DECKHAND_NO_CEF). Writes build/browser/
# (NAME.log per script; CEF's log in data-N/browser/cef.log) and build/shots/browser/.
# Step 2 (navigation): browser-nav, browser-popup, browser-tabkeys, browser-pages (pages from
# tests/web through deckhand-test://web/), and browser-restore: two runs on one
# data dir, the second restoring the first's tabs.
# Usage: tests/scripts/browser.sh [NAME...]   (default: every scene)
#        tests/scripts/browser.sh --group a|b|c|d|e|f (a sixth of them, in build/browser-<group>/:
#        tests/scenes.py runs them side by side)
set -eu
unset CLAUDE_CONFIG_DIR # never the user's own Claude Code folder (a Claude Code session sets one)
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
# six groups of about the same length (tests/scenes.txt runs them as browser-a ... browser-f)
GROUP_A="browser-polish browser-polish-zoom browser"
GROUP_B="browser-polish-guard browser-polish-allow browser-focus"
GROUP_C="browser-annotate browser-close browser-drag browser-keys"
GROUP_D="browser-ring browser-ring-cpu browser-ring-lag browser-slots browser-release"
GROUP_E="browser-act browser-read browser-restore"
GROUP_F="browser-agent browser-nav browser-popup browser-tabkeys browser-pages"
GROUP_G="browser-split app-split" # pages and apps live in every pane (docs/plans/split-panes.md P4)
if [ "${1:-}" = --group ]; then
  g=${2:-}
  case "$g" in
    a) set -- $GROUP_A ;;
    b) set -- $GROUP_B ;;
    c) set -- $GROUP_C ;;
    d) set -- $GROUP_D ;;
    e) set -- $GROUP_E ;;
    f) set -- $GROUP_F ;;
    g) set -- $GROUP_G ;;
    *) echo "browser.sh: --group a, b, c, d, e, f or g"; exit 2 ;;
  esac
  W="$ROOT/build/browser-$g" # its own folder: the groups run at the same time
  # a Chromium helper of a run that just ended may still be writing its profile: try again
  rm -rf "$W" 2>/dev/null || { sleep 3; rm -rf "$W"; }
else
  W="$ROOT/build/browser"
  rm -rf "$W" build/shots/browser
fi
FAKE_HOME="$W/home"
PROJ="$FAKE_HOME/proj"
mkdir -p "$PROJ" "$FAKE_HOME/.pi/agent/sessions/--proj--"
printf '{"type":"session","version":3,"id":"wwww-1","cwd":"%s"}\n' "$PROJ" \
  > "$FAKE_HOME/.pi/agent/sessions/--proj--/2026-10-30T10-00-00-000Z_wwww-1.jsonl"
if [ ! -x build/Deckhand.app/Contents/MacOS/Deckhand ]; then echo "browser scene: no CEF build (run ./build.sh)"; exit 1; fi
fail=0
tree() { for c in $(pgrep -P "$1"); do tree "$c"; done; echo "$1"; }
# the main scene, then one script per review fix (focus, keys, slots, window.close, release),
# comment mode (browser-annotate: docs/BROWSER.md §3), agents reading pages (browser-agent: §4;
# browser-read: around frames and boxless containers)
# and acting on them (browser-act: step 8)
# and the frame ring on both paint paths (browser-ring-cpu: browser-ring.txt with
# DECKHAND_CEF_SHARED_TEXTURE=0, OnPaint), with a slow GPU (browser-ring-lag) and
# under a fast drag (browser-drag); while each runs, every socket of its
# processes is listed: none may leave the machine
ALL="$GROUP_A $GROUP_B $GROUP_C $GROUP_D $GROUP_E $GROUP_F $GROUP_G"
NAMES=${*:-$ALL}
# two sessions of the fake pi in the project (browser-restore opens them by id)
STORE_DIR="$FAKE_HOME/.pi/agent/sessions/--proj--" # beside wwww-1 (its project's store)
for n in 1 2; do
  printf '{"type":"session","version":3,"id":"rrrr-%s","cwd":"%s"}\n{"type":"message","message":{"role":"user","content":"Restore %s"}}\n' $n "$PROJ" $n \
    > "$STORE_DIR/2026-10-30T10-00-0${n}-000Z_rrrr-$n.jsonl"
done
# A fail-fast exit can leave that script's background core alive until scenes.py
# sweeps the group. Keep the next script's socket path short and its profile separate.
base=${DECKHAND_RUNTIME_DIR:-/tmp}
# Leave room in macOS sun_path for the run number and the holder socket name.
[ "${#base}" -le 48 ] || base=/tmp
rt=$(mktemp -d "$base/b.XXXXXX")
trap 'rm -rf "$rt"' EXIT
run=0
for name in $NAMES; do
  run=$((run + 1))
  export DECKHAND_RUNTIME_DIR="$rt/$run" DECKHAND_DATA_DIR="$W/data-$run"
  mkdir -m 700 "$DECKHAND_RUNTIME_DIR" "$DECKHAND_DATA_DIR"
  if [ $name = browser-restore ]; then
    # run 1 saves two sessions' browser tabs, run 2 restores them (no DIR: no new chat)
    for n in 1 2; do
      HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/browser-restore-$n.txt \
        DECKHAND_CMD='exec sleep 600' build/deckhand > "$W/browser-restore-$n.log" 2>&1 || true
      grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/browser-restore-$n.log" | sed "s/^/browser-restore-$n: /" || true
      if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/browser-restore-$n.log" || ! grep -q "done:" "$W/browser-restore-$n.log"; then
        echo "browser-restore-$n: FAILED (log: $W/browser-restore-$n.log)"; fail=1
      fi
    done
    continue
  fi
  # the files an agent uploads (browser-act): two small files beside the data
  if [ $name = app-split ] && [ ! -x build/fake-app ]; then echo "app-split: build/fake-app missing (./build.sh fake-app)"; fail=1; continue; fi
  if [ $name = browser-act ]; then mkdir -p "$FAKE_HOME/up" && printf 'alpha\n\n' > "$FAKE_HOME/up/a.txt" && printf 'b\n' > "$FAKE_HOME/up/b.txt"; fi
  script=$name; shared=1; lag=0
  if [ $name = browser-ring-cpu ]; then script=browser-ring; shared=0; fi
  # a slow GPU (each frame's completion work held back 150 ms): a release that
  # did not wait for the GPU would hand CEF a slot still sampled (inflight_writes)
  if [ $name = browser-ring-lag ]; then script=browser-ring; lag=150; fi
  HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/$script.txt \
    DECKHAND_CEF_SHARED_TEXTURE=$shared DECKHAND_TEST_GPU_LAG_MS=$lag DECKHAND_CMD='while [ "${1:-}" = -e ]; do shift 2; done; echo "ARGS: $*"; exec sleep 600' build/deckhand "$PROJ" > "$W/$name.log" 2>&1 &
  pid=$!
  : > "$W/$name.sockets"
  while kill -0 $pid 2>/dev/null; do
    pids=$(tree $pid | tr '\n' ',' | sed 's/,$//')
    lsof -nP -a -i -p "$pids" 2>/dev/null | awk 'NR > 1' >> "$W/$name.sockets"
    sleep 0.5
  done
  wait $pid || true
  grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/$name.log" | sed "s/^/$name: /" || true
  if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/$name.log" || ! grep -q "done:" "$W/$name.log"; then
    echo "$name: FAILED (log: $W/$name.log)"; fail=1
  fi
  # downloads are marked as downloaded (Gatekeeper checks them when opened)
  if [ $name = browser-polish ]; then
    for f in "$DECKHAND_DATA_DIR/downloads/hidden_ report.txt" "$DECKHAND_DATA_DIR/downloads/hidden_ report (1).txt"; do
      xattr -p com.apple.quarantine "$f" >/dev/null 2>&1 || { echo "$name: FAILED: $f has no com.apple.quarantine"; fail=1; }
    done
  fi
  # the window drew the page: its swatch (a share of the window, on any screen) is red, then green
  if [ $name = browser ] && grep -q "done:" "$W/$name.log"; then
    swatch() { # PICTURE: its colour's name
      sips -s format bmp "build/shots/browser/$1.png" --out "$W/$1.bmp" >/dev/null 2>&1 || true
      python3 -I - "$W/$1.bmp" <<'EOF'
import struct, sys
bmp = open(sys.argv[1], "rb").read()
start, (width, height), depth = struct.unpack_from("<I", bmp, 10)[0], struct.unpack_from("<ii", bmp, 18), struct.unpack_from("<H", bmp, 28)[0] // 8
x, y = int(width * 0.424), int(abs(height) * 0.2176)
row = y if height < 0 else height - 1 - y
blue, green, red = bmp[start + row * ((width * depth + 3) // 4 * 4) + x * depth:][:3]
print("red" if red > 180 and green < 90 else "green" if green > 150 and red < 120 else f"{red},{green},{blue}")
EOF
    }
    before="$(swatch before-1) $(swatch before-2) $(swatch before-3)" after=$(swatch after)
    echo "browser: the swatch is $before, then $after"
    case " $before " in *" red "*) ;; *) echo "$name: FAILED: the page was never drawn before the click"; fail=1 ;; esac
    [ "$after" = green ] || { echo "$name: FAILED: the page after the click was not drawn"; fail=1; }
  fi
  # the ring scenes took the paint path they were run for
  case $name in
    browser-ring) want="paint path OnAcceleratedPaint" ;;
    browser-ring-cpu) want="paint path OnPaint" ;;
    *) want="" ;;
  esac
  if [ -n "$want" ] && ! grep -q "$want" "$W/$name.log"; then echo "$name: FAILED: no \"$want\" in its stats"; fail=1; fi
  # loopback only (127.0.0.1, ::1); anything else is a socket off the machine
  outside=$(grep -vE '127\.0\.0\.1|\[::1\]|localhost' "$W/$name.sockets" | sort -u)
  if [ -n "$outside" ]; then echo "$name: FAILED: non-loopback sockets:"; echo "$outside" | sed 's/^/  /'; fail=1; fi
  # the profile is the user's only (cookies are protected by file permissions alone)
  if [ -d "$DECKHAND_DATA_DIR/browser" ]; then
    for d in "$DECKHAND_DATA_DIR/browser" "$DECKHAND_DATA_DIR/browser/profile"; do
      m=$(stat -f %Lp "$d")
      [ "$m" = 700 ] || { echo "$name: FAILED: $d is mode $m, want 700"; fail=1; }
    done
  fi
done
for n in browser browser-ring browser-ring-cpu browser-ring-lag browser-drag; do [ -f "$W/$n.log" ] || continue; grep -h "\[browser\] stats" "$W/$n.log" | tail -1 | sed "s/^/$n: /"; done || true
if [ $fail = 1 ]; then echo "browser scene failed"; exit 1; fi
echo "browser scene ok"
