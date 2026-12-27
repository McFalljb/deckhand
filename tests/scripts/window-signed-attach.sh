#!/bin/sh
# The window on v2's link, signed as a build signs it, with a real core and a real session holder (macOS):
# 1. it installs and launches the core that it has beside it, passes that core's check, and shows an empty workspace.
# 2. the core is killed: the holder starts the next one, and the window comes back to that by itself.
# 3. a copy of the window that isn't signed as Deckhand's is refused, and the signed one keeps its link.
# 4. `deckhand shot --attach` draws the same workspace: build/window-signed-attach.png.
# The window is in test mode and out of sight (DECKHAND_QUIET). All of it is in a home of its own under /tmp. The core is the real one
# in deckhand-serve's test program (crates/deckhand-serve/tests/lifecycle), which alone can be told of another account
# than this user's: so nobody reads this user's home, and launchd isn't asked for anything. What it started ends with it, by pid.
# Usage: tests/scripts/window-signed-attach.sh
set -eu
[ "$(uname)" = Darwin ] || { echo "only macOS checks who signed a program"; exit 1; }
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
export PATH="/usr/bin:$PATH"

nice python3 scripts/window_cargo.py build --locked -p deckhand
nice python3 scripts/window_cargo.py --manifest Cargo.toml build --locked -p deckhand-holder
CORE=$(nice python3 scripts/window_cargo.py --manifest Cargo.toml test --locked --no-run -p deckhand-serve --test lifecycle --message-format=json |
  python3 -c 'import json, sys
for line in sys.stdin:
    it = json.loads(line) if line.startswith("{") else {}
    if it.get("executable") and it["target"]["name"] == "lifecycle": print(it["executable"])')

R=$(mktemp -d /private/tmp/dhXXXXXXXX) # (a socket has to fit in 103 bytes)
# The pids of what was started here, by this script or by what it started: each has this very folder in its arguments.
ours() { ps -A -ww -o pid=,args= | R="$R" awk 'index($0, ENVIRON["R"] "/") { print $1 }'; }
cleanup() {
  mkdir -p "$ROOT/build/window-signed-attach"
  cp "$R"/*.log "$RUN"/*.log "$ROOT/build/window-signed-attach/" 2>/dev/null || true
  for _ in $(seq 100); do # (the holder may start a core meanwhile)
    pids=$(ours)
    [ -n "$pids" ] || break
    for pid in $pids; do kill -9 "$pid" 2>/dev/null || true; done
    sleep 0.05
  done
  [ -z "$(ours)" ] || echo "still running: $(ours)"
  chmod -R u+w "$R" && rm -rf "$R"
}
RUN="$R/home/Library/Application Support/Deckhand/run"
trap cleanup EXIT
trap 'exit 1' INT TERM

DATA="$R/home/Library/Application Support/Deckhand"
APP="$R/package/Deckhand Core.app/Contents"
mkdir -p "$DATA" "$APP/MacOS" "$R/signed" "$R/copy"
printf '{"home":"%s","family":"dev.deckhand.test.%s","core":"serves","manager":"none","left_over":[],"limit":45000}' "$R/home" "${R##*/dh}" > "$DATA/stand-in.json"
cp "$CORE" "$APP/MacOS/deckhand-core-serve"
cp target/debug/deckhand-core "$APP/MacOS/deckhand-core"
for name in deckhand deckhand-plugin-host; do cp /usr/bin/true "$APP/MacOS/$name"; done
for name in pi/lib claude-code copilot; do mkdir -p "$APP/Resources/integrations/$name" && echo x > "$APP/Resources/integrations/$name/mark"; done
cat > "$APP/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>deckhand-core</string><key>CFBundleIdentifier</key><string>dev.deckhand.core</string><key>CFBundlePackageType</key><string>APPL</string><key>LSUIElement</key><true/></dict></plist>
PLIST
. scripts/sign.sh
sign_resolve
sign_core_app "$R/package/Deckhand Core.app"

# (the core has no `import-v1` yet, which comes with W5-A: here its answer is given)
cat > "$R/serve" <<SERVE
#!/bin/sh
[ "\$1" = import-v1 ] && echo '{"nothing":{}}' && exit
exec "$APP/MacOS/deckhand-core-serve" "\$@"
SERVE
chmod 755 "$R/serve"
for of in signed copy; do
  cp window/target/debug/deckhand "$R/$of/deckhand"
  cp "$R/serve" "$R/$of/deckhand-core-serve"
  : > "$R/$of/deckhand-core"
done
scripts/sign-window-dev.sh "$R/signed/deckhand"
printf 'wait 300000\nquit_window\n' > "$R/scene.txt"

window() { # signed|copy ARGS...
  of=$1
  shift
  env -i HOME="$R/home" PATH=/usr/bin:/bin SHELL=/bin/sh TMPDIR="$R" DECKHAND_NO_CEF=1 DECKHAND_QUIET=1 DECKHAND_SCRIPT="$R/scene.txt" "$R/$of/deckhand" "$@"
}
connected() { grep -c '^deckhand: connected ' "$R/$1.log" 2>/dev/null || true; }
wait_for() { # LOG TEXT COUNT
  for _ in $(seq 600); do
    [ "$(grep -c "$2" "$R/$1.log" 2>/dev/null || true)" -ge "$3" ] && return 0
    sleep 0.1
  done
  echo "FAILED: no \"$2\" ($3 times) in the $1 window's log:"
  tail -20 "$R/$1.log"
  exit 1
}

window signed > "$R/signed.log" 2>&1 &
wait_for signed '^deckhand: connected ' 1
grep -q '^deckhand: views=[1-9][0-9]* projects=0 sessions=0$' "$R/signed.log" || { echo "FAILED: no empty workspace:"; cat "$R/signed.log"; exit 1; }
echo "ok: the signed window has a link, and an empty workspace"

core() { ps -A -ww -o pid=,args= | R="deckhand-core-serve serve --run $RUN" awk 'index($0, ENVIRON["R"]) { print $1; exit }'; }
FIRST=$(core)
kill -9 "$FIRST"
wait_for signed '^deckhand: connected ' 2
[ "$(core)" != "$FIRST" ] && [ "$(sed -n 's/^deckhand: connected .* core=//p' "$R/signed.log" | sort -u | wc -l)" -eq 2 ] || { echo "FAILED: that isn't another core"; cat "$R/signed.log"; exit 1; }
grep '^deckhand: views=' "$R/signed.log" | tail -1 | grep -q 'projects=0 sessions=0$'
echo "ok: the core was killed, and the window came back to the next one"

window copy > "$R/copy.log" 2>&1 &
wait_for copy '^deckhand: disconnected: ' 1
grep -q "Only Deckhand's own window" "$R/copy.log" || { echo "FAILED: copy disconnected for the wrong reason:"; cat "$R/copy.log"; exit 1; }
[ "$(connected copy)" = 0 ] && [ "$(connected signed)" = 2 ] || { echo "FAILED: the copy was let in, or the signed one lost its link:"; cat "$R/copy.log" "$R/signed.log"; exit 1; }
echo "ok: the copy that isn't signed is refused: $(sed -n 's/^deckhand: disconnected: //p' "$R/copy.log" | head -1)"

mkdir -p "$ROOT/build"
window signed shot --attach "$ROOT/build/window-signed-attach.png" > "$R/shot.log" 2>&1 || { echo "FAILED: no picture:"; cat "$R/shot.log"; exit 1; }
grep -q 'fulls=1, .*workspaces=0, sessions=0' "$R/shot.log" || { echo "FAILED: it shows something else:"; cat "$R/shot.log"; exit 1; }
echo "ok: $(tail -1 "$R/shot.log")"
