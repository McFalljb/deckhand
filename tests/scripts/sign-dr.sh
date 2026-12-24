#!/bin/sh
# The checks of signatures with real ones (crates/deckhand-trust): a checker (tests/sign-dr/) asks who the peer on
# its socket is, for a tiny program that this script signs in several ways:
#   signed with "Deckhand Self-Signed", as the checker is, and the expected identifier: Allow, and its version
#   the same program ad hoc: Wrong_Signer; with another identifier: Wrong_Identity
#   a token from before the peer became another program: No_Code, errSecCSNoSuchCode (-67065)
#   the checker itself ad hoc: a peer's identifier is enough
#   a built Deckhand Core.app, if there is one: it meets the requirement that the checker writes for it
# The identity is only used to sign: nothing in a keychain is made, changed or removed. Without it the ad hoc half
# still runs, and the script fails: what wasn't checked hasn't passed (scripts/make-signing-identity.sh makes one).
# Usage: tests/scripts/sign-dr.sh
set -eu
umask 022
cd "$(dirname "$0")/../.."
ID="Deckhand Self-Signed"
W=$(mktemp -d "${TMPDIR:-/tmp}/sign-dr.XXXXXX")
trap 'rm -rf "$W"' EXIT
fail=0
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=1; }
sign() { codesign -f -s "$@" >/dev/null 2>&1 || { echo "sign-dr: codesign $* failed (a locked keychain? security unlock-keychain)"; exit 1; }; }

rust=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
cargo=cargo
[ "$(rustc --version 2>/dev/null | cut -d' ' -f2)" = "$rust" ] || cargo="devbox run -q -- cargo"
$cargo build --quiet --locked -p deckhand-trust --example sign-dr-check
cp "${CARGO_TARGET_DIR:-target}/debug/examples/sign-dr-check" "$W/check"

cat > "$W/peer.c" <<'C'
#include <unistd.h>
int main(int argc, char **argv) {
    char b = 'x';
    if (write(0, &b, 1) != 1 || read(0, &b, 1) != 1) return 1;
    if (argc > 1) execv(argv[1], argv + 1);
    return 0;
}
C
cat > "$W/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.deckhand.signdr</string>
  <key>CFBundleShortVersionString</key><string>1.2.3</string>
</dict></plist>
P
/usr/bin/cc -o "$W/peer" "$W/peer.c" -Wl,-sectcreate,__TEXT,__info_plist,"$W/Info.plist"

signed() { # IDENTITY IDENTIFIER FROM TO
  cp "$W/$3" "$W/$4"
  sign "$1" -i "$2" "$W/$4"
}
expect() { # WHAT WANT CMD...
  what=$1 want=$2; shift 2
  got=$("$@" 2>&1 | tr '\n' ' ' | sed 's/ *$//') || true
  if [ "$got" = "$want" ]; then ok "$what: $got"; else bad "$what: got \"$got\", want \"$want\""; fi
}

signed - dev.deckhand.signdr.check check check-adhoc
signed - dev.deckhand.signdr peer peer-adhoc
signed - dev.deckhand.other peer peer-adhoc-other
expect "an ad hoc checker's own mode" "Adhoc" "$W/check-adhoc" mode
expect "ad hoc: the identifier is enough" "Allow 1.2.3" "$W/check-adhoc" peer dev.deckhand.signdr "$W/peer-adhoc"
expect "ad hoc: another identifier" "Wrong_Identity 1.2.3" "$W/check-adhoc" peer dev.deckhand.signdr "$W/peer-adhoc-other"

if ! security find-identity -p codesigning 2>/dev/null | grep -qF "\"$ID\""; then
  bad "no \"$ID\" code-signing identity in the keychain: the checks with a certificate did not run"
  exit 1
fi
signed "$ID" dev.deckhand.signdr.check check check-self
signed "$ID" dev.deckhand.signdr peer peer-self
signed "$ID" dev.deckhand.other peer peer-other
expect "the checker's own mode" "SelfSigned" "$W/check-self" mode
expect "a peer signed as we are" "Allow 1.2.3" "$W/check-self" peer dev.deckhand.signdr "$W/peer-self"
expect "the same program ad hoc" "Wrong_Signer 1.2.3" "$W/check-self" peer dev.deckhand.signdr "$W/peer-adhoc"
expect "signed as we are, another identifier" "Wrong_Identity 1.2.3" "$W/check-self" peer dev.deckhand.signdr "$W/peer-other"
expect "a file signed as we are" "Allow" "$W/check-self" file dev.deckhand.signdr "$W/peer-self"
expect "the same file ad hoc" "Wrong_Signer" "$W/check-self" file dev.deckhand.signdr "$W/peer-adhoc"
expect "a file signed as we are, another identifier" "Wrong_Identity" "$W/check-self" file dev.deckhand.signdr "$W/peer-other"
expect "a peer that is another program by now" "Allow 1.2.3 No_Code -67065" "$W/check-self" exec dev.deckhand.signdr "$W/peer-self"

# the requirement as codesign reads it, and against the bundle that build.sh makes
REQ=$("$W/check-self" req dev.deckhand.signdr)
if codesign --verify --strict -R "=$REQ" "$W/peer-self" 2>/dev/null; then ok "codesign agrees: $REQ"; else bad "codesign doesn't agree: $REQ"; fi
if codesign --verify --strict -R "=$REQ" "$W/peer-adhoc" 2>/dev/null; then bad "codesign lets an ad hoc one pass: $REQ"; else ok "and refuses an ad hoc one"; fi
CORE="build/Deckhand.app/Contents/Helpers/Deckhand Core.app"
if [ -d "$CORE" ] && codesign -dvv "$CORE" 2>&1 | grep -qxF "Authority=$ID"; then
  REQ=$("$W/check-self" req dev.deckhand.core)
  if codesign --verify --strict --deep -R "=$REQ" "$CORE"; then ok "$CORE meets $REQ"; else bad "$CORE does not meet $REQ"; fi
  expect "that bundle as a file" "Allow" "$W/check-self" file dev.deckhand.core "$CORE"
  if codesign -dr - "$CORE" 2>&1 | grep -qF "designated => $REQ"; then ok "and it is the bundle's own"; else bad "$CORE's designated requirement is not $REQ"; fi
else
  echo "sign-dr: no $CORE signed with \"$ID\" here, so the bundle itself is not checked"
fi
if [ $fail = 1 ]; then echo "sign-dr: FAILED"; exit 1; fi
echo "sign-dr: ok"
