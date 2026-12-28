#!/bin/sh
# Check a v2 archive and the files chosen by a first install. Use a non-account data
# folder (never a systemd unit) and a script that needs no core or socket.
# Usage: tests/linux-release-check.sh TARBALL X.Y.Z
set -eu
[ $# = 2 ] || { echo "usage: tests/linux-release-check.sh TARBALL X.Y.Z" >&2; exit 2; }
TARBALL=$1 VERSION=$2
NAME=$(basename "$TARBALL")
[ "$NAME" = "deckhand-core-$VERSION-linux-x86_64.tar.gz" ] || { echo "wrong archive name: $NAME" >&2; exit 1; }
TOP=${NAME%.tar.gz}
W=$(mktemp -d "${TMPDIR:-/tmp}/deckhand-release-check.XXXXXX")
trap 'rm -rf "$W"' EXIT
fail() { echo "linux-release-check: $*" >&2; exit 1; }

tar -tzf "$TARBALL" > "$W/names"
while IFS= read -r n; do
  case "$n" in "$TOP"/*|"$TOP") ;; *) fail "a member outside $TOP/: $n" ;; esac
  case "/$n/" in */../*) fail "a member with ..: $n" ;; esac
done < "$W/names"
# GNU tar -tv: the type is the mode's first character, owner/group numeric
tar -tvzf "$TARBALL" --numeric-owner > "$W/long"
awk '{ t = substr($1, 1, 1); if ((t != "-" && t != "d") || $2 != "0/0") { print; bad = 1 } } END { exit bad }' "$W/long" ||
  fail "a member that is not a file or folder owned by 0/0 (above)"
programs="deckhand-core-serve deckhand-core deckhand deckhand-plugin-host"
markers="pi/extensions.json claude-code/.claude-plugin/plugin.json copilot/plugin.json"
for m in $programs $markers LICENSE; do
  grep -qxF "$TOP/$m" "$W/names" || fail "no $TOP/$m"
done
echo "ok: the listing ($(wc -l < "$W/names") members)"

mkdir "$W/x"
tar -xzf "$TARBALL" -C "$W/x"
X=$W/x/$TOP
mkdir "$W/home"
isolated() {
  env -i HOME="$W/home" PATH=/usr/bin:/bin TMPDIR="$W" DECKHAND_SOCKET="$W/not-running.sock" "$@"
}
check_tree() {
  for m in $programs; do
    [ -f "$1/$m" ] && [ -x "$1/$m" ] || fail "no executable $1/$m"
  done
  for m in $markers; do [ -s "$1/$m" ] || fail "missing $1/$m"; done
  [ "$(isolated "$1/deckhand" --version)" = "deckhand $VERSION" ] || fail "wrong CLI version in $1"
  isolated "$1/deckhand-core-serve" check > "$W/check.json"
  python3 -I - "$W/check.json" "$VERSION" <<'PYTHON'
import json, sys
with open(sys.argv[1]) as f:
    check = json.load(f)
if check["version"] != sys.argv[2] or check["target"] != "linux-x86_64":
    sys.exit(f"wrong build: {check}")
required = {"OMIT_LOAD_EXTENSION", "DQS=0", "OMIT_DEPRECATED", "OMIT_SHARED_CACHE", "LIKE_DOESNT_MATCH_BLOBS", "ENABLE_FTS5"}
missing = required.difference(check["sqlite"]["options"])
if missing:
    sys.exit(f"missing SQLite options: {missing}")
PYTHON
}
check_tree "$X"
isolated "$X/deckhand-core-serve" install --data "$W/data" > "$W/installed" 2> "$W/install.err" || { cat "$W/install.err" >&2; fail "install failed"; }
cores=$W/data/v2/core
I=$(realpath "$cores/chosen/current")
[ "${I%/*}" = "$(realpath "$cores")" ] || fail "unexpected installation: $I"
KEY=${I##*/}
[ "${KEY%-*}" = "$VERSION" ] && printf '%s\n' "${KEY##*-}" | grep -Eq '^[0-9a-f]{12}$' || fail "bad version key: $KEY"
[ "$(cat "$W/installed")" = "$I/deckhand-core-serve" ] || fail "install printed $(cat "$W/installed")"
check_tree "$I"
for m in $programs $markers; do cmp "$X/$m" "$I/$m" || fail "$m changed on install"; done
rm -rf "$W/x"
echo 'return 6 * 7' > "$W/check.js"
result=$(isolated "$I/deckhand" do "$W/check.js") || fail "deckhand do failed: $result"
[ "$result" = '{"ok":true,"result":42}' ] || fail "deckhand do: $result"
echo "ok: installed $KEY, all integrations, SQLite options and deckhand do"
