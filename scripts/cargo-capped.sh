#!/usr/bin/env bash
# Serializes Cargo and caps its memory: uncapped parallel builds get the whole session OOM-killed.
set -euo pipefail
export CARGO_INCREMENTAL=0
exec flock -o "${XDG_RUNTIME_DIR:-/tmp}/helios-cargo.lock" \
  systemd-run --user --scope --quiet -p MemoryMax=8G -p MemorySwapMax=1G -p CPUQuota=600% \
  nice -n 10 ionice -c3 cargo "$@"
