import assert from "node:assert/strict";
import { type TestContext, test } from "node:test";
import { openJobQueue } from "@rust-migration/jobs";
import { Hono } from "hono";
import { type AppOptions, configureApi } from "../src/api.ts";

const repoUrl = "https://github.com/example/project";

async function setup(t: TestContext, options: Omit<AppOptions, "jobs"> = {}) {
  const jobs = await openJobQueue({ url: "file::memory:" });
  t.after(() => jobs.close());
  const app = configureApi(new Hono(), { jobs, ...options });
  const post = (url = repoUrl, headers: Record<string, string> = {}) =>
    app.request("/migrate", {
      method: "POST",
      headers: { "Content-Type": "application/json", ...headers },
      body: JSON.stringify({ repoUrl: url }),
    });
  return { app, jobs, post };
}

test("a migration queues one job until Discovery asks for work", async (t) => {
  const { jobs, post } = await setup(t);
  const response = await post(`${repoUrl}/`);
  assert.equal(response.status, 202);
  const claim = await jobs.claim("discovery-1");
  assert.ok(claim);
  assert.equal(claim.repoUrl, repoUrl);
  assert.deepEqual(await response.json(), { jobId: claim.jobId, repoUrl, status: "queued" });
  assert.equal(await jobs.claim("discovery-2"), null);
});

test("nested GitLab paths and .git clone URLs are preserved", async (t) => {
  const { post, jobs } = await setup(t);
  const url = "https://gitlab.com/example/group/project.git";
  assert.equal((await post(url)).status, 202);
  assert.equal((await jobs.claim("discovery"))?.repoUrl, url);
});

test("a retry returns the original job and rejects a conflicting URL", async (t) => {
  const { post, jobs } = await setup(t);
  const headers = { "Idempotency-Key": "import-123" };
  const first = await post(repoUrl, headers);
  const retry = await post(repoUrl, headers);
  assert.equal(first.status, 202);
  assert.deepEqual(await retry.json(), await first.json());
  assert.equal((await post(`${repoUrl}-other`, headers)).status, 409);
  assert.equal((await post(repoUrl, { "Idempotency-Key": "two words" })).status, 400);
  assert.ok(await jobs.claim("discovery"));
  assert.equal(await jobs.claim("discovery"), null);
});

test("malformed requests cannot create jobs", async (t) => {
  const { app, post, jobs } = await setup(t);
  for (const url of [
    "not a URL",
    "file:///local/project",
    "https://github.com/example",
    `${repoUrl}/tree/main`,
    "https://user:password@github.com/example/project",
    "https://example.com/org/../repo",
    `${repoUrl}?token=value`,
    `${repoUrl}#readme`,
    `${repoUrl}\nextra`,
    repoUrl + "a".repeat(256),
  ]) {
    assert.equal((await post(url)).status, 400, url);
  }
  for (const body of ["{", "{}", "null", '{"repoUrl":42}']) {
    const response = await app.request("/migrate", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
    });
    assert.equal(response.status, 400);
  }
  assert.equal((await post(repoUrl, { "Content-Type": "text/plain" })).status, 415);
  assert.equal((await post("x".repeat(4097))).status, 413);
  assert.equal(await jobs.claim("discovery"), null);
});

test("CORS preflight only allows configured origins", async (t) => {
  const origin = "https://app.example.com";
  const { app } = await setup(t, { origins: [origin] });
  const preflight = (origin: string) =>
    app.request("/migrate", {
      method: "OPTIONS",
      headers: { Origin: origin, "Access-Control-Request-Method": "POST" },
    });
  const allowed = await preflight(origin);
  assert.equal(allowed.status, 204);
  assert.equal(allowed.headers.get("Access-Control-Allow-Origin"), origin);
  assert.match(allowed.headers.get("Access-Control-Allow-Headers") ?? "", /Idempotency-Key/);
  const denied = await preflight("https://other.example.com");
  assert.equal(denied.headers.has("Access-Control-Allow-Origin"), false);
});

test("public submissions return a job status URL that works without credentials", async (t) => {
  const { app, post } = await setup(t);
  const health = await app.request("/health");
  assert.deepEqual(await health.json(), { status: "ok" });
  assert.ok(health.headers.get("X-Request-Id"));
  assert.equal(health.headers.get("X-Content-Type-Options"), "nosniff");
  const response = await post();
  assert.equal(response.status, 202);
  const location = response.headers.get("Location");
  assert.ok(location);
  const status = await app.request(location);
  assert.equal(status.status, 200);
  assert.deepEqual(await status.json(), { ...(await response.json()), plan: null });
});

test("request logs omit the bearer token, query string, and repository URL", async (t) => {
  const { app } = await setup(t);
  const log = t.mock.method(console, "log", () => {});
  const response = await app.request("/migrate?source=private", {
    method: "POST",
    headers: { "Content-Type": "application/json", Authorization: "Bearer test-key" },
    body: JSON.stringify({ repoUrl }),
  });
  assert.equal(response.status, 202);
  const line = log.mock.calls[0]?.arguments[0];
  assert.equal(typeof line, "string");
  assert.doesNotMatch(line, /test-key|private|github/);
  assert.equal(JSON.parse(line).requestId, response.headers.get("X-Request-Id"));
});

test("failed database writes return 503 without disclosing the database error", async () => {
  const app = configureApi(new Hono(), {
    jobs: {
      async get() {
        return null;
      },
      async enqueue() {
        throw new Error("private details");
      },
    },
  });
  const response = await app.request("/migrate", {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Request-Id": "test-request" },
    body: JSON.stringify({ repoUrl }),
  });
  assert.equal(response.status, 503);
  assert.equal(response.headers.get("X-Request-Id"), "test-request");
  assert.deepEqual(await response.json(), { error: "Migration queue unavailable" });
});

test("the landing page serves HTML without replacing migration requests", async (t) => {
  const { app, post } = await setup(t);
  const response = await app.request("/");
  assert.equal(response.status, 200);
  assert.match(response.headers.get("content-type") ?? "", /text\/html/);
  const html = await response.text();
  assert.match(html, /Connect with MCP/);
  assert.match(html, /Illustrative figures, not measured results/);
  assert.equal((await post()).status, 202);
});
