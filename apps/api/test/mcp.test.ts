import assert from "node:assert/strict";
import { type TestContext, test } from "node:test";
import { Client, StreamableHTTPClientTransport } from "@modelcontextprotocol/client";
import { openJobQueue } from "@rust-migration/jobs";
import { Hono } from "hono";
import { configureApi } from "../src/api.ts";

const repoUrl = "https://github.com/example/project";
const headers = {
  "Content-Type": "application/json",
  Accept: "application/json, text/event-stream",
};

function readJobId(job: unknown) {
  assert.ok(job && typeof job === "object" && "jobId" in job);
  assert.equal(typeof job.jobId, "string");
  return job.jobId;
}

async function connect(
  t: TestContext,
  app: Hono,
  legacy = false,
  extraHeaders: Record<string, string> = {},
) {
  const client = new Client(
    { name: "migration-test", version: "1.0.0" },
    legacy ? {} : { versionNegotiation: { mode: "auto" } },
  );
  t.after(() => client.close());
  await client.connect(
    new StreamableHTTPClientTransport(new URL("http://localhost/migrate"), {
      requestInit: { headers: extraHeaders },
      fetch: async (input, init) => app.fetch(new Request(input, init)),
    }),
  );
  assert.equal(client.getProtocolEra(), legacy ? "legacy" : "modern");
  return client;
}

test("MCP and JSON submissions share one job and expose the same saved plan", async (t) => {
  const jobs = await openJobQueue({ url: "file::memory:" });
  t.after(() => jobs.close());
  const app = configureApi(new Hono(), { jobs });
  const client = await connect(t, app);
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map((tool) => tool.name).sort(), ["get_migration_status", "migrate"]);
  assert.equal(
    tools.find((tool) => tool.name === "get_migration_status")?.annotations?.readOnlyHint,
    true,
  );

  const idempotencyKey = "retry-1";
  const queued = await client.callTool({
    name: "migrate",
    arguments: { repoUrl: `${repoUrl}/`, idempotencyKey },
  });
  const jobId = readJobId(queued.structuredContent);
  assert.deepEqual(queued.structuredContent, { jobId, repoUrl, status: "queued" });
  const retry = await app.request("/migrate", {
    method: "POST",
    headers: { ...headers, "Idempotency-Key": idempotencyKey },
    body: JSON.stringify({ repoUrl }),
  });
  assert.equal(retry.status, 202);
  assert.equal(retry.headers.get("Location"), `/planning/${jobId}`);
  assert.deepEqual(await retry.json(), queued.structuredContent);
  const conflict = await client.callTool({
    name: "migrate",
    arguments: { repoUrl: `${repoUrl}-other`, idempotencyKey },
  });
  assert.equal(conflict.isError, true);
  const claim = await jobs.claim("discovery");
  assert.ok(claim);
  assert.equal(claim.jobId, jobId);
  assert.equal(await jobs.claim("another-worker"), null);

  const status = () => client.callTool({ name: "get_migration_status", arguments: { jobId } });
  assert.deepEqual((await status()).structuredContent, {
    jobId,
    repoUrl,
    status: "running",
    plan: null,
  });
  const plan = { planId: "sample", tasks: [{ id: "one", dependsOn: [] }] };
  assert.ok(await jobs.complete(claim, plan));
  const completed = await status();
  assert.deepEqual(completed.structuredContent, { jobId, repoUrl, status: "completed", plan });
  const response = await app.request(`/planning/${jobId}`);
  assert.deepEqual(await response.json(), completed.structuredContent);
});

test("initialize-based clients can retry by header and receive tool errors", async (t) => {
  const jobs = await openJobQueue({ url: "file::memory:" });
  t.after(() => jobs.close());
  const app = configureApi(new Hono(), { jobs });
  const client = await connect(t, app, true, { "Idempotency-Key": "legacy" });
  const migrate = (args: Record<string, string>) =>
    client.callTool({ name: "migrate", arguments: args });
  assert.equal((await migrate({ repoUrl: "file:///local/project" })).isError, true);
  assert.equal((await migrate({ repoUrl, idempotencyKey: "different" })).isError, true);
  assert.equal(await jobs.claim("discovery"), null);
  const queued = await migrate({ repoUrl });
  readJobId(queued.structuredContent);
  assert.deepEqual((await migrate({ repoUrl })).structuredContent, queued.structuredContent);
  const missing = await client.callTool({
    name: "get_migration_status",
    arguments: { jobId: "missing" },
  });
  assert.equal(missing.isError, true);
  assert.deepEqual(missing.content, [{ type: "text", text: "Job not found" }]);
});

test("MCP enforces browser origin, local host and method checks", async (t) => {
  const jobs = await openJobQueue({ url: "file::memory:" });
  t.after(() => jobs.close());
  const app = configureApi(new Hono(), { jobs });
  const body = JSON.stringify({
    jsonrpc: "2.0",
    id: 1,
    method: "tools/call",
    params: { name: "migrate", arguments: { repoUrl } },
  });
  const post = (extra: Record<string, string>) =>
    app.request("/migrate", {
      method: "POST",
      headers: { ...headers, ...extra },
      body,
    });
  assert.equal((await post({ Origin: "https://other.example.com" })).status, 403);
  assert.equal((await post({ Host: "external.example.com" })).status, 403);
  const preflight = await app.request("/migrate", {
    method: "OPTIONS",
    headers: { Origin: "http://localhost:3000", "Access-Control-Request-Method": "POST" },
  });
  assert.match(preflight.headers.get("Access-Control-Allow-Headers") ?? "", /Mcp-Method/i);
  for (const method of ["GET", "DELETE"]) {
    const response = await app.request("/migrate", { method });
    assert.equal(response.status, 405);
    assert.equal(response.headers.get("Allow"), "POST");
  }
  const malformed = await app.request("/migrate", {
    method: "POST",
    headers,
    body: JSON.stringify({ jsonrpc: "2.0", repoUrl }),
  });
  assert.equal(malformed.status, 400);
  assert.equal(await jobs.claim("discovery"), null);
});

test("MCP never returns database errors to clients", async (t) => {
  const fail = async () => {
    throw new Error("private details");
  };
  const app = configureApi(new Hono(), { jobs: { enqueue: fail, get: fail } });
  const client = await connect(t, app);
  const failed = await client.callTool({ name: "migrate", arguments: { repoUrl } });
  assert.equal(failed.isError, true);
  assert.deepEqual(failed.content, [{ type: "text", text: "Migration queue unavailable" }]);
  assert.doesNotMatch(JSON.stringify(failed), /private details/);
});
