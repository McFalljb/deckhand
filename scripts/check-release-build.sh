#!/bin/sh
# A release build has no test hooks (docs/plans/background-core.md §5.3, "A genuine binary under
# attacker config"; src/core/test_hooks.odin): fails if any binary given holds the name of a hook's
# environment variable (src/core/test_hooks.odin's HOOK_ENV), `--print-token`, the updater's test
# key, or any other `DECKHAND_…` or `PI_DESK_…` (the old names, 0.2.0's rename) name not in ALLOWED
# below (a knob added outside HOOK_ENV, such as a getenv in the CEF shim, is caught too). scripts/release.sh runs it on the app's executables;
# tests/scripts/release-checks.sh tests it.
# The Rust window (--window) is checked another way: it always holds the hooks' names, as the ones it
# never takes from a login shell or passes to a tab (window/crates/deckhand-core-client/src/env.rs),
# and Rust runs its strings together. Its hooks are cargo's test-hooks feature, all or none: it must
# hold nothing of the scene driver only that feature compiles in, nor a knob its CEF shim reads then.
# --core runs only on a locally built program, never a downloaded artifact. The
# Rust CLI has a debug-only timeout knob; the core statically rejects testing/sim
# in release (crates/deckhand-serve/src/main.rs).
# Usage: scripts/check-release-build.sh [--window BINARY] [--core VERSION TARGET SERVE] BINARY...   (run from anywhere; reads src/
# and window/ next to it)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
usage() { echo "usage: scripts/check-release-build.sh [--window BINARY] [--core VERSION TARGET SERVE] BINARY..." >&2; exit 2; }
WINDOW=
if [ "${1:-}" = --window ]; then [ $# -ge 2 ] || usage; WINDOW=$2; shift 2; fi
if [ "${1:-}" = --core ]; then
  [ $# -ge 4 ] || usage
  version=$2 target=$3; shift 3
  about=$("$1" check)
  printf %s "$about" | python3 -I -c '
import json, sys
check = json.load(sys.stdin)
if (check["version"], check["target"]) != tuple(sys.argv[1:]):
    sys.exit(f"check-release-build: wrong build: {check}")
required = {"OMIT_LOAD_EXTENSION", "DQS=0", "OMIT_DEPRECATED", "OMIT_SHARED_CACHE", "LIKE_DOESNT_MATCH_BLOBS", "ENABLE_FTS5"}
missing = required.difference(check["sqlite"]["options"])
if missing:
    sys.exit(f"check-release-build: missing SQLite options: {missing}")
' "$version" "$target"
fi
[ $# -gt 0 ] || [ -n "$WINDOW" ] || usage
NAMES=$(sed -n 's/^[[:space:]]*\.[A-Za-z_]*[[:space:]]*= "\(DECKHAND_[A-Z_]*\)",*$/\1/p' "$ROOT/src/core/test_hooks.odin")
# the list itself must be there: an empty one would pass anything
n=$(printf '%s\n' "$NAMES" | grep -c DECKHAND_ || true)
[ "$n" -ge 20 ] || { echo "check-release-build: found only $n hook names in src/core/test_hooks.odin (HOOK_ENV moved?)" >&2; exit 1; }
TEST_PUB=$(sed -n 's/^.*UPDATE_TEST_PUBLIC_KEY :: "\(.*\)"$/\1/p' "$ROOT/src/core/update_key.odin")
# the source side: every environment read names a known variable, a literal (no "DECKHAND_%s"
# built at run time could pass the allowlist below unseen); test knobs go through hook_env
T=$(mktemp -d "${TMPDIR:-/tmp}/check-release-build.XXXXXX")
trap 'rm -rf "$T"' EXIT
python3 -I "$ROOT/scripts/check-env-reads.py" --rust-words > "$T/words" || { echo "check-release-build: scripts/check-env-reads.py failed (above)" >&2; exit 1; }
# the holder's own test hooks (src/holder/keeper.odin, DECKHAND_TEST_HOOKS): never in a release holder
NAMES="$NAMES
DECKHAND_HOLDER_HOOKS
DECKHAND_TEST_HURRY
DECKHAND_TEST_"

# The only DECKHAND_ and PI_DESK_ names a release binary may hold. None is read to steer what
# Deckhand trusts, where its data lives or what it runs; each is one of (under both names: the
# rename, src/core/env_names.odin, sets and reads the old PI_DESK_ twins until 0.2.0):
#   the bare prefixes: src/core/env_names.odin builds the PI_DESK_ twins and the scrubs drop the
#     names it lists (login_env.odin, app_tab.odin, term.odin), and the embedded guide names
#     `DECKHAND_*` (GUIDE.md, "Release builds")
#   what Deckhand gives its tabs and the CLIs read back as their transport, never read by the app
#     to change itself: SOCKET, TOKEN, CONTROL_TOKEN (pi and control; `deckhand --ctl` reads
#     SOCKET and TOKEN, as Settings › Copy a control token gives them), CLAUDE_TOKEN, CLAUDE_TAB,
#     CLAUDE_ACCOUNT, CODEX_ACCOUNT and NOTES_DIR (read by the tab's own launch shell), CLI, SHOTS_DIR
#     (deckhand-cli reads SOCKET, CLAUDE_TOKEN and SHOTS_DIR: docs/CLAUDE-TABS.md)
#   set for an app tab (APP) and a job run (JOB, RUN, RUN_DIR, SCHEDULED_AT: docs/ATLAS.md)
#   the user's documented workarounds, read by the app: GUI_LAUNCH (=0 turns off the login-shell
#     environment import, docs/DEVELOPING.md) and CEF_SHARED_TEXTURE (=0 the slower CPU paint
#     path, docs/BROWSER.md); src/core/test_hooks.odin says why they stay
#   the holder's own re-exec marker, _DECKHAND_RESPONSIBLE (src/holder/spawn.odin: it sets it with
#     its pid before re-execing itself to disclaim TCC responsibility, and reads it back; it
#     steers nothing else); seen as DECKHAND_RESPONSIBLE now that DECKHAND_ names are scanned
#   DECKHAND_SUCCESSOR_SECRET: the key of the ready handshake's entry that carries a handover's
#     successor secret to a new core (src/holder/detach.odin); taken out, never an environment read
#   DECKHAND_STATUSLINE_DEPTH: `deckhand statusline` sets it for the user's own status line and
#     prints nothing when it finds it set (a copy of Deckhand's in their settings would run itself
#     forever; tools/deckhand-cli/statusline.odin); it steers nothing else
#   DECKHAND_STATUSLINE_USER: a Claude tab's own status line command (its user's settings) set at
#     its start, which `deckhand statusline` runs only when Deckhand does not answer
#   DECKHAND_AGY_ACP: set to 1 by pi's Antigravity ACP provider (integrations/pi/lib/agy-accounts.ts)
#     so the shared agy-plugin hooks no-op instead of double-injecting alongside pi
#   DECKHAND_AGY_FIRST: per-session deny-list file path set by pi's Antigravity ACP provider
#     (integrations/pi/lib/agy-accounts.ts) for the deckhand-first PreToolUse hook
#   DECKHAND_AGY_MANAGED_ONLY: set to 1 when library managed_only opt-in is enabled so managed
#     Antigravity profiles skip linking ~/.gemini skills and rules (never touches inPlace folders)
#   DECKHAND_NO_TOOLS: set to 1 on Atlas tool-less background runs (review, synthesis, investigate)
#     so agy's approval gate refuses every action
#   DECKHAND_WORKER_BRIEF_FILE: per-session 0600 read-only brief file path published by pi's
#     memory extension for detached async subagent children (integrations/pi/extensions/memory/index.ts);
#     never read by the Deckhand app binary (only named in the embedded GUIDE.md)
#   DECKHAND_PREV, DECKHAND_STEPS_DIR: set for a job's script step (the step before's output, the
#     run's steps/ folder: src/core/jobs_script.odin, docs/ATLAS.md §3.9); never read by Deckhand,
#     and no PI_DESK_ twins
#   DECKHAND_PI_DIR: the folder of Deckhand's pi integration that a pi tab's -e paths are in
#     (src/core/pi_integration.odin: through <data>/core/current), set for the tab and read only
#     by the integration (integrations/pi/lib/integration-dir.ts); never read by the app. Not
#     DECKHAND_PI_INTEGRATION_DIR: a name holding a hook's (DECKHAND_PI_INTEGRATION) fails above
#   DECKHAND_TOOLS_OFF: omitted tool ids (JSON array; never paths or contents) for the pi
#     integration only. ["*"] on catalog read failure. Absent outside Deckhand: no catalog filter.
#   DECKHAND_PI_SKILL_DIRS: core sets checked pi profile skill directories (including Notes-only
#     selections) for the integration; never read by core itself
#   DECKHAND_SCRATCH: a pi session's private scratch folder, made and exported by pi's
#     guardrails (integrations/pi/lib/guardrails.ts) for that session's shells; never read by the
#     Deckhand app binary (only named in the embedded GUIDE.md)
#   DECKHAND_EXPECT_CWD, DECKHAND_EXPECT_DEV_INO: set on isolated Fix Session pi tab launches for
#     the post-login-profile shell guard (EXPECT_CWD_SH in src/core/commands.odin), immediately unset
#     before execing pi; never read by Deckhand itself, and no PI_DESK_ twins
ALLOWED_SUFFIXES="SOCKET TOKEN CONTROL_TOKEN MOD_TOKEN CLAUDE_TOKEN CLAUDE_TAB CLAUDE_ACCOUNT CODEX_ACCOUNT NOTES_DIR CLI SHOTS_DIR APP JOB RUN RUN_DIR SCHEDULED_AT GUI_LAUNCH CEF_SHARED_TEXTURE"
ALLOWED="DECKHAND_
PI_DESK_
DECKHAND_RESPONSIBLE
DECKHAND_SUCCESSOR_SECRET
DECKHAND_STATUSLINE_DEPTH
DECKHAND_STATUSLINE_USER
DECKHAND_AGY_ACP
DECKHAND_AGY_FIRST
DECKHAND_AGY_MANAGED_ONLY
DECKHAND_NO_TOOLS
DECKHAND_COPILOT_SESSION
DECKHAND_WORKER_BRIEF_FILE
DECKHAND_PI_DIR
DECKHAND_PI_SKILL_DIRS
DECKHAND_TOOLS_OFF
DECKHAND_PREV
DECKHAND_STEPS_DIR
DECKHAND_SCRATCH
DECKHAND_EXPECT_CWD
DECKHAND_EXPECT_DEV_INO
DECKHAND_INSTRUCTIONS_FILE
DECKHAND_OUT"
for x in $ALLOWED_SUFFIXES; do ALLOWED="$ALLOWED
DECKHAND_$x
PI_DESK_$x"; done
# a hook name may never be allowed (a slip here would hide one)
for s in $NAMES; do
  if printf '%s\n' "$ALLOWED" | grep -qxF -- "$s"; then
    echo "check-release-build: $s is both a hook (src/core/test_hooks.odin) and allowed here" >&2
    exit 1
  fi
done

# An optimised build keeps some strings it compares against as 16-byte pieces at 16-byte aligned
# offsets (__literal16), run on into the next piece. Only these pieces, of allowed names, pass:
#   DECKHAND_SUCCESS  DECKHAND_SUCCESSOR_SECRET
#   PI_DESK_CEF_SHAR  PI_DESK_CEF_SHARED_TEXTURE
#   DECKHAND_CEF_SHA  DECKHAND_CEF_SHARED_TEXTURE
#   DECKHAND_CODEX_A  DECKHAND_CODEX_ACCOUNT (not DECKHAND_CODEX_CMD or _BIN, the hooks)
# A new one fails the release: check it is a piece of an allowed name, never a hook's, then add it.
PIECES="DECKHAND_SUCCESS PI_DESK_CEF_SHAR DECKHAND_CEF_SHA DECKHAND_CODEX_A"
piece16() { # OFFSET MATCH: a run of listed pieces, ending in non-name bytes or an allowed name
  o=$1 p=$2
  while [ $((o % 16)) = 0 ]; do
    c=$(printf '%s' "$p" | cut -c1-16)
    case " $PIECES " in *" $c "*) ;; *) return 1 ;; esac
    p=${p#"$c"} o=$((o + 16))
    case $p in DECKHAND_*|PI_DESK_*) ;; *) return 0 ;; esac
    printf '%s\n' "$ALLOWED" | grep -qxF -- "$p" && return 0
  done
  return 1
}

