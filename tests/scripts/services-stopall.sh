#!/bin/sh
# Services, P3: Stop All when the background core quits (deckhand-core-serve; Quit Deckhand and Stop
# All Sessions): tests/scripts/services-scene.py stopall, two services, one ignoring SIGTERM (SIGKILL
# after 10 s). A temp HOME, data dir and runtime dir; stand-in servers only.
# Usage: tests/scripts/services-stopall.sh
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
python3 tests/scripts/services-scene.py stopall
