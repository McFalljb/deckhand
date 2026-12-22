#!/bin/sh
# scripts/check-ui-parity.py: passes on the bundled panels; fails when the window can no longer do an
# action (also when its name survives only in a comment, as an id or an icon, or in a file no panel
# loads); passes when the action moves to a file a panel loads or changes quote style.
set -eu
cd "$(dirname "$0")/.."
python3 -I scripts/check-ui-parity.py >/dev/null
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fresh() { rm -rf "$tmp/ui"; cp -R window/defaults/panels "$tmp/ui"; }
check() { python3 -I scripts/check-ui-parity.py --ui "$tmp/ui" >"$tmp/out"; }
fail() { echo "check-ui-parity: $1" >&2; cat "$tmp/out" >&2; exit 1; }
drops() { check && fail "$1"; grep -q "DROPPED: $2 " "$tmp/out" || fail "$1 (another reason was given)"; }
# comments_send_now is sent by the work area's notices alone
drop_send() { sed 's/"comments_send_now"/"comments_send_x"/g' window/defaults/panels/work/notices.js > "$tmp/ui/work/notices.js"; }

fresh; drop_send
drops "a dropped comments_send_now was not caught" comments_send_now

fresh; drop_send  # the name survives only in comments, as an id and as an icon
printf '// { type: "comments_send_now" }\n/* run("comments_send_now") */\nButton.new("comments_send_now").icon("comments_send_now");\n' >> "$tmp/ui/work/notices.js"
drops "a comment, an id or an icon spelling comments_send_now excused the drop" comments_send_now

fresh; drop_send  # moved into a file no panel loads
printf 'export const send = { type: "comments_send_now" };\n' > "$tmp/ui/work/orphan.js"
drops "an action moved to a file nothing loads was accepted" comments_send_now
grep -q "DEAD: work/orphan.js" "$tmp/out" || fail "a file nothing loads was not named"

fresh; drop_send  # a folder without a panel.json is no panel
mkdir "$tmp/ui/extra"
printf 'export const send = { type: "comments_send_now" };\n' > "$tmp/ui/extra/main.js"
drops "an action in a folder without a panel.json was accepted" comments_send_now

fresh  # a panel that is no longer one takes its actions along
rm "$tmp/ui/jobs/panel.json"
drops "a panel without its panel.json was accepted" job_run_now

fresh; drop_send  # moved into a file a panel imports: it is kept
printf 'export const send = { type: "comments_send_now" };\n' > "$tmp/ui/work/more.js"
printf 'import { send as more } from "./more.js";\n' >> "$tmp/ui/work/main.js"
check || fail "an action moved to a loaded file was reported as a drop"

fresh  # single quotes are the same reference, and a // in a string is no comment
sed "s/\"comments_send_now\"/'comments_send_now'/g; s|^const NONE|const PAGE = \"https://x\"; const NONE|" window/defaults/panels/work/notices.js > "$tmp/ui/work/notices.js"
check || fail "changing quote style was reported as a drop"

# W5-B2 deletes the old UI: nothing of it is read
grep -nE 'ui_host_bridge\.odin|src/actions\.odin|"ui/deckhand' scripts/check-ui-parity.py > "$tmp/out" && fail "it still reads the old UI"
echo "check-ui-parity-test: ok"