# An x86-64 build (the Linux tarball) can load an 8-byte string it compares against as the
# immediate of `movabs r64, imm64` (REX.W 48/49, then B8-BF), followed by the next instruction's
# bytes, which may look like a name's tail (PI_DESK_ then `48 39` = "H9"). That match passes only
# when its first 8 bytes are themselves an allowed name (only PI_DESK_ is that short) and the rest
# is the start of an instruction, not a name: a REX prefix (H-O) and at most 2 bytes more.
imm64() { # OFFSET MATCH BINARY
  [ "$1" -ge 2 ] || return 1
  case "$(printf '%s' "$2" | cut -c9-)" in [H-O]|[H-O]?|[H-O]??) ;; *) return 1 ;; esac
  op=$(dd if="$3" bs=1 skip=$(($1 - 2)) count=2 2>/dev/null | od -An -tx1 | tr -d ' \n')
  case "$op" in 48b[89a-f]|49b[89a-f]) ;; *) return 1 ;; esac
  printf '%s\n' "$ALLOWED" | grep -qxF -- "$(printf '%s' "$2" | cut -c1-8)"
}

# One pass over each binary (a release's are tens of MB; a grep per name took 10 s on the app's):
# every DECKHAND_ and PI_DESK_ name in it, OFFSET:NAME. A hook name is DECKHAND_ and name
# characters only, so wherever it lies in the binary it lies inside one of those names (a name
# found runs on over every name character): it is in the binary exactly when it is a substring of
# one of them.
printf '%s\n' "$NAMES" > "$T/hooks"
printf '%s\n' "$ALLOWED" > "$T/allowed"
fail=0
if [ -n "$WINDOW" ]; then
  DRIVER='ASSERT FAILED'
  LC_ALL=C grep -qF -- "$DRIVER" "$ROOT/window/src/autotest.rs" && grep -q '^#\[cfg(feature = "test-hooks")\]$' "$ROOT/window/src/main.rs" ||
    { echo "check-release-build: window/src/autotest.rs no longer prints $DRIVER, or is no longer behind test-hooks: what marks a test build of the window?" >&2; exit 1; }
  if [ ! -f "$WINDOW" ]; then
    echo "check-release-build: no file $WINDOW" >&2; fail=1
  else
    # a C string (the shim's getenv) is a whole printable run; a Rust one runs on into the next
    # (macOS `strings -a` skips non-section trailing bytes; raw `grep -aoE` scans the entire file)
    rc=0
    LC_ALL=C grep -aoE '[ -~]{4,}' "$WINDOW" > "$T/strings" || rc=$?
    if [ "$rc" -gt 1 ]; then
      echo "check-release-build: grep failed on $WINDOW (exit $rc)" >&2
      exit 1
    fi
    for s in "$DRIVER" ${TEST_PUB:+"$TEST_PUB"}; do
      LC_ALL=C grep -qF -- "$s" "$T/strings" || continue
      echo "check-release-build: $WINDOW holds \"$s\": the window was built with its test-hooks feature (build it with DECKHAND_RELEASE=1 ./build.sh)" >&2
      fail=1
    done
    for s in DECKHAND_CEF_SPARE DECKHAND_CEF_NETLOG; do
      LC_ALL=C grep -qxF -- "$s" "$T/strings" || continue
      echo "check-release-build: $WINDOW reads $s: its CEF shim was built without DH_RELEASE" >&2
      fail=1
    done
  fi
