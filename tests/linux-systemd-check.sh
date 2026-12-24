#!/usr/bin/env bash
# The core as an install leaves it on Linux, and as this user's own systemd starts it (crates/deckhand-serve).
#
# Part 1, anywhere: a package as a release has it, installed to a throwaway data folder. That isn't the account's own, so no
# unit is written and systemd isn't asked for anything.
#
# Part 2, --real (GitHub's machine only: it uses the real home, and sudo to have this user's programs go on without a login,
# which Deckhand itself never does): `install` writes the unit, `launch` starts the holder in a scope of its own and the core as
# the unit. The unit restarts, comes back after a crash and stops, and the holder goes on through all of it. A service of the
# first version with the same folders is there from the beginning, and stays as it is.
#
# Usage: tests/linux-systemd-check.sh [--real] [CORE]
#   CORE  the core's program: target/debug/deckhand-core-serve. The others are taken from target/debug.
#         Until that one can serve, part 2 needs the program that plays it, which is the lifecycle test itself:
#         cargo test -p deckhand-serve --test lifecycle --no-run
set -euo pipefail
cd "$(dirname "$0")/.."

real=0
if [ "${1:-}" = --real ]; then real=1; shift; fi
debug=${CARGO_TARGET_DIR:-target}/debug
core=$(realpath "${1:-$debug/deckhand-core-serve}")
unit=deckhand-core-v2.service
old=deckhand-core.service # the first version's
fail() {
	echo "linux-systemd-check: FAIL: $*" >&2
	[ $real = 0 ] || journalctl --user -u $unit --no-pager 2>/dev/null | tail -20 >&2
	exit 1
}
ok() { echo "linux-systemd-check: ok: $*"; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
package=$work/package
mkdir -p "$package/pi"
cp "$core" "$package/deckhand-core-serve"
cp "$debug/deckhand-core" "$debug/deckhand-plugin-host" "$package/"
cp "$debug/deckhand-cli" "$package/deckhand"
cp -R integrations/pi/{extensions,lib,skills,prompts,rules,extensions.json,package.json,README.md} "$package/pi/"
cp -R integrations/claude-code integrations/copilot "$package/"

installed() { # DATA PROGRAM: what an install has to leave
	local folder
	folder=$(dirname "$2")
	[ "$(dirname "$folder")" = "$1/v2/core" ] || fail "install printed $2"
	diff -r "$package" "$folder" || fail "$folder isn't what was installed"
	[ -x "$folder/deckhand-plugin-host" ] || fail "no deckhand-plugin-host that can be run"
	[ -d "$folder/copilot" ] || fail "no copilot/"
	[ "$(readlink "$1/v2/core/current")" = "$(basename "$folder")" ] || fail "current doesn't lead to $folder"
}

# ---- part 1
[ $real = 1 ] || {
	units=$HOME/.config/systemd/user
	before=$(ls -la --time-style=full-iso "$units" 2>/dev/null || true)
	data=$work/data
	serve=$("$package/deckhand-core-serve" install --data "$data")
	installed "$data" "$serve"
	[ "$("$serve" install --data "$data")" = "$serve" ] || fail "the same one again is another version"
	[ "$(find "$data/v2/core" -mindepth 1 -maxdepth 1 -type d | wc -l)" = 1 ] || fail "the same one again left a second copy"
	[ "$(ls -la --time-style=full-iso "$units" 2>/dev/null || true)" = "$before" ] || fail "$units has changed"
	"$serve" check | grep -q '"holder_wire"' || fail "check says $("$serve" check)"
	state=$("$serve" linger) || true
	case $state in on | off | unknown) ok "linger is $state" ;; *) fail "linger says $state" ;; esac
	ok "part 1"
	exit 0
}

# ---- part 2
[ "${CI:-}" = true ] || fail "--real uses the real home and sudo: only on GitHub's machine"
sudo loginctl enable-linger "$(id -un)"
export XDG_RUNTIME_DIR="/run/user/$(id -u)"
for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/bus" ] && break; sleep 0.2; done
[ -S "$XDG_RUNTIME_DIR/bus" ] || fail "this user has no systemd at $XDG_RUNTIME_DIR/bus"

data=$HOME/.local/share/deckhand
run=$HOME/.local/state/deckhand/run
units=$HOME/.config/systemd/user
[ ! -e "$data/v2" ] && [ ! -e "$units/$old" ] || fail "this machine has a Deckhand already"

