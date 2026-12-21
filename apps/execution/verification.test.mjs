import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdir, mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runGate } from "./execution-controller.mjs";
import * as jsonl from "./jsonl-adapter.mjs";
import { checkReceipt, writeReceipt } from "./receipt.mjs";
import { compareVerification, loadAdapter, prepareVerification } from "./verifier.mjs";

function harness(outcomes) {
  const calls = [];
  return {
    calls,
    options: {
      async compare(attempt) {
        calls.push(["compare", attempt]);
        const next = outcomes[attempt - 1];
        if (next instanceof Error) throw next;
        return next;
      },
      async repair(attempt, feedback) {
        calls.push(["repair", attempt, feedback]);
      },
      async summarize(history) {
        calls.push(["summary", history.length]);
        return "Needs review";
      },
      async notify(message) {
        calls.push(["notify", message]);
      },
      async event(kind, attempt, details) {
        calls.push(["event", kind, attempt, details]);
      },
    },
  };
}

test("a mismatch is handed to repair and a matching retry passes", async () => {
  const h = harness([[{ name: "draft", expected: 404, actual: 200 }], []]);
  const result = await runGate(h.options);
  assert.deepEqual(result, { status: "passed", attempts: 2, failures: 1 });
  assert.match(h.calls.find((c) => c[0] === "repair")[2], /draft/);
});

test("five failing comparisons pause and produce a human summary", async () => {
  const h = harness(Array.from({ length: 5 }, () => [{ name: "wrong" }]));
  const result = await runGate(h.options);
  assert.equal(result.status, "human_review");
  assert.equal(result.failures, 5);
  assert.equal(h.calls.filter((c) => c[0] === "repair").length, 4);
  assert.deepEqual(
    h.calls.find((c) => c[0] === "summary"),
    ["summary", 5],
  );
});

test("build failures count as failed comparisons", async () => {
  const h = harness([new Error("compiler error"), []]);
  assert.equal((await runGate(h.options)).status, "passed");
  assert.match(h.calls.find((c) => c[0] === "repair")[2], /compiler error/);
});

test("a failed repair cannot pass the gate", async () => {
  const h = harness([[{ name: "bad" }]]);
  h.options.repair = async () => {
    throw new Error("agent failed");
  };
  await assert.rejects(runGate(h.options), /agent failed/);
  assert.equal(
    h.calls.some((c) => c[0] === "event" && c[1] === "passed"),
    false,
  );
});

test("two unrelated adapters can use the same runner", async () => {
  const dir = await mkdtemp(join(tmpdir(), "verification-adapter-"));
  const first = join(dir, "numeric.mjs");
  const second = join(dir, "http.mjs");
  await writeFile(
    first,
    `export async function prepare(ctx) { return { contract: 'sum', scope: 'arithmetic', coveredUnits: ctx.units, evidence: {expected: 7} }; }\nexport async function compare({baseline}) { return baseline.evidence.expected === 7 ? [] : [{name:'sum'}]; }\n`,
  );
  await writeFile(
    second,
    `export async function prepare(ctx) { return { contract: 'response', scope: 'http', coveredUnits: ctx.units, evidence: {status: 404} }; }\nexport async function compare({baseline}) { return baseline.evidence.status === 404 ? [] : [{name:'status'}]; }\n`,
  );
  for (const path of [first, second]) {
    const adapter = await loadAdapter(path);
    const context = {
      units: ["some_unit"],
      taskMessage: { labels: { repo_url: "https://github.com/another-owner/wagtail" } },
    };
    const baseline = await prepareVerification(adapter, context);
    const h = harness([]);
    h.options.compare = (attempt) => compareVerification(adapter, context, baseline, attempt);
    assert.equal((await runGate(h.options)).status, "passed");
    assert.deepEqual(baseline.coveredUnits, ["some_unit"]);
  }
  const invalid = join(dir, "invalid.mjs");
  await writeFile(invalid, "export const prepare = () => ({});");
  await assert.rejects(loadAdapter(invalid), /prepare and compare/);
});

test("the execution entrypoint fails closed when no adapter is selected", () => {
  const result = spawnSync(
    process.execPath,
    [fileURLToPath(new URL("./execution-controller.mjs", import.meta.url))],
    {
      env: {
        ...process.env,
        EXECUTION_WORKDIR: ".",
        BOARD_TASK: "task-1",
        VERIFICATION_ADAPTER: "",
      },
      encoding: "utf8",
    },
  );
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /No parity adapter selected/);
});

test("adapter coverage must include every assigned unit", async () => {
  const adapter = {
    prepare: async () => ({
      contract: "test",
      scope: "partial",
      evidence: {},
      coveredUnits: ["unit-a"],
    }),
  };
  await assert.rejects(
    prepareVerification(adapter, { units: ["unit-a", "unit-b"] }),
    /does not cover every unit/,
  );
});

test("adapter comparisons must return structured issues", async () => {
  const adapter = { compare: async () => ["broken"] };
  await assert.rejects(compareVerification(adapter, {}, {}, 1), /structured issues/);
});

test("Board task metadata accepts a Wagtail fork without changing its source", () => {
  const input = JSON.stringify({
    message: {
      text: 'Port image crop\n\nhttps://github.com/other-owner/wagtail-fork @ 1234567890abcdef\n\nVerification units: ["wagtail/images/rect.py::Rect"]',
      labels: {
        task_type: "port",
        repo_url: "https://github.com/other-owner/wagtail-fork",
        plan_id: "plan",
        step: "task-2",
      },
    },
  });
  const result = spawnSync(
    process.execPath,
    [fileURLToPath(new URL("./task-kind.mjs", import.meta.url))],
    { input, encoding: "utf8" },
  );
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, "port\n1234567890abcdef");
});

