import assert from "node:assert/strict";
import { test } from "node:test";
import sample from "../../discovery/engine/sample_app.discovery.json" with { type: "json" };

test("Vercel serves public JSON and MCP requests without a temporary queue", async () => {
  process.env.VERCEL = "1";
  process.env.VERCEL_ENV = "preview";
  delete process.env.TURSO_DATABASE_URL;
  delete process.env.TURSO_AUTH_TOKEN;

  const { default: app, jobs } = await import("../src/app.ts");
  assert.equal(jobs, undefined);

  const health = await app.fetch(new Request("https://api.example.com/health"));
  assert.equal(health.status, 200);
  assert.deepEqual(await health.json(), { status: "ok" });

  const response = await app.request("https://api.example.com/migrate", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ repoUrl: "https://github.com/example/project" }),
  });
  assert.equal(response.status, 503);
  assert.deepEqual(await response.json(), { error: "Migration queue unavailable" });

  const tools = await app.request("https://api.example.com/migrate", {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
  });
  assert.equal(tools.status, 200);
  assert.match(await tools.text(), /get_migration_status/);

  const report = {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(sample),
  };
  assert.equal((await app.request("/planning", report)).status, 503);
  assert.equal((await app.request("/planning?dryRun=true", report)).status, 200);
});
