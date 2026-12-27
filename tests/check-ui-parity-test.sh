#!/bin/sh
# scripts/check-ui-parity.py: passes on the bundled panels; fails when the window can no longer do an
# action (also when its name survives only in a comment, as an id, an icon or a key of the state, or in a
# file no panel loads, whatever a string says of it); passes when the action moves to a file a panel loads or changes quote style.
set -eu
cd "$(dirname "$0")/.."
python3 -I scripts/check-ui-parity.py >/dev/null
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fresh() { rm -rf "$tmp/ui"; cp -R window/defaults/panels "$tmp/ui"; }
check() { python3 -I scripts/check-ui-parity.py --ui "$tmp/ui" >"$tmp/out"; }
fail() { echo "check-ui-parity: $1" >&2; cat "$tmp/out" >&2; exit 1; }
drops() { check && fail "$1"; grep -q "DROPPED: $2 " "$tmp/out" || fail "$1 (another reason was given)"; }
# goto is sent by the IDE's outline alone: another sender, in a panel or in the window's
# own Rust, would keep it, and what is planted below would show nothing
: >"$tmp/out"
grep -rl '"goto"' window/defaults/panels window/src window/crates --include='*.js' --include='*.rs' | grep -vx window/defaults/panels/ide/outline.js >"$tmp/out" &&
  fail "goto has another sender now: plant the faults with a command that has one"
drop_send() { sed 's/"goto"/"goto_x"/g' window/defaults/panels/ide/outline.js > "$tmp/ui/ide/outline.js"; }

fresh; drop_send
drops "a dropped goto was not caught" goto

fresh; drop_send  # the name survives only in comments, as an id and as an icon
printf '// { type: "goto" }\n/* run("goto") */\nButton.new("goto").icon("goto");\n' >> "$tmp/ui/ide/outline.js"
drops "a comment, an id or an icon spelling goto excused the drop" goto

fresh; drop_send  # moved into a file no panel loads
printf 'export const send = { type: "goto" };\n' > "$tmp/ui/ide/orphan.js"
drops "an action moved to a file nothing loads was accepted" goto
grep -q "DEAD: ide/orphan.js" "$tmp/out" || fail "a file nothing loads was not named"

fresh; drop_send  # a folder without a panel.json is no panel
mkdir "$tmp/ui/extra"
printf 'export const send = { type: "goto" };\n' > "$tmp/ui/extra/main.js"
drops "an action in a folder without a panel.json was accepted" goto

fresh  # a panel that is no longer one takes its actions along
rm "$tmp/ui/sidebar/panel.json"
drops "a panel without its panel.json was accepted" machine_remove

fresh; drop_send  # moved into a file a panel imports: it is kept
printf 'export const send = { type: "goto" };\n' > "$tmp/ui/ide/more.js"
printf 'import { send as more } from "./more.js";\n' >> "$tmp/ui/ide/main.js"
check || fail "an action moved to a loaded file was reported as a drop"

fresh  # single quotes are the same reference, and a // in a string is no comment
sed "s/\"goto\"/'goto'/g; 1s|^|const PAGE = \"https://x\"; |" window/defaults/panels/ide/outline.js > "$tmp/ui/ide/outline.js"
check || fail "changing quote style was reported as a drop"

fresh; drop_send  # as a key, as a selector and in what a string says
cat >> "$tmp/ui/ide/outline.js" <<'JS'
export const no = [{ goto: 1 }, { "goto": 1 }, (s) => s.goto, (s) => s?.["goto"], pick(s, ["goto"])];
export const said = [`{ type: "goto" }`, '{ type: "goto" }'];
JS
drops "a key, a selector or the words of a string excused the drop" goto

# an import that is only the words of a string, or a comment, loads nothing
for words in 'const words = `&`;' "const words = '&';" '/* & */'; do
  fresh
  sed "s|^import { Outline } from \"./outline.js\";|$words|" window/defaults/panels/ide/main.js > "$tmp/ui/ide/main.js"
  grep -q '.import { Outline } from "./outline.js";' "$tmp/ui/ide/main.js" || fail "the import was not quoted: this case shows nothing"
  drops "an import in $words loaded its file" goto
  grep -q "DEAD: ide/outline.js" "$tmp/out" || fail "a file that only a string imports was not named"
done

fresh  # what comes after a template in a template, or a quote in a regular expression, is still code
sed '1i\
const odd = [`a ${`don'"'"'t ${1}`} "`, /["'"'"'`]/];
' window/defaults/panels/ide/main.js > "$tmp/ui/ide/main.js"
check || fail "a template or a regular expression hid the code after it"

# W5-B2 deletes the old UI: nothing of it is read
grep -nE 'ui_host_bridge\.odin|src/actions\.odin|"ui/deckhand' scripts/check-ui-parity.py > "$tmp/out" && fail "it still reads the old UI"
echo "check-ui-parity-test: ok"
