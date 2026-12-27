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
# pi_reload_later is sent by the work area's notices alone: another sender, in a panel or in the window's
# own Rust, would keep it, and what is planted below would show nothing
: >"$tmp/out"
grep -rl '"pi_reload_later"' window/defaults/panels window/src window/crates --include='*.js' --include='*.rs' | grep -vx window/defaults/panels/work/notices.js >"$tmp/out" &&
  fail "pi_reload_later has another sender now: plant the faults with a command that has one"
drop_send() { sed 's/"pi_reload_later"/"pi_reload_x"/g' window/defaults/panels/work/notices.js > "$tmp/ui/work/notices.js"; }

fresh; drop_send
drops "a dropped pi_reload_later was not caught" pi_reload_later

fresh; drop_send  # the name survives only in comments, as an id and as an icon
printf '// { type: "pi_reload_later" }\n/* run("pi_reload_later") */\nButton.new("pi_reload_later").icon("pi_reload_later");\n' >> "$tmp/ui/work/notices.js"
drops "a comment, an id or an icon spelling pi_reload_later excused the drop" pi_reload_later

fresh; drop_send  # moved into a file no panel loads
printf 'export const send = { type: "pi_reload_later" };\n' > "$tmp/ui/work/orphan.js"
drops "an action moved to a file nothing loads was accepted" pi_reload_later
grep -q "DEAD: work/orphan.js" "$tmp/out" || fail "a file nothing loads was not named"

fresh; drop_send  # a folder without a panel.json is no panel
mkdir "$tmp/ui/extra"
printf 'export const send = { type: "pi_reload_later" };\n' > "$tmp/ui/extra/main.js"
drops "an action in a folder without a panel.json was accepted" pi_reload_later

fresh  # a panel that is no longer one takes its actions along
rm "$tmp/ui/sidebar/panel.json"
drops "a panel without its panel.json was accepted" machine_remove

fresh; drop_send  # moved into a file a panel imports: it is kept
printf 'export const send = { type: "pi_reload_later" };\n' > "$tmp/ui/work/more.js"
printf 'import { send as more } from "./more.js";\n' >> "$tmp/ui/work/main.js"
check || fail "an action moved to a loaded file was reported as a drop"

fresh  # single quotes are the same reference, and a // in a string is no comment
sed "s/\"pi_reload_later\"/'pi_reload_later'/g; s|^const NONE|const PAGE = \"https://x\"; const NONE|" window/defaults/panels/work/notices.js > "$tmp/ui/work/notices.js"
check || fail "changing quote style was reported as a drop"

fresh  # pi_reload is a key of the state too, which its notice still names: only the command it sends counts
sed 's/{ type: "pi_reload", tab_id: tab.id }/{ tab_id: tab.id }/' window/defaults/panels/work/notices.js > "$tmp/ui/work/notices.js"
grep -q '"pi_reload"' "$tmp/ui/work/notices.js" || fail "the notice no longer names the state's pi_reload: this case shows nothing"
drops "a key of the state excused the drop of pi_reload" pi_reload

fresh; drop_send  # as a key, as a selector and in what a string says
cat >> "$tmp/ui/work/notices.js" <<'JS'
export const no = [{ pi_reload_later: 1 }, { "pi_reload_later": 1 }, (s) => s.pi_reload_later, (s) => s?.["pi_reload_later"], pick(s, ["pi_reload_later"])];
export const said = [`{ type: "pi_reload_later" }`, '{ type: "pi_reload_later" }'];
JS
drops "a key, a selector or the words of a string excused the drop" pi_reload_later

# an import that is only the words of a string, or a comment, loads nothing
for words in 'const words = `&`;' "const words = '&';" '/* & */'; do
  fresh
  sed "s|^import { Notices } from \"./notices.js\";|$words|" window/defaults/panels/work/main.js > "$tmp/ui/work/main.js"
  grep -q '.import { Notices } from "./notices.js";' "$tmp/ui/work/main.js" || fail "the import was not quoted: this case shows nothing"
  drops "an import in $words loaded its file" pi_reload_later
  grep -q "DEAD: work/notices.js" "$tmp/out" || fail "a file that only a string imports was not named"
done

fresh  # what comes after a template in a template, or a quote in a regular expression, is still code
sed '1i\
const odd = [`a ${`don'"'"'t ${1}`} "`, /["'"'"'`]/];
' window/defaults/panels/work/main.js > "$tmp/ui/work/main.js"
check || fail "a template or a regular expression hid the code after it"

# W5-B2 deletes the old UI: nothing of it is read
grep -nE 'ui_host_bridge\.odin|src/actions\.odin|"ui/deckhand' scripts/check-ui-parity.py > "$tmp/out" && fail "it still reads the old UI"
echo "check-ui-parity-test: ok"
