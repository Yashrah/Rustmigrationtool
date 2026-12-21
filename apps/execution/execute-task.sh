#!/usr/bin/env bash
set -euo pipefail
: "${BOARD_TASK:?BOARD_TASK is not set; run this through 'vercel board tasks run'}"
here="$(cd "$(dirname "$0")" && pwd)"
export BOARD_PROFILE="${BOARD_PROFILE:-droid-1}"
export EXECUTION_WORKDIR="${EXECUTION_WORKDIR:-$here/work/current}"
mkdir -p "$EXECUTION_WORKDIR"
rm -f "$EXECUTION_WORKDIR/verification-passed.json"

export VERIFICATION_TASK_JSON="$(vercel board read "$BOARD_TASK" --json)"
task_info="$(printf '%s' "$VERIFICATION_TASK_JSON" | node "$here/task-kind.mjs")"
kind="${task_info%%$'\n'*}"
export VERIFICATION_SOURCE_COMMIT="${task_info##*$'\n'}"
if [ "$kind" != setup ] && [ -z "${VERIFICATION_ADAPTER:-}" ]; then
  echo "No verification adapter selected for $kind task" >&2
  exit 1
fi
if [ "$kind" != setup ]; then
  node "$here/execution-controller.mjs"
  if [ "$kind" = verify ] && [ -z "${SKIP_PR:-}" ]; then "$here/open-pr.sh"; fi
else
  node "$here/agent.mjs" "$here/worker.md" "$EXECUTION_WORKDIR"
  if [ -f "$EXECUTION_WORKDIR/rust/Cargo.toml" ]; then
    (cd "$EXECUTION_WORKDIR/rust" && cargo build && cargo test)
  else
    echo "No Cargo workspace at $EXECUTION_WORKDIR/rust" >&2
    exit 1
  fi
fi
