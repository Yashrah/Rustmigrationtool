#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
mkdir -p "$tmp/execution" "$tmp/bin" "$tmp/work"
cp "$here/execute-task.sh" "$here/task-kind.mjs" "$tmp/execution/"
export REAL_NODE="$(command -v node)" TEST_ROOT="$tmp"
cat > "$tmp/bin/vercel" <<'MOCK'
#!/usr/bin/env bash
printf '%s\n' '{"message":{"text":"Verify end-to-end parity before cutover\n\nhttps://github.com/fork/wagtail @ 1234567890abcdef\n\nVerification units: []","labels":{"task_type":"verify","repo_url":"https://github.com/fork/wagtail"}}}'
MOCK
cat > "$tmp/bin/node" <<'MOCK'
#!/usr/bin/env bash
if [[ "$1" == *execution-controller.mjs ]]; then
  echo verified >> "$TEST_ROOT/verifier-called"
  exit "${VERIFY_EXIT:-1}"
fi
exec "$REAL_NODE" "$@"
MOCK
cat > "$tmp/execution/open-pr.sh" <<'MOCK'
#!/usr/bin/env bash
echo opened >> "$TEST_ROOT/pr-opened"
MOCK
chmod +x "$tmp/bin/vercel" "$tmp/bin/node" "$tmp/execution/open-pr.sh"
export PATH="$tmp/bin:$PATH" BOARD_TASK=task-1 VERIFICATION_ADAPTER=trusted-test-adapter EXECUTION_WORKDIR="$tmp/work"
if VERIFICATION_ADAPTER= bash "$tmp/execution/execute-task.sh"; then
  echo 'Missing adapter incorrectly returned success' >&2
  exit 1
fi
[ ! -e "$tmp/verifier-called" ] || { echo 'Verifier ran without an adapter' >&2; exit 1; }
if VERIFY_EXIT=1 bash "$tmp/execution/execute-task.sh"; then
  echo 'Failed verification incorrectly returned success' >&2
  exit 1
fi
[ -f "$tmp/verifier-called" ]
[ ! -e "$tmp/pr-opened" ] || { echo 'PR opened despite failed verification' >&2; exit 1; }
VERIFY_EXIT=0 bash "$tmp/execution/execute-task.sh"
[ -f "$tmp/pr-opened" ] || { echo 'PR did not open after passed verification' >&2; exit 1; }
echo 'Execution PR gate tests passed'
