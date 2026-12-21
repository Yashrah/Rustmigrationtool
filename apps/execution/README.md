# Verification in the execution worker

The worker verifies each port, routes, checkpoint and final verify task before settling it. Setup still creates the workspace. Verification captures the original outputs before the execution agent changes Rust; failures go back to that same execution service. After five failed comparisons it requests a human summary and tries to block the Board task. A failed or unsupported verifier never opens a PR.

A configured, **trusted** adapter is required. Point `VERIFICATION_ADAPTER` at an absolute `.mjs` module exporting `prepare(context)` and `compare(context)`. The context includes the Board message and labels, task ID, original fork URL, source commit, checked-out `repo`, `rust`, `workdir`, and assigned `units`.

- `prepare` returns `{ contract, scope, coveredUnits, evidence }`. It should run the source and capture independent expected behavior. All assigned units must be covered.
- `compare` receives the same context plus the captured `baseline` and `attempt`; return `[]` on a match or structured issues such as `{ name, input, expected, actual }`.
- Commands and adapters execute code locally. Select only adapters, repositories and tests appropriate for the worker environment. The worker does not generate adapters or discover executable tests automatically.

## JSONL adapter

`apps/execution/jsonl-adapter.mjs` is one generic adapter. Set `VERIFICATION_ADAPTER` to its absolute path and `VERIFICATION_CONTRACT` to an absolute JSON file. The file has `planId` matching the Board plan label and `tasks` keyed by Board `step`. Provide a separate entry for each non-setup task, including the final verify task:

```json
{
  "planId": "PLAN_ID_FROM_BOARD",
  "tasks": {
    "task-2": {
      "scope": "Behavior of the named unit on these cases",
      "contract": "One JSON request and response per line",
      "coveredUnits": ["module.py::function"],
      "source": { "command": "python", "args": ["{repo}/run_source.py"] },
      "target": { "command": "cargo", "args": ["run", "--quiet", "--manifest-path", "{rust}/Cargo.toml"] },
      "cases": [{ "name": "example", "input": { "value": 2 } }]
    }
  }
}
```

The source command runs in the clone and the target command in the Rust workspace. Each reads one JSON input per line and emits one JSON result per line. Use JSON error objects to compare errors. `{repo}` and `{rust}` expand in arguments; no shell expansion is performed. The example is a contract template: the commands, cases and scope must be supplied for the actual task. A Board task with units absent from `coveredUnits` fails closed. Passing cases are evidence for those cases, not proof of entire-repository equivalence.

Planning now records task type and unit IDs in Board tasks. Older tasks lack that metadata and need a newly generated plan. A verified final task creates a receipt bound to the task, source commit and Rust workspace; `open-pr.sh` rejects a missing or stale receipt. `SKIP_PR` skips opening the PR but does not skip verification.

The worker stores run status, Board task, plan ID, step, source commit, adapter, baseline fingerprint, comparison failures, agent durations and outcomes in `$EXECUTION_WORKDIR/verification.sqlite` (override with `VERIFICATION_SQLITE_PATH`). Individual artifacts are in `$EXECUTION_WORKDIR/verification/<run-id>/`. Factory CLI token counts are not available through this integration and remain null; this is distinct from the standalone demo's SDK-based metrics. A configured adapter, the worker and its local database must be available wherever the execution service runs. This change does not start or deploy that worker.

## Choosing the coding agent

`AGENT` selects the CLI that does the setup, port, repair and failure-summary work. The Board claim, cargo gate, verifier and PR script are the same for all of them. Each CLI uses its own login, or the API key you export before starting the worker.

| `AGENT` | CLI run | API key variable | Overrides |
|---|---|---|---|
| `droid` (default) | `droid exec --auto medium` | `FACTORY_API_KEY` | `DROID_CLI`, `DROID_AUTO` |
| `claude` | `claude -p --permission-mode bypassPermissions` | `ANTHROPIC_API_KEY` | `CLAUDE_CLI` |
| `codex` | `codex exec --sandbox workspace-write` with network access | `CODEX_API_KEY` | `CODEX_CLI` |
| `custom` | `AGENT_COMMAND`, a JSON array such as `["my-agent","run"]` | whatever that CLI reads | |

`AGENT_MODEL` sets the model for any of them (`DROID_MODEL` still works for Droid). Except for Droid, the prompt arrives on standard input and the process starts in `$EXECUTION_WORKDIR`. Droid loads `.factory/` itself; the other agents are pointed at the same porting rules and parity checklist by path. `claude` and `codex` run without per-command approval, so run the worker only where that is acceptable.

Run the focused tests with `node --test apps/execution/verification.test.mjs` and `bash apps/execution/test-worker.sh`.
