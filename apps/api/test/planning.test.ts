import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { serve } from "@hono/node-server";
import { discover, runOnce, sendToPlanning } from "@rust-migration/discovery";
import { openJobQueue } from "@rust-migration/jobs";
import { board } from "@vercel/board";
import { local } from "@vercel/board/backend-local";
import { Hono } from "hono";
import sample from "../../discovery/engine/sample_app.discovery.json" with { type: "json" };
import { configureApi } from "../src/api.ts";
import { boardPublisher } from "../src/board.ts";
import { type Plan, planMigration } from "../src/planner.ts";

const repoUrl = "https://github.com/example/project";

function request(body: unknown, extra: Record<string, string> = {}): RequestInit {
  return {
    method: "POST",
    headers: { "Content-Type": "application/json", ...extra },
    body: JSON.stringify(body),
  };
}

function checkDag(plan: Plan) {
  const stages = new Map<string, number>();
  for (const task of plan.tasks) {
    assert.ok(!stages.has(task.id));
    assert.ok(task.dependsOn.length <= 20);
    if (task.kind !== "setup") assert.ok(task.dependsOn.length);
    for (const dep of task.dependsOn) {
      const stage = stages.get(dep);
      assert.ok(stage !== undefined && stage < task.stage, `${dep} must precede ${task.id}`);
    }
    stages.set(task.id, task.stage);
  }
  // Every port is reachable from the final cutover check.
  const remaining = new Set(stages.keys());
  for (const task of plan.tasks) for (const id of task.dependsOn) remaining.delete(id);
  assert.deepEqual([...remaining], [plan.tasks.at(-1)?.id]);
}

test("URL to inspection to Board to result works with actual Discovery and an isolated Board", async (t) => {
  const backend = local({ memory: true });
  t.after(() => backend.close());
  const team = board({ backend }).as("migration-planner");
  const jobs = await openJobQueue({ url: "file::memory:" });
  t.after(() => jobs.close());
  const app = configureApi(new Hono(), {
    jobs,
    publish: boardPublisher(team),
  });
  const server = serve({ fetch: app.fetch, port: 0, hostname: "127.0.0.1" });
  t.after(() => server.close());
  await new Promise<void>((resolve) => server.once("listening", resolve));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const url = `http://127.0.0.1:${address.port}/planning`;
  const outDir = await mkdtemp(join(tmpdir(), "planning-"));
  t.after(() => rm(outDir, { recursive: true, force: true }));
  const dir = fileURLToPath(new URL("../../discovery/engine/sample_app", import.meta.url));
  const post = () =>
    app.request("/planning", request({ repoUrl }, { "Idempotency-Key": "inspection-1" }));
  const response = await post();
  assert.equal(response.status, 202);
  const job = await response.json();
  assert.deepEqual(await (await post()).json(), job);
  const location = `/planning/${job.jobId}`;
  assert.equal(response.headers.get("Location"), location);
  const get = async () => (await app.request(location)).json();
  assert.deepEqual(await get(), { ...job, plan: null });
  assert.equal((await app.request("/planning/missing")).status, 404);

  const result = await runOnce({
    queue: jobs,
    discover: (repo) =>
      discover(repo, {
        clone: async () => ({ dir, commit: "abcdef0", cleanup: async () => {} }),
        outDir,
      }),
    send: (report) => sendToPlanning(report, url),
  });
  assert.equal(result?.status, "completed", result?.error);
  const completed = await get();
  assert.equal(completed.status, "completed");
  const plan: Plan & { board: { channel: string; taskIds: Record<string, string> } } =
    completed.plan;
  assert.equal(plan.source.repoUrl, repoUrl);
  checkDag(plan);
  const port = (id: string) => {
    const task = plan.tasks.find((t) => t.units.includes(id));
    assert.ok(task, id);
    return task;
  };
  const rounding = port("pricing.py::round_money");
  const line = port("pricing.py::line_total");
  const order = port("views.py::order_detail");
  assert.match(rounding.instructions, /round_half_even/);
  assert.match(line.instructions, /test_line_total/);
  assert.deepEqual(line.dependsOn, [rounding.id]);
  assert.ok(order.dependsOn.includes(line.id));
  assert.ok(order.dependsOn.includes(port("utils.py::slug").id));
  assert.ok(plan.tasks.find((t) => t.title.includes("urls.py"))?.dependsOn.includes(order.id));
  assert.ok(plan.warnings.some((w) => w.includes("urls.py")));
  assert.equal(plan.board.channel, "migrations");
  assert.equal(plan.tasks.filter((t) => t.kind === "port").length, 13);

  const replay = await app.request(
    "/planning",
    request({ ...sample, source: plan.source, generatedAt: new Date().toISOString() }),
  );
  assert.equal(replay.status, 200);
  assert.deepEqual(await replay.json(), plan);
  const messages = (await team.tasks.list({ channel: "migrations", state: "all" })).tasks;
  assert.equal(messages.length, plan.tasks.length);
  for (const task of plan.tasks) {
    const message = messages.find((m) => m.message.id === plan.board.taskIds[task.id])?.message;
    assert.equal(message?.labels?.task_type, task.kind);
    assert.ok(message?.text.includes(`Verification units: ${JSON.stringify(task.units)}`));
    assert.equal(message?.task?.state, task.kind === "setup" ? "ready" : "waiting");
    assert.deepEqual(
      new Set(message?.task?.needs),
      new Set(task.dependsOn.map((id) => plan.board.taskIds[id])),
    );
  }
});

