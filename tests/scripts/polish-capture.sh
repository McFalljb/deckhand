#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
. tests/scripts/fresh-build.sh
exec python3 -B tools/polish-capture/capture.py "$@"
