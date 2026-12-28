#!/bin/sh
# The Linux core's release tarball (docs/DEVELOPING.md "Releases"; docs/plans/background-core.md
# §10.4 M6-L4), built by .github/workflows/release-linux.yml on ubuntu-latest:
#   deckhand-core-X.Y.Z-linux-x86_64.tar.gz, one folder deckhand-core-X.Y.Z-linux-x86_64/ holding
#     deckhand-core-serve, deckhand-core, deckhand-plugin-host and the separate release-cli as deckhand
#     pi/, claude-code/, copilot/, LICENSE and THIRD_PARTY_NOTICES.md
# Regular files and folders only (no links), owner 0:0, modes 0755/0644, sorted, every mtime the
# commit's, gzip without a name or time. It checks the binaries for test hooks
# (scripts/check-release-build.sh) and prints "tarball-sha256 HEX NAME", the line
# scripts/release-linux.sh checks the downloaded artifact against. No key, no secret.
# Usage: scripts/pack-linux.sh X.Y.Z OUT_DIR   (on Linux x86_64, from a clean checkout)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
[ $# = 2 ] || { echo "usage: scripts/pack-linux.sh X.Y.Z OUT_DIR" >&2; exit 2; }
VERSION=$1 OUT=$2
printf %s "$VERSION" | grep -Eq '^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$' ||
  { echo "pack-linux: the version must be X.Y.Z (got '$VERSION')" >&2; exit 2; }
[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || { echo "pack-linux: Linux x86_64 only" >&2; exit 1; }
NAME=deckhand-core-$VERSION-linux-x86_64.tar.gz
TOP=${NAME%.tar.gz}

B=$(mktemp -d "${TMPDIR:-/tmp}/deckhand-pack.XXXXXX")
trap 'rm -rf "$B"' EXIT
trap 'rm -rf "$B"; exit 130' INT TERM
S=$B/$TOP
mkdir -p "$S" "$OUT"
# Use the system linker and its binutils even under devbox: Nix's cc/ld add
# build-machine-only RUNPATHs. Keep the matching assembler for C as well:
# mixing Nix as with the system linker can mislink SQLite's function pointers.
# Cargo must run here to pick up SQLite's flags.
export CC="/usr/bin/cc -B/usr/bin/" CXX="/usr/bin/c++ -B/usr/bin/" AR=/usr/bin/ar CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=/usr/bin/cc
export RUSTFLAGS="-C link-arg=-B/usr/bin/" DECKHAND_VERSION="$VERSION"
cargo build --locked --release -p deckhand-serve -p deckhand-holder -p deckhand-plugin-host
cargo build --locked --profile release-cli -p deckhand-cli
target=${CARGO_TARGET_DIR:-target}
for program in deckhand-core-serve deckhand-core deckhand-plugin-host; do cp "$target/release/$program" "$S/"; done
cp "$target/release-cli/deckhand-cli" "$S/deckhand"
# what pi loads (build.sh's build_pi: its tests stay behind), and the Claude Code plugin
mkdir "$S/pi"
cp -R integrations/pi/extensions integrations/pi/lib integrations/pi/skills integrations/pi/prompts integrations/pi/rules "$S/pi/"
cp integrations/pi/extensions.json integrations/pi/package.json integrations/pi/README.md "$S/pi/"
cp -R integrations/claude-code integrations/copilot "$S/"
[ -s "$S/copilot/plugin.json" ] || { echo "pack-linux: missing copilot/plugin.json" >&2; exit 1; }
cp LICENSE THIRD_PARTY_NOTICES.md "$S/"

scripts/check-release-build.sh --core "$VERSION" linux-x86_64 "$S/deckhand-core-serve" "$S/deckhand-core" "$S/deckhand" "$S/deckhand-plugin-host"
scripts/check-linked-libs.sh "$S"
# regular files and folders only: no link may point out of the tree
ODD=$(find "$S" ! -type f ! -type d)
[ -z "$ODD" ] || { echo "pack-linux: not a file or folder: $ODD" >&2; exit 1; }

EPOCH=$(git log -1 --format=%ct HEAD)
rm -f "$OUT/$NAME"
tar --create --format=gnu --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$EPOCH" \
  --mode='u=rwX,go=rX' -C "$B" -f "$B/archive.tar" -- "$TOP"
gzip -9 -n < "$B/archive.tar" > "$OUT/$NAME"
tar -tvzf "$OUT/$NAME"
SUM=$(sha256sum "$OUT/$NAME" | cut -d' ' -f1)
echo "tarball-sha256 $SUM $NAME"
