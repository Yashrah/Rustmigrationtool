# migrate

Port one unit of a Python, JavaScript or TypeScript repository to Rust on your
own machine, with proof that it behaves the same and a measured speedup. No
server, Board or queue.

```
cargo build --release            # from the repository root; binary is target/release/migrate

migrate doctor                                   # what is installed, what is missing
migrate candidates path/to/repo                  # what is worth porting
migrate port path/to/repo --unit fit_within --agent fireworks --target-speedup 20
migrate batch path/to/repo --top 5 --jobs 2      # port the five best candidates, one summary page
migrate verify .migrate/geo-scale-py-fit-within  # repeat the check later, or in CI
migrate bind .migrate/geo-scale-py-fit-within    # Python or Node module around the port, checked and timed from there
```

## What `port` does

1. Runs Discovery on the checkout and takes the unit (the top candidate when
   `--unit` is not given) plus everything it
   depends on inside the repository.
2. Gives a coding agent a task in a work folder (`.migrate/<unit>/`): write
   `cases.jsonl`, a thin `reference/adapter` that calls the original code, and
   a Rust crate exposing `call(case) -> Result<Value, String>`.
3. Checks the result itself. The agent's word is not used:
   - `cargo build --release` and `cargo test --release`;
   - the original and the Rust run on the same cases through timing harnesses
     that `migrate` writes (and rewrites before every check);
   - every output is compared. For Python, `1` and `1.0` are different;
     errors must have the same type name;
   - `--held-out N` (default 200) more cases, derived from the listed ones by
     changing one value each, must match too. The agent never sees them;
   - for Python, the report says which lines of the original the cases never
     execute;
   - only the calls are timed, as the median of at least `--repeat` passes.
4. A failed check goes back to the agent with the differing cases, up to
   `--attempts` times.
5. With `--target-speedup X`, a passing port below the target gets an
   optimize round. The faster version is kept only if every case still
   matches; otherwise the accepted version is restored.
6. Writes `result.json`, `report.html` and `PORT_REPORT.md` (ready to paste
   into a pull request) in the work folder. Exit code 0 only if a port passed.

## Agents

| `--agent` | Runs | Key |
|---|---|---|
| `claude` | `claude -p` | `ANTHROPIC_API_KEY` |
| `codex` | `codex exec` | `CODEX_API_KEY` |
| `fireworks` | built-in agent loop over chat completions; no CLI needed | `FIREWORKS_API_KEY` |
| `droid` | `droid exec` | `FACTORY_API_KEY` |
| `custom` | the JSON array in `AGENT_COMMAND`, prompt on standard input | yours |

Without `--agent` (or `AGENT`), the first available is used: `fireworks` if
`FIREWORKS_API_KEY` is set, `custom` if `AGENT_COMMAND` is set, then an
installed `claude`, `codex` or `droid`. `--model` (or `AGENT_MODEL`) picks
the model. Give a list, `--model small,large`, to make the first attempt with
the first model and each later attempt with the next one, so the cheap model
gets the first try.

The `fireworks` agent talks to any OpenAI-compatible endpoint: set
`FIREWORKS_BASE_URL` to use another one. The model gets five tools (read,
write, replace, list, run a command); writes are confined to the work folder
and reads to the work folder and the source checkout. Commands it runs are not
sandboxed. The default model ID
(`accounts/fireworks/routers/deepseek-v4p1-flash-1017-ultrafast`) comes from
Fireworks' documentation and has not been tried with a real key; the loop is
tested against a stand-in server in `tests/e2e.rs`.

## Limits

- Parity is shown for the cases in `cases.jsonl`, which the agent writes, and
  the held-out cases derived from them. Inputs unlike those are not covered:
  read the cases, or add your own lines and run `migrate verify`.
- Results must be JSON. Non-finite floats and bytes are tagged
  (`{"$float": "nan"}`, `{"$bytes": "<hex>"}`); Python integers beyond 64 bits
  are not compared exactly.
- `bind` builds an extension module for the original's language using cargo
  alone: PyO3 for Python (`call`, `call_many`), napi-rs for JavaScript and
  TypeScript (`call`, `callMany`). Both take the same JSON-style cases as the
  check and raise the original's error types. It does not yet generate a
  function with the original's own signature. For a cheap function the cost
  of crossing into Rust can exceed the gain; `bind` prints the speedup
  measured from the calling language.
- `candidates` ranks by structure (callers, tests, size, no side effects)
  unless the Discovery report has a CPU profile. It lowers units whose
  inputs or results are unlikely to be plain data (functions as arguments,
  framework objects, dates, exception classes, Python code importing packages
  outside a short list of computing modules) and names the reason beside
  each. These are guesses from the signature and imports, not checks.