test("a legacy task without structured scope fails closed", () => {
  const input = JSON.stringify({ message: { text: "Verify end-to-end parity before cutover" } });
  const result = spawnSync(
    process.execPath,
    [fileURLToPath(new URL("./task-kind.mjs", import.meta.url))],
    { input, encoding: "utf8" },
  );
  assert.notEqual(result.status, 0);
});

test("PR receipt binds the passing result to the task, commit and Rust files", async () => {
  const dir = await mkdtemp(join(tmpdir(), "verification-receipt-"));
  const rust = join(dir, "rust");
  await mkdir(rust);
  await mkdir(join(rust, "src", "target"), { recursive: true });
  await writeFile(join(rust, "src", "target", "mod.rs"), "original");
  await writeFile(join(rust, "Cargo.toml"), '[package]\nname="sample"\n');
  await writeReceipt(dir, "task-1", "abcdef", "run-1", "one component");
  await checkReceipt(dir, "task-1", "abcdef", rust);
  await assert.rejects(checkReceipt(dir, "task-2", "abcdef", rust), /does not match/);
  await assert.rejects(checkReceipt(dir, "task-1", "newcommit", rust), /does not match/);
  await writeFile(join(rust, "src", "target", "mod.rs"), "changed");
  await assert.rejects(checkReceipt(dir, "task-1", "abcdef", rust), /does not match/);
  await writeFile(join(rust, "src", "target", "mod.rs"), "original");
  await writeFile(join(rust, "Cargo.toml"), "changed");
  await assert.rejects(checkReceipt(dir, "task-1", "abcdef", rust), /does not match/);
});

test("JSONL adapter captures Python-side style outputs and compares a changed target", async () => {
  const dir = await mkdtemp(join(tmpdir(), "verification-jsonl-"));
  const repo = join(dir, "repo");
  const rust = join(dir, "rust");
  await mkdir(repo);
  await mkdir(rust);
  const script = `import readline from 'node:readline'; for await (const line of readline.createInterface({input:process.stdin})) { const x=JSON.parse(line); console.log(JSON.stringify({result:x.n*2})); }`;
  await writeFile(join(repo, "source.mjs"), script);
  await writeFile(join(rust, "target.mjs"), script);
  const config = join(dir, "contracts.json");
  await writeFile(
    config,
    JSON.stringify({
      planId: "plan-1",
      tasks: {
        "task-2": {
          scope: "one function",
          contract: "double the input",
          coveredUnits: ["math.py::double"],
          source: { command: process.execPath, args: ["{repo}/source.mjs"] },
          target: { command: process.execPath, args: ["{rust}/target.mjs"] },
          cases: [{ name: "seven", input: { n: 7 } }],
        },
      },
    }),
  );
  const previous = process.env.VERIFICATION_CONTRACT;
  process.env.VERIFICATION_CONTRACT = config;
  try {
    const context = {
      repo,
      rust,
      units: ["math.py::double"],
      taskMessage: { labels: { plan_id: "plan-1", step: "task-2" } },
    };
    const baseline = await prepareVerification(jsonl, context);
    assert.deepEqual(await compareVerification(jsonl, context, baseline, 1), []);
    await writeFile(join(rust, "target.mjs"), script.replace("x.n*2", "x.n*3"));
    const issues = await compareVerification(jsonl, context, baseline, 2);
    assert.equal(issues[0].name, "seven");
    assert.deepEqual(issues[0].expected, { result: 14 });
    assert.deepEqual(issues[0].actual, { result: 21 });
  } finally {
    if (previous === undefined) delete process.env.VERIFICATION_CONTRACT;
    else process.env.VERIFICATION_CONTRACT = previous;
  }
});

test("AGENT selects the coding agent CLI", async () => {
  const { agentInvocation } = await import("./agent.mjs");
  const dir = await mkdtemp(join(tmpdir(), "agent-"));
  const promptFile = join(dir, "prompt.md");
  await writeFile(promptFile, "do the task");
  const of = (env, readOnly = false) =>
    agentInvocation({ promptFile, workdir: dir, readOnly, env });

  const droid = of({ DROID_MODEL: "m1" });
  assert.equal(droid.program, "droid");
  assert.deepEqual(droid.args, [
    "exec",
    "--auto",
    "medium",
    "-m",
    "m1",
    "--cwd",
    dir,
    "-f",
    promptFile,
  ]);
  assert.equal(droid.input, undefined);
  assert.deepEqual(of({}, true).args.slice(0, 3), ["exec", "--auto", "low"]);

  const claude = of({ AGENT: "claude", AGENT_MODEL: "m2" });
  assert.equal(claude.program, "claude");
  assert.deepEqual(claude.args, ["-p", "--permission-mode", "bypassPermissions", "--model", "m2"]);
  assert.match(claude.input, /port-to-rust[\s\S]*do the task$/);
  assert.ok(of({ AGENT: "claude" }, true).args.includes("plan"));

  const codex = of({ AGENT: "codex" });
  assert.equal(codex.program, "codex");
  assert.equal(codex.args.at(-1), "-");
  assert.ok(codex.args.includes("workspace-write"));
  assert.ok(of({ AGENT: "codex" }, true).args.includes("read-only"));

  const custom = of({ AGENT: "custom", AGENT_COMMAND: '["my-agent","run"]' });
  assert.deepEqual([custom.program, custom.args], ["my-agent", ["run"]]);
  assert.throws(() => of({ AGENT: "custom", AGENT_COMMAND: "my-agent run" }), /JSON array/);
  assert.throws(() => of({ AGENT: "other" }), /Unknown AGENT/);
});