test("dry runs never publish and bad requests have no effects", async () => {
  let calls = 0;
  const app = configureApi(new Hono(), {
    jobs: undefined,
    publish: async () => {
      calls++;
      throw new Error("internal details");
    },
  });
  assert.equal((await app.request("/planning", { method: "POST" })).status, 415);
  assert.equal(
    (await app.request("/planning", request(sample, { "Content-Type": "text/plain" }))).status,
    415,
  );
  assert.equal((await app.request("/planning", request("x".repeat(4 * 1024 * 1024)))).status, 413);
  assert.equal((await app.request("/planning", { ...request({}), body: "{" })).status, 400);
  assert.equal(
    (await app.request("/planning", request({ repoUrl: "file:///private/path" }))).status,
    400,
  );
  assert.equal((await app.request("/planning", request({ ...sample, repoUrl }))).status, 400);
  assert.equal((await app.request("/planning", request({ repoUrl }))).status, 503);
  assert.equal((await app.request("/planning?dryRun=true", request({ repoUrl }))).status, 400);
  assert.equal((await app.request("/planning?dryRun=typo", request(sample))).status, 400);
  for (const invalid of [
    {},
    { ...sample, schemaVersion: "9" },
    { ...sample, source: { repoUrl: "https://u:pw@example.org/repo/x", commit: null } },
    { ...sample, hierarchy: null },
  ]) {
    assert.equal((await app.request("/planning", request(invalid))).status, 422);
  }
  const preview = await app.request("/planning?dryRun=true", request(sample));
  assert.equal(preview.status, 200);
  assert.deepEqual(await preview.json(), { ...planMigration(sample), board: null });
  assert.equal(calls, 0);
  const failed = await app.request("/planning", request(sample));
  assert.equal(failed.status, 502);
  assert.doesNotMatch(await failed.text(), /internal details/);
  assert.equal(calls, 1);
});

function report(edges: Record<string, string[]>) {
  const children = Object.entries(edges).map(([name, deps]) => ({
    name,
    kind: "function",
    path: "m.py",
    id: `m.py::${name}`,
    lines: 1,
    children: [],
    dependsOn: deps.map((d) => `m.py::${d}`),
  }));
  return {
    ...sample,
    utils: [],
    routes: [],
    hierarchy: {
      ...sample.hierarchy,
      children: [{ kind: "module", path: "m.py", name: "m.py", lines: children.length, children }],
    },
  };
}

test("recursive units share a task with all external dependencies, independent of input order", () => {
  const first = planMigration(report({ a: ["b", "d"], b: ["a", "c"], c: [], d: [], e: ["b"] }));
  const second = planMigration(report({ e: ["b"], d: [], c: [], b: ["c", "a"], a: ["d", "b"] }));
  assert.deepEqual(first, second);
  checkDag(first);
  const cycle = first.tasks.find((t) => t.units.length > 1);
  assert.ok(cycle);
  assert.deepEqual(cycle.units, ["m.py::a", "m.py::b"]);
  assert.equal(cycle.dependsOn.length, 2);
  assert.deepEqual(first.tasks.find((t) => t.units.includes("m.py::e"))?.dependsOn, [cycle.id]);
  assert.throws(() => planMigration(report({ a: ["missing"] })), /missing unit/);
  assert.throws(() => planMigration(report({})), /No Python/);
});

test("legacy reports schedule shared utilities first and flag missing edges", () => {
  const legacy = JSON.parse(
    JSON.stringify(sample, (key, value) => (key === "dependsOn" ? undefined : value)),
  );
  const plan = planMigration(legacy);
  checkDag(plan);
  assert.ok(plan.warnings.some((w) => w.includes("dependency data")));
  const utilities = new Set(sample.utils.map((u) => u.id));
  for (const task of plan.tasks.filter((t) => t.kind === "port")) {
    assert.equal(
      task.stage === 1,
      task.units.some((id) => utilities.has(id)),
    );
  }
});

test("large plans split wide joins while preserving all prerequisites", () => {
  const ids = Array.from({ length: 125 }, (_, i) => `leaf${i}`);
  const plan = planMigration(
    report({ ...Object.fromEntries(ids.map((id) => [id, []])), consumer: ids }),
  );
  checkDag(plan);
  assert.equal(plan.tasks.filter((t) => t.kind === "port").length, 126);
  assert.ok(plan.tasks.some((t) => t.kind === "checkpoint"));
});