# the first version: its unit, which runs something, a scope, and files where it has them
mkdir -p "$units" "$data/core/0.32.3-0123456789ab" "$run"
chmod 700 "$run"
printf '[Service]\nType=exec\nExecStart=/bin/sleep 600\n' > "$units/$old"
echo v1 > "$data/core/0.32.3-0123456789ab/deckhand-core-serve"
ln -s 0.32.3-0123456789ab "$data/core/current"
echo v1 > "$run/core.log"
systemctl --user daemon-reload
systemctl --user start $old
systemd-run --user --scope --quiet --collect --unit deckhand-holder-0a1b2c3d -- /bin/sleep 600 &
old_scope=$!
old_pid=$(systemctl --user show -p MainPID --value $old)
of_the_first() { (cd "$data" && find core -printf '%p %m %T@ %l\n' | sort && cat core/0*/*) && stat -c '%Y %a %i' "$units/$old" && cat "$units/$old" "$run/core.log"; }
before=$(of_the_first)

serve=$("$package/deckhand-core-serve" install --data "$data" 2> "$work/notes")
installed "$data" "$serve"
[ ! -s "$work/notes" ] || fail "install says: $(cat "$work/notes")"
[ "$("$serve" linger)" = on ] || fail "linger isn't on"
[ "$(stat -c %a "$units/$unit")" = 644 ] || fail "the unit's mode is $(stat -c %a "$units/$unit")"
[ "$(systemctl --user show -p KillMode --value $unit)" = process ] || fail "systemd reads another unit"

"$serve" launch --run "$run" --data "$data" | tee "$work/said"
pid_of() { systemctl --user show -p MainPID --value $unit; }
is_core() { # that the unit's program is the installed core, and that there is no other one
	[ "$(readlink "/proc/$(pid_of)/exe")" = "$serve" ] || fail "the unit runs $(readlink "/proc/$(pid_of)/exe")"
	[ "$(pgrep -fc "^[^ ]*/deckhand-core-serve serve ")" = 1 ] || fail "not one core: $(pgrep -fa deckhand-core-serve)"
}
systemctl --user is-active --quiet $unit || fail "launch didn't start the unit"
is_core
holder=$(pgrep -f "^[^ ]*/deckhand-core hold --run $run ") || fail "there is no session holder"
[ "$(readlink "/proc/$holder/exe")" = "$(dirname "$serve")/deckhand-core" ] || fail "the holder is $(readlink "/proc/$holder/exe")"
scope=$(grep -oE 'deckhand-v2-holder-[0-9a-f]{8}\.scope' "/proc/$holder/cgroup") || fail "the holder has no scope of its own: $(cat "/proc/$holder/cgroup")"
"$serve" launch --run "$run" --data "$data" | grep -q 'runs already' || fail "a second launch doesn't see the first one's core"
ok "launch starts the unit, and the holder in $scope"

answers() { # LAST: another core than the one with this pid, and it answers
	for _ in $(seq 100); do
		pid=$(pid_of)
		if [ "$pid" != 0 ] && [ "$pid" != "$1" ] && "$serve" launch --run "$run" --data "$data" > "$work/said"; then return; fi
		sleep 0.1
	done
	fail "no other core came: $(cat "$work/said")"
}
last=$(pid_of)
systemctl --user restart $unit
answers "$last"
is_core
last=$(pid_of)
kill -9 "$last"
answers "$last"
is_core
sleep 3 # longer than RestartSec: the holder and systemd both start a core that crashed
is_core
ok "it restarts, and comes back after a crash, always one"

systemctl --user stop $unit
[ "$(systemctl --user show -p Result --value $unit)" = success ] || fail "it didn't stop cleanly"
[ "$(readlink "/proc/$holder/exe")" = "$(dirname "$serve")/deckhand-core" ] || fail "the holder ended with the core"
sleep 1
[ "$(pid_of)" = 0 ] || fail "a core that was stopped came back"
ok "it stops, and the holder goes on"

[ "$(of_the_first)" = "$before" ] || fail "something of the first version has changed: $(diff <(echo "$before") <(of_the_first))"
[ "$(systemctl --user show -p MainPID --value $old)" = "$old_pid" ] || fail "the first version's service was touched"
kill -0 "$old_scope" || fail "the first version's scope was touched"
ok "the first version is as it was"

systemctl --user stop "$scope" $old deckhand-holder-0a1b2c3d.scope
ok "part 2"
