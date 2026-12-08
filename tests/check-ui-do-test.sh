#!/bin/sh
# Tests scripts/check-ui-do.sh on synthetic temp repos (passes on clean/opt-out/test files,
# fails on unchecked fire-and-forget mutating ui_do calls).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/check-ui-do-test.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/src"

# 1. Clean UI-only ui_do (single + multiline) + checked mutating ui_do_checked + opt-out + test file ignored -> pass
cat >"$TMP/src/good.odin" <<'EOF'
package main
foo :: proc() {
	ui_do(core.Set_Focus{""})
	ui_do(
		core.Focus_Tab{1},
	)
	ui_do_checked(core.Job_Run_Now{job = "j"}, "Run now")
	ui_do(core.Add_Project{cwd = "/tmp"}) // ui-do-ok: explicit opt-out
	ui_do( // ui-do-ok: explicit multiline opt-out
		core.Add_Project{cwd = "/tmp"},
	)
}
EOF
cat >"$TMP/src/foo_test.odin" <<'EOF'
package main
bar :: proc() {
	ui_do(core.Job_Run_Now{job = "j"})
}
EOF
"$ROOT/scripts/check-ui-do.sh" "$TMP" >/dev/null

# 2. Unchecked single-line mutating ui_do -> must fail
cat >"$TMP/src/bad.odin" <<'EOF'
package main
baz :: proc() {
	ui_do(core.Job_Run_Now{job = "j"})
}
EOF
if "$ROOT/scripts/check-ui-do.sh" "$TMP" >/dev/null 2>&1; then
  echo "check-ui-do-test: FAILED: expected bad.odin to be rejected"
  exit 1
fi
rm -f "$TMP/src/bad.odin"

# 3. Unchecked mutating ui_do with space before '(' -> must fail
cat >"$TMP/src/bad_space.odin" <<'EOF'
package main
baz_space :: proc() {
	ui_do (core.Job_Run_Now{job = "j"})
}
EOF
if "$ROOT/scripts/check-ui-do.sh" "$TMP" >/dev/null 2>&1; then
  echo "check-ui-do-test: FAILED: expected bad_space.odin to be rejected"
  exit 1
fi
rm -f "$TMP/src/bad_space.odin"

# 4. Unchecked multiline mutating ui_do -> must fail
cat >"$TMP/src/bad_multiline.odin" <<'EOF'
package main
baz_ml :: proc() {
	ui_do(
		// comment between paren and command
		core.Job_Run_Now{job = "j"},
	)
}
EOF
if "$ROOT/scripts/check-ui-do.sh" "$TMP" >/dev/null 2>&1; then
  echo "check-ui-do-test: FAILED: expected bad_multiline.odin to be rejected"
  exit 1
fi
rm -f "$TMP/src/bad_multiline.odin"

echo "check-ui-do-test: ok"
