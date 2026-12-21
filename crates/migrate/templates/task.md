# Port `__UNIT__` from __LANGUAGE__ to Rust

You are porting one unit of a repository to Rust. A tool, not you, will then
run the original and your port on the same inputs, compare every output and
time both. Your work is accepted only if every case matches.

## Where things are

- Source repository (read only, do not change it): `__REPO__`
- The unit: `__UNIT__` in `__FILE__`, lines __START__-__END__
- Work folder (write only here): `__WORK__`

The unit and the code it depends on inside the repository:

__CLOSURE__

__HAZARDS__

## What to write, all inside the work folder

1. `cases.jsonl`: at least __MIN_CASES__ inputs, one JSON value per line. Take
   real inputs from the repository's tests first, then add edge cases
   (zero, negative, empty, very large, wrong types, anything that makes the
   original raise) and a few hundred generated ones. Generate them with a
   script using a fixed seed and keep the script as `make_cases.__EXT__`.
   The tool also runs inputs you will not see, made by changing one value in
   one of your cases (a number moves by one, flips sign or becomes zero; a
   string loses or gains a character). The port must match on those too, so
   port the behaviour, not the listed cases.
2. `reference/adapter.__EXT__`: __ADAPTER__
   Keep it thin: build the arguments from the case, call the original code,
   and return a JSON-serializable result. Do not reimplement any logic.
3. `rust/src/lib.rs` (and more modules if useful): the port, exposing

   ```rust
   pub fn call(case: &serde_json::Value) -> Result<serde_json::Value, String>
   ```

   which takes the same case and returns the same result as the adapter. When
   the original raises, return `Err` with the name of the error type
   (for example `"ValueError"`). `rust/Cargo.toml` exists; you may add
   dependencies. Do not edit `rust/src/bin/runner.rs` or
   `reference/harness.__EXT__`; they are rewritten before every check.
4. Unit tests in the Rust crate for the main behaviours.

## Rules

- Behaviour first: same results and same error types on every case.
  Integer and float results must be equal, not close.
- Results are compared as JSON. __NUMBERS__ Return a non-finite float as
  `{"$float": "nan"}`, `{"$float": "inf"}` or `{"$float": "-inf"}` and bytes
  as `{"$bytes": "<hex>"}`; the reference harness does the same.
- Then speed: `call` is timed in a loop. Parse the case once, keep the hot
  path free of allocation and string formatting, and avoid generic
  "dynamic value" types where a plain integer or float gives the same
  result for the inputs in range. __TARGET__
- Check yourself before you stop, from the work folder:

  ```
  (cd rust && cargo build --release && cargo test --release)
  __REFERENCE__ cases.jsonl /tmp/expected.jsonl 1
  rust/target/release/runner cases.jsonl /tmp/actual.jsonl 1
  ```

  and compare the two output files.
- Do not commit, push or open a pull request.

__FEEDBACK__
