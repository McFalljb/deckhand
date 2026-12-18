#!/bin/sh
# Services, P3: the "handover" scene of tests/scripts/services-scene.py (its docstring for this scene says
# what it checks). A test-mode core with a temp HOME, data dir and runtime dir; stand-in servers only.
# Usage: tests/scripts/services-handover.sh
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
exec python3 tests/scripts/services-scene.py handover