fi
for bin in "$@"; do
  [ -f "$bin" ] || { echo "check-release-build: no file $bin" >&2; fail=1; continue; }
  # (lower case too: no knob slips past as DECKHAND_x; never pipe grep into sort under sh -e:
  # a failed or signalled grep must fail closed, not produce an empty match list)
  rc=0
  LC_ALL=C grep -aobE '(DECKHAND|PI_DESK)_[A-Za-z0-9_]*' "$bin" > "$T/raw" || rc=$?
  if [ "$rc" -gt 1 ]; then
    echo "check-release-build: grep failed on $bin (exit $rc)" >&2
    exit 1
  fi
  LC_ALL=C sort -u "$T/raw" > "$T/found"
  LC_ALL=C awk 'NR == FNR { h[$0] = 1; next } { name = substr($0, index($0, ":") + 1); for (n in h) if (index(name, n)) hit[n] = 1 } END { for (n in hit) print n }' "$T/hooks" "$T/found" > "$T/hit"
  for s in $NAMES hook_env --print-token $TEST_PUB; do
    case "$s" in DECKHAND_*) grep -qxF -- "$s" "$T/hit" ;; *) LC_ALL=C grep -aqF -- "$s" "$bin" ;; esac || continue
    echo "check-release-build: $bin holds \"$s\": a test hook in a release build (build it with DECKHAND_RELEASE=1 ./build.sh)" >&2
    fail=1
  done
  # Rust stores literals without terminators, in no fixed order. Check every
  # prefix, and let another source literal follow an allowed name (even the
  # bare scrub prefix). Never consume an unknown suffix such as _OVERRIDE.
  LC_ALL=C awk '
    FILENAME == ARGV[1] { ok[$0] = 1; next }
    FILENAME == ARGV[2] { literal[$0] = 1; next }
    function allowed(word, name, i, j, end, starts, part) {
      if (word in ok) return 1
      # Track possible boundaries. The entire run must be accounted for,
      # except prose after a complete name or another literal.
      for (name in ok) if (index(word, name) == 1) starts[length(name) + 1] = (name !~ /_$/)
      end = length(word) + 1
      for (i = 1; i < end; i++) {
        if (!(i in starts)) continue
        if (starts[i] && substr(word, i) ~ /^[A-Z]?[a-z]/) return 1
        for (j = i + 2; j <= end; j++) {
          part = substr(word, i, j - i)
          if (!starts[i] && part ~ /^[A-Z0-9_]+$/) continue
          if (part in literal) starts[j] = 1
        }
      }
      return (end in starts)
    }
    {
      word = substr($0, index($0, ":") + 1)
      while (match(substr(word, 2), /(DECKHAND|PI_DESK)_/)) {
        if (!allowed(substr(word, 1, RSTART))) { print; next }
        word = substr(word, RSTART + 1)
      }
      if (!allowed(word)) print
    }' "$T/allowed" "$T/words" "$T/found" > "$T/unknown"
  # shellcheck disable=SC2013 # OFFSET:NAME, never a space in it
  for m in $(cat "$T/unknown"); do
    off=${m%%:*} s=${m#*:}
    piece16 "$off" "$s" && continue
    imm64 "$off" "$s" "$bin" && continue
    printf '%s\n' "$NAMES" | grep -qxF -- "$s" && continue # reported above
    echo "check-release-build: $bin holds \"$s\": not a hook in src/core/test_hooks.odin, nor allowed in scripts/check-release-build.sh (a test or development knob? compile it out of release builds)" >&2
    fail=1
  done
done
[ $fail = 0 ] || exit 1
n=$(($# + ${WINDOW:+1}+0))
echo "check-release-build: no test hooks in $n binar$( [ $n = 1 ] && echo y || echo ies)"
