# migrate-discovery

Discovery's static analysis as one Rust binary. It parses a checkout with
tree-sitter and writes the same discovery and details documents as the Python
engine in `apps/discovery/engine`, for Python, JavaScript and TypeScript
repositories.

```
cargo build --release
target/release/migrate-discovery <repo_dir> --repo-url URL --commit SHA \
  --out discovery.json --details-out discovery.details.json
```

`--language python|javascript|typescript` picks the analyzer; without it the
most common source language in the checkout is used. The Discovery service
runs this binary when `DISCOVERY_ENGINE` is set to its path, and the Python
engine otherwise.

## Layout

- `src/report.rs`: what an analyzer returns and how it becomes the two documents. Not language-specific.
- `src/python/`: the Python analyzer. It reproduces the Python engine's output.
- `src/ecma/`: the JavaScript and TypeScript analyzer.

A new source language is a new analyzer returning `report::Analysis`, plus a
case in `Language` in `src/lib.rs`.

## Python parity

The Python engine is the reference. `cargo test` checks the Rust analyzer
against its committed example (`apps/discovery/engine/sample_app.discovery.json`).
To check any checkout against the live engine:

```
python3.12 parity/compare.py /path/to/repo
```

The documents were identical, apart from `generatedAt` and the wording of
syntax-error reasons, on Wagtail, Django, Flask, FastAPI, Requests, Celery,
SQLAlchemy, pytest, mypy and CPython's `Lib`. One intended difference:
tree-sitter accepts syntax newer than the Python running the reference engine
(for example t-strings under Python 3.12), so those files are analyzed
instead of skipped.

## JavaScript and TypeScript

- Units: top-level functions, classes, and `const` bindings of functions, including CommonJS `exports.x = function`.
- Dependencies: ES imports, re-exports and `require`, resolved to files in the checkout.
- Tests: `it`/`test` cases in `*.test.*`, `*.spec.*` and test directories, named `<file>::<describe> > <case>`.
- Routes: `app.get("/path", handler)` style calls (Express, Hono, Fastify, Koa) and Next.js `app/**/route` and `pages/api` files.
- Hazards: `loose_equality`, `int32_bitwise`, `parse_number`, `float_format`, `default_sort`, `utf16_string`, `json_format`, `big_int`, `number_precision`, `round_half_up`, `date_time`, `nullish`, `regex`.

Not covered yet: `tsconfig` path aliases, NestJS decorator routes, Vue and
Svelte single-file components, and profiling.

`tests/fixtures/ts-app` is the sample; after an intended change rewrite its
expected reports with `UPDATE_FIXTURES=1 cargo test`, then `pnpm format`.
