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
# files_refresh is exposed by the overlays palette alone: another panel sender or menu/key entry
# would keep it, and what is planted below would show nothing
: >"$tmp/out"
grep -rl '\bfiles_refresh\b' window/defaults/panels window/defaults/keys.json window/src/menubar.rs --include='*.js' --include='*.json' --include='*.rs' | grep -vx window/defaults/panels/overlays/model.js >"$tmp/out" &&
  fail "files_refresh has another entry point now: plant the faults with an action that has one"
drop_send() { sed 's/files_refresh:/files_refresh_x:/g' window/defaults/panels/overlays/model.js > "$tmp/ui/overlays/model.js"; }

fresh; drop_send
drops "a dropped files_refresh was not caught" files_refresh

fresh; drop_send  # the name survives only in comments, as an id and as an icon
printf '// { type: "files_refresh" }\n/* run("files_refresh") */\nButton.new("files_refresh").icon("files_refresh");\n' >> "$tmp/ui/overlays/model.js"
drops "a comment, an id or an icon spelling files_refresh excused the drop" files_refresh

fresh; drop_send  # moved into a file no panel loads
printf 'export const go = () => run("files_refresh");\n' > "$tmp/ui/overlays/orphan.js"
drops "an action moved to a file nothing loads was accepted" files_refresh
grep -q "DEAD: overlays/orphan.js" "$tmp/out" || fail "a file nothing loads was not named"

fresh; drop_send  # a folder without a panel.json is no panel
mkdir "$tmp/ui/extra"
printf 'export const go = () => run("files_refresh");\n' > "$tmp/ui/extra/main.js"
drops "an action in a folder without a panel.json was accepted" files_refresh

fresh; drop_send  # a panel that is no longer one takes its actions along
printf 'export const go = () => run("files_refresh");\n' >> "$tmp/ui/overlays/main.js"
rm "$tmp/ui/overlays/panel.json"
drops "a panel without its panel.json was accepted" files_refresh

fresh; drop_send  # moved into a file a panel imports: it is kept
printf 'export const go = () => run("files_refresh");\n' > "$tmp/ui/overlays/more.js"
printf 'import { go as more } from "./more.js";\n' >> "$tmp/ui/overlays/main.js"
check || fail "an action moved to a loaded file was reported as a drop"

fresh; drop_send  # single quotes are the same reference, and a // in a string is no comment
printf "const PAGE = \"https://x\"; export const go = () => run('files_refresh');\n" >> "$tmp/ui/overlays/model.js"
check || fail "changing quote style was reported as a drop"

fresh; drop_send  # as a key, as a selector and in what a string says
cat >> "$tmp/ui/overlays/model.js" <<'JS'
export const no = [{ files_refresh: 1 }, { "files_refresh": 1 }, (s) => s.files_refresh, (s) => s?.["files_refresh"], pick(s, ["files_refresh"])];
export const said = [`run("files_refresh")`, 'run("files_refresh")'];
JS
drops "a key, a selector or the words of a string excused the drop" files_refresh

# an import that is only the words of a string, or a comment, loads nothing
for words in 'const words = `&`;' "const words = '&';" '/* & */'; do
  fresh; drop_send
  printf 'export const go = () => run("files_refresh");\n' > "$tmp/ui/overlays/only.js"
  printf 'import { go } from "./only.js";\n' >> "$tmp/ui/overlays/main.js"
  sed "s|^import { go } from \"./only.js\";|$words|" "$tmp/ui/overlays/main.js" > "$tmp/ui/overlays/main.js.new"
  mv "$tmp/ui/overlays/main.js.new" "$tmp/ui/overlays/main.js"
  grep -q 'from "./only.js";' "$tmp/ui/overlays/main.js" && grep -q 'const words\|/\*' "$tmp/ui/overlays/main.js" || fail "the import was not quoted: this case shows nothing"
  drops "an import in $words loaded its file" files_refresh
  grep -q "DEAD: overlays/only.js" "$tmp/out" || fail "a file that only a string imports was not named"
done

fresh  # what comes after a template in a template, or a quote in a regular expression, is still code
sed '1i\
const odd = [`a ${`don'"'"'t ${1}`} "`, /["'"'"'`]/];
' window/defaults/panels/ide/main.js > "$tmp/ui/ide/main.js"
check || fail "a template or a regular expression hid the code after it"

# W5-B2 deletes the old UI: nothing of it is read
grep -nE 'ui_host_bridge\.odin|src/actions\.odin|"ui/deckhand' scripts/check-ui-parity.py > "$tmp/out" && fail "it still reads the old UI"
echo "check-ui-parity-test: ok"
