#!/bin/sh
set -eu
target=${1:?usage: ROLLBACK.sh <target-copy>}
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cp "$here/BASELINE_p1_p6_results.json" "$target"
