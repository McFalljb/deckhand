#!/bin/sh
# Whom does macOS ask about when a program in a Deckhand terminal wants something private (a protected folder, the
# microphone)? It must be the holder, "Deckhand Core", also after the holder became a newer one in place. This starts a
# small holder (examples/responsible.rs), signed as the real one is, and asks macOS who is responsible for what:
#   by launchd     as the launcher does, from nothing: a new signed file under a new label
#   by this shell  as the launcher does if launchd refuses
# each with and without `disclaim`: the program starts itself again and declines that anybody else is responsible for it.
# Then the real `deckhand-core` in both ways, as a launcher starts it. It decides for itself whether it has to decline.
# With a "Deckhand Core.app" of v1 it also checks that the new one meets what macOS noted down with v1's permissions.
#
# It asks for nothing private, so macOS shows no question. The identity only signs: no keychain is changed. The job has a
# throwaway label and is gone at the end; every process ends by itself too.
# Usage: crates/deckhand-holder/tests/responsible.sh [V1-CORE-APP]
set -eu
umask 077
cd "$(dirname "$0")/../../.."
ID="Deckhand Self-Signed"
W=$(mktemp -d /tmp/dh-resp.XXXXXX)
LABEL=dev.deckhand.test.$(od -An -N6 -tx1 /dev/urandom | tr -d ' \n')
DOMAIN=gui/$(id -u)
clean() { launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true; rm -rf "$W"; }
trap clean EXIT
trap 'exit 1' INT TERM HUP
fail=0
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=1; }

rust=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
cargo=cargo
[ "$(rustc --version 2>/dev/null | cut -d' ' -f2)" = "$rust" ] || cargo="devbox run -q -- cargo"
$cargo build --quiet --locked -p deckhand-holder --example responsible --bin deckhand-core

make_app() { # BUNDLE PROGRAM. Always a new one: macOS forgets who a program is when its file is written over
mkdir -p "$1/Contents/MacOS"
cp "$2" "$1/Contents/MacOS/deckhand-core"
cat > "$1/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>deckhand-core</string>
  <key>CFBundleIdentifier</key><string>dev.deckhand.core</string>
  <key>CFBundleName</key><string>Deckhand Core</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSUIElement</key><true/>
</dict></plist>
P
codesign -f -s "$ID" "$1" 2>/dev/null || { echo "responsible: \"$ID\" can't sign (a locked keychain? scripts/make-signing-identity.sh makes one)"; exit 1; }
}
APP="$W/Deckhand Core.app"
make_app "$APP" "${CARGO_TARGET_DIR:-target}/debug/examples/responsible"
REAL="$W/real/Deckhand Core.app"
make_app "$REAL" "${CARGO_TARGET_DIR:-target}/debug/deckhand-core"
BIN="$APP/Contents/MacOS/deckhand-core"

plist() { # PROGRAM ARGUMENT...: the job that starts it
  printf '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0"><dict>\n'
  printf '<key>Label</key><string>%s</string><key>ProgramArguments</key><array>' "$LABEL"
  for a in "$@"; do printf '<string>%s</string>' "$a"; done
  printf '</array>\n<key>StandardErrorPath</key><string>%s</string>\n' "$W/log"
  printf '<key>RunAtLoad</key><true/><key>KeepAlive</key><false/><key>AbandonProcessGroup</key><true/>\n'
  printf '<key>ProcessType</key><string>Interactive</string><key>LimitLoadToSessionType</key><string>Aqua</string>\n</dict></plist>\n'
}

wait_for_end() { # until it has said all, 15 s at most
  n=0
  until grep -q '^end ' "$W/said" 2>/dev/null; do
    n=$((n + 1))
    [ $n -lt 300 ] || { bad "it said only: $(cat "$W/said" "$W/log" 2>/dev/null)"; return 1; }
    sleep 0.05
  done
}

