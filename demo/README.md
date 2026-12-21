# Wagtail routing migration demo

![Migration workflow](../docs/migration-workflow.jpg)

## Run

```bash
cd demo
npm install
export FACTORY_API_KEY="your-factory-api-key"
npm start
npm run report
```

To check prerequisites and use an existing env file without printing the key:

```bash
npm run check -- --env-file ../../vercel-sleigh-the-board/.env.local
npm start -- --env-file ../../vercel-sleigh-the-board/.env.local
```

The launcher accepts either `FACTORY_API_KEY` or `FACTORY_VERCEL` from that file.

`python` and `cargo` must be on PATH. Override them with `PYTHON` or `CARGO`. Generated Rust and its dependencies run **locally**, so run this only in an environment suitable for executing generated code. A Vercel Sandbox integration is not implemented.

Optional Board updates:

```bash
export BOARD_SCOPE="your-vercel-team-id"
export BOARD_CHANNEL="migrations"
```

The `vercel` CLI must be installed and authenticated. The demo creates one Board task and posts progress; it does not claim or complete Board tasks. Board errors appear in the run events and do not stop the migration. No Board is created or modified unless `BOARD_SCOPE` is set.

## Data

Each run links its status, agent usage, and events in SQLite to artifacts in `.migration-demo/<run-id>/`.

The default database is `apps/api/migration-jobs.sqlite`; set `DEMO_SQLITE_PATH` to select another local SQLite file. `DEMO_JOB_ID` optionally records an existing job's ID for correlation, but this demo does not claim or change that job. `DEMO_OUTPUT_DIR` changes the artifact directory. This demo does not connect to Turso.

```bash
npm run report -- <run-id>  # omit ID for the latest run
npm test
```

Usage is reported per Factory SDK turn; missing values stay null. Factory tool event IDs and names are saved without full inputs or outputs. The Python model follows the default `Page.route` behavior described in [Wagtail's documentation](https://docs.wagtail.org/en/v5.2.3/reference/pages/model_recipes.html). Custom route overrides and full Wagtail integration are outside this demo. The baseline is captured before Rust generation; a passing comparison covers the sampled cases only.
