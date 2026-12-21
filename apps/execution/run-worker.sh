#!/usr/bin/env bash
# Claims ready migration tasks from the Vercel Board one at a time and runs a coding agent on each.
# Needs: vercel login on the team that owns the board, and the agent chosen by AGENT
# (droid by default) logged in or given its API key; see README.md.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export BOARD_PROFILE="${BOARD_PROFILE:-droid-1}"
channel="${BOARD_CHANNEL:-migrations}"

# --ready only takes tasks you own. Planning posts them as the API's project,
# so pass that owner's actor ID (see 'vercel board actors') in BOARD_FROM.
from_args=()
if [ -n "${BOARD_FROM:-}" ]; then from_args=(--from "$BOARD_FROM"); fi

# Set BOARD_PLAN to a plan_id to take only that plan's tasks, so that runs
# sharing the channel do not take each other's.
plan_args=()
if [ -n "${BOARD_PLAN:-}" ]; then plan_args=(--label "plan_id=$BOARD_PLAN"); fi

# Stops when a task fails, or when nothing is ready for BOARD_WAIT.
while vercel board tasks run --ready "$channel" --label kind=rust-migration \
  ${plan_args[@]+"${plan_args[@]}"} ${from_args[@]+"${from_args[@]}"} --wait "${BOARD_WAIT:-10m}" -- "$here/execute-task.sh"; do :; done
