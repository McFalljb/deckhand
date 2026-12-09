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
  function strip_comment(line,    i, n, ch, nxt, in_dq, in_bq, esc, res) {
    n = length(line)
    in_dq = 0; in_bq = 0; esc = 0; res = ""
    for (i = 1; i <= n; i++) {
      ch = substr(line, i, 1)
      if (in_dq) {
        res = res ch
        if (esc) { esc = 0 }
        else if (ch == "\\") { esc = 1 }
        else if (ch == "\"") { in_dq = 0 }
      } else if (in_bq) {
        res = res ch
        if (ch == "`") { in_bq = 0 }
      } else {
        nxt = (i < n) ? substr(line, i + 1, 1) : ""
        if (ch == "/" && nxt == "/") break
        if (ch == "\"") in_dq = 1
        else if (ch == "`") in_bq = 1
        res = res ch
      }
    }
    return res
  }

  function paren_delta(s,    i, n, ch, in_dq, in_bq, esc, d) {
    n = length(s)
    in_dq = 0; in_bq = 0; esc = 0; d = 0
    for (i = 1; i <= n; i++) {
      ch = substr(s, i, 1)
      if (in_dq) {
        if (esc) { esc = 0 }
        else if (ch == "\\") { esc = 1 }
        else if (ch == "\"") { in_dq = 0 }
      } else if (in_bq) {
        if (ch == "`") { in_bq = 0 }
      } else {
        if (ch == "\"") in_dq = 1
        else if (ch == "`") in_bq = 1
        else if (ch == "(") d++
        else if (ch == ")") d--
      }
    }
    return d
  }

  function check_call(file, lno, buf, raw, ok,    s) {
    if (ok) return
    if (buf !~ /[^A-Za-z0-9_]txt\(/) return
    s = buf
    sub(/.*clay\.Text(Dynamic)?\([[:space:]]*/, "", s)
    if (s ~ /^"/ || s ~ /^`/) return
    if (buf ~ /(^|[^A-Za-z0-9_])(clip|clip_path_left|wrap_clip|wrap_long_tokens|wrap_long_tokens_with_offset|txt_single|txt_wrap)\(/) return
    print file ":" lno ": bare non-literal clay.Text*(..., txt(...)): " raw
  }

  FNR == 1 {
    if (in_call) {
      check_call(call_file, call_line, call_buf, call_raw, call_ok)
      in_call = 0
    }
  }

  {
    raw = $0
    if (in_call) {
      if (raw ~ /\/\/[[:space:]]*ui-text-ok:/) call_ok = 1
      code = strip_comment(raw)
      call_buf = call_buf " " code
      depth += paren_delta(code)
      if (depth <= 0) {
        check_call(call_file, call_line, call_buf, call_raw, call_ok)
        in_call = 0
      }
      next
    }

    if (raw ~ /^[[:space:]]*\/\//) next
    code = strip_comment(raw)
    if (code !~ /clay\.Text(Dynamic)?\(/) next

    # Slice from clay.Text( / clay.TextDynamic( onward to track parenthesis balance across lines.
    pos = match(code, /clay\.Text(Dynamic)?\(/)
    tail = substr(code, pos)
    call_file = FILENAME
    call_line = FNR
    call_buf = tail
    call_raw = raw
    call_ok = (raw ~ /\/\/[[:space:]]*ui-text-ok:/) ? 1 : 0
    depth = paren_delta(tail)
    if (depth <= 0) {
      check_call(call_file, call_line, call_buf, call_raw, call_ok)
    } else {
      in_call = 1
    }
  }

  END {
    if (in_call) {
      check_call(call_file, call_line, call_buf, call_raw, call_ok)
    }
  }
' $files)

if [ -n "$out" ]; then
  printf '%s\n' "$out" | while IFS= read -r l; do echo "check-ui-text: $l"; done
  echo "check-ui-text: FAILED: clip/wrap non-literal text or use txt_single()/txt_wrap() explicitly"
  exit 1
fi
echo "check-ui-text: ok ($count window files)"