judge() { # NAME WANTED: `own`: always the holder; `other`: somebody else than the holder
  holder=$(sed -n 's/^holder \([0-9]*\) .*/\1/p' "$W/said")
  while read -r what pid whose; do
    case $what in end) continue ;; adopted-*)
      # the holder is dead by now, and its copy goes on: no choice is left, so this is told and not judged
      if [ "$whose" = "$holder" ]; then whose="the holder that is dead"; elif [ "$whose" = "$pid" ]; then whose=itself; else whose="another ($whose)"; fi
      echo "    $1: $what: $whose"; continue ;;
    esac
    if [ "$whose" = "$holder" ]; then got=own; else got=other; fi
    if [ $got = "$2" ]; then ok "$1: $what: $([ $got = own ] && echo the holder || echo not the holder)"; else bad "$1: $what $pid: $whose is responsible, and the holder is $holder"; fi
  done < "$W/said"
  rm -f "$W/said" "$W/log"
}

for how in "" disclaim; do
  plist "$BIN" hold "$W/said" $how > "$W/job.plist"
  launchctl bootstrap "$DOMAIN" "$W/job.plist"
  if wait_for_end; then judge "by launchd${how:+, $how}" own; fi
  launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
  { "$BIN" hold "$W/said" $how 2>"$W/log" || true; } 2>/dev/null # it kills itself, and the shell would say so
  if wait_for_end; then judge "by this shell${how:+, $how}" "$([ -n "$how" ] && echo own || echo other)"; fi
done

answers() { # NAME: whether it listens, and is responsible for itself
  n=0
  until grep -q 'listens on' "$W/run/v2/holder.log" 2>/dev/null; do
    n=$((n + 1))
    [ $n -lt 300 ] || { bad "$1 never came: $(cat "$W/log" "$W/run/v2/holder.log" 2>/dev/null)"; return 0; }
    sleep 0.05
  done
  if grep -q 'deckhand-core\[\([0-9]*\)\]: process \1 is responsible' "$W/run/v2/holder.log"; then ok "$1 is responsible for its children"; else bad "$1: $(cat "$W/run/v2/holder.log")"; fi
}
ends() { # NAME: whether it ended as it was told, and left no socket
  n=0
  while [ -n "$(find "$W/run/v2" -name '*.sock')" ]; do
    n=$((n + 1))
    [ $n -lt 100 ] || { bad "$1 doesn't end"; return 0; }
    sleep 0.05
  done
  if grep -q 'the system tells it to end' "$W/run/v2/holder.log"; then ok "$1 ends when the system says so"; else bad "$1 ended by itself"; fi
  rm -rf "$W/run"
}
mkdir "$W/run" "$W/data"
set -- "$REAL/Contents/MacOS/deckhand-core" hold --run "$W/run" --data "$W/data" "$@"
plist "$1" "$2" "$3" "$4" "$5" "$6" > "$W/job.plist"
launchctl bootstrap "$DOMAIN" "$W/job.plist"
answers "deckhand-core by launchd"
launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
ends "deckhand-core by launchd"
mkdir "$W/run"
"$1" "$2" "$3" "$4" "$5" "$6" </dev/null >"$W/log" 2>&1 &
real=$!
answers "deckhand-core by this shell"
kill -TERM "$real" 2>/dev/null || true
wait "$real" 2>/dev/null || true
ends "deckhand-core by this shell"
shift 6

# macOS notes a permission down with the identifier and the requirement of the code that got it
if [ $# -gt 0 ]; then
  wanted() { codesign -d -r- "$1" 2>/dev/null | sed -n 's/^designated => //p'; }
  if codesign --verify --strict -R "=$(wanted "$1")" "$APP"; then ok "the new core meets v1's requirement: $(wanted "$1")"; else bad "the new core doesn't meet $(wanted "$1")"; fi
  if [ "$(wanted "$1")" = "$(wanted "$APP")" ]; then ok "and has the same one itself"; else bad "its own is $(wanted "$APP")"; fi
  cp -R "$APP" "$W/adhoc.app"
  codesign -f -s - "$W/adhoc.app" 2>/dev/null
  if codesign --verify --strict -R "=$(wanted "$1")" "$W/adhoc.app" 2>/dev/null; then bad "one signed ad hoc meets it too"; else ok "one signed ad hoc doesn't"; fi
else
  echo "responsible: no core of v1 was named, so its requirement isn't compared"
fi
if [ $fail = 1 ]; then echo "responsible: FAILED"; exit 1; fi
echo "responsible: ok"
