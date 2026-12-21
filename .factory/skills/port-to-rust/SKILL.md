---
name: port-to-rust
description: Port a Python function, class or module to Rust so that it behaves exactly like the original. Use when a task asks to port, migrate or translate Python code to Rust.
---

# Port Python to Rust

## Instructions

1. Read the Python unit and everything it calls before writing any Rust. Port exactly what the Python does. Never guess its behavior. If the source does not settle a question, stop and ask.
2. Never edit the Python source or its tests. They are the oracle.
3. Write the port in the Rust workspace you were given, one module per Python module, keeping the same function names and boundaries so a mismatch traces back to a line.
4. Correctness comes before style. No `unsafe`. Prefer plain functions, enums and stack values over traits and heap allocation.
5. Port every Python test that covers the unit as a Rust test with the same inputs and expected values. Do not weaken an assertion to make it pass.
6. For each ported function, add a command-line entry that reads one JSON object per line (`{"args": [...], "kwargs": {...}}`) and prints one JSON object per line (`{"result": ...}` or `{"error": {"type": "...", "message": "..."}}`), so the same inputs can be run through Python and Rust.
7. Finish only when `cargo build` and `cargo test` pass in the workspace.

## Where Python and Rust differ

Match Python in each case.

- `round(2.5)` is 2 in Python (halves go to even). Use `round_ties_even`, not `round`.
- `-7 % 3` is 2 and `-7 // 2` is -4 in Python. Rust gives -1 and -3. `rem_euclid` and `div_euclid` match only when the divisor is positive.
- Python integers never overflow. Choose a width on purpose and use checked arithmetic.
- `len()`, indexing and slicing count characters in Python and bytes in Rust. Use `.chars()`.
- `str(1.0)` is `1.0` and `str(1e16)` is `1e+16` in Python. Rust's `{}` prints `1` and `10000000000000000`. Write the formatting by hand.
- `int(x)` on NaN or infinity raises in Python. Rust's `as` cast returns 0 or saturates.
- `1.0 / 0.0` raises in Python and gives `inf` in Rust.
- `dict` keeps insertion order. `HashMap` does not. Use `IndexMap`, `BTreeMap` or a `Vec` of pairs.
- `json.dumps` escapes non-ASCII and uses `, ` and `: ` separators. `serde_json` does neither by default.
- Python's `re` has lookaround and backreferences. The `regex` crate does not.
- The exception type and message are part of the behavior. Map each to an error that carries the same type name and message.

## Lints

Put this in the crate's `Cargo.toml`:

```toml
[lints.rust]
unsafe_code = "forbid"

[lints.clippy]
all = { level = "deny", priority = -1 }
modulo_arithmetic = "warn"
integer_division = "warn"
arithmetic_side_effects = "warn"
string_slice = "warn"
indexing_slicing = "warn"
```
