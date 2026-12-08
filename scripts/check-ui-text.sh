#!/bin/sh
# Static UI text-safety check for window Odin files (`src/*.odin`, excluding `*_test.odin`).
#
# Flags bare non-literal `clay.Text*(..., txt(...))` calls that neither:
#   - clip or wrap their text (`clip(`, `clip_path_left(`, `wrap_clip(`, `wrap_long_tokens(`), nor
#   - opt in explicitly via `txt_single(...)` / `txt_wrap(...)` (which signal intentional single-line
#     or wrapped layout with budgeted width), nor
#   - carry an explicit `// ui-text-ok: <reason>` annotation for fixed-width glyphs / counters.
#
#   scripts/check-ui-text.sh [ROOT]
set -eu
ROOT=${1:-$(cd "$(dirname "$0")/.." && pwd)}
cd "$ROOT"

files=""
count=0
for f in src/*.odin; do
  [ -f "$f" ] || continue
  case "$f" in
    *_test.odin) continue ;;
  esac
  files="$files $f"
  count=$((count + 1))
done

if [ "$count" -eq 0 ]; then
  echo "check-ui-text: ok (0 files)"
  exit 0
fi

# shellcheck disable=SC2086
out=$(awk '
  {
    raw = $0
    if (raw ~ /^[[:space:]]*\/\//) next
    if (raw ~ /\/\/[[:space:]]*ui-text-ok:/) next
    code = raw
    sub(/\/\/.*/, "", code)

    # Match clay.Text( or clay.TextDynamic( using bare txt(
    if (code !~ /clay\.Text(Dynamic)?\(/) next
    if (code !~ /[^A-Za-z0-9_]txt\(/) next

    # Extract substring starting after clay.Text( or clay.TextDynamic(
    s = code
    sub(/.*clay\.Text(Dynamic)?\([[:space:]]*/, "", s)

    # String literal first argument (e.g. clay.Text("Label", txt(...)))
    if (s ~ /^"/) next

    # Explicit clipping / wrapping or safe helpers on the call line
    if (code ~ /(^|[^A-Za-z0-9_])(clip|clip_path_left|wrap_clip|wrap_long_tokens|txt_single|txt_wrap)\(/) next

    print FILENAME ":" FNR ": bare non-literal clay.Text*(..., txt(...)): " raw
  }
' $files)

if [ -n "$out" ]; then
  printf '%s\n' "$out" | while IFS= read -r l; do echo "check-ui-text: $l"; done
  echo "check-ui-text: FAILED: clip/wrap non-literal text or use txt_single()/txt_wrap() explicitly"
  exit 1
fi
echo "check-ui-text: ok ($count window files)"
